//! The desktop's wallpaper window, to draw the bottom pile between the
//! wallpaper and the desktop icons, as wallpaper apps do.
//!
//! Explorer draws the wallpaper and the icons in one window (Progman). Sent
//! the undocumented message 0x052C, it splits them: the wallpaper moves into
//! a WorkerW window of its own, behind the icons, and stays split. A window
//! made a child of that WorkerW then shows over the wallpaper but under the
//! icons and every other window, and Show desktop (which brings the desktop
//! forward) keeps it with the wallpaper.
//!
//! - Windows 10 and 11 before 24H2: the WorkerW is a top-level window right
//!   behind the one holding the icons (SHELLDLL_DefView).
//! - Windows 11 24H2 and later: the WorkerW is a child of Progman, under the
//!   icons' SHELLDLL_DefView, also a child of Progman. The pile goes into
//!   Progman, between the two.
//!
//! Restarting Explorer destroys these windows, and the pile windows with
//! them: the app checks and rebuilds (App::housekeeping).

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, SMTO_NORMAL, SendMessageTimeoutW,
};
use windows::core::{BOOL, w};

/// Where the pile windows go.
#[derive(Clone, Copy, Debug)]
pub struct Host {
    /// The parent window.
    pub parent: HWND,
    /// The child to stack right under (the icons), if the parent has one.
    pub below: Option<HWND>,
}

/// The wallpaper window to put the pile in, after asking Explorer to split
/// the wallpaper from the icons. None when the desktop is not Explorer's or
/// does not split (the pile then falls back to a window above the desktop).
pub fn wallpaper_host() -> Option<Host> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok()?;
        let mut result = 0usize;
        let _ = SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0xD),
            LPARAM(0x1),
            SMTO_NORMAL,
            1000,
            Some(&mut result),
        );
        // Windows 11 24H2 and later: the WorkerW inside Progman.
        if FindWindowExW(Some(progman), None, w!("WorkerW"), None).is_ok() {
            let icons = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).ok();
            return Some(Host {
                parent: progman,
                below: icons,
            });
        }
        // Earlier: the top-level WorkerW right behind the icons' window.
        unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> BOOL {
            unsafe {
                if FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), None).is_ok() {
                    *(data.0 as *mut HWND) = hwnd;
                    return BOOL(0);
                }
            }
            BOOL(1)
        }
        let mut icons_window = HWND::default();
        let _ = EnumWindows(Some(find), LPARAM(&mut icons_window as *mut HWND as isize));
        if icons_window.is_invalid() {
            return None;
        }
        let worker = FindWindowExW(None, Some(icons_window), w!("WorkerW"), None).ok()?;
        Some(Host {
            parent: worker,
            below: None,
        })
    }
}
