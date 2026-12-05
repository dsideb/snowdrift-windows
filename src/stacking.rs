//! Keeps the snow overlays under the taskbars and their pop-ups (the hidden
//! tray icons window), but over every ordinary window.
//!
//! The overlays and the taskbar are all "topmost" windows, and among those the
//! last one raised is in front. The pile rests on the screen bottom behind the
//! taskbar, so the overlays have to sit right below the lowest taskbar window.
//! Windows moves topmost windows around as they are shown and activated, so
//! this is checked again every half second; a restack happens only when an
//! overlay is found above one of them.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDNEXT, GWL_EXSTYLE, GetClassNameW, GetTopWindow, GetWindow, GetWindowLongW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos, WS_EX_TOPMOST,
};

/// Taskbars and the pop-ups they open. Hidden ones count too: the hidden-icons
/// window keeps its place in the z-order while hidden and shows there.
const SHELL_CLASSES: [&str; 4] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
];

/// Safety net against a z-order that changes while it is walked.
const MAX_WINDOWS: usize = 4096;

pub fn keep_below_taskbar(overlays: impl Iterator<Item = HWND>) {
    let overlays: Vec<HWND> = overlays.collect();
    if overlays.is_empty() {
        return;
    }
    // Walk the topmost band from the front: find the lowest shell window and
    // whether any overlay comes before it.
    let mut lowest_shell = None;
    let mut overlay_above_shell = false;
    let mut seen_overlay = false;
    unsafe {
        let mut h = GetTopWindow(None).unwrap_or_default();
        for _ in 0..MAX_WINDOWS {
            if h.is_invalid() || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 {
                break;
            }
            if overlays.contains(&h) {
                seen_overlay = true;
            } else if is_shell(h) {
                lowest_shell = Some(h);
                overlay_above_shell |= seen_overlay;
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    let Some(shell) = lowest_shell else {
        return;
    };
    if !overlay_above_shell && seen_overlay {
        return;
    }
    // Each overlay goes right under the previous one, all under the taskbars.
    let mut after = shell;
    for o in overlays {
        unsafe {
            let _ = SetWindowPos(
                o,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
        after = o;
    }
}

fn is_shell(hwnd: HWND) -> bool {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
    SHELL_CLASSES.contains(&class.as_str())
}
