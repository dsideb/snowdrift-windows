//! The snow on one window, drawn in its own small window stacked right above
//! that window, like snowdrift-gnome's ledge actor stacked above its window
//! actor. Windows above it then hide it exactly, in the same composition as
//! everything else: no window shapes guessed from scans, no lag when another
//! window is dragged over it.
//!
//! Each is a click-through, never-activated popup with no redirection bitmap,
//! holding a small composition swap chain (window width × deepest snow). It
//! redraws only when its snow changes or eases in after a pile step.
//!
//! It is owned by the window it lies on: Windows keeps an owned window above
//! its owner and raises both together when the owner comes to the front, in
//! the same frame (restacking it ourselves came a couple of frames late, so a
//! window brought forward showed bare first). A cross-thread owner shares its
//! input queue with the owned window's thread, so each snow window lives on
//! a small thread of its own that only pumps messages: a hung app can then
//! only hold up its own snow window, never another app, and the snow thread
//! for no longer than CREATE_WAIT as the window is made.
//! The snow thread draws into it and moves it with asynchronous calls only.
//! When Windows refuses the owner (an elevated app), the window is made
//! without one and restacked every frame as before.

use std::cell::RefCell;
use std::sync::Once;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use snowdrift::core::spans::Rect;
use windows::Win32::Foundation::{
    E_ACCESSDENIED, E_FAIL, ERROR_TIMEOUT, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11RenderTargetView, ID3D11Texture2D};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISwapChain1,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GW_HWNDPREV, GWL_EXSTYLE,
    GetMessageW, GetWindow, GetWindowLongW, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST,
    IsWindowVisible, LWA_ALPHA, MA_NOACTIVATE, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    SW_HIDE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SWP_NOZORDER, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, ShowWindowAsync,
    WM_CLOSE, WM_DESTROY, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Error, HRESULT, Result, w};

use crate::gpu::{Gpu, LedgeWindowConstants};

pub const CLASS: &str = "SnowdriftLedge";

pub struct LedgeWindow {
    hwnd: HWND,
    swap_chain: IDXGISwapChain1,
    view: Option<ID3D11RenderTargetView>,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    buffer: ID3D11Buffer,
    /// Where it is, physical px.
    rect: Rect,
    /// It sits right above its window and is shown.
    placed: bool,
    /// The ledge data version it last drew, whether it was mid-blend, and when (s).
    pub drawn: Option<(u64, bool, f64)>,
    owner: HWND,
    /// Owned by its window (not the unowned fallback for elevated apps).
    owned: bool,
    /// When its window went to another virtual desktop (s), while it is there.
    pub parked_at: Option<f64>,
    /// Windows it may not be stacked right below (elevated apps' windows):
    /// skipped when looking for the window above its owner.
    denied: Vec<HWND>,
}

/// How long Windows has to cloak a parked snow window along with its owner, s.
const PARK_GRACE: f64 = 0.5;

/// How long a snow window may take to make, as the snow stands still
/// meanwhile. A hung app can hold up a window that it owns.
const CREATE_WAIT: Duration = Duration::from_millis(500);

/// At most this many windows in `denied`.
const MAX_DENIED: usize = 32;

/// A ledge window and its owner, for moving it the moment the owner moves
/// (owner_moved), between frames.
struct Owned {
    owner: HWND,
    ledge: HWND,
    /// The ledge window's offset from the owner's frame, px.
    dx: i32,
    dy: i32,
    /// The owner's frame when last seen.
    frame: Rect,
    /// Snow rides along (crumbling off); else it goes when the owner moves.
    follow: bool,
}

thread_local! {
    static OWNED: RefCell<Vec<Owned>> = const { RefCell::new(Vec::new()) };
}

/// Window event hook (wintrack.rs): `owner` moved or resized to `frame`. Its
/// snow window follows at once instead of at the next frame (no visible lag
/// behind a dragged window), or, when the snow crumbles off, hides at once
/// (the falling snow takes over at the next frame). A resize waits for the
/// next frame, which works the snow out (side_resize.rs).
pub fn owner_moved(owner: HWND, frame: Rect) {
    OWNED.with(|o| {
        let mut o = o.borrow_mut();
        let Some(e) = o.iter_mut().find(|e| e.owner == owner) else {
            return;
        };
        let moved = frame.x != e.frame.x || frame.y != e.frame.y;
        let same_size = frame.width == e.frame.width;
        if !moved || !same_size {
            return;
        }
        e.frame = frame;
        unsafe {
            if e.follow {
                let _ = SetWindowPos(
                    e.ledge,
                    None,
                    frame.x + e.dx,
                    frame.y + e.dy,
                    0,
                    0,
                    SWP_NOSIZE
                        | SWP_NOZORDER
                        | SWP_NOACTIVATE
                        | SWP_NOOWNERZORDER
                        | SWP_ASYNCWINDOWPOS,
                );
            } else {
                let _ = ShowWindowAsync(e.ledge, SW_HIDE);
            }
        }
    });
}

impl LedgeWindow {
    /// Its window went to another virtual desktop (`now`: s). An owned snow
    /// window goes with it: Windows cloaks it and slides it with its owner,
    /// so it is kept as it is and comes back with its window, already drawn.
    /// False when it should go instead: unowned, or still not cloaked by
    /// Windows a moment after its window was (it is then hidden, and shown
    /// again when its window comes back).
    pub fn park(&mut self, now: f64) -> bool {
        if !self.owned {
            return false;
        }
        let since = *self.parked_at.get_or_insert(now);
        if self.placed && now - since > PARK_GRACE && !self.cloaked() {
            self.placed = false;
            unsafe {
                let _ = ShowWindowAsync(self.hwnd, SW_HIDE);
            }
        }
        true
    }

    /// Windows has cloaked it (it is on another virtual desktop).
    fn cloaked(&self) -> bool {
        let mut cloaked = 0u32;
        let _ = unsafe {
            DwmGetWindowAttribute(
                self.hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut _,
                size_of::<u32>() as u32,
            )
        };
        cloaked != 0
    }

    /// A snow window for the window `owner`, at `rect` (physical px), hidden.
    /// Owned by `owner` if Windows allows it all the way (an elevated owner
    /// may refuse a step), else with no owner.
    pub fn new(gpu: &Gpu, rect: Rect, owner: HWND) -> Result<Self> {
        Self::build(gpu, rect, owner, true).or_else(|e| {
            crate::log(&format!(
                "window snow: can't own it by window {:#x} ({e}), making it unowned",
                owner.0 as usize
            ));
            Self::build(gpu, rect, owner, false)
        })
    }

    fn build(gpu: &Gpu, rect: Rect, owner: HWND, owned: bool) -> Result<Self> {
        let hwnd = spawn_window(rect, owned.then_some(owner))?;
        let made = Self::attach(gpu, hwnd, rect, owner).map(|mut w| {
            w.owned = owned;
            w
        });
        if made.is_err() {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        made
    }

    /// Gives the new window `hwnd` its swap chain.
    fn attach(gpu: &Gpu, hwnd: HWND, rect: Rect, owner: HWND) -> Result<Self> {
        unsafe {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: rect.width.max(1) as u32,
                Height: rect.height.max(1) as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap_chain = gpu
                .factory
                .CreateSwapChainForComposition(&gpu.device, &desc, None)?;
            let target = gpu.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = gpu.dcomp.CreateVisual()?;
            visual.SetContent(&swap_chain)?;
            target.SetRoot(&visual)?;
            gpu.dcomp.Commit()?;
            let mut w = Self {
                hwnd,
                swap_chain,
                view: None,
                _target: target,
                _visual: visual,
                buffer: gpu.create_ledge_window_buffer()?,
                rect,
                placed: false,
                drawn: None,
                owner,
                owned: false,
                parked_at: None,
                denied: Vec::new(),
            };
            w.make_view(gpu)?;
            Ok(w)
        }
    }

    fn make_view(&mut self, gpu: &Gpu) -> Result<()> {
        unsafe {
            let buffer: ID3D11Texture2D = self.swap_chain.GetBuffer(0)?;
            let mut view = None;
            gpu.device
                .CreateRenderTargetView(&buffer, None, Some(&mut view))?;
            self.view = view;
        }
        Ok(())
    }

    /// Moves and sizes it to `rect` (physical px) and stacks it right above
    /// `owner`, whose frame is `frame`. Cheap when nothing changed.
    pub fn place(
        &mut self,
        gpu: &Gpu,
        owner: HWND,
        frame: Rect,
        rect: Rect,
        follow: bool,
    ) -> Result<()> {
        self.owner = owner;
        let ledge = self.hwnd;
        OWNED.with(|o| {
            let mut o = o.borrow_mut();
            let e = Owned {
                owner,
                ledge,
                dx: rect.x - frame.x,
                dy: rect.y - frame.y,
                frame,
                follow,
            };
            match o.iter_mut().find(|e| e.ledge == ledge) {
                Some(old) => *old = e,
                None => o.push(e),
            }
        });
        let resized = rect.width != self.rect.width || rect.height != self.rect.height;
        if resized {
            self.view = None;
            unsafe {
                self.swap_chain.ResizeBuffers(
                    2,
                    rect.width.max(1) as u32,
                    rect.height.max(1) as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
            }
            self.make_view(gpu)?;
            self.drawn = None;
        }
        unsafe {
            let prev = self.window_above(owner);
            let above = prev == self.hwnd;
            if above && self.placed && rect == self.rect {
                return Ok(());
            }
            let topmost = |h: HWND| GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            let owner_topmost = topmost(owner);
            if topmost(self.hwnd) && !owner_topmost {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_NOTOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
                );
            }
            let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS;
            let (x, y, w, h) = (rect.x, rect.y, rect.width.max(1), rect.height.max(1));
            if above {
                SetWindowPos(self.hwnd, None, x, y, w, h, flags | SWP_NOZORDER)?;
            } else {
                // Right above the owner: below the window that is above it.
                // When that one is in the topmost band and the owner is not,
                // the owner is the top of its band: so is the snow. Owned, it
                // then stays there (below the owner's own pop-ups and
                // dialogs) as Windows raises the owner; this only puts it
                // back after a change. Windows refuses to stack it below a
                // window of an elevated app (Task Manager's own windows
                // around it): then it goes below the next one up.
                let mut c = prev;
                loop {
                    let after = if c.is_invalid() {
                        if owner_topmost {
                            HWND_TOPMOST
                        } else {
                            HWND_TOP
                        }
                    } else if topmost(c) && !owner_topmost {
                        HWND_TOP
                    } else {
                        c
                    };
                    match SetWindowPos(self.hwnd, Some(after), x, y, w, h, flags) {
                        Ok(()) => break,
                        Err(e)
                            if e.code() == E_ACCESSDENIED
                                && after == c
                                && self.denied.len() < MAX_DENIED =>
                        {
                            crate::log(&format!(
                                "window snow: may not go below window {:#x}, trying the next one up",
                                c.0 as usize
                            ));
                            self.denied.push(c);
                            c = self.window_above(c);
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        self.rect = rect;
        self.placed = true;
        Ok(())
    }

    /// The first window above `h` that shows and that this window may be
    /// stacked below (or this window itself); invalid at the top.
    fn window_above(&self, h: HWND) -> HWND {
        let mut w = h;
        for _ in 0..4096 {
            w = unsafe { GetWindow(w, GW_HWNDPREV) }.unwrap_or_default();
            if w.is_invalid() || w == self.hwnd {
                return w;
            }
            if unsafe { IsWindowVisible(w) }.as_bool() && !self.denied.contains(&w) {
                return w;
            }
        }
        HWND::default()
    }

    pub fn draw(&mut self, gpu: &Gpu, constants: &LedgeWindowConstants) -> Result<()> {
        let Some(view) = &self.view else {
            return Ok(());
        };
        gpu.draw_ledge(
            view,
            self.rect.width.max(1) as u32,
            self.rect.height.max(1) as u32,
            &self.buffer,
            constants,
        )?;
        unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)).ok() }
    }
}

impl Drop for LedgeWindow {
    fn drop(&mut self) {
        self.view = None;
        let ledge = self.hwnd;
        OWNED.with(|o| o.borrow_mut().retain(|e| e.ledge != ledge));
        // Destroyed on its own thread, which then ends. Gone already when
        // its owner closed (Windows destroys owned windows with their owner).
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Makes a snow window owned by `owner` (or by nobody) on a new thread that
/// pumps its messages until it is destroyed.
fn spawn_window(rect: Rect, owner: Option<HWND>) -> Result<HWND> {
    let (tx, rx) = std::sync::mpsc::channel::<std::result::Result<usize, HRESULT>>();
    let owner_id = owner.map(|o| o.0 as usize);
    std::thread::Builder::new()
        .name("snow-window".into())
        .stack_size(64 * 1024)
        .spawn(move || unsafe {
            let owner = owner_id.map(|o| HWND(o as *mut std::ffi::c_void));
            let hwnd = match create_window(rect, owner) {
                Ok(h) => h,
                Err(e) => {
                    let _ = tx.send(Err(e.code()));
                    return;
                }
            };
            if tx.send(Ok(hwnd.0 as usize)).is_err() {
                // Too late: nobody waits for it any more.
                let _ = DestroyWindow(hwnd);
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                DispatchMessageW(&msg);
            }
        })
        .map_err(|_| Error::from(E_FAIL))?;
    match rx.recv_timeout(CREATE_WAIT) {
        Ok(Ok(h)) => Ok(HWND(h as *mut std::ffi::c_void)),
        Ok(Err(code)) => Err(code.into()),
        Err(RecvTimeoutError::Timeout) => Err(ERROR_TIMEOUT.into()),
        Err(RecvTimeoutError::Disconnected) => Err(E_FAIL.into()),
    }
}

unsafe fn create_window(rect: Rect, owner: Option<HWND>) -> Result<HWND> {
    unsafe {
        register_class();
        let instance = GetModuleHandleW(None)?;
        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOOLWINDOW
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_NOACTIVATE,
            w!("SnowdriftLedge"),
            w!("Snowdrift"),
            WS_POPUP,
            rect.x,
            rect.y,
            rect.width.max(1),
            rect.height.max(1),
            owner,
            None,
            Some(instance.into()),
            None,
        )?;
        SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
        Ok(hwnd)
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else {
            return;
        };
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("SnowdriftLedge"),
            ..Default::default()
        };
        RegisterClassW(&class);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
