use std::path::{Path, PathBuf};

fn default_permissions_file() -> PathBuf {
    dirs::home_dir()
        .expect("No home directory")
        .join(".config/twapp/default-permissions.json")
}

/// Load default permission patterns from ~/.config/twapp/default-permissions.json.
/// Returns an empty vec if the file doesn't exist or can't be parsed.
pub fn load_default_permissions() -> Vec<String> {
    let path = default_permissions_file();
    if !path.exists() {
        return Vec::new();
    }
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|content| serde_json::from_str::<Vec<String>>(&content).ok())
        .unwrap_or_default()
}

pub fn save_default_permissions(perms: &[String]) -> Result<(), String> {
    let path = default_permissions_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json =
        serde_json::to_string_pretty(perms).map_err(|e| format!("Failed to serialize: {}", e))?;
    std::fs::write(&path, json).map_err(|e| format!("Failed to write: {}", e))
}

pub fn cmd_list() -> i32 {
    let perms = load_default_permissions();
    if perms.is_empty() {
        println!("No default permissions configured.");
        println!("\nAdd with: twapp permissions add 'Bash(gh:*)'");
        return 0;
    }

    println!("Default permissions ({} patterns):\n", perms.len());
    let mut sorted = perms.clone();
    sorted.sort();
    for perm in &sorted {
        println!("  {}", perm);
    }
    println!("\nConfig file: {}", default_permissions_file().display());
    0
}

pub fn cmd_add(pattern: &str) -> i32 {
    let mut perms = load_default_permissions();

    if perms.contains(&pattern.to_string()) {
        println!("Already exists: {}", pattern);
        return 0;
    }

    perms.push(pattern.to_string());
    if let Err(e) = save_default_permissions(&perms) {
        eprintln!("Error: {}", e);
        return 1;
    }
    println!("Added: {}", pattern);
    println!("Total: {} patterns", perms.len());
    0
}

pub fn cmd_remove(pattern: &str) -> i32 {
    let perms = load_default_permissions();

    let matches: Vec<&String> = perms.iter().filter(|p| p.contains(pattern)).collect();

    if matches.is_empty() {
        eprintln!("No pattern matching '{}'", pattern);
        return 1;
    }

    if matches.len() > 1 && !perms.contains(&pattern.to_string()) {
        eprintln!("Ambiguous pattern '{}' matches:", pattern);
        for m in matches.iter().take(10) {
            eprintln!("  {}", m);
        }
        if matches.len() > 10 {
            eprintln!("  ... and {} more", matches.len() - 10);
        }
        eprintln!("\nUse the exact pattern to remove.");
        return 1;
    }

    let to_remove = if perms.contains(&pattern.to_string()) {
        pattern.to_string()
    } else {
        matches[0].clone()
    };

    let remaining: Vec<String> = perms.into_iter().filter(|p| p != &to_remove).collect();
    if let Err(e) = save_default_permissions(&remaining) {
        eprintln!("Error: {}", e);
        return 1;
    }
    println!("Removed: {}", to_remove);
    println!("Remaining: {} patterns", remaining.len());
    0
}

pub fn cmd_sync(dir: Option<&str>) -> i32 {
    let work_dir = {
        let p = super::session_dir(dir);
        p.canonicalize().unwrap_or(p)
    };

    let session_file = work_dir.join(".twapp-session.json");
    if !session_file.exists() {
        eprintln!("No .twapp-session.json in {}", work_dir.display());
        eprintln!("Run from a twapp session directory or use --dir.");
        return 1;
    }

    let default_perms = load_default_permissions();
    if default_perms.is_empty() {
        println!("No default permissions configured.");
        println!("Add some with: twapp permissions add 'Bash(gh:*)'");
        return 0;
    }

    match merge_into_project_settings(&work_dir, &default_perms) {
        Ok(added) if added.is_empty() => {
            println!(
                "All {} default permissions already present.",
                default_perms.len()
            );
            0
        }
        Ok(mut added) => {
            println!(
                "Added {} permissions to {}:",
                added.len(),
                project_settings_file(&work_dir).display()
            );
            added.sort();
            for perm in added.iter().take(10) {
                println!("  + {}", perm);
            }
            if added.len() > 10 {
                println!("  ... and {} more", added.len() - 10);
            }
            0
        }
        Err(e) => {
            eprintln!("Error updating permissions: {}", e);
            1
        }
    }
}

fn project_settings_file(work_dir: &Path) -> PathBuf {
    work_dir.join(".claude").join("settings.local.json")
}

/// Merge `perms` into `permissions.allow` of the session's `.claude/settings.local.json`,
/// keeping every other setting and rule in the file, and return the rules it added.
pub fn merge_into_project_settings(
    work_dir: &Path,
    perms: &[String],
) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let settings_file = project_settings_file(work_dir);
    let mut data: serde_json::Value = if settings_file.exists() {
        serde_json::from_str(&std::fs::read_to_string(&settings_file)?)?
    } else {
        serde_json::json!({})
    };

    let allow = data
        .as_object_mut()
        .ok_or("settings.local.json is not a JSON object")?
        .entry("permissions")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .ok_or("permissions in settings.local.json is not a JSON object")?
        .entry("allow")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .ok_or("permissions.allow in settings.local.json is not a list")?;

    let mut added = Vec::new();
    for perm in perms {
        if !allow.iter().any(|v| v.as_str() == Some(perm)) && !added.contains(perm) {
            added.push(perm.clone());
        }
    }
    if added.is_empty() {
        return Ok(added);
    }
    allow.extend(added.iter().cloned().map(serde_json::Value::String));

    std::fs::create_dir_all(settings_file.parent().unwrap())?;
    std::fs::write(&settings_file, serde_json::to_string_pretty(&data)?)?;
    Ok(added)
}

/// GUI-friendly: adds a permission and returns the updated list
pub fn add_permission(pattern: &str) -> Result<Vec<String>, String> {
    let mut perms = load_default_permissions();
    if perms.contains(&pattern.to_string()) {
        return Ok(perms);
    }
    perms.push(pattern.to_string());
    save_default_permissions(&perms)?;
    Ok(perms)
}

/// GUI-friendly: removes a permission and returns the updated list
pub fn remove_permission(pattern: &str) -> Result<Vec<String>, String> {
    let perms = load_default_permissions();
    let remaining: Vec<String> = perms.into_iter().filter(|p| p != pattern).collect();
    save_default_permissions(&remaining)?;
    Ok(remaining)
}

#[cfg(test)]
mod project_settings_tests {
    use super::*;

    fn temp_work_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("twapp-perms-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read_settings(dir: &Path) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(project_settings_file(dir)).unwrap()).unwrap()
    }

    #[test]
    fn creates_the_file_with_the_rules() {
        let dir = temp_work_dir("create");
        let added = merge_into_project_settings(&dir, &["Bash(gh:*)".into(), "Read".into()]).unwrap();
        assert_eq!(added, vec!["Bash(gh:*)", "Read"]);
        assert_eq!(read_settings(&dir), serde_json::json!({"permissions": {"allow": ["Bash(gh:*)", "Read"]}}));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keeps_other_settings_and_adds_only_missing_rules() {
        let dir = temp_work_dir("merge");
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        std::fs::write(
            project_settings_file(&dir),
            r#"{"model":"opus","permissions":{"allow":["Read"],"deny":["Bash(rm:*)"]}}"#,
        )
        .unwrap();
        let added = merge_into_project_settings(&dir, &["Read".into(), "Bash(gh:*)".into()]).unwrap();
        assert_eq!(added, vec!["Bash(gh:*)"]);
        assert_eq!(
            read_settings(&dir),
            serde_json::json!({"model": "opus", "permissions": {"allow": ["Read", "Bash(gh:*)"], "deny": ["Bash(rm:*)"]}})
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn writes_nothing_when_every_rule_is_present() {
        let dir = temp_work_dir("noop");
        assert!(merge_into_project_settings(&dir, &[]).unwrap().is_empty());
        assert!(!project_settings_file(&dir).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_a_file_it_cannot_merge_into_and_leaves_it_alone() {
        let dir = temp_work_dir("bad");
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        std::fs::write(project_settings_file(&dir), r#"{"permissions":{"allow":"Read"}}"#).unwrap();
        assert!(merge_into_project_settings(&dir, &["Bash(gh:*)".into()]).is_err());
        assert_eq!(read_settings(&dir), serde_json::json!({"permissions": {"allow": "Read"}}));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
