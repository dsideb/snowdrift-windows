//! Notification-area icon and its menu.
//!
//! A hidden top-level window owns the icon and receives its callback
//! messages. It is a real top-level window (not message-only) so that it also
//! receives the `TaskbarCreated` broadcast and can re-add the icon after
//! Explorer restarts.

use std::sync::OnceLock;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::Shell::{NIM_MODIFY, NIN_SELECT};

/// NIN_SELECT | NINF_KEY: the icon chosen with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, FindWindowW, GetCursorPos, GetWindowThreadProcessId,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SM_CXSMICON, SetForegroundWindow, SetMenuDefaultItem, TPM_BOTTOMALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE, WM_APP, WM_CONTEXTMENU,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{Result, w};

const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second copy of the app: open the settings window.
const WM_OPEN_SETTINGS: u32 = WM_APP + 2;
const TRAY_ID: u32 = 1;
const CMD_SETTINGS: usize = 100;
const CMD_PAUSE: usize = 101;
const CMD_QUIT: usize = 102;

static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();

pub struct Tray {
    pub hwnd: HWND,
}

impl Tray {
    pub fn create() -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class_name = w!("SnowdriftTrayWindow");
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            RegisterClassW(&class);
            TASKBAR_CREATED.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated")));

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class_name,
                w!("Snowdrift"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?;

            add_icon(hwnd)?;
            Ok(Self { hwnd })
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        ..Default::default()
    }
}

unsafe fn add_icon(hwnd: HWND) -> Result<()> {
    unsafe {
        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_TRAY;
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) as u32;
        let icon = crate::winicon::snowflake_icon(size)?;
        nid.hIcon = icon;
        copy_wide(&mut nid.szTip, tip());
        let added = Shell_NotifyIconW(NIM_ADD, &nid).ok();
        // The shell copies the icon.
        let _ = DestroyIcon(icon);
        added?;
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &nid).ok()?;
        Ok(())
    }
}

unsafe fn remove_icon(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd));
    }
}

fn tip() -> &'static str {
    if crate::store::current().paused {
        "Snowdrift (paused)"
    } else {
        "Snowdrift"
    }
}

/// Refreshes the tooltip after pausing or resuming.
pub fn update_tip(hwnd: HWND) {
    let mut nid = icon_data(hwnd);
    nid.uFlags = NIF_TIP | NIF_SHOWTIP;
    copy_wide(&mut nid.szTip, tip());
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn copy_wide(dst: &mut [u16], s: &str) {
    let n = dst.len() - 1;
    for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(n)) {
        *d = c;
    }
}

unsafe fn show_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let paused = crate::store::current().paused;
        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, w!("Settings…"));
        let pause_flags = if paused {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(menu, pause_flags, CMD_PAUSE, w!("Pause snow"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Quit"));
        let _ = SetMenuDefaultItem(menu, CMD_SETTINGS as u32, 0);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Without this the menu does not close when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);

        match cmd.0 as usize {
            CMD_SETTINGS => open_settings(),
            CMD_PAUSE => {
                crate::store::update(|s| s.paused = !s.paused);
                update_tip(hwnd);
            }
            CMD_QUIT => {
                let _ = DestroyWindow(hwnd);
            }
            _ => {}
        }
    }
}

/// Called by a second copy at startup, before it exits.
pub fn ask_running_instance_to_open_settings() {
    unsafe {
        if let Ok(hwnd) = FindWindowW(w!("SnowdriftTrayWindow"), None) {
            // Let the running copy bring its window to the front.
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            let _ = PostMessageW(Some(hwnd), WM_OPEN_SETTINGS, WPARAM(0), LPARAM(0));
        }
    }
}

fn open_settings() {
    if let Err(e) = crate::settings_window::open() {
        crate::log(&format!("could not open the settings window: {e}"));
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_TRAY => {
                // NOTIFYICON_VERSION_4: the event is in LOWORD(lParam).
                let event = (lparam.0 as u32) & 0xffff;
                if event == WM_CONTEXTMENU || event == WM_RBUTTONUP {
                    show_menu(hwnd);
                } else if event == NIN_SELECT || event == NIN_KEYSELECT {
                    open_settings();
                }
                LRESULT(0)
            }
            WM_OPEN_SETTINGS => {
                open_settings();
                LRESULT(0)
            }
            WM_ENDSESSION if wparam.0 != 0 => {
                // Signing out or shutting down: the process may be stopped
                // once this returns.
                crate::piles_file::save_now_and_wait(std::time::Duration::from_secs(2));
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                crate::app::DISPLAYS_CHANGED.store(true, std::sync::atomic::Ordering::Relaxed);
                LRESULT(0)
            }
            WM_DESTROY => {
                remove_icon(hwnd);
                PostQuitMessage(0);
                LRESULT(0)
            }
            m if Some(&m) == TASKBAR_CREATED.get() => {
                let _ = add_icon(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
