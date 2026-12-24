//! One monitor's snow windows, click-through, never activated, drawn by
//! Direct3D 11 into composition swap chains with premultiplied alpha:
//!
//! - the overlay: topmost, the whole monitor, the snow layers that fall in
//!   front of windows and the snow crumbling off windows;
//! - the desktop layer ("pile layer" in the code): in the desktop between the
//!   wallpaper and the icons, so under every window. It holds the snow layers
//!   that fall behind windows, Santa and the bottom pile with its spindrift:
//!   the whole monitor when it has flakes or Santa, else only a strip along
//!   the bottom edge for the pile. DWM composites the windows over it, so a
//!   moving window covers it exactly, with no guessed shapes.
//!
//! One of the two swap chains paces the frames (its waitable is what the
//! snow thread waits on): the desktop layer while it draws falling snow,
//! else the overlay. The other one presents without waiting, and only when
//! it has something new to show.
//!
//! The window has no redirection bitmap (WS_EX_NOREDIRECTIONBITMAP); its only
//! content is a DirectComposition visual holding the swap chain, so DWM blends
//! the snow over the desktop on the GPU. WS_EX_LAYERED | WS_EX_TRANSPARENT
//! makes every mouse click go to the windows underneath.

use std::sync::Once;

use windows::Win32::Foundation::WAIT_OBJECT_0;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, S_OK, WPARAM};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY_DATA_TIMESTAMP_DISJOINT, D3D11_QUERY_DESC,
    D3D11_QUERY_TIMESTAMP, D3D11_QUERY_TIMESTAMP_DISJOINT, ID3D11Buffer, ID3D11Query,
    ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectComposition::{
    DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISwapChain2,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MapWindowPoints};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, IsWindow, LWA_ALPHA,
    MA_NOACTIVATE, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WM_MOUSEACTIVATE,
    WM_NCHITTEST, WNDCLASSW, WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Interface, Result, w};

use crate::gpu::{Gpu, SnowConstants};

/// Physical px left uncovered at the top of each monitor. The taskbar drops
/// out of the topmost windows while a topmost window covers its whole monitor
/// (it takes it for a fullscreen game or video), which put the snow in front
/// of it. One px short of the full monitor, it stays topmost and the snow can
/// sit under it (src/stacking.rs).
const GAP_TOP: i32 = 1;

/// GPU timing queries in flight per overlay; results are read a few frames late.
const QUERY_RING: usize = 4;

pub struct Monitor {
    pub handle: HMONITOR,
    /// Physical px, virtual-screen coordinates.
    pub rect: RECT,
    /// The part not covered by taskbars and app bars, same coordinates.
    pub work: RECT,
    /// Physical px per logical px (DPI / 96).
    pub scale: f32,
    /// The n of its `\\.\DISPLAYn` device name (0 if it has none).
    pub number: u32,
    /// The main monitor.
    pub primary: bool,
    /// Refresh rate, Hz (0 if unknown).
    pub hz: u32,
}

struct Timing {
    disjoint: ID3D11Query,
    start: ID3D11Query,
    end: ID3D11Query,
    pending: bool,
}

/// Where a surface's window goes.
enum Placement {
    /// Topmost, in front of ordinary windows.
    Topmost,
    /// An ordinary top-level window, stacked by the caller.
    Ordinary,
    /// A child of the desktop's wallpaper window (src/desktop.rs).
    Desktop(crate::desktop::Host),
}

/// A swap chain's frame-latency waitable, closed when dropped.
struct Waitable(HANDLE);

impl Drop for Waitable {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// One click-through window and its swap chain.
struct Surface {
    hwnd: HWND,
    swap_chain: IDXGISwapChain2,
    target_view: ID3D11RenderTargetView,
    waitable: Waitable,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    width: u32,
    height: u32,
}

/// The pile layer: its window and where it is.
pub struct PileLayer {
    surface: Surface,
    /// Physical px, virtual-screen coordinates: the bottom of the monitor.
    pub rect: RECT,
    /// Something changed since the last draw (new, shown again).
    pub stale: bool,
    /// In the desktop, between the wallpaper and the icons; otherwise a
    /// top-level window kept above the desktop (stacking::keep_above_desktop).
    pub in_desktop: bool,
    /// Paces the frames (it draws falling snow every frame).
    pub pacer: bool,
}

impl PileLayer {
    pub fn hwnd(&self) -> HWND {
        self.surface.hwnd
    }

    /// False once its window is gone (Explorer restarted, taking the
    /// wallpaper window and its children with it).
    pub fn alive(&self) -> bool {
        unsafe { IsWindow(Some(self.surface.hwnd)).as_bool() }
    }
}

pub struct Overlay {
    pub monitor: Monitor,
    pub hwnd: HWND,
    /// The window's own rectangle: the monitor minus its top row (see GAP_TOP).
    pub rect: RECT,
    surface: Surface,
    /// The bottom pile's own window under all windows (None: piles off).
    pub pile_layer: Option<PileLayer>,
    /// Render px per physical px.
    pub render_scale: f32,
    timing: Vec<Timing>,
    timing_next: usize,
    pub visible: bool,
    /// This monitor's pile heights (cbuffer Pile).
    pub pile_buffer: ID3D11Buffer,
    /// The snow on window tops over this monitor (cbuffer Ledges).
    pub ledge_buffer: ID3D11Buffer,
    /// The ledge data version last uploaded (App::ledge_version).
    pub ledge_version: u64,
    /// The windows in the uploaded ledge data's occluder list, top first.
    pub occ_ids: Vec<u64>,
    /// Snow falling off windows over this monitor (cbuffer Falls).
    pub fall_buffer: ID3D11Buffer,
    /// Falls in the last upload (one more upload with none clears them).
    pub falls_shown: usize,
    /// The overlay's last frame showed something (when it is not the pacer it
    /// draws only then, and once more to clear).
    pub overlay_drawn: bool,
}

impl Monitor {
    /// Width and height, logical px.
    pub fn logical_size(&self) -> (f32, f32) {
        let r = self.rect;
        (
            (r.right - r.left) as f32 / self.scale,
            (r.bottom - r.top) as f32 / self.scale,
        )
    }
}

impl Surface {
    /// A window over `r` (physical px, screen coordinates).
    unsafe fn new(gpu: &Gpu, r: RECT, placement: Placement, render_scale: f32) -> Result<Self> {
        unsafe {
            register_class();
            let screen_w = (r.right - r.left).max(1);
            let screen_h = (r.bottom - r.top).max(1);
            let width = ((screen_w as f32 * render_scale).ceil() as u32).max(1);
            let height = ((screen_h as f32 * render_scale).ceil() as u32).max(1);
            let instance = GetModuleHandleW(None)?;
            let mut ex =
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
            let (style, parent, pos) = match placement {
                Placement::Desktop(host) => {
                    // Child coordinates: from the parent's client area.
                    let mut p = [POINT {
                        x: r.left,
                        y: r.top,
                    }];
                    MapWindowPoints(None, Some(host.parent), &mut p);
                    (WS_CHILD, Some(host.parent), p[0])
                }
                Placement::Topmost => {
                    ex |= WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
                    (
                        WS_POPUP,
                        None,
                        POINT {
                            x: r.left,
                            y: r.top,
                        },
                    )
                }
                Placement::Ordinary => {
                    ex |= WS_EX_TOOLWINDOW;
                    (
                        WS_POPUP,
                        None,
                        POINT {
                            x: r.left,
                            y: r.top,
                        },
                    )
                }
            };
            let hwnd = CreateWindowExW(
                ex,
                w!("SnowdriftOverlay"),
                w!("Snowdrift"),
                style,
                pos.x,
                pos.y,
                screen_w,
                screen_h,
                parent,
                None,
                Some(instance.into()),
                None,
            )?;
            if let Placement::Desktop(crate::desktop::Host {
                below: Some(icons), ..
            }) = placement
            {
                // Under the icons, over the wallpaper (Windows 11 24H2+).
                let _ = SetWindowPos(
                    hwnd,
                    Some(icons),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }

            let made = Self::attach(gpu, hwnd, (width, height), (screen_w, screen_h));
            if made.is_err() {
                let _ = DestroyWindow(hwnd);
            }
            made
        }
    }

    /// Gives the new window `hwnd`, `screen` px in size, a swap chain of
    /// `size` px, and shows it.
    unsafe fn attach(
        gpu: &Gpu,
        hwnd: HWND,
        (width, height): (u32, u32),
        (screen_w, screen_h): (i32, i32),
    ) -> Result<Self> {
        unsafe {
            // A layered window stays invisible until its attributes are set.
            SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;

            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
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
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let swap_chain: IDXGISwapChain2 = gpu
                .factory
                .CreateSwapChainForComposition(&gpu.device, &desc, None)?
                .cast()?;
            swap_chain.SetMaximumFrameLatency(1)?;
            let waitable = Waitable(swap_chain.GetFrameLatencyWaitableObject());

            let buffer: ID3D11Texture2D = swap_chain.GetBuffer(0)?;
            let mut target_view = None;
            gpu.device
                .CreateRenderTargetView(&buffer, None, Some(&mut target_view))?;

            let target = gpu.dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = gpu.dcomp.CreateVisual()?;
            visual.SetContent(&swap_chain)?;
            if width as i32 != screen_w || height as i32 != screen_h {
                let m = windows_numerics::Matrix3x2::scale(
                    screen_w as f32 / width as f32,
                    screen_h as f32 / height as f32,
                );
                visual.SetTransform2(&m)?;
                visual.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            }
            target.SetRoot(&visual)?;
            gpu.dcomp.Commit()?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            Ok(Self {
                hwnd,
                swap_chain,
                target_view: target_view.expect("no render target view"),
                waitable,
                _target: target,
                _visual: visual,
                width,
                height,
            })
        }
    }

    /// Takes one count of the frame-latency waitable without blocking. True
    /// when the swap chain can take a frame: the caller must then present.
    ///
    /// A swap chain that does not pace the frames still has to be waited on
    /// once per Present. Otherwise every finished frame adds to the waitable's
    /// count; when that swap chain becomes the pacer, its handle stays
    /// signalled, its monitor draws unpaced, and since the wait returns the
    /// first signalled handle, the other monitors never get a frame (a
    /// freeze, seen when the snow placement was switched).
    fn try_acquire(&self) -> bool {
        unsafe { WaitForSingleObject(self.waitable.0, 0) == WAIT_OBJECT_0 }
    }

    fn show(&self, visible: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

impl Overlay {
    /// `render_scale` < 1 draws into a smaller swap chain that DirectComposition
    /// stretches to the monitor: less pixel work, softer flakes.
    pub fn new(gpu: &Gpu, monitor: Monitor, with_timing: bool, render_scale: f32) -> Result<Self> {
        let mut r = monitor.rect;
        r.top += GAP_TOP;
        let surface = unsafe { Surface::new(gpu, r, Placement::Topmost, render_scale)? };
        let mut timing = Vec::new();
        if with_timing {
            for _ in 0..QUERY_RING {
                timing.push(Timing {
                    disjoint: query(gpu, D3D11_QUERY_TIMESTAMP_DISJOINT)?,
                    start: query(gpu, D3D11_QUERY_TIMESTAMP)?,
                    end: query(gpu, D3D11_QUERY_TIMESTAMP)?,
                    pending: false,
                });
            }
        }
        Ok(Self {
            monitor,
            hwnd: surface.hwnd,
            surface,
            pile_layer: None,
            render_scale,
            timing,
            timing_next: 0,
            visible: true,
            pile_buffer: gpu.create_pile_buffer()?,
            ledge_buffer: gpu.create_ledge_buffer()?,
            ledge_version: u64::MAX,
            occ_ids: Vec::new(),
            fall_buffer: gpu.create_fall_buffer()?,
            falls_shown: 0,
            overlay_drawn: true,
            rect: r,
        })
    }

    /// Gives the overlay a desktop layer `height` physical px tall (0: none),
    /// along the monitor's bottom edge (the whole monitor for its full height).
    /// It goes in the desktop between the wallpaper and the icons, or, where
    /// that cannot be done, the caller stacks it (stacking::keep_above_desktop).
    pub fn set_pile_layer(&mut self, gpu: &Gpu, height: i32) -> Result<()> {
        let m = self.monitor.rect;
        let height = height.min(m.bottom - m.top);
        if height <= 0 {
            self.pile_layer = None;
            return Ok(());
        }
        if self
            .pile_layer
            .as_ref()
            .is_some_and(|p| p.rect.bottom - p.rect.top == height && p.alive())
        {
            return Ok(());
        }
        let rect = RECT {
            top: m.bottom - height,
            ..m
        };
        self.pile_layer = None;
        let host = crate::desktop::wallpaper_host();
        let surface = match host {
            Some(h) => match unsafe { Surface::new(gpu, rect, Placement::Desktop(h), 1.0) } {
                Ok(s) => Some(s),
                Err(e) => {
                    crate::log(&format!("pile in the desktop failed ({e}), using a window"));
                    None
                }
            },
            None => {
                crate::log("no wallpaper window: the pile goes in a window above the desktop");
                None
            }
        };
        let in_desktop = surface.is_some();
        let surface = match surface {
            Some(s) => s,
            None => unsafe { Surface::new(gpu, rect, Placement::Ordinary, 1.0)? },
        };
        surface.show(self.visible);
        self.pile_layer = Some(PileLayer {
            surface,
            rect,
            stale: true,
            in_desktop,
            pacer: false,
        });
        Ok(())
    }

    /// Signalled when the pacing swap chain can take the next frame.
    pub fn waitable(&self) -> HANDLE {
        match &self.pile_layer {
            Some(p) if p.pacer => p.surface.waitable.0,
            _ => self.surface.waitable.0,
        }
    }

    /// The desktop layer paces the frames (`pacer`) or the overlay does.
    pub fn set_pacer(&mut self, layer: bool) {
        if let Some(p) = &mut self.pile_layer {
            p.pacer = layer;
        }
    }

    /// True when the desktop layer paces the frames.
    pub fn layer_paces(&self) -> bool {
        self.pile_layer.as_ref().is_some_and(|p| p.pacer)
    }

    pub fn set_visible(&mut self, visible: bool) {
        if visible != self.visible {
            self.visible = visible;
            self.surface.show(visible);
            if let Some(p) = &mut self.pile_layer {
                p.surface.show(visible);
                p.stale = true;
            }
        }
    }

    /// Draws and presents one frame. `sync_interval` 1 = every refresh,
    /// 2 = every other refresh, and so on.
    pub fn render(
        &mut self,
        gpu: &Gpu,
        constants: &SnowConstants,
        sync_interval: u32,
    ) -> Result<bool> {
        // Not the pacer: draw only when the swap chain has room (see
        // Surface::try_acquire), else drop this frame.
        let paced_by_layer = self.layer_paces();
        if paced_by_layer && !self.surface.try_acquire() {
            return Ok(false);
        }
        unsafe {
            let slot = self.timing_next;
            if let Some(t) = self.timing.get_mut(slot) {
                gpu.context.Begin(&t.disjoint);
                gpu.context.End(&t.start);
            }
            gpu.draw(
                &self.surface.target_view,
                self.surface.width,
                self.surface.height,
                constants,
                [&self.pile_buffer, &self.ledge_buffer, &self.fall_buffer],
                self.falls_shown > 0,
            )?;
            if let Some(t) = self.timing.get_mut(slot) {
                gpu.context.End(&t.end);
                gpu.context.End(&t.disjoint);
                t.pending = true;
                self.timing_next = (slot + 1) % QUERY_RING;
            }
            // The desktop layer paces: show this at the next refresh.
            let interval = if paced_by_layer { 0 } else { sync_interval };
            self.surface
                .swap_chain
                .Present(interval, DXGI_PRESENT(0))
                .ok()?;
        }
        Ok(true)
    }

    /// Draws and presents the desktop layer (constants for pass 1, see snow.hlsl).
    pub fn render_pile(
        &mut self,
        gpu: &Gpu,
        constants: &SnowConstants,
        sync_interval: u32,
    ) -> Result<()> {
        let Some(p) = &mut self.pile_layer else {
            return Ok(());
        };
        if p.pacer {
            unsafe {
                gpu.draw(
                    &p.surface.target_view,
                    p.surface.width,
                    p.surface.height,
                    constants,
                    [&self.pile_buffer, &self.ledge_buffer, &self.fall_buffer],
                    false,
                )?;
                p.surface
                    .swap_chain
                    .Present(sync_interval, DXGI_PRESENT(0))
                    .ok()?;
            }
            p.stale = false;
            return Ok(());
        }
        // The overlay paces the frames: draw only when this swap chain has
        // room, else the layer stays stale and the next frame tries again.
        if !p.surface.try_acquire() {
            return Ok(());
        }
        unsafe {
            gpu.draw(
                &p.surface.target_view,
                p.surface.width,
                p.surface.height,
                constants,
                [&self.pile_buffer, &self.ledge_buffer, &self.fall_buffer],
                false,
            )?;
            p.surface.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        p.stale = false;
        Ok(())
    }

    /// GPU times (µs) of draws whose timing queries have completed since the last call.
    pub fn collect_gpu_times(&mut self, gpu: &Gpu, out: &mut impl FnMut(f64)) {
        for t in &mut self.timing {
            if !t.pending {
                continue;
            }
            unsafe {
                let mut disjoint = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
                let mut start = 0u64;
                let mut end = 0u64;
                let ready = get_data(gpu, &t.disjoint, &mut disjoint)
                    && get_data(gpu, &t.start, &mut start)
                    && get_data(gpu, &t.end, &mut end);
                if !ready {
                    continue;
                }
                t.pending = false;
                if !disjoint.Disjoint.as_bool() && disjoint.Frequency > 0 && end >= start {
                    out((end - start) as f64 * 1e6 / disjoint.Frequency as f64);
                }
            }
        }
    }
}

/// Reads a query result without stalling. GetData returns S_FALSE while the
/// GPU is not done, which the `windows` crate's wrapper reports as success,
/// so the raw HRESULT is checked here.
unsafe fn get_data<T>(gpu: &Gpu, q: &ID3D11Query, out: &mut T) -> bool {
    unsafe {
        let hr = (Interface::vtable(&gpu.context).GetData)(
            Interface::as_raw(&gpu.context),
            Interface::as_raw(q),
            out as *mut T as *mut _,
            size_of::<T>() as u32,
            D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32,
        );
        hr == S_OK
    }
}

fn query(
    gpu: &Gpu,
    kind: windows::Win32::Graphics::Direct3D11::D3D11_QUERY,
) -> Result<ID3D11Query> {
    unsafe {
        let mut q = None;
        gpu.device.CreateQuery(
            &D3D11_QUERY_DESC {
                Query: kind,
                MiscFlags: 0,
            },
            Some(&mut q),
        )?;
        Ok(q.expect("no query"))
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
            lpszClassName: w!("SnowdriftOverlay"),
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
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
