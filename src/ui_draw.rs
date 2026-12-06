//! Colours and anti-aliased shapes for the settings window: a light and a
//! dark palette in the style of Windows 10, the user's accent colour, a dark
//! title bar, and a few GDI+ shapes (toggle switches, slider thumbs) drawn on
//! a control's device context during custom draw.

use std::sync::Once;

use snowdrift::core::settings::UiTheme;
use windows::Win32::Foundation::{COLORREF, ERROR_SUCCESS, HWND};
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::GdiPlus::{
    FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath,
    GdipCreatePen1, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath,
    GdipDeletePen, GdipDrawPath, GdipFillEllipse, GdipFillPath, GdipSetSmoothingMode,
    GdiplusStartup, GdiplusStartupInput, GpBrush, GpGraphics, GpPath, GpPen, GpSolidFill,
    SmoothingModeAntiAlias, UnitPixel,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::{BOOL, w};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn colorref(self) -> COLORREF {
        COLORREF(u32::from(self.0) | (u32::from(self.1) << 8) | (u32::from(self.2) << 16))
    }
    fn argb(self) -> u32 {
        0xff00_0000 | (u32::from(self.0) << 16) | (u32::from(self.1) << 8) | u32::from(self.2)
    }
    /// Mixes `t` (0..1) of `other` into this colour.
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let m = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
        Rgb(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_accent_gives_the_sampled_selection() {
        let s = list_selected(
            Rgb(0xe0, 0xe6, 0xeb),
            Rgb(0x00, 0x78, 0xd7),
            Rgb(0xb4, 0xb4, 0xb4),
        );
        // Windows 10 Settings shows (169, 190, 207).
        assert!((i32::from(s.0) - 169).abs() <= 3, "{s:?}");
        assert!((i32::from(s.1) - 190).abs() <= 3, "{s:?}");
        assert!((i32::from(s.2) - 207).abs() <= 4, "{s:?}");
    }
}

/// The window's colours (Windows 10 light and dark app modes).
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub bg: Rgb,
    pub text: Rgb,
    /// Notes, unselected tabs.
    pub secondary: Rgb,
    /// Greyed-out text and controls.
    pub disabled: Rgb,
    pub accent: Rgb,
    /// Push button face, rest and pressed.
    pub button: Rgb,
    pub button_pressed: Rgb,
    /// Borders: text boxes, hovered buttons, a switched-off toggle.
    pub border: Rgb,
    /// The unfilled part of a slider's track.
    pub track: Rgb,
    /// Text box background.
    pub field: Rgb,
    /// Lines between parts of the window.
    pub divider: Rgb,
    /// Slider thumb while hovered and while dragged.
    pub thumb_hot: Rgb,
    pub thumb_pressed: Rgb,
    /// Drop-down list: face, face while open, border at rest and hovered.
    pub combo: Rgb,
    pub combo_pressed: Rgb,
    pub combo_border: Rgb,
    pub combo_border_hot: Rgb,
    /// The open list: background, border, the chosen item and the item under the pointer.
    pub list: Rgb,
    pub list_border: Rgb,
    pub list_selected: Rgb,
    pub list_hover: Rgb,
}

/// The open list's chosen item: a soft, greyed tint of the accent (as in
/// Windows 10 Settings, where it sits on acrylic).
fn list_selected(list: Rgb, accent: Rgb, grey: Rgb) -> Rgb {
    list.mix(accent, 0.3).mix(grey, 0.5)
}

impl Palette {
    pub fn for_theme(theme: UiTheme) -> Palette {
        let dark = match theme {
            UiTheme::System => system_dark(),
            UiTheme::Light => false,
            UiTheme::Dark => true,
        };
        let accent = accent();
        if dark {
            Palette {
                dark,
                bg: Rgb(0x20, 0x20, 0x20),
                text: Rgb(0xff, 0xff, 0xff),
                secondary: Rgb(0xa6, 0xa6, 0xa6),
                disabled: Rgb(0x6e, 0x6e, 0x6e),
                // Lighter than the accent itself, as Windows does on dark.
                accent: accent.mix(Rgb(0xff, 0xff, 0xff), 0.25),
                button: Rgb(0x33, 0x33, 0x33),
                button_pressed: Rgb(0x66, 0x66, 0x66),
                border: Rgb(0xc8, 0xc8, 0xc8),
                track: Rgb(0x7a, 0x7a, 0x7a),
                field: Rgb(0x16, 0x16, 0x16),
                divider: Rgb(0x3a, 0x3a, 0x3a),
                thumb_hot: Rgb(0xff, 0xff, 0xff),
                thumb_pressed: Rgb(0x76, 0x76, 0x76),
                combo: Rgb(0x00, 0x00, 0x00),
                combo_pressed: Rgb(0x33, 0x33, 0x33),
                combo_border: Rgb(0x99, 0x99, 0x99),
                combo_border_hot: Rgb(0xcc, 0xcc, 0xcc),
                list: Rgb(0x2b, 0x2b, 0x2b),
                list_border: Rgb(0x47, 0x47, 0x47),
                list_selected: list_selected(Rgb(0x2b, 0x2b, 0x2b), accent, Rgb(0x50, 0x50, 0x50)),
                list_hover: Rgb(0x41, 0x41, 0x41),
            }
        } else {
            Palette {
                dark,
                bg: Rgb(0xff, 0xff, 0xff),
                text: Rgb(0x00, 0x00, 0x00),
                secondary: Rgb(0x5d, 0x5d, 0x5d),
                disabled: Rgb(0xa0, 0xa0, 0xa0),
                accent,
                button: Rgb(0xcc, 0xcc, 0xcc),
                button_pressed: Rgb(0x99, 0x99, 0x99),
                border: Rgb(0x33, 0x33, 0x33),
                track: Rgb(0x99, 0x99, 0x99),
                field: Rgb(0xff, 0xff, 0xff),
                divider: Rgb(0xe5, 0xe5, 0xe5),
                thumb_hot: Rgb(0x17, 0x17, 0x17),
                thumb_pressed: Rgb(0xcc, 0xcc, 0xcc),
                combo: Rgb(0xff, 0xff, 0xff),
                combo_pressed: Rgb(0xd2, 0xd2, 0xd2),
                combo_border: Rgb(0x99, 0x99, 0x99),
                combo_border_hot: Rgb(0x59, 0x59, 0x59),
                // Sampled from Windows 10 Settings (Nicolas's GIF, 2026-12-06).
                list: Rgb(0xe0, 0xe6, 0xeb),
                list_border: Rgb(0xc8, 0xcc, 0xd0),
                list_selected: list_selected(Rgb(0xe0, 0xe6, 0xeb), accent, Rgb(0xb4, 0xb4, 0xb4)),
                list_hover: Rgb(0xd2, 0xd2, 0xd2),
            }
        }
    }
}

/// "Choose your default app mode" is Dark.
pub fn system_dark() -> bool {
    read_dword(
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
        w!("AppsUseLightTheme"),
    ) == Some(0)
}

/// The user's accent colour (Windows' default blue if unknown).
pub fn accent() -> Rgb {
    match read_dword(w!("Software\\Microsoft\\Windows\\DWM"), w!("AccentColor")) {
        // 0xAABBGGRR
        Some(v) => Rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8),
        None => Rgb(0x00, 0x78, 0xd7),
    }
}

fn read_dword(key: windows::core::PCWSTR, value: windows::core::PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = 4u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    (err == ERROR_SUCCESS).then_some(data)
}

/// Dark or light title bar (Windows 10 2004+ uses attribute 20, 1809-1909 19).
pub fn set_dark_title_bar(hwnd: HWND, dark: bool) {
    let on = BOOL::from(dark);
    for attr in [20, 19] {
        let ok = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWINDOWATTRIBUTE(attr),
                &on as *const BOOL as *const _,
                size_of::<BOOL>() as u32,
            )
        };
        if ok.is_ok() {
            break;
        }
    }
}

/// Starts GDI+ once for the process (it stays up until exit).
pub fn start_gdiplus() {
    static START: Once = Once::new();
    START.call_once(|| {
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let mut token = 0usize;
        unsafe {
            let _ = GdiplusStartup(&mut token, &input, std::ptr::null_mut());
        }
    });
}

/// Anti-aliased drawing on a device context; drop it before drawing text
/// with GDI on the same context.
pub struct Canvas {
    g: *mut GpGraphics,
}

impl Canvas {
    pub fn new(hdc: HDC) -> Option<Canvas> {
        let mut g = std::ptr::null_mut();
        unsafe {
            if GdipCreateFromHDC(hdc, &mut g).0 != 0 || g.is_null() {
                return None;
            }
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        }
        Some(Canvas { g })
    }

    /// A rounded rectangle path; `r` is the corner radius (half the height
    /// gives a pill).
    fn round_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
        let mut p = std::ptr::null_mut();
        let r = r.min(w / 2.0).min(h / 2.0).max(0.01);
        let d = 2.0 * r;
        unsafe {
            GdipCreatePath(FillModeAlternate, &mut p);
            if p.is_null() {
                return p;
            }
            GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(p, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(p, x, y + h - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(p);
        }
        p
    }

    pub fn fill_round(&self, x: f32, y: f32, w: f32, h: f32, r: f32, color: Rgb) {
        unsafe {
            let p = Self::round_path(x, y, w, h, r);
            if p.is_null() {
                return;
            }
            let mut b: *mut GpSolidFill = std::ptr::null_mut();
            GdipCreateSolidFill(color.argb(), &mut b);
            GdipFillPath(self.g, b as *mut GpBrush, p);
            GdipDeleteBrush(b as *mut GpBrush);
            GdipDeletePath(p);
        }
    }

    /// The outline of a rounded rectangle, `width` px wide, inside the given box.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_round(&self, x: f32, y: f32, w: f32, h: f32, r: f32, width: f32, color: Rgb) {
        let half = width / 2.0;
        unsafe {
            let p = Self::round_path(x + half, y + half, w - width, h - width, r - half);
            if p.is_null() {
                return;
            }
            let mut pen: *mut GpPen = std::ptr::null_mut();
            GdipCreatePen1(color.argb(), width, UnitPixel, &mut pen);
            GdipDrawPath(self.g, pen, p);
            GdipDeletePen(pen);
            GdipDeletePath(p);
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, radius: f32, color: Rgb) {
        unsafe {
            let mut b: *mut GpSolidFill = std::ptr::null_mut();
            GdipCreateSolidFill(color.argb(), &mut b);
            GdipFillEllipse(
                self.g,
                b as *mut GpBrush,
                cx - radius,
                cy - radius,
                2.0 * radius,
                2.0 * radius,
            );
            GdipDeleteBrush(b as *mut GpBrush);
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.g);
        }
    }
}
