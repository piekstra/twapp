//! Free disk space, watched for the window: the snapshot carries it for the
//! panel footer and the low-disk note, and when it falls under a threshold
//! (`disk.warn_below`, then `restart.min_free_disk`) the sessions working at
//! that moment are told once, when their turn ends, so the ones writing can
//! stop or clean up. Sessions that are idle write nothing and are left alone:
//! waking them all would be its own burst of load.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::hub::Hub;
use crate::cli::disk::{self, DiskState, Level};

const TICK: Duration = Duration::from_secs(10);
/// A warning a session has not taken by then is dropped: the disk may have
/// changed, and a later crossing brings a new one.
const DELIVER_WITHIN: Duration = Duration::from_secs(2 * 3600);
/// Free space must climb this far over a threshold before falling under it
/// again counts as a new crossing.
const REARM_MARGIN: u64 = 5_000_000_000;

#[derive(Default)]
pub struct DiskWatch {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    state: Option<DiskState>,
    /// The hub has polled the sessions' states once: until then none reads
    /// as working, and a crossing would tell no one.
    known: bool,
    /// The worst level the sessions were told of since it last recovered.
    told: Option<Level>,
    /// Sessions to tell, and since when, until it is sent or space recovers
    /// past the margin. The message is written when it is sent.
    pending: HashMap<String, Instant>,
}

/// Whether a reading is a new crossing to tell the working sessions of, and
/// the level told from now on.
fn crossing(told: Option<Level>, s: &DiskState) -> (bool, Option<Level>) {
    let told = told.unwrap_or(Level::Ok);
    if s.level > told {
        return (true, Some(s.level));
    }
    // Recovered past a threshold with room to spare: a later fall counts again.
    let rearmed = match told {
        Level::Critical if s.free_bytes >= s.min_free_bytes + REARM_MARGIN => s.level.max(if s.free_bytes >= s.warn_below_bytes + REARM_MARGIN { Level::Ok } else { Level::Low }),
        Level::Low if s.free_bytes >= s.warn_below_bytes + REARM_MARGIN => Level::Ok,
        other => other,
    };
    (false, Some(rearmed))
}

/// What the footer shows changes only with a whole GB, the level or the guard.
fn shown(s: &Option<DiskState>) -> Option<(u64, Level, Option<i64>)> {
    s.as_ref().map(|s| (s.free_bytes / 1_000_000_000, s.level, s.guard.as_ref().map(|g| g.at)))
}

impl DiskWatch {
    pub fn state(&self) -> Option<DiskState> {
        self.inner.lock().state.clone()
    }

    /// The hub finished a status poll.
    pub fn statuses_known(&self) {
        self.inner.lock().known = true;
    }

    /// Take a reading; returns whether what the window shows changed.
    fn read(&self, s: Option<DiskState>, working: impl FnOnce() -> Vec<String>) -> bool {
        let mut inner = self.inner.lock();
        let changed = shown(&inner.state) != shown(&s);
        if let (Some(s), true) = (&s, inner.known) {
            let (tell, told) = crossing(inner.told, s);
            if tell {
                log::info!("disk: {} free, under a threshold; telling the sessions at work", disk::gb(s.free_bytes));
                // The two hours run from the latest crossing.
                for key in working() {
                    inner.pending.insert(key, Instant::now());
                }
            }
            if told == Some(Level::Ok) {
                inner.pending.clear();
            }
            inner.told = told;
        }
        inner.state = s;
        changed
    }

    /// The warnings to send now: one for each pending session that waits for
    /// input out of view, written from the reading now. Nothing while the
    /// level reads ok (it may be hovering at the threshold). They stay
    /// pending until `sent`.
    fn due(&self, idle: &[String]) -> Vec<(String, String)> {
        let mut inner = self.inner.lock();
        inner.pending.retain(|_, at| at.elapsed() < DELIVER_WITHIN);
        let Some(s) = inner.state.as_ref().filter(|s| s.level != Level::Ok) else {
            return Vec::new();
        };
        let message = disk::warning(s);
        inner.pending.keys().filter(|k| idle.contains(k)).map(|k| (k.clone(), message.clone())).collect()
    }

    fn sent(&self, key: &str) {
        self.inner.lock().pending.remove(key);
    }
}

pub fn watch_loop(hub: Arc<Hub>) {
    loop {
        if hub.disk_watch.read(disk::state(), || hub.working_sessions()) {
            hub.emit_changed();
        }
        for (key, message) in hub.disk_watch.due(&hub.idle_out_of_view()) {
            // The user may have switched to it or typed since: it stays
            // pending for the next tick.
            if hub.idle_out_of_view().contains(&key) {
                hub.send_blocker_update(&key, &message, true);
                hub.disk_watch.sent(&key);
            }
        }
        std::thread::sleep(TICK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    fn at(free_gb: u64) -> Option<DiskState> {
        Some(DiskState {
            free_bytes: free_gb * GB,
            total_bytes: 1000 * GB,
            warn_below_bytes: 80 * GB,
            min_free_bytes: 40 * GB,
            level: disk::level(free_gb * GB, 80 * GB, 40 * GB),
            guard: None,
        })
    }

    fn working() -> Vec<String> {
        vec!["/a".into(), "/b".into()]
    }

    fn watch() -> DiskWatch {
        let w = DiskWatch::default();
        w.statuses_known();
        w
    }

    fn deliver(w: &DiskWatch, idle: &[&str]) -> Vec<(String, String)> {
        let idle: Vec<String> = idle.iter().map(|s| s.to_string()).collect();
        let due = w.due(&idle);
        for (k, _) in &due {
            w.sent(k);
        }
        due
    }

    #[test]
    fn each_crossing_tells_the_working_sessions_once() {
        let w = watch();
        assert!(w.read(at(200), working));
        assert!(deliver(&w, &["/a"]).is_empty());
        w.read(at(70), working);
        // Delivered only to a session that waits for input out of view.
        let due = deliver(&w, &["/a", "/c"]);
        assert_eq!(due.len(), 1);
        assert!(due[0].1.contains("70 GB free, under 80 GB"));
        // Hovering under the threshold tells no one again.
        w.read(at(69), || panic!("not a new crossing"));
        w.read(at(82), || panic!("not past the margin"));
        w.read(at(75), || panic!("not re-armed yet"));
        // Falling under the next threshold is a new crossing.
        w.read(at(35), working);
        let due = deliver(&w, &["/a", "/b"]);
        assert_eq!(due.len(), 2);
        assert!(due.iter().all(|(_, m)| m.contains("35 GB free, under 40 GB")));
        // Recovered with room to spare: the next fall counts again.
        w.read(at(90), || panic!("no fall"));
        w.read(at(70), || vec!["/c".into()]);
        assert_eq!(deliver(&w, &["/c"]).len(), 1);
    }

    #[test]
    fn a_recovery_past_the_margin_drops_what_was_not_delivered() {
        let w = watch();
        w.read(at(70), working);
        w.read(at(200), Vec::new);
        assert!(deliver(&w, &["/a", "/b"]).is_empty());
    }

    #[test]
    fn hovering_at_the_threshold_keeps_the_warning_queued() {
        let w = watch();
        w.read(at(79), working);
        // Mid-turn while it reads 80 GB: nothing is sent, nothing is dropped.
        w.read(at(80), || panic!("not a new crossing"));
        assert!(deliver(&w, &["/a"]).is_empty());
        w.read(at(79), || panic!("not re-armed"));
        let due = deliver(&w, &["/a", "/b"]);
        assert_eq!(due.len(), 2);
        assert!(due[0].1.contains("79 GB free"));
    }

    #[test]
    fn a_warning_is_written_from_the_reading_when_it_is_sent() {
        let w = watch();
        w.read(at(30), working);
        w.read(at(60), || panic!("no fall"));
        let due = deliver(&w, &["/a"]);
        assert!(due[0].1.contains("60 GB free, under 80 GB"));
        assert!(!due[0].1.contains("stop writing large files now"));
    }

    #[test]
    fn a_warning_not_sent_stays_queued() {
        let w = watch();
        w.read(at(70), working);
        // due() without sent(): the session was busy again by then.
        assert_eq!(w.due(&["/a".into()]).len(), 1);
        assert_eq!(deliver(&w, &["/a"]).len(), 1);
        assert!(deliver(&w, &["/a"]).is_empty());
    }

    #[test]
    fn a_worse_crossing_restarts_the_delivery_window() {
        let w = watch();
        w.read(at(70), working);
        let old = Instant::now().checked_sub(DELIVER_WITHIN - Duration::from_secs(60)).unwrap();
        w.inner.lock().pending.insert("/a".into(), old);
        w.read(at(30), working);
        assert!(w.inner.lock().pending["/a"].elapsed() < Duration::from_secs(60));
        let due = deliver(&w, &["/a"]);
        assert!(due[0].1.contains("stop writing large files now"));
    }

    #[test]
    fn readings_before_the_first_status_poll_tell_no_one_and_count_later() {
        let w = DiskWatch::default();
        assert!(w.read(at(70), || panic!("statuses are not known yet")));
        assert!(w.state().is_some());
        w.statuses_known();
        w.read(at(70), working);
        assert_eq!(deliver(&w, &["/a", "/b"]).len(), 2);
    }

    #[test]
    fn the_window_is_told_only_of_a_change_it_shows() {
        let w = watch();
        assert!(w.read(at(200), Vec::new));
        let mut same = at(200).unwrap();
        same.free_bytes += GB / 3;
        assert!(!w.read(Some(same), Vec::new));
        assert!(w.read(at(199), Vec::new));
        assert!(w.read(None, Vec::new));
    }

    #[test]
    fn falling_straight_to_critical_is_one_crossing() {
        let (tell, told) = crossing(None, &at(30).unwrap());
        assert!(tell);
        assert_eq!(told, Some(Level::Critical));
        let (tell, told) = crossing(told, &at(60).unwrap());
        assert!(!tell);
        assert_eq!(told, Some(Level::Low));
    }
}
