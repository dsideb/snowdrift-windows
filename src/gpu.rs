//! Direct3D 11 device, the snow shaders and their constant buffer, shared by
//! every monitor's overlay. One DirectComposition device ties the overlays'
//! swap chains to their windows.

use std::ffi::c_void;

use snowdrift::core::snowfield::{
    CELL_PERIOD, Quality, RADIUS, TIME_PERIOD, Uniforms, WOBBLE, WOBBLE_TURNS_MAX, WOBBLE_TURNS_MIN,
};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BUFFER_DESC, D3D11_CPU_ACCESS_WRITE,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE,
    D3D11_SDK_VERSION, D3D11_USAGE_DYNAMIC, D3D11_VIEWPORT, D3D11CreateDevice, ID3D11Buffer,
    ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RenderTargetView,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIFactory2};
use windows::core::{Interface, PCSTR, Result, s};

const SHADER_SOURCE: &str = include_str!("shaders/snow.hlsl");

/// Constant buffer layout, matching `cbuffer Snow` in snow.hlsl (16-byte rows).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SnowConstants {
    pub cell: [f32; 4],
    pub prob: [f32; 4],
    pub alpha: [f32; 4],
    pub off_x: [f32; 4],
    pub off_y: [f32; 4],
    pub color: [f32; 3],
    pub time: f32,
    pub origin: [f32; 2],
    pub scale: f32,
    pub _pad: f32,
}

impl SnowConstants {
    pub fn new(u: &Uniforms, color: [f32; 3], origin: [f32; 2], scale: f32) -> Self {
        Self {
            cell: u.cell,
            prob: u.prob,
            alpha: u.alpha,
            off_x: u.off_x,
            off_y: u.off_y,
            color,
            time: u.time,
            origin,
            scale,
            _pad: 0.0,
        }
    }
}

const _: () = assert!(size_of::<SnowConstants>() == 7 * 16);

pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub factory: IDXGIFactory2,
    pub dcomp: IDCompositionDevice,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    constants: ID3D11Buffer,
}

impl Gpu {
    pub fn new(quality: Quality) -> Result<Self> {
        unsafe {
            let levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.expect("D3D11CreateDevice returned no device");
            let context = context.expect("D3D11CreateDevice returned no context");

            let dxgi_device: IDXGIDevice = device.cast()?;
            let adapter = dxgi_device.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;

            let source = shader_source(quality);
            let vs_blob = compile(&source, s!("vs_main"), s!("vs_4_0"))?;
            let ps_blob = compile(&source, s!("ps_main"), s!("ps_4_0"))?;
            let mut vs = None;
            device.CreateVertexShader(blob_bytes(&vs_blob), None, Some(&mut vs))?;
            let mut ps = None;
            device.CreatePixelShader(blob_bytes(&ps_blob), None, Some(&mut ps))?;

            let desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<SnowConstants>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut constants = None;
            device.CreateBuffer(&desc, None, Some(&mut constants))?;

            Ok(Self {
                device,
                context,
                factory,
                dcomp,
                vs: vs.expect("no vertex shader"),
                ps: ps.expect("no pixel shader"),
                constants: constants.expect("no constant buffer"),
            })
        }
    }

    /// Recompiles the pixel shader for another quality.
    pub fn set_quality(&mut self, quality: Quality) -> Result<()> {
        unsafe {
            let blob = compile(&shader_source(quality), s!("ps_main"), s!("ps_4_0"))?;
            let mut ps = None;
            self.device
                .CreatePixelShader(blob_bytes(&blob), None, Some(&mut ps))?;
            self.ps = ps.expect("no pixel shader");
        }
        Ok(())
    }

    /// Draws the snow into `target` (width × height physical px).
    pub fn draw(
        &self,
        target: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        constants: &SnowConstants,
    ) -> Result<()> {
        unsafe {
            let ctx = &self.context;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(
                &self.constants,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped),
            )?;
            std::ptr::copy_nonoverlapping(
                constants as *const SnowConstants as *const u8,
                mapped.pData as *mut u8,
                size_of::<SnowConstants>(),
            );
            ctx.Unmap(&self.constants, 0);

            ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            // The shader writes every pixel (premultiplied, transparent where
            // there is no flake), so no clear and no blending are needed.
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}

fn shader_source(quality: Quality) -> String {
    let reach = match quality {
        Quality::Smooth => 1,
        Quality::Fast => 0,
    };
    format!(
        "#define XS_CELL_PERIOD {CELL_PERIOD:.1}\n\
         #define XS_TIME_PERIOD {TIME_PERIOD:.1}\n\
         #define XS_RADIUS {RADIUS}\n\
         #define XS_WOBBLE {WOBBLE}\n\
         #define XS_WOBBLE_TURNS_MIN {WOBBLE_TURNS_MIN:.1}\n\
         #define XS_WOBBLE_TURNS_MAX {WOBBLE_TURNS_MAX:.1}\n\
         #define XS_REACH {reach}\n\
         #line 1 \"snow.hlsl\"\n{SHADER_SOURCE}"
    )
}

fn compile(source: &str, entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    unsafe {
        let mut code = None;
        let mut errors = None;
        let result = D3DCompile(
            source.as_ptr() as *const c_void,
            source.len(),
            s!("snow.hlsl"),
            None,
            None,
            entry,
            target,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Some(errors) = &errors {
            let text = String::from_utf8_lossy(blob_bytes(errors));
            crate::log(&format!(
                "shader compiler: {}",
                text.trim_end_matches('\0').trim()
            ));
        }
        result?;
        Ok(code.expect("D3DCompile returned no code"))
    }
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
    }
}
