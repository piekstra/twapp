//! Free space on the disk that holds the home folder: how much is left, the
//! thresholds the window warns and holds waking at (`disk.warn_below` and
//! `restart.min_free_disk` in `config.yaml`), and what the disk guard last
//! freed. `twapp disk` prints it for sessions; the window shows it and warns
//! the sessions that are writing when it runs low (`gui/disk_watch.rs`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const GB: u64 = 1_000_000_000;

/// Below this many GB free the window warns, and the sessions at work are told.
pub const DEFAULT_WARN_BELOW_GB: u64 = 80;
/// Below this many GB free the window does not wake the sessions a restart
/// stopped. The Mac has crashed with less than 30 GB free.
pub const DEFAULT_MIN_FREE_DISK_GB: u64 = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Ok,
    /// Under `disk.warn_below`.
    Low,
    /// Under `restart.min_free_disk`: sessions are not woken after a restart.
    Critical,
}

/// The disk guard's last pass (`~/.local/state/disk-guard/last-run.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuardRun {
    /// When it ran (Unix seconds).
    pub at: i64,
    /// What it removed, in KiB.
    pub freed_kib: u64,
    /// How many folders and files it removed.
    pub removed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiskState {
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub warn_below_bytes: u64,
    pub min_free_bytes: u64,
    pub level: Level,
    pub guard: Option<GuardRun>,
}

/// Free and total bytes of the volume holding `path`, as an unprivileged
/// process may use them.
pub fn space(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: an all-zero statvfs is valid, and the call fills it for a
    // NUL-terminated path.
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let unit = s.f_frsize as u64;
    Some((s.f_bavail as u64 * unit, s.f_blocks as u64 * unit))
}

pub fn level(free: u64, warn_below: u64, min_free: u64) -> Level {
    if free < min_free {
        Level::Critical
    } else if free < warn_below {
        Level::Low
    } else {
        Level::Ok
    }
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// What writing `--need` GB would leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Need {
    pub need_bytes: u64,
    pub free_after_bytes: u64,
    /// It leaves at least `disk.warn_below` free.
    pub fits: bool,
}

pub fn need(s: &DiskState, need_gb: u64) -> Need {
    let need_bytes = need_gb.saturating_mul(GB);
    let free_after_bytes = s.free_bytes.saturating_sub(need_bytes);
    Need { need_bytes, free_after_bytes, fits: free_after_bytes >= s.warn_below_bytes }
}

/// The name of the quick task that frees disk space for every session.
pub const CLEANUP_NAME: &str = "Free up disk space";

/// The brief of that quick task: free space on the whole disk, not only what
/// one session made, without deleting anything someone still needs.
pub fn cleanup_brief(s: &DiskState) -> String {
    let gb = |b: u64| b / GB;
    format!(
        "The disk has {free} GB free of {total} GB, under the {warn} GB twapp warns at. Free space on the whole disk, \
not only what this session made: other sessions each clean only their own files, so what no one owns stays.

1. Find what takes the space: `twapp disk`, `twapp status --json` (each session's disk), and `du` on the large \
folders of the home directory (work directories and their worktrees, build output such as Rust `target` and \
`node_modules`, `~/Library/Caches`, package manager caches, Docker images and build cache, Xcode DerivedData, \
release archives agents downloaded into work directories). List the largest items with their sizes.
2. Delete what can be rebuilt or downloaded again and that no running process uses: build output of worktrees whose \
work is merged or that nobody has touched for days, caches, Docker images and build cache, release archives in work \
directories. Look at each target before deleting it, and check that no process uses it (`lsof +D <dir>` on a small \
folder, `pgrep -fl 'cargo|rustc|node|npm'` for builds).
3. Never delete the user's own files (`~/Downloads`, `~/Documents`, `~/Desktop`, pictures, mail), Docker volumes \
(`docker system prune --volumes` and `docker volume rm` destroy local databases), or anything else you cannot \
tell is safe: a worktree with uncommitted or unpushed work, a folder another session may be using. Do not delete it. Record one `twapp decision` listing those items with sizes and what each \
is, and act on the answer.
4. Aim for at least {target} GB free. Say how much each step freed, then `twapp done --summary \"<GB freed, from what>\"`.",
        free = gb(s.free_bytes),
        total = gb(s.total_bytes),
        warn = gb(s.warn_below_bytes),
        target = gb(s.warn_below_bytes) + 20,
    )
}

pub fn guard_path() -> PathBuf {
    home().join(".local/state/disk-guard/last-run.json")
}

pub fn read_guard(path: &Path) -> Option<GuardRun> {
    #[derive(Deserialize)]
    struct Raw {
        at: i64,
        #[serde(default)]
        freed_kib: u64,
        #[serde(default)]
        removed: Vec<serde_json::Value>,
    }
    // The guard is optional: no file is no guard. A file of another shape is
    // logged once, so a change on its side does not go unnoticed.
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Raw>(&text) {
        Ok(raw) => Some(GuardRun { at: raw.at, freed_kib: raw.freed_kib, removed: raw.removed.len() }),
        Err(e) => {
            static LOGGED: std::sync::Once = std::sync::Once::new();
            LOGGED.call_once(|| log::warn!("disk: {} is not a disk guard pass twapp reads: {}", path.display(), e));
            None
        }
    }
}

/// The disk now, with the thresholds from `config.yaml`.
pub fn state() -> Option<DiskState> {
    let (free, total) = space(&home())?;
    let warn_below = crate::cli::config::get_disk_warn_below_gb() * GB;
    let min_free = crate::cli::config::get_min_free_disk_gb() * GB;
    Some(DiskState {
        free_bytes: free,
        total_bytes: total,
        warn_below_bytes: warn_below,
        min_free_bytes: min_free,
        level: level(free, warn_below, min_free),
        guard: read_guard(&guard_path()),
    })
}

pub fn gb(bytes: u64) -> String {
    format!("{} GB", (bytes + GB / 2) / GB)
}

/// What `twapp disk` prints, and the exit code: 0 when there is room, 1 when
/// free space is (or with `need` would be) under the warning threshold.
pub fn report(s: &DiskState, need_gb: Option<u64>, now: i64) -> (String, i32) {
    let mut out = format!(
        "{} free of {}. The window warns below {} and wakes no session after a restart below {}.\n",
        gb(s.free_bytes),
        gb(s.total_bytes),
        gb(s.warn_below_bytes),
        gb(s.min_free_bytes)
    );
    let mut code = 0;
    match s.level {
        Level::Ok => {}
        Level::Low => {
            out.push_str("Disk is low: keep what you write small, and remove what you made that can be rebuilt.\n");
            code = 1;
        }
        Level::Critical => {
            out.push_str("Disk is critically low: stop writing large files now, and remove what you made that can be rebuilt.\n");
            code = 1;
        }
    }
    if let Some(n) = need_gb {
        let after = need(s, n).free_after_bytes;
        if !need(s, n).fits {
            out.push_str(&format!(
                "Writing {} GB would leave {} free, under {}: write less, or free space first.\n",
                n,
                gb(after),
                gb(s.warn_below_bytes)
            ));
            code = 1;
        } else {
            out.push_str(&format!("Writing {} GB leaves {} free.\n", n, gb(after)));
        }
    }
    if let Some(g) = &s.guard {
        let ago = (now - g.at).max(0) / 60;
        let when = if ago < 120 { format!("{} min ago", ago) } else { format!("{} h ago", ago / 60) };
        out.push_str(&format!(
            "The disk guard last ran {} and removed {} item(s), {} of rebuildable output, merged worktrees and stale temp files.\n",
            when,
            g.removed,
            gb(g.freed_kib * 1024)
        ));
    }
    (out, code)
}

pub fn cmd_disk(need_gb: Option<u64>, json: bool) -> i32 {
    let Some(s) = state() else {
        eprintln!("twapp: could not read the disk's free space");
        return 2;
    };
    let (text, code) = report(&s, need_gb, chrono::Utc::now().timestamp());
    if json {
        #[derive(Serialize)]
        struct Out<'a> {
            #[serde(flatten)]
            state: &'a DiskState,
            #[serde(flatten, skip_serializing_if = "Option::is_none")]
            need: Option<Need>,
        }
        match serde_json::to_string_pretty(&Out { state: &s, need: need_gb.map(|n| need(&s, n)) }) {
            Ok(j) => println!("{}", j),
            Err(e) => {
                eprintln!("twapp: {}", e);
                return 2;
            }
        }
    } else {
        print!("{}", text);
    }
    code
}

/// The message the window sends a session at work when free space falls
/// under a threshold.
pub fn warning(s: &DiskState) -> String {
    let critical = s.level == Level::Critical;
    format!(
        "Message from twapp, not typed by the user: the disk has {} free, under {}{}. Before writing anything large (renders, video, datasets, builds), run `twapp disk --need <GB>`. Remove what you made that can be rebuilt (build output, node_modules, intermediates of a finished step) and keep one scratch folder per job. Say in a note where your large files are and how big. Then carry on with your work.",
        gb(s.free_bytes),
        gb(if critical { s.min_free_bytes } else { s.warn_below_bytes }),
        if critical { ", where the Mac is close to crashing; stop writing large files now" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(free_gb: u64) -> DiskState {
        DiskState {
            free_bytes: free_gb * GB,
            total_bytes: 1000 * GB,
            warn_below_bytes: 80 * GB,
            min_free_bytes: 40 * GB,
            level: level(free_gb * GB, 80 * GB, 40 * GB),
            guard: None,
        }
    }

    #[test]
    fn the_cleanup_brief_names_the_reading_and_what_not_to_delete() {
        let brief = cleanup_brief(&at(63));
        assert!(brief.starts_with("The disk has 63 GB free of 1000 GB, under the 80 GB twapp warns at."), "{brief}");
        assert!(brief.contains("not only what this session made"));
        assert!(brief.contains("Do not delete it. Record one `twapp decision`"));
        assert!(brief.contains("Never delete the user's own files (`~/Downloads`") && brief.contains("Docker volumes"));
        assert!(brief.contains("at least 100 GB free"));
        assert!(brief.contains("twapp done --summary"));
    }

    #[test]
    fn levels_follow_the_thresholds() {
        assert_eq!(at(80).level, Level::Ok);
        assert_eq!(at(79).level, Level::Low);
        assert_eq!(at(40).level, Level::Low);
        assert_eq!(at(39).level, Level::Critical);
        assert!(Level::Critical > Level::Low && Level::Low > Level::Ok);
    }

    #[test]
    fn the_report_says_what_writing_would_leave() {
        let (text, code) = report(&at(200), Some(50), 0);
        assert_eq!(code, 0);
        assert!(text.contains("Writing 50 GB leaves 150 GB free."), "{}", text);
        let (text, code) = report(&at(100), Some(50), 0);
        assert_eq!(code, 1);
        assert!(text.contains("would leave 50 GB free, under 80 GB"), "{}", text);
        let (text, code) = report(&at(60), None, 0);
        assert_eq!(code, 1);
        assert!(text.starts_with("60 GB free of 1000 GB."), "{}", text);
        assert!(text.contains("Disk is low"), "{}", text);
    }

    #[test]
    fn a_huge_need_does_not_overflow() {
        let (_, code) = report(&at(200), Some(u64::MAX), 0);
        assert_eq!(code, 1);
        let n = need(&at(200), u64::MAX);
        assert_eq!((n.need_bytes, n.free_after_bytes, n.fits), (u64::MAX, 0, false));
    }

    #[test]
    fn the_json_carries_the_answer_to_need() {
        let n = need(&at(200), 50);
        let v = serde_json::to_value(n).unwrap();
        assert_eq!(v["free_after_bytes"], 150 * GB);
        assert_eq!(v["fits"], true);
    }

    #[test]
    fn the_guards_last_run_is_read_and_shown() {
        let dir = std::env::temp_dir().join(format!("twapp-disk-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("last-run.json");
        std::fs::write(&path, r#"{"at": 1000, "freed_kib": 3906250, "removed": [{"kind": "output"}, {"kind": "cargo"}], "free_bytes": 1}"#).unwrap();
        let guard = read_guard(&path).unwrap();
        assert_eq!(guard, GuardRun { at: 1000, freed_kib: 3906250, removed: 2 });
        let s = DiskState { guard: Some(guard), ..at(200) };
        let (text, _) = report(&s, None, 1000 + 600);
        assert!(text.contains("last ran 10 min ago and removed 2 item(s), 4 GB"), "{}", text);
        assert!(read_guard(&dir.join("none.json")).is_none());
        std::fs::write(&path, r#"{"when": "yesterday"}"#).unwrap();
        assert!(read_guard(&path).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_warning_names_the_threshold_crossed() {
        assert!(warning(&at(70)).contains("70 GB free, under 80 GB. Before"));
        assert!(warning(&at(30)).contains("30 GB free, under 40 GB, where the Mac is close to crashing"));
    }

    #[test]
    fn the_home_folders_disk_reads() {
        let (free, total) = space(&home()).expect("statvfs reads");
        assert!(total > 0 && free <= total);
    }
}
