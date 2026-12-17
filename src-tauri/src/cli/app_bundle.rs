use std::path::{Path, PathBuf};

const CODESIGN_IDENTITY: &str = "twapp-codesign";

fn home_dir() -> PathBuf {
    dirs::home_dir().expect("No home directory")
}

pub fn gui_app_path() -> PathBuf {
    home_dir().join(".config/twapp/twapp.app")
}

fn instances_dir() -> PathBuf {
    home_dir().join(".config/twapp/instances")
}

/// Check that the GUI .app bundle is installed
pub fn check_gui_installed() -> Result<(), String> {
    let app = gui_app_path();
    if !app.exists() {
        Err(format!(
            "Error: twapp not found at {}\nRun 'twapp install-gui <path-to-binary>' first.",
            app.display()
        ))
    } else {
        Ok(())
    }
}

/// Remove any entries in the .app bundle root that aren't `Contents/`.
/// Stray files or symlinks cause codesign "unsealed contents" errors.
pub fn clean_bundle_root(app_path: &Path) -> Result<(), String> {
    let entries = std::fs::read_dir(app_path).map_err(|e| e.to_string())?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_name() != "Contents" {
            let path = entry.path();
            if path.is_dir() && !path.is_symlink() {
                std::fs::remove_dir_all(&path).map_err(|e| e.to_string())?;
            } else {
                std::fs::remove_file(&path).map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

/// An identity `codesign` can sign the bundle with, in the order they are tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignIdentity {
    /// What `codesign -s` is given: a name, a SHA-1 hash, or `-` for ad hoc.
    pub id: String,
    /// What the output calls it.
    pub label: String,
}

/// The identities to try, best first, from what `security find-identity -v -p
/// codesigning` printed:
///
/// 1. `TWAPP_SIGN_IDENTITY`, when set (a name or a SHA-1 hash);
/// 2. an Apple Development identity: its signature carries a team id, so a
///    keychain item's grant is tied to the team (`teamid:<team>`) and survives
///    every later update, with no dialog;
/// 3. the self-signed `twapp-codesign` certificate (`twapp setup-cert`), whose
///    grants macOS asks for again after each update;
/// 4. ad hoc.
pub fn sign_identities(find_identity: &str, chosen: Option<&str>) -> Vec<SignIdentity> {
    let mut out = Vec::new();
    if let Some(id) = chosen.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(SignIdentity {
            id: id.to_string(),
            label: id.to_string(),
        });
    }
    for line in find_identity.lines() {
        // `  5) <40 hex> "Apple Development: Name (TEAMID)"`
        let mut parts = line.trim().splitn(3, ' ');
        let (Some(_), Some(hash), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let name = name.trim().trim_matches('"');
        if name.starts_with("Apple Development: ")
            && hash.len() == 40
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            out.push(SignIdentity {
                id: hash.to_string(),
                label: name.to_string(),
            });
            break;
        }
    }
    if find_identity.contains(&format!("\"{}\"", CODESIGN_IDENTITY)) {
        out.push(SignIdentity {
            id: CODESIGN_IDENTITY.to_string(),
            label: CODESIGN_IDENTITY.to_string(),
        });
    }
    out.push(SignIdentity {
        id: "-".to_string(),
        label: "ad hoc".to_string(),
    });
    out
}

/// Re-sign a .app bundle with the best identity this Mac has (see
/// [`sign_identities`]), trying the next when one fails.
pub fn resign_app_bundle(app_path: &Path) -> Result<(), String> {
    let found = match std::process::Command::new("security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output()
    {
        Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
        Err(e) => {
            println!("Warning: could not list signing identities ({e}); trying the local certificate and ad hoc.");
            String::new()
        }
    };
    let chosen = std::env::var("TWAPP_SIGN_IDENTITY").ok();
    let mut errors: Vec<String> = Vec::new();
    for identity in sign_identities(&found, chosen.as_deref()) {
        let result = std::process::Command::new("codesign")
            // Keep the bundled camera and audio input permissions across updates.
            .args(["--force", "--deep", "--preserve-metadata=entitlements"])
            .args(["--options", "runtime", "-s", &identity.id])
            .arg(app_path)
            .output()
            .map_err(|e| format!("codesign failed: {}", e))?;
        if result.status.success() {
            for error in &errors {
                println!("Warning: could not sign with {error}");
            }
            if identity.id == "-" {
                println!(
                    "Warning: no signing identity worked, so {} is signed ad hoc and macOS will ask for its permissions again after every update.",
                    app_path.display()
                );
                println!(
                    "Add an Apple Development certificate in Xcode, or run 'twapp setup-cert'."
                );
            } else {
                println!(
                    "Signed {} (identity: {})",
                    app_path.file_name().unwrap_or_default().to_string_lossy(),
                    identity.label
                );
            }
            return Ok(());
        }
        errors.push(format!(
            "{}: {}",
            identity.label,
            String::from_utf8_lossy(&result.stderr).trim()
        ));
    }
    Err(format!("codesign failed: {}", errors.join("; ")))
}

fn legacy_bundle_running(bundle: &Path) -> bool {
    let needle = format!("{}/Contents/MacOS/", bundle.to_string_lossy());
    std::process::Command::new("pgrep")
        .args(["-f", &needle])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(true)
}

/// The `--cwd` value in a saved launch-argument list.
fn cwd_from_args(args: &[String]) -> Option<String> {
    args.iter()
        .position(|a| a == "--cwd")
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Session directories of the per-session windows older versions opened and
/// that are still running, read from the launch arguments saved beside each
/// bundle.
pub fn running_legacy_session_dirs() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(instances_dir()) else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let bundle = entry.path();
        if bundle.extension().and_then(|e| e.to_str()) != Some("app") {
            continue;
        }
        if !legacy_bundle_running(&bundle) {
            continue;
        }
        let args_path = bundle.with_extension("args.json");
        let Some(args) = std::fs::read_to_string(&args_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        else {
            continue;
        };
        if let Some(cwd) = cwd_from_args(&args) {
            if Path::new(&cwd).join(".twapp-session.json").is_file() {
                dirs.push(cwd);
            }
        }
    }
    dirs.sort();
    dirs
}

/// Remove the per-session app bundles older versions cloned for every session
/// window. A bundle whose process is still running is left alone.
pub fn remove_legacy_instances() -> usize {
    let dir = instances_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_bundle = path.extension().and_then(|e| e.to_str()) == Some("app");
        if is_bundle {
            if legacy_bundle_running(&path) {
                continue;
            }
            if std::fs::remove_dir_all(&path).is_ok() {
                removed += 1;
            }
        } else if path.to_string_lossy().ends_with(".args.json") {
            let bundle = path
                .to_string_lossy()
                .trim_end_matches(".args.json")
                .to_string()
                + ".app";
            if !std::path::Path::new(&bundle).exists() {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    let _ = std::fs::remove_dir(&dir);
    removed
}

#[cfg(test)]
mod tests {
    use super::{cwd_from_args, sign_identities};

    const FOUND: &str = "  1) 1111111111111111111111111111111111111111 \"twapp-codesign\"
  2) 2222222222222222222222222222222222222222 \"pk-cli-codesign\"
  3) ABCDEF0123456789ABCDEF0123456789ABCDEF01 \"Apple Development: Someone (ABCDE12345)\"
     3 valid identities found
";

    fn ids(found: &str, chosen: Option<&str>) -> Vec<String> {
        sign_identities(found, chosen)
            .into_iter()
            .map(|i| i.id)
            .collect()
    }

    #[test]
    fn the_bundle_is_signed_by_the_team_first_then_the_local_certificate_then_ad_hoc() {
        assert_eq!(
            ids(FOUND, None),
            [
                "ABCDEF0123456789ABCDEF0123456789ABCDEF01",
                "twapp-codesign",
                "-"
            ]
        );
    }

    #[test]
    fn an_identity_named_in_the_environment_is_tried_before_the_rest() {
        assert_eq!(ids(FOUND, Some("Mine"))[0], "Mine");
        assert_eq!(ids(FOUND, Some("  ")).len(), 3);
    }

    #[test]
    fn only_a_well_formed_apple_development_line_is_taken_and_the_first_one_wins() {
        let found = "  1) 12345 \"Apple Development: Short Hash (ABCDE12345)\"
  2) ZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ \"Apple Development: Not Hex (ABCDE12345)\"
  3) 3333333333333333333333333333333333333333 \"Mac Developer: Apple Development: Elsewhere (ABCDE12345)\"
  garbage
  4) 4444444444444444444444444444444444444444 \"Apple Development: First (ABCDE12345)\"
  5) 5555555555555555555555555555555555555555 \"Apple Development: Second (ABCDE12345)\"
";
        assert_eq!(
            ids(found, None),
            ["4444444444444444444444444444444444444444", "-"]
        );
    }

    #[test]
    fn with_no_identity_the_bundle_is_signed_ad_hoc() {
        assert_eq!(ids("     0 valid identities found\n", None), ["-"]);
        let local_only = "  1) 1111111111111111111111111111111111111111 \"twapp-codesign\"\n";
        assert_eq!(ids(local_only, None), ["twapp-codesign", "-"]);
    }

    #[test]
    fn reads_the_cwd_from_saved_launch_args() {
        let args: Vec<String> = ["--name", "x", "--cwd", "/work/a", "--command", "claude"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(cwd_from_args(&args).as_deref(), Some("/work/a"));
        assert_eq!(cwd_from_args(&args[..2]), None);
    }
}
