//! Nexus shell (Tauri 2 — desktop and mobile).

mod commands;
mod i18n;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod integration;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod packaged;
#[cfg(target_os = "linux")]
mod sound;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod tray;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod updates;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod windows;

#[cfg(any(target_os = "android", target_os = "ios"))]
pub(crate) mod updates {
    use serde::Serialize;

    #[derive(Debug, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct UpdateInfo {
        pub version: String,
        pub current: String,
        pub notes: Option<String>,
        pub can_install: bool,
    }

    #[tauri::command]
    pub async fn check_update(
        _app: tauri::AppHandle,
        _core: tauri::State<'_, nexus_core::manager::Core>,
    ) -> Result<Option<UpdateInfo>, String> {
        Ok(None)
    }

    #[tauri::command]
    pub async fn install_update(
        _app: tauri::AppHandle,
        _core: tauri::State<'_, nexus_core::manager::Core>,
    ) -> Result<(), String> {
        Err("In-app updates are not supported on mobile".into())
    }
}

use nexus_core::events::{CaptureSource, CoreEvent};
use nexus_core::manager::{Core, CoreOptions, NewItem};
use nexus_core::settings::Settings;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

pub(crate) static QUITTING: AtomicBool = AtomicBool::new(false);
/// Started with `--background` / `--minimized` (autostart at login passes `--background`).
pub(crate) static STARTED_IN_BACKGROUND: AtomicBool = AtomicBool::new(false);

pub(crate) fn open_ui_route(app: &AppHandle, kind: &str, arg: Option<&str>) -> Result<(), String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        windows::open(app, kind, arg).map_err(|e| e.to_string())
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let route = match arg {
            Some(id) if !id.is_empty() => format!("#/{kind}/{id}"),
            _ => format!("#/{kind}"),
        };
        app.emit("mobile-route", route).map_err(|e| e.to_string())
    }
}

pub(crate) fn open_details_route(app: &AppHandle, id: &str) -> Result<(), String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        windows::open_details(app, id).map_err(|e| e.to_string())
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        app.emit("mobile-route", format!("#/details/{id}"))
            .map_err(|e| e.to_string())
    }
}

pub(crate) fn open_tools_route(app: &AppHandle, request: &serde_json::Value) -> Result<(), String> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        windows::open_tools(app, request).map_err(|e| e.to_string())
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let tab = match request.get("tab").and_then(|t| t.as_str()) {
            Some("shrink") => "shrink",
            _ => "convert",
        };
        let has_files = request
            .get("paths")
            .and_then(|p| p.as_array())
            .is_some_and(|p| !p.is_empty());
        let route = if has_files {
            format!("#/tools/{tab}/{}", encode_path(&request.to_string()))
        } else {
            format!("#/tools/{tab}")
        };
        app.emit("mobile-route", route).map_err(|e| e.to_string())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Linux: WebKitGTK picks its renderer itself (#36, #41, #44).
    limit_malloc_arenas();
    let args: Vec<String> = std::env::args().collect();

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let background = args
        .iter()
        .any(|a| a == "--background" || a == "--minimized")
        || (args.len() == 1 && packaged::started_by_startup_task());
    #[cfg(any(target_os = "android", target_os = "ios"))]
    let background = false;

    STARTED_IN_BACKGROUND.store(background, Ordering::Relaxed);

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _log_guard = init_logging();
    #[cfg(any(target_os = "android", target_os = "ios"))]
    let _log_guard = std::sync::Mutex::new(None::<tracing_appender::non_blocking::WorkerGuard>);

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        match nexus_core::platform::desktop_session() {
            Some(session) => {
                tracing::info!(%session, "Nexus {} starting", nexus_core::APP_VERSION)
            }
            None => tracing::info!("Nexus {} starting", nexus_core::APP_VERSION),
        }
        // Release builds have no console: make sure a panic always reaches the log file.
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            tracing::error!(
                "panic: {info}
{}",
                std::backtrace::Backtrace::force_capture()
            );
            default_hook(info);
        }));
    }

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
                let background = argv.iter().any(|a| a == "--background");
                handle_args(app, &argv);
                if !background && open_targets(&argv).is_empty() {
                    windows::show_main(app);
                }
            }))
            .plugin(tauri_plugin_updater::Builder::new().build())
            .plugin(tauri_plugin_process::init())
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec!["--background"]),
            ))
            .plugin({
                use tauri_plugin_window_state::StateFlags;
                let mut state = tauri_plugin_window_state::Builder::default()
                    .with_state_flags(
                        StateFlags::all() - StateFlags::VISIBLE - StateFlags::DECORATIONS,
                    )
                    .map_label(windows::state_label)
                    .with_filter(|label| {
                        label == "main"
                            || label == "details"
                            || windows::REMEMBER_POSITION.contains(&label)
                    });
                for kind in windows::REMEMBER_POSITION {
                    state = state.skip_initial_state(kind);
                }
                state.build()
            });
    }

    let app = builder
        .setup(move |app| {
            let handle = app.handle().clone();

            #[cfg(any(target_os = "android", target_os = "ios"))]
            {
                if std::env::var_os(nexus_core::paths::DATA_DIR_ENV).is_none()
                    && let Ok(dir) = app.path().app_data_dir()
                {
                    // SAFETY: single-threaded during Tauri setup before spawning Core workers.
                    unsafe { std::env::set_var(nexus_core::paths::DATA_DIR_ENV, &dir) };
                }
                if std::env::var_os(nexus_core::paths::DOWNLOAD_DIR_ENV).is_none() {
                    let candidates = [
                        Some(std::path::PathBuf::from("/storage/emulated/0/Download")),
                        app.path().download_dir().ok(),
                        app.path().app_data_dir().ok().map(|d| d.join("Downloads")),
                    ];
                    if let Some(dl) = candidates
                        .into_iter()
                        .flatten()
                        .find(|dir| nexus_core::paths::is_dir_writable(dir))
                    {
                        // SAFETY: single-threaded during Tauri setup before spawning Core workers.
                        unsafe { std::env::set_var(nexus_core::paths::DOWNLOAD_DIR_ENV, &dl) };
                    }
                }
                if let Ok(mut guard) = _log_guard.lock() {
                    *guard = init_logging();
                }
                tracing::info!("Nexus {} starting on mobile", nexus_core::APP_VERSION);
            }

            let options = CoreOptions {
                data_dir: nexus_core::paths::data_dir(),
                ipc: !cfg!(any(target_os = "android", target_os = "ios")),
                clipboard: !cfg!(any(target_os = "android", target_os = "ios")),
            };
            let core = tauri::async_runtime::block_on(Core::start(options))
                .map_err(|e| format!("Nexus failed to start: {e:#}"))?;
            app.manage(core.clone());

            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            tray::create(&handle)?;
            #[cfg(target_os = "macos")]
            mac_menu(&handle)?;

            spawn_event_forwarder(handle.clone(), core.clone());

            let settings = core.settings();

            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                if let Some(main) = app.get_webview_window("main") {
                    apply_window_material(&main, &settings);
                    windows::apply_zoom(&handle, settings.appearance.ui_zoom());
                    windows::restore_main(&handle, &main);
                    let show = settings.general.hide_tray_icon
                        || (!background && !settings.general.start_minimized);
                    if show && windows::SHOW_ON_CREATE {
                        let _ = main.show();
                    }
                    if show {
                        let w = main.clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                            if !w.is_visible().unwrap_or(true) {
                                let _ = w.show();
                            }
                        });
                    } else {
                        windows::update_dock(&handle, false);
                        windows::release_main_later(&handle);
                    }
                }
                std::thread::spawn(|| {
                    if let Err(e) = integration::register() {
                        tracing::warn!("native messaging registration failed: {e}");
                    }
                });
                let h = handle.clone();
                std::thread::spawn(move || integration::refresh_extension_copies(&h));
                handle_args(&handle, &args);
                core.arm_wake_timers();
                if settings.video.auto_update {
                    let c = core.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = c.ensure_tools().await {
                            tracing::warn!("video tools not ready: {e:#}");
                        }
                        let _ = c.update_ytdlp().await;
                    });
                }
            }

            #[cfg(any(target_os = "android", target_os = "ios"))]
            let _ = (&settings, &args, background);

            Ok(())
        })
        .on_window_event(|_window, _event| {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                use tauri::WindowEvent;
                let window = _window;
                let event = _event;
                if window.label() == "main"
                    && let WindowEvent::ThemeChanged(_) = event
                    && let Some(main) = window.app_handle().get_webview_window("main")
                {
                    apply_window_material(&main, &window.state::<Core>().settings());
                }
                if window.label() == "main"
                    && let WindowEvent::CloseRequested { api, .. } = event
                    && !QUITTING.load(Ordering::SeqCst)
                {
                    api.prevent_close();
                    if window.state::<Core>().settings().general.close_to_tray {
                        let _ = window.hide();
                        windows::update_dock(window.app_handle(), false);
                        windows::release_main_later(window.app_handle());
                    } else {
                        let app = window.app_handle().clone();
                        tauri::async_runtime::spawn(async move { quit(&app).await });
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::update_settings,
            commands::toggle_speed_limiter,
            commands::add_url,
            commands::get_capture,
            commands::confirm_capture,
            commands::cancel_capture,
            commands::reprobe_capture,
            commands::zip_contents,
            commands::extract_zip_file,
            commands::cancel_zip_file,
            commands::batch_from_pattern,
            commands::batch_from_text,
            commands::get_batch,
            commands::confirm_batch,
            commands::cancel_batch,
            commands::get_video,
            commands::open_video_url,
            commands::probe_video,
            commands::confirm_video,
            commands::video_file_exists,
            commands::set_pinned,
            commands::statistics,
            commands::clear_statistics,
            commands::missing_files,
            commands::remove_old_finished,
            commands::cancel_video,
            commands::add_stream,
            commands::inspect_torrent,
            commands::read_torrent_file,
            commands::add_torrent,
            commands::hf_context,
            commands::hf_repo,
            commands::hf_search,
            commands::hf_present,
            commands::hf_add,
            commands::media_inspect,
            commands::media_plan,
            commands::media_start,
            commands::media_cancel,
            commands::media_jobs,
            commands::media_clear,
            commands::open_tools,
            commands::open_file,
            commands::reveal_path,
            commands::start_items,
            commands::pause_items,
            commands::pause_all,
            commands::resume_all,
            commands::delete_items,
            commands::restore_items,
            commands::empty_trash,
            commands::remove_completed,
            commands::redownload,
            commands::update_item,
            commands::item_details,
            commands::open_item,
            commands::reveal_item,
            commands::start_file_drag,
            commands::open_path,
            commands::assign_to_queue,
            commands::move_to_folder,
            commands::move_in_queue,
            commands::upsert_queue,
            commands::delete_queue,
            commands::start_queue,
            commands::stop_queue,
            commands::next_schedule_runs,
            commands::cancel_post_action,
            commands::upsert_category,
            commands::delete_category,
            commands::grabber_projects,
            commands::start_grabber,
            commands::stop_grabber,
            commands::delete_grabber_project,
            commands::download_grabbed,
            commands::export_list,
            commands::import_list,
            commands::export_settings,
            commands::import_settings,
            commands::export_diagnostics,
            commands::tool_status,
            commands::ensure_tools,
            commands::update_ytdlp,
            commands::integration_status,
            commands::repair_integration,
            commands::extension_dir,
            commands::extension_folder,
            commands::open_browser,
            commands::open_extension_store,
            commands::play_sound,
            commands::extract_item,
            commands::read_sound_file,
            commands::open_details,
            commands::open_window,
            commands::toggle_mini,
            commands::dispose_window,
            commands::toggle_dropzone,
            commands::show_main,
            commands::main_window_starts_visible,
            commands::native_material,
            commands::app_run_id,
            commands::set_ui_language,
            commands::remove_deleted_files,
            commands::set_autostart,
            commands::quit_app,
            commands::free_space,
            commands::data_dir,
            commands::clipboard_read,
            commands::clipboard_write,
            updates::check_update,
            updates::install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Nexus");

    app.run(|_app, _event| {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            use tauri::RunEvent;
            let app = _app;
            let event = _event;
            if let RunEvent::ExitRequested { api, code, .. } = &event
                && code.is_none()
                && !QUITTING.load(Ordering::SeqCst)
            {
                api.prevent_exit();
            }
            #[cfg(target_os = "macos")]
            if let RunEvent::Reopen { .. } = &event {
                windows::show_main(app);
            }
            let _ = (app, event);
        }
    });
}

#[cfg(target_os = "macos")]
fn mac_menu(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    let menu = Menu::default(app)?;
    if let Some(first) = menu.items()?.into_iter().next()
        && let Some(sub) = first.as_submenu()
    {
        let show = MenuItem::with_id(app, "show-main", "Show Nexus", true, Some("CmdOrCtrl+0"))?;
        sub.insert(&show, 1)?;
        sub.insert(&PredefinedMenuItem::separator(app)?, 2)?;
    }
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        if event.id() == "show-main" {
            windows::show_main(app);
        }
    });
    Ok(())
}

/// Graceful exit: checkpoint every download, then quit.
pub async fn quit(app: &AppHandle) {
    if QUITTING.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(core) = app.try_state::<Core>() {
        if core.settings().downloads.continue_on_start {
            core.shutdown_for_restart().await;
        } else {
            core.shutdown().await;
        }
    }
    app.exit(0);
}

/// Apply settings that live in the shell (autostart, window material).
pub fn apply_shell_settings(app: &AppHandle, settings: &Settings) {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        use tauri_plugin_autostart::ManagerExt;
        let al = app.autolaunch();
        if let Some(enabled) = packaged::autostart_enabled() {
            if settings.general.launch_at_startup != enabled
                && let Some(Err(e)) = packaged::set_autostart(settings.general.launch_at_startup)
            {
                tracing::warn!("startup task: {e}");
            }
        } else if settings.general.launch_at_startup != al.is_enabled().unwrap_or(false) {
            let _ = if settings.general.launch_at_startup {
                al.enable()
            } else {
                al.disable()
            };
        }
        if let Some(main) = app.get_webview_window("main") {
            apply_window_material(&main, settings);
        }
        windows::apply_zoom(app, settings.appearance.ui_zoom());
        windows::update_dock(app, windows::main_is_open(app));
        tray::refresh(app);
        tray::sync_visibility(app, settings.general.hide_tray_icon);
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    let _ = (app, settings);
}

/// Whether the OS puts a material behind the window: Mica on Windows 11, vibrancy on macOS.
pub(crate) fn native_material_supported() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_build().is_none_or(|b| b >= 22000)
    }
    #[cfg(target_os = "macos")]
    {
        true
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

#[cfg(target_os = "windows")]
fn windows_build() -> Option<u32> {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .ok()?;
    key.get_value::<String, _>("CurrentBuildNumber")
        .ok()?
        .trim()
        .parse()
        .ok()
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn mica_dark(theme: nexus_core::settings::Theme, system: Option<tauri::Theme>) -> bool {
    match theme {
        nexus_core::settings::Theme::Light => false,
        nexus_core::settings::Theme::Dark => true,
        nexus_core::settings::Theme::System => !matches!(system, Some(tauri::Theme::Light)),
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn window_theme(theme: nexus_core::settings::Theme) -> Option<tauri::Theme> {
    match theme {
        nexus_core::settings::Theme::Light => Some(tauri::Theme::Light),
        nexus_core::settings::Theme::Dark => Some(tauri::Theme::Dark),
        nexus_core::settings::Theme::System => None,
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) fn apply_window_material(window: &tauri::WebviewWindow, settings: &Settings) {
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd) = window.hwnd() {
            use windows_sys::Win32::Graphics::Dwm::{
                DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
            };
            let pref = DWMWCP_ROUND;
            // SAFETY: valid window handle; the attribute value is a 4-byte enum.
            unsafe {
                DwmSetWindowAttribute(
                    hwnd.0 as _,
                    DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                    &pref as *const _ as *const core::ffi::c_void,
                    std::mem::size_of_val(&pref) as u32,
                );
            }
        }
        let _ = window.set_theme(window_theme(settings.appearance.theme));
        if settings.appearance.window_material {
            let dark = mica_dark(settings.appearance.theme, window.theme().ok());
            let _ = window_vibrancy::apply_mica(window, Some(dark));
        } else {
            let _ = window_vibrancy::clear_mica(window);
        }
    }
    #[cfg(target_os = "macos")]
    {
        use window_vibrancy::{NSVisualEffectMaterial, apply_vibrancy};
        if settings.appearance.window_material {
            let _ = apply_vibrancy(
                window,
                NSVisualEffectMaterial::UnderWindowBackground,
                None,
                Some(12.0),
            );
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (window, settings);
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn open_targets(argv: &[String]) -> Vec<String> {
    argv.iter()
        .skip(1)
        .filter(|a| !a.starts_with("--"))
        .filter(|a| {
            a.starts_with("magnet:")
                || a.contains("://")
                || a.to_ascii_lowercase().ends_with(".torrent")
        })
        .map(|a| local_path(a).unwrap_or_else(|| a.clone()))
        .collect()
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn local_path(arg: &str) -> Option<String> {
    if !arg.starts_with("file://") {
        return None;
    }
    let path = tauri::Url::parse(arg).ok()?.to_file_path().ok()?;
    Some(path.to_string_lossy().into_owned())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn handle_args(app: &AppHandle, argv: &[String]) {
    let core = app.state::<Core>().inner().clone();
    for target in open_targets(argv) {
        let is_torrent_file = target.to_ascii_lowercase().ends_with(".torrent")
            && std::path::Path::new(&target).exists();
        if is_torrent_file || target.starts_with("magnet:") {
            let _ = windows::open(app, "torrent", Some(&encode_path(&target)));
        } else {
            core.capture(
                NewItem {
                    url: target,
                    ..Default::default()
                },
                CaptureSource::Manual,
            );
        }
    }
}

fn limit_malloc_arenas() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only changes an allocator setting; it runs before any thread starts.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

fn release_free_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    std::thread::spawn(|| {
        // SAFETY: malloc_trim only returns free heap pages to the system.
        unsafe {
            libc::malloc_trim(0);
        }
    });
}

fn encode_path(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn spawn_event_forwarder(app: AppHandle, core: Core) {
    let mut rx = core.subscribe();
    tauri::async_runtime::spawn(async move {
        let mut was_active = None::<bool>;
        let mut last_tooltip = std::time::Instant::now();
        let mut opened_progress = std::collections::HashSet::<String>::new();
        let mut bursts = Bursts::default();
        loop {
            let event = match rx.recv().await {
                Ok(e) => e,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                    tracing::warn!("the windows missed {n} events; sending them the list again");
                    let _ = app.emit("core", &CoreEvent::ItemsAdded(core.bootstrap().items));
                    continue;
                }
                Err(_) => break,
            };
            side_effects(
                &app,
                &core,
                &event,
                &mut was_active,
                &mut last_tooltip,
                &mut opened_progress,
                &mut bursts,
            );
            let _ = app.emit("core", &event);
        }
    });
}

fn in_model_queue(item: &nexus_core::model::DownloadItem) -> bool {
    item.queue_id.as_deref() == Some(nexus_core::huggingface::QUEUE_ID)
}

#[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
const MAX_DOWNLOAD_WINDOWS: usize = 3;

#[derive(Default)]
struct Bursts {
    notes: Burst,
    #[cfg(target_os = "linux")]
    sound: Burst,
}

#[derive(Default)]
struct Burst {
    since: Option<std::time::Instant>,
    count: u32,
}

impl Burst {
    fn allow(&mut self, max: u32, window: std::time::Duration) -> bool {
        self.allow_at(std::time::Instant::now(), max, window)
    }

    fn allow_at(&mut self, now: std::time::Instant, max: u32, window: std::time::Duration) -> bool {
        match self.since {
            Some(t) if now.saturating_duration_since(t) < window => {
                if self.count >= max {
                    return false;
                }
                self.count += 1;
            }
            _ => {
                self.since = Some(now);
                self.count = 1;
            }
        }
        true
    }
}

const NOTES_PER_BURST: u32 = 3;
const NOTE_BURST: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn main_in_view(app: &AppHandle) -> bool {
    windows::main_is_open(app)
        && !app
            .get_webview_window("main")
            .is_some_and(|w| w.is_minimized().unwrap_or(false))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn maybe_open_progress_window(
    app: &AppHandle,
    settings: &Settings,
    opened_progress: &mut std::collections::HashSet<String>,
    item: &nexus_core::model::DownloadItem,
) {
    if item.status.is_active() {
        if settings.general.show_progress_window
            && !(settings.general.progress_window_in_background_only && main_in_view(app))
            && !in_model_queue(item)
            && !opened_progress.contains(&item.id)
            && windows::count(app, "progress") < MAX_DOWNLOAD_WINDOWS
        {
            opened_progress.insert(item.id.clone());
            if let Err(e) = windows::open_progress(app, &item.id) {
                tracing::error!("could not open the progress window: {e}");
            }
        }
    } else if opened_progress.remove(&item.id)
        && item.status == nexus_core::model::Status::Completed
    {
        windows::close_progress(app, &item.id);
    }
}

fn side_effects(
    app: &AppHandle,
    core: &Core,
    event: &CoreEvent,
    was_active: &mut Option<bool>,
    last_tooltip: &mut std::time::Instant,
    opened_progress: &mut std::collections::HashSet<String>,
    bursts: &mut Bursts,
) {
    let settings = core.settings();
    let notify = |title: &str, body: &str| {
        if settings.general.notifications {
            let title = i18n::tr(title, &[]);
            let _ = app.notification().builder().title(title).body(body).show();
        }
    };
    match event {
        CoreEvent::ItemsAdded(items) => {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            for item in items {
                maybe_open_progress_window(app, &settings, opened_progress, item);
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let _ = (items, &opened_progress);
        }
        CoreEvent::ItemUpdated(item) => {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            maybe_open_progress_window(app, &settings, opened_progress, item);
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let _ = item;
        }
        CoreEvent::CaptureRequested(info) => {
            if let Err(e) = open_ui_route(app, "capture", Some(&info.id)) {
                tracing::error!("could not open the Download File window: {e}");
                match core.confirm_capture_default(&info.id) {
                    Ok(name) => notify("Download added", &name),
                    Err(e) => tracing::error!("could not start captured download: {e:#}"),
                }
            }
        }
        CoreEvent::BatchRequested(info) => {
            if let Err(e) = open_ui_route(app, "batch", Some(&info.id)) {
                tracing::error!("could not open the Download Links window: {e}");
            }
        }
        CoreEvent::VideoRequested(info) => {
            if let Err(e) = open_ui_route(app, "video", Some(&info.id)) {
                tracing::error!("could not open the Download Video window: {e}");
            }
        }
        CoreEvent::Completed(item) => {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let can_open_dialog = settings.general.show_completion_dialog
                && windows::count(app, "complete") < MAX_DOWNLOAD_WINDOWS;
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let can_open_dialog = false;

            if in_model_queue(item) {
            } else if can_open_dialog {
                let _ = open_ui_route(app, "complete", Some(&item.id));
            } else if bursts.notes.allow(NOTES_PER_BURST, NOTE_BURST) {
                notify("Download complete", &item.file_name);
            }
        }
        CoreEvent::Failed(item) => {
            if bursts.notes.allow(NOTES_PER_BURST, NOTE_BURST) {
                notify(
                    "Download failed",
                    &format!(
                        "{}\n{}",
                        item.file_name,
                        item.error.clone().unwrap_or_default()
                    ),
                );
            }
        }
        CoreEvent::QueueFinished { name, .. } => notify(
            "Queue finished",
            &i18n::tr("{name} has no more downloads.", &[("name", name)]),
        ),
        CoreEvent::Notify { title, body } => notify(title, body),
        CoreEvent::LeftToBrowser { host } => notify(
            "Downloading in the browser",
            &i18n::tr(
                "{host} lets only a web browser download this file, so the browser is downloading it.",
                &[("host", host)],
            ),
        ),
        CoreEvent::OpenTorrent { source } => {
            if let Err(e) = open_ui_route(app, "torrent", Some(&encode_path(source))) {
                tracing::error!("could not open the Add torrent window: {e}");
            }
        }
        CoreEvent::OpenModel { source } => {
            let id = (!source.is_empty()).then(|| encode_path(source));
            if let Err(e) = open_ui_route(app, "model", id.as_deref()) {
                tracing::error!("could not open the model window: {e}");
            }
        }
        CoreEvent::MediaJob(job) => {
            use nexus_core::media::{JobState, MediaOp};
            let took = job.finished_at.zip(job.started_at).map(|(b, a)| b - a);
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            let looking = app
                .webview_windows()
                .values()
                .any(|w| w.is_focused().unwrap_or(false));
            #[cfg(any(target_os = "android", target_os = "ios"))]
            let looking = false;
            if took.is_some_and(|ms| ms >= 10_000) && !looking {
                let output = job
                    .output
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| job.name.clone());
                match (job.state, &job.op) {
                    (JobState::Done, MediaOp::Shrink { .. }) => {
                        notify("Smaller file ready", &output)
                    }
                    (JobState::Done, MediaOp::Zip) => notify("ZIP file ready", &output),
                    (JobState::Done, _) => notify("Conversion finished", &output),
                    (JobState::Failed, _) => notify("Conversion failed", &job.name),
                    _ => {}
                }
            }
        }
        #[cfg(target_os = "linux")]
        CoreEvent::PlaySound { kind } if settings.sounds.enabled => {
            if bursts.sound.allow(1, std::time::Duration::from_secs(1)) {
                sound::play(
                    kind,
                    &settings.sounds.complete_sound,
                    settings.sounds.volume,
                    settings
                        .sounds
                        .custom_file(kind, &settings.sounds.complete_sound)
                        .map(std::path::PathBuf::from),
                )
            }
        }
        CoreEvent::ShowMain => {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            windows::show_main(app);
        }
        CoreEvent::ExitRequested => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move { quit(&app).await });
        }
        CoreEvent::ClipboardUrls(urls) if settings.clipboard.monitor => {
            if !settings.clipboard.ask {
                match core.add_copied_links(urls) {
                    Ok(items) if !items.is_empty() => {
                        let mut names: Vec<&str> =
                            items.iter().take(3).map(|i| i.file_name.as_str()).collect();
                        if items.len() > 3 {
                            names.push("…");
                        }
                        notify("Added to the list", &names.join("\n"));
                    }
                    Ok(_) => {}
                    Err(e) => tracing::error!("could not add the copied links: {e:#}"),
                }
            } else if urls.len() == 1 {
                core.capture(
                    NewItem {
                        url: urls[0].clone(),
                        ..Default::default()
                    },
                    CaptureSource::Clipboard,
                );
            } else {
                let entries = urls
                    .iter()
                    .map(|u| nexus_core::events::BatchEntry {
                        url: u.clone(),
                        ..Default::default()
                    })
                    .collect();
                core.open_batch("Links from clipboard".into(), None, entries);
            }
        }
        CoreEvent::Progress(list) => {
            let active = list.len();
            let _speed: u64 = list.iter().map(|p| p.speed).sum();
            let is_active = active > 0;
            if *was_active != Some(is_active) || last_tooltip.elapsed().as_secs() >= 1 {
                if *was_active == Some(true) && !is_active {
                    release_free_memory();
                }
                #[cfg(not(any(target_os = "android", target_os = "ios")))]
                tray::update(app, active, _speed, *was_active != Some(is_active));
                *was_active = Some(is_active);
                *last_tooltip = std::time::Instant::now();
            }
        }
        _ => {}
    }
    if matches!(
        event,
        CoreEvent::Completed(_) | CoreEvent::Failed(_) | CoreEvent::ItemUpdated(_)
    ) {
        let active = core.active_count();
        if active == 0 && *was_active == Some(true) {
            release_free_memory();
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            tray::update(app, 0, 0, true);
            *was_active = Some(false);
        }
    }
}

fn init_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    use tracing_subscriber::{EnvFilter, fmt, prelude::*};
    let dir = nexus_core::paths::logs_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("nexus")
        .filename_suffix("log")
        .max_log_files(7)
        .build(&dir)
        .ok()?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_env("NEXUS_LOG").unwrap_or_else(|_| {
        EnvFilter::new(
            "info,nexus_core=info,nexus_engine=info,hyper=warn,reqwest=warn,librqbit=warn",
        )
    });
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(writer).with_ansi(false))
        .with(cfg!(debug_assertions).then(|| fmt::layer().with_writer(std::io::stderr)))
        .try_init();
    Some(guard)
}

#[cfg(test)]
mod tests {
    use super::{Burst, mica_dark};
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    use super::open_targets;
    use nexus_core::settings::Theme;
    use std::time::{Duration, Instant};

    #[test]
    fn a_burst_lets_out_only_the_first_few() {
        let mut b = Burst::default();
        let t = Instant::now();
        let w = Duration::from_secs(10);
        let sent = (0..500)
            .filter(|i| b.allow_at(t + Duration::from_millis(*i), 3, w))
            .count();
        assert_eq!(sent, 3);
        assert!(b.allow_at(t + Duration::from_secs(11), 3, w));
        assert!(b.allow_at(t + Duration::from_secs(12), 3, w));
    }

    #[test]
    fn mica_follows_the_theme() {
        assert!(!mica_dark(Theme::Light, Some(tauri::Theme::Dark)));
        assert!(mica_dark(Theme::Dark, Some(tauri::Theme::Light)));
        assert!(!mica_dark(Theme::System, Some(tauri::Theme::Light)));
        assert!(mica_dark(Theme::System, Some(tauri::Theme::Dark)));
        assert!(mica_dark(Theme::System, None), "unknown: dark, as before");
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn args(list: &[&str]) -> Vec<String> {
        std::iter::once("nexus")
            .chain(list.iter().copied())
            .map(String::from)
            .collect()
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn links_and_torrent_files_from_the_command_line() {
        assert_eq!(
            open_targets(&args(&[
                "--background",
                "magnet:?xt=urn:btih:abc",
                "https://example.com/a.zip",
                "notes.txt"
            ])),
            ["magnet:?xt=urn:btih:abc", "https://example.com/a.zip"]
        );
        assert_eq!(
            open_targets(&args(&["Linux ISO.torrent"])),
            ["Linux ISO.torrent"]
        );
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn a_file_url_becomes_a_path() {
        let (url, path) = if cfg!(windows) {
            (
                "file:///C:/Users/me/Linux%20ISO.torrent",
                r"C:\Users\me\Linux ISO.torrent",
            )
        } else {
            (
                "file:///home/me/Linux%20ISO.torrent",
                "/home/me/Linux ISO.torrent",
            )
        };
        assert_eq!(open_targets(&args(&[url])), [path]);
    }
}
