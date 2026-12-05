//! The settings window: plain Win32 controls in five groups over two columns
//! (Snow, Wind, Behaviour | Snow piles, Santa), short enough for a 768 px
//! high screen at 100 %. Every change applies at once and is saved; there is
//! no OK or Apply. One window at a time; opening it again brings it to the
//! front.
//!
//! Sliders and drop-down lists get their label as their accessible name
//! (IAccPropServices), so screen readers say what each one is.
//!
//! Layout is in 96-DPI units, scaled to the window's monitor, and rebuilt when
//! the window moves to a monitor with another scale.

use std::cell::RefCell;
use std::sync::atomic::{AtomicIsize, Ordering};

use snowdrift::core::layers::Placement;
use snowdrift::core::santa::limits as santa_limits;
use snowdrift::core::settings::{MAX_DIVISOR, SantaMonitors, Settings, range};
use snowdrift::core::snowfield::{MAX_LAYERS, Quality};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, CreateFontIndirectW, DeleteObject, GetSysColorBrush, HBRUSH, HFONT, HGDIOBJ,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{CAccPropServices, IAccPropServices, PROPID_ACC_NAME};
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
    TBM_SETPAGESIZE, TBM_SETPOS, TBM_SETRANGEMAX, TBM_SETRANGEMIN, TBS_NOTICKS, TRACKBAR_CLASSW,
};
use windows::Win32::UI::HiDpi::{
    AdjustWindowRectExForDpi, GetDpiForWindow, GetSystemMetricsForDpi, SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_GROUPBOX, BS_PUSHBUTTON,
    CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL, CBN_SELCHANGE, CBS_DROPDOWNLIST, CW_USEDEFAULT,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, GetDlgCtrlID, HICON, HMENU,
    ICON_BIG, ICON_SMALL, IsDialogMessageW, MSG, NONCLIENTMETRICSW, RegisterClassW, SM_CXICON,
    SM_CXSMICON, SPI_GETNONCLIENTMETRICS, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageW, SetForegroundWindow, SetWindowPos,
    SetWindowTextW, ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND,
    WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DESTROY, WM_DPICHANGED, WM_HSCROLL, WM_SETFONT,
    WM_SETICON, WNDCLASSW, WS_CAPTION, WS_CHILD, WS_EX_CONTROLPARENT, WS_GROUP, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::Win32::UI::WindowsAndMessaging::{CHILDID_SELF, OBJID_CLIENT};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::store;

static HWND_OPEN: AtomicIsize = AtomicIsize::new(0);

/// One column's width, 96-DPI px; the client area holds two.
const COL_W: i32 = 432;
const MARGIN: i32 = 14;
/// Width of the client area, 96-DPI px.
const WIDTH: i32 = 3 * MARGIN + 2 * COL_W;
const ROW: i32 = 28;
const LABEL_W: i32 = 150;
const VALUE_W: i32 = 70;
/// SS_RIGHT: right-aligned static text.
const SS_RIGHT: u32 = 2;
/// TBM_GETPOS (WM_USER): the slider's position.
const TBM_GETPOS: u32 = 0x400;

#[derive(Clone, Copy)]
struct Slider {
    id: i32,
    label: &'static str,
    min: i32,
    max: i32,
    get: fn(&Settings) -> i32,
    set: fn(&mut Settings, i32),
    show: fn(i32) -> String,
}

const ID_WIND: i32 = 200;
const ID_BATTERY: i32 = 201;
const ID_AUTOSTART: i32 = 202;
const ID_PILE: i32 = 203;
const ID_WINDOW_PILE: i32 = 204;
const ID_CRUMBLE: i32 = 205;
const ID_SANTA: i32 = 206;
const ID_SANTA_FRONT: i32 = 207;
const ID_RATE: i32 = 300;
const ID_QUALITY: i32 = 301;
const ID_PLACEMENT: i32 = 302;
const ID_SANTA_MONITORS: i32 = 303;
const ID_RESET: i32 = 400;
const ID_CLOSE: i32 = 401;

fn pct(v: f64) -> i32 {
    (v * 100.0).round() as i32
}

const SNOW_SLIDERS: [Slider; 5] = [
    Slider {
        id: 100,
        label: "Amount of snow",
        min: (range::DENSITY.0 * 100.0) as i32,
        max: (range::DENSITY.1 * 100.0) as i32,
        get: |s| pct(s.snow.density),
        set: |s, v| s.snow.density = f64::from(v) / 100.0,
        show: |v| format!("{v} %"),
    },
    Slider {
        id: 101,
        label: "Smallest flakes",
        min: range::SIZE.0 as i32,
        max: range::SIZE.1 as i32,
        get: |s| s.snow.size_min.round() as i32,
        set: |s, v| {
            s.snow.size_min = f64::from(v);
            s.snow.size_max = s.snow.size_max.max(s.snow.size_min);
        },
        show: |v| format!("{v} px"),
    },
    Slider {
        id: 102,
        label: "Largest flakes",
        min: range::SIZE.0 as i32,
        max: range::SIZE.1 as i32,
        get: |s| s.snow.size_max.round() as i32,
        set: |s, v| {
            s.snow.size_max = f64::from(v);
            s.snow.size_min = s.snow.size_min.min(s.snow.size_max);
        },
        show: |v| format!("{v} px"),
    },
    Slider {
        id: 103,
        label: "Fall speed",
        min: (range::FALL_SPEED.0 * 100.0) as i32,
        max: (range::FALL_SPEED.1 * 100.0) as i32,
        get: |s| pct(s.snow.fall_speed),
        set: |s, v| s.snow.fall_speed = f64::from(v) / 100.0,
        show: |v| format!("{v} %"),
    },
    Slider {
        id: 104,
        label: "Depth layers",
        min: 1,
        max: MAX_LAYERS as i32,
        get: |s| s.snow.layers as i32,
        set: |s, v| s.snow.layers = v as usize,
        show: |v| v.to_string(),
    },
];

const PLACEMENTS: [&str; 2] = [
    "Behind windows (default)",
    "Front layers in front of windows",
];

const OVER_SLIDERS: [Slider; 1] = [Slider {
    id: 105,
    label: "Layers over windows",
    min: 0,
    max: MAX_LAYERS as i32,
    get: |s| s.layers_over_windows as i32,
    set: |s, v| s.layers_over_windows = v as usize,
    show: |v| v.to_string(),
}];

const SANTA_SLIDERS: [Slider; 5] = [
    Slider {
        id: 140,
        label: "Minutes between flights",
        // Half minutes.
        min: 1,
        max: 120,
        get: |s| (s.santa.params.interval * 2.0).round().max(1.0) as i32,
        set: |s, v| s.santa.params.interval = f64::from(v) / 2.0,
        show: |v| {
            if v % 2 == 0 {
                format!("{} min", v / 2)
            } else {
                format!("{}.5 min", v / 2)
            }
        },
    },
    Slider {
        id: 141,
        label: "Santa's speed",
        // Tens of px/s.
        min: (santa_limits::SPEED.0 / 10.0) as i32,
        max: (santa_limits::SPEED.1 / 10.0) as i32,
        get: |s| (s.santa.params.speed / 10.0).round() as i32,
        set: |s, v| s.santa.params.speed = f64::from(v) * 10.0,
        show: |v| format!("{} px/s", v * 10),
    },
    Slider {
        id: 142,
        label: "Wind on Santa",
        min: 0,
        max: (santa_limits::WIND.1 * 100.0) as i32,
        get: |s| pct(s.santa.params.wind),
        set: |s, v| s.santa.params.wind = f64::from(v) / 100.0,
        show: |v| format!("{v} %"),
    },
    Slider {
        id: 143,
        label: "Smallest Santa",
        min: (santa_limits::SIZE.0 * 100.0) as i32,
        max: (santa_limits::SIZE.1 * 100.0) as i32,
        get: |s| pct(s.santa.params.size_min),
        set: |s, v| {
            s.santa.params.size_min = f64::from(v) / 100.0;
            s.santa.params.size_max = s.santa.params.size_max.max(s.santa.params.size_min);
        },
        show: |v| format!("{v} %"),
    },
    Slider {
        id: 144,
        label: "Largest Santa",
        min: (santa_limits::SIZE.0 * 100.0) as i32,
        max: (santa_limits::SIZE.1 * 100.0) as i32,
        get: |s| pct(s.santa.params.size_max),
        set: |s, v| {
            s.santa.params.size_max = f64::from(v) / 100.0;
            s.santa.params.size_min = s.santa.params.size_min.min(s.santa.params.size_max);
        },
        show: |v| format!("{v} %"),
    },
];

const WIND_SLIDERS: [Slider; 2] = [
    Slider {
        id: 110,
        label: "Wind strength",
        min: range::WIND_STRENGTH.0 as i32,
        max: range::WIND_STRENGTH.1 as i32,
        get: |s| s.wind.strength.round() as i32,
        set: |s, v| s.wind.strength = f64::from(v),
        show: |v| format!("{v} px/s"),
    },
    Slider {
        id: 111,
        label: "Gusts per minute",
        min: range::GUSTS.0 as i32,
        max: range::GUSTS.1 as i32,
        get: |s| s.wind.gusts_per_minute.round() as i32,
        set: |s, v| s.wind.gusts_per_minute = f64::from(v),
        show: |v| v.to_string(),
    },
];

const PILE_SLIDERS: [Slider; 6] = [
    Slider {
        id: 120,
        label: "Deepest snow",
        min: 4,
        max: 200,
        get: |s| s.pile.params.max_depth.round() as i32,
        set: |s, v| {
            s.pile.params.max_depth = f64::from(v);
            s.pile.min_depth = s.pile.min_depth.min(s.pile.params.max_depth);
        },
        show: |v| format!("{v} px"),
    },
    Slider {
        id: 124,
        label: "Shallowest snow",
        min: 0,
        max: 200,
        get: |s| s.pile.min_depth.round() as i32,
        set: |s, v| {
            s.pile.min_depth = f64::from(v);
            s.pile.params.max_depth = s.pile.params.max_depth.max(s.pile.min_depth);
        },
        show: |v| format!("{v} px"),
    },
    Slider {
        id: 121,
        label: "Pile growth",
        min: 0,
        max: 20,
        get: |s| s.pile.params.growth.round() as i32,
        set: |s, v| s.pile.params.growth = f64::from(v),
        show: |v| format!("{v}×"),
    },
    Slider {
        id: 122,
        label: "Melting",
        min: 0,
        max: 20,
        get: |s| s.pile.params.melt_rate.round() as i32,
        set: |s, v| s.pile.params.melt_rate = f64::from(v),
        show: |v| format!("{v} px/min"),
    },
    Slider {
        id: 123,
        label: "Wind erosion",
        min: 0,
        max: 10,
        get: |s| s.pile.params.erosion.round() as i32,
        set: |s, v| s.pile.params.erosion = f64::from(v),
        show: |v| format!("{v}×"),
    },
    Slider {
        id: 125,
        label: "Spindrift",
        min: 0,
        max: 300,
        get: |s| pct(s.pile.spindrift),
        set: |s, v| s.pile.spindrift = f64::from(v) / 100.0,
        show: |v| format!("{v} %"),
    },
];

const WINDOW_SLIDERS: [Slider; 1] = [Slider {
    id: 130,
    label: "Deepest on windows",
    min: range::WINDOW_DEPTH.0 as i32,
    max: range::WINDOW_DEPTH.1 as i32,
    get: |s| s.pile.window_max_depth.round() as i32,
    set: |s, v| s.pile.window_max_depth = f64::from(v),
    show: |v| format!("{v} px"),
}];

const RATES: [&str; MAX_DIVISOR as usize] = [
    "Every screen refresh",
    "Half the refresh rate (default)",
    "A third of the refresh rate",
    "A quarter of the refresh rate",
];

struct State {
    dpi: u32,
    font: HFONT,
    icons: [HICON; 2],
    children: Vec<HWND>,
    /// Keeps the accessible names' service alive while the controls live.
    _names: AccNames,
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

    fn none() -> Self {
        Self { service: None }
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

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn all_sliders() -> impl Iterator<Item = &'static Slider> {
    SNOW_SLIDERS
        .iter()
        .chain(OVER_SLIDERS.iter())
        .chain(SANTA_SLIDERS.iter())
        .chain(WIND_SLIDERS.iter())
        .chain(PILE_SLIDERS.iter())
        .chain(WINDOW_SLIDERS.iter())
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

        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("SnowdriftSettings"),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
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
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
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
        build(hwnd, GetDpiForWindow(hwnd))?;
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// Lets Tab, arrows and Enter move between controls. Call from the message
/// loop before translating; true means the message was handled.
pub fn dialog_message(msg: &MSG) -> bool {
    let hwnd = HWND(HWND_OPEN.load(Ordering::Relaxed) as *mut _);
    !hwnd.is_invalid() && unsafe { IsDialogMessageW(hwnd, msg).as_bool() }
}

fn scale(v: i32, dpi: u32) -> i32 {
    (v as i64 * dpi as i64 / 96) as i32
}

/// Creates every control for `dpi` and sizes the window to fit.
unsafe fn build(hwnd: HWND, dpi: u32) -> Result<()> {
    unsafe {
        teardown();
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
        let font = CreateFontIndirectW(&metrics.lfMessageFont);
        let icons = [
            crate::winicon::snowflake_icon(GetSystemMetricsForDpi(SM_CXSMICON, dpi) as u32)?,
            crate::winicon::snowflake_icon(GetSystemMetricsForDpi(SM_CXICON, dpi) as u32)?,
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
            y: MARGIN,
            x0: MARGIN,
            names: AccNames::new(),
        };
        let s = store::current();

        // Left column.
        b.group("Snow", (SNOW_SLIDERS.len() + 2) as i32 * ROW, |b| {
            for sl in &SNOW_SLIDERS {
                b.slider(sl, &s);
            }
            let placement = b.combo(ID_PLACEMENT, "Snow falls", &PLACEMENTS);
            set_combo(
                placement,
                usize::from(s.placement == Placement::AboveWindows),
            );
            for sl in &OVER_SLIDERS {
                b.slider(sl, &s);
            }
        });
        b.group("Wind", ROW + WIND_SLIDERS.len() as i32 * ROW, |b| {
            b.check(ID_WIND, "Wind", s.wind.enabled);
            for sl in &WIND_SLIDERS {
                b.slider(sl, &s);
            }
        });
        b.group("Behaviour", 4 * ROW, |b| {
            let rate = b.combo(ID_RATE, "Frame rate", &RATES);
            set_combo(rate, s.frame_divisor as usize - 1);
            let quality = b.combo(
                ID_QUALITY,
                "Flake quality",
                &["Smooth (default)", "Fast (less GPU work)"],
            );
            set_combo(
                quality,
                if s.snow.quality == Quality::Fast {
                    1
                } else {
                    0
                },
            );
            b.check(ID_BATTERY, "Pause the snow on battery", s.pause_on_battery);
            b.check(ID_AUTOSTART, "Start with Windows", store::autostart());
        });
        let left_bottom = b.y;

        // Right column.
        b.x0 = 2 * MARGIN + COL_W;
        b.y = MARGIN;
        let pile_rows = 3 + PILE_SLIDERS.len() + WINDOW_SLIDERS.len();
        b.group("Snow piles", pile_rows as i32 * ROW, |b| {
            b.check(
                ID_PILE,
                "Snow piles up at the bottom of the screen",
                s.pile.bottom,
            );
            for sl in &PILE_SLIDERS {
                b.slider(sl, &s);
            }
            b.check(
                ID_WINDOW_PILE,
                "Snow piles up on top of windows",
                s.pile.windows,
            );
            for sl in &WINDOW_SLIDERS {
                b.slider(sl, &s);
            }
            b.check(
                ID_CRUMBLE,
                "Crumble when windows move",
                s.pile.window_crumble,
            );
        });
        b.group("Santa", (3 + SANTA_SLIDERS.len()) as i32 * ROW, |b| {
            b.check(
                ID_SANTA,
                "Santa flies across the screens every few minutes",
                s.santa.enabled,
            );
            for sl in &SANTA_SLIDERS {
                b.slider(sl, &s);
            }
            b.check(
                ID_SANTA_FRONT,
                "The nearest snow falls in front of Santa",
                s.santa.front_snow,
            );
            let monitors = b.combo(
                ID_SANTA_MONITORS,
                "Santa flies over",
                &["All monitors", "The main monitor only"],
            );
            set_combo(
                monitors,
                usize::from(s.santa.monitors == SantaMonitors::Primary),
            );
        });
        let by = b.y.max(left_bottom) + 4;
        b.x0 = MARGIN;
        b.button(ID_RESET, "Reset to defaults", MARGIN, by, 150);
        b.button(ID_CLOSE, "Close", WIDTH - MARGIN - 100, by, 100);
        let height = by + 28 + MARGIN;

        let children = std::mem::take(&mut b.children);
        let names = std::mem::replace(&mut b.names, AccNames::none());
        STATE.with(|st| {
            *st.borrow_mut() = Some(State {
                dpi,
                font,
                icons,
                children,
                _names: names,
            })
        });
        sync_enabled(hwnd, &s);

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: scale(WIDTH, dpi),
            bottom: scale(height, dpi),
        };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        AdjustWindowRectExForDpi(&mut rect, style, false, WS_EX_CONTROLPARENT, dpi)?;
        SetWindowPos(
            hwnd,
            None,
            0,
            0,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        )?;
    }
    Ok(())
}

/// Destroys the controls and GDI objects of the current layout.
unsafe fn teardown() {
    if let Some(st) = STATE.with(|st| st.borrow_mut().take()) {
        unsafe {
            for c in st.children {
                let _ = DestroyWindow(c);
            }
            let _ = DeleteObject(HGDIOBJ(st.font.0));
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
    children: Vec<HWND>,
    /// Next row's top, 96-DPI px.
    y: i32,
    /// The current column's left edge, 96-DPI px.
    x0: i32,
    names: AccNames,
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
                WINDOW_STYLE(style) | WS_CHILD | WS_VISIBLE,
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
            self.children.push(hwnd);
            hwnd
        }
    }

    fn group(&mut self, title: &str, inner: i32, body: impl FnOnce(&mut Self)) {
        let top = self.y;
        self.child(
            w!("BUTTON"),
            title,
            BS_GROUPBOX as u32,
            -1,
            (self.x0, top, COL_W, inner + 34),
        );
        self.y = top + 24;
        body(self);
        self.y = top + inner + 34 + 8;
    }

    fn label(&mut self, text: &str) {
        self.child(
            w!("STATIC"),
            text,
            0,
            -1,
            (self.x0 + 12, self.y + 4, LABEL_W, 20),
        );
    }

    fn slider(&mut self, sl: &Slider, s: &Settings) {
        self.label(sl.label);
        let x = self.x0 + 12 + LABEL_W;
        let w = COL_W - 24 - LABEL_W - VALUE_W;
        let tb = self.child(
            TRACKBAR_CLASSW,
            "",
            TBS_NOTICKS | WS_TABSTOP.0,
            sl.id,
            (x, self.y, w, 26),
        );
        self.names.set(tb, sl.label);
        let value = (sl.get)(s);
        unsafe {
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
        self.child(
            w!("STATIC"),
            &(sl.show)(value),
            SS_RIGHT,
            sl.id + 1000,
            (x + w, self.y + 4, VALUE_W, 20),
        );
        self.y += ROW;
    }

    fn check(&mut self, id: i32, text: &str, on: bool) {
        let cb = self.child(
            w!("BUTTON"),
            text,
            BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0 | WS_GROUP.0,
            id,
            (self.x0 + 12, self.y + 3, COL_W - 24, 22),
        );
        unsafe {
            SendMessageW(cb, BM_SETCHECK, Some(WPARAM(on as usize)), None);
        }
        self.y += ROW;
    }

    fn combo(&mut self, id: i32, label: &str, items: &[&str]) -> HWND {
        self.label(label);
        let x = self.x0 + 12 + LABEL_W;
        let cb = self.child(
            w!("COMBOBOX"),
            "",
            CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0 | WS_VSCROLL.0,
            id,
            (x, self.y, COL_W - 24 - LABEL_W, 200),
        );
        self.names.set(cb, label);
        for item in items {
            let text = HSTRING::from(*item);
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
            BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            id,
            (x, y, w, 28),
        );
    }
}

fn set_combo(cb: HWND, index: usize) {
    unsafe {
        SendMessageW(cb, CB_SETCURSEL, Some(WPARAM(index)), None);
    }
}

fn item(hwnd: HWND, id: i32) -> HWND {
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetDlgItem(Some(hwnd), id).unwrap_or_default()
    }
}

/// Puts every control back in line with the settings (after reset, or when a
/// min/max pair pushed its partner).
fn refresh(hwnd: HWND) {
    let s = store::current();
    unsafe {
        for sl in all_sliders() {
            let v = (sl.get)(&s);
            SendMessageW(
                item(hwnd, sl.id),
                TBM_SETPOS,
                Some(WPARAM(1)),
                Some(LPARAM(v as isize)),
            );
            let _ = SetWindowTextW(item(hwnd, sl.id + 1000), &HSTRING::from((sl.show)(v)));
        }
        SendMessageW(
            item(hwnd, ID_WIND),
            BM_SETCHECK,
            Some(WPARAM(s.wind.enabled as usize)),
            None,
        );
        SendMessageW(
            item(hwnd, ID_PILE),
            BM_SETCHECK,
            Some(WPARAM(s.pile.bottom as usize)),
            None,
        );
        SendMessageW(
            item(hwnd, ID_WINDOW_PILE),
            BM_SETCHECK,
            Some(WPARAM(s.pile.windows as usize)),
            None,
        );
        SendMessageW(
            item(hwnd, ID_CRUMBLE),
            BM_SETCHECK,
            Some(WPARAM(s.pile.window_crumble as usize)),
            None,
        );
        SendMessageW(
            item(hwnd, ID_SANTA),
            BM_SETCHECK,
            Some(WPARAM(s.santa.enabled as usize)),
            None,
        );
        SendMessageW(
            item(hwnd, ID_SANTA_FRONT),
            BM_SETCHECK,
            Some(WPARAM(s.santa.front_snow as usize)),
            None,
        );
        SendMessageW(
            item(hwnd, ID_BATTERY),
            BM_SETCHECK,
            Some(WPARAM(s.pause_on_battery as usize)),
            None,
        );
    }
    set_combo(item(hwnd, ID_RATE), s.frame_divisor as usize - 1);
    set_combo(
        item(hwnd, ID_QUALITY),
        usize::from(s.snow.quality == Quality::Fast),
    );
    set_combo(
        item(hwnd, ID_PLACEMENT),
        usize::from(s.placement == Placement::AboveWindows),
    );
    set_combo(
        item(hwnd, ID_SANTA_MONITORS),
        usize::from(s.santa.monitors == SantaMonitors::Primary),
    );
    sync_enabled(hwnd, &s);
}

/// Wind and pile rows grey out while the wind or the piles are off.
fn sync_enabled(hwnd: HWND, s: &Settings) {
    let rows = WIND_SLIDERS
        .iter()
        .map(|sl| (sl, s.wind.enabled))
        .chain(PILE_SLIDERS.iter().map(|sl| (sl, s.pile.bottom)))
        .chain(WINDOW_SLIDERS.iter().map(|sl| (sl, s.pile.windows)))
        .chain(
            OVER_SLIDERS
                .iter()
                .map(|sl| (sl, s.placement == Placement::AboveWindows)),
        )
        .chain(SANTA_SLIDERS.iter().map(|sl| (sl, s.santa.enabled)));
    for (sl, on) in rows {
        unsafe {
            let _ = EnableWindow(item(hwnd, sl.id), on);
        }
    }
    unsafe {
        let _ = EnableWindow(item(hwnd, ID_CRUMBLE), s.pile.windows);
        let _ = EnableWindow(item(hwnd, ID_SANTA_FRONT), s.santa.enabled);
        let _ = EnableWindow(item(hwnd, ID_SANTA_MONITORS), s.santa.enabled);
    }
}

fn checked(hwnd: HWND, id: i32) -> bool {
    unsafe { SendMessageW(item(hwnd, id), BM_GETCHECK, None, None).0 == 1 }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_HSCROLL => {
                let tb = HWND(lparam.0 as *mut _);
                let id = GetDlgCtrlID(tb);
                if let Some(sl) = all_sliders().find(|s| s.id == id) {
                    let v = SendMessageW(tb, TBM_GETPOS, None, None).0 as i32;
                    let before = store::current();
                    store::update(|s| (sl.set)(s, v));
                    let _ = SetWindowTextW(item(hwnd, sl.id + 1000), &HSTRING::from((sl.show)(v)));
                    // A min/max pair may have moved its partner.
                    let after = store::current();
                    if before.snow.size_min != after.snow.size_min
                        || before.snow.size_max != after.snow.size_max
                        || before.pile.min_depth != after.pile.min_depth
                        || before.pile.params.max_depth != after.pile.params.max_depth
                        || before.santa.params.size_min != after.santa.params.size_min
                        || before.santa.params.size_max != after.santa.params.size_max
                    {
                        refresh(hwnd);
                    }
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                let id = (wparam.0 & 0xffff) as i32;
                let code = ((wparam.0 >> 16) & 0xffff) as u32;
                match (id, code) {
                    (ID_WIND, BN_CLICKED) => {
                        let on = checked(hwnd, ID_WIND);
                        store::update(|s| s.wind.enabled = on);
                        sync_enabled(hwnd, &store::current());
                    }
                    (ID_WINDOW_PILE, BN_CLICKED) => {
                        let on = checked(hwnd, ID_WINDOW_PILE);
                        store::update(|s| s.pile.windows = on);
                        sync_enabled(hwnd, &store::current());
                    }
                    (ID_CRUMBLE, BN_CLICKED) => {
                        let on = checked(hwnd, ID_CRUMBLE);
                        store::update(|s| s.pile.window_crumble = on);
                    }
                    (ID_PILE, BN_CLICKED) => {
                        let on = checked(hwnd, ID_PILE);
                        store::update(|s| s.pile.bottom = on);
                        sync_enabled(hwnd, &store::current());
                    }
                    (ID_SANTA, BN_CLICKED) => {
                        let on = checked(hwnd, ID_SANTA);
                        store::update(|s| s.santa.enabled = on);
                        sync_enabled(hwnd, &store::current());
                    }
                    (ID_SANTA_FRONT, BN_CLICKED) => {
                        let on = checked(hwnd, ID_SANTA_FRONT);
                        store::update(|s| s.santa.front_snow = on);
                    }
                    (ID_PLACEMENT, CBN_SELCHANGE) => {
                        let i = SendMessageW(item(hwnd, ID_PLACEMENT), CB_GETCURSEL, None, None).0;
                        store::update(|s| {
                            s.placement = if i == 1 {
                                Placement::AboveWindows
                            } else {
                                Placement::Desktop
                            }
                        });
                        sync_enabled(hwnd, &store::current());
                    }
                    (ID_SANTA_MONITORS, CBN_SELCHANGE) => {
                        let i =
                            SendMessageW(item(hwnd, ID_SANTA_MONITORS), CB_GETCURSEL, None, None).0;
                        store::update(|s| {
                            s.santa.monitors = if i == 1 {
                                SantaMonitors::Primary
                            } else {
                                SantaMonitors::All
                            }
                        });
                    }
                    (ID_BATTERY, BN_CLICKED) => {
                        let on = checked(hwnd, ID_BATTERY);
                        store::update(|s| s.pause_on_battery = on);
                    }
                    (ID_AUTOSTART, BN_CLICKED) => store::set_autostart(checked(hwnd, ID_AUTOSTART)),
                    (ID_RATE, CBN_SELCHANGE) => {
                        let i = SendMessageW(item(hwnd, ID_RATE), CB_GETCURSEL, None, None).0;
                        if i >= 0 {
                            store::update(|s| s.frame_divisor = i as u32 + 1);
                        }
                    }
                    (ID_QUALITY, CBN_SELCHANGE) => {
                        let i = SendMessageW(item(hwnd, ID_QUALITY), CB_GETCURSEL, None, None).0;
                        store::update(|s| {
                            s.snow.quality = if i == 1 {
                                Quality::Fast
                            } else {
                                Quality::Smooth
                            }
                        });
                    }
                    (ID_RESET, BN_CLICKED) => {
                        store::update(|s| {
                            *s = Settings {
                                paused: s.paused,
                                ..Settings::default()
                            }
                        });
                        refresh(hwnd);
                    }
                    // IDCANCEL (2) comes from Esc through IsDialogMessage.
                    (ID_CLOSE, BN_CLICKED) | (2, _) => {
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                // Labels, checkboxes and sliders on the window's own background.
                let brush: HBRUSH = GetSysColorBrush(COLOR_WINDOW);
                LRESULT(brush.0 as isize)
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
                if STATE.with(|st| st.borrow().as_ref().map(|s| s.dpi)) != Some(dpi) {
                    let _ = build(hwnd, dpi);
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
