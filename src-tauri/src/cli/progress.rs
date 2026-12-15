//! `twapp progress`: runs a command and shows how far it is in the window, for
//! a script that does not write a status feed itself. Progress is read from
//! the lines the command prints, which pass through unchanged.

use regex::{Captures, Regex};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use status_feed::{End, Options, Record, Run, State};

/// A line longer than this is passed through but read only to here.
const LINE_BYTES: usize = 4096;

/// Exit codes of twapp's own failures, as a shell gives them.
pub const USAGE: i32 = 2;
const CANNOT_RUN: i32 = 126;
const NOT_FOUND: i32 = 127;
/// The command ran, and how it ended cannot be known.
const LOST: i32 = 125;

static CHILD: AtomicI32 = AtomicI32::new(0);
static SIGNALED: AtomicI32 = AtomicI32::new(0);

/// Reads how far a command is from its output.
pub struct Reader {
    patterns: Vec<Regex>,
    total: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Count(i64, i64),
    Percent(i64),
}

impl Reader {
    /// `pattern` replaces the built-in ones. Its groups are named `done`,
    /// `total` or `percent`, or it has one group, the number done.
    pub fn new(pattern: Option<&str>, total: Option<i64>) -> Result<Reader, String> {
        if total.is_some_and(|t| t <= 0) {
            return Err("--total must be more than 0".into());
        }
        let Some(pattern) = pattern else {
            let built_in = [
                r"(?P<done>\d[\d,]*) of (?:about )?(?P<total>\d[\d,]*)",
                r"[\[(](?P<done>\d[\d,]*)/(?P<total>\d[\d,]*)[\])]",
                r"(?P<percent>\d{1,3})(?:\.\d+)?%",
            ];
            return Ok(Reader { patterns: built_in.iter().map(|p| Regex::new(p).expect("a valid pattern")).collect(), total });
        };
        let re = Regex::new(pattern).map_err(|e| format!("--match: {e}"))?;
        let has = |name: &str| re.capture_names().flatten().any(|n| n == name);
        if !has("percent") && !has("total") && total.is_none() {
            return Err("--match finds no total: name a group (?P<total>...) or (?P<percent>...), or pass --total".into());
        }
        if !has("percent") && !has("done") && re.captures_len() != 2 {
            return Err("--match needs a group named done or percent, or exactly one group".into());
        }
        Ok(Reader { patterns: vec![re], total })
    }

    pub fn read(&self, line: &str) -> Option<Progress> {
        self.patterns.iter().find_map(|re| self.from(&re.captures(line)?))
    }

    fn from(&self, c: &Captures) -> Option<Progress> {
        let number = |text: &str| text.replace([',', '_'], "").parse::<i64>().ok();
        let group = |name: &str| c.name(name).and_then(|m| number(m.as_str()));
        if let Some(p) = group("percent") {
            return (0..=100).contains(&p).then_some(Progress::Percent(p));
        }
        let done = match c.name("done") {
            Some(m) => number(m.as_str()),
            None => c.get(1).and_then(|m| number(m.as_str())),
        }?;
        let total = group("total").or(self.total)?;
        (total > 0 && (0..=total).contains(&done)).then_some(Progress::Count(done, total))
    }
}

struct Reporter {
    run: Run,
    reader: Reader,
    last: Mutex<(Option<Progress>, String)>,
}

impl Reporter {
    fn line(&self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        let text = text.trim();
        let Some(progress) = self.reader.read(text) else { return };
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        *last = (Some(progress), text.to_string());
        let rec = Record::new(State::Working).msg(text);
        let _ = self.run.status(match progress {
            Progress::Count(done, total) => rec.count(done, total, ""),
            Progress::Percent(p) => rec.progress(p),
        });
    }
}

/// Copies `from` to `to` as it arrives, and hands each line to the reporter. A
/// carriage return ends a line too, as progress bars redraw with one.
fn copy(mut from: impl Read, mut to: impl Write, reporter: &Reporter) {
    let mut buf = [0u8; 16 * 1024];
    let mut line: Vec<u8> = Vec::new();
    loop {
        let n = match from.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        // The reader of twapp's own output may be gone; the command goes on.
        let _ = to.write_all(&buf[..n]).and_then(|_| to.flush());
        for &b in &buf[..n] {
            if b == b'\n' || b == b'\r' {
                reporter.line(&line);
                line.clear();
            } else if line.len() < LINE_BYTES {
                line.push(b);
            }
        }
    }
    reporter.line(&line);
}

extern "C" fn forward(signal: libc::c_int) {
    SIGNALED.store(signal, Ordering::SeqCst);
    if !sent_by_terminal(signal) {
        send(signal);
    }
}

/// Whether the terminal sent this to the command too: a Ctrl-C or a hangup
/// goes to every process in the terminal's foreground group, which the command
/// shares with twapp. Some programs take a second one as an order to quit at
/// once. Told by the terminal and not by standard input, which may be a file.
fn sent_by_terminal(signal: i32) -> bool {
    if signal == libc::SIGTERM {
        return false;
    }
    // SAFETY: each call is async-signal-safe, and the path is a C string.
    unsafe {
        let tty = libc::open(c"/dev/tty".as_ptr(), libc::O_RDONLY | libc::O_NOCTTY | libc::O_CLOEXEC);
        if tty < 0 {
            return false;
        }
        let foreground = libc::tcgetpgrp(tty) == libc::getpgrp();
        libc::close(tty);
        foreground
    }
}

fn send(signal: i32) {
    let child = CHILD.load(Ordering::SeqCst);
    if child > 0 {
        // SAFETY: `CHILD` is cleared before the child is reaped, so the pid is
        // still its own.
        unsafe { libc::kill(child, signal) };
    }
}

/// Sends signals to the command from now on, starting with one that came while
/// it was being started and had no one to go to.
fn take_over(child: i32) {
    CHILD.store(child, Ordering::SeqCst);
    let signal = SIGNALED.load(Ordering::SeqCst);
    if signal != 0 && !sent_by_terminal(signal) {
        send(signal);
    }
}

fn install_handlers() {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: a zeroed sigaction is valid, and `forward` does only what a
        // handler may. An exec puts the command's back to the default.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = forward as extern "C" fn(libc::c_int) as libc::sighandler_t;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// Waits until the child ended, without reaping it.
fn wait_unreaped(pid: i32) {
    loop {
        // SAFETY: `info` is plain data the call fills in.
        let r = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOWAIT)
        };
        if r == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return;
        }
    }
}

fn same_file(a: i32, b: i32) -> bool {
    // SAFETY: `st` is plain data that `fstat` fills in.
    let stat = |fd| unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        (libc::fstat(fd, &mut st) == 0).then_some((st.st_dev, st.st_ino))
    };
    matches!((stat(a), stat(b)), (Some(x), Some(y)) if x == y)
}

fn pipe() -> std::io::Result<(std::io::PipeReader, OwnedFd)> {
    let (r, w) = std::io::pipe()?;
    Ok((r, w.into()))
}

/// Runs `command` and returns the code to exit with: the command's own, 128
/// plus the signal that ended it, or one of this module's when it did not run.
pub fn cmd_progress(title: &str, pattern: Option<&str>, total: Option<i64>, command: &[String]) -> Result<i32, (i32, String)> {
    let reader = Reader::new(pattern, total).map_err(|e| (USAGE, e))?;
    let run = Run::start(Options::new("twapp-progress").title(title)).map_err(|e| (USAGE, e.to_string()))?;
    // Before the command starts, so a signal while it does is not lost.
    install_handlers();
    let _ = run.status(Record::new(State::Working).msg("Started"));

    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..]).stdin(Stdio::inherit());
    if let Some((k, v)) = run.child_env() {
        cmd.env(k, v);
    }
    let mut start = || -> std::io::Result<_> {
        let (out, out_w) = pipe()?;
        // When both streams go to one place, one pipe keeps their order.
        let one = same_file(std::io::stdout().as_raw_fd(), std::io::stderr().as_raw_fd());
        let err = if one {
            cmd.stderr(Stdio::from(out_w.try_clone()?));
            None
        } else {
            let (err, err_w) = pipe()?;
            cmd.stderr(Stdio::from(err_w));
            Some(err)
        };
        cmd.stdout(Stdio::from(out_w));
        let child = cmd.spawn()?;
        // The command holds the only write ends now, so its exit ends them.
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        Ok((child, out, err))
    };
    let (mut child, out, err) = match start() {
        Ok(started) => started,
        Err(e) => {
            let code = if e.kind() == std::io::ErrorKind::NotFound { NOT_FOUND } else { CANNOT_RUN };
            let _ = run.end(End::new(code.into(), State::Error, format!("Could not start: {e}")));
            return Err((code, format!("{}: {e}", command[0])));
        }
    };
    take_over(child.id() as i32);

    let reporter = Arc::new(Reporter { run, reader, last: Mutex::new((None, String::new())) });
    let streams: Vec<_> = [
        Some({
            let r = Arc::clone(&reporter);
            std::thread::spawn(move || copy(out, std::io::stdout(), &r))
        }),
        err.map(|err| {
            let r = Arc::clone(&reporter);
            std::thread::spawn(move || copy(err, std::io::stderr(), &r))
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    wait_unreaped(child.id() as i32);
    CHILD.store(0, Ordering::SeqCst);
    let status = match child.wait() {
        Ok(status) => status,
        Err(e) => {
            let _ = reporter.run.end(End::new(LOST.into(), State::Error, format!("Lost the command: {e}")));
            return Err((LOST, e.to_string()));
        }
    };
    for s in streams {
        let _ = s.join();
    }

    let code = status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
    let said = reporter.last.lock().unwrap_or_else(|e| e.into_inner()).1.clone();
    let (state, msg) = if SIGNALED.load(Ordering::SeqCst) != 0 || status.signal().is_some() {
        (State::Idle, "Stopped".to_string())
    } else if code != 0 {
        (State::Error, format!("Exited {code}"))
    } else {
        (State::Done, "Finished".to_string())
    };
    let msg = if said.is_empty() { msg } else { format!("{msg}; last: {said}") };
    let _ = reporter.run.end(End::new(code.into(), state, msg));
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_is_read_from_common_lines() {
        let r = Reader::new(None, None).unwrap();
        assert_eq!(r.read("mirrored 8,500 of about 22,303 businesses, 0 failed"), Some(Progress::Count(8500, 22303)));
        assert_eq!(r.read("[3/12] compiling"), Some(Progress::Count(3, 12)));
        assert_eq!(r.read("downloading  42.7% eta 3s"), Some(Progress::Percent(42)));
        for line in ["2026/12/15 started", "wrote a/b/3/4", "", "9 of 3", "250% more", "0 of 0"] {
            assert_eq!(r.read(line), None, "{line}");
        }
    }

    #[test]
    fn a_signal_from_before_the_command_started_is_sent_to_it() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        SIGNALED.store(libc::SIGTERM, Ordering::SeqCst);
        take_over(child.id() as i32);
        SIGNALED.store(0, Ordering::SeqCst);
        CHILD.store(0, Ordering::SeqCst);
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
    }

    #[test]
    fn output_is_copied_as_it_is_and_read_by_line() {
        let run = Run::start(Options::new("t").with_env(|_| None)).unwrap();
        let r = Reporter { run, reader: Reader::new(None, None).unwrap(), last: Mutex::new((None, String::new())) };
        let mut input = b"1 of 4\r2 of 4\r\xff\xfe no newline yet\n".to_vec();
        input.extend(vec![b'x'; LINE_BYTES * 3]);
        input.extend(b" 9 of 9\n3 of 4");
        let mut out = Vec::new();
        copy(&input[..], &mut out, &r);
        assert_eq!(out, input);
        let last = r.last.lock().unwrap();
        assert_eq!(*last, (Some(Progress::Count(3, 4)), "3 of 4".to_string()), "the last line counts without its newline");
    }

    #[test]
    fn a_pattern_and_a_total_fit_other_output() {
        let r = Reader::new(Some(r"processed=(\d+)"), Some(200)).unwrap();
        assert_eq!(r.read("t=1 processed=50"), Some(Progress::Count(50, 200)));
        assert_eq!(r.read("50 of 100"), None, "the built-in patterns are replaced");
        assert_eq!(Reader::new(Some(r"(?P<done>\d+) done, (?P<total>\d+) all"), None).unwrap().read("5 done, 9 all"), Some(Progress::Count(5, 9)));
        for (pattern, total) in [(r"n=(\d+)", None), (r"(\d+)(\d+)", Some(5)), ("(", Some(5)), (r"\d+", Some(5))] {
            assert!(Reader::new(Some(pattern), total).is_err(), "{pattern}");
        }
        assert!(Reader::new(None, Some(0)).is_err());
    }
}
