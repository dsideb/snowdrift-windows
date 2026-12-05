//! One monitor's snow window: topmost, click-through, never activated, drawn
//! by Direct3D 11 into a composition swap chain with premultiplied alpha.
//!
//! The window has no redirection bitmap (WS_EX_NOREDIRECTIONBITMAP); its only
//! content is a DirectComposition visual holding the swap chain, so DWM blends
//! the snow over the desktop on the GPU. WS_EX_LAYERED | WS_EX_TRANSPARENT
//! makes every mouse click go to the windows underneath.

use std::sync::Once;

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, S_OK, WPARAM};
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
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTTRANSPARENT, LWA_ALPHA, MA_NOACTIVATE,
    RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SetLayeredWindowAttributes, ShowWindow,
    WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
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
}

struct Timing {
    disjoint: ID3D11Query,
    start: ID3D11Query,
    end: ID3D11Query,
    pending: bool,
}

pub struct Overlay {
    pub monitor: Monitor,
    pub hwnd: HWND,
    /// The window's own rectangle: the monitor minus its top row (see GAP_TOP).
    pub rect: RECT,
    swap_chain: IDXGISwapChain2,
    target_view: ID3D11RenderTargetView,
    waitable: HANDLE,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    width: u32,
    height: u32,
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

impl Overlay {
    /// `render_scale` < 1 draws into a smaller swap chain that DirectComposition
    /// stretches to the monitor: less pixel work, softer flakes.
    pub fn new(gpu: &Gpu, monitor: Monitor, with_timing: bool, render_scale: f32) -> Result<Self> {
        unsafe {
            register_class();
            let mut r = monitor.rect;
            r.top += GAP_TOP;
            let screen_w = (r.right - r.left).max(1);
            let screen_h = (r.bottom - r.top).max(1);
            let width = ((screen_w as f32 * render_scale).ceil() as u32).max(1);
            let height = ((screen_h as f32 * render_scale).ceil() as u32).max(1);
            let instance = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE,
                w!("SnowdriftOverlay"),
                w!("Snowdrift"),
                WS_POPUP,
                r.left,
                r.top,
                screen_w,
                screen_h,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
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
            let waitable = swap_chain.GetFrameLatencyWaitableObject();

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

            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);

            Ok(Self {
                monitor,
                hwnd,
                swap_chain,
                target_view: target_view.expect("no render target view"),
                waitable,
                _target: target,
                _visual: visual,
                width,
                height,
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
                rect: r,
            })
        }
    }

    /// Signalled when the swap chain can take the next frame.
    pub fn waitable(&self) -> HANDLE {
        self.waitable
    }

    pub fn set_visible(&mut self, visible: bool) {
        if visible != self.visible {
            self.visible = visible;
            unsafe {
                let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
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
    ) -> Result<()> {
        unsafe {
            let slot = self.timing_next;
            if let Some(t) = self.timing.get_mut(slot) {
                gpu.context.Begin(&t.disjoint);
                gpu.context.End(&t.start);
            }
            gpu.draw(
                &self.target_view,
                self.width,
                self.height,
                constants,
                [&self.pile_buffer, &self.ledge_buffer, &self.fall_buffer],
            )?;
            if let Some(t) = self.timing.get_mut(slot) {
                gpu.context.End(&t.end);
                gpu.context.End(&t.disjoint);
                t.pending = true;
                self.timing_next = (slot + 1) % QUERY_RING;
            }
            self.swap_chain.Present(sync_interval, DXGI_PRESENT(0)).ok()
        }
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

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = windows::Win32::Foundation::CloseHandle(self.waitable);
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
