pub mod ask_check;
pub mod blockers;
pub mod watch;
mod codex_capture;
pub mod config;
pub mod disk;
mod disk_watch;
pub mod files;
pub mod efforts;
pub mod gh_runs;
pub mod hub;
pub mod import;
pub mod instructions;
pub mod last_active;
pub mod notes;
mod owed;
pub mod presence;
pub mod pull_view;
pub mod pulls;
pub mod remote_control;
pub mod requests;
pub mod sessions;
pub mod shell_env;
pub mod slack;
pub mod tickets;
pub mod title;
pub mod types;

pub use tickets::truncate_str;
pub use types::GuiArgs;

use tauri::menu::{CheckMenuItemBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{Emitter, Manager};

/// The window's log, `~/Library/Logs/com.piekstra.twapp/twapp.log`, in every
/// build: the window runs for days, and a problem seen once (terminals that
/// stop after the Mac sleeps) is only explained by what it wrote at the time.
/// twapp's own lines at info, other crates' warnings; two files of 1 MB.
/// Debug builds also print to the terminal that ran them.
fn log_plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    use tauri_plugin_log::{RotationStrategy, Target, TargetKind};
    tauri_plugin_log::Builder::new()
        .targets(
            std::iter::once(Target::new(TargetKind::LogDir { file_name: None }))
                .chain(cfg!(debug_assertions).then(|| Target::new(TargetKind::Stdout))),
        )
        .level(log::LevelFilter::Warn)
        .level_for("twapp_lib", log::LevelFilter::Info)
        .max_file_size(1024 * 1024)
        .rotation_strategy(RotationStrategy::KeepSome(2))
        .build()
}

/// Send one request to the running window, returning whether it accepted it.
fn send_to_window(request: &hub::HubRequest) -> Option<bool> {
    use std::io::{BufRead, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(hub::hub_socket_path()).ok()?;
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let json = serde_json::to_string(request).ok()?;
    writeln!(stream, "{}", json).ok()?;
    let mut line = String::new();
    std::io::BufReader::new(stream).read_line(&mut line).ok()?;
    let reply: hub::HubReply = serde_json::from_str(&line).ok()?;
    Some(reply.ok)
}

/// Hold the lock that makes this process the only window. The file stays
/// open, and so locked, for the life of the process.
fn acquire_window_lock() -> Option<std::fs::File> {
    let dir = hub::run_dir();
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("hub.lock"))
        .ok()?;
    file.try_lock().ok()?;
    Some(file)
}

pub fn run(args: GuiArgs) {
    let request = if args.cwd.is_some() {
        hub::HubRequest::OpenArgv(std::env::args().skip(1).collect())
    } else {
        hub::HubRequest::Ping
    };
    let lock = match acquire_window_lock() {
        Some(lock) => lock,
        None => {
            // Another window holds the lock. It may still be starting, so give
            // its socket a moment before handing it the arguments.
            for _ in 0..50 {
                if send_to_window(&request).is_some() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            eprintln!("Another twapp window is running but not answering.");
            return;
        }
    };
    std::mem::forget(lock);

    // Discover user's PATH from login shell (GUI apps inherit minimal PATH)
    shell_env::init_path();

    let initial = args.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            tickets::get_ticket_info,
            config::get_dev_version,
            config::get_theme_preference,
            config::set_theme_preference,
            tickets::link_ticket,
            tickets::refresh_ticket,
            tickets::preview_ticket,
            tickets::unlink_ticket,
            sessions::fork_session,
            files::dev_reload,
            files::read_rebuild_log,
            files::read_file,
            files::read_file_base64,
            files::read_media,
            files::open_media,
            notes::load_notes,
            notes::save_notes,
            tickets::get_session_info,
            files::install_update,
            files::relaunch_app,
            sessions::scan_sessions,
            sessions::list_all_sessions,
            config::get_global_config,
            config::save_global_config,
            config::discover_agent_harnesses,
            config::get_font_family_preference,
            config::get_copy_on_select_preference,
            config::get_session_color_preference,
            config::set_session_color_preference,
            config::get_agent_provider_preference,
            config::set_agent_provider_preference,
            config::get_default_permissions,
            config::add_default_permission,
            config::remove_default_permission,
            sessions::create_and_launch_session,
            sessions::start_disk_cleanup,
            sessions::preflight_delete_session,
            sessions::rename_session,
            sessions::update_session_color,
            sessions::update_session_fields,
            sessions::get_session_history,
            sessions::session_transcript,
            sessions::forget_sessions,
            sessions::delete_session,
            sessions::archive_session,
            sessions::unarchive_session,
            sessions::discover_sessions,
            sessions::import_sessions,
            hub::hub_snapshot,
            hub::hub_open,
            hub::hub_select,
            hub::hub_reorder,
            hub::hub_set_lane,
            hub::hub_restart_wake,
            hub::hub_restart_dismiss,
            hub::hub_check_asks,
            hub::hub_check_asks_stop,
            hub::hub_check_asks_dismiss,
            hub::hub_slack_resume,
            hub::hub_dismiss_name,
            hub::hub_dismiss_ticket,
            hub::hub_ask_close,
            hub::hub_ask_start_session,
            hub::hub_owed_send,
            hub::hub_owed_drop,
            hub::hub_blocker_check,
            hub::hub_watch_poll,
            hub::hub_watch_resume,
            hub::hub_pulls_refresh,
            hub::hub_pull_bodies,
            hub::hub_pull_view,
            hub::hub_pull_hide,
            hub::hub_blocker_set,
            hub::hub_blocker_note,
            hub::hub_blocker_send,
            hub::hub_set_effort,
            files::host_arch,
            hub::hub_yak_report,
            hub::hub_journal_days,
            hub::hub_journal_day,
            hub::hub_journal_period,
            hub::hub_find_efforts,
            hub::hub_start,
            hub::hub_write,
            hub::hub_resize,
            hub::hub_new_tab,
            hub::hub_run_in_session,
            hub::hub_copy_text,
            hub::hub_rename_tab,
            hub::hub_close_tab,
            hub::hub_close,
            hub::hub_reopen_task,
            hub::hub_keep_task,
            hub::hub_ungroup,
            hub::hub_summarize,
            hub::hub_triage,
            hub::hub_usage,
            hub::hub_measure_disk,
            hub::hub_session_disk,
            hub::hub_turn_images,
            hub::hub_run_outputs,
            hub::hub_turn_image,
            hub::hub_outside_agents,
            hub::hub_stop_outside_agent,
            hub::hub_reports,
            hub::hub_log,
        ])
        .setup(move |app| {
            // The log explains problems; it is not a reason to keep the window
            // from opening. A Logs directory that cannot be written leaves it off.
            if let Err(e) = app.handle().plugin(log_plugin()) {
                eprintln!("twapp: the window's log is off: {}", e);
            }
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title("twapp");
            }
            hub::Hub::launch(app.handle().clone(), Some(initial.clone()));
            std::thread::spawn(|| {
                let removed = crate::cli::app_bundle::remove_legacy_instances();
                if removed > 0 {
                    log::info!("removed {} legacy session app bundles", removed);
                }
            });
            // Copies of attached files go with their items; this reaches the
            // sessions where nothing is added or removed again.
            std::thread::spawn(|| loop {
                let sessions: Vec<std::path::PathBuf> = crate::cli::config::GlobalConfig::load()
                    .map(|c| crate::cli::session::list_sessions(&c.work_directory).into_iter().map(|(_, dir)| dir).collect())
                    .unwrap_or_default();
                let removed = crate::cli::asks::prune_all_staged(&sessions, chrono::Utc::now());
                if removed > 0 {
                    log::info!("removed the attached-file copies of {} closed or removed items", removed);
                }
                std::thread::sleep(std::time::Duration::from_secs(24 * 60 * 60));
            });

            // Build macOS menu with View > Appearance theme toggle
            let current_theme = crate::cli::config::get_theme_preference();

            let light_item = CheckMenuItemBuilder::with_id("theme-light", "Light")
                .checked(current_theme == "light")
                .build(app)?;
            let dark_item = CheckMenuItemBuilder::with_id("theme-dark", "Dark")
                .checked(current_theme == "dark")
                .build(app)?;
            let system_item = CheckMenuItemBuilder::with_id("theme-system", "System")
                .checked(current_theme == "system")
                .build(app)?;

            let app_menu = SubmenuBuilder::new(app, "twapp")
                .services()
                .separator()
                .hide()
                .hide_others()
                .show_all()
                .separator()
                .item(&MenuItemBuilder::with_id("restart-window", "Restart Window").build(app)?)
                .quit()
                .build()?;

            let edit_menu = SubmenuBuilder::new(app, "Edit")
                .undo()
                .redo()
                .separator()
                .cut()
                .copy()
                .paste()
                .select_all()
                .build()?;

            let view_menu = SubmenuBuilder::new(app, "View")
                .item(&PredefinedMenuItem::fullscreen(app, None)?)
                .separator()
                .items(&[&light_item, &dark_item, &system_item])
                .build()?;

            let window_menu = SubmenuBuilder::new(app, "Window")
                .minimize()
                .build()?;

            let menu = tauri::menu::MenuBuilder::new(app)
                .item(&app_menu)
                .item(&edit_menu)
                .item(&view_menu)
                .item(&window_menu)
                .build()?;

            app.set_menu(menu)?;

            // Handle menu events (theme switching)
            let light_clone = light_item.clone();
            let dark_clone = dark_item.clone();
            let system_clone = system_item.clone();
            app.on_menu_event(move |app_handle, event| {
                if event.id().0 == "restart-window" {
                    if let Err(e) = files::relaunch_app() {
                        log::error!("restart window: {}", e);
                        let _ = app_handle.emit("hub:restart-failed", e);
                    }
                    return;
                }
                let mode = match event.id().0.as_str() {
                    "theme-light" => "light",
                    "theme-dark" => "dark",
                    "theme-system" => "system",
                    _ => return,
                };

                let _ = crate::cli::config::set_theme_preference(mode);
                let _ = light_clone.set_checked(mode == "light");
                let _ = dark_clone.set_checked(mode == "dark");
                let _ = system_clone.set_checked(mode == "system");
                let _ = app_handle.emit("theme-changed", mode);
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Focused(focused) = event {
                if window.label() == "main" {
                    if let Some(hub) = hub::hub() {
                        hub.set_focused(*focused);
                    }
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
