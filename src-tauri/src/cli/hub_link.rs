//! Hands sessions to the running window over `hub.sock`, starting the window
//! when nothing answers.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use crate::gui::hub::{hub_socket_path, HubReply, HubRequest, Lane};
use crate::gui::remote_control::Outcome;

const NOT_RUNNING: &str = "twapp is not running";

/// Why a request got no reply: no window listens, or one does and did not
/// answer in time.
#[derive(Debug)]
enum NoReply {
    NotRunning,
    Slow(Duration),
    Silent(String),
}

impl std::fmt::Display for NoReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRunning => f.write_str(NOT_RUNNING),
            Self::Slow(wait) => write!(f, "the twapp window did not answer within {} s", wait.as_secs()),
            Self::Silent(e) => write!(f, "the twapp window did not answer: {}", e),
        }
    }
}

const WAIT: Duration = Duration::from_secs(10);

/// A request that changes something. A window that is only slow still does it
/// after this gives up, so the error does not advise trying again.
fn request(req: &HubRequest) -> Result<HubReply, String> {
    exchange(req, WAIT).map_err(mutation_error)
}

fn mutation_error(e: NoReply) -> String {
    match e {
        NoReply::Slow(_) => format!("{}; it may still do this, so check `twapp status` before trying again", e),
        _ => e.to_string(),
    }
}

/// The error of a request that only reads.
fn read_error(e: NoReply) -> String {
    match e {
        NoReply::Slow(_) => format!("{}; try again, the Mac may be busy", e),
        _ => e.to_string(),
    }
}

fn exchange(req: &HubRequest, wait: Duration) -> Result<HubReply, NoReply> {
    let mut stream = UnixStream::connect(hub_socket_path()).map_err(|_| NoReply::NotRunning)?;
    let silent = |e: &dyn std::fmt::Display| NoReply::Silent(e.to_string());
    stream.set_read_timeout(Some(wait)).map_err(|e| silent(&e))?;
    let json = serde_json::to_string(req).map_err(|e| silent(&e))?;
    writeln!(stream, "{}", json).map_err(|e| silent(&e))?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).map_err(|e| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => NoReply::Slow(wait),
        _ => silent(&e),
    })?;
    serde_json::from_str(&line).map_err(|e| silent(&e))
}

/// Keys of the sessions the window hosts with a live terminal: none when no
/// window runs, an error when one runs and does not say.
pub fn running_sessions() -> Result<Vec<String>, String> {
    match exchange(&HubRequest::Running, SNAPSHOT_WAIT) {
        Ok(reply) => reply.running.ok_or_else(|| refused(reply.error)),
        Err(NoReply::NotRunning) => Ok(Vec::new()),
        Err(e) => Err(read_error(e)),
    }
}

fn refused(error: Option<String>) -> String {
    error.unwrap_or_else(|| "the window refused the request".to_string())
}

fn expect_ok(req: &HubRequest) -> Result<(), String> {
    let reply = request(req)?;
    if reply.ok {
        Ok(())
    } else {
        Err(reply.error.unwrap_or_else(|| "the window refused the request".to_string()))
    }
}

pub fn set_lane(directory: &str, lane: Lane) -> Result<(), String> {
    expect_ok(&HubRequest::SetLane { key: directory.to_string(), lane })
}

pub fn set_effort(directory: &str, name: Option<String>) -> Result<(), String> {
    expect_ok(&HubRequest::SetEffort { key: directory.to_string(), name })
}

/// The effort a just-started session is in, its starters' included; with
/// `name`, naming it when there is none. `alone` leaves its links out.
pub fn join_effort(directory: &str, name: Option<String>, alone: bool) -> Result<Option<String>, String> {
    joined(request(&HubRequest::JoinEffort { key: directory.to_string(), name, alone })?)
}

fn joined(reply: HubReply) -> Result<Option<String>, String> {
    if reply.ok {
        return Ok(reply.effort);
    }
    let error = refused(reply.error);
    if predates(&error) {
        return Err("the open twapp window predates this command; quit and reopen twapp, then set it with twapp effort \"<name>\"".to_string());
    }
    Err(error)
}

pub fn close(directory: &str) -> Result<(), String> {
    expect_ok(&HubRequest::Close(directory.to_string()))
}

/// Stop a hosted session's agent, keeping it in the window. `Ok(false)`:
/// it was not running.
pub fn suspend(directory: &str, force: bool) -> Result<bool, String> {
    changed(request(&HubRequest::Suspend { key: directory.to_string(), force })?)
}

/// What a wake request found.
#[derive(Debug, PartialEq)]
pub enum Woke {
    Started,
    AlreadyRunning,
    /// The window took longer than `WAKE_WAIT` to answer; it goes on starting the session.
    StillStarting,
}

/// Wake the sessions the last restart stopped, starting the window first when
/// none runs. `Ok(false)`: there is nothing to wake.
pub fn wake_last_active() -> Result<bool, String> {
    if matches!(exchange(&HubRequest::Ping, WAIT), Err(NoReply::NotRunning)) {
        start_window(true)?;
    }
    changed(request(&HubRequest::WakeLastActive)?)
}

/// Start a session's agent in the window, starting the window first when
/// none runs.
pub fn wake(directory: &str, select: bool) -> Result<Woke, String> {
    if matches!(exchange(&HubRequest::Ping, WAIT), Err(NoReply::NotRunning)) {
        start_window(!select)?;
    }
    // Building the resume arguments reads the session's transcripts, which
    // can take longer than other requests.
    let req = HubRequest::Wake { key: directory.to_string(), select };
    match exchange(&req, WAKE_WAIT) {
        Ok(reply) => Ok(if changed(reply)? { Woke::Started } else { Woke::AlreadyRunning }),
        Err(NoReply::Slow(_) | NoReply::Silent(_)) => Ok(Woke::StillStarting),
        Err(e) => Err(e.to_string()),
    }
}

pub const WAKE_WAIT: Duration = Duration::from_secs(60);
const SNAPSHOT_WAIT: Duration = Duration::from_secs(30);

/// Whether the window refused a request it does not know. The CLI lives in
/// the app bundle, so an update replaces it while the window that is open
/// still runs the version before.
fn predates(error: &str) -> bool {
    error.starts_with("unknown variant")
}

fn changed(reply: HubReply) -> Result<bool, String> {
    if reply.ok {
        return Ok(reply.changed.unwrap_or(false));
    }
    let error = reply.error.unwrap_or_else(|| "the window refused the request".to_string());
    if predates(&error) {
        return Err("the open twapp window predates this command; quit and reopen twapp, then try again".to_string());
    }
    Err(error)
}

/// Whether the session shows a permission or other dialog now. An error when
/// no window answers, or one from before approvals does.
pub fn prompting(directory: &str) -> Result<bool, String> {
    changed(exchange(&HubRequest::Prompting(directory.to_string()), WAIT).map_err(read_error)?)
}

/// Have the window turn Remote Control back on in a session, or say why not.
pub fn restore_remote_control(directory: &str, dry_run: bool, named: bool) -> Result<Outcome, String> {
    let req = HubRequest::RestoreRemoteControl { key: directory.to_string(), dry_run, named };
    // It reads the session's whole transcript and its screen first.
    let reply = exchange(&req, SNAPSHOT_WAIT).map_err(mutation_error)?;
    Ok(remote_control_outcome(reply))
}

/// A window that refuses the request, such as one from before it, typed nothing.
fn remote_control_outcome(mut reply: HubReply) -> Outcome {
    reply.remote_control.take().unwrap_or_else(|| Outcome::Skipped { why: changed(reply).err().unwrap_or_else(|| refused(None)) })
}

/// Tell a running window that session files changed; no window is fine.
pub fn notify_changed() {
    let _ = request(&HubRequest::Changed);
}

/// The window's session list as JSON, or why there is none: no window runs,
/// or the one that does took too long, which a busy Mac can cause.
pub fn snapshot() -> Result<serde_json::Value, String> {
    read_snapshot(SNAPSHOT_WAIT).map_err(read_error)
}

fn read_snapshot(wait: Duration) -> Result<serde_json::Value, NoReply> {
    let reply = exchange(&HubRequest::Snapshot, wait)?;
    reply.snapshot.ok_or_else(|| NoReply::Silent(refused(reply.error)))
}

/// A session's entry in the window. `Ok(None)`: the window does not have it,
/// or none runs. A window that does not answer is an error, since it may well
/// have the session.
pub fn hosted(key: &str) -> Result<Option<serde_json::Value>, String> {
    entry(read_snapshot(SNAPSHOT_WAIT), key)
}

/// `hosted` for a detail the caller can do without.
pub fn hosted_if_quick(key: &str) -> Option<serde_json::Value> {
    entry(read_snapshot(WAIT), key).ok().flatten()
}

fn entry(snapshot: Result<serde_json::Value, NoReply>, key: &str) -> Result<Option<serde_json::Value>, String> {
    let snapshot = match snapshot {
        Ok(snapshot) => snapshot,
        Err(NoReply::NotRunning) => return Ok(None),
        Err(e) => return Err(read_error(e)),
    };
    let sessions = snapshot.get("sessions").and_then(|s| s.as_array());
    Ok(sessions.and_then(|s| s.iter().find(|s| s.get("key").and_then(|k| k.as_str()) == Some(key))).cloned())
}

/// Open a session in the window from GUI launch arguments. A background open
/// starts the session without selecting it or raising the window.
pub fn open_in_hub(args: &[String]) -> Result<(), String> {
    open_with(args, false)
}

pub fn open_in_hub_background(args: &[String]) -> Result<(), String> {
    open_with(args, true)
}

fn open_with(args: &[String], background: bool) -> Result<(), String> {
    let req = if background {
        HubRequest::OpenBackground(args.to_vec())
    } else {
        HubRequest::OpenArgv(args.to_vec())
    };
    let reply = match exchange(&req, WAIT) {
        Ok(reply) => reply,
        Err(NoReply::NotRunning) => {
            // Only a failed connection is safe to retry. A slow window may
            // have accepted the first request already.
            start_window(background)?;
            request(&req)?
        }
        Err(error) => return Err(mutation_error(error)),
    };
    if reply.ok {
        Ok(())
    } else {
        Err(reply.error.unwrap_or_else(|| "the window refused the session".to_string()))
    }
}

/// Start the window, in the background without raising it, and wait until
/// its socket answers.
fn start_window(background: bool) -> Result<(), String> {
    super::app_bundle::check_gui_installed()?;
    let app = super::app_bundle::gui_app_path();
    let mut open = std::process::Command::new("open");
    if background {
        open.arg("-g");
    }
    open.args(["-a", &app.to_string_lossy()])
        .status()
        .map_err(|e| format!("Failed to launch twapp: {}", e))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while request(&HubRequest::Ping).is_err() {
        if std::time::Instant::now() > deadline {
            return Err("twapp started but its window never answered".to_string());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(json: &str) -> HubReply {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_reply_says_whether_the_agent_changed_or_why_not() {
        assert_eq!(changed(reply(r#"{"ok":true,"changed":true}"#)), Ok(true));
        assert_eq!(changed(reply(r#"{"ok":true,"changed":false}"#)), Ok(false));
        assert_eq!(changed(reply(r#"{"ok":true}"#)), Ok(false));
        assert_eq!(
            changed(reply(r#"{"ok":false,"error":"it is working on a turn; pass --force to stop it anyway"}"#)),
            Err("it is working on a turn; pass --force to stop it anyway".to_string())
        );
        assert_eq!(changed(reply(r#"{"ok":false}"#)), Err("the window refused the request".to_string()));
    }

    #[test]
    fn a_window_that_does_not_answer_is_not_one_without_the_session() {
        let listed = || Ok(serde_json::json!({"sessions": [{"key": "/w/a", "lane": "priority"}]}));
        assert_eq!(entry(listed(), "/w/a").unwrap().unwrap()["lane"], "priority");
        assert_eq!(entry(listed(), "/w/b"), Ok(None));
        assert_eq!(entry(Err(NoReply::NotRunning), "/w/a"), Ok(None));
        assert_eq!(
            entry(Err(NoReply::Slow(Duration::from_secs(30))), "/w/a"),
            Err("the twapp window did not answer within 30 s; try again, the Mac may be busy".to_string())
        );
        assert!(entry(Err(NoReply::Silent("closed".into())), "/w/a").is_err());
    }

    #[test]
    fn a_window_older_than_the_request_says_to_reopen_it() {
        // What a window without the request answers: serde's error for the
        // unknown variant, which the prefix match depends on.
        let error = serde_json::from_str::<HubRequest>(r#"{"suspend_soon":{"key":"/w"}}"#).err().unwrap().to_string();
        let answer = serde_json::to_string(&HubReply { ok: false, error: Some(error), ..Default::default() }).unwrap();
        assert_eq!(
            changed(reply(&answer)),
            Err("the open twapp window predates this command; quit and reopen twapp, then try again".to_string())
        );
        let Outcome::Skipped { why } = remote_control_outcome(reply(&answer)) else { panic!("nothing was typed") };
        assert!(why.contains("predates this command"), "{why}");
        // The session is open by then, so running the command again is wrong.
        let refusal = joined(reply(&answer)).unwrap_err();
        assert!(refusal.contains("twapp effort") && !refusal.contains("try again"), "{refusal}");
    }
}
