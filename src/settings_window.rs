//! The settings window: seven tabs (Presets, Snow, Wind, Spindrift, Snow
//! piles, Santa, Application) in the style of Windows 10, light or dark.
//! Every change applies at once and is saved; there is no OK or Apply. One window at a time;
//! opening it again brings it to the front.
//!
//! The controls are the standard Win32 ones, so keyboard use and screen
//! readers work as usual: tabs are radio buttons, switches are check boxes,
//! each slider has a number box beside it. They are painted by custom draw
//! (src/ui_draw.rs) to look like Windows 10's own: pivot tabs, toggle
//! switches, accent-coloured sliders. Sliders, number boxes and drop-down
//! lists get their label as their accessible name (IAccPropServices).
//! What Narrator says for sliders, tabs, switches and drop-downs is set in uia.rs.
//!
//! Layout is in 96-DPI units, scaled to the window's monitor, and rebuilt when
//! the window moves to a monitor with another scale, or the theme changes.

pub(crate) mod uia;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicIsize, Ordering};

use snowdrift::core::layers::Placement;
use snowdrift::core::santa::limits as santa_limits;
use snowdrift::core::settings::{
    BuiltIn, MAX_DIVISOR, Monitors, PileSettings, Preset, Settings, UiTheme, clean_name, range,
};
use snowdrift::core::snowfield::Style;
use windows::Win32::Foundation::POINT;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontIndirectW,
    CreateSolidBrush, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    DT_WORDBREAK, DeleteDC, DeleteObject, DrawFocusRect, DrawTextW, EndPaint, FillRect, GetDC,
    GetMonitorInfoW, GetTextExtentPoint32W, HBRUSH, HDC, HFONT, HGDIOBJ, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MapWindowPoints, MonitorFromWindow, PAINTSTRUCT,
    RDW_INVALIDATE, RDW_NOERASE, RDW_UPDATENOW, RedrawWindow, ReleaseDC, SRCCOPY, ScreenToClient,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{
    CAccPropServices, IAccPropServices, PROPID_ACC_DESCRIPTION, PROPID_ACC_NAME,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Controls::{
    BST_CHECKED, CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED,
    CDRF_DODEFAULT, CDRF_NOTIFYITEMDRAW, CDRF_SKIPDEFAULT, DRAWITEMSTRUCT, ICC_BAR_CLASSES,
    ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, MEASUREITEMSTRUCT,
    NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR, ODS_COMBOBOXEDIT, ODS_FOCUS, ODS_SELECTED, ODT_COMBOBOX,
    ODT_LISTBOX, TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TBCD_CHANNEL, TBCD_THUMB, TBM_GETTHUMBRECT,
    TBM_SETPAGESIZE, TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN, TBM_SETTHUMBLENGTH,
    TBS_FIXEDLENGTH, TBS_NOTICKS, TDF_ALLOW_DIALOG_CANCELLATION, TDF_POSITION_RELATIVE_TO_WINDOW,
    TRACKBAR_CLASSW, TaskDialogIndirect,
};
use windows::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTS_ALWAYSTIP, TTS_NOPREFIX,
    TTTOOLINFOW,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetCapture, GetFocus, GetKeyState, IsWindowEnabled, SetCapture, SetFocus,
    TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_F2,
    VK_F4, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_PUSHBUTTON,
    CB_ADDSTRING, CB_GETCURSEL, CB_GETDROPPEDSTATE, CB_GETLBTEXT, CB_GETLBTEXTLEN, CB_SETCURSEL,
    CB_SETITEMHEIGHT, CBN_CLOSEUP, CBN_DROPDOWN, CBN_SELCHANGE, CBS_DROPDOWNLIST, CBS_HASSTRINGS,
    CBS_OWNERDRAWFIXED, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow,
    EN_KILLFOCUS, EN_SETFOCUS, ES_AUTOHSCROLL, GetClientRect, GetCursorPos, GetDlgCtrlID,
    GetForegroundWindow, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, HICON, HMENU,
    ICON_BIG, ICON_SMALL, IsChild, IsDialogMessageW, IsWindowVisible, MSG, NONCLIENTMETRICSW,
    PostMessageW, RegisterClassW, SM_CXICON, SM_CXSMICON, SPI_GETNONCLIENTMETRICS,
    SPI_SETNONCLIENTMETRICS, SW_HIDE, SW_SHOW, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW, SetForegroundWindow,
    SetWindowPos, SetWindowTextW, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_APP,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_DRAWITEM, WM_DWMCOLORIZATIONCOLORCHANGED,
    WM_ENABLE, WM_ERASEBKGND, WM_HSCROLL, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK,
    WM_LBUTTONDOWN, WM_MEASUREITEM, WM_MOUSEMOVE, WM_MOVE, WM_NCDESTROY, WM_NOTIFY, WM_PAINT,
    WM_SETFOCUS, WM_SETFONT, WM_SETICON, WM_SETTINGCHANGE, WM_SYSKEYDOWN, WM_UPDATEUISTATE,
    WNDCLASSW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_EX_CONTROLPARENT, WS_GROUP,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP, WS_VSCROLL,
};
use windows::Win32::UI::WindowsAndMessaging::{CHILDID_SELF, OBJID_CLIENT};
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOP, IDCANCEL, LB_ADDSTRING, LB_GETCOUNT, LB_GETCURSEL, LB_GETITEMRECT, LB_RESETCONTENT,
    LB_SETCURSEL, LBN_DBLCLK, LBN_SELCHANGE, LBS_HASSTRINGS, LBS_NOINTEGRALHEIGHT, LBS_NOTIFY,
    LBS_OWNERDRAWFIXED, SWP_NOSIZE, SWP_SHOWWINDOW, WS_CLIPSIBLINGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, LB_GETITEMHEIGHT, LB_GETTOPINDEX, LB_ITEMFROMPOINT, LB_SETTOPINDEX, SM_CXDRAG,
    SM_CYDRAG, SetTimer, WM_CAPTURECHANGED, WM_LBUTTONUP, WM_TIMER,
};
use windows::Win32::UI::WindowsAndMessaging::{WS_EX_TOPMOST, WS_POPUP};
use windows::core::{HSTRING, PCWSTR, Result, w};

use windows::Win32::UI::WindowsAndMessaging::{WM_CHAR, WM_KEYUP, WM_RBUTTONDOWN};

use crate::store;
use crate::ui_draw::{Canvas, Palette, Rgb, set_dark_title_bar, start_gdiplus};

static HWND_OPEN: AtomicIsize = AtomicIsize::new(0);
/// The layout DPI of the build in progress (WM_MEASUREITEM comes before State).
static LAYOUT_DPI: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(96);

/// Client area width, 96-DPI px.
const WIDTH: i32 = 640;
const MARGIN: i32 = 20;
/// Top of the tab strip, and its height.
const TABS_Y: i32 = 6;
const TAB_H: i32 = 40;
/// Horizontal padding around a tab's text.
const TAB_PAD: i32 = 12;
const ROW: i32 = 34;
const HEADING_H: i32 = 36;
const NOTE_H: i32 = 26;
const LABEL_W: i32 = 180;
const EDIT_W: i32 = 58;
const EDIT_H: i32 = 26;
const UNIT_W: i32 = 46;
const BUTTON_H: i32 = 32;
/// Slider track width: what the label, number box and unit leave.
const TRACK_W: i32 = WIDTH - 2 * MARGIN - LABEL_W - 8 - EDIT_W - 6 - UNIT_W;

/// Control id offsets: a slider's number box, unit and label; a drop-down's label.
const EDIT: i32 = 1000;
const UNIT: i32 = 2000;
const LABEL: i32 = 3000;
const HEADING: i32 = 4000;
const NOTE: i32 = 4500;
const ID_TAB0: i32 = 500;
/// The Presets tab: the built-in tiles (one per BuiltIn), the list, its
/// buttons, the line saying what was done, and the box a name is typed in.
const ID_TILE0: i32 = 600;
const ID_PRESET_LIST: i32 = 610;
const ID_LOAD: i32 = 611;
const ID_SAVE_NEW: i32 = 612;
const ID_SAVE: i32 = 613;
const ID_RENAME_BUTTON: i32 = 614;
const ID_DELETE: i32 = 615;
const ID_PRESET_STATUS: i32 = 616;
const ID_RENAME: i32 = 617;
/// Presets tab sizes, 96-DPI px.
const TILE_GAP: i32 = 12;
const PRESET_ROW_H: i32 = 28;
const PRESET_LIST_H: i32 = 7 * PRESET_ROW_H;
const PRESET_BUTTON_W: i32 = 130;
const ID_RESET: i32 = 400;
const ID_CLOSE: i32 = 401;
/// "Clear snow piles" on the Snow piles tab.
const ID_CLEAR_PILES: i32 = 402;
/// Posted to rebuild the window after the current message (theme change).
const WM_REBUILD: u32 = WM_APP + 1;
/// SS_RIGHT: right-aligned static text; SS_LEFT is 0.
const SS_RIGHT: u32 = 0x2;
const SS_NOPREFIX: u32 = 0x80;
/// The app's version, gray, at the bottom right of the Application tab.
const ID_VERSION: i32 = NOTE + 99;
/// TBM_GETPOS (WM_USER): the slider's position.
const TBM_GETPOS: u32 = 0x400;

// Switches (check boxes).
const ID_WIND: i32 = 200;
const ID_BATTERY: i32 = 201;
const ID_AUTOSTART: i32 = 202;
const ID_PILE: i32 = 203;
const ID_WINDOW_PILE: i32 = 204;
const ID_CRUMBLE: i32 = 205;
const ID_SANTA: i32 = 206;
const ID_ANIMATIONS: i32 = 208;
const ID_STATS: i32 = 209;
const ID_UPDATES: i32 = 210;
// Drop-down lists.
const ID_RATE: i32 = 300;
const ID_PLACEMENT: i32 = 302;
const ID_SANTA_MONITORS: i32 = 303;
const ID_MONITORS: i32 = 304;
const ID_THEME: i32 = 305;
const ID_STYLE: i32 = 306;

/// A slider with a number box. Positions are integers; the value shown is
/// `position × step` in `unit` (or on a log scale, see `log`).
#[derive(Clone, Copy)]
struct Slider {
    id: i32,
    label: &'static str,
    unit: &'static str,
    min: i32,
    max: i32,
    step: f64,
    /// A log scale: positions min..max show lo..hi (in `unit`), with their
    /// geometric mean in the middle. None: position × step.
    log: Option<(f64, f64)>,
    get: fn(&Settings) -> i32,
    set: fn(&mut Settings, i32),
}

impl Slider {
    /// The value shown for a position.
    fn value(&self, pos: i32) -> f64 {
        match self.log {
            None => f64::from(pos) * self.step,
            Some((lo, hi)) => {
                let t = f64::from(pos - self.min) / f64::from((self.max - self.min).max(1));
                (lo * (hi / lo).powf(t)).round()
            }
        }
    }

    /// The position nearest a shown value, clamped.
    fn position(&self, v: f64) -> i32 {
        let pos = match self.log {
            None => (v / self.step).round(),
            Some((lo, hi)) => {
                let t = (v.max(lo * 1e-3) / lo).ln() / (hi / lo).ln();
                (f64::from(self.min) + t * f64::from(self.max - self.min)).round()
            }
        };
        (pos as i64).clamp(self.min.into(), self.max.into()) as i32
    }

    fn show(&self, pos: i32) -> String {
        let v = self.value(pos);
        let digits = if self.step.fract() == 0.0 {
            0
        } else if (self.step * 10.0).fract() == 0.0 {
            1
        } else {
            2
        };
        let mut s = format!("{v:.digits$}");
        if s.contains('.') {
            s = s.trim_end_matches('0').trim_end_matches('.').to_string();
        }
        s
    }

    /// The position for typed text, clamped; None if it is not a number.
    fn parse(&self, text: &str) -> Option<i32> {
        let t = text
            .trim()
            .trim_end_matches(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
            .replace(',', ".");
        let v: f64 = t.trim().parse().ok()?;
        if !v.is_finite() {
            return None;
        }
        Some(self.position(v))
    }

    /// The accessible name of the number box.
    fn edit_name(&self) -> String {
        if self.unit.is_empty() {
            self.label.to_string()
        } else {
            format!("{} in {}", self.label, uia::unit_words(self.unit))
        }
    }
}

#[derive(Clone, Copy)]
enum Row {
    Slider(Slider),
    Toggle(i32, &'static str),
    Combo(i32, &'static str),
    Heading(&'static str),
    Note(&'static str),
    /// A push button (id, text) that does something at once.
    Button(i32, &'static str),
    /// The whole Presets tab (built by build_presets).
    Presets,
}

struct Tab {
    name: &'static str,
    rows: &'static [Row],
    /// Puts this tab's settings back to the defaults `d`.
    reset: fn(&mut Settings, &Settings),
}

/// Near and Far distance slider positions: enough that every whole % from 50 to 200
/// has one (2 % apart at the top).
const FAR_STEPS: i32 = 300;

fn far_slider() -> &'static Slider {
    match slider(108) {
        Some(sl) => sl,
        None => unreachable!("the Far distance slider is in SNOW_ROWS"),
    }
}

fn near_slider() -> &'static Slider {
    match slider(109) {
        Some(sl) => sl,
        None => unreachable!("the Near distance slider is in SNOW_ROWS"),
    }
}

fn pct(v: f64) -> i32 {
    (v * 100.0).round() as i32
}

/// Each snow style keeps its own Snow tab values but the monitors
/// (core::settings::StyleSettings).
const SNOW_ROWS: &[Row] = &[
    Row::Combo(ID_STYLE, "Snow style"),
    Row::Slider(Slider {
        id: 100,
        label: "Amount of snow",
        unit: "%",
        min: (range::AMOUNT.0 * 100.0) as i32,
        max: (range::AMOUNT.1 * 100.0) as i32,
        step: 1.0,
        log: None,
        get: |s| pct(s.snow.amount),
        set: |s, v| s.snow.amount = f64::from(v) / 100.0,
    }),
    Row::Slider(Slider {
        id: 101,
        label: "Snow size",
        unit: "%",
        min: (range::SIZE.0 * 100.0) as i32,
        max: (range::SIZE.1 * 100.0) as i32,
        step: 1.0,
        log: None,
        get: |s| pct(s.snow.size),
        set: |s, v| s.snow.size = f64::from(v) / 100.0,
    }),
    Row::Slider(Slider {
        id: 107,
        label: "Snow opacity",
        unit: "%",
        min: 0,
        max: 100,
        step: 1.0,
        log: None,
        get: |s| pct(s.snow.opacity),
        set: |s, v| s.snow.opacity = f64::from(v) / 100.0,
    }),
    Row::Slider(Slider {
        id: 103,
        label: "Fall speed",
        unit: "%",
        min: (range::FALL_SPEED.0 * 100.0) as i32,
        max: (range::FALL_SPEED.1 * 100.0) as i32,
        step: 1.0,
        log: None,
        get: |s| pct(s.snow.fall_speed),
        set: |s, v| s.snow.fall_speed = f64::from(v) / 100.0,
    }),
    Row::Slider(Slider {
        id: 106,
        label: "Sway",
        unit: "%",
        min: 0,
        max: 200,
        step: 1.0,
        log: None,
        get: |s| pct(s.snow.sway),
        set: |s, v| s.snow.sway = f64::from(v) / 100.0,
    }),
    // Realistic only: each flake spins on its own axis, 100 % = up to a
    // third of a turn a second (core::particles::SPIN_TURNS). Only big,
    // sharp, slow flakes and near blurred discs show it.
    Row::Slider(Slider {
        id: 104,
        label: "Flake rotation",
        unit: "%",
        min: (range::ROTATION.0 * 100.0) as i32,
        max: (range::ROTATION.1 * 100.0) as i32,
        step: 1.0,
        log: None,
        get: |s| pct(s.snow.rotation),
        set: |s, v| s.snow.rotation = f64::from(v) / 100.0,
    }),
    // Realistic only: how close the nearest (biggest, most blurred) flakes
    // come, 100 % = 1.05 m, on a log scale with 100 % in the middle
    // (core::particles::Z_NEAR).
    Row::Slider(Slider {
        id: 109,
        label: "Near distance",
        unit: "%",
        min: 0,
        max: FAR_STEPS,
        step: 1.0,
        log: Some((range::NEAR.0 * 100.0, range::NEAR.1 * 100.0)),
        get: |s| near_slider().position(s.snow.near * 100.0),
        set: |s, v| s.snow.near = near_slider().value(v) / 100.0,
    }),
    // Realistic only: how far into the snow one sees, 100 % = as designed, on
    // a log scale with 100 % in the middle. Far flakes are most of Realistic's
    // GPU work (core::particles::far_limits).
    Row::Slider(Slider {
        id: 108,
        label: "Far distance",
        unit: "%",
        min: 0,
        max: FAR_STEPS,
        step: 1.0,
        log: Some((range::FAR.0 * 100.0, range::FAR.1 * 100.0)),
        get: |s| far_slider().position(s.snow.far * 100.0),
        set: |s, v| s.snow.far = far_slider().value(v) / 100.0,
    }),
    Row::Combo(ID_PLACEMENT, "Snow falls"),
    Row::Slider(Slider {
        id: 105,
        label: "Amount of coverage",
        unit: "%",
        min: 0,
        max: 100,
        step: 1.0,
        log: None,
        get: |s| pct(s.coverage),
        set: |s, v| s.coverage = f64::from(v) / 100.0,
    }),
    Row::Combo(ID_MONITORS, "Snow on"),
];

const WIND_ROWS: &[Row] = &[
    Row::Toggle(ID_WIND, "Wind"),
    Row::Slider(Slider {
        id: 110,
        label: "Wind strength",
        unit: "px/s",
        min: range::WIND_STRENGTH.0 as i32,
        max: range::WIND_STRENGTH.1 as i32,
        step: 1.0,
        log: None,
        get: |s| s.wind.strength.round() as i32,
        set: |s, v| s.wind.strength = f64::from(v),
    }),
    Row::Slider(Slider {
        id: 111,
        label: "Gusts per minute",
        unit: "",
        min: range::GUSTS.0 as i32,
        max: range::GUSTS.1 as i32,
        step: 1.0,
        log: None,
        get: |s| s.wind.gusts_per_minute.round() as i32,
        set: |s, v| s.wind.gusts_per_minute = f64::from(v),
    }),
    Row::Slider(Slider {
        id: 112,
        label: "Gust length",
        unit: "s",
        // Half seconds.
        min: (range::GUST_SECONDS.0 * 2.0) as i32,
        max: (range::GUST_SECONDS.1 * 2.0) as i32,
        step: 0.5,
        log: None,
        get: |s| (s.wind.gust_seconds * 2.0).round() as i32,
        set: |s, v| s.wind.gust_seconds = f64::from(v) / 2.0,
    }),
    Row::Slider(Slider {
        id: 113,
        label: "Randomness",
        unit: "%",
        min: 0,
        max: 200,
        step: 1.0,
        log: None,
        get: |s| pct(s.wind.randomness),
        set: |s, v| s.wind.randomness = f64::from(v) / 100.0,
    }),
];

/// One spindrift layer's four sliders; `first` is the first id.
macro_rules! drift_rows {
    ($first:expr, $($layer:ident).+) => {
        [
            Row::Slider(Slider {
                id: $first,
                label: "Opacity",
                unit: "%",
                min: 0,
                max: 100,
                step: 1.0,
                log: None,
                get: |s| (s.$($layer).+.opacity * 100.0).round() as i32,
                set: |s, v| s.$($layer).+.opacity = v as f32 / 100.0,
            }),
            Row::Slider(Slider {
                id: $first + 1,
                label: "Height in light wind",
                unit: "px",
                min: range::DRIFT_HEIGHT.0 as i32,
                max: range::DRIFT_HEIGHT.1 as i32,
                step: 1.0,
                log: None,
                get: |s| s.$($layer).+.height_min.round() as i32,
                set: |s, v| {
                    let l = &mut s.$($layer).+;
                    l.height_min = v as f32;
                    l.height_max = l.height_max.max(l.height_min);
                },
            }),
            Row::Slider(Slider {
                id: $first + 2,
                label: "Height in a gale",
                unit: "px",
                min: range::DRIFT_HEIGHT.0 as i32,
                max: range::DRIFT_HEIGHT.1 as i32,
                step: 1.0,
                log: None,
                get: |s| s.$($layer).+.height_max.round() as i32,
                set: |s, v| {
                    let l = &mut s.$($layer).+;
                    l.height_max = v as f32;
                    l.height_min = l.height_min.min(l.height_max);
                },
            }),
            Row::Slider(Slider {
                id: $first + 3,
                label: "Streak size",
                unit: "px",
                min: range::DRIFT_NOISE.0 as i32,
                max: range::DRIFT_NOISE.1 as i32,
                step: 1.0,
                log: None,
                get: |s| s.$($layer).+.noise_height.round() as i32,
                set: |s, v| s.$($layer).+.noise_height = v as f32,
            }),
        ]
    };
}

const STREAM_ROWS: [Row; 4] = drift_rows!(150, pile.streams);
const HAZE_ROWS: [Row; 4] = drift_rows!(154, pile.haze);

const SPINDRIFT_ROWS: &[Row] = &[
    Row::Note("Snow that wind above about 45 px/s blows off the pile at the bottom of the screen."),
    Row::Slider(Slider {
        id: 125,
        label: "Spindrift",
        unit: "%",
        min: 0,
        max: 300,
        step: 1.0,
        log: None,
        get: |s| pct(s.pile.spindrift),
        set: |s, v| s.pile.spindrift = f64::from(v) / 100.0,
    }),
    Row::Heading("Bright streams off the crests"),
    STREAM_ROWS[0],
    STREAM_ROWS[1],
    STREAM_ROWS[2],
    STREAM_ROWS[3],
    Row::Heading("Haze rising from the snow"),
    HAZE_ROWS[0],
    HAZE_ROWS[1],
    HAZE_ROWS[2],
    HAZE_ROWS[3],
];

const PILE_ROWS: &[Row] = &[
    Row::Toggle(ID_PILE, "Snow piles up at the bottom of the screen"),
    Row::Slider(Slider {
        id: 120,
        label: "Deepest snow",
        unit: "px",
        min: 4,
        max: 200,
        step: 1.0,
        log: None,
        get: |s| s.pile.params.max_depth.round() as i32,
        set: |s, v| {
            s.pile.params.max_depth = f64::from(v);
            s.pile.min_depth = s.pile.min_depth.min(s.pile.params.max_depth);
        },
    }),
    Row::Slider(Slider {
        id: 124,
        label: "Shallowest snow",
        unit: "px",
        min: 0,
        max: 200,
        step: 1.0,
        log: None,
        get: |s| s.pile.min_depth.round() as i32,
        set: |s, v| {
            s.pile.min_depth = f64::from(v);
            s.pile.params.max_depth = s.pile.params.max_depth.max(s.pile.min_depth);
        },
    }),
    Row::Slider(Slider {
        id: 121,
        label: "Pile growth",
        unit: "×",
        min: 0,
        max: 20,
        step: 1.0,
        log: None,
        get: |s| s.pile.params.growth.round() as i32,
        set: |s, v| s.pile.params.growth = f64::from(v),
    }),
    Row::Slider(Slider {
        id: 122,
        label: "Melting",
        unit: "px/min",
        min: 0,
        max: 20,
        step: 1.0,
        log: None,
        get: |s| s.pile.params.melt_rate.round() as i32,
        set: |s, v| s.pile.params.melt_rate = f64::from(v),
    }),
    Row::Slider(Slider {
        id: 123,
        label: "Wind erosion",
        unit: "×",
        min: 0,
        max: 10,
        step: 1.0,
        log: None,
        get: |s| s.pile.params.erosion.round() as i32,
        set: |s, v| s.pile.params.erosion = f64::from(v),
    }),
    Row::Button(ID_CLEAR_PILES, "Clear snow piles"),
    Row::Toggle(ID_WINDOW_PILE, "Snow piles up on top of windows"),
    Row::Slider(Slider {
        id: 130,
        label: "Deepest on windows",
        unit: "px",
        min: range::WINDOW_DEPTH.0 as i32,
        max: range::WINDOW_DEPTH.1 as i32,
        step: 1.0,
        log: None,
        get: |s| s.pile.window_max_depth.round() as i32,
        set: |s, v| s.pile.window_max_depth = f64::from(v),
    }),
    Row::Slider(Slider {
        id: 131,
        label: "Wind erosion on windows",
        unit: "×",
        min: 0,
        max: 10,
        step: 1.0,
        log: None,
        get: |s| s.pile.window_erosion.round() as i32,
        set: |s, v| s.pile.window_erosion = f64::from(v),
    }),
    Row::Toggle(ID_CRUMBLE, "Crumble when windows move"),
];

const SANTA_ROWS: &[Row] = &[
    Row::Toggle(ID_SANTA, "Santa flies across the screens every few minutes"),
    Row::Slider(Slider {
        id: 140,
        label: "Minutes between flights",
        unit: "min",
        // Half minutes.
        min: 1,
        max: 120,
        step: 0.5,
        log: None,
        get: |s| (s.santa.params.interval * 2.0).round().max(1.0) as i32,
        set: |s, v| s.santa.params.interval = f64::from(v) / 2.0,
    }),
    Row::Slider(Slider {
        id: 141,
        label: "Santa's speed",
        unit: "px/s",
        // Tens of px/s.
        min: (santa_limits::SPEED.0 / 10.0) as i32,
        max: (santa_limits::SPEED.1 / 10.0) as i32,
        step: 10.0,
        log: None,
        get: |s| (s.santa.params.speed / 10.0).round() as i32,
        set: |s, v| s.santa.params.speed = f64::from(v) * 10.0,
    }),
    Row::Slider(Slider {
        id: 142,
        label: "Wind on Santa",
        unit: "%",
        min: 0,
        max: (santa_limits::WIND.1 * 100.0) as i32,
        step: 1.0,
        log: None,
        get: |s| pct(s.santa.params.wind),
        set: |s, v| s.santa.params.wind = f64::from(v) / 100.0,
    }),
    Row::Slider(Slider {
        id: 143,
        label: "Smallest Santa",
        unit: "%",
        min: (santa_limits::SIZE.0 * 100.0) as i32,
        max: (santa_limits::SIZE.1 * 100.0) as i32,
        step: 1.0,
        log: None,
        get: |s| pct(s.santa.params.size_min),
        set: |s, v| {
            s.santa.params.size_min = f64::from(v) / 100.0;
            s.santa.params.size_max = s.santa.params.size_max.max(s.santa.params.size_min);
        },
    }),
    Row::Slider(Slider {
        id: 144,
        label: "Largest Santa",
        unit: "%",
        min: (santa_limits::SIZE.0 * 100.0) as i32,
        max: (santa_limits::SIZE.1 * 100.0) as i32,
        step: 1.0,
        log: None,
        get: |s| pct(s.santa.params.size_max),
        set: |s, v| {
            s.santa.params.size_max = f64::from(v) / 100.0;
            s.santa.params.size_min = s.santa.params.size_min.min(s.santa.params.size_max);
        },
    }),
    Row::Slider(Slider {
        id: 145,
        label: "Snow in front of Santa",
        unit: "%",
        min: 0,
        max: 100,
        step: 1.0,
        log: None,
        get: |s| pct(s.santa.front_snow),
        set: |s, v| s.santa.front_snow = f64::from(v) / 100.0,
    }),
    Row::Combo(ID_SANTA_MONITORS, "Santa flies over"),
];

const APPLICATION_ROWS: &[Row] = &[
    Row::Combo(ID_RATE, "Frame rate"),
    Row::Toggle(ID_BATTERY, "Pause the snow on battery"),
    Row::Toggle(
        ID_ANIMATIONS,
        "Pause the snow while Windows animations are off",
    ),
    Row::Toggle(ID_AUTOSTART, "Start with Windows"),
    Row::Combo(ID_THEME, "Settings theme"),
    Row::Toggle(ID_UPDATES, "Check GitHub for a new version once a day"),
    Row::Toggle(ID_STATS, "Log frame statistics every 10 seconds"),
    Row::Note("To %LOCALAPPDATA%\\Snowdrift\\snowdrift.log, for troubleshooting."),
];

static TABS: [Tab; 7] = [
    Tab {
        name: "Presets",
        rows: &[Row::Presets],
        // Nothing of its own: Reset to defaults is hidden on this tab.
        reset: |_, _| {},
    },
    Tab {
        name: "Snow",
        rows: SNOW_ROWS,
        reset: |s, d| {
            // The current style's own defaults.
            s.reset_style();
            s.monitors = d.monitors;
        },
    },
    Tab {
        name: "Wind",
        rows: WIND_ROWS,
        reset: |s, d| s.wind = d.wind,
    },
    Tab {
        name: "Spindrift",
        rows: SPINDRIFT_ROWS,
        reset: |s, d| {
            s.pile.spindrift = d.pile.spindrift;
            s.pile.streams = d.pile.streams;
            s.pile.haze = d.pile.haze;
        },
    },
    Tab {
        name: "Snow piles",
        rows: PILE_ROWS,
        reset: |s, d| {
            s.pile = PileSettings {
                spindrift: s.pile.spindrift,
                streams: s.pile.streams,
                haze: s.pile.haze,
                ..d.pile
            }
        },
    },
    Tab {
        name: "Santa",
        rows: SANTA_ROWS,
        reset: |s, d| s.santa = d.santa,
    },
    Tab {
        name: "Application",
        rows: APPLICATION_ROWS,
        reset: |s, d| {
            s.frame_divisor = d.frame_divisor;
            s.pause_on_battery = d.pause_on_battery;
            s.pause_without_animations = d.pause_without_animations;
            s.ui_theme = d.ui_theme;
            s.debug_stats = d.debug_stats;
            s.check_updates = d.check_updates;
        },
    },
];

fn sliders() -> impl Iterator<Item = &'static Slider> {
    TABS.iter().flat_map(|t| t.rows).filter_map(|r| match r {
        Row::Slider(sl) => Some(sl),
        _ => None,
    })
}

fn slider(id: i32) -> Option<&'static Slider> {
    sliders().find(|s| s.id == id)
}

fn toggle_get(id: i32, s: &Settings) -> bool {
    match id {
        ID_WIND => s.wind.enabled,
        ID_BATTERY => s.pause_on_battery,
        ID_AUTOSTART => store::autostart(),
        ID_PILE => s.pile.bottom,
        ID_WINDOW_PILE => s.pile.windows,
        ID_CRUMBLE => s.pile.window_crumble,
        ID_SANTA => s.santa.enabled,
        ID_ANIMATIONS => s.pause_without_animations,
        ID_STATS => s.debug_stats,
        ID_UPDATES => s.check_updates,
        _ => false,
    }
}

fn toggle_set(id: i32, on: bool) {
    if id == ID_AUTOSTART {
        store::set_autostart(on);
        return;
    }
    store::update(|s| match id {
        ID_WIND => s.wind.enabled = on,
        ID_BATTERY => s.pause_on_battery = on,
        ID_PILE => s.pile.bottom = on,
        ID_WINDOW_PILE => s.pile.windows = on,
        ID_CRUMBLE => s.pile.window_crumble = on,
        ID_SANTA => s.santa.enabled = on,
        ID_ANIMATIONS => s.pause_without_animations = on,
        ID_STATS => s.debug_stats = on,
        ID_UPDATES => s.check_updates = on,
        _ => {}
    });
}

const RATE_NAMES: [&str; MAX_DIVISOR as usize] = [
    "Every screen refresh",
    "Half the refresh rate",
    "A third of the refresh rate",
    "A quarter of the refresh rate",
];

/// The rates a divisor gives on the connected monitors, e.g. " (30 fps)" or
/// " (30 / 72 fps)"; empty if unknown.
fn fps_note(divisor: u32, rates: &[u32]) -> String {
    let mut fps: Vec<u32> = rates
        .iter()
        .map(|&hz| (f64::from(hz) / f64::from(divisor)).round() as u32)
        .collect();
    fps.sort_unstable();
    fps.dedup();
    if fps.is_empty() {
        return String::new();
    }
    let list: Vec<String> = fps.iter().map(u32::to_string).collect();
    format!(" ({} fps)", list.join(" / "))
}

/// The "Snow on" choices: all, the main one, each connected display, and the
/// saved choice if it is none of these (a list typed into settings.ini).
fn monitor_choices(current: Monitors) -> Vec<(String, Monitors)> {
    let mut list = vec![
        ("All monitors".to_string(), Monitors::ALL),
        ("The main monitor only".to_string(), Monitors::PRIMARY),
    ];
    let mut mons = crate::app::monitors();
    mons.sort_by_key(|m| m.number);
    if mons.len() > 1 {
        for m in mons.iter().filter(|m| m.number > 0) {
            let r = m.rect;
            list.push((
                format!(
                    "Display {} only ({}×{}{})",
                    m.number,
                    r.right - r.left,
                    r.bottom - r.top,
                    if m.primary { ", main" } else { "" }
                ),
                Monitors::display(m.number),
            ));
        }
    }
    if !list.iter().any(|(_, m)| *m == current) {
        list.push((format!("Displays {}", current.to_text()), current));
    }
    list
}

/// The monitors a monitor drop-down sets: "Snow on" or "Santa flies over".
fn monitors_of(id: i32, s: &Settings) -> Monitors {
    if id == ID_SANTA_MONITORS {
        s.santa.monitors
    } else {
        s.monitors
    }
}

/// A monitor drop-down's choices, in its order, from when it was filled.
fn monitor_choice_list(id: i32) -> Vec<Monitors> {
    MONITOR_CHOICES.with(|c| {
        c.borrow()
            .iter()
            .find(|(k, _)| *k == id)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    })
}

/// A drop-down's label, as its accessible name.
fn combo_label(id: i32) -> &'static str {
    TABS.iter()
        .flat_map(|t| t.rows)
        .find_map(|r| match r {
            Row::Combo(i, label) if *i == id => Some(*label),
            _ => None,
        })
        .unwrap_or("")
}

fn combo_items(id: i32, s: &Settings) -> Vec<String> {
    let owned = |items: &[&str]| items.iter().map(|t| t.to_string()).collect();
    match id {
        ID_PLACEMENT => owned(&["Behind windows", "In front of windows"]),
        ID_STYLE => owned(&["Classic", "Realistic"]),
        ID_THEME => owned(&["Same as system", "Light", "Dark"]),
        ID_RATE => {
            let rates: Vec<u32> = crate::app::monitors()
                .iter()
                .map(|m| m.hz)
                .filter(|&hz| hz > 0)
                .collect();
            RATE_NAMES
                .iter()
                .enumerate()
                .map(|(i, name)| format!("{name}{}", fps_note(i as u32 + 1, &rates)))
                .collect()
        }
        ID_MONITORS | ID_SANTA_MONITORS => {
            let choices = monitor_choices(monitors_of(id, s));
            MONITOR_CHOICES.with(|c| {
                let mut c = c.borrow_mut();
                c.retain(|(k, _)| *k != id);
                c.push((id, choices.iter().map(|x| x.1).collect()));
            });
            choices.into_iter().map(|(t, _)| t).collect()
        }
        _ => Vec::new(),
    }
}

fn combo_get(id: i32, s: &Settings) -> usize {
    match id {
        ID_PLACEMENT => usize::from(s.placement == Placement::AboveWindows),
        ID_STYLE => usize::from(s.snow.style == Style::Realistic),
        ID_THEME => match s.ui_theme {
            UiTheme::System => 0,
            UiTheme::Light => 1,
            UiTheme::Dark => 2,
        },
        ID_RATE => s.frame_divisor as usize - 1,
        ID_MONITORS | ID_SANTA_MONITORS => {
            let current = monitors_of(id, s);
            monitor_choice_list(id)
                .iter()
                .position(|m| *m == current)
                .unwrap_or(0)
        }
        _ => 0,
    }
}

fn combo_set(id: i32, i: usize) {
    let choice = monitor_choice_list(id).get(i).copied();
    store::update(|s| match id {
        ID_PLACEMENT => {
            s.placement = if i == 1 {
                Placement::AboveWindows
            } else {
                Placement::Desktop
            }
        }
        ID_SANTA_MONITORS => s.santa.monitors = choice.unwrap_or(Monitors::ALL),
        ID_STYLE => s.switch_style(if i == 1 {
            Style::Realistic
        } else {
            Style::Classic
        }),
        ID_THEME => {
            s.ui_theme = match i {
                1 => UiTheme::Light,
                2 => UiTheme::Dark,
                _ => UiTheme::System,
            }
        }
        ID_RATE => s.frame_divisor = i as u32 + 1,
        ID_MONITORS => s.monitors = choice.unwrap_or(Monitors::ALL),
        _ => {}
    });
}

/// Whether a control is usable with these settings (rows grey out while the
/// switch they depend on is off, as in GNOME's preferences).
fn enabled(id: i32, s: &Settings) -> bool {
    let wind = s.wind.enabled;
    let bottom = s.pile.bottom;
    match id {
        110..=113 => wind,
        125 => wind && bottom,
        150..=157 => wind && bottom && s.pile.spindrift > 0.0,
        120..=122 | 124 | ID_CLEAR_PILES => bottom,
        123 => bottom && wind,
        130 | ID_CRUMBLE => s.pile.windows,
        131 => s.pile.windows && wind,
        105 => s.placement == Placement::AboveWindows,
        106 => s.snow.style == Style::Classic,
        104 | 108 | 109 => s.snow.style == Style::Realistic,
        142 => s.santa.enabled && wind,
        140..=145 | ID_SANTA_MONITORS => s.santa.enabled,
        _ => true,
    }
}

/// Accessible names for controls whose label is a separate static text.
struct AccNames {
    service: Option<IAccPropServices>,
}

impl AccNames {
    fn new() -> Self {
        let service =
            unsafe { CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER).ok() };
        Self { service }
    }

    /// Help text Narrator reads after the name.
    fn describe(&self, hwnd: HWND, text: &str) {
        if let Some(s) = &self.service {
            unsafe {
                let _ = s.SetHwndPropStr(
                    hwnd,
                    OBJID_CLIENT.0 as u32,
                    CHILDID_SELF,
                    PROPID_ACC_DESCRIPTION,
                    &HSTRING::from(text),
                );
            }
        }
    }

    fn set(&self, hwnd: HWND, name: &str) {
        if let Some(s) = &self.service {
            unsafe {
                let _ = s.SetHwndPropStr(
                    hwnd,
                    OBJID_CLIENT.0 as u32,
                    CHILDID_SELF,
                    PROPID_ACC_NAME,
                    &HSTRING::from(name),
                );
            }
        }
    }
}

struct State {
    /// Layout DPI: the window's DPI times the Windows text size (see build).
    dpi: u32,
    /// The window's own DPI.
    window_dpi: u32,
    palette: Palette,
    font: HFONT,
    tab_font: HFONT,
    heading_font: HFONT,
    bg_brush: HBRUSH,
    field_brush: HBRUSH,
    list_brush: HBRUSH,
    /// Segoe MDL2 Assets, for the drop-down lists' chevron.
    glyph_font: HFONT,
    icons: [HICON; 2],
    /// Every child, and the tab it belongs to (None: always shown).
    children: Vec<(HWND, Option<usize>)>,
    /// The frame drawn around each number box: slider id, rectangle (px), tab.
    boxes: Vec<(i32, RECT, usize)>,
    /// Bottom of the tab strip, px.
    tabs_bottom: i32,
    /// The frame painted around the presets list, px.
    list_frame: RECT,
    names: AccNames,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    /// The last input in the window was the keyboard: focus outlines show
    /// (Windows 10 shows them after Tab or arrows, never after a click).
    static KEYBOARD: Cell<bool> = const { Cell::new(false) };
    /// The tab shown; kept across rebuilds.
    static TAB: Cell<usize> = const { Cell::new(0) };
    /// The "Snow on" and "Santa flies over" lists' choices, by control id,
    /// from when the window was built (listing the monitors is too slow to
    /// repeat on every slider move).
    static MONITOR_CHOICES: RefCell<Vec<(i32, Vec<Monitors>)>> = const { RefCell::new(Vec::new()) };
    /// The custom preset selected; kept across rebuilds.
    static PRESET_SEL: Cell<Option<usize>> = const { Cell::new(None) };
    /// What the Presets tab last did ("Preset "X" has been loaded.").
    static STATUS: RefCell<String> = const { RefCell::new(String::new()) };
    /// The name box over a row being named, and that row.
    static RENAMING: Cell<Option<(isize, usize)>> = const { Cell::new(None) };
    /// The tooltip window of the preset tiles (0: none yet).
    static TOOLTIP: Cell<isize> = const { Cell::new(0) };
    /// A custom preset pressed on, or being dragged to a new place.
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
}

/// A press on a custom preset; past the drag distance it becomes a drag.
#[derive(Clone, Copy)]
struct Drag {
    /// The row pressed on.
    from: usize,
    /// Where the press was, list client px.
    start: POINT,
    /// Moved past the system's drag distance.
    active: bool,
    /// The gap it would drop into: 0 above the first row, count below the last.
    gap: usize,
}

/// The presets list's timer that scrolls it while a drag is at its edge.
const DRAG_SCROLL_TIMER: usize = 7;
/// MK_LBUTTON, in a mouse message's wParam.
const MK_LBUTTON: usize = 0x1;

fn with_state<R>(f: impl FnOnce(&State) -> R) -> Option<R> {
    STATE.with(|st| st.borrow().as_ref().map(f))
}

/// Opens the window, or brings it to the front if it is open.
pub fn open() -> Result<()> {
    let existing = HWND(HWND_OPEN.load(Ordering::Relaxed) as *mut _);
    unsafe {
        if !existing.is_invalid() {
            let _ = ShowWindow(existing, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(existing);
            return Ok(());
        }
        let icc = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
        // For the accessible names (IAccPropServices); fine if already done.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        start_gdiplus();

        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("SnowdriftSettings"),
            // Painted in WM_ERASEBKGND with the theme's colour.
            hbrBackground: HBRUSH::default(),
            hCursor: windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                None,
                windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
            )?,
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly when already registered
        let hwnd = CreateWindowExW(
            WS_EX_CONTROLPARENT,
            w!("SnowdriftSettings"),
            w!("Snowdrift settings"),
            window_style(),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            100,
            100,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        HWND_OPEN.store(hwnd.0 as isize, Ordering::Relaxed);
        if let Err(e) = build(hwnd, GetDpiForWindow(hwnd)) {
            // Not left behind blank: the next try starts afresh.
            let _ = DestroyWindow(hwnd);
            return Err(e);
        }
        keep_on_screen(hwnd);
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

fn window_style() -> WINDOW_STYLE {
    WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN
}

/// Lets Tab, arrows and Enter move between controls, and Ctrl+Tab /
/// Ctrl+Page Down switch tabs. Call from the message loop before
/// translating; true means the message was handled.
pub fn dialog_message(msg: &MSG) -> bool {
    let hwnd = HWND(HWND_OPEN.load(Ordering::Relaxed) as *mut _);
    if hwnd.is_invalid() {
        return false;
    }
    if crate::dropdown::key(msg) {
        return true;
    }
    unsafe {
        if msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd).as_bool() {
            let keys = matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN);
            let mouse = matches!(
                msg.message,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONDBLCLK
            );
            if (keys || mouse) && KEYBOARD.get() != keys {
                KEYBOARD.set(keys);
                // Redraw the focused control with or without its outline.
                let f = GetFocus();
                if !f.is_invalid() {
                    let _ = InvalidateRect(Some(f), None, true);
                }
            }
        }
        // Naming a preset: Enter keeps the name, Esc the one it had.
        if msg.message == WM_KEYDOWN
            && let Some((edit, _)) = RENAMING.get()
            && msg.hwnd.0 as isize == edit
        {
            let k = msg.wParam.0 as u16;
            if k == VK_RETURN.0 || k == VK_ESCAPE.0 {
                finish_rename(hwnd, k == VK_RETURN.0);
                let _ = SetFocus(Some(item(hwnd, ID_PRESET_LIST)));
                return true;
            }
        }
        // Esc while dragging a preset puts it back.
        if msg.message == WM_KEYDOWN
            && msg.wParam.0 as u16 == VK_ESCAPE.0
            && DRAG.get().is_some_and(|d| d.active)
        {
            cancel_drag(item(hwnd, ID_PRESET_LIST));
            return true;
        }
        // On the presets list: Alt+Up and Alt+Down move the selected preset.
        if msg.message == WM_SYSKEYDOWN && msg.hwnd == item(hwnd, ID_PRESET_LIST) {
            let k = msg.wParam.0 as u16;
            if (k == VK_UP.0 || k == VK_DOWN.0) && DRAG.get().is_none() {
                if let Some(i) = list_selection(hwnd) {
                    if k == VK_UP.0 && i > 0 {
                        move_preset(hwnd, i, i - 1);
                    } else if k == VK_DOWN.0 {
                        move_preset(hwnd, i, i + 2);
                    }
                }
                return true;
            }
        }
        // On the presets list: Delete deletes (after asking), F2 renames.
        if msg.message == WM_KEYDOWN && msg.hwnd == item(hwnd, ID_PRESET_LIST) {
            let k = msg.wParam.0 as u16;
            if k == VK_DELETE.0 {
                delete_selected(hwnd);
                return true;
            }
            if k == VK_F2.0 {
                if let Some(i) = list_selection(hwnd) {
                    start_rename(hwnd, i);
                }
                return true;
            }
        }
        // F4, Alt+Down or Alt+Up on a drop-down opens our list, not the native one.
        if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
            let k = msg.wParam.0 as u16;
            let id = GetDlgCtrlID(msg.hwnd);
            let alt = msg.message == WM_SYSKEYDOWN;
            if (300..400).contains(&id)
                && IsChild(hwnd, msg.hwnd).as_bool()
                && ((k == VK_F4.0 && !alt) || (alt && (k == VK_DOWN.0 || k == VK_UP.0)))
            {
                open_list(msg.hwnd, false);
                return true;
            }
        }
        if msg.message == WM_KEYDOWN
            && (msg.hwnd == hwnd || IsChild(hwnd, msg.hwnd).as_bool())
            && GetKeyState(i32::from(VK_CONTROL.0)) < 0
        {
            let key = msg.wParam.0 as u16;
            let shift = GetKeyState(i32::from(VK_SHIFT.0)) < 0;
            let step = if key == VK_TAB.0 {
                Some(if shift { TABS.len() - 1 } else { 1 })
            } else if key == VK_NEXT.0 {
                Some(1)
            } else if key == VK_PRIOR.0 {
                Some(TABS.len() - 1)
            } else {
                None
            };
            if let Some(step) = step {
                let next = (TAB.get() + step) % TABS.len();
                show_tab(hwnd, next);
                let _ = SetFocus(Some(item(hwnd, ID_TAB0 + next as i32)));
                return true;
            }
        }
        IsDialogMessageW(hwnd, msg).as_bool()
    }
}

fn scale(v: i32, dpi: u32) -> i32 {
    (v as i64 * dpi as i64 / 96) as i32
}

/// The part of the window's monitor that taskbars leave free.
fn work_area(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info)
            .as_bool()
            .then_some(info.rcWork)
    }
}

/// Moves the window up or left when Windows placed part of it past the edge
/// of the screen.
fn keep_on_screen(hwnd: HWND) {
    let mut r = RECT::default();
    let Some(work) = work_area(hwnd) else { return };
    unsafe {
        if GetWindowRect(hwnd, &mut r).is_err() {
            return;
        }
        let x = r.left.min(work.right - (r.right - r.left)).max(work.left);
        let y = r.top.min(work.bottom - (r.bottom - r.top)).max(work.top);
        if (x, y) != (r.left, r.top) {
            let _ = SetWindowPos(
                hwnd,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// The smallest the layout shrinks to fit a small screen.
const MIN_FIT: f32 = 0.6;

/// How much to shrink a window `outer` px in size, `client` of them its
/// content, to fit in `work` px (1: it fits).
fn fit_factor(outer: (i32, i32), client: (i32, i32), work: (i32, i32)) -> f32 {
    let f = |outer: i32, client: i32, work: i32| {
        if outer <= work {
            1.0
        } else {
            (work - (outer - client)) as f32 / client.max(1) as f32
        }
    };
    f(outer.0, client.0, work.0)
        .min(f(outer.1, client.1, work.1))
        .clamp(MIN_FIT, 1.0)
}

/// Creates every control for `dpi` and the current theme, and sizes the
/// window to fit the tallest tab. On a screen too small for that (a high
/// scale or a large text size) everything is made smaller.
unsafe fn build(hwnd: HWND, dpi: u32) -> Result<()> {
    unsafe {
        build_at(hwnd, dpi, 1.0)?;
        let (mut outer, mut client) = (RECT::default(), RECT::default());
        if let Some(work) = work_area(hwnd)
            && GetWindowRect(hwnd, &mut outer).is_ok()
            && GetClientRect(hwnd, &mut client).is_ok()
        {
            let size = |r: RECT| (r.right - r.left, r.bottom - r.top);
            let fit = fit_factor(size(outer), size(client), size(work));
            if fit < 1.0 {
                // A little less, for what rounding adds.
                build_at(hwnd, dpi, fit * 0.99)?;
            }
        }
    }
    Ok(())
}

/// `build` for an open window, which closes if that fails: half its controls
/// would be missing.
fn rebuild(hwnd: HWND, dpi: u32) {
    unsafe {
        if let Err(e) = build(hwnd, dpi) {
            crate::log(&format!("settings window closed: {e}"));
            let _ = DestroyWindow(hwnd);
        }
    }
}

/// `build` with everything `fit` times its usual size.
unsafe fn build_at(hwnd: HWND, dpi: u32, fit: f32) -> Result<()> {
    unsafe {
        let focus_id = {
            let f = GetFocus();
            if !f.is_invalid() && IsChild(hwnd, f).as_bool() {
                GetDlgCtrlID(f)
            } else {
                0
            }
        };
        teardown();
        let s = store::current();
        let palette = Palette::for_theme(s.ui_theme);
        set_dark_title_bar(hwnd, palette.dark);

        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some(&mut metrics as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0).0,
            dpi,
        )?;
        let mut body = metrics.lfMessageFont;
        // Settings > Accessibility > Text size grows the system fonts but not
        // the DPI: lay everything out as if at a DPI that much higher, so the
        // larger text fits (the message font is 12 px at 96 DPI and 100 %).
        let window_dpi = dpi;
        let text_scale =
            (body.lfHeight.unsigned_abs() as f32 / (12.0 * dpi as f32 / 96.0)).clamp(1.0, 2.25);
        let dpi = (dpi as f32 * text_scale * fit).round() as u32;
        body.lfHeight = (body.lfHeight as f32 * fit).round() as i32;
        LAYOUT_DPI.store(dpi, Ordering::Relaxed);
        let font = CreateFontIndirectW(&body);
        let mut lf = body;
        // The message font is 9 pt (12 px at 96 DPI); tabs 15 px, headings 14 px semibold.
        lf.lfHeight = body.lfHeight * 15 / 12;
        let tab_font = CreateFontIndirectW(&lf);
        lf.lfHeight = body.lfHeight * 14 / 12;
        lf.lfWeight = 600;
        let heading_font = CreateFontIndirectW(&lf);
        let mut glyph = body;
        glyph.lfWeight = 400;
        glyph.lfHeight = body.lfHeight * 10 / 12;
        let face: Vec<u16> = "Segoe MDL2 Assets".encode_utf16().collect();
        glyph.lfFaceName = [0; 32];
        glyph.lfFaceName[..face.len()].copy_from_slice(&face);
        let glyph_font = CreateFontIndirectW(&glyph);

        let icons = [
            crate::winicon::snowflake_icon(GetSystemMetricsForDpi(SM_CXSMICON, window_dpi) as u32)?,
            crate::winicon::snowflake_icon(GetSystemMetricsForDpi(SM_CXICON, window_dpi) as u32)?,
        ];
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_SMALL as usize)),
            Some(LPARAM(icons[0].0 as isize)),
        );
        SendMessageW(
            hwnd,
            WM_SETICON,
            Some(WPARAM(ICON_BIG as usize)),
            Some(LPARAM(icons[1].0 as isize)),
        );

        let mut b = Builder {
            hwnd,
            dpi,
            font,
            children: Vec::new(),
            boxes: Vec::new(),
            y: 0,
            tab: None,
            names: AccNames::new(),
            list_frame: RECT::default(),
        };

        // The tab strip: radio buttons, one tab stop, arrows move between them.
        let dc = GetDC(Some(hwnd));
        let old = SelectObject(dc, HGDIOBJ(tab_font.0));
        let mut x = MARGIN - TAB_PAD;
        for (i, t) in TABS.iter().enumerate() {
            let text: Vec<u16> = t.name.encode_utf16().collect();
            let mut size = SIZE::default();
            let _ = GetTextExtentPoint32W(dc, &text, &mut size);
            // Text width in 96-DPI px.
            let w = size.cx * 96 / dpi as i32 + 2 * TAB_PAD;
            let style =
                BS_AUTORADIOBUTTON as u32 | if i == 0 { WS_GROUP.0 | WS_TABSTOP.0 } else { 0 };
            let tb = b.child(
                w!("BUTTON"),
                t.name,
                style,
                ID_TAB0 + i as i32,
                (x, TABS_Y, w, TAB_H),
            );
            uia::attach_tab(tb);
            SendMessageW(
                tb,
                WM_SETFONT,
                Some(WPARAM(tab_font.0 as usize)),
                Some(LPARAM(1)),
            );
            x += w;
        }
        SelectObject(dc, old);
        ReleaseDC(Some(hwnd), dc);

        // The tabs' rows, all at the same place; only one tab shows.
        let top = TABS_Y + TAB_H + 14;
        let mut bottom = top;
        let mut app_end = top;
        for (i, t) in TABS.iter().enumerate() {
            b.y = top;
            b.tab = Some(i);
            let mut headings = 0;
            let mut notes = 0;
            for row in t.rows {
                match row {
                    Row::Slider(sl) => b.slider(sl, &s),
                    Row::Toggle(id, text) => b.toggle(*id, text, toggle_get(*id, &s)),
                    Row::Combo(id, label) => {
                        let cb = b.combo(*id, label, &combo_items(*id, &s));
                        set_combo(cb, combo_get(*id, &s));
                    }
                    Row::Heading(text) => {
                        let h = b.child(
                            w!("STATIC"),
                            text,
                            SS_NOPREFIX,
                            HEADING + i as i32 * 10 + headings,
                            (MARGIN, b.y + 12, WIDTH - 2 * MARGIN, 22),
                        );
                        SendMessageW(
                            h,
                            WM_SETFONT,
                            Some(WPARAM(heading_font.0 as usize)),
                            Some(LPARAM(1)),
                        );
                        headings += 1;
                        b.y += HEADING_H;
                    }
                    Row::Presets => build_presets(&mut b, heading_font),
                    Row::Note(text) => {
                        b.child(
                            w!("STATIC"),
                            text,
                            SS_NOPREFIX,
                            NOTE + i as i32 * 10 + notes,
                            (MARGIN, b.y + 2, WIDTH - 2 * MARGIN, 20),
                        );
                        notes += 1;
                        b.y += NOTE_H;
                    }
                    Row::Button(id, text) => {
                        b.button(*id, text, MARGIN, b.y + 4, 150);
                        b.y += BUTTON_H + 12;
                    }
                }
            }
            bottom = bottom.max(b.y);
            app_end = b.y;
        }
        b.tab = Some(TABS.len() - 1);
        // The Application tab is the last; its version line sits on the
        // tabs' common bottom line, just above the buttons.
        bottom = bottom.max(app_end + 28);
        b.child(
            w!("STATIC"),
            &match crate::update::available() {
                Some(v) => format!(
                    "Snowdrift {}. Version {v} is available from the tray menu.",
                    env!("CARGO_PKG_VERSION")
                ),
                None => format!("Snowdrift {}", env!("CARGO_PKG_VERSION")),
            },
            SS_NOPREFIX | SS_RIGHT,
            ID_VERSION,
            (MARGIN, bottom - 20, WIDTH - 2 * MARGIN, 20),
        );

        b.tab = None;
        let by = bottom + 16;
        b.button(ID_RESET, "Reset to defaults", MARGIN, by, 150);
        b.button(ID_CLOSE, "Close", WIDTH - MARGIN - 110, by, 110);
        let height = by + BUTTON_H + MARGIN;

        let children = std::mem::take(&mut b.children);
        let boxes = std::mem::take(&mut b.boxes);
        let names = std::mem::replace(&mut b.names, AccNames { service: None });
        let list_frame = b.list_frame;
        STATE.with(|st| {
            *st.borrow_mut() = Some(State {
                dpi,
                window_dpi,
                palette,
                font,
                tab_font,
                heading_font,
                bg_brush: CreateSolidBrush(palette.bg.colorref()),
                field_brush: CreateSolidBrush(palette.field.colorref()),
                list_brush: CreateSolidBrush(palette.list.colorref()),
                glyph_font,
                icons,
                children,
                boxes,
                tabs_bottom: scale(TABS_Y + TAB_H, dpi),
                list_frame,
                names,
            })
        });
        sync_enabled(hwnd, &s);
        fill_presets(hwnd);
        show_tab(hwnd, TAB.get());

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: scale(WIDTH, dpi),
            bottom: scale(height, dpi),
        };
        AdjustWindowRectExForDpi(
            &mut rect,
            window_style(),
            false,
            WS_EX_CONTROLPARENT,
            window_dpi,
        )?;
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
        if focus_id != 0 {
            let f = item(hwnd, focus_id);
            if !f.is_invalid() && IsWindowVisible(f).as_bool() {
                let _ = SetFocus(Some(f));
            }
        }
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
    Ok(())
}

/// Destroys the controls and GDI objects of the current layout.
unsafe fn teardown() {
    crate::dropdown::close(false);
    let tip = TOOLTIP.replace(0);
    if tip != 0 {
        unsafe {
            let _ = DestroyWindow(HWND(tip as *mut _));
        }
    }
    if let Some((edit, _)) = RENAMING.take() {
        unsafe {
            let _ = DestroyWindow(HWND(edit as *mut _));
        }
    }
    if let Some(st) = STATE.with(|st| st.borrow_mut().take()) {
        unsafe {
            for (c, _) in st.children {
                let _ = DestroyWindow(c);
            }
            for f in [st.font, st.tab_font, st.heading_font, st.glyph_font] {
                let _ = DeleteObject(HGDIOBJ(f.0));
            }
            for b in [st.bg_brush, st.field_brush, st.list_brush] {
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
            for i in st.icons {
                let _ = DestroyIcon(i);
            }
        }
    }
}

struct Builder {
    hwnd: HWND,
    dpi: u32,
    font: HFONT,
    children: Vec<(HWND, Option<usize>)>,
    boxes: Vec<(i32, RECT, usize)>,
    /// Next row's top, 96-DPI px.
    y: i32,
    /// The tab the controls go on (None: always shown).
    tab: Option<usize>,
    names: AccNames,
    list_frame: RECT,
}

/// Drop-down list heights, 96-DPI px: the closed field (the control is 6 px
/// more), and each item of the open list.
const COMBO_FIELD_H: i32 = 26;
const LIST_ITEM_H: i32 = 32;

thread_local! {
    /// The drop-down list under the pointer, for its darker border.
    static HOT_COMBO: Cell<isize> = const { Cell::new(0) };
}

pub(crate) fn combo_text(cb: HWND, index: isize) -> String {
    if index < 0 {
        return String::new();
    }
    unsafe {
        let len = SendMessageW(cb, CB_GETLBTEXTLEN, Some(WPARAM(index as usize)), None).0;
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = SendMessageW(
            cb,
            CB_GETLBTEXT,
            Some(WPARAM(index as usize)),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
        .0;
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}

/// Paints a closed drop-down list like Windows 10's: a white (dark: black)
/// field with a grey border, darker when hovered, grey while open; the value
/// and a chevron.
unsafe extern "system" fn combo_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let screen = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                // Drawn off screen, then copied in one go: no flash of the face colour.
                let hdc = CreateCompatibleDC(Some(screen));
                let bitmap = CreateCompatibleBitmap(screen, rc.right, rc.bottom);
                let old_bitmap = SelectObject(hdc, HGDIOBJ(bitmap.0));
                if let Some((p, dpi, font, glyph)) =
                    with_state(|st| (st.palette, st.dpi, st.font, st.glyph_font))
                {
                    let on = IsWindowEnabled(hwnd).as_bool();
                    let open = crate::dropdown::open_for() == Some(hwnd)
                        || SendMessageW(hwnd, CB_GETDROPPEDSTATE, None, None).0 != 0;
                    // Keyboard focus only (not after a click), as Windows does.
                    let focus = KEYBOARD.get() && GetFocus() == hwnd && !open;
                    let hot = HOT_COMBO.get() == hwnd.0 as isize;
                    fill(hdc, &rc, if open { p.combo_pressed } else { p.combo });
                    let edge = if !on {
                        p.disabled
                    } else if focus {
                        p.text
                    } else if hot || open {
                        p.combo_border_hot
                    } else {
                        p.combo_border
                    };
                    if let Some(c) = Canvas::new(hdc) {
                        c.stroke_round(
                            rc.left as f32,
                            rc.top as f32,
                            (rc.right - rc.left) as f32,
                            (rc.bottom - rc.top) as f32,
                            0.0,
                            2.0 * dpi as f32 / 96.0,
                            edge,
                        );
                    }
                    let color = if on { p.text } else { p.disabled };
                    let sel = SendMessageW(hwnd, CB_GETCURSEL, None, None).0;
                    let old = SelectObject(hdc, HGDIOBJ(font.0));
                    let tr = RECT {
                        left: rc.left + scale(12, dpi),
                        right: rc.right - scale(34, dpi),
                        ..rc
                    };
                    draw_text(hdc, &combo_text(hwnd, sel), &tr, color, false);
                    SelectObject(hdc, HGDIOBJ(glyph.0));
                    let cr = RECT {
                        left: rc.right - scale(34, dpi),
                        right: rc.right - scale(4, dpi),
                        ..rc
                    };
                    // U+E70D: ChevronDown.
                    draw_text(hdc, "\u{e70d}", &cr, color, true);
                    SelectObject(hdc, old);
                }
                let _ = BitBlt(screen, 0, 0, rc.right, rc.bottom, Some(hdc), 0, 0, SRCCOPY);
                SelectObject(hdc, old_bitmap);
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(hdc);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            // Our own list instead of the native one (see dropdown.rs).
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if IsWindowEnabled(hwnd).as_bool() {
                    // Open first: Narrator, reading the drop-down as it takes
                    // the focus, then says "expanded", not "collapsed".
                    open_list(hwnd, true);
                    let _ = SetFocus(Some(hwnd));
                }
                LRESULT(0)
            }
            WM_UPDATEUISTATE => {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RedrawWindow(
                    Some(hwnd),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_UPDATENOW | RDW_NOERASE,
                );
                r
            }
            WM_MOUSEMOVE => {
                if HOT_COMBO.get() != hwnd.0 as isize {
                    HOT_COMBO.set(hwnd.0 as isize);
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut t);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                // Not passed on: the themed combo box's own hover tracking
                // repaints its native look (and fades it) straight onto the
                // screen when the pointer leaves, which flickered.
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                if HOT_COMBO.get() == hwnd.0 as isize {
                    HOT_COMBO.set(0);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            // The combo box draws its field (and a dotted focus box) straight
            // onto the screen on these, outside WM_PAINT: paint over it at once.
            WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | CB_SETCURSEL | WM_KEYDOWN | WM_CHAR
            | WM_KEYUP => {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let _ = RedrawWindow(
                    Some(hwnd),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_UPDATENOW | RDW_NOERASE,
                );
                r
            }
            WM_NCDESTROY => {
                if HOT_COMBO.get() == hwnd.0 as isize {
                    HOT_COMBO.set(0);
                }
                let _ = RemoveWindowSubclass(hwnd, Some(combo_proc), 1);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

/// Opens a drop-down's list (dropdown.rs) with the window's colours and font.
fn open_list(combo: HWND, by_press: bool) {
    if let Some((p, dpi, font)) = with_state(|st| (st.palette, st.dpi, st.font)) {
        crate::dropdown::open(combo, p, dpi, font, by_press);
    }
}

/// An item of an open drop-down list.
unsafe fn draw_list_item(d: &DRAWITEMSTRUCT) {
    if d.itemID == u32::MAX {
        return;
    }
    let Some((p, dpi, font)) = with_state(|st| (st.palette, st.dpi, st.font)) else {
        return;
    };
    let selected = d.itemState.0 & ODS_SELECTED.0 != 0;
    fill(
        d.hDC,
        &d.rcItem,
        if selected { p.list_selected } else { p.list },
    );
    unsafe {
        let old = SelectObject(d.hDC, HGDIOBJ(font.0));
        let tr = RECT {
            left: d.rcItem.left + scale(12, dpi),
            ..d.rcItem
        };
        draw_text(
            d.hDC,
            &combo_text(d.hwndItem, d.itemID as isize),
            &tr,
            p.text,
            false,
        );
        SelectObject(d.hDC, old);
    }
}

impl Builder {
    /// A child control; `r` is (x, y, width, height) in 96-DPI px.
    fn child(
        &mut self,
        class: PCWSTR,
        text: &str,
        style: u32,
        id: i32,
        r: (i32, i32, i32, i32),
    ) -> HWND {
        let (x, y, w, h) = r;
        let d = self.dpi;
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(text),
                // Hidden until show_tab() picks its tab.
                WINDOW_STYLE(style) | WS_CHILD,
                scale(x, d),
                scale(y, d),
                scale(w, d),
                scale(h, d),
                Some(self.hwnd),
                Some(HMENU(id as isize as *mut _)),
                None,
                None,
            )
            .unwrap_or_default();
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(self.font.0 as usize)),
                Some(LPARAM(1)),
            );
            self.children.push((hwnd, self.tab));
            hwnd
        }
    }

    fn label(&mut self, id: i32, text: &str) {
        self.child(
            w!("STATIC"),
            text,
            SS_NOPREFIX,
            id,
            (MARGIN, self.y + (ROW - 20) / 2 + 1, LABEL_W - 8, 20),
        );
    }

    fn slider(&mut self, sl: &Slider, s: &Settings) {
        self.label(LABEL + sl.id, sl.label);
        let x = MARGIN + LABEL_W;
        let tb = self.child(
            TRACKBAR_CLASSW,
            "",
            TBS_NOTICKS | TBS_FIXEDLENGTH | WS_TABSTOP.0 | WS_GROUP.0,
            sl.id,
            (x, self.y + 2, TRACK_W, ROW - 4),
        );
        self.names.set(tb, sl.label);
        uia::attach_slider(tb);
        let value = (sl.get)(s);
        unsafe {
            SendMessageW(
                tb,
                TBM_SETTHUMBLENGTH,
                Some(WPARAM(scale(22, self.dpi) as usize)),
                None,
            );
            SendMessageW(
                tb,
                TBM_SETRANGEMIN,
                Some(WPARAM(0)),
                Some(LPARAM(sl.min as isize)),
            );
            SendMessageW(
                tb,
                TBM_SETRANGEMAX,
                Some(WPARAM(0)),
                Some(LPARAM(sl.max as isize)),
            );
            SendMessageW(
                tb,
                TBM_SETPAGESIZE,
                Some(WPARAM(0)),
                Some(LPARAM(((sl.max - sl.min) / 10).max(1) as isize)),
            );
            SendMessageW(
                tb,
                TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM(value as isize)),
            );
        }
        // The number box: a borderless edit inside a frame painted by the window.
        let bx = x + TRACK_W + 8;
        let by = self.y + (ROW - EDIT_H) / 2;
        let d = self.dpi;
        let frame = RECT {
            left: scale(bx, d),
            top: scale(by, d),
            right: scale(bx + EDIT_W, d),
            bottom: scale(by + EDIT_H, d),
        };
        if let Some(tab) = self.tab {
            self.boxes.push((sl.id, frame, tab));
        }
        let edit = self.child(
            w!("EDIT"),
            &sl.show(value),
            ES_AUTOHSCROLL as u32 | WS_TABSTOP.0 | WS_GROUP.0,
            EDIT + sl.id,
            (bx + 6, by + 4, EDIT_W - 12, EDIT_H - 8),
        );
        self.names.set(edit, &sl.edit_name());
        if !sl.unit.is_empty() {
            self.child(
                w!("STATIC"),
                sl.unit,
                SS_NOPREFIX,
                UNIT + sl.id,
                (bx + EDIT_W + 6, self.y + (ROW - 20) / 2 + 1, UNIT_W, 20),
            );
        }
        self.y += ROW;
    }

    fn toggle(&mut self, id: i32, text: &str, on: bool) {
        let cb = self.child(
            w!("BUTTON"),
            text,
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0 | WS_GROUP.0,
            id,
            (MARGIN, self.y + 2, WIDTH - 2 * MARGIN, ROW - 4),
        );
        uia::attach_switch(cb);
        unsafe {
            SendMessageW(cb, BM_SETCHECK, Some(WPARAM(on as usize)), None);
        }
        self.y += ROW;
    }

    fn combo(&mut self, id: i32, label: &str, items: &[String]) -> HWND {
        self.label(LABEL + id, label);
        let x = MARGIN + LABEL_W;
        let cb = self.child(
            w!("COMBOBOX"),
            "",
            (CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED | CBS_HASSTRINGS) as u32
                | WS_TABSTOP.0
                | WS_VSCROLL.0
                | WS_GROUP.0,
            id,
            (x, self.y + 1, WIDTH - MARGIN - x, 300),
        );
        self.names.set(cb, label);
        uia::attach_combo(cb);
        unsafe {
            // The closed list is painted by combo_proc; the open list's items by WM_DRAWITEM.
            let _ = SetWindowSubclass(cb, Some(combo_proc), 1, 0);
            SendMessageW(
                cb,
                CB_SETITEMHEIGHT,
                Some(WPARAM(usize::MAX)),
                Some(LPARAM(scale(COMBO_FIELD_H, self.dpi) as isize)),
            );
            SendMessageW(
                cb,
                CB_SETITEMHEIGHT,
                Some(WPARAM(0)),
                Some(LPARAM(scale(LIST_ITEM_H, self.dpi) as isize)),
            );
        }
        for item in items {
            let text = HSTRING::from(item.as_str());
            unsafe {
                SendMessageW(cb, CB_ADDSTRING, None, Some(LPARAM(text.as_ptr() as isize)));
            }
        }
        self.y += ROW;
        cb
    }

    fn button(&mut self, id: i32, text: &str, x: i32, y: i32, w: i32) {
        self.child(
            w!("BUTTON"),
            text,
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0 | WS_GROUP.0,
            id,
            (x, y, w, BUTTON_H),
        );
    }
}

/// The Presets tab: the built-in tiles, the "Custom presets" heading, the
/// list with its buttons, and the line saying what was done.
fn build_presets(b: &mut Builder, heading_font: HFONT) {
    let top = b.y;
    let n = BuiltIn::ALL.len() as i32;
    let tile_w = (WIDTH - 2 * MARGIN - (n - 1) * TILE_GAP) / n;
    for (i, preset) in BuiltIn::ALL.iter().enumerate() {
        let x = MARGIN + i as i32 * (tile_w + TILE_GAP);
        let t = b.child(
            w!("BUTTON"),
            preset.name(),
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0 | WS_GROUP.0,
            ID_TILE0 + i as i32,
            (x, top, tile_w, tile_w),
        );
        b.names.describe(t, preset.blurb());
        add_tooltip(b.hwnd, t, preset.blurb());
    }
    let hy = top + tile_w + 18;
    let h = b.child(
        w!("STATIC"),
        "Custom presets",
        SS_NOPREFIX,
        HEADING,
        (MARGIN, hy, 300, 22),
    );
    unsafe {
        SendMessageW(
            h,
            WM_SETFONT,
            Some(WPARAM(heading_font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
    let ly = hy + 30;
    let list_w = WIDTH - 2 * MARGIN - PRESET_BUTTON_W - 12;
    let d = b.dpi;
    b.list_frame = RECT {
        left: scale(MARGIN, d),
        top: scale(ly, d),
        right: scale(MARGIN + list_w, d),
        bottom: scale(ly + PRESET_LIST_H + 2, d),
    };
    let list = b.child(
        w!("LISTBOX"),
        "",
        (LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT) as u32
            | WS_VSCROLL.0
            | WS_TABSTOP.0
            | WS_GROUP.0
            | WS_CLIPSIBLINGS.0,
        ID_PRESET_LIST,
        (MARGIN + 1, ly + 1, list_w - 2, PRESET_LIST_H),
    );
    b.names.set(list, "Custom presets");
    unsafe {
        let _ = SetWindowSubclass(list, Some(preset_list_proc), 2, 0);
    }
    let bx = MARGIN + list_w + 12;
    b.button(ID_LOAD, "Load", bx, ly, PRESET_BUTTON_W);
    b.button(
        ID_SAVE_NEW,
        "Save as new",
        bx,
        ly + BUTTON_H + 16,
        PRESET_BUTTON_W,
    );
    b.button(ID_SAVE, "Save", bx, ly + 2 * BUTTON_H + 24, PRESET_BUTTON_W);
    b.button(
        ID_RENAME_BUTTON,
        "Rename",
        bx,
        ly + 3 * BUTTON_H + 32,
        PRESET_BUTTON_W,
    );
    b.button(
        ID_DELETE,
        "Delete",
        bx,
        ly + 4 * BUTTON_H + 40,
        PRESET_BUTTON_W,
    );
    let sy = ly + PRESET_LIST_H + 10;
    let status = STATUS.with(|t| t.borrow().clone());
    b.child(
        w!("STATIC"),
        &status,
        SS_NOPREFIX,
        ID_PRESET_STATUS,
        (MARGIN, sy, WIDTH - 2 * MARGIN, 20),
    );
    b.y = sy + 20;
}

/// Shows `text` in a tooltip while the mouse rests on `ctrl`; one tooltip
/// window serves the whole settings window.
fn add_tooltip(owner: HWND, ctrl: HWND, text: &str) {
    unsafe {
        let mut tip = HWND(TOOLTIP.get() as *mut _);
        if tip.is_invalid() {
            tip = CreateWindowExW(
                WS_EX_TOPMOST,
                TOOLTIPS_CLASSW,
                PCWSTR::null(),
                WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX) | WS_POPUP,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                Some(owner),
                None,
                None,
                None,
            )
            .unwrap_or_default();
            if tip.is_invalid() {
                return;
            }
            TOOLTIP.set(tip.0 as isize);
        }
        let wide = HSTRING::from(text);
        let info = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            hwnd: owner,
            uId: ctrl.0 as usize,
            // The tooltip copies the text.
            lpszText: windows::core::PWSTR(wide.as_ptr() as *mut _),
            ..Default::default()
        };
        SendMessageW(
            tip,
            TTM_ADDTOOLW,
            None,
            Some(LPARAM(&info as *const TTTOOLINFOW as isize)),
        );
    }
}

/// The list's names, from the saved presets, and its selection.
fn fill_presets(hwnd: HWND) {
    let list = item(hwnd, ID_PRESET_LIST);
    if list.is_invalid() {
        return;
    }
    let presets = store::presets();
    unsafe {
        SendMessageW(list, LB_RESETCONTENT, None, None);
        for p in &presets {
            let text = HSTRING::from(p.name.as_str());
            SendMessageW(
                list,
                LB_ADDSTRING,
                None,
                Some(LPARAM(text.as_ptr() as isize)),
            );
        }
        let sel = PRESET_SEL.get().filter(|&i| i < presets.len());
        PRESET_SEL.set(sel);
        SendMessageW(
            list,
            LB_SETCURSEL,
            Some(WPARAM(sel.unwrap_or(usize::MAX))),
            None,
        );
        let _ = InvalidateRect(Some(list), None, true);
    }
    sync_preset_buttons(hwnd);
}

fn list_selection(hwnd: HWND) -> Option<usize> {
    let i = unsafe { SendMessageW(item(hwnd, ID_PRESET_LIST), LB_GETCURSEL, None, None).0 };
    usize::try_from(i).ok()
}

/// Load, Save, Rename and Delete need a selected preset.
fn sync_preset_buttons(hwnd: HWND) {
    let any = list_selection(hwnd).is_some();
    for id in [ID_LOAD, ID_SAVE, ID_RENAME_BUTTON, ID_DELETE] {
        let b = item(hwnd, id);
        unsafe {
            if IsWindowEnabled(b).as_bool() != any {
                let _ = EnableWindow(b, any);
                let _ = InvalidateRect(Some(b), None, true);
            }
        }
    }
}

/// Shows (and has Narrator say) what the Presets tab just did.
fn set_status(hwnd: HWND, text: String) {
    let label = item(hwnd, ID_PRESET_STATUS);
    unsafe {
        let _ = SetWindowTextW(label, &HSTRING::from(text.as_str()));
        let _ = InvalidateRect(Some(label), None, true);
    }
    uia::notify(label, &text);
    STATUS.with(|t| *t.borrow_mut() = text);
}

/// Everything but the Application tab from `p`; the other tabs follow.
fn load_preset(hwnd: HWND, name: &str, p: &Settings) {
    finish_rename(hwnd, true);
    store::update(|s| s.apply_preset(p));
    let now = store::current();
    let offered = |id: i32| monitor_choice_list(id).contains(&monitors_of(id, &now));
    if offered(ID_MONITORS) && offered(ID_SANTA_MONITORS) {
        refresh(hwnd);
    } else {
        // A display list "Snow on" or "Santa flies over" does not offer yet:
        // rebuild their choices.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_REBUILD, WPARAM(0), LPARAM(0)) };
    }
    set_status(
        hwnd,
        format!("Preset \u{201c}{name}\u{201d} has been loaded."),
    );
}

fn load_selected(hwnd: HWND) {
    let presets = store::presets();
    if let Some(p) = list_selection(hwnd).and_then(|i| presets.get(i)) {
        load_preset(hwnd, &p.name, &p.settings);
    }
}

/// The current settings as a new preset at the end of the list, selected,
/// with its name ready to type over.
fn save_new_preset(hwnd: HWND) {
    finish_rename(hwnd, true);
    let mut presets = store::presets();
    let mut n = presets.len() + 1;
    while presets
        .iter()
        .any(|p| p.name == format!("Custom preset {n}"))
    {
        n += 1;
    }
    let name = format!("Custom preset {n}");
    presets.push(Preset::new(&name, &store::current()));
    let i = presets.len() - 1;
    store::set_presets(presets);
    PRESET_SEL.set(Some(i));
    fill_presets(hwnd);
    set_status(
        hwnd,
        format!("Preset \u{201c}{name}\u{201d} has been saved."),
    );
    start_rename(hwnd, i);
}

/// The current settings replace the selected preset's (its name stays).
fn save_selected(hwnd: HWND) {
    finish_rename(hwnd, true);
    let Some(i) = list_selection(hwnd) else {
        return;
    };
    let mut presets = store::presets();
    let Some(p) = presets.get_mut(i) else { return };
    *p = Preset::new(&p.name, &store::current());
    let name = p.name.clone();
    store::set_presets(presets);
    set_status(
        hwnd,
        format!("Preset \u{201c}{name}\u{201d} has been saved."),
    );
}

/// Deletes the selected preset once the user says yes.
fn delete_selected(hwnd: HWND) {
    finish_rename(hwnd, true);
    let Some(i) = list_selection(hwnd) else {
        return;
    };
    let mut presets = store::presets();
    let Some(name) = presets.get(i).map(|p| p.name.clone()) else {
        return;
    };
    if !confirm_delete(hwnd, &name) {
        return;
    }
    presets.remove(i);
    let left = presets.len();
    store::set_presets(presets);
    // The next one down (or the new last one) is selected.
    PRESET_SEL.set(if left == 0 {
        None
    } else {
        Some(i.min(left - 1))
    });
    fill_presets(hwnd);
    set_status(
        hwnd,
        format!("Preset \u{201c}{name}\u{201d} has been deleted."),
    );
}

/// "Delete the preset "X"?" with Delete and Cancel (Cancel by default).
fn confirm_delete(hwnd: HWND, name: &str) -> bool {
    const DELETE: i32 = 100;
    let question = HSTRING::from(format!("Delete the preset \u{201c}{name}\u{201d}?"));
    let buttons = [
        TASKDIALOG_BUTTON {
            nButtonID: DELETE,
            pszButtonText: w!("Delete"),
        },
        TASKDIALOG_BUTTON {
            nButtonID: IDCANCEL.0,
            pszButtonText: w!("Cancel"),
        },
    ];
    let config = TASKDIALOGCONFIG {
        cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
        hwndParent: hwnd,
        dwFlags: TDF_POSITION_RELATIVE_TO_WINDOW | TDF_ALLOW_DIALOG_CANCELLATION,
        pszWindowTitle: w!("Snowdrift settings"),
        pszMainInstruction: PCWSTR(question.as_ptr()),
        pszContent: w!("This cannot be undone."),
        cButtons: buttons.len() as u32,
        pButtons: buttons.as_ptr(),
        nDefaultButton: IDCANCEL.0,
        ..Default::default()
    };
    let mut pressed = 0;
    unsafe {
        TaskDialogIndirect(&config, Some(&mut pressed), None, None).is_ok() && pressed == DELETE
    }
}

/// A name box over row `i`, its text selected, so typing names the preset.
fn start_rename(hwnd: HWND, i: usize) {
    finish_rename(hwnd, true);
    let list = item(hwnd, ID_PRESET_LIST);
    let Some((font, dpi)) = with_state(|st| (st.font, st.dpi)) else {
        return;
    };
    let Some(name) = store::presets().get(i).map(|p| p.name.clone()) else {
        return;
    };
    unsafe {
        let mut r = RECT::default();
        if SendMessageW(
            list,
            LB_GETITEMRECT,
            Some(WPARAM(i)),
            Some(LPARAM(&mut r as *mut RECT as isize)),
        )
        .0 < 0
        {
            return;
        }
        let mut pts = [
            POINT {
                x: r.left,
                y: r.top,
            },
            POINT {
                x: r.right,
                y: r.bottom,
            },
        ];
        MapWindowPoints(Some(list), Some(hwnd), &mut pts);
        let pad = scale(12, dpi);
        let eh = scale(20, dpi);
        let Ok(edit) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            &HSTRING::from(name.as_str()),
            WINDOW_STYLE(ES_AUTOHSCROLL as u32) | WS_CHILD | WS_TABSTOP,
            pts[0].x + pad,
            (pts[0].y + pts[1].y - eh) / 2,
            pts[1].x - pts[0].x - 2 * pad,
            eh,
            Some(hwnd),
            Some(HMENU(ID_RENAME as isize as *mut _)),
            None,
            None,
        ) else {
            return;
        };
        SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
        // EM_LIMITTEXT, then above the list.
        SendMessageW(
            edit,
            0x00C5,
            Some(WPARAM(snowdrift::core::settings::PRESET_NAME_MAX)),
            None,
        );
        with_state(|st| st.names.set(edit, "Preset name"));
        RENAMING.set(Some((edit.0 as isize, i)));
        let _ = SetWindowPos(
            edit,
            Some(HWND_TOP),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        let _ = SetFocus(Some(edit));
        SendMessageW(edit, 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1))); // EM_SETSEL
    }
}

/// Ends naming: `keep` takes what was typed (unless empty), else the name stays.
fn finish_rename(hwnd: HWND, keep: bool) {
    // Taken first: destroying the focused box comes back here (EN_KILLFOCUS).
    let Some((edit, i)) = RENAMING.take() else {
        return;
    };
    let edit = HWND(edit as *mut _);
    let typed = clean_name(&window_text(edit));
    unsafe {
        let _ = DestroyWindow(edit);
    }
    let mut presets = store::presets();
    if keep
        && !typed.is_empty()
        && let Some(p) = presets.get_mut(i)
        && p.name != typed
    {
        p.name = typed;
        store::set_presets(presets);
        fill_presets(hwnd);
    }
    let _ = unsafe { InvalidateRect(Some(item(hwnd, ID_PRESET_LIST)), None, true) };
}

/// Moves custom preset `from` into the gap before row `gap` (the row count:
/// the end), keeps it selected and says so.
fn move_preset(hwnd: HWND, from: usize, gap: usize) {
    finish_rename(hwnd, true);
    let mut presets = store::presets();
    let Some(to) = snowdrift::core::settings::move_to_gap(&mut presets, from, gap) else {
        return;
    };
    let name = presets[to].name.clone();
    store::set_presets(presets);
    PRESET_SEL.set(Some(to));
    fill_presets(hwnd);
    set_status(
        hwnd,
        format!("Preset \u{201c}{name}\u{201d} has been moved."),
    );
}

/// The list's row height and first shown row.
fn list_rows(list: HWND) -> (i32, usize) {
    unsafe {
        let h = SendMessageW(list, LB_GETITEMHEIGHT, Some(WPARAM(0)), None).0 as i32;
        let top = SendMessageW(list, LB_GETTOPINDEX, None, None).0.max(0) as usize;
        (h.max(1), top)
    }
}

/// The gap between rows nearest to `y` (list client px).
fn drop_gap(list: HWND, y: i32) -> usize {
    let (h, top) = list_rows(list);
    let count = unsafe { SendMessageW(list, LB_GETCOUNT, None, None).0.max(0) };
    (top as isize + (y + h / 2).div_euclid(h) as isize).clamp(0, count) as usize
}

/// Ends a drag and its scrolling; the list redraws without the drop line.
fn end_drag(list: HWND) -> Option<Drag> {
    let d = DRAG.take();
    unsafe {
        let _ = KillTimer(Some(list), DRAG_SCROLL_TIMER);
        if d.is_some_and(|d| d.active) {
            let _ = InvalidateRect(Some(list), None, false);
        }
    }
    d
}

/// Esc, or the mouse taken elsewhere: the preset stays where it was.
fn cancel_drag(list: HWND) {
    end_drag(list);
}

/// Follows the drag to the gap under `y`, redrawing the drop line if it moved.
fn drag_to(list: HWND, y: i32) {
    if let Some(mut d) = DRAG.get().filter(|d| d.active) {
        let gap = drop_gap(list, y);
        if gap != d.gap {
            d.gap = gap;
            DRAG.set(Some(d));
            let _ = unsafe { InvalidateRect(Some(list), None, false) };
        }
    }
}

/// The mouse position in a mouse message, client px.
fn mouse_point(lparam: LPARAM) -> POINT {
    POINT {
        x: (lparam.0 & 0xFFFF) as u16 as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32,
    }
}

/// A custom preset's row: its name, the selected one on a soft accent.
unsafe fn draw_preset_item(d: &DRAWITEMSTRUCT) {
    let Some((p, dpi, font)) = with_state(|st| (st.palette, st.dpi, st.font)) else {
        return;
    };
    if d.itemID == u32::MAX {
        fill(d.hDC, &d.rcItem, p.field);
        return;
    }
    let selected = d.itemState.0 & ODS_SELECTED.0 != 0;
    let renaming = RENAMING.get().is_some_and(|(_, i)| i == d.itemID as usize);
    let back = if selected && !renaming {
        p.field.mix(p.accent, 0.28)
    } else {
        p.field
    };
    fill(d.hDC, &d.rcItem, back);
    unsafe {
        let len = SendMessageW(d.hwndItem, 0x018A, Some(WPARAM(d.itemID as usize)), None).0; // LB_GETTEXTLEN
        let mut buf = vec![0u16; len.max(0) as usize + 1];
        let n = SendMessageW(
            d.hwndItem,
            0x0189, // LB_GETTEXT
            Some(WPARAM(d.itemID as usize)),
            Some(LPARAM(buf.as_mut_ptr() as isize)),
        )
        .0;
        let name = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        let old = SelectObject(d.hDC, HGDIOBJ(font.0));
        let tr = RECT {
            left: d.rcItem.left + scale(12, dpi),
            right: d.rcItem.right - scale(8, dpi),
            ..d.rcItem
        };
        if !renaming {
            draw_text(d.hDC, &name, &tr, p.text, false);
        }
        SelectObject(d.hDC, old);
        if d.itemState.0 & ODS_FOCUS.0 != 0 && KEYBOARD.get() {
            SetTextColor(d.hDC, p.text.colorref());
            SetBkColor(d.hDC, back.colorref());
            let _ = DrawFocusRect(d.hDC, &d.rcItem);
        }
    }
}

/// The presets list: with no presets, a grey line saying how to make one.
unsafe extern "system" fn preset_list_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT if SendMessageW(hwnd, LB_GETCOUNT, None, None).0 == 0 => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                if let Some((p, dpi, font)) = with_state(|st| (st.palette, st.dpi, st.font)) {
                    fill(hdc, &rc, p.field);
                    let old = SelectObject(hdc, HGDIOBJ(font.0));
                    SetBkMode(hdc, TRANSPARENT);
                    SetTextColor(hdc, p.secondary.colorref());
                    let mut tr = RECT {
                        left: rc.left + scale(24, dpi),
                        right: rc.right - scale(24, dpi),
                        top: rc.top + scale(PRESET_LIST_H / 2 - 20, dpi),
                        bottom: rc.bottom,
                    };
                    let mut text: Vec<u16> =
                        "No custom presets yet. Save as new keeps the current settings here."
                            .encode_utf16()
                            .collect();
                    DrawTextW(
                        hdc,
                        &mut text,
                        &mut tr,
                        DT_CENTER | DT_WORDBREAK | DT_NOPREFIX,
                    );
                    SelectObject(hdc, old);
                }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_PAINT => {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                // While dragging, a line in the accent colour where it will drop.
                if let Some(d) = DRAG.get().filter(|d| d.active)
                    && let Some((p, dpi)) = with_state(|st| (st.palette, st.dpi))
                {
                    let (h, top) = list_rows(hwnd);
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    let thick = scale(2, dpi).max(2);
                    let y = ((d.gap as i32 - top as i32) * h - thick / 2)
                        .clamp(rc.top, rc.bottom - thick);
                    let line = RECT {
                        top: y,
                        bottom: y + thick,
                        ..rc
                    };
                    let dc = GetDC(Some(hwnd));
                    fill(dc, &line, p.accent);
                    ReleaseDC(Some(hwnd), dc);
                }
                r
            }
            WM_LBUTTONDOWN => {
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                let at = SendMessageW(hwnd, LB_ITEMFROMPOINT, None, Some(lparam)).0;
                // The high word is 1 below the last row.
                DRAG.set((at >> 16 & 0xFFFF == 0).then(|| {
                    let from = (at & 0xFFFF) as usize;
                    Drag {
                        from,
                        start: mouse_point(lparam),
                        active: false,
                        gap: from,
                    }
                }));
                r
            }
            WM_MOUSEMOVE if DRAG.get().is_some() && wparam.0 & MK_LBUTTON != 0 => {
                let pt = mouse_point(lparam);
                let Some(mut d) = DRAG.get() else {
                    return LRESULT(0);
                };
                if !d.active {
                    let dpi = with_state(|st| st.dpi).unwrap_or(96);
                    let far = (pt.x - d.start.x).abs() > GetSystemMetricsForDpi(SM_CXDRAG, dpi) / 2
                        || (pt.y - d.start.y).abs() > GetSystemMetricsForDpi(SM_CYDRAG, dpi) / 2;
                    if !far {
                        return DefSubclassProc(hwnd, msg, wparam, lparam);
                    }
                    let parent = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd)
                        .unwrap_or_default();
                    finish_rename(parent, true);
                    d.active = true;
                    d.gap = d.from;
                    DRAG.set(Some(d));
                    SetCapture(hwnd);
                    SetTimer(Some(hwnd), DRAG_SCROLL_TIMER, 50, None);
                }
                // The list's own tracking would move the selection: not while dragging.
                drag_to(hwnd, pt.y);
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == DRAG_SCROLL_TIMER => {
                // At the top or bottom edge, scroll a row at a time.
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = ScreenToClient(hwnd, &mut pt);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let (h, top) = list_rows(hwnd);
                let next = if pt.y < rc.top + h / 2 && top > 0 {
                    Some(top - 1)
                } else if pt.y > rc.bottom - h / 2 {
                    Some(top + 1)
                } else {
                    None
                };
                if let Some(t) = next {
                    SendMessageW(hwnd, LB_SETTOPINDEX, Some(WPARAM(t)), None);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                drag_to(hwnd, pt.y);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let d = end_drag(hwnd);
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                if let Some(d) = d.filter(|d| d.active) {
                    let pt = mouse_point(lparam);
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    // Let go outside the list: nothing moves.
                    if pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom {
                        let parent = windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd)
                            .unwrap_or_default();
                        move_preset(parent, d.from, drop_gap(hwnd, pt.y));
                    }
                }
                r
            }
            WM_CAPTURECHANGED if lparam.0 != hwnd.0 as isize => {
                if DRAG.get().is_some_and(|d| d.active) {
                    cancel_drag(hwnd);
                } else {
                    DRAG.set(None);
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                // The frame around the list shows the focus.
                let parent =
                    windows::Win32::UI::WindowsAndMessaging::GetParent(hwnd).unwrap_or_default();
                if let Some(r) = with_state(|st| st.list_frame) {
                    let _ = InvalidateRect(Some(parent), Some(&r), true);
                }
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(preset_list_proc), 2);
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

/// Selects `index`, only when it changes: CB_SETCURSEL repaints the combo
/// every time, which flickered it on each step of a slider drag.
fn set_combo(cb: HWND, index: usize) {
    unsafe {
        if SendMessageW(cb, CB_GETCURSEL, None, None).0 != index as isize {
            SendMessageW(cb, CB_SETCURSEL, Some(WPARAM(index)), None);
        }
    }
}

fn item(hwnd: HWND, id: i32) -> HWND {
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hwnd), id).unwrap_or_default()
    }
}

/// Shows tab `i` and hides the others' controls.
fn show_tab(hwnd: HWND, i: usize) {
    let i = i.min(TABS.len() - 1);
    if i != 0 {
        finish_rename(hwnd, true);
    }
    let before = TAB.replace(i);
    with_state(|st| unsafe {
        let reset = item(hwnd, ID_RESET);
        for &(h, tab) in &st.children {
            if let Some(t) = tab {
                let _ = ShowWindow(h, if t == i { SW_SHOW } else { SW_HIDE });
            } else {
                // The Presets tab has nothing to reset.
                let _ = ShowWindow(
                    h,
                    if h == reset && i == 0 {
                        SW_HIDE
                    } else {
                        SW_SHOW
                    },
                );
            }
        }
        st.names.set(
            item(hwnd, ID_RESET),
            &format!("Reset the {} settings to their defaults", TABS[i].name),
        );
    });
    unsafe {
        for t in 0..TABS.len() {
            SendMessageW(
                item(hwnd, ID_TAB0 + t as i32),
                BM_SETCHECK,
                Some(WPARAM(usize::from(t == i))),
                None,
            );
        }
        // Focus on a control that was just hidden goes to the tab.
        let f = GetFocus();
        if (f.is_invalid() || (IsChild(hwnd, f).as_bool() && !IsWindowVisible(f).as_bool()))
            && GetForegroundWindow() == hwnd
        {
            let _ = SetFocus(Some(item(hwnd, ID_TAB0 + i as i32)));
        }
        let _ = InvalidateRect(Some(hwnd), None, true);
    }
    uia::tab_changed(hwnd, before, i);
}

/// Puts every control back in line with the settings (after a reset, a typed
/// value, or when a min/max pair pushed its partner).
fn refresh(hwnd: HWND) {
    let s = store::current();
    unsafe {
        for sl in sliders() {
            let v = (sl.get)(&s);
            let tb = item(hwnd, sl.id);
            let old = SendMessageW(tb, TBM_GETPOS, None, None).0 as i32;
            if old != v {
                SendMessageW(tb, TBM_SETPOS, Some(WPARAM(1)), Some(LPARAM(v as isize)));
                uia::slider_changed(tb, old, v);
                // No erase: the trackbar paints its own background, and an
                // erase fills it with the class's grey first (a flash).
                let _ = InvalidateRect(Some(tb), None, false);
            }
            set_text_if_changed(item(hwnd, EDIT + sl.id), &sl.show(v));
        }
        for row in TABS.iter().flat_map(|t| t.rows) {
            match row {
                Row::Toggle(id, _) => {
                    SendMessageW(
                        item(hwnd, *id),
                        BM_SETCHECK,
                        Some(WPARAM(toggle_get(*id, &s) as usize)),
                        None,
                    );
                }
                Row::Combo(id, _) => set_combo(item(hwnd, *id), combo_get(*id, &s)),
                _ => {}
            }
        }
    }
    sync_enabled(hwnd, &s);
}

fn set_text_if_changed(hwnd: HWND, text: &str) {
    if window_text(hwnd) != text {
        unsafe {
            let _ = SetWindowTextW(hwnd, &HSTRING::from(text));
        }
    }
}

fn window_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut buf = vec![0u16; len + 1];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Greys out the rows whose switch is off.
fn sync_enabled(hwnd: HWND, s: &Settings) {
    for row in TABS.iter().flat_map(|t| t.rows) {
        let id = match row {
            Row::Slider(sl) => sl.id,
            Row::Toggle(id, _) | Row::Combo(id, _) | Row::Button(id, _) => *id,
            _ => continue,
        };
        let on = enabled(id, s);
        let ctrl = item(hwnd, id);
        unsafe {
            if IsWindowEnabled(ctrl).as_bool() == on {
                continue;
            }
            let _ = EnableWindow(ctrl, on);
            for extra in [EDIT + id, UNIT + id, LABEL + id] {
                let h = item(hwnd, extra);
                if !h.is_invalid() {
                    if extra == EDIT + id {
                        let _ = EnableWindow(h, on);
                    }
                    let _ = InvalidateRect(Some(h), None, true);
                }
            }
        }
        // The number box's frame changes colour too.
        with_state(|st| {
            for (bid, r, _) in &st.boxes {
                if *bid == id {
                    unsafe {
                        let _ = InvalidateRect(Some(hwnd), Some(r), true);
                    }
                }
            }
        });
    }
}

fn checked(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, BM_GETCHECK, None, None).0 == BST_CHECKED.0 as isize }
}

/// Applies the number typed in a slider's box (on Enter or leaving it).
fn commit_edit(hwnd: HWND, slider_id: i32) {
    let Some(sl) = slider(slider_id) else { return };
    let edit = item(hwnd, EDIT + slider_id);
    match sl.parse(&window_text(edit)) {
        Some(v) if v != (sl.get)(&store::current()) => {
            store::update(|s| (sl.set)(s, v));
        }
        _ => {}
    }
    // Shows the value as stored (clamped, or the old one if not a number).
    refresh(hwnd);
}

pub(crate) fn fill(hdc: HDC, r: &RECT, color: Rgb) {
    unsafe {
        let b = CreateSolidBrush(color.colorref());
        FillRect(hdc, r, b);
        let _ = DeleteObject(HGDIOBJ(b.0));
    }
}

pub(crate) fn draw_text(hdc: HDC, text: &str, r: &RECT, color: Rgb, centre: bool) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut r = *r;
    unsafe {
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, color.colorref());
        DrawTextW(
            hdc,
            &mut wide,
            &mut r,
            DT_SINGLELINE
                | DT_VCENTER
                | DT_NOPREFIX
                | DT_END_ELLIPSIS
                | if centre { DT_CENTER } else { DT_LEFT },
        );
    }
}

/// Custom draw for the tabs, switches, buttons and sliders.
unsafe fn custom_draw(cd: &NMCUSTOMDRAW) -> LRESULT {
    let id = cd.hdr.idFrom as i32;
    let ctrl = cd.hdr.hwndFrom;
    let Some((p, dpi, font, tab_font, heading_font)) =
        with_state(|st| (st.palette, st.dpi, st.font, st.tab_font, st.heading_font))
    else {
        return LRESULT(CDRF_DODEFAULT as isize);
    };
    let k = dpi as f32 / 96.0;
    let state = cd.uItemState.0;
    let hot = state & CDIS_HOT.0 != 0;
    let pressed = state & CDIS_SELECTED.0 != 0;
    let focus = state & CDIS_FOCUS.0 != 0 && KEYBOARD.get();
    let on = unsafe { IsWindowEnabled(ctrl).as_bool() };
    let hdc = cd.hdc;
    let rc = cd.rc;
    unsafe {
        if slider(id).is_some() {
            if cd.dwDrawStage == CDDS_PREPAINT {
                return LRESULT(CDRF_NOTIFYITEMDRAW as isize);
            }
            if cd.dwDrawStage != CDDS_ITEMPREPAINT {
                return LRESULT(CDRF_DODEFAULT as isize);
            }
            let fill_color = if on { p.accent } else { p.disabled };
            match cd.dwItemSpec as u32 {
                TBCD_CHANNEL => {
                    let mut thumb = RECT::default();
                    SendMessageW(
                        ctrl,
                        TBM_GETTHUMBRECT,
                        None,
                        Some(LPARAM(&mut thumb as *mut RECT as isize)),
                    );
                    // Centred on the thumb, which need not be on the channel's centre.
                    let cy = (thumb.top + thumb.bottom) as f32 / 2.0;
                    let tx = (thumb.left + thumb.right) as f32 / 2.0;
                    let h = 2.0 * k;
                    if let Some(c) = Canvas::new(hdc) {
                        let left = rc.left as f32;
                        let right = rc.right as f32;
                        c.fill_round(tx, cy - h / 2.0, right - tx, h, h / 2.0, p.track);
                        c.fill_round(left, cy - h / 2.0, tx - left, h, h / 2.0, fill_color);
                    }
                }
                TBCD_THUMB => {
                    // Windows 10: accent at rest, black (dark: white) when
                    // hovered, grey while dragged.
                    let dragging = pressed || GetCapture() == ctrl;
                    let mut cursor = Default::default();
                    let over = GetCursorPos(&mut cursor).is_ok()
                        && ScreenToClient(ctrl, &mut cursor).as_bool()
                        && cursor.x >= rc.left
                        && cursor.x < rc.right
                        && cursor.y >= rc.top
                        && cursor.y < rc.bottom;
                    let color = if !on {
                        p.disabled
                    } else if dragging {
                        p.thumb_pressed
                    } else if hot || over {
                        p.thumb_hot
                    } else {
                        p.accent
                    };
                    // GDI+ puts pixel centres on whole coordinates, so a shape
                    // from rc.top to rc.bottom half-covers the row below the
                    // thumb rect. The trackbar only repaints that rect while
                    // dragging, which left a 1 px trail. Stay inside it: centre
                    // on the middle pixel and keep the height a pixel short.
                    let (w, h) = (8.0 * k, (24.0 * k).min((rc.bottom - rc.top - 1) as f32));
                    let cx = (rc.left + rc.right - 1) as f32 / 2.0;
                    let cy = (rc.top + rc.bottom - 1) as f32 / 2.0;
                    if let Some(c) = Canvas::new(hdc) {
                        c.fill_round(cx - w / 2.0, cy - h / 2.0, w, h, 4.0 * k, color);
                    }
                }
                _ => {}
            }
            return LRESULT(CDRF_SKIPDEFAULT as isize);
        }
        if cd.dwDrawStage != CDDS_PREPAINT {
            return LRESULT(CDRF_DODEFAULT as isize);
        }
        let text = window_text(ctrl);
        fill(hdc, &rc, p.bg);
        if (ID_TAB0..ID_TAB0 + TABS.len() as i32).contains(&id) {
            // A pivot header: text, and an accent bar under the selected one.
            let selected = checked(ctrl);
            let old = SelectObject(hdc, HGDIOBJ(tab_font.0));
            let color = if selected || hot { p.text } else { p.secondary };
            let mut tr = rc;
            tr.bottom -= scale(4, dpi);
            draw_text(hdc, &text, &tr, color, true);
            SelectObject(hdc, old);
            if selected {
                let pad = scale(TAB_PAD, dpi);
                let bar = RECT {
                    left: rc.left + pad,
                    right: rc.right - pad,
                    top: rc.bottom - scale(3, dpi),
                    bottom: rc.bottom,
                };
                fill(hdc, &bar, p.accent);
            }
            if focus {
                let mut fr = rc;
                fr.left += scale(4, dpi);
                fr.right -= scale(4, dpi);
                fr.top += scale(4, dpi);
                fr.bottom -= scale(5, dpi);
                SetTextColor(hdc, p.text.colorref());
                SetBkColor(hdc, p.bg.colorref());
                let _ = DrawFocusRect(hdc, &fr);
            }
        } else if (ID_TILE0..ID_TILE0 + BuiltIn::ALL.len() as i32).contains(&id) {
            // A built-in preset: a square flat tile, its icon above its name.
            let face = if pressed {
                p.bg.mix(p.text, 0.16)
            } else if hot {
                p.bg.mix(p.text, 0.09)
            } else {
                p.bg.mix(p.text, 0.04)
            };
            fill(hdc, &rc, face);
            // The icon and the name, centred on the tile.
            let (icon, gap, name_h) = (scale(48, dpi), scale(10, dpi), scale(22, dpi));
            let group = icon + gap + name_h;
            let gy = rc.top + (rc.bottom - rc.top - group).max(0) / 2;
            if let Some(c) = Canvas::new(hdc) {
                let (x, y) = (rc.left as f32, rc.top as f32);
                let (w, h) = ((rc.right - rc.left) as f32, (rc.bottom - rc.top) as f32);
                if focus {
                    c.stroke_round(x, y, w, h, 0.0, 2.0 * k, p.text);
                } else if hot {
                    c.stroke_round(x, y, w, h, 0.0, k.round().max(1.0), p.secondary);
                }
                let size = icon as f32;
                crate::ui_draw::preset_icon(
                    &c,
                    (id - ID_TILE0) as usize,
                    x + (w - size) / 2.0,
                    gy as f32,
                    size,
                    p.text,
                    p.accent,
                    face,
                );
            }
            let old = SelectObject(hdc, HGDIOBJ(heading_font.0));
            let tr = RECT {
                top: gy + icon + gap,
                bottom: gy + group,
                ..rc
            };
            draw_text(hdc, &text, &tr, p.text, true);
            SelectObject(hdc, old);
        } else if id == ID_RESET
            || id == ID_CLOSE
            || id == ID_CLEAR_PILES
            || (ID_LOAD..=ID_DELETE).contains(&id)
        {
            let face = if pressed { p.button_pressed } else { p.button };
            fill(hdc, &rc, face);
            let edge = if focus {
                Some(p.text)
            } else if hot && on {
                Some(p.secondary)
            } else {
                None
            };
            if let Some(edge) = edge
                && let Some(c) = Canvas::new(hdc)
            {
                c.stroke_round(
                    rc.left as f32,
                    rc.top as f32,
                    (rc.right - rc.left) as f32,
                    (rc.bottom - rc.top) as f32,
                    0.0,
                    2.0 * k,
                    edge,
                );
            }
            let old = SelectObject(hdc, HGDIOBJ(font.0));
            draw_text(hdc, &text, &rc, if on { p.text } else { p.disabled }, true);
            SelectObject(hdc, old);
        } else {
            // A toggle switch (check box): 40 × 20 pill, then its text.
            let is_on = checked(ctrl);
            let (sw, sh) = (40.0 * k, 20.0 * k);
            let x = rc.left as f32 + 1.0;
            let y = (rc.top + rc.bottom) as f32 / 2.0 - sh / 2.0;
            let cy = y + sh / 2.0;
            if let Some(c) = Canvas::new(hdc) {
                if is_on {
                    let face = if !on {
                        p.disabled
                    } else if pressed {
                        p.accent.mix(p.text, 0.3)
                    } else if hot {
                        p.accent.mix(p.text, 0.15)
                    } else {
                        p.accent
                    };
                    c.fill_round(x, y, sw, sh, sh / 2.0, face);
                    let knob = if on { Rgb(0xff, 0xff, 0xff) } else { p.bg };
                    c.fill_circle(x + sw - 10.0 * k, cy, 5.0 * k, knob);
                } else {
                    let edge = if !on {
                        p.disabled
                    } else if hot || pressed {
                        p.text
                    } else {
                        p.border
                    };
                    c.stroke_round(x, y, sw, sh, sh / 2.0, 2.0 * k, edge);
                    c.fill_circle(x + 10.0 * k, cy, 5.0 * k, edge);
                }
            }
            let old = SelectObject(hdc, HGDIOBJ(font.0));
            let tr = RECT {
                left: rc.left + scale(52, dpi),
                ..rc
            };
            draw_text(hdc, &text, &tr, if on { p.text } else { p.disabled }, false);
            if focus {
                SetTextColor(hdc, p.text.colorref());
                SetBkColor(hdc, p.bg.colorref());
                let _ = DrawFocusRect(hdc, &rc);
            }
            SelectObject(hdc, old);
        }
        LRESULT(CDRF_SKIPDEFAULT as isize)
    }
}

/// The window's own painting: the line under the tabs and the number boxes' frames.
unsafe fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let focused = GetDlgCtrlID(GetFocus());
        let tab = TAB.get();
        let s = store::current();
        with_state(|st| {
            let p = st.palette;
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let line = RECT {
                left: 0,
                right: client.right,
                top: st.tabs_bottom,
                bottom: st.tabs_bottom + scale(1, st.dpi).max(1),
            };
            fill(hdc, &line, p.divider);
            if let Some(c) = Canvas::new(hdc) {
                let r = st.list_frame;
                if tab == 0 && r.right > r.left {
                    let edge = if focused == ID_PRESET_LIST {
                        p.accent
                    } else {
                        p.track
                    };
                    let (x, y) = (r.left as f32, r.top as f32);
                    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
                    let width = (st.dpi as f32 / 96.0).round().max(1.0);
                    c.stroke_round(x, y, w, h, 0.0, width, edge);
                }
                for (id, r, t) in &st.boxes {
                    if *t != tab {
                        continue;
                    }
                    let edge = if !enabled(*id, &s) {
                        p.disabled
                    } else if focused == EDIT + id {
                        p.accent
                    } else {
                        p.track
                    };
                    let (x, y) = (r.left as f32, r.top as f32);
                    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
                    c.fill_round(x, y, w, h, 0.0, p.field);
                    // 1 px (scaled), finer than Windows 10's 2 px text boxes.
                    let width = (st.dpi as f32 / 96.0).round().max(1.0);
                    c.stroke_round(x, y, w, h, 0.0, width, edge);
                }
            }
        });
        let _ = EndPaint(hwnd, &ps);
    }
}

/// Colours for static texts, number boxes and drop-down lists.
unsafe fn control_colour(msg: u32, hdc: HDC, ctrl: HWND) -> LRESULT {
    let Some((p, bg, field, list)) =
        with_state(|st| (st.palette, st.bg_brush, st.field_brush, st.list_brush))
    else {
        return LRESULT(0);
    };
    let id = unsafe { GetDlgCtrlID(ctrl) };
    let s = store::current();
    let (text, back, brush) = match msg {
        WM_CTLCOLOREDIT => (p.text, p.field, field),
        WM_CTLCOLORLISTBOX if id == ID_PRESET_LIST => (p.text, p.field, field),
        WM_CTLCOLORLISTBOX => (p.text, p.list, list),
        _ if id == ID_PRESET_STATUS => (p.secondary, p.bg, bg),
        // A disabled number box.
        _ if (EDIT..UNIT).contains(&id) => (p.disabled, p.field, field),
        _ if (UNIT..HEADING).contains(&id) => {
            let owner = if id >= LABEL { id - LABEL } else { id - UNIT };
            let c = if enabled(owner, &s) {
                p.text
            } else {
                p.disabled
            };
            (c, p.bg, bg)
        }
        // Notes and the version line.
        _ if (NOTE..NOTE + 100).contains(&id) => (p.secondary, p.bg, bg),
        _ => (p.text, p.bg, bg),
    };
    unsafe {
        SetTextColor(hdc, text.colorref());
        SetBkColor(hdc, back.colorref());
    }
    LRESULT(brush.0 as isize)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_HSCROLL => {
                let tb = HWND(lparam.0 as *mut _);
                let id = GetDlgCtrlID(tb);
                if let Some(sl) = slider(id) {
                    let v = SendMessageW(tb, TBM_GETPOS, None, None).0 as i32;
                    let old = (sl.get)(&store::current());
                    store::update(|s| (sl.set)(s, v));
                    // What the setting took (it may clamp), as Narrator should say it.
                    uia::slider_changed(tb, old, (sl.get)(&store::current()));
                    // The trackbar repaints only the thumb's old and new places;
                    // the accent fill between needs the whole track (big steps).
                    // No erase, or the grey class background flashes.
                    let _ = InvalidateRect(Some(tb), None, false);
                    // Also moves a min/max partner, and greys rows out (spindrift 0).
                    refresh(hwnd);
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xffff) as i32;
                let code = ((wparam.0 >> 16) & 0xffff) as u32;
                let ctrl = HWND(lparam.0 as *mut _);
                match (id, code) {
                    (t, BN_CLICKED) if (ID_TAB0..ID_TAB0 + TABS.len() as i32).contains(&t) => {
                        show_tab(hwnd, (t - ID_TAB0) as usize);
                    }
                    (200..300, BN_CLICKED) => {
                        toggle_set(id, checked(ctrl));
                        uia::switch_changed(ctrl, checked(ctrl));
                        sync_enabled(hwnd, &store::current());
                    }
                    (300..400, CBN_SELCHANGE) => {
                        let i = SendMessageW(ctrl, CB_GETCURSEL, None, None).0;
                        if i >= 0 {
                            uia::combo_value_changed(ctrl);
                            let before = store::current();
                            let theme = before.ui_theme;
                            combo_set(id, i as usize);
                            if store::current().snow.style != before.snow.style {
                                // The new style's own Snow tab values.
                                refresh(hwnd);
                            }
                            sync_enabled(hwnd, &store::current());
                            if store::current().ui_theme != theme {
                                // Not while the list is still in its own notification.
                                let _ = PostMessageW(Some(hwnd), WM_REBUILD, WPARAM(0), LPARAM(0));
                            }
                        }
                    }
                    (300..400, CBN_DROPDOWN | CBN_CLOSEUP) => {
                        let _ = InvalidateRect(Some(ctrl), None, false);
                    }
                    (e, EN_KILLFOCUS) if (EDIT..UNIT).contains(&e) => {
                        commit_edit(hwnd, e - EDIT);
                        if let Some(r) =
                            with_state(|st| st.boxes.iter().find(|b| b.0 == e - EDIT).map(|b| b.1))
                                .flatten()
                        {
                            let _ = InvalidateRect(Some(hwnd), Some(&r), true);
                        }
                    }
                    (e, EN_SETFOCUS) if (EDIT..UNIT).contains(&e) => {
                        if let Some(r) =
                            with_state(|st| st.boxes.iter().find(|b| b.0 == e - EDIT).map(|b| b.1))
                                .flatten()
                        {
                            let _ = InvalidateRect(Some(hwnd), Some(&r), true);
                        }
                        // Select all, so typing replaces the value.
                        SendMessageW(ctrl, 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1))); // EM_SETSEL
                    }
                    (t, BN_CLICKED)
                        if (ID_TILE0..ID_TILE0 + BuiltIn::ALL.len() as i32).contains(&t) =>
                    {
                        let b = BuiltIn::ALL[(t - ID_TILE0) as usize];
                        load_preset(hwnd, b.name(), &b.settings());
                    }
                    (ID_PRESET_LIST, LBN_SELCHANGE) => {
                        finish_rename(hwnd, true);
                        PRESET_SEL.set(list_selection(hwnd));
                        sync_preset_buttons(hwnd);
                    }
                    (ID_PRESET_LIST, LBN_DBLCLK) | (ID_LOAD, BN_CLICKED) => load_selected(hwnd),
                    (ID_SAVE_NEW, BN_CLICKED) => save_new_preset(hwnd),
                    (ID_SAVE, BN_CLICKED) => save_selected(hwnd),
                    (ID_DELETE, BN_CLICKED) => delete_selected(hwnd),
                    // Same as F2 on the list.
                    (ID_RENAME_BUTTON, BN_CLICKED) => {
                        if let Some(i) = list_selection(hwnd) {
                            start_rename(hwnd, i);
                        }
                    }
                    (ID_RENAME, EN_KILLFOCUS) => finish_rename(hwnd, true),
                    // IDOK (1): Enter. In a number box, apply what was typed;
                    // on the presets list, load the selected one.
                    (1, _) => {
                        let f = GetDlgCtrlID(GetFocus());
                        if f == ID_PRESET_LIST {
                            load_selected(hwnd);
                        } else if (EDIT..UNIT).contains(&f) {
                            commit_edit(hwnd, f - EDIT);
                            SendMessageW(item(hwnd, f), 0x00B1, Some(WPARAM(0)), Some(LPARAM(-1)));
                        }
                    }
                    (ID_CLEAR_PILES, BN_CLICKED) => crate::piles_file::clear_bottom_piles(),
                    (ID_RESET, BN_CLICKED) => {
                        let theme = store::current().ui_theme;
                        let tab = &TABS[TAB.get()];
                        store::update(|s| (tab.reset)(s, &Settings::default()));
                        refresh(hwnd);
                        if store::current().ui_theme != theme {
                            let _ = PostMessageW(Some(hwnd), WM_REBUILD, WPARAM(0), LPARAM(0));
                        }
                    }
                    // IDCANCEL (2) comes from Esc through IsDialogMessage.
                    (ID_CLOSE, BN_CLICKED) | (2, _) => {
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_ACTIVATE | WM_MOVE => {
                // Deactivated (wparam low word 0) or moved: the open list goes.
                if msg == WM_MOVE || wparam.0 & 0xffff == 0 {
                    crate::dropdown::close(false);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_MEASUREITEM => {
                let m = &mut *(lparam.0 as *mut MEASUREITEMSTRUCT);
                if m.CtlType == ODT_LISTBOX {
                    m.itemHeight = scale(PRESET_ROW_H, LAYOUT_DPI.load(Ordering::Relaxed)) as u32;
                } else if m.CtlType == ODT_COMBOBOX {
                    let dpi = LAYOUT_DPI.load(Ordering::Relaxed);
                    let h = if m.itemID == u32::MAX {
                        COMBO_FIELD_H
                    } else {
                        LIST_ITEM_H
                    };
                    m.itemHeight = scale(h, dpi) as u32;
                }
                LRESULT(1)
            }
            WM_DRAWITEM => {
                let d = &*(lparam.0 as *const DRAWITEMSTRUCT);
                // The closed field is painted by combo_proc, never here.
                if d.CtlType == ODT_COMBOBOX && d.itemState.0 & ODS_COMBOBOXEDIT.0 == 0 {
                    draw_list_item(d);
                } else if d.CtlType == ODT_LISTBOX {
                    draw_preset_item(d);
                }
                LRESULT(1)
            }
            WM_NOTIFY => {
                let hdr = &*(lparam.0 as *const NMHDR);
                // The tooltip draws itself: its custom draw must not reach
                // ours, which would paint it as one of our controls.
                if hdr.code == NM_CUSTOMDRAW && hdr.hwndFrom.0 as isize != TOOLTIP.get() {
                    custom_draw(&*(lparam.0 as *const NMCUSTOMDRAW))
                } else {
                    LRESULT(0)
                }
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
                control_colour(msg, HDC(wparam.0 as *mut _), HWND(lparam.0 as *mut _))
            }
            WM_ERASEBKGND => {
                let hdc = HDC(wparam.0 as *mut _);
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                let bg = with_state(|st| st.palette.bg).unwrap_or(Rgb(0xff, 0xff, 0xff));
                fill(hdc, &r, bg);
                LRESULT(1)
            }
            WM_PAINT => {
                paint(hwnd);
                LRESULT(0)
            }
            WM_REBUILD => {
                rebuild(hwnd, GetDpiForWindow(hwnd));
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                // "ImmersiveColorSet": the light/dark app mode changed.
                if lparam.0 != 0 && store::current().ui_theme == UiTheme::System {
                    let name = PCWSTR(lparam.0 as *const u16)
                        .to_string()
                        .unwrap_or_default();
                    if name == "ImmersiveColorSet" {
                        let _ = PostMessageW(Some(hwnd), WM_REBUILD, WPARAM(0), LPARAM(0));
                    }
                }
                // The system fonts changed (Accessibility > Text size).
                if wparam.0 == SPI_SETNONCLIENTMETRICS.0 as usize {
                    let _ = PostMessageW(Some(hwnd), WM_REBUILD, WPARAM(0), LPARAM(0));
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            // The accent colour, or the monitors (Snow on, frame rates) changed.
            WM_DWMCOLORIZATIONCOLORCHANGED | WM_DISPLAYCHANGE => {
                let _ = PostMessageW(Some(hwnd), WM_REBUILD, WPARAM(0), LPARAM(0));
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_DPICHANGED => {
                let dpi = (wparam.0 & 0xffff) as u32;
                let r = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if with_state(|s| s.window_dpi) != Some(dpi) {
                    rebuild(hwnd, dpi);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                teardown();
                HWND_OPEN.store(0, Ordering::Relaxed);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinks_only_to_fit_a_small_screen() {
        assert_eq!(fit_factor((656, 616), (640, 577), (1920, 1040)), 1.0);
        // 1366 x 768 at 125 %: the frame keeps its size, the content shrinks.
        let f = fit_factor((816, 770), (800, 721), (1366, 720));
        assert!((721.0 * f + 49.0 - 720.0).abs() < 0.01);
        assert_eq!(fit_factor((1640, 1500), (1600, 1450), (800, 560)), MIN_FIT);
    }

    #[test]
    fn slider_text_round_trips() {
        let interval = slider(140).unwrap();
        assert_eq!(interval.show(5), "2.5");
        assert_eq!(interval.show(4), "2");
        assert_eq!(interval.parse("2.5"), Some(5));
        assert_eq!(interval.parse("2,5 min"), Some(5));
        assert_eq!(interval.parse("999"), Some(120));
        assert_eq!(interval.parse("lots"), None);
        let speed = slider(141).unwrap();
        assert_eq!(speed.show(20), "200");
        assert_eq!(speed.parse("204"), Some(20));
    }

    #[test]
    fn far_distance_slider_is_centred_and_keeps_whole_percents() {
        let far = far_slider();
        assert_eq!(far.show(FAR_STEPS / 2), "100");
        assert_eq!(far.show(0), "50");
        assert_eq!(far.show(FAR_STEPS), "200");
        for pct in 50..=200 {
            let shown: i32 = far.show(far.position(f64::from(pct))).parse().unwrap();
            assert!((shown - pct).abs() <= 1, "{pct} {shown}");
        }
        for v in [0.68, 0.8, 1.0, 1.15, 1.44, 2.0] {
            let mut s = Settings::default();
            s.snow.far = v;
            let pos = (far.get)(&s);
            assert_eq!(far.show(pos), format!("{}", (v * 100.0).round()));
            (far.set)(&mut s, pos);
            assert!((s.snow.far - v).abs() < 0.006, "{v} {}", s.snow.far);
        }
        assert_eq!(far.parse("1000"), Some(FAR_STEPS));
        assert_eq!(far.parse("0"), Some(0));
    }

    #[test]
    fn near_distance_slider_is_centred() {
        let near = near_slider();
        assert_eq!(near.show(FAR_STEPS / 2), "100");
        assert_eq!(
            (near.show(0), near.show(FAR_STEPS)),
            ("50".into(), "200".into())
        );
        let mut s = Settings::default();
        (near.set)(&mut s, near.position(150.0));
        assert!((s.snow.near - 1.5).abs() < 0.006);
    }

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<i32> = TABS
            .iter()
            .flat_map(|t| t.rows)
            .filter_map(|r| match r {
                Row::Slider(s) => Some(s.id),
                Row::Toggle(id, _) | Row::Combo(id, _) => Some(*id),
                _ => None,
            })
            .collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert!(
            ids.iter()
                .all(|&id| id > 2 && id < EDIT && !(ID_TAB0..ID_TAB0 + 10).contains(&id))
        );
    }

    #[test]
    fn every_slider_matches_its_default() {
        let d = Settings::default();
        for sl in sliders() {
            let v = (sl.get)(&d);
            assert!(
                (sl.min..=sl.max).contains(&v),
                "{} default {v} out of range",
                sl.label
            );
        }
    }

    #[test]
    fn fps_notes() {
        assert_eq!(fps_note(2, &[59, 60]), " (30 fps)");
        assert_eq!(fps_note(2, &[60, 144]), " (30 / 72 fps)");
        assert_eq!(fps_note(1, &[]), "");
    }
}
