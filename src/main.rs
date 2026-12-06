//! Snowdrift for Windows: falling snow over the desktop.
//!
//! Snow and wind on every monitor, in a click-through overlay drawn by
//! Direct3D 11 and DirectComposition; a tray icon and a settings window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod dropdown;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod ledge_window;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod settings_window;
#[cfg(windows)]
mod stacking;
#[cfg(windows)]
mod store;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui_draw;
#[cfg(windows)]
mod winicon;
#[cfg(windows)]
mod wintrack;

#[cfg(not(windows))]
fn main() {
    eprintln!("snowdrift only runs on Windows; the logic in src/core is testable anywhere.");
    std::process::exit(1);
}

/// Logs a line to stderr: the console in debug builds, or the console the app
/// was started from with `--stats`. Release builds started otherwise drop it,
/// unless the "Log frame statistics" setting is on: then every line also goes
/// to `%LOCALAPPDATA%\Snowdrift\snowdrift.log`.
#[cfg(windows)]
pub fn log(line: &str) {
    eprintln!("[snowdrift] {line}");
    let mut file = LOG_FILE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(f) = file.as_mut() {
        use std::io::Write;
        let t = LOG_START.elapsed().as_secs_f64();
        if writeln!(f, "[{t:9.1}] {line}").is_err() {
            *file = None;
        }
    }
}

#[cfg(windows)]
static LOG_FILE: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);
#[cfg(windows)]
static LOG_START: std::sync::LazyLock<std::time::Instant> =
    std::sync::LazyLock::new(std::time::Instant::now);

/// Where the log file goes while frame statistics are on.
#[cfg(windows)]
pub fn log_path() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| {
        std::path::PathBuf::from(d)
            .join("Snowdrift")
            .join("snowdrift.log")
    })
}

/// Starts (emptying the file) or stops writing the log file.
#[cfg(windows)]
pub fn set_log_file(on: bool) {
    let file = on.then(log_path).flatten().and_then(|p| {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        std::fs::File::create(p).ok()
    });
    *LOG_FILE.lock().unwrap_or_else(|e| e.into_inner()) = file;
    if on {
        log(&format!("snowdrift {} log", env!("CARGO_PKG_VERSION")));
    }
}

#[cfg(windows)]
fn main() {
    if let Err(e) = run() {
        log(&format!("error: {e}"));
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
            let text = windows::core::HSTRING::from(format!("Snowdrift could not start:\n\n{e}"));
            MessageBoxW(
                None,
                &text,
                windows::core::w!("Snowdrift"),
                MB_OK | MB_ICONERROR,
            );
        }
        std::process::exit(1);
    }
}

#[cfg(windows)]
fn run() -> windows::core::Result<()> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, MSG, TranslateMessage,
    };
    use windows::core::w;

    let options = app::Options::from_args(store::load());
    if let Some(path) = &options.write_icon {
        let ico = snowdrift::core::icon::ico(&[16, 20, 24, 32, 40, 48, 64, 256], [255, 255, 255]);
        return std::fs::write(path, ico).map_err(|e| {
            windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32), e.to_string())
        });
    }
    store::init(options.settings);
    if options.settings.debug_stats {
        set_log_file(true);
    }
    unsafe {
        if options.stats {
            // Release builds have no console of their own: print to the
            // terminal that started us, if any.
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
        // Same id as the Start menu shortcut, so Windows groups them as one app.
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(w!(
            "dsideb.Snowdrift"
        ));
        // Per-monitor DPI awareness: each overlay covers its monitor in real pixels.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // One instance per user session.
        let mutex = CreateMutexW(None, false, w!("Local\\snowdrift.single-instance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Started again (Start menu, shortcut): show the running copy's settings.
            tray::ask_running_instance_to_open_settings();
            let _ = CloseHandle(mutex);
            return Ok(());
        }

        let tray = tray::Tray::create()?;
        log(&format!("starting with {options:?}"));
        if options.open_settings {
            settings_window::open()?;
        }

        // The snow runs on its own thread, so that anything that holds the UI
        // thread (the tray menu, dragging the settings window) never freezes it.
        let snow = std::thread::Builder::new()
            .name("snow".into())
            .spawn(move || snow_thread(options))
            .expect("could not start the snow thread");

        // UI thread: tray and settings window.
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if settings_window::dialog_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        QUIT.store(true, Ordering::Relaxed);
        let _ = snow.join();
        drop(tray);
        let _ = CloseHandle(mutex);
    }
    Ok(())
}

/// Set by the UI thread on Quit; the snow thread stops within 250 ms.
#[cfg(windows)]
static QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
use std::sync::atomic::Ordering;

/// Owns the GPU, the overlays and the simulation. It sleeps until a swap
/// chain can take a frame or one of its windows gets a message, so there is
/// no busy loop and no timer: the frame rate is the monitor's refresh divided
/// by `frame_divisor`, set through Present's sync interval.
#[cfg(windows)]
fn snow_thread(options: app::Options) {
    use windows::Win32::Foundation::WAIT_OBJECT_0;
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
        PeekMessageW, QS_ALLINPUT, TranslateMessage,
    };

    let result = (|| -> windows::core::Result<()> {
        let mut app = app::App::new(options)?;
        let mut handles = Vec::new();
        let mut owners = Vec::new();
        let mut msg = MSG::default();
        while !QUIT.load(Ordering::Relaxed) {
            app.housekeeping()?;
            app.wait_handles(&mut handles, &mut owners);
            unsafe {
                let r = MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    250,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                let k = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                if k < handles.len() {
                    app.frame(owners[k])?;
                }
                // The overlay windows' own messages.
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        app.flush();
        Ok(())
    })();
    if let Err(e) = result {
        fail(&e);
    }
}

/// Reports a fatal error and ends the process.
#[cfg(windows)]
fn fail(e: &windows::core::Error) -> ! {
    log(&format!("error: {e}"));
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let text = windows::core::HSTRING::from(format!("Snowdrift could not start:\n\n{e}"));
        MessageBoxW(
            None,
            &text,
            windows::core::w!("Snowdrift"),
            MB_OK | MB_ICONERROR,
        );
    }
    std::process::exit(1);
}
