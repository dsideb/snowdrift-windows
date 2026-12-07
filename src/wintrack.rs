//! Which windows are on screen, where, and in what order: for the snow on
//! window tops (core/ledges.rs), for hiding the bottom pile behind windows,
//! and for pausing a monitor under a maximised window.
//!
//! WinEvent hooks (installed on the snow thread, which pumps messages) mark
//! the list out of date when a window moves, resizes, shows, hides, closes,
//! minimises, is cloaked (another virtual desktop) or comes to the front.
//! The snow thread then enumerates the windows again, at most once a frame:
//! no polling while nothing changes.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use snowdrift::core::ledges::WindowInfo;
use snowdrift::core::spans::Rect;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CREATE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_REORDER, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND,
    EVENT_SYSTEM_MOVESIZESTART, EnumWindows, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GWL_STYLE,
    GetAncestor, GetClassNameW, GetWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, IsZoomed, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WS_CHILD, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};
use windows::core::BOOL;

static DIRTY: AtomicBool = AtomicBool::new(true);
/// The window being moved or resized with the mouse (0: none).
static GRABBED: AtomicU64 = AtomicU64::new(0);

/// How long a window has to stay cloaked on the current virtual desktop to
/// count as closed (a desktop switch passes through that state briefly).
const CLOSED_AFTER: std::time::Duration = std::time::Duration::from_millis(600);

thread_local! {
    /// Cloaked windows on the current desktop, since when (between scans).
    static CLOAKED_HERE: RefCell<HashMap<u64, std::time::Instant>> =
        RefCell::new(HashMap::new());
}

/// Smallest window that holds snow, physical px (GNOME: 120 x 60 logical).
const MIN_WIDTH: i32 = 120;
const MIN_HEIGHT: i32 = 60;

/// The hooks; unhooked when dropped. Create and drop on the same thread,
/// which has to pump messages.
pub struct Hooks(Vec<HWINEVENTHOOK>);

impl Hooks {
    pub fn install() -> Self {
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            // Create, destroy, show, hide, reorder.
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_REORDER),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        let hooks = ranges
            .iter()
            .map(|&(min, max)| unsafe {
                SetWinEventHook(
                    min,
                    max,
                    None,
                    Some(on_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            })
            .filter(|h| !h.is_invalid())
            .collect::<Vec<_>>();
        if hooks.len() != ranges.len() {
            crate::log("window tracking: some event hooks failed");
        }
        DIRTY.store(true, Ordering::Relaxed);
        GRABBED.store(0, Ordering::Relaxed);
        Self(hooks)
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 || hwnd.is_invalid() {
        return;
    }
    // Location changes come for every child control too: only top-level windows count.
    if event == EVENT_OBJECT_LOCATIONCHANGE && unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd {
        return;
    }
    if event == EVENT_OBJECT_LOCATIONCHANGE
        && let Some(f) = frame(hwnd)
    {
        crate::ledge_window::owner_moved(hwnd, f);
    }
    if event == EVENT_SYSTEM_MOVESIZESTART {
        GRABBED.store(hwnd.0 as usize as u64, Ordering::Relaxed);
    } else if event == EVENT_SYSTEM_MOVESIZEEND {
        GRABBED.store(0, Ordering::Relaxed);
    }
    DIRTY.store(true, Ordering::Relaxed);
}

/// The window being moved or resized with the mouse, if any (its id as in WindowInfo).
pub fn grabbed() -> Option<u64> {
    match GRABBED.load(Ordering::Relaxed) {
        0 => None,
        id => Some(id),
    }
}

/// True (once) when the windows changed since the last call.
pub fn take_dirty() -> bool {
    DIRTY.swap(false, Ordering::Relaxed)
}

/// Asks for a fresh enumeration (periodic safety net, settings changes).
pub fn mark_dirty() {
    DIRTY.store(true, Ordering::Relaxed);
}

pub struct Snapshot {
    /// Windows on screen, bottom first.
    pub windows: Vec<WindowInfo>,
    /// Windows that exist and are not minimised but are not on screen
    /// (cloaked: another virtual desktop). Their snow is kept.
    pub hidden: Vec<u64>,
    /// Monitors whose frontmost application window (not counting
    /// always-on-top ones) is maximised or covers the whole monitor: the snow
    /// there is hidden and stops.
    pub filled: Vec<HMONITOR>,
}

/// Enumerates the top-level windows. `scale_at(x, y)`: physical px per
/// logical px on the monitor at that point.
pub fn snapshot(scale_at: &dyn Fn(i32, i32) -> f32) -> Snapshot {
    struct Ctx<'a> {
        top_first: Vec<WindowInfo>,
        hidden: Vec<u64>,
        /// Monitors already decided, and whether their front window fills them.
        fronts: Vec<(HMONITOR, bool)>,
        own_pid: u32,
        /// Cloaked windows on the current desktop, since when.
        cloaked_here: HashMap<u64, std::time::Instant>,
        /// Every cloaked window seen this scan.
        cloaked_seen: Vec<u64>,
        /// Some cloaked window has to be looked at again soon.
        recheck: bool,
        scale_at: &'a dyn Fn(i32, i32) -> f32,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(data.0 as *mut Ctx) };
        unsafe { look_at(hwnd, ctx) };
        BOOL(1)
    }
    unsafe fn look_at(hwnd: HWND, ctx: &mut Ctx) {
        unsafe {
            // Minimised windows count as gone: their snow falls (crumbles)
            // where it was, and they come back bare (Nicolas, 2026-12-05).
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let class = class_name(hwnd);
            if is_shell(&class)
                || class == "SnowdriftOverlay"
                || class == crate::ledge_window::CLASS
            {
                return;
            }
            // Our own settings window hides snow below it but holds none.
            let own = pid == ctx.own_pid;
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if style & WS_CHILD.0 != 0 {
                return;
            }
            // See-through overlays (screen recorders' frames, annotation and
            // capture tools, other desktop toys): click-through, or layered
            // and always on top. They neither hold snow nor hide it.
            if ex & WS_EX_TRANSPARENT.0 != 0
                || (ex & WS_EX_LAYERED.0 != 0 && ex & WS_EX_TOPMOST.0 != 0)
            {
                return;
            }
            let id = hwnd.0 as usize as u64;
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut _,
                size_of::<u32>() as u32,
            );
            if cloaked != 0 {
                // On another virtual desktop: keep its snow. Cloaked on this
                // desktop (a Store app closed or minimised, which Windows
                // often only cloaks): gone, its snow crumbles. A desktop
                // switch cloaks the windows it takes away a moment before
                // the new desktop counts as the current one, so a window
                // only counts as gone once it has stayed cloaked here for
                // CLOSED_AFTER; until then it is kept, and checked again.
                let now = std::time::Instant::now();
                let here_since =
                    (!on_other_desktop(hwnd)).then(|| *ctx.cloaked_here.entry(id).or_insert(now));
                match here_since {
                    Some(t) if now.duration_since(t) >= CLOSED_AFTER => {}
                    Some(_) => {
                        ctx.recheck = true;
                        ctx.hidden.push(id);
                    }
                    None => ctx.hidden.push(id),
                }
                ctx.cloaked_seen.push(id);
                return;
            }
            let Some(r) = frame(hwnd) else { return };
            if r.width <= 0 || r.height <= 0 {
                return;
            }
            let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid());
            let app_window = (!owned || ex & WS_EX_APPWINDOW.0 != 0)
                && ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0;
            if app_window && ex & WS_EX_TOPMOST.0 == 0 {
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
                if !mon.is_invalid() && !ctx.fronts.iter().any(|f| f.0 == mon) {
                    ctx.fronts
                        .push((mon, IsZoomed(hwnd).as_bool() || covers_monitor(mon, r)));
                }
            }
            let holds_snow = !own
                && app_window
                && !is_system_window(hwnd, &class, pid)
                && !IsZoomed(hwnd).as_bool()
                && r.width >= MIN_WIDTH
                && r.height >= MIN_HEIGHT;
            ctx.top_first.push(WindowInfo {
                id,
                rect: r,
                holds_snow,
                scale: (ctx.scale_at)(r.x + r.width / 2, r.y),
            });
        }
    }
    let mut ctx = Ctx {
        top_first: Vec::new(),
        hidden: Vec::new(),
        fronts: Vec::new(),
        own_pid: std::process::id(),
        cloaked_here: CLOAKED_HERE.take(),
        cloaked_seen: Vec::new(),
        recheck: false,
        scale_at,
    };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    let mut windows = ctx.top_first;
    windows.reverse();
    forget_gone(&windows, &ctx.hidden);
    let seen = &ctx.cloaked_seen;
    ctx.cloaked_here.retain(|id, _| seen.contains(id));
    CLOAKED_HERE.set(std::mem::take(&mut ctx.cloaked_here));
    if ctx.recheck {
        DIRTY.store(true, Ordering::Relaxed);
    }
    Snapshot {
        windows,
        hidden: ctx.hidden,
        filled: ctx.fronts.iter().filter(|f| f.1).map(|f| f.0).collect(),
    }
}

/// True when `r` (physical px) covers all of monitor `mon` (borderless
/// fullscreen: games, videos, presentations).
fn covers_monitor(mon: HMONITOR, r: Rect) -> bool {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !unsafe { GetMonitorInfoW(mon, &mut info) }.as_bool() {
        return false;
    }
    let m = info.rcMonitor;
    r.x <= m.left && r.y <= m.top && r.x + r.width >= m.right && r.y + r.height >= m.bottom
}

/// The visible frame (without the invisible resize borders of Windows 10).
pub fn frame(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    let dwm = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            size_of::<RECT>() as u32,
        )
    };
    if dwm.is_err() {
        unsafe { GetWindowRect(hwnd, &mut r).ok()? };
    }
    Some(Rect {
        x: r.left,
        y: r.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    })
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// The desktop and the taskbars: never hold or hide snow.
fn is_shell(class: &str) -> bool {
    matches!(
        class,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// Windows that hold no snow (they still hide the snow behind them): system
/// windows that Windows handles in its own way, where window snow can't be
/// made to behave like it does on ordinary windows (Nicolas, 2026-12-06).
///
/// - Shell pop-ups that are CoreWindows of their own (Start, search, Action
///   Center, the volume and network flyouts) and the task view / Alt+Tab.
/// - Windows of apps that run with more rights than snowdrift (elevated, as
///   Task Manager, Registry Editor or an admin console are by default, or
///   protected system processes). Windows won't let snowdrift tie a snow
///   window to them or stack one right below them, so their snow can't rise,
///   fall and hide with them.
fn is_system_window(hwnd: HWND, class: &str, pid: u32) -> bool {
    if matches!(
        class,
        "Windows.UI.Core.CoreWindow"
            | "MultitaskingViewFrame"
            | "XamlExplorerHostIslandWindow"
            | "ForegroundStaging"
            | "Shell_LightDismissOverlay"
    ) {
        return true;
    }
    let id = hwnd.0 as usize as u64;
    RIGHTS.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(&(p, above)) = c.get(&id)
            && p == pid
        {
            return above;
        }
        let above = runs_above_us(pid);
        c.insert(id, (pid, above));
        above
    })
}

thread_local! {
    /// Window id -> (its process, whether that process runs with more rights
    /// than ours). Looked up once per window, not every scan.
    static RIGHTS: RefCell<HashMap<u64, (u32, bool)>> = RefCell::new(HashMap::new());
}

/// Drops the windows that are gone from `RIGHTS`.
fn forget_gone(windows: &[WindowInfo], hidden: &[u64]) {
    RIGHTS.with(|c| {
        c.borrow_mut()
            .retain(|id, _| windows.iter().any(|w| w.id == *id) || hidden.contains(id))
    });
}

/// True when process `pid` has a higher integrity level than ours (elevated
/// or system), or won't even let us read it (protected processes).
fn runs_above_us(pid: u32) -> bool {
    let Some(ours) = integrity(unsafe { GetCurrentProcess() }) else {
        return false;
    };
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
    else {
        return true;
    };
    let theirs = integrity(process);
    unsafe {
        let _ = CloseHandle(process);
    }
    theirs.is_none_or(|t| t > ours)
}

/// The integrity level of a process (0x2000 medium, 0x3000 high, ...).
fn integrity(process: HANDLE) -> Option<u32> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let mut buf = [0u64; 16];
        let mut len = 0u32;
        let got = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        got.ok()?;
        let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sid = label.Label.Sid;
        let n = *GetSidSubAuthorityCount(sid);
        if n == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, u32::from(n - 1)))
    }
}

thread_local! {
    /// Made on first use, on the thread that scans (the snow thread).
    static DESKTOPS: Option<IVirtualDesktopManager> = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok()
    };
}

/// For a cloaked window: true when it sits on another virtual desktop (its
/// snow is kept for when you switch back), false when it is on this one or
/// on none (closed or minimised Store apps, which Windows often only cloaks).
/// Without the virtual desktop service, every cloaked window counts as on
/// another desktop, as before 0.9.7.
fn on_other_desktop(hwnd: HWND) -> bool {
    DESKTOPS.with(|m| {
        let Some(m) = m else { return true };
        unsafe {
            if m.IsWindowOnCurrentVirtualDesktop(hwnd)
                .is_ok_and(|on| on.as_bool())
            {
                return false;
            }
            m.GetWindowDesktopId(hwnd)
                .is_ok_and(|id| id != windows::core::GUID::zeroed())
        }
    })
}
