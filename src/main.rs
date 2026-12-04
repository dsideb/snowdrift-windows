//! Snowdrift for Windows: falling snow over the desktop.
//!
//! Milestone 0: a tray icon with a Quit item, a single-instance guard and a
//! message loop. The snow overlay arrives in milestone 1.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("snowdrift only builds for Windows targets");

mod tray;

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, TranslateMessage,
};
use windows::core::w;

fn main() -> windows::core::Result<()> {
    unsafe {
        // Per-monitor DPI awareness, so each overlay can match its monitor's
        // real pixel size. Fails harmlessly if a manifest already set it.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // One instance per user session.
        let mutex = CreateMutexW(None, false, w!("Local\\snowdrift.single-instance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(mutex);
            return Ok(());
        }

        let tray = tray::Tray::create()?;

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        drop(tray);
        let _ = CloseHandle(mutex);
    }
    Ok(())
}
