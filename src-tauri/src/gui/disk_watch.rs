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
    /// The worst level the sessions were told of since it last recovered.
    told: Option<Level>,
    /// Warnings waiting for each session's turn to end.
    pending: HashMap<String, (Instant, String)>,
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

    /// Take a reading; returns whether what the window shows changed.
    fn read(&self, s: Option<DiskState>, working: impl FnOnce() -> Vec<String>) -> bool {
        let mut inner = self.inner.lock();
        let changed = shown(&inner.state) != shown(&s);
        if let Some(s) = &s {
            let (tell, told) = crossing(inner.told, s);
            if tell {
                let message = disk::warning(s);
                log::info!("disk: {} free, under a threshold; telling the sessions at work", disk::gb(s.free_bytes));
                for key in working() {
                    inner.pending.insert(key, (Instant::now(), message.clone()));
                }
            }
            if s.level == Level::Ok {
                inner.pending.clear();
            }
            inner.told = told;
        }
        inner.state = s;
        changed
    }

    /// The warnings to send now: each pending one whose session waits for
    /// input out of view.
    fn due(&self, idle: &[String]) -> Vec<(String, String)> {
        let mut inner = self.inner.lock();
        inner.pending.retain(|_, (at, _)| at.elapsed() < DELIVER_WITHIN);
        let keys: Vec<String> = inner.pending.keys().filter(|k| idle.contains(k)).cloned().collect();
        keys.into_iter().filter_map(|k| inner.pending.remove(&k).map(|(_, m)| (k, m))).collect()
    }
}

pub fn watch_loop(hub: Arc<Hub>) {
    loop {
        if hub.disk_watch.read(disk::state(), || hub.working_sessions()) {
            hub.emit_changed();
        }
        let idle = hub.idle_out_of_view();
        for (key, message) in hub.disk_watch.due(&idle) {
            // The user may have switched to it or typed since.
            if hub.idle_out_of_view().contains(&key) {
                hub.send_blocker_update(&key, &message, true);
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

    #[test]
    fn each_crossing_tells_the_working_sessions_once() {
        let w = DiskWatch::default();
        assert!(w.read(at(200), working));
        assert!(w.due(&["/a".into()]).is_empty());
        w.read(at(70), working);
        // Delivered only to a session that waits for input out of view.
        let due = w.due(&["/a".into(), "/c".into()]);
        assert_eq!(due.len(), 1);
        assert!(due[0].1.contains("70 GB free, under 80 GB"));
        // Hovering under the threshold tells no one again.
        w.read(at(69), || panic!("not a new crossing"));
        w.read(at(82), || panic!("not past the margin"));
        w.read(at(75), || panic!("not re-armed yet"));
        // Falling under the next threshold is a new crossing.
        w.read(at(35), working);
        let due = w.due(&["/a".into(), "/b".into()]);
        assert_eq!(due.len(), 2);
        assert!(due.iter().all(|(_, m)| m.contains("35 GB free, under 40 GB")));
        // Recovered with room to spare: the next fall counts again.
        w.read(at(90), || panic!("no fall"));
        w.read(at(70), || vec!["/c".into()]);
        assert_eq!(w.due(&["/c".into()]).len(), 1);
    }

    #[test]
    fn a_recovery_drops_what_was_not_delivered() {
        let w = DiskWatch::default();
        w.read(at(70), working);
        w.read(at(200), Vec::new);
        assert!(w.due(&["/a".into(), "/b".into()]).is_empty());
    }

    #[test]
    fn the_window_is_told_only_of_a_change_it_shows() {
        let w = DiskWatch::default();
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
