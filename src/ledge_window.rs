//! The snow on one window, drawn in its own small window stacked right above
//! that window, like snowdrift-gnome's ledge actor stacked above its window
//! actor. Windows above it then hide it exactly, in the same composition as
//! everything else: no window shapes guessed from scans, no lag when another
//! window is dragged over it.
//!
//! Each is a click-through, never-activated popup with no redirection bitmap,
//! holding a small composition swap chain (window width × deepest snow). It
//! redraws only when its snow changes or eases in after a pile step.

use std::sync::Once;

use snowdrift::core::spans::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct3D11::{ID3D11Buffer, ID3D11RenderTargetView, ID3D11Texture2D};
use windows::Win32::Graphics::DirectComposition::{IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISwapChain1,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDPREV, GWL_EXSTYLE, GetWindow,
    GetWindowLongW, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, LWA_ALPHA,
    MA_NOACTIVATE, RegisterClassW, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetWindowPos, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Result, w};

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
    /// The ledge data version it last drew, and whether it was mid-blend.
    pub drawn: Option<(u64, bool)>,
}

impl LedgeWindow {
    pub fn new(gpu: &Gpu, rect: Rect) -> Result<Self> {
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
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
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
    /// `owner`. Cheap when nothing changed.
    pub fn place(&mut self, gpu: &Gpu, owner: HWND, rect: Rect) -> Result<()> {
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
            let prev = GetWindow(owner, GW_HWNDPREV).unwrap_or_default();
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
                    SWP_NOACTIVATE
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOMOVE
                        | windows::Win32::UI::WindowsAndMessaging::SWP_NOSIZE,
                );
            }
            // Right above the owner: below the window that is above it. When
            // that one is in the topmost band and the owner is not, the owner
            // is the top of its band: so is the snow.
            let (after, flags) = if above {
                (None, SWP_NOZORDER)
            } else if prev.is_invalid() {
                (
                    Some(if owner_topmost {
                        HWND_TOPMOST
                    } else {
                        HWND_TOP
                    }),
                    Default::default(),
                )
            } else if topmost(prev) && !owner_topmost {
                (Some(HWND_TOP), Default::default())
            } else {
                (Some(prev), Default::default())
            };
            SetWindowPos(
                self.hwnd,
                after,
                rect.x,
                rect.y,
                rect.width.max(1),
                rect.height.max(1),
                flags | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
            )?;
        }
        self.rect = rect;
        self.placed = true;
        Ok(())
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
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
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
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
