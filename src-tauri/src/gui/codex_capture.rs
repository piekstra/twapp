//! A cwd and launch time cannot distinguish simultaneous Codex launches.
//! Only adopt a rollout the hosted Codex process has open for writing.
use crate::cli::session::AgentProvider;
use crate::status::proctree::ProcTable;
use std::io::{BufRead, Read};
use std::path::Path;

pub(super) fn thread(shell: u32, cwd: &str, started: &str) -> Option<String> {
    let pid = ProcTable::snapshot().find_harness(shell, AgentProvider::Codex)?;
    let output = std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", "-p", &pid.to_string(), "-Ffan0"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let root = dirs::home_dir()?
        .join(".codex/sessions")
        .canonicalize()
        .ok()?;
    let files = String::from_utf8_lossy(&output.stdout);
    owned_thread(&root, &files, cwd, started)
}

fn owned_thread(root: &Path, files: &str, cwd: &str, started: &str) -> Option<String> {
    let cutoff = chrono::DateTime::parse_from_rfc3339(started).ok()?;
    let mut writable = false;
    let mut candidate = None;
    // lsof -F0 ends fields with NUL, sets of fields with newline.
    for field in files.split('\0') {
        let field = field.trim_start_matches('\n');
        if field.starts_with('f') {
            writable = false;
        } else if field.starts_with('a') {
            writable = matches!(field, "aw" | "au");
        } else if let Some(name) = field.strip_prefix('n').filter(|_| writable) {
            let path = Path::new(name);
            if !path.starts_with(root) || path.extension().and_then(|s| s.to_str()) != Some("jsonl")
            {
                continue;
            }
            let path = path.canonicalize().ok()?;
            if !path.starts_with(root) {
                return None;
            }
            let file = crate::cli::fsutil::open_regular_file(&path).ok()?;
            let mut line = String::new();
            std::io::BufReader::new(file)
                .take(1024 * 1024)
                .read_line(&mut line)
                .ok()?;
            let row: serde_json::Value = serde_json::from_str(&line).ok()?;
            let meta = &row["payload"];
            if row["type"] != "session_meta"
                || meta["cwd"] != cwd
                || meta["source"].get("subagent").is_some()
            {
                continue;
            }
            let created = chrono::DateTime::parse_from_rfc3339(meta["timestamp"].as_str()?).ok()?;
            if created < cutoff {
                continue;
            }
            let id = meta["id"].as_str()?;
            uuid::Uuid::parse_str(id).ok()?;
            if !name.ends_with(&format!("-{id}.jsonl"))
                || candidate.as_deref().is_some_and(|other| other != id)
            {
                return None;
            }
            candidate = Some(id.to_owned());
        }
    }
    candidate
}

#[test]
fn only_the_launched_process_writable_rollout_can_be_adopted() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let root = dir.canonicalize().unwrap();
    let cwd = "/work";
    let ts = "2026-04-07T16:15:29Z";
    let write = || {
        let id = uuid::Uuid::new_v4().to_string();
        let path = root.join(format!("rollout-{id}.jsonl"));
        let row =
            serde_json::json!({"type":"session_meta","payload":{"id":id,"timestamp":ts,"cwd":cwd}});
        std::fs::write(&path, row.to_string()).unwrap();
        (id, path)
    };
    let (_, sibling) = write();
    let other = format!("f2\0ar\0n{}\0\n", sibling.display());
    assert_eq!(owned_thread(&root, &other, cwd, ts), None);
    let (id, path) = write();
    let files = format!("{other}f3\0aw\0n{}\0\n", path.display());
    assert_eq!(owned_thread(&root, &files, cwd, ts), Some(id));
    assert_eq!(
        owned_thread(&root, &files.replace("ar\0", "au\0"), cwd, ts),
        None
    );
    assert_eq!(owned_thread(&root, &files, "/other", ts), None);
    assert_eq!(
        owned_thread(&root, &files, cwd, "2026-04-07T16:15:30Z"),
        None
    );
    std::fs::remove_dir_all(dir).unwrap();
}
