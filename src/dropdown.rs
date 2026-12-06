//! The open list of a drop-down in the settings window, as Windows 10
//! Settings shows it: a popup laid over the closed field with the chosen
//! item exactly on top of it, fading in (no slide), grey items 32 px tall,
//! the chosen one tinted with the accent and the one under the pointer grey.
//!
//! The combo box itself stays a standard one (keyboard, screen readers,
//! Up/Down on the closed field). Only opening it with the mouse, F4 or
//! Alt+Down shows this popup instead of the native list. The popup never
//! takes the focus: it captures the mouse, and the settings window's message
//! loop sends it the keys while it is open.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, GetMonitorInfoW, HDC, HFONT, HGDIOBJ, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, PAINTSTRUCT, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, VK_DOWN, VK_END, VK_ESCAPE, VK_F4, VK_HOME, VK_RETURN,
    VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AW_BLEND, AnimateWindow, CB_GETCOUNT, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, CS_DROPSHADOW,
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetDlgCtrlID, GetParent, GetWindowRect,
    MA_NOACTIVATE, MSG, RegisterClassW, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW, SetWindowPos,
    WM_CAPTURECHANGED, WM_CHAR, WM_COMMAND, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_PRINTCLIENT,
    WM_RBUTTONDOWN, WM_SYSCHAR, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::w;

use crate::ui_draw::{Palette, Rgb};

/// Item height and the list's top and bottom padding, 96-DPI px.
const ITEM_H: i32 = 32;
const PAD: i32 = 4;
/// Fade-in, ms.
const FADE_MS: u32 = 100;

struct Popup {
    hwnd: HWND,
    combo: HWND,
    items: Vec<String>,
    /// The item chosen when it opened.
    chosen: usize,
    /// Under the pointer, or moved to with the keys.
    hot: Option<usize>,
    palette: Palette,
    dpi: u32,
    font: HFONT,
    /// Opened by a press on the field: the release that follows is part of
    /// the click that opened it, not a choice (unless it is on another item).
    opened_by_press: bool,
}

thread_local! {
    static POPUP: RefCell<Option<Popup>> = const { RefCell::new(None) };
}

fn scale(v: i32, dpi: u32) -> i32 {
    (v as i64 * dpi as i64 / 96) as i32
}

/// The combo box whose list is open, if any.
pub fn open_for() -> Option<HWND> {
    POPUP.with(|p| p.borrow().as_ref().map(|p| p.combo))
}

/// Opens the list of `combo` (an owner-drawn, has-strings combo box);
/// `by_press`: from a mouse button press on it.
pub fn open(combo: HWND, palette: Palette, dpi: u32, font: HFONT, by_press: bool) {
    close(false);
    unsafe {
        let n = SendMessageW(combo, CB_GETCOUNT, None, None).0.max(0) as usize;
        if n == 0 {
            return;
        }
        let items: Vec<String> = (0..n)
            .map(|i| crate::settings_window::combo_text(combo, i as isize))
            .collect();
        let chosen = SendMessageW(combo, CB_GETCURSEL, None, None)
            .0
            .clamp(0, n as isize - 1) as usize;

        let instance = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW {
            style: CS_DROPSHADOW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("SnowdriftDropDown"),
            hCursor: windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                None,
                windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
            )
            .unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly when already registered

        // Over the field, the chosen item on top of it, kept on the monitor.
        let mut field = RECT::default();
        let _ = GetWindowRect(combo, &mut field);
        let (item_h, pad) = (scale(ITEM_H, dpi), scale(PAD, dpi));
        let height = n as i32 * item_h + 2 * pad;
        let mid = (field.top + field.bottom) / 2;
        let mut top = mid - pad - chosen as i32 * item_h - item_h / 2;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(
            MonitorFromWindow(combo, MONITOR_DEFAULTTONEAREST),
            &mut info,
        )
        .as_bool()
        {
            let work = info.rcWork;
            top = top.min(work.bottom - height).max(work.top);
        }
        let owner = GetParent(combo).unwrap_or_default();
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            w!("SnowdriftDropDown"),
            w!(""),
            WS_POPUP,
            field.left,
            top,
            field.right - field.left,
            height,
            Some(owner),
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        POPUP.with(|p| {
            *p.borrow_mut() = Some(Popup {
                hwnd,
                combo,
                items,
                chosen,
                hot: Some(chosen),
                palette,
                dpi,
                font,
                opened_by_press: by_press,
            })
        });
        let _ = InvalidateRect(Some(combo), None, false);
        // Fade in without activating (AnimateWindow paints via WM_PRINTCLIENT).
        if AnimateWindow(hwnd, FADE_MS, AW_BLEND).is_err() {
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOZORDER
                    | SWP_NOACTIVATE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE
                    | windows::Win32::UI::WindowsAndMessaging::SWP_SHOWWINDOW,
            );
        }
        SetCapture(hwnd);
    }
    crate::settings_window::uia::combo_expanded(combo, true);
    announce_hot();
}

/// Closes the list; `pick`: choose the hot item first.
pub fn close(pick: bool) {
    let Some(p) = POPUP.with(|p| p.borrow_mut().take()) else {
        return;
    };
    unsafe {
        if GetCapture() == p.hwnd {
            let _ = ReleaseCapture();
        }
        let _ = DestroyWindow(p.hwnd);
        if pick
            && let Some(i) = p.hot
            && i != p.chosen
        {
            SendMessageW(p.combo, CB_SETCURSEL, Some(WPARAM(i)), None);
            // CB_SETCURSEL does not notify: tell the window as a user's choice would.
            let id = GetDlgCtrlID(p.combo) as usize & 0xffff;
            if let Ok(parent) = GetParent(p.combo) {
                SendMessageW(
                    parent,
                    WM_COMMAND,
                    Some(WPARAM(id | ((CBN_SELCHANGE as usize) << 16))),
                    Some(LPARAM(p.combo.0 as isize)),
                );
            }
            crate::settings_window::uia::combo_value_changed(p.combo);
        }
        let _ = InvalidateRect(Some(p.combo), None, false);
    }
    crate::settings_window::uia::combo_expanded(p.combo, false);
}

/// Keys for the open list, from the settings window's message loop; true
/// when used (all keys are, while it is open).
pub fn key(msg: &MSG) -> bool {
    if open_for().is_none() {
        return false;
    }
    match msg.message {
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let k = msg.wParam.0 as u16;
            if k == VK_ESCAPE.0 || k == VK_TAB.0 || k == VK_F4.0 {
                close(false);
            } else if k == VK_RETURN.0 || k == VK_SPACE.0 {
                close(true);
            } else if msg.message == WM_SYSKEYDOWN && (k == VK_UP.0 || k == VK_DOWN.0) {
                // Alt+Up / Alt+Down: close, keeping the item moved to.
                close(true);
            } else if k == VK_UP.0 || k == VK_DOWN.0 || k == VK_HOME.0 || k == VK_END.0 {
                move_hot(k);
            }
            true
        }
        WM_CHAR | WM_SYSCHAR => true,
        _ => false,
    }
}

fn move_hot(key: u16) {
    let hwnd = POPUP.with(|p| {
        let mut p = p.borrow_mut();
        let p = p.as_mut()?;
        let last = p.items.len() - 1;
        let cur = p.hot.unwrap_or(p.chosen);
        p.hot = Some(if key == VK_UP.0 {
            cur.saturating_sub(1)
        } else if key == VK_DOWN.0 {
            (cur + 1).min(last)
        } else if key == VK_HOME.0 {
            0
        } else {
            last
        });
        Some(p.hwnd)
    });
    if let Some(h) = hwnd {
        unsafe {
            let _ = InvalidateRect(Some(h), None, false);
        }
        announce_hot();
    }
}

/// Narrator: the item moved to in the open list, as "Fast, 2 of 3".
fn announce_hot() {
    let said = POPUP.with(|p| {
        let p = p.borrow();
        let p = p.as_ref()?;
        let i = p.hot?;
        Some((
            p.combo,
            format!("{}, {} of {}", p.items[i], i + 1, p.items.len()),
        ))
    });
    if let Some((combo, text)) = said {
        crate::settings_window::uia::announce(combo, &text);
    }
}

/// The item at a point in the popup's client area.
fn item_at(x: i32, y: i32) -> Option<usize> {
    POPUP.with(|p| {
        let p = p.borrow();
        let p = p.as_ref()?;
        let mut rc = RECT::default();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(p.hwnd, &mut rc);
        }
        if x < 0 || x >= rc.right || y < 0 || y >= rc.bottom {
            return None;
        }
        let i = (y - scale(PAD, p.dpi)).div_euclid(scale(ITEM_H, p.dpi));
        (0..p.items.len() as i32).contains(&i).then_some(i as usize)
    })
}

fn point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam.0 & 0xffff) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xffff) as i16 as i32,
    }
}

unsafe fn draw(hwnd: HWND, hdc: HDC) {
    POPUP.with(|p| {
        let p = p.borrow();
        let Some(p) = p.as_ref() else { return };
        let c = p.palette;
        let mut rc = RECT::default();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut rc);
        }
        crate::settings_window::fill(hdc, &rc, c.list);
        let (item_h, pad) = (scale(ITEM_H, p.dpi), scale(PAD, p.dpi));
        let old = unsafe { SelectObject(hdc, HGDIOBJ(p.font.0)) };
        for (i, text) in p.items.iter().enumerate() {
            let r = RECT {
                left: rc.left,
                right: rc.right,
                top: pad + i as i32 * item_h,
                bottom: pad + (i as i32 + 1) * item_h,
            };
            let chosen = i == p.chosen;
            let back = if chosen {
                if p.hot == Some(i) {
                    c.list_selected.mix(Rgb(0, 0, 0), 0.12)
                } else {
                    c.list_selected
                }
            } else if p.hot == Some(i) {
                c.list_hover
            } else {
                c.list
            };
            crate::settings_window::fill(hdc, &r, back);
            let tr = RECT {
                left: r.left + scale(12, p.dpi),
                right: r.right - scale(8, p.dpi),
                ..r
            };
            let ink = if chosen {
                Rgb(0xff, 0xff, 0xff)
            } else {
                c.text
            };
            crate::settings_window::draw_text(hdc, text, &tr, ink, false);
        }
        unsafe {
            SelectObject(hdc, old);
        }
        // A 1 px border, as on Windows 10's list.
        let w = scale(1, p.dpi).max(1);
        for edge in [
            RECT {
                bottom: rc.top + w,
                ..rc
            },
            RECT {
                top: rc.bottom - w,
                ..rc
            },
            RECT {
                right: rc.left + w,
                ..rc
            },
            RECT {
                left: rc.right - w,
                ..rc
            },
        ] {
            crate::settings_window::fill(hdc, &edge, c.list_border);
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                draw(hwnd, hdc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_PRINTCLIENT => {
                draw(hwnd, HDC(wparam.0 as *mut _));
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                let pt = point(lparam);
                if let Some(i) = item_at(pt.x, pt.y) {
                    let changed = POPUP.with(|p| {
                        p.borrow_mut()
                            .as_mut()
                            .is_some_and(|p| p.hot.replace(i) != Some(i))
                    });
                    if changed {
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                // With the mouse captured, a click outside the list closes it.
                let pt = point(lparam);
                if item_at(pt.x, pt.y).is_none() {
                    close(false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let pt = point(lparam);
                if let Some(i) = item_at(pt.x, pt.y) {
                    let pick = POPUP.with(|p| {
                        let mut p = p.borrow_mut();
                        let Some(p) = p.as_mut() else { return false };
                        let first = std::mem::take(&mut p.opened_by_press);
                        p.hot = Some(i);
                        !(first && i == p.chosen)
                    });
                    if pick {
                        close(true);
                    }
                }
                LRESULT(0)
            }
            WM_MOUSEWHEEL => LRESULT(0),
            WM_CAPTURECHANGED => {
                // Another window took the mouse (switching apps, a menu).
                if POPUP.with(|p| p.borrow().as_ref().is_some_and(|p| p.hwnd == hwnd)) {
                    close(false);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
