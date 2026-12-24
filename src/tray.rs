//! Notification-area icon and its menu.
//!
//! A hidden top-level window owns the icon and receives its callback
//! messages. It is a real top-level window (not message-only) so that it also
//! receives the `TaskbarCreated` broadcast and can re-add the icon after
//! Explorer restarts.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicIsize, AtomicU8, Ordering};

use snowdrift::core::pause::PauseReason;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
    NIM_SETVERSION, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::Shell::{NIM_MODIFY, NIN_SELECT};

/// NIN_SELECT | NINF_KEY: the icon chosen with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, FindWindowW, GetCursorPos, GetWindowThreadProcessId,
    KillTimer, MF_CHECKED, MF_SEPARATOR, MF_STRING, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SM_CXSMICON, SPI_SETWORKAREA, SetForegroundWindow, SetMenuDefaultItem,
    SetTimer, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WINDOW_EX_STYLE,
    WM_APP, WM_CONTEXTMENU, WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_OVERLAPPED,
};
use windows::core::{Result, w};

const WM_TRAY: u32 = WM_APP + 1;
/// Sent by a second copy of the app: open the settings window.
const WM_OPEN_SETTINGS: u32 = WM_APP + 2;
/// Sent by the update thread: a newer release is out.
pub const WM_UPDATE_FOUND: u32 = WM_APP + 3;
/// Sent by the snow thread: PAUSE_REASON changed.
const WM_PAUSE_CHANGED: u32 = WM_APP + 4;
/// NIN_BALLOONUSERCLICK: the user clicked the notification.
const NIN_BALLOONUSERCLICK: u32 = windows::Win32::UI::WindowsAndMessaging::WM_USER + 5;
const TRAY_ID: u32 = 1;
/// Timer: tries again to add the icon.
const TIMER_ICON: usize = 1;
const ICON_RETRY_MS: u32 = 2000;
const CMD_SETTINGS: usize = 100;
const CMD_PAUSE: usize = 101;
const CMD_QUIT: usize = 102;
const CMD_UPDATE: usize = 103;
const CMD_CLEAR_PILES: usize = 104;

static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
/// The tray window, for `remove_icon_now`.
static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Why the snow is paused, as the snow thread last saw it (a PauseReason; 0:
/// it is not).
static PAUSE_REASON: AtomicU8 = AtomicU8::new(0);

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

            TRAY_WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
            show_icon(hwnd);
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

/// Adds the icon. At sign-in the taskbar may not be ready for it, and the
/// snow does not need it: tried again every ICON_RETRY_MS until it works (and
/// when Explorer says that a new taskbar is there).
fn show_icon(hwnd: HWND) {
    unsafe {
        match add_icon(hwnd) {
            Ok(()) => {
                let _ = KillTimer(Some(hwnd), TIMER_ICON);
                // Found while there was no icon to notify from.
                on_update_found(hwnd);
            }
            Err(e) => {
                crate::log(&format!("no tray icon yet: {e}"));
                SetTimer(Some(hwnd), TIMER_ICON, ICON_RETRY_MS, None);
            }
        }
    }
}

unsafe fn add_icon(hwnd: HWND) -> Result<()> {
    unsafe {
        // A failed try can still have added it, and then adding fails for ever.
        remove_icon(hwnd);
        let mut nid = icon_data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_TRAY;
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) as u32;
        let icon = crate::winicon::snowflake_icon(size)?;
        nid.hIcon = icon;
        copy_wide(&mut nid.szTip, &tip());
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

/// Takes the icon away as the app ends on an error (any thread): Windows
/// would leave it there until the pointer passes over it.
pub fn remove_icon_now() {
    let hwnd = HWND(TRAY_WINDOW.load(Ordering::Relaxed) as *mut _);
    if !hwnd.is_invalid() {
        unsafe { remove_icon(hwnd) };
    }
}

/// Tells the tooltip why the snow is paused (any thread; cheap when nothing
/// changed).
pub fn set_pause_reason(reason: Option<PauseReason>) {
    let n = reason.map_or(0, |r| r as u8);
    if PAUSE_REASON.swap(n, Ordering::Relaxed) != n {
        let hwnd = HWND(TRAY_WINDOW.load(Ordering::Relaxed) as *mut _);
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_PAUSE_CHANGED, WPARAM(0), LPARAM(0));
        }
    }
}

fn tip() -> String {
    let mut tip = String::from("Snowdrift");
    // The user's own pause is known here before the snow thread sees it.
    let reason = if crate::store::current().paused {
        Some(PauseReason::User)
    } else {
        PauseReason::from_u8(PAUSE_REASON.load(Ordering::Relaxed))
            .filter(|r| *r != PauseReason::User)
    };
    if let Some(r) = reason {
        tip.push_str(&format!(" ({})", r.text()));
    }
    if let Some(v) = crate::update::available() {
        tip.push_str(&format!("\nVersion {v} is available"));
    }
    tip
}

/// Refreshes the tooltip after pausing or resuming.
fn update_tip(hwnd: HWND) {
    let mut nid = icon_data(hwnd);
    nid.uFlags = NIF_TIP | NIF_SHOWTIP;
    copy_wide(&mut nid.szTip, &tip());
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
        if crate::store::current().pile.bottom {
            let _ = AppendMenuW(menu, MF_STRING, CMD_CLEAR_PILES, w!("Clear snow piles"));
        }
        if let Some(v) = crate::update::available() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let label = windows::core::HSTRING::from(format!("Download Snowdrift {v}…"));
            let _ = AppendMenuW(menu, MF_STRING, CMD_UPDATE, &label);
        }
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
            CMD_UPDATE => open_releases(),
            CMD_CLEAR_PILES => crate::piles_file::clear_bottom_piles(),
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

/// Opens the latest release's page in the browser.
fn open_releases() {
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            w!("open"),
            &windows::core::HSTRING::from(crate::update::RELEASES_URL),
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

/// A newer release is known: update the tooltip, and show a notification
/// once per version.
fn on_update_found(hwnd: HWND) {
    update_tip(hwnd);
    let Some(v) = crate::update::available() else {
        return;
    };
    if !crate::update::should_notify(v) {
        return;
    }
    let mut nid = icon_data(hwnd);
    nid.uFlags = NIF_INFO;
    copy_wide(&mut nid.szInfoTitle, &format!("Snowdrift {v} is available"));
    copy_wide(
        &mut nid.szInfo,
        "Click here to open the download page, or use the tray menu later.",
    );
    nid.dwInfoFlags = NIIF_INFO;
    unsafe {
        if Shell_NotifyIconW(NIM_MODIFY, &nid).as_bool() {
            crate::update::mark_notified(v);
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
                } else if event == NIN_BALLOONUSERCLICK {
                    open_releases();
                }
                LRESULT(0)
            }
            WM_OPEN_SETTINGS => {
                open_settings();
                LRESULT(0)
            }
            WM_UPDATE_FOUND => {
                on_update_found(hwnd);
                LRESULT(0)
            }
            WM_PAUSE_CHANGED => {
                update_tip(hwnd);
                LRESULT(0)
            }
            WM_ENDSESSION if wparam.0 != 0 => {
                // Signing out or shutting down: the process may be stopped
                // once this returns.
                crate::store::save_pending();
                crate::piles_file::save_now_and_wait(std::time::Duration::from_secs(2));
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                crate::app::DISPLAYS_CHANGED.store(true, Ordering::Relaxed);
                LRESULT(0)
            }
            WM_SETTINGCHANGE if wparam.0 == SPI_SETWORKAREA.0 as usize => {
                crate::app::WORK_AREA_CHANGED.store(true, Ordering::Relaxed);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == TIMER_ICON => {
                show_icon(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                remove_icon(hwnd);
                PostQuitMessage(0);
                LRESULT(0)
            }
            m if Some(&m) == TASKBAR_CREATED.get() => {
                show_icon(hwnd);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
