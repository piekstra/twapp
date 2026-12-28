use std::os::unix::process::CommandExt;
use std::process::Command;

/// Relative paths resolve against the session directory they were printed
/// in, and `~/` against the home directory, as agents print paths under it.
fn resolve_path(path: &str, directory: Option<&str>) -> std::path::PathBuf {
    if let (Some(rest), Some(home)) = (path.strip_prefix("~/"), dirs::home_dir()) {
        return home.join(rest);
    }
    let file_path = std::path::Path::new(path);
    if file_path.is_absolute() {
        file_path.to_path_buf()
    } else {
        std::path::Path::new(directory.unwrap_or(".")).join(file_path)
    }
}

/// The CPU architecture the running build is for, as release asset names
/// spell it (`aarch64`, `x86_64`), so the updater downloads the matching one.
#[tauri::command]
pub fn host_arch() -> String {
    std::env::consts::ARCH.to_string()
}

#[tauri::command]
pub fn read_file(path: String, directory: Option<String>) -> Result<String, String> {
    let resolved = resolve_path(&path, directory.as_deref());
    if !resolved.exists() {
        return Err(format!("File not found: {}", resolved.display()));
    }
    let metadata = std::fs::metadata(&resolved).map_err(|e| e.to_string())?;
    if metadata.len() > 2 * 1024 * 1024 {
        return Err("File too large (max 2MB)".to_string());
    }
    let bytes = std::fs::read(&resolved).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| NOT_TEXT.to_string())
}

const NOT_TEXT: &str = "Not a text file, so it can't be previewed here.";

/// Reading and encoding a picture takes long enough to hold up the window, so
/// it runs off the main thread.
#[tauri::command]
pub async fn read_file_base64(path: String, directory: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || file_base64(&path, directory.as_deref()))
        .await
        .map_err(|e| e.to_string())?
}

fn file_base64(path: &str, directory: Option<&str>) -> Result<String, String> {
    use base64::Engine;
    preview_bytes(path, directory).map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// A picture, PDF, video or sound as the window previews it, whole. Whatever
/// can be attached to a decision can be shown.
fn preview_bytes(path: &str, directory: Option<&str>) -> Result<Vec<u8>, String> {
    const MOST: u64 = crate::cli::asks::ATTACH_BYTES;
    let resolved = resolve_path(path, directory);
    if !resolved.exists() {
        return Err(format!("File not found: {}", resolved.display()));
    }
    let metadata = std::fs::metadata(&resolved).map_err(|e| e.to_string())?;
    if metadata.len() > MOST {
        return Err(format!("File too large (max {}MB)", MOST / (1024 * 1024)));
    }
    std::fs::read(&resolved).map_err(|e| e.to_string())
}

/// A video or sound for the window's player, as raw bytes: text would be a
/// third larger, and has to be decoded in the page.
#[tauri::command]
pub async fn read_media(path: String, directory: Option<String>) -> Result<tauri::ipc::Response, String> {
    tauri::async_runtime::spawn_blocking(move || preview_bytes(&path, directory.as_deref()))
        .await
        .map_err(|e| e.to_string())?
        .map(tauri::ipc::Response::new)
}

/// As `isMediaFile` in src/utils/file.ts has them.
const MEDIA: &[&str] = &["mp4", "m4v", "mov", "webm", "m4a", "mp3", "wav"];

/// The video or sound file itself, for the Mac's own player: `open` starts
/// programs too, so a link, folder or other kind of file is never given to it.
fn media_file(path: &str, directory: Option<&str>) -> Result<std::path::PathBuf, String> {
    let resolved = resolve_path(path, directory);
    let real = resolved.canonicalize().map_err(|_| format!("File not found: {}", resolved.display()))?;
    let media = real.extension().and_then(|e| e.to_str()).is_some_and(|e| MEDIA.contains(&e.to_ascii_lowercase().as_str()));
    if media && real.is_file() {
        Ok(real)
    } else {
        Err("Only a video or sound file opens in the Mac's player".into())
    }
}

/// Open a video or sound file in the Mac's default player.
#[tauri::command]
pub async fn open_media(path: String, directory: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = media_file(&path, directory.as_deref())?;
        let out = Command::new("/usr/bin/open").arg(&file).output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn dev_reload(directory: String) -> Result<String, String> {
    let cwd = directory;
    let pid = std::process::id();

    // Log file so the user can see build progress/errors
    let log_path = std::path::Path::new(&cwd).join(".twapp-rebuild.log");
    let log_file = std::fs::File::create(&log_path)
        .map_err(|e| format!("Failed to create log file: {}", e))?;
    let log_err = log_file
        .try_clone()
        .map_err(|e| format!("Failed to clone log file: {}", e))?;

    // Spawn via login shell so PATH includes cargo, npm, etc.
    let cmd = format!("twapp dev-reload --pid {} --cwd '{}'", pid, cwd.replace('\'', "'\\''"));
    Command::new("/bin/zsh")
        .args(["-lc", &cmd])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(log_err))
        .spawn()
        .map_err(|e| format!("Failed to spawn dev-reload: {}", e))?;

    Ok(log_path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn read_rebuild_log(directory: String) -> Result<String, String> {
    let cwd = directory.as_str();
    let log_path = std::path::Path::new(cwd).join(".twapp-rebuild.log");
    if log_path.exists() {
        std::fs::read_to_string(&log_path).map_err(|e| e.to_string())
    } else {
        Ok(String::new())
    }
}

#[tauri::command]
pub async fn install_update(download_url: String) -> Result<String, String> {
    let tmp_dir = std::env::temp_dir().join(format!("twapp-update-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("Failed to create temp dir: {}", e))?;

    let tarball = tmp_dir.join("twapp-macos-aarch64.tar.gz");
    let extract_dir = tmp_dir.join("extracted");
    std::fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;

    // Download with curl
    let output = tokio::process::Command::new("curl")
        .args([
            "-fSL",
            "--connect-timeout",
            "30",
            "--max-time",
            "120",
            "-o",
            &tarball.to_string_lossy(),
            &download_url,
        ])
        .output()
        .await
        .map_err(|e| format!("Failed to run curl: {}", e))?;

    if !output.status.success() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(format!(
            "Download failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    // Extract
    let output = tokio::process::Command::new("tar")
        .args([
            "-xzf",
            &tarball.to_string_lossy(),
            "-C",
            &extract_dir.to_string_lossy(),
        ])
        .output()
        .await
        .map_err(|e| format!("Failed to extract: {}", e))?;

    if !output.status.success() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(format!(
            "Extraction failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }

    // Find the .app bundle
    let app_source = extract_dir.join("twapp.app");
    if !app_source.exists() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err("twapp.app not found in release archive".to_string());
    }

    // Replace master bundle
    let target = crate::cli::app_bundle::gui_app_path();
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if target.exists() {
        std::fs::remove_dir_all(&target)
            .map_err(|e| format!("Failed to remove old bundle: {}", e))?;
    }

    let cp_output = tokio::process::Command::new("cp")
        .args([
            "-R",
            &app_source.to_string_lossy(),
            &target.to_string_lossy(),
        ])
        .output()
        .await
        .map_err(|e| format!("Failed to copy bundle: {}", e))?;

    if !cp_output.status.success() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(format!(
            "Copy failed: {}",
            String::from_utf8_lossy(&cp_output.stderr)
        ));
    }

    // Clean stray files from bundle root before signing
    crate::cli::app_bundle::clean_bundle_root(&target)?;

    // Re-sign
    crate::cli::app_bundle::resign_app_bundle(&target)?;

    // Clean up
    let _ = std::fs::remove_dir_all(&tmp_dir);

    Ok("Update installed successfully".to_string())
}

/// Quit and start the installed app again. The hub socket belongs to this
/// process, so the new process is started only after this one has exited;
/// sessions keep running in ptyd across the restart.
#[tauri::command]
pub fn relaunch_app() -> Result<(), String> {
    let app = crate::cli::app_bundle::gui_app_path();
    let script = format!(
        "sleep 1; open -a '{}'",
        app.to_string_lossy().replace('\'', "'\\''")
    );
    Command::new("/bin/sh")
        .args(["-c", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("Failed to relaunch twapp: {}", e))?;
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::process::exit(0);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_file_returns_text_and_refuses_binary() {
        let dir = std::env::temp_dir().join(format!("twapp-read-file-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.md"), "# Notes\n").unwrap();
        // The start of a PDF: a binary marker line that is not UTF-8.
        std::fs::write(dir.join("letter.pdf"), b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n").unwrap();
        let directory = dir.to_str().map(str::to_string);

        assert_eq!(read_file("notes.md".into(), directory.clone()), Ok("# Notes\n".to_string()));
        assert_eq!(read_file("letter.pdf".into(), directory), Err(NOT_TEXT.to_string()));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn whatever_can_be_attached_can_be_previewed() {
        let dir = std::env::temp_dir().join(format!("twapp-preview-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let sized = |name: &str, len: u64| std::fs::File::create(dir.join(name)).unwrap().set_len(len).unwrap();
        sized("most.mp4", crate::cli::asks::ATTACH_BYTES);
        sized("more.mp4", crate::cli::asks::ATTACH_BYTES + 1);
        let directory = dir.to_str();
        assert_eq!(preview_bytes("most.mp4", directory).map(|b| b.len() as u64), Ok(crate::cli::asks::ATTACH_BYTES));
        assert_eq!(preview_bytes("more.mp4", directory), Err("File too large (max 20MB)".to_string()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_video_or_sound_file_goes_to_the_macs_player() {
        let dir = std::env::temp_dir().join(format!("twapp-open-media-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("folder.mp4")).unwrap();
        for name in ["clip.MP4", "song.m4a", "run.command"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        std::os::unix::fs::symlink(dir.join("run.command"), dir.join("linked.mp4")).unwrap();
        let open = |name: &str| media_file(name, dir.to_str());
        assert!(open("clip.MP4").is_ok() && open("song.m4a").is_ok());
        for refused in ["run.command", "linked.mp4", "folder.mp4", "gone.mp4"] {
            assert!(open(refused).is_err(), "{}", refused);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_path_under_home_resolves_there_and_a_relative_one_in_the_session() {
        let home = dirs::home_dir().unwrap();
        assert_eq!(resolve_path("~/.cache/a.png", Some("/work")), home.join(".cache/a.png"));
        assert_eq!(resolve_path("out/a.png", Some("/work")), std::path::PathBuf::from("/work/out/a.png"));
        assert_eq!(resolve_path("/tmp/a.png", Some("/work")), std::path::PathBuf::from("/tmp/a.png"));
    }
}
