//! Snowdrift for Windows: falling snow over the desktop.
//!
//! Snow and wind on every monitor, in a click-through overlay drawn by
//! Direct3D 11 and DirectComposition; a tray icon and a settings window.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod gpu;
#[cfg(windows)]
mod overlay;
#[cfg(windows)]
mod settings_window;
#[cfg(windows)]
mod store;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod winicon;

#[cfg(not(windows))]
fn main() {
    eprintln!("snowdrift only runs on Windows; the logic in src/core is testable anywhere.");
    std::process::exit(1);
}

/// Logs a line to stderr: the console in debug builds, or the console the app
/// was started from with `--stats`. Release builds started otherwise drop it.
#[cfg(windows)]
pub fn log(line: &str) {
    eprintln!("[snowdrift] {line}");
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
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0,
    };
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE,
        PeekMessageW, QS_ALLINPUT, TranslateMessage, WM_QUIT,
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
    unsafe {
        if options.stats {
            // Release builds have no console of their own: print to the
            // terminal that started us, if any.
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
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
        let open_settings = options.open_settings;
        let mut app = app::App::new(options)?;
        if open_settings {
            settings_window::open()?;
        }

        // One thread does everything. It sleeps until a swap chain can take a
        // frame or a window message arrives, so there is no busy loop and no
        // timer: the frame rate is the monitor's refresh divided by
        // `frame_divisor`, set through Present's sync interval.
        let mut handles = Vec::new();
        let mut owners = Vec::new();
        let mut msg = MSG::default();
        'run: loop {
            app.housekeeping()?;
            app.wait_handles(&mut handles, &mut owners);
            let r =
                MsgWaitForMultipleObjectsEx(Some(&handles), 250, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let k = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if k < handles.len() {
                app.frame(owners[k])?;
            }
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'run;
                }
                if settings_window::dialog_message(&msg) {
                    continue;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        app.flush();
        drop(app);
        drop(tray);
        let _ = CloseHandle(mutex);
    }
    Ok(())
}
