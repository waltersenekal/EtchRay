// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod art;
mod build_info;
mod camera;
mod canvas;
mod commands;
mod units;
mod upload;
mod device;
mod device_wizard;
mod desktop;
mod diagnostics;
mod dialogs;
mod editbar;
mod external;
mod farm;
mod grbl_config;
mod icons;
mod keep_awake;
mod toolbar;
mod tools;
mod update;
mod laser;
mod mcp;
mod panels;
mod params;
mod pixscan;
mod printcut;
mod queue;
mod recovery;
mod remote;
mod share;
mod startup;
mod tips;

/// Where crash reports go: next to the saved settings (%APPDATA%\EtchRay\data on Windows).
fn crash_log_path() -> std::path::PathBuf {
    eframe::storage_dir("EtchRay").unwrap_or_else(std::env::temp_dir).join("crash.log")
}

/// Appends `text` to the crash log and shows it in a message box. A release build has no console,
/// so without this a failure at startup would close the program without a word.
fn report(title: &str, text: &str) {
    let path = crash_log_path();
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")));
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let entry = format!("--- EtchRay {} (unix time {stamp})\n{title}\n{text}\n\n", env!("CARGO_PKG_VERSION"));
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| std::io::Write::write_all(&mut f, entry.as_bytes()));
    eprintln!("{title}: {text}");
    startup::note(&format!("{title} (details in {})", path.display()));
    startup::message_box("EtchRay", &format!("{title}\n\n{text}\n\nThis was saved to:\n{}", path.display()), false, false);
}

/// Picks a graphics adapter for the DirectX 12 / Vulkan renderer, refusing software ones
/// (Windows' "Microsoft Basic Render Driver" draws every frame on the processor, which makes
/// EtchRay use most of a core). With no hardware adapter the renderer fails to start, and
/// EtchRay tries OpenGL, which usually reaches the graphics chip through its own driver.
fn hardware_adapter(adapters: &[eframe::wgpu::Adapter], surface: Option<&eframe::wgpu::Surface<'_>>) -> Result<eframe::wgpu::Adapter, String> {
    use eframe::wgpu::DeviceType;
    let rank = |t: DeviceType| match t {
        DeviceType::DiscreteGpu => 0,
        DeviceType::IntegratedGpu => 1,
        DeviceType::VirtualGpu | DeviceType::Other => 2,
        DeviceType::Cpu => 3,
    };
    adapters
        .iter()
        .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
        .filter(|a| a.get_info().device_type != DeviceType::Cpu)
        .min_by_key(|a| rank(a.get_info().device_type))
        .cloned()
        .ok_or_else(|| {
            let found: Vec<String> = adapters.iter().map(|a| format!("{} ({:?})", a.get_info().name, a.get_info().device_type)).collect();
            format!("no hardware graphics adapter for DirectX 12 / Vulkan (found: {})", if found.is_empty() { "none".into() } else { found.join(", ") })
        })
}

/// `software_ok` lets the DirectX 12 / Vulkan renderer use a software adapter (the last resort).
fn options(renderer: eframe::Renderer, persist_window: bool, software_ok: bool) -> eframe::NativeOptions {
    // Drawn by build.rs.
    let icon = eframe::egui::IconData { rgba: include_bytes!(concat!(env!("OUT_DIR"), "/icon-256.rgba")).to_vec(), width: 256, height: 256 };
    // Wayland has no way for a window to carry its own icon: the compositor looks up the icon of
    // the .desktop file whose name matches this app id (`--install-desktop` writes it). It is the
    // same id as CFBundleIdentifier on macOS.
    // eframe names its state folder after the app id, so pin it to where it has always been and
    // settings, window position and recovery files stay together in one place.
    let persistence_path = eframe::storage_dir("EtchRay").map(|dir| dir.join("app.ron"));
    let selector: Option<eframe::egui_wgpu::NativeAdapterSelectorMethod> = if software_ok { None } else { Some(std::sync::Arc::new(hardware_adapter)) };
    eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("EtchRay")
            .with_icon(icon)
            .with_app_id(desktop::APP_ID)
            .with_inner_size([1500.0, 950.0])
            .with_min_inner_size([1000.0, 650.0])
            .with_drag_and_drop(true),
        persistence_path,
        renderer,
        persist_window,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(eframe::egui_wgpu::WgpuSetupCreateNew {
                native_adapter_selector: selector,
                ..eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle()
            }),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn run(renderer: eframe::Renderer, persist_window: bool, software_ok: bool) -> eframe::Result {
    startup::note(&format!("opening the window ({renderer:?} renderer{})", if software_ok { ", software drawing allowed" } else { "" }));
    eframe::run_native(
        "EtchRay",
        options(renderer, persist_window, software_ok),
        Box::new(|cc| {
            startup::note("window created; loading settings and fonts");
            let app = app::EtchRayApp::new(cc);
            startup::note("ready");
            Ok(Box::new(app))
        }),
    )
}

fn main() {
    // `--install-desktop` and `--uninstall-desktop` are one-shot jobs, not launches: do them before
    // the log, the crash handler or the single-instance lock, so they also work while EtchRay is
    // running and no graphics driver can get in the way.
    if let Some(code) = desktop::command_line() {
        std::process::exit(code);
    }
    // A staged Windows update runs this copy with --apply-update to swap in the new files after
    // EtchRay exits and start it again; it is not a normal launch.
    if let Some(code) = update::command_line() {
        std::process::exit(code);
    }
    // Clean up temporary update files left by a helper from an earlier launch (Windows).
    update::schedule_temp_cleanup();
    // Decide before the log is overwritten: did the GPU renderer kill the last start?
    let prefer_opengl = startup::prefer_opengl();
    startup::begin();
    startup::install_crash_handler();
    if prefer_opengl {
        startup::note("using OpenGL: the GPU renderer crashed while starting on this PC before");
    }
    // Wayland has no protocol for a window to carry its own icon: the shell looks it up from the
    // menu entry whose name matches this app id. Install that entry (and the themed icons) on a
    // normal launch, so the panel shows EtchRay instead of a placeholder without anyone having to
    // run `--install-desktop` first.
    match desktop::ensure_installed() {
        Ok(Some(entry)) => startup::note(&format!("installed the desktop entry at {}", entry.display())),
        Ok(None) => {}
        Err(e) => startup::note(&format!("could not install the desktop entry: {e}")),
    }
    // Support/test switch: crash in native code on purpose, to check crashes get reported.
    if std::env::var("ETCHRAY_TEST_CRASH").as_deref() == Ok("native") {
        startup::note("crashing on purpose (ETCHRAY_TEST_CRASH)");
        // SAFETY: deliberately invalid; this is the point of the test switch.
        unsafe { std::ptr::read_volatile(std::ptr::dangling::<u8>().wrapping_sub(1)) };
    }
    // On Windows the GPU renderer uses DirectX 12 only. Vulkan pulls in add-ons ("layers") from
    // overlays and capture tools, a common cause of crashes at start-up.
    if cfg!(windows) && std::env::var_os("WGPU_BACKEND").is_none() {
        // SAFETY: still single-threaded; nothing else reads the environment yet.
        unsafe { std::env::set_var("WGPU_BACKEND", "dx12") };
    }
    std::panic::set_hook(Box::new(|info| {
        // The camera thread catches its own panics and shows them as a camera error.
        if std::thread::current().name() == Some(er_camera::CAMERA_THREAD) {
            startup::note(&format!("camera: {info}"));
            return;
        }
        let place = info.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        let message = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown error".into());
        report("EtchRay crashed.", &format!("{message}{place}\n\n{}", std::backtrace::Backtrace::force_capture()));
    }));
    if !startup::claim_single_instance() {
        startup::note("another copy is already running");
        let start_anyway = startup::message_box(
            "EtchRay",
            "EtchRay is already running.\n\nIt may be minimised or off the edge of the screen: look for it on the taskbar, \
             or end \"etchray.exe\" in Task Manager (Ctrl+Shift+Esc).\n\nStart another copy anyway?",
            true,
            true,
        );
        startup::note(if start_anyway { "user chose to start another copy" } else { "user chose not to start another copy" });
        if !start_anyway {
            return;
        }
    }
    let persist_window = startup::saved_window_is_visible();
    if !persist_window {
        startup::note("the saved window position is off screen; opening in the default position");
    }
    // The GPU renderer (DirectX 12 / Vulkan) is the default; OpenGL works on older graphics chips,
    // virtual machines and remote desktop. Set ETCHRAY_RENDERER=gl to go straight to OpenGL.
    let force_gl = std::env::var("ETCHRAY_RENDERER").is_ok_and(|v| v.eq_ignore_ascii_case("gl") || v.eq_ignore_ascii_case("opengl"));
    // Order: DirectX 12 / Vulkan on a hardware adapter, then OpenGL, then (so EtchRay still
    // opens on a PC with no working graphics driver) DirectX 12 / Vulkan drawing in software.
    let software = |earlier: String| {
        startup::note(&format!("{earlier}; using software drawing (slow)"));
        run(eframe::Renderer::Wgpu, persist_window, true).map_err(|last| format!("{earlier}\nSoftware: {last}"))
    };
    let result = if force_gl || prefer_opengl {
        run(eframe::Renderer::Glow, persist_window, false).map_err(|e| format!("OpenGL: {e}")).or_else(software)
    } else {
        run(eframe::Renderer::Wgpu, persist_window, false)
            .or_else(|first| {
                startup::note(&format!("GPU renderer failed: {first}; trying OpenGL"));
                run(eframe::Renderer::Glow, persist_window, false).map_err(|second| format!("DirectX/Vulkan: {first}\nOpenGL: {second}"))
            })
            .or_else(software)
    };
    startup::note(match &result {
        Ok(()) => "closed normally",
        Err(_) => "the graphics could not start",
    });
    if let Err(e) = result {
        report(
            "EtchRay couldn't start its graphics.",
            &format!("{e}\n\nUpdating your graphics driver usually fixes this. EtchRay needs DirectX 12, Vulkan or OpenGL 2 or newer."),
        );
    }
}
