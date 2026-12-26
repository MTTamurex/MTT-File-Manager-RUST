#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

// NOTE: We deliberately do NOT export the NvOptimusEnablement /
// AmdPowerXpressRequestHighPerformance symbols here.  This binary is reused as
// the image / pdf / text viewer subprocess and forcing the discrete GPU at
// process start-up wakes the dGPU even when the graphics preference is
// `LowPower`, costing significant baseline RAM/VRAM per
// viewer window. The graphics preference is applied when creating each device,
// rather than forcing a dedicated GPU at process startup.

use eframe::egui;
use mtt_file_manager::app::{ImageViewerApp, StartupResources};
use std::path::PathBuf;
use std::time::{Instant, SystemTime};

mod shell_maintenance;

const APP_ID: &str = "mtt-file-manager";

fn cleanup_eframe_storage(app_id: &str) {
    let Some(mut storage_dir) = dirs::data_dir() else {
        return;
    };

    storage_dir.push(app_id);
    storage_dir.push("data");
    storage_dir.push("app.ron");

    if let Err(err) = std::fs::remove_file(&storage_dir) {
        if err.kind() != std::io::ErrorKind::NotFound {
            log::debug!(
                "[STARTUP] Failed to remove stale eframe storage at '{}': {}",
                storage_dir.display(),
                err
            );
        }
    }
}

/// Load application icon from embedded pre-sized 256x256 PNG bytes.
/// PERF: Uses a pre-sized asset to avoid the expensive CatmullRom resize at startup.
fn load_app_icon() -> Option<egui::IconData> {
    match image::load_from_memory(mtt_file_manager::embedded_assets::APP_ICON_256_PNG) {
        Ok(img) => {
            let rgba_image = img.to_rgba8();
            let (width, height) = (rgba_image.width(), rgba_image.height());
            let pixels = rgba_image.into_raw();

            Some(egui::IconData {
                rgba: pixels,
                width,
                height,
            })
        }
        Err(e) => {
            log::warn!("Failed to load embedded app icon: {}", e);
            None
        }
    }
}

/// Read startup-critical preferences with a single SQLite open before full app init.
fn read_early_preferences(keys: &[&str]) -> std::collections::HashMap<String, String> {
    let mut values = std::collections::HashMap::new();
    let Some(data_local_dir) = dirs::data_local_dir() else {
        return values;
    };
    let db_path = data_local_dir
        .join("MTT-File-Manager")
        .join("state")
        .join("app_state.db");
    if !db_path.exists() {
        return values;
    }
    let conn = rusqlite::Connection::open_with_flags(
        &db_path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok();
    let Some(conn) = conn else {
        return values;
    };

    let Ok(mut stmt) = conn.prepare("SELECT value FROM user_preferences WHERE key = ?") else {
        return values;
    };
    for key in keys {
        if let Ok(value) = stmt.query_row(rusqlite::params![key], |row| row.get::<_, String>(0)) {
            values.insert((*key).to_string(), value);
        }
    }
    values
}

/// Persist an "open in main app" request for the running main instance.
/// Used by the `--open-path` helper mode (spawned by child processes such as
/// the disk analyzer when they cannot message the main window directly).
/// Returns the process exit code.
fn write_pending_open_request(path: &str) -> i32 {
    use mtt_file_manager::app::operations::external_open;

    let Some(data_local_dir) = dirs::data_local_dir() else {
        log::error!("[OPEN-PATH] data_local_dir unavailable");
        return 1;
    };
    let db_path = data_local_dir
        .join("MTT-File-Manager")
        .join("state")
        .join("app_state.db");
    let conn = match rusqlite::Connection::open(&db_path) {
        Ok(conn) => conn,
        Err(error) => {
            log::error!("[OPEN-PATH] failed to open app_state.db: {error}");
            return 1;
        }
    };
    let value = external_open::encode_db_request(path);
    match conn.execute(
        "INSERT OR REPLACE INTO user_preferences (key, value) VALUES (?, ?)",
        rusqlite::params![external_open::PENDING_OPEN_REQUEST_KEY, value],
    ) {
        Ok(_) => {
            log::info!("[OPEN-PATH] pending open request persisted: {path}");
            0
        }
        Err(error) => {
            log::error!("[OPEN-PATH] failed to persist open request: {error}");
            1
        }
    }
}

#[cfg(target_os = "windows")]
fn start_temporary_startup_priority_boost() {
    use std::time::Duration;
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetPriorityClass, SetPriorityClass, ABOVE_NORMAL_PRIORITY_CLASS,
        PROCESS_CREATION_FLAGS,
    };

    const STARTUP_BOOST_DURATION: Duration = Duration::from_secs(4);

    let process = unsafe { GetCurrentProcess() };
    let original_priority = unsafe { GetPriorityClass(process) };
    if original_priority == 0 {
        log::warn!("[STARTUP] Failed to read process priority class; startup boost skipped");
        return;
    }

    if let Err(error) = unsafe { SetPriorityClass(process, ABOVE_NORMAL_PRIORITY_CLASS) } {
        log::warn!("[STARTUP] Failed to enable startup priority boost: {error}");
        return;
    }

    log::info!(
        "[STARTUP] Temporary process priority boost enabled duration_ms={}",
        STARTUP_BOOST_DURATION.as_millis()
    );

    let _ = std::thread::Builder::new()
        .name("startup-priority-restore".to_string())
        .spawn(move || {
            std::thread::sleep(STARTUP_BOOST_DURATION);
            let process = unsafe { GetCurrentProcess() };
            unsafe {
                if let Err(error) =
                    SetPriorityClass(process, PROCESS_CREATION_FLAGS(original_priority))
                {
                    log::warn!(
                        "[STARTUP] Failed to restore process priority after startup boost: {error}"
                    );
                } else {
                    log::info!("[STARTUP] Temporary process priority boost restored");
                }
            }
        });
}

#[cfg(not(target_os = "windows"))]
fn start_temporary_startup_priority_boost() {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StartupRenderer {
    Automatic,
    Vulkan,
    Glow,
}

impl StartupRenderer {
    fn label(self) -> &'static str {
        match self {
            Self::Automatic => "DirectX 12",
            Self::Vulkan => "Vulkan",
            Self::Glow => "Glow",
        }
    }
}

fn startup_renderers(preference: Option<&str>) -> &'static [StartupRenderer] {
    match preference {
        Some("vulkan") => &[StartupRenderer::Vulkan, StartupRenderer::Glow],
        Some("glow") => &[StartupRenderer::Glow],
        _ => &[
            StartupRenderer::Automatic,
            StartupRenderer::Vulkan,
            StartupRenderer::Glow,
        ],
    }
}

fn native_options_for_renderer(
    viewport: egui::ViewportBuilder,
    renderer: StartupRenderer,
    tuning: mtt_file_manager::gpu_backend::tuning::PresentTuning,
) -> eframe::NativeOptions {
    if renderer == StartupRenderer::Glow {
        log::info!("[STARTUP] Using Glow (OpenGL) renderer");
        return eframe::NativeOptions {
            viewport,
            renderer: eframe::Renderer::Glow,
            persist_window: false,
            ..Default::default()
        };
    }

    let preference = match renderer {
        StartupRenderer::Automatic => None,
        StartupRenderer::Vulkan => Some("vulkan"),
        StartupRenderer::Glow => unreachable!(),
    };
    let selected_backends = mtt_file_manager::gpu_backend::parse_renderer_preference(preference);
    let native_adapter_selector = mtt_file_manager::gpu_backend::adapter_selector(
        mtt_file_manager::gpu_backend::WGPU_REQUIRED_MAX_TEXTURE_DIMENSION_2D,
    );
    log::info!(
        "[STARTUP] Using Wgpu renderer. Attempt: {} -> backends: {:?}",
        renderer.label(),
        selected_backends
    );

    let mut wgpu_setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    wgpu_setup.instance_descriptor.backends = selected_backends;
    wgpu_setup
        .instance_descriptor
        .backend_options
        .dx12
        .presentation_system = tuning.dx12_presentation_system();
    wgpu_setup.power_preference = eframe::wgpu::PowerPreference::None;
    wgpu_setup.native_adapter_selector = native_adapter_selector;
    wgpu_setup.device_descriptor = std::sync::Arc::new(move |adapter| {
        use eframe::wgpu::{Backend, DeviceType, MemoryHints};
        let info = adapter.get_info();
        let memory_hints = match (info.backend, info.device_type, tuning.memory_hints()) {
            // Smaller heaps can be released independently after thumbnail churn.
            // This controls allocation granularity, not total texture capacity.
            (Backend::Dx12, DeviceType::DiscreteGpu, MemoryHints::MemoryUsage) => {
                MemoryHints::Manual {
                    suballocated_device_memory_block_size: (8 << 20)..(16 << 20),
                }
            }
            (_, _, hints) => hints,
        };
        eframe::wgpu::DeviceDescriptor {
            label: Some("mtt-file-manager wgpu device"),
            required_features: eframe::wgpu::Features::default(),
            required_limits: eframe::wgpu::Limits {
                max_texture_dimension_2d:
                    mtt_file_manager::gpu_backend::WGPU_REQUIRED_MAX_TEXTURE_DIMENSION_2D,
                // DX12 allocates the entire descriptor heap at device creation.
                // egui uses one resource view per texture; leave ample headroom
                // over the two 1,500-entry caches for icons and in-flight frames.
                max_non_sampler_bindings: if info.backend == Backend::Dx12 {
                    65_536
                } else {
                    eframe::wgpu::Limits::default().max_non_sampler_bindings
                },
                ..eframe::wgpu::Limits::default()
            },
            memory_hints,
            ..Default::default()
        }
    });

    eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Wgpu,
        persist_window: false,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            surface: tuning.surface_config(),
            release_unused_adapters: selected_backends == eframe::wgpu::Backends::DX12,
            #[cfg(windows)]
            native_adapter_candidates: (selected_backends == eframe::wgpu::Backends::DX12)
                .then_some(mtt_file_manager::gpu_backend::dx12::candidates),
            wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(wgpu_setup),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn run_main_app_attempt(
    viewport: egui::ViewportBuilder,
    renderer: StartupRenderer,
    startup_folder: Option<PathBuf>,
    resources: &mut Option<StartupResources>,
) -> (eframe::Result<()>, bool) {
    let tuning = mtt_file_manager::gpu_backend::tuning::PresentTuning::from_env();
    log::info!("[STARTUP] GPU present tuning: {}", tuning.summary());
    let app_started = std::rc::Rc::new(std::cell::Cell::new(false));
    let app_started_in_creator = std::rc::Rc::clone(&app_started);
    let options = native_options_for_renderer(viewport, renderer, tuning);
    let run = move || {
        eframe::run_native(
            "MTT File Manager",
            options,
            Box::new(move |cc| {
                app_started_in_creator.set(true);
                ImageViewerApp::trace_startup_memory("graphics-ready");
                log::info!(
                    "[STARTUP-TIMELINE] graphics ready, app init begins t_ms={}",
                    mtt_file_manager::app::startup_timeline::elapsed_ms()
                );
                let app_new_start = Instant::now();
                let app = ImageViewerApp::new_with_startup_resources(
                    cc,
                    startup_folder,
                    resources
                        .take()
                        .expect("only one renderer can create the app"),
                );
                log::info!(
                    "[STARTUP] ImageViewerApp initialization elapsed_ms={}",
                    app_new_start.elapsed().as_millis()
                );
                Ok(Box::new(app))
            }),
        )
    };
    // Every window this event loop creates (root and child viewports) presents
    // through the same DX12 DirectComposition swapchain kind.
    let result =
        if renderer == StartupRenderer::Automatic && tuning.dx12_without_redirection_bitmap() {
            winit::platform::windows::with_direct_composition_window(run)
        } else {
            run()
        };
    (result, app_started.get())
}

fn run_main_app_with_fallback(
    viewport: &egui::ViewportBuilder,
    preference: Option<&str>,
    startup_folder: Option<PathBuf>,
) -> (eframe::Result<()>, bool) {
    let renderers = startup_renderers(preference);
    // Start only after helper dispatch and instance handoff. Renderer failures
    // before the creation callback leave the same resources for the next try.
    let mut resources = Some(StartupResources::start());
    for (index, renderer) in renderers.iter().copied().enumerate() {
        let (result, app_started) = run_main_app_attempt(
            viewport.clone(),
            renderer,
            startup_folder.clone(),
            &mut resources,
        );
        match result {
            Ok(()) => return (Ok(()), app_started),
            Err(error) if !app_started && index + 1 < renderers.len() => {
                log::error!(
                    "[STARTUP] {} initialization failed: {}. Trying {}.",
                    renderer.label(),
                    error,
                    renderers[index + 1].label()
                );
            }
            Err(error) => return (Err(error), app_started),
        }
    }

    unreachable!("startup renderer list is never empty")
}

fn main() -> eframe::Result<()> {
    mtt_file_manager::app::startup_timeline::start();
    shell_maintenance::run_if_requested();
    let startup_start = Instant::now();
    // SEC: Remove the current working directory from the default DLL search order.
    // Prevents DLL planting attacks (e.g. malicious pdfium.dll or libmpv-2.dll in CWD).
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::System::LibraryLoader::SetDefaultDllDirectories;
        use windows::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
        if let Err(error) = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) {
            log::warn!(
                "DLL search hardening failed: {} (process continues with reduced hardening)",
                error
            );
        }
    }

    // The rendering helper receives its input only through the private pipe.
    let mut render_args = std::env::args_os().skip(1);
    if render_args
        .next()
        .is_some_and(|arg| arg == mtt_file_manager::infrastructure::render_helper::HELPER_FLAG)
    {
        if render_args.next().is_some() {
            std::process::exit(87);
        }
        std::process::exit(mtt_file_manager::infrastructure::render_helper::run_helper());
    }

    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == mtt_file_manager::infrastructure::mpv_thumbnails::HELPER_FLAG)
    {
        std::process::exit(mtt_file_manager::infrastructure::mpv_thumbnails::run_helper());
    }

    // Dispatch the elevated helper before opening preferences or diagnostic logs.
    let mut helper_args = std::env::args_os().skip(1);
    let helper_flag = helper_args.next();
    if helper_flag.as_ref().is_some_and(|arg| {
        arg == mtt_file_manager::infrastructure::windows::command_prompt::HELPER_FLAG
    }) {
        let code =
            mtt_file_manager::infrastructure::windows::command_prompt::run_helper(helper_args);
        std::process::exit(code);
    }
    if helper_flag.is_some_and(|arg| {
        arg == mtt_file_manager::infrastructure::windows::folder_access::HELPER_FLAG
    }) {
        let code =
            mtt_file_manager::infrastructure::windows::folder_access::run_helper(helper_args);
        std::process::exit(code);
    }

    // When running without a console (installed binary launched from shortcut),
    // reduce the default log level. Background worker threads continuously emit
    // log::info! which formats a String and acquires the global Stderr mutex.
    // With no real console the write fails instantly, so workers cycle through
    // alloc→lock→fail→unlock→free extremely fast, creating heavy heap-allocator
    // contention with the UI thread and causing scroll stutter.
    // Raising the floor to `warn` eliminates the vast majority of those
    // allocations while preserving actionable diagnostics.
    #[cfg(target_os = "windows")]
    let default_filter =
        if mtt_file_manager::infrastructure::diagnostic_logger::has_stderr_console() {
            "warn,wgpu_hal::vulkan::conv=error,mtt_file_manager=info"
        } else {
            "warn,wgpu_hal::vulkan::conv=error,mtt_file_manager=warn"
        };
    #[cfg(not(target_os = "windows"))]
    let default_filter = "warn,mtt_file_manager=info";

    let mut log_builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(default_filter));
    log_builder.format_timestamp_millis();
    let console_logger = log_builder.build();

    // Diagnostic mode uses the same default verbosity as the console runner,
    // independently of whether this GUI process has a console attached. It
    // remains dormant unless the user has enabled diagnostic mode.
    let mut diagnostic_builder = env_logger::Builder::from_env(
        env_logger::Env::default()
            .default_filter_or("warn,wgpu_hal::vulkan::conv=error,mtt_file_manager=info"),
    );
    let diagnostic_filter = diagnostic_builder.build();
    mtt_file_manager::infrastructure::diagnostic_logger::init(console_logger, diagnostic_filter)
        .expect("global logger should initialize exactly once");

    let early_prefs_start = Instant::now();
    let early_prefs = read_early_preferences(&[
        mtt_file_manager::infrastructure::diagnostic_logger::DIAGNOSTIC_MODE_KEY,
        mtt_file_manager::infrastructure::diagnostic_logger::DIAGNOSTIC_MODE_ENABLED_AT_KEY,
        "gpu_backend",
    ]);
    let early_prefs_elapsed_ms = early_prefs_start.elapsed().as_millis();

    let diagnostic_mode_requested = early_prefs
        .get(mtt_file_manager::infrastructure::diagnostic_logger::DIAGNOSTIC_MODE_KEY)
        .map(String::as_str)
        .map(|value| value == "true")
        .unwrap_or(false);
    let diagnostic_enabled_at =
        mtt_file_manager::infrastructure::diagnostic_logger::parse_enabled_at_preference(
            early_prefs
                .get(mtt_file_manager::infrastructure::diagnostic_logger::DIAGNOSTIC_MODE_ENABLED_AT_KEY)
                .map(String::as_str),
        )
        .or_else(|| diagnostic_mode_requested.then_some(SystemTime::now()));
    let diagnostic_mode_active = diagnostic_mode_requested
        && !mtt_file_manager::infrastructure::diagnostic_logger::is_preference_expired(
            diagnostic_enabled_at,
            SystemTime::now(),
        );
    if diagnostic_mode_active {
        if let Some(enabled_since) = diagnostic_enabled_at {
            match mtt_file_manager::infrastructure::diagnostic_logger::enable_file_logging_with_since(
                enabled_since,
            ) {
                Ok(_) => {
                    log::info!("[DIAGNOSTIC] Diagnostic mode active during startup");
                    mtt_file_manager::infrastructure::diagnostic_logger::diag_info(
                        "startup",
                        "diagnostic_mode_restored",
                        &[mtt_file_manager::infrastructure::diagnostic_logger::field_label(
                            "source",
                            "startup_preference",
                        )],
                    );
                }
                Err(error) => {
                    log::error!(
                        "[DIAGNOSTIC] Failed to activate diagnostic file logging during startup: {}",
                        error
                    );
                }
            }
        }
    }

    log::info!(
        "[STARTUP] logger initialized elapsed_ms={}",
        startup_start.elapsed().as_millis()
    );
    log::info!(
        "[STARTUP] early preferences loaded count={} elapsed_ms={}",
        early_prefs.len(),
        early_prefs_elapsed_ms
    );

    // Dark-mode opt-in must happen before any window is created: child
    // processes launched by the file manager inherit this app mode on
    // Windows 10, which is what makes egui apps follow the system theme.
    #[cfg(target_os = "windows")]
    mtt_file_manager::infrastructure::windows::app_theme::init_windows_dark_mode();

    {
        use mtt_file_manager::infrastructure::windows::default_file_manager;
        if default_file_manager::migrate_legacy_registration().is_err() {
            log::error!("[DEFAULT-FILE-MANAGER] Could not migrate legacy folder registration");
        }
    }

    // Standalone dedicated image viewer mode (separate process).
    let mut startup_folder = None;
    let mut args = std::env::args_os();
    let _exe = args.next();
    if let Some(flag) = args.next() {
        let flag_str = flag.to_string_lossy();
        if flag_str.eq_ignore_ascii_case("--detach-tab")
            || flag_str.eq_ignore_ascii_case("--restore-instance")
        {
            let port = args
                .next()
                .and_then(|value| value.to_str()?.parse::<u16>().ok());
            let token = args.next();
            let received = port.zip(token.as_ref()).is_some_and(|(port, token)| {
                if flag_str.eq_ignore_ascii_case("--restore-instance") {
                    mtt_file_manager::app::instance_sessions::receive_startup(
                        port,
                        &token.to_string_lossy(),
                    )
                    .is_ok()
                } else {
                    mtt_file_manager::app::tab_transfer::receive_startup(
                        port,
                        &token.to_string_lossy(),
                    )
                    .is_ok()
                }
            });
            if !received {
                log::error!("[TAB-TRANSFER] Invalid or expired transfer");
                return Ok(());
            }
        }
        if flag_str.eq_ignore_ascii_case("--set-volume-label") {
            let Some(drive_path) = args.next() else {
                log::error!("[VOLUME-RENAME] missing drive path argument");
                std::process::exit(2);
            };
            let Some(new_label) = args.next() else {
                log::error!("[VOLUME-RENAME] missing label argument");
                std::process::exit(2);
            };

            let exit_code =
                mtt_file_manager::infrastructure::windows::run_elevated_volume_rename_helper(
                    &PathBuf::from(drive_path),
                    &new_label.to_string_lossy(),
                );
            std::process::exit(exit_code);
        }
        if flag_str.eq_ignore_ascii_case("--image-viewer") {
            if let Some(path_arg) = args.next() {
                return mtt_file_manager::image_viewer::run_standalone(PathBuf::from(path_arg));
            }

            log::error!("[IMAGE-VIEWER] missing path argument for --image-viewer");
            return Ok(());
        }
        if flag_str.eq_ignore_ascii_case("--pdf-viewer") {
            if let Some(path_arg) = args.next() {
                return mtt_file_manager::pdf_viewer::run_standalone(PathBuf::from(path_arg));
            }

            log::error!("[PDF-VIEWER] missing path argument for --pdf-viewer");
            return Ok(());
        }
        if flag_str.eq_ignore_ascii_case("--text-viewer") {
            if let Some(path_arg) = args.next() {
                return mtt_file_manager::text_viewer::run_standalone(PathBuf::from(path_arg));
            }

            log::error!("[TEXT-VIEWER] missing path argument for --text-viewer");
            return Ok(());
        }
        if flag_str.eq_ignore_ascii_case("--docx-viewer") {
            if let Some(path_arg) = args.next() {
                return mtt_file_manager::docx_viewer::run_standalone(PathBuf::from(path_arg));
            }

            log::error!("[DOCX-VIEWER] missing path argument for --docx-viewer");
            return Ok(());
        }
        if flag_str.eq_ignore_ascii_case("--xlsx-viewer") {
            if let Some(path_arg) = args.next() {
                return mtt_file_manager::xlsx_viewer::run_standalone(PathBuf::from(path_arg));
            }

            log::error!("[XLSX-VIEWER] missing path argument for --xlsx-viewer");
            return Ok(());
        }
        if flag_str.eq_ignore_ascii_case("--disk-analyzer") {
            if let Some(letter_arg) = args.next() {
                let letter_arg = letter_arg.to_string_lossy();
                if let Some(letter) = letter_arg
                    .chars()
                    .next()
                    .filter(|c| c.is_ascii_alphabetic())
                {
                    return mtt_file_manager::disk_analyzer::run_standalone(
                        letter.to_ascii_uppercase(),
                    );
                }
                log::error!("[DISK-ANALYZER] invalid drive argument: {letter_arg}");
                return Ok(());
            }

            log::error!("[DISK-ANALYZER] missing drive argument for --disk-analyzer");
            return Ok(());
        }
        if flag_str.eq_ignore_ascii_case("--open-path") {
            let Some(path_arg) = args.next() else {
                log::error!("[OPEN-PATH] missing path argument for --open-path");
                std::process::exit(2);
            };
            let exit_code = write_pending_open_request(&path_arg.to_string_lossy());
            std::process::exit(exit_code);
        }
        if flag_str.eq_ignore_ascii_case("--open-folder")
            || flag_str.eq_ignore_ascii_case("--open-network-location")
        {
            let Some(path_arg) = args.next() else {
                log::error!("[OPEN-FOLDER] missing path argument for --open-folder");
                std::process::exit(2);
            };
            // Shell commands append `\.` to protect trailing backslashes from
            // Windows argument quoting. Normalize components without disk I/O.
            let path: PathBuf = PathBuf::from(path_arg).components().collect();
            use mtt_file_manager::infrastructure::windows::default_file_manager;
            let path = if flag_str.eq_ignore_ascii_case("--open-network-location") {
                match default_file_manager::resolve_network_location_open_target(&path) {
                    Some(target) => target,
                    None => {
                        if default_file_manager::open_network_location_in_explorer(&path).is_err() {
                            log::warn!(
                                "[OPEN-NETWORK-LOCATION] Native fallback could not be launched"
                            );
                        }
                        return Ok(());
                    }
                }
            } else {
                path
            };
            if !default_file_manager::is_supported_folder_target(&path) {
                log::error!("[OPEN-FOLDER] Unsupported folder target");
                return Ok(());
            }
            startup_folder = Some(path);
        }
        if flag_str.eq_ignore_ascii_case("--video-player") {
            if let Some(path_arg) = args.next() {
                let mut position: f64 = 0.0;
                let mut volume: f32 = 1.0;
                let mut optical_disc = false;
                // Parse optional playback arguments.
                while let Some(opt) = args.next() {
                    let opt_str = opt.to_string_lossy().to_string();
                    if opt_str.eq_ignore_ascii_case("--position") {
                        if let Some(val) = args.next() {
                            position = val.to_string_lossy().parse().unwrap_or(0.0);
                        }
                    } else if opt_str.eq_ignore_ascii_case("--volume") {
                        if let Some(val) = args.next() {
                            volume = val.to_string_lossy().parse().unwrap_or(1.0);
                        }
                    } else if opt_str.eq_ignore_ascii_case("--optical-disc") {
                        optical_disc = true;
                    }
                }
                if optical_disc {
                    return mtt_file_manager::video_player::run_standalone_optical_disc(
                        PathBuf::from(path_arg),
                        volume,
                    );
                }
                return mtt_file_manager::video_player::run_standalone(
                    PathBuf::from(path_arg),
                    position,
                    volume,
                );
            }

            log::error!("[VIDEO-PLAYER] missing path argument for --video-player");
            return Ok(());
        }
    }

    // Serialize main-app startup until its native message receiver is ready.
    // Standalone viewers and helper modes have already returned above.
    let startup_lock =
        mtt_file_manager::infrastructure::windows::app_instances::StartupLock::acquire()
            .map_err(|error| eframe::Error::AppCreation(Box::new(error)))?;
    // Reuse Explorer's existing new-tab behavior, but only after any concurrent
    // startup has published a window with a ready message receiver.
    if let Some(path) = &startup_folder {
        if mtt_file_manager::disk_analyzer::open_in_main::try_send_open_folder_to_main_app(
            &path.to_string_lossy(),
        ) {
            return Ok(());
        }
    }
    let instance_prefs = read_early_preferences(&[
        mtt_file_manager::infrastructure::windows::app_instances::ALLOW_MULTIPLE_INSTANCES_KEY,
        mtt_file_manager::app::instance_sessions::KEY,
        "startup_location",
        mtt_file_manager::app::startup_font_prefetch::PREFERENCE_KEY,
    ]);
    use mtt_file_manager::infrastructure::windows::app_instances;
    if !app_instances::allows_multiple_instances(
        instance_prefs
            .get(app_instances::ALLOW_MULTIPLE_INSTANCES_KEY)
            .map(String::as_str),
    ) {
        if let Some(hwnd) = app_instances::find_main_window() {
            if !app_instances::restore_main_window(hwnd) {
                log::warn!(
                    "[INSTANCES] Existing instance did not respond; no duplicate was opened"
                );
            }
            return Ok(());
        }
    }
    if startup_folder.is_none() {
        mtt_file_manager::app::instance_sessions::prepare_startup(
            instance_prefs
                .get(mtt_file_manager::app::instance_sessions::KEY)
                .map(String::as_str),
            instance_prefs.get("startup_location").map(String::as_str),
            app_instances::allows_multiple_instances(
                instance_prefs
                    .get(app_instances::ALLOW_MULTIPLE_INSTANCES_KEY)
                    .map(String::as_str),
            ) && app_instances::find_main_window().is_none(),
        );
    }
    startup_lock.hold_until_window_ready();

    log::info!("MTT File Manager starting");
    start_temporary_startup_priority_boost();
    // Load fonts while the GPU device and window are being created.
    ImageViewerApp::trace_startup_memory("before-font-prefetch");
    mtt_file_manager::app::startup_font_prefetch::start(
        instance_prefs
            .get(mtt_file_manager::app::startup_font_prefetch::PREFERENCE_KEY)
            .cloned()
            .unwrap_or_default(),
    );

    // Initialize codec name cache (queries Windows Registry on-demand)
    mtt_file_manager::infrastructure::windows::codec_registry::init_codec_cache();

    // Load application icon
    let icon_start = Instant::now();
    let icon_data = load_app_icon();
    log::info!(
        "[STARTUP] app icon loaded present={} elapsed_ms={}",
        icon_data.is_some(),
        icon_start.elapsed().as_millis()
    );

    // We manage preferences ourselves and force-kill on exit to avoid the
    // OneDrive/cldflt zombie-process hang. That makes eframe's RON storage
    // both unnecessary and prone to truncation, so clear it before startup.
    cleanup_eframe_storage(APP_ID);

    // 3-STAGE STARTUP: Start hidden and small (NOT maximized here)
    let mut viewport = egui::ViewportBuilder::default()
        .with_visible(false) // Start hidden
        .with_maximized(false) // NOT maximized at creation
        .with_inner_size([800.0, 600.0]) // Small initial size (will be maximized in update)
        .with_min_inner_size([800.0, 520.0])
        .with_title("MTT File Manager")
        // Enable floating tab previews and optional window effects. The root
        // swapchain remains opaque by default (vendor/egui-wgpu/PATCHES.md).
        .with_transparent(
            mtt_file_manager::gpu_backend::tuning::PresentTuning::from_env()
                .main_window_transparent,
        )
        .with_app_id(APP_ID)
        .with_decorations(false) // Borderless window - resize handled by native subclass
        .with_resizable(true); // Enable resize (handled by WM_NCHITTEST subclass)

    // Set window icon if loaded successfully
    if let Some(icon) = icon_data {
        viewport = viewport.with_icon(icon);
    }

    // Read user's GPU backend preference (before eframe init).
    let gpu_backend_pref =
        early_prefs
            .get("gpu_backend")
            .cloned()
            .map(|pref| match pref.as_str() {
                "dx12" => "auto".to_string(),
                "gl" => "glow".to_string(),
                _ => pref,
            });
    log::info!(
        "[STARTUP] native options ready elapsed_ms={}",
        startup_start.elapsed().as_millis()
    );

    let (result, app_started) =
        run_main_app_with_fallback(&viewport, gpu_backend_pref.as_deref(), startup_folder);

    // Belt-and-suspenders: if eframe returned (window closed) but the process
    // is still alive (background threads stuck in kernel), force-kill immediately.
    // handle_exit() normally calls std::process::exit(0), so this path is only
    // reached if something bypassed it.
    #[cfg(target_os = "windows")]
    if app_started {
        let exit_code = u32::from(result.is_err());
        let _ = std::thread::spawn(
            mtt_file_manager::infrastructure::windows::cancel_pending_io_on_current_process_threads,
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
        mtt_file_manager::infrastructure::windows::terminate_current_process(exit_code);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::{native_options_for_renderer, startup_renderers, StartupRenderer};

    #[test]
    fn automatic_renderer_has_vulkan_and_glow_fallbacks() {
        assert_eq!(
            startup_renderers(Some("auto")),
            &[
                StartupRenderer::Automatic,
                StartupRenderer::Vulkan,
                StartupRenderer::Glow,
            ]
        );
        assert_eq!(startup_renderers(None), startup_renderers(Some("auto")));
    }

    #[test]
    fn explicit_renderer_only_falls_back_to_more_compatible_options() {
        assert_eq!(
            startup_renderers(Some("vulkan")),
            &[StartupRenderer::Vulkan, StartupRenderer::Glow]
        );
        assert_eq!(startup_renderers(Some("glow")), &[StartupRenderer::Glow]);
    }

    #[test]
    fn main_renderer_selects_the_display_gpu_on_both_backends() {
        for renderer in [StartupRenderer::Automatic, StartupRenderer::Vulkan] {
            let options = native_options_for_renderer(
                eframe::egui::ViewportBuilder::default(),
                renderer,
                mtt_file_manager::gpu_backend::tuning::PresentTuning::default(),
            );
            let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = options.wgpu_options.wgpu_setup
            else {
                panic!("main renderer must create a graphics setup");
            };
            assert_eq!(setup.power_preference, eframe::wgpu::PowerPreference::None);
            assert_eq!(
                options.wgpu_options.release_unused_adapters,
                setup.instance_descriptor.backends == eframe::wgpu::Backends::DX12
            );
            #[cfg(windows)]
            assert_eq!(
                options.wgpu_options.native_adapter_candidates.is_some(),
                renderer == StartupRenderer::Automatic
            );
            assert_eq!(
                setup.instance_descriptor.backends,
                if renderer == StartupRenderer::Vulkan {
                    eframe::wgpu::Backends::VULKAN
                } else {
                    mtt_file_manager::gpu_backend::parse_renderer_preference(None)
                }
            );
            #[cfg(target_os = "windows")]
            assert!(setup.native_adapter_selector.is_some());
        }
    }
}
