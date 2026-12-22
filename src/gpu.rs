//! Direct3D 11 device, the snow shaders and their constant buffer, shared by
//! every monitor's overlay. One DirectComposition device ties the overlays'
//! swap chains to their windows.

use std::ffi::c_void;

use snowdrift::core::falls::{FALL_GRAVITY, FALL_ROWS, FALL_SECONDS, MAX_FALLS, PUSH_TAU};
use snowdrift::core::heightmap::{LEDGE_SAMPLES, PILE_SAMPLES, PILE_STEP_SECONDS};
use snowdrift::core::layers::Split;
use snowdrift::core::particles::{self, ParticleUniforms};
use snowdrift::core::snowfield::{FALL_BAND, TIME_PERIOD, Uniforms};
use snowdrift::core::spindrift::{DRIFT_CELL, DRIFT_PERIOD, HAZE, STREAMS};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
    D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BIND_UNORDERED_ACCESS, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BUFFER_DESC, D3D11_BUFFER_UAV, D3D11_BUFFER_UAV_FLAG_APPEND,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_CPU_ACCESS_WRITE, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CULL_BACK, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_WRITE_DISCARD,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_RESOURCE_MISC_DRAWINDIRECT_ARGS,
    D3D11_RESOURCE_MISC_GENERATE_MIPS, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC,
    D3D11_UAV_DIMENSION_BUFFER, D3D11_UNORDERED_ACCESS_VIEW_DESC,
    D3D11_UNORDERED_ACCESS_VIEW_DESC_0, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
    D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT, D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer,
    ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11UnorderedAccessView, ID3D11VertexShader,
};
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIFactory2};
use windows::core::{Interface, PCSTR, Result, s};

const SHADER_SOURCE: &str = include_str!("shaders/snow.hlsl");
const LEDGE_SOURCE: &str = include_str!("shaders/ledge.hlsl");

/// Snow on a window overhangs its left and right ends by up to this, logical px.
pub const SIDE_OVERHANG: f32 = 4.0;
/// ... and hangs over its top edge by up to this, logical px.
pub const LIP: f32 = 4.0;

/// Texture taps along a sharp flake's streak, at most (more cost a lot on
/// weak GPUs and looked the same).
const MAX_TAPS: u32 = 8;

/// Constant buffer layout, matching `cbuffer Snow` in snow.hlsl (16-byte rows).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SnowConstants {
    pub color: [f32; 3],
    pub time: f32,
    pub origin: [f32; 2],
    pub scale: f32,
    /// 0: the overlay (flakes, falls); 1: the pile layer (pile, spindrift).
    pub pass: f32,
    /// Ground (logical px above the bottom edge), pile top + 1 px (0 = none),
    /// blend start (shader time, < 0 = none), unused.
    pub pile_geom: [f32; 4],
    /// Monitor size, logical px.
    pub res: [f32; 2],
    /// The draw's viewport, logical px (set by Gpu::draw).
    pub view: [f32; 2],
    /// Spindrift: strength, slow and fast offsets, height gain (see core::spindrift).
    pub drift: [f32; 4],
    pub stream: [f32; 4],
    pub haze: [f32; 4],
    pub haze_size: f32,
    pub _pad3: [f32; 3],
    /// Depths of the falling snow this pass draws (core::layers::Split).
    pub split: [f32; 4],
    /// Santa's rectangle in this window, logical px: x, y, width, height (0: none).
    pub santa_rect: [f32; 4],
    /// Santa's sprite frame, frames in the sheet, mirrored (0/1), texture LOD.
    pub santa_frame: [f32; 4],
}

impl SnowConstants {
    pub fn new(u: &Uniforms, color: [f32; 3], origin: [f32; 2], scale: f32) -> Self {
        Self {
            color,
            time: u.time,
            origin,
            scale,
            pass: 0.0,
            pile_geom: [0.0, 0.0, -1.0, 0.0],
            res: [1.0, 1.0],
            view: [1.0, 1.0],
            drift: [0.0, 0.0, 0.0, 1.0],
            stream: STREAMS.uniform(),
            haze: HAZE.uniform(),
            haze_size: 0.0,
            _pad3: [0.0; 3],
            split: Split::NONE.uniform(),
            santa_rect: [0.0; 4],
            santa_frame: [0.0, 1.0, 0.0, 0.0],
        }
    }
}

const _: () = assert!(size_of::<SnowConstants>() == 11 * 16);

/// `cbuffer Pile` in snow.hlsl: the heights the shader blends to, then from.
#[repr(C)]
pub struct PileConstants {
    pub target: [f32; PILE_SAMPLES],
    pub prev: [f32; PILE_SAMPLES],
}

const _: () = assert!(PILE_SAMPLES.is_multiple_of(4) && size_of::<PileConstants>() <= 65536);

/// Windows above the ledges that can hide them, per monitor.
pub const MAX_OCCLUDERS: usize = 32;
const LEDGE_VECS: usize = LEDGE_SAMPLES / 4;

/// `cbuffer Ledges` in snow.hlsl: the windows on one monitor that can hide
/// the falling snow, in the overlay's logical px. (The snow lying on windows
/// is drawn in its own windows: ledge_window.rs.)
#[repr(C)]
pub struct LedgeConstants {
    /// Window rectangles, top first: x, y, width, height.
    pub occ: [[f32; 4]; MAX_OCCLUDERS],
    /// Unused, occluders, unused, unused.
    pub count: [f32; 4],
}

impl LedgeConstants {
    pub fn empty() -> Box<Self> {
        Box::new(Self {
            occ: [[0.0; 4]; MAX_OCCLUDERS],
            count: [0.0; 4],
        })
    }
}

/// `cbuffer Falls` in snow.hlsl: snow crumbling off windows on one monitor
/// (core/falls.rs), uploaded every frame while any falls. Positions in the
/// overlay's logical px.
#[repr(C)]
pub struct FallConstants {
    /// Strip's left end, the window's old top edge, strip width, tallest height + 1 px.
    pub geom: [[f32; 4]; MAX_FALLS],
    /// Seconds since it let go, wind px/s, the window's push x and y px/s (y down).
    pub motion: [[f32; 4]; MAX_FALLS],
    /// Hold, random seed, windows above it in the ledges' occluders, fall zone px.
    pub info: [[f32; 4]; MAX_FALLS],
    /// Where its clumps can be, relative to (left end, edge): left, top, right, bottom.
    pub bounds: [[f32; 4]; MAX_FALLS],
    pub heights: [[f32; 4]; MAX_FALLS * LEDGE_VECS],
    /// Falls, unused x3.
    pub count: [f32; 4],
}

const _: () = assert!(size_of::<FallConstants>() <= 65536);

impl FallConstants {
    pub fn empty() -> Box<Self> {
        Box::new(Self {
            geom: [[0.0; 4]; MAX_FALLS],
            motion: [[0.0; 4]; MAX_FALLS],
            info: [[0.0; 4]; MAX_FALLS],
            bounds: [[0.0; 4]; MAX_FALLS],
            heights: [[0.0; 4]; MAX_FALLS * LEDGE_VECS],
            count: [0.0; 4],
        })
    }

    /// Fall `k`'s heights, `LEDGE_SAMPLES` of them.
    pub fn set_heights(&mut self, k: usize, heights: &[f32]) {
        for (i, h) in heights.iter().take(LEDGE_SAMPLES).enumerate() {
            self.heights[k * LEDGE_VECS + i / 4][i % 4] = *h;
        }
    }
}

/// `cbuffer Ledge` in ledge.hlsl: the snow on one window, in its own window.
#[repr(C)]
pub struct LedgeWindowConstants {
    /// Strip width, strip height (logical px), physical px per logical px, tallest + 1 px.
    pub geom: [f32; 4],
    /// x: 0..1 from `prev` to `heights`.
    pub blend: [f32; 4],
    /// Room left and right of the window, below its top edge (logical px), time (s), seed.
    pub pad: [f32; 4],
    pub heights: [[f32; 4]; LEDGE_VECS],
    pub prev: [[f32; 4]; LEDGE_VECS],
}

impl LedgeWindowConstants {
    pub fn new(geom: [f32; 4], blend: f32, pad: [f32; 4], target: &[f32], prev: &[f32]) -> Self {
        let mut c = Self {
            geom,
            blend: [blend, 0.0, 0.0, 0.0],
            pad,
            heights: [[0.0; 4]; LEDGE_VECS],
            prev: [[0.0; 4]; LEDGE_VECS],
        };
        for (i, v) in target.iter().take(LEDGE_SAMPLES).enumerate() {
            c.heights[i / 4][i % 4] = *v;
        }
        for (i, v) in prev.iter().take(LEDGE_SAMPLES).enumerate() {
            c.prev[i / 4][i % 4] = *v;
        }
        c
    }
}

pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub factory: IDXGIFactory2,
    pub dcomp: IDCompositionDevice,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    constants: ID3D11Buffer,
    ledge_ps: ID3D11PixelShader,
    /// Realistic style: one quad per flake (vs_particle / ps_particle in
    /// snow.hlsl), its constant buffer and blend state, and the flakes to draw.
    particle_vs: ID3D11VertexShader,
    particle_ps: ID3D11PixelShader,
    particle_buffer: ID3D11Buffer,
    blend: ID3D11BlendState,
    particle_count: u32,
    /// Feature level 11 and up: the flakes placed once per draw (see FlakePass).
    flake_pass: Option<FlakePass>,
    /// Scissor on: ps_main draws only where the pile, spindrift or Santa can be.
    scissor: ID3D11RasterizerState,
    /// `--faint-cut X`: Realistic's faint-flake cut in place of the Far
    /// distance setting's.
    pub faint_cut: Option<f32>,
    /// Outlines of big, sharp flakes (core::flake_shapes), with mips.
    shapes: Option<ID3D11ShaderResourceView>,
    /// Santa's sprite sheet (premultiplied BGRA, with mipmaps), and its sampler.
    santa: Option<ID3D11ShaderResourceView>,
    sampler: ID3D11SamplerState,
}

impl Gpu {
    pub fn new(faint_cut: Option<f32>) -> Result<Self> {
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

            let source = shader_source();
            let vs_blob = compile(&source, s!("vs_main"), s!("vs_4_0"))?;
            let ps_blob = compile(&source, s!("ps_main"), s!("ps_4_0"))?;
            let mut vs = None;
            device.CreateVertexShader(blob_bytes(&vs_blob), None, Some(&mut vs))?;
            let mut ps = None;
            device.CreatePixelShader(blob_bytes(&ps_blob), None, Some(&mut ps))?;
            let pvs_blob = compile(&source, s!("vs_particle"), s!("vs_4_0"))?;
            let pps_blob = compile(&source, s!("ps_particle"), s!("ps_4_0"))?;
            let mut particle_vs = None;
            device.CreateVertexShader(blob_bytes(&pvs_blob), None, Some(&mut particle_vs))?;
            let mut particle_ps = None;
            device.CreatePixelShader(blob_bytes(&pps_blob), None, Some(&mut particle_ps))?;
            let flake_pass = if device.GetFeatureLevel().0 >= D3D_FEATURE_LEVEL_11_0.0 {
                match FlakePass::new(&device, &source) {
                    Ok(p) => Some(p),
                    Err(e) => {
                        crate::log(&format!("flakes placed per vertex (no compute pass): {e}"));
                        None
                    }
                }
            } else {
                None
            };
            let mut scissor = None;
            device.CreateRasterizerState(
                &D3D11_RASTERIZER_DESC {
                    FillMode: D3D11_FILL_SOLID,
                    CullMode: D3D11_CULL_BACK,
                    DepthClipEnable: true.into(),
                    ScissorEnable: true.into(),
                    ..Default::default()
                },
                Some(&mut scissor),
            )?;
            let mut particle_buffer = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of::<ParticleUniforms>() as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut particle_buffer),
            )?;
            // Premultiplied "over": the flakes on what ps_main drew.
            let mut blend_desc = D3D11_BLEND_DESC::default();
            blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device.CreateBlendState(&blend_desc, Some(&mut blend))?;

            let ledge_blob = compile(&ledge_source(), s!("ps_main"), s!("ps_4_0"))?;
            let mut ledge_ps = None;
            device.CreatePixelShader(blob_bytes(&ledge_blob), None, Some(&mut ledge_ps))?;

            let desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<SnowConstants>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut constants = None;
            device.CreateBuffer(&desc, None, Some(&mut constants))?;

            let santa = match santa_texture(&device, &context) {
                Ok(v) => v,
                Err(e) => {
                    crate::log(&format!("Santa's sprite: {e}"));
                    None
                }
            };
            let shapes = match shapes_texture(&device) {
                Ok(v) => Some(v),
                Err(e) => {
                    crate::log(&format!("flake shapes: {e}"));
                    None
                }
            };
            let mut sampler = None;
            device.CreateSamplerState(
                &D3D11_SAMPLER_DESC {
                    Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                    AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                    AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                    MaxLOD: f32::MAX,
                    ..Default::default()
                },
                Some(&mut sampler),
            )?;

            Ok(Self {
                device,
                context,
                factory,
                dcomp,
                vs: vs.expect("no vertex shader"),
                ps: ps.expect("no pixel shader"),
                constants: constants.expect("no constant buffer"),
                ledge_ps: ledge_ps.expect("no ledge pixel shader"),
                particle_vs: particle_vs.expect("no particle vertex shader"),
                particle_ps: particle_ps.expect("no particle pixel shader"),
                particle_buffer: particle_buffer.expect("no particle buffer"),
                blend: blend.expect("no blend state"),
                particle_count: 0,
                flake_pass,
                scissor: scissor.expect("no rasterizer state"),
                faint_cut,
                shapes,
                santa,
                sampler: sampler.expect("no sampler"),
            })
        }
    }

    /// The device is gone: a driver update, reset or crash, or the graphics
    /// card was removed. Everything made with it has to be made again.
    pub fn lost(&self) -> bool {
        unsafe { self.device.GetDeviceRemovedReason().is_err() }
    }

    /// Lost, or the graphics cards or drivers changed since it was made (it
    /// may be on Windows' slow stand-in driver from the middle of an update).
    pub fn out_of_date(&self) -> bool {
        self.lost() || !unsafe { self.factory.IsCurrent() }.as_bool()
    }

    /// Santa's sprite loaded: he can fly.
    pub fn has_santa(&self) -> bool {
        self.santa.is_some()
    }

    /// A constant buffer for one monitor's pile heights (zero: no snow).
    pub fn create_pile_buffer(&self) -> Result<ID3D11Buffer> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<PileConstants>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let zeros = vec![0u8; size_of::<PileConstants>()];
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: zeros.as_ptr() as *const c_void,
            ..Default::default()
        };
        let mut buffer = None;
        unsafe {
            self.device
                .CreateBuffer(&desc, Some(&init), Some(&mut buffer))?;
        }
        Ok(buffer.expect("no pile buffer"))
    }

    /// A constant buffer for one monitor's window-top snow.
    pub fn create_ledge_buffer(&self) -> Result<ID3D11Buffer> {
        let data = LedgeConstants::empty();
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<LedgeConstants>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: &*data as *const LedgeConstants as *const c_void,
            ..Default::default()
        };
        let mut buffer = None;
        unsafe {
            self.device
                .CreateBuffer(&desc, Some(&init), Some(&mut buffer))?;
        }
        Ok(buffer.expect("no ledge buffer"))
    }

    /// A constant buffer for one monitor's falling snow.
    pub fn create_fall_buffer(&self) -> Result<ID3D11Buffer> {
        let data = FallConstants::empty();
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<FallConstants>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: &*data as *const FallConstants as *const c_void,
            ..Default::default()
        };
        let mut buffer = None;
        unsafe {
            self.device
                .CreateBuffer(&desc, Some(&init), Some(&mut buffer))?;
        }
        Ok(buffer.expect("no fall buffer"))
    }

    pub fn upload_falls(&self, buffer: &ID3D11Buffer, data: &FallConstants) {
        unsafe {
            self.context.UpdateSubresource(
                buffer,
                0,
                None,
                data as *const FallConstants as *const c_void,
                0,
                0,
            );
        }
    }

    pub fn upload_ledges(&self, buffer: &ID3D11Buffer, data: &LedgeConstants) {
        unsafe {
            self.context.UpdateSubresource(
                buffer,
                0,
                None,
                data as *const LedgeConstants as *const c_void,
                0,
                0,
            );
        }
    }

    /// Replaces a pile buffer's heights (only when the pile changed: a few
    /// times a minute at most).
    pub fn upload_pile(&self, buffer: &ID3D11Buffer, target: &[f32], prev: &[f32]) {
        let mut data = PileConstants {
            target: [0.0; PILE_SAMPLES],
            prev: [0.0; PILE_SAMPLES],
        };
        let n = PILE_SAMPLES.min(target.len()).min(prev.len());
        data.target[..n].copy_from_slice(&target[..n]);
        data.prev[..n].copy_from_slice(&prev[..n]);
        unsafe {
            self.context.UpdateSubresource(
                buffer,
                0,
                None,
                &data as *const PileConstants as *const c_void,
                0,
                0,
            );
        }
    }

    /// The Realistic flakes for the next draws (once a frame; none: count 0).
    pub fn upload_particles(&mut self, data: &ParticleUniforms, count: u32) -> Result<()> {
        self.particle_count = count;
        if count == 0 {
            return Ok(());
        }
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(
                &self.particle_buffer,
                0,
                D3D11_MAP_WRITE_DISCARD,
                0,
                Some(&mut mapped),
            )?;
            std::ptr::copy_nonoverlapping(
                data as *const ParticleUniforms as *const u8,
                mapped.pData as *mut u8,
                size_of::<ParticleUniforms>(),
            );
            // The compute pass's thread count is rounded up to whole groups.
            let motion = &mut (*(mapped.pData as *mut ParticleUniforms)).motion;
            motion[2] = count as f32;
            if let Some(cut) = self.faint_cut {
                motion[3] = cut;
            }
            self.context.Unmap(&self.particle_buffer, 0);
        }
        Ok(())
    }

    /// Draws the snow and the pile into `target` (width × height render px).
    /// `falling` is true while snow crumbles off windows (overlay pass).
    pub fn draw(
        &self,
        target: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        constants: &SnowConstants,
        // cbuffers Pile, Ledges and Falls.
        [pile, ledges, falls]: [&ID3D11Buffer; 3],
        falling: bool,
    ) -> Result<()> {
        let mut constants = *constants;
        constants.view = [
            width as f32 / constants.scale,
            height as f32 / constants.scale,
        ];
        let s = constants.split;
        let particles = self.particle_count > 0 && (s[0] < s[1] || s[2] < s[3]);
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
                &constants as *const SnowConstants as *const u8,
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
            ctx.PSSetConstantBuffers(
                0,
                Some(&[
                    Some(self.constants.clone()),
                    Some(pile.clone()),
                    Some(ledges.clone()),
                    Some(falls.clone()),
                    Some(self.particle_buffer.clone()),
                ]),
            );
            ctx.PSSetShaderResources(0, Some(&[self.santa.clone(), self.shapes.clone()]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            // Cleared, then ps_main (no blending) only where it can draw
            // something: the pile and spindrift strip and Santa in the
            // desktop layer, the whole window while snow crumbles in the
            // overlay. A clear costs far less than shading every pixel.
            ctx.ClearRenderTargetView(target, &[0.0; 4]);
            let regions = main_regions(&constants, width, height, falling);
            if !regions.is_empty() {
                ctx.RSSetState(&self.scissor);
                for r in &regions {
                    ctx.RSSetScissorRects(Some(&[*r]));
                    ctx.Draw(3, 0);
                }
                ctx.RSSetState(None);
            }
            if particles {
                // Realistic: the flakes over it, one quad each.
                ctx.VSSetShader(&self.particle_vs, None);
                ctx.VSSetConstantBuffers(
                    0,
                    Some(&[
                        Some(self.constants.clone()),
                        None,
                        None,
                        None,
                        Some(self.particle_buffer.clone()),
                    ]),
                );
                ctx.PSSetShader(&self.particle_ps, None);
                ctx.OMSetBlendState(&self.blend, None, 0xffff_ffff);
                if let Some(fp) = &self.flake_pass {
                    fp.draw(
                        ctx,
                        [&self.constants, &self.particle_buffer],
                        self.particle_count,
                    );
                } else {
                    ctx.DrawInstanced(6, self.particle_count, 0, 0);
                }
                ctx.OMSetBlendState(None, None, 0xffff_ffff);
            }
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}

/// Where ps_main can draw anything (render px): in the desktop layer the
/// strip of the pile and its spindrift, and Santa; in the overlay the whole
/// window while snow crumbles off windows. Elsewhere the clear is enough.
fn main_regions(c: &SnowConstants, width: u32, height: u32, falling: bool) -> Vec<RECT> {
    let (w, h) = (width as i32, height as i32);
    let rect = |left: f32, top: f32, right: f32, bottom: f32| {
        let r = RECT {
            left: ((left * c.scale).floor() as i32 - 1).clamp(0, w),
            top: ((top * c.scale).floor() as i32 - 1).clamp(0, h),
            right: ((right * c.scale).ceil() as i32 + 1).clamp(0, w),
            bottom: ((bottom * c.scale).ceil() as i32 + 1).clamp(0, h),
        };
        (r.left < r.right && r.top < r.bottom).then_some(r)
    };
    let mut out = Vec::new();
    if c.pass <= 0.5 {
        if falling {
            out.push(RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            });
        }
        return out;
    }
    // As ps_main: the pile's tallest sample, plus the spindrift's height.
    if c.pile_geom[1] > 0.0 {
        let mut top = c.pile_geom[1];
        if c.drift[0] != 0.0 {
            let s = c.drift[0].abs();
            let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
            let streams = lerp(c.stream[1], c.stream[2], s);
            let haze = lerp(c.haze[1], c.haze[2], c.haze_size);
            top += streams.max(haze) * c.drift[3];
        }
        let ground = c.res[1] - c.pile_geom[0];
        out.extend(rect(0.0, ground - top, c.res[0], ground));
    }
    let s = c.santa_rect;
    if s[2] > 0.0 {
        out.extend(rect(s[0], s[1], s[0] + s[2], s[1] + s[3]));
    }
    out
}

/// Bytes of one placed flake (`struct XsFlake` in snow.hlsl: five float4).
const FLAKE_BYTES: u32 = 5 * 16;

/// Feature level 11 and up: cs_flakes places every flake once per draw and
/// appends the ones on the window to a buffer; vs_flake then draws only those,
/// 4 vertices each, the count coming from the buffer (DrawInstancedIndirect).
/// Without it, vs_particle places each flake again for each of its 6
/// vertices, for every flake of the whole desktop on every monitor.
struct FlakePass {
    cs: ID3D11ComputeShader,
    vs: ID3D11VertexShader,
    uav: ID3D11UnorderedAccessView,
    srv: ID3D11ShaderResourceView,
    /// Vertices per instance (4), instances (from the append count), 0, 0.
    args: ID3D11Buffer,
}

impl FlakePass {
    fn new(device: &ID3D11Device, source: &str) -> Result<Self> {
        let source = format!("#define XS_SM5 1\n{source}");
        let cs_blob = compile(&source, s!("cs_flakes"), s!("cs_5_0"))?;
        let vs_blob = compile(&source, s!("vs_flake"), s!("vs_5_0"))?;
        let max = particles::MAX_FLAKES as u32;
        unsafe {
            let mut cs = None;
            device.CreateComputeShader(blob_bytes(&cs_blob), None, Some(&mut cs))?;
            let mut vs = None;
            device.CreateVertexShader(blob_bytes(&vs_blob), None, Some(&mut vs))?;
            let mut placed = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: FLAKE_BYTES * max,
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0)
                        as u32,
                    MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
                    StructureByteStride: FLAKE_BYTES,
                    ..Default::default()
                },
                None,
                Some(&mut placed),
            )?;
            let placed = placed.expect("no flake buffer");
            let mut uav = None;
            device.CreateUnorderedAccessView(
                &placed,
                Some(&D3D11_UNORDERED_ACCESS_VIEW_DESC {
                    Format: DXGI_FORMAT_UNKNOWN,
                    ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                    Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                        Buffer: D3D11_BUFFER_UAV {
                            FirstElement: 0,
                            NumElements: max,
                            Flags: D3D11_BUFFER_UAV_FLAG_APPEND.0 as u32,
                        },
                    },
                }),
                Some(&mut uav),
            )?;
            let mut srv = None;
            device.CreateShaderResourceView(&placed, None, Some(&mut srv))?;
            let init: [u32; 4] = [4, 0, 0, 0];
            let mut args = None;
            device.CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: size_of_val(&init) as u32,
                    Usage: D3D11_USAGE_DEFAULT,
                    MiscFlags: D3D11_RESOURCE_MISC_DRAWINDIRECT_ARGS.0 as u32,
                    ..Default::default()
                },
                Some(&D3D11_SUBRESOURCE_DATA {
                    pSysMem: init.as_ptr() as *const c_void,
                    ..Default::default()
                }),
                Some(&mut args),
            )?;
            Ok(Self {
                cs: cs.expect("no compute shader"),
                vs: vs.expect("no flake vertex shader"),
                uav: uav.expect("no flake UAV"),
                srv: srv.expect("no flake view"),
                args: args.expect("no draw arguments"),
            })
        }
    }

    /// Places `count` flakes and draws the ones on the window (render target,
    /// pixel shader and blend state already set).
    unsafe fn draw(
        &self,
        ctx: &ID3D11DeviceContext,
        [snow, flakes]: [&ID3D11Buffer; 2],
        count: u32,
    ) {
        unsafe {
            ctx.CSSetShader(&self.cs, None);
            ctx.CSSetConstantBuffers(
                0,
                Some(&[Some(snow.clone()), None, None, None, Some(flakes.clone())]),
            );
            let uav = Some(self.uav.clone());
            let zero = 0u32;
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&uav), Some(&zero));
            ctx.Dispatch(count.div_ceil(64), 1, 1);
            ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            ctx.CopyStructureCount(&self.args, 4, &self.uav);

            ctx.VSSetShader(&self.vs, None);
            ctx.VSSetShaderResources(2, Some(&[Some(self.srv.clone())]));
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.DrawInstancedIndirect(&self.args, 0);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShaderResources(2, Some(&[None]));
        }
    }
}

impl Gpu {
    /// A constant buffer for one window's snow (ledge_window.rs).
    pub fn create_ledge_window_buffer(&self) -> Result<ID3D11Buffer> {
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<LedgeWindowConstants>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut buffer = None;
        unsafe {
            self.device.CreateBuffer(&desc, None, Some(&mut buffer))?;
        }
        Ok(buffer.expect("no ledge window buffer"))
    }

    /// Draws one window's snow into `target` (width × height px).
    pub fn draw_ledge(
        &self,
        target: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        buffer: &ID3D11Buffer,
        constants: &LedgeWindowConstants,
    ) -> Result<()> {
        unsafe {
            let ctx = &self.context;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))?;
            std::ptr::copy_nonoverlapping(
                constants as *const LedgeWindowConstants as *const u8,
                mapped.pData as *mut u8,
                size_of::<LedgeWindowConstants>(),
            );
            ctx.Unmap(buffer, 0);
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
            ctx.PSSetShader(&self.ledge_ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(buffer.clone())]));
            ctx.Draw(3, 0);
            ctx.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}

/// The flake outlines as a texture array: one slice per tile, full mips.
fn shapes_texture(device: &ID3D11Device) -> Result<ID3D11ShaderResourceView> {
    use snowdrift::core::flake_shapes::{self, COUNT, TILE};
    let shapes = flake_shapes::generate(flake_shapes::SEED);
    let levels = shapes.levels.len();
    let mut init = Vec::with_capacity(COUNT * levels);
    for tile in 0..COUNT {
        for (m, level) in shapes.levels.iter().enumerate() {
            let side = TILE >> m;
            init.push(D3D11_SUBRESOURCE_DATA {
                pSysMem: level[tile * side * side..].as_ptr() as *const c_void,
                SysMemPitch: side as u32,
                SysMemSlicePitch: (side * side) as u32,
            });
        }
    }
    unsafe {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: TILE as u32,
            Height: TILE as u32,
            MipLevels: levels as u32,
            ArraySize: COUNT as u32,
            Format: DXGI_FORMAT_R8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&desc, Some(init.as_ptr()), Some(&mut texture))?;
        let mut view = None;
        device.CreateShaderResourceView(&texture.expect("no texture"), None, Some(&mut view))?;
        Ok(view.expect("no view"))
    }
}

/// Santa's sprite sheet as a mipmapped texture (the mips keep him smooth
/// when drawn smaller than the sheet's 2× frames).
fn santa_texture(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
) -> Result<Option<ID3D11ShaderResourceView>> {
    let Some((width, height, pixels)) = snowdrift::core::santa::sheet_bgra_premultiplied() else {
        crate::log("Santa's sprite sheet could not be decoded: no Santa");
        return Ok(None);
    };
    unsafe {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 0,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
            ..Default::default()
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        device.CreateTexture2D(&desc, None, Some(&mut texture))?;
        let texture = texture.expect("no texture");
        context.UpdateSubresource(
            &texture,
            0,
            None,
            pixels.as_ptr() as *const c_void,
            width * 4,
            0,
        );
        let mut view = None;
        device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
        let view: ID3D11ShaderResourceView = view.expect("no view");
        context.GenerateMips(&view);
        Ok(Some(view))
    }
}

fn ledge_source() -> String {
    let ledge_samples = LEDGE_SAMPLES as f64;
    format!(
        "#define XS_LEDGE_SAMPLES {ledge_samples:.1}\n\
         #define XS_LEDGE_VECS {LEDGE_VECS}\n\
         #define XS_SIDE_OVERHANG {SIDE_OVERHANG:.1}\n\
         #define XS_LIP {LIP:.1}\n\
         #line 1 \"ledge.hlsl\"\n{LEDGE_SOURCE}"
    )
}

fn shader_source() -> String {
    let pile_samples = PILE_SAMPLES as f64;
    let pile_vecs = PILE_SAMPLES / 4;
    let ledge_samples = LEDGE_SAMPLES as f64;
    format!(
        "#define XS_TIME_PERIOD {TIME_PERIOD:.1}\n\
         #define XS_FALL_BAND {FALL_BAND:.1}\n\
         #define XS_PILE_SAMPLES {pile_samples:.1}\n\
         #define XS_PILE_VECS {pile_vecs}\n\
         #define XS_PILE_STEP_SECONDS {PILE_STEP_SECONDS:.1}\n\
         #define XS_DRIFT_CELL {DRIFT_CELL:.1}\n\
         #define XS_LEDGE_SAMPLES {ledge_samples:.1}\n\
         #define XS_LEDGE_VECS {LEDGE_VECS}\n\
         #define XS_MAX_OCCLUDERS {MAX_OCCLUDERS}\n\
         #define XS_MAX_FALLS {MAX_FALLS}\n\
         #define XS_FALL_SECONDS {FALL_SECONDS:.2}\n\
         #define XS_FALL_ROWS {FALL_ROWS}\n\
         #define XS_FALL_GRAVITY {FALL_GRAVITY:.1}\n\
         #define XS_PUSH_TAU {PUSH_TAU:.2}\n\
         #define XS_DRIFT_PERIOD {DRIFT_PERIOD:.1}\n\
         #define XS_MAX_TAPS {MAX_TAPS}.0\n\
         {}\
         #line 1 \"snow.hlsl\"\n{SHADER_SOURCE}",
        particle_defines()
    )
}

/// The Realistic style's constants (core::particles) as #defines.
fn particle_defines() -> String {
    use particles::*;
    use snowdrift::core::flake_shapes;
    let size_vecs = (SIZE_STEPS + 1).div_ceil(4);
    [
        ("XS_BINS", format!("{BINS}")),
        ("XS_HISTORY", format!("{HISTORY}")),
        ("XS_SWAY_FAR_MIN", format!("{:.3}", SWAY_FAR.0)),
        ("XS_SWAY_FAR_MAX", format!("{:.3}", SWAY_FAR.1)),
        ("XS_SWAY_DEPTH", format!("{SWAY_DEPTH:.3}")),
        ("XS_SWAY_RATE_MIN", format!("{:.3}", SWAY_RATE.0)),
        ("XS_SWAY_RATE_MAX", format!("{:.3}", SWAY_RATE.1)),
        ("XS_SWAY_HARMONIC", format!("{SWAY_HARMONIC:.3}")),
        (
            "XS_SWAY_HARMONIC_WEIGHT",
            format!("{SWAY_HARMONIC_WEIGHT:.3}"),
        ),
        ("XS_SWAY_FLUTTER", format!("{SWAY_FLUTTER:.3}")),
        ("XS_SWAY_FLUTTER_RATE", format!("{SWAY_FLUTTER_RATE:.3}")),
        ("XS_SWAY_PERIOD", format!("{SWAY_PERIOD:.1}")),
        ("XS_SLOT", format!("{SLOT:.4}")),
        ("XS_MAX_FLAKES", format!("{MAX_FLAKES:.1}")),
        ("XS_SIZE_STEPS", format!("{SIZE_STEPS}")),
        ("XS_SIZE_VECS", format!("{size_vecs}")),
        ("XS_FOCAL", format!("{FOCAL:.3}")),
        ("XS_Z_NEAR", format!("{Z_NEAR:.4}")),
        ("XS_Z_MIN", format!("{Z_MIN:.4}")),
        ("XS_SPIN_TURNS", format!("{SPIN_TURNS:.5}")),
        ("XS_SPIN_LOW", format!("{SPIN_LOW:.4}")),
        ("XS_FOCUS", format!("{FOCUS:.4}")),
        ("XS_APERTURE", format!("{APERTURE:.5}")),
        ("XS_MIN_SIGMA", format!("{MIN_SIGMA:.4}")),
        ("XS_EXPOSURE", format!("{EXPOSURE:.6}")),
        ("XS_OPACITY", format!("{OPACITY:.4}")),
        ("XS_FILL", format!("{FILL:.4}")),
        ("XS_NEAR_KEEP", format!("{NEAR_KEEP:.4}")),
        ("XS_RADIANCE", format!("{RADIANCE:.4}")),
        ("XS_FOG_DIST", format!("{FOG_DIST:.4}")),
        ("XS_FOG_LOSS", format!("{FOG_LOSS:.4}")),
        ("XS_MAX_OPACITY", format!("{MAX_OPACITY:.4}")),
        ("XS_FLUTTER", format!("{FLUTTER:.5}")),
        ("XS_FLUTTER_HZ", format!("{FLUTTER_HZ:.5}")),
        ("XS_SMALL_BOOST", format!("{SMALL_BOOST:.4}")),
        ("XS_WANDER", format!("{WANDER:.4}")),
        ("XS_WANDER_SCALE", format!("{WANDER_SCALE:.4}")),
        ("XS_WANDER_PX", format!("{WANDER_PX:.1}")),
        ("XS_DEPTH_POWER", format!("{DEPTH_POWER:.3}")),
        ("XS_SHAPES", format!("{}.0", flake_shapes::COUNT)),
        ("XS_SHAPE_EXTENT", format!("{:.4}", flake_shapes::EXTENT)),
        (
            "XS_SHAPE_TEXELS",
            format!(
                "{:.4}",
                flake_shapes::TILE as f64 / (2.0 * flake_shapes::EXTENT)
            ),
        ),
        (
            "XS_SHAPE_LODS",
            format!("{}.0", flake_shapes::TILE.trailing_zeros() + 1),
        ),
    ]
    .iter()
    .map(|(k, v)| format!("#define {k} {v}\n"))
    .collect()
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
