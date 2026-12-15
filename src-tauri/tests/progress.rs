//! `twapp progress` around real commands.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use status_feed::{read_file, Feed, State};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let d = std::env::temp_dir().join(format!("twapp-progress-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn feed(&self) -> Option<Feed> {
        let file = std::fs::read_dir(&self.0).unwrap().flatten().next()?.path();
        read_file(&file).ok()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn progress(feeds: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_twapp"));
    c.arg("progress").args(args).env("STATUS_FEED_DIR", feeds).env_remove("STATUS_FEED_PARENT").stdin(Stdio::null());
    c
}

fn run(feeds: &Dir, args: &[&str]) -> Output {
    progress(&feeds.0, args).output().unwrap()
}

#[test]
fn output_and_the_exit_code_pass_through() {
    let d = Dir::new();
    let out = run(&d, &["Load", "--", "sh", "-c", "echo '2 of 8 rows'; echo warn >&2; exit 3"]);
    assert_eq!((out.status.code(), &out.stdout[..], &out.stderr[..]), (Some(3), &b"2 of 8 rows\n"[..], &b"warn\n"[..]));
    let feed = d.feed().unwrap();
    assert_eq!(feed.run.title.as_deref(), Some("Load"));
    let end = feed.end.unwrap();
    assert_eq!((end.exit, end.state), (3, State::Error));
    assert!(end.msg.contains("2 of 8 rows"), "{}", end.msg);
}

#[test]
fn both_streams_to_one_place_keep_their_order() {
    let d = Dir::new();
    let path = d.0.with_extension("out");
    let file = std::fs::File::create(&path).unwrap();
    let script = "for i in 1 2 3 4 5 6 7 8 9; do echo out$i; echo err$i >&2; done";
    let status = progress(&d.0, &["Order", "--", "sh", "-c", script]).stdout(file.try_clone().unwrap()).stderr(file).status().unwrap();
    assert!(status.success());
    let want: String = (1..=9).map(|i| format!("out{i}\nerr{i}\n")).collect();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
    let _ = std::fs::remove_file(path);
    assert_eq!(d.feed().unwrap().end.unwrap().state, State::Done);
}

/// In a session of its own, so no terminal is there to send the signal too.
fn without_a_terminal(c: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;
    unsafe {
        c.pre_exec(|| if libc::setsid() == -1 { Err(std::io::Error::last_os_error()) } else { Ok(()) })
    }
}

fn kill(pid: u32, signal: i32) {
    assert_eq!(unsafe { libc::kill(pid as i32, signal) }, 0);
}

#[test]
fn a_signal_reaches_the_command_once_and_it_decides_how_to_end() {
    for (signal, name) in [(libc::SIGTERM, "TERM"), (libc::SIGINT, "INT"), (libc::SIGHUP, "HUP")] {
        let d = Dir::new();
        // Counts for half a second after the first, so a second would show.
        let script = format!("n=0; trap 'n=$((n+1))' {name}; echo '1 of 9'; while [ $n = 0 ]; do sleep 0.1; done; sleep 0.1; sleep 0.2; sleep 0.2; exit $((40+n))");
        let mut c = progress(&d.0, &["Stop", "--", "sh", "-c", &script]);
        let mut child = without_a_terminal(&mut c).stdout(Stdio::null()).spawn().unwrap();
        // The count is printed once the trap is set.
        let until = Instant::now() + Duration::from_secs(20);
        while !d.feed().is_some_and(|f| f.records.iter().any(|r| r.total == Some(9))) {
            assert!(Instant::now() < until, "{name}: no progress reported");
            std::thread::sleep(Duration::from_millis(50));
        }
        kill(child.id(), signal);
        assert_eq!(child.wait().unwrap().code(), Some(41), "{name}");
        let end = d.feed().unwrap().end.unwrap();
        assert_eq!((end.exit, end.state), (41, State::Idle), "{name}");
        assert!(end.msg.starts_with("Stopped"), "{}", end.msg);
    }
}

#[test]
fn a_signal_while_the_command_starts_still_ends_both() {
    // The feed appears just before the command starts, so a signal then lands
    // before, during or after the start; none may leave the command running.
    for _ in 0..20 {
        let d = Dir::new();
        let pidfile = d.0.with_extension("pid");
        let script = format!("echo $$ > '{}'; exec sleep 30", pidfile.display());
        let mut c = progress(&d.0, &["Early", "--", "sh", "-c", &script]);
        let mut child = without_a_terminal(&mut c).spawn().unwrap();
        while std::fs::read_dir(&d.0).unwrap().next().is_none() {
            std::thread::yield_now();
        }
        kill(child.id(), libc::SIGTERM);
        let until = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < until, "twapp still waits");
            std::thread::sleep(Duration::from_millis(10));
        }
        if let Ok(pid) = std::fs::read_to_string(&pidfile).unwrap_or_default().trim().parse::<i32>() {
            assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "the command outlived twapp");
        }
        let _ = std::fs::remove_file(pidfile);
    }
}

#[test]
fn a_command_a_signal_ended_exits_as_a_shell_says_it() {
    let d = Dir::new();
    assert_eq!(run(&d, &["Killed", "--", "sh", "-c", "kill -9 $$"]).status.code(), Some(137));
    assert_eq!(d.feed().unwrap().end.unwrap().exit, 137);
}

#[test]
fn twapps_own_failures_have_their_own_codes() {
    let d = Dir::new();
    let bad = run(&d, &["Bad", "--match", "n=(", "--", "echo", "ran"]);
    assert_eq!((bad.status.code(), bad.stdout.len()), (Some(2), 0), "nothing ran");
    assert!(d.feed().is_none());
    assert_eq!(run(&d, &["Missing", "--", "/no/such/command"]).status.code(), Some(127));
    assert_eq!(d.feed().unwrap().end.unwrap().exit, 127);
    let d = Dir::new();
    assert_eq!(run(&d, &["Dir", "--", "/tmp"]).status.code(), Some(126));
}
