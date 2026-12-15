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

#[test]
fn a_signal_reaches_the_command_which_decides_how_to_end() {
    let d = Dir::new();
    let mut child = progress(&d.0, &["Stop", "--", "sh", "-c", "trap 'exit 9' TERM; echo '1 of 9'; while :; do sleep 0.1; done"]).stdout(Stdio::null()).spawn().unwrap();
    // The count is printed once the trap is set.
    let until = Instant::now() + Duration::from_secs(20);
    while !d.feed().is_some_and(|f| f.records.iter().any(|r| r.total == Some(9))) {
        assert!(Instant::now() < until, "no progress reported");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(unsafe { libc::kill(child.id() as i32, libc::SIGTERM) }, 0);
    assert_eq!(child.wait().unwrap().code(), Some(9));
    let end = d.feed().unwrap().end.unwrap();
    assert_eq!((end.exit, end.state), (9, State::Idle));
    assert!(end.msg.starts_with("Stopped"), "{}", end.msg);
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
