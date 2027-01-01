//! 1:1 macOS Stage Manager GPU renderer:
//! - Critically damped interruptible `SmSpring` physics
//! - Hardware 3D perspective card projection (Y-yaw + X-pitch + perspective-correct SDF)
//! - D3D11 4x MSAA + anisotropic mipmapped window capture cache
//! - Two-visual DirectComposition strip (`cards_vis` + `ui_vis`) with hardware `SetOffsetX2` slide
//! - Full-screen D3D11 fly-in / fly-out & drag-to-group overlay (`ShellPalcoFly`)

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Direct3D::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::DirectComposition::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Dxgi::*;
use comum::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, fotojanela, log, ui};

pub const WM_SM_FLY: u32 = WM_APP + 199;
const FLY_TIMEOUT_MS: f64 = 650.0;
const TEX_MAX_AGE_MS: u32 = 2200;

/// Self-contained critically damped interruptible spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmSpring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub omega: f32,
}

impl Default for SmSpring {
    fn default() -> Self {
        Self::at(0.0, 22.0)
    }
}

impl SmSpring {
    pub fn at(value: f32, omega: f32) -> Self {
        Self { value, velocity: 0.0, target: value, omega: omega.max(1.0) }
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
        if anim::reduce_motion() {
            self.snap(target);
        }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn is_settled(&self) -> bool {
        (self.value - self.target).abs() < 0.002 && self.velocity.abs() < 0.01
    }

    pub fn step(&mut self, dt_sec: f32) -> f32 {
        if anim::reduce_motion() {
            self.snap(self.target);
            return self.value;
        }
        // "Velocidade das animações": a mola do rust-glass já a aplica no step_within; aqui só a mola própria
        let liquida = comum::liquido::em_tudo();
        let dt = (if liquida { dt_sec } else { dt_sec * anim::rapidez() }).clamp(0.0, 0.05);
        if dt <= 0.0 {
            return self.value;
        }
        if liquida {
            // "Animações líquidas": a mola do rust-glass com o mesmo período e o amortecimento SMOOTH (0,86): a faixa
            // do Palco e o destaque passam um pouco do ponto e assentam como as superfícies do rust-glass
            let mut m = comum::liquido::Spring::new(self.value);
            m.velocity = self.velocity;
            let t = comum::liquido::Tuning::new(std::f32::consts::TAU / self.omega.max(1.0), comum::liquido::Tuning::SMOOTH.damping);
            m.step_within(self.target, t, dt, 0.002);
            self.value = m.value;
            self.velocity = m.velocity;
            return self.value;
        }
        let w = self.omega.max(1.0);
        let x = self.value - self.target;
        let e = (-w * dt).exp();
        let b = self.velocity + w * x;
        self.value = self.target + (x + b * dt) * e;
        self.velocity = (self.velocity - w * b * dt) * e;
        if self.is_settled() {
            self.snap(self.target);
        }
        self.value
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CardVertex {
    pub clip_pos: [f32; 4],
    pub uv: [f32; 2],
}

/// Projects a 2D card centered at `(cx, cy)` with size `(w, h)` + shadow `margin`
/// using Y-axis yaw and X-axis pitch into homogeneous clip space for perspective-correct SDF + UVs.
pub fn project_card_quad(
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    margin: f32,
    yaw_rad: f32,
    pitch_rad: f32,
    vp_w: f32,
    vp_h: f32,
    z_cam: f32,
) -> [CardVertex; 4] {
    let ww = w.max(1.0);
    let hh = h.max(1.0);
    let vw = vp_w.max(1.0);
    let vh = vp_h.max(1.0);
    let zc = z_cam.max(120.0);
    let hw = ww * 0.5 + margin;
    let hhh = hh * 0.5 + margin;
    let u0 = -margin / ww;
    let u1 = 1.0 + margin / ww;
    let v0 = -margin / hh;
    let v1 = 1.0 + margin / hh;

    let (sy, cy_rot) = yaw_rad.sin_cos();
    let (sp, cp_rot) = pitch_rad.sin_cos();

    let corners = [
        (-hw, -hhh, u0, v0),
        (hw, -hhh, u1, v0),
        (-hw, hhh, u0, v1),
        (hw, hhh, u1, v1),
    ];

    let mut out = [CardVertex { clip_pos: [0.0; 4], uv: [0.0; 2] }; 4];
    for (i, &(lx, ly, u, v)) in corners.iter().enumerate() {
        let x1 = lx * cy_rot;
        let z1 = lx * sy;
        let y2 = ly * cp_rot - z1 * sp;
        let z2 = ly * sp + z1 * cp_rot;
        let w_clip = ((zc + z2) / zc).max(0.2);
        let px = cx + x1 / w_clip;
        let py = cy + y2 / w_clip;
        let ndc_x = px / vw * 2.0 - 1.0;
        let ndc_y = 1.0 - py / vh * 2.0;
        out[i] = CardVertex {
            clip_pos: [ndc_x * w_clip, ndc_y * w_clip, 0.0, w_clip],
            uv: [u, v],
        };
    }
    out
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CardConsts {
    pub card_size: [f32; 2],
    pub radius: f32,
    pub alpha: f32,
    pub shadow_strength: f32,
    pub shadow_sigma: f32,
    pub shadow_drop: f32,
    pub brightness: f32,
    pub rim_alpha: f32,
    pub rim_color: [f32; 3],
    pub use_tex: f32,
    pub fill_rgba: [f32; 4],
    pub _pad: [f32; 3],
}

const SHADER: &str = r#"
cbuffer C : register(b0) {
    float2 card_size;
    float radius;
    float alpha;
    float shadow_strength;
    float shadow_sigma;
    float shadow_drop;
    float brightness;
    float rim_alpha;
    float3 rim_color;
    float use_tex;
    float4 fill_rgba;
    float3 _pad;
};
struct V {
    float4 pos : POSITION;
    float2 uv  : TEXCOORD;
};
struct P {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD;
};
P vs(V v) {
    P o;
    o.pos = v.pos;
    o.uv = v.uv;
    return o;
}
Texture2D tex : register(t0);
SamplerState smp : register(s0);
float rbox(float2 p, float2 half_, float r) {
    float2 q = abs(p) - half_ + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
float4 ps(P p) : SV_TARGET {
    float2 px = p.uv * card_size;
    float2 half_ = card_size * 0.5;
    float d = rbox(px - half_, half_, radius);
    float fw = max(fwidth(d), 1e-4);
    float inside = saturate(0.5 - d / fw);

    float3 rgb = fill_rgba.rgb;
    float card_a = fill_rgba.a;
    if (use_tex > 0.5) {
        rgb = tex.Sample(smp, saturate(p.uv)).rgb * brightness;
        card_a = 1.0;
    }

    float rim = saturate(1.0 - abs(d + 0.75) / max(fw * 1.25, 0.75)) * inside * rim_alpha;
    float3 lit = lerp(rgb, rim_color, rim);

    float sh = 0.0;
    if (shadow_strength > 0.001) {
        float ds1 = rbox(px - half_ - float2(0.0, shadow_drop), half_, radius);
        float ds2 = rbox(px - half_ - float2(0.0, shadow_drop * 0.35), half_, radius);
        float sh_amb = 0.5 - 0.5 * tanh(0.75 * ds1 / max(shadow_sigma, 1.0));
        float sh_con = 0.5 - 0.5 * tanh(1.15 * ds2 / max(shadow_sigma * 0.42, 1.0));
        sh = shadow_strength * (0.68 * sh_amb + 0.32 * sh_con);
    }

    float body_a = inside * card_a;
    float out_a = body_a + (1.0 - body_a) * sh;
    return float4(lit * body_a, out_a) * alpha;
}
"#;

type D3DCompileFn = unsafe extern "system" fn(
    p_src_data: *const c_void,
    src_data_size: usize,
    p_source_name: PCSTR,
    p_defines: *const c_void,
    p_include: *const c_void,
    p_entrypoint: PCSTR,
    p_target: PCSTR,
    flags1: u32,
    flags2: u32,
    pp_code: *mut Option<ID3DBlob>,
    pp_error_msgs: *mut Option<ID3DBlob>,
) -> HRESULT;

pub fn compile_hlsl(entry: PCSTR, target: PCSTR) -> std::result::Result<Vec<u8>, String> {
    unsafe {
        let m = LoadLibraryW(w!("d3dcompiler_47.dll")).map_err(|e| format!("LoadLibraryW d3dcompiler_47: {e}"))?;
        let proc_ptr = GetProcAddress(m, s!("D3DCompile")).ok_or_else(|| "D3DCompile missing".to_string())?;
        let f: D3DCompileFn = std::mem::transmute(proc_ptr);
        let mut code: Option<ID3DBlob> = None;
        let mut errs: Option<ID3DBlob> = None;
        let hr = f(
            SHADER.as_ptr() as *const c_void,
            SHADER.len(),
            PCSTR::null(),
            std::ptr::null(),
            std::ptr::null(),
            entry,
            target,
            0,
            0,
            &mut code,
            &mut errs,
        );
        if hr.is_err() {
            let msg = errs
                .map(|b| String::from_utf8_lossy(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize())).into_owned())
                .unwrap_or_else(|| format!("hr=0x{:08x}", hr.0 as u32));
            return Err(msg);
        }
        let b = code.ok_or_else(|| "empty shader blob".to_string())?;
        Ok(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec())
    }
}

struct Pipeline {
    tried: bool,
    ok: bool,
    dev: Option<ID3D11Device>,
    ctx: Option<ID3D11DeviceContext>,
    factory: Option<IDXGIFactory2>,
    dcomp: Option<IDCompositionDevice>,
    vs: Option<ID3D11VertexShader>,
    ps: Option<ID3D11PixelShader>,
    layout: Option<ID3D11InputLayout>,
    vbuf: Option<ID3D11Buffer>,
    cbuf: Option<ID3D11Buffer>,
    sampler: Option<ID3D11SamplerState>,
    raster: Option<ID3D11RasterizerState>,
    blend: Option<ID3D11BlendState>,
    msaa_samples: u32,
}

struct TexEntry {
    srv: ID3D11ShaderResourceView,
    w: u32,
    h: u32,
    tick: u32,
}

#[derive(Default)]
struct StripGpu {
    hwnd: isize,
    target: Option<IDCompositionTarget>,
    root: Option<IDCompositionVisual>,
    cards_vis: Option<IDCompositionVisual>,
    ui_vis: Option<IDCompositionVisual>,
    cards_swap: Option<IDXGISwapChain1>,
    ui_swap: Option<IDXGISwapChain1>,
    ui_back: Option<ID2D1Bitmap1>,
    msaa_tex: Option<ID3D11Texture2D>,
    msaa_rtv: Option<ID3D11RenderTargetView>,
    w: u32,
    h: u32,
}

pub struct FlyCard {
    pub hwnd: HWND,
    pub from: RectF,
    pub to: RectF,
    pub from_yaw: f32,
    pub to_yaw: f32,
    pub from_r: f32,
    pub to_r: f32,
    pub arc_x: f32,
    pub arc_y: f32,
    pub incoming: bool,
    pub spring: SmSpring,
}

#[derive(Default)]
struct FlyGpu {
    hwnd: HWND,
    created: bool,
    active: bool,
    drag_mode: bool,
    brought: bool,
    settle_frames: u8,
    t0: f64,
    last_ms: f64,
    mon: RECT,
    scale: f32,
    cards: Vec<FlyCard>,
    on_bring: Option<fn()>,
    on_done: Option<fn()>,
    target: Option<IDCompositionTarget>,
    root: Option<IDCompositionVisual>,
    swap: Option<IDXGISwapChain1>,
    msaa_tex: Option<ID3D11Texture2D>,
    msaa_rtv: Option<ID3D11RenderTargetView>,
    w: u32,
    h: u32,
}

struct DragOverlay {
    hwnd: HWND,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    yaw: f32,
    over_stage: bool,
}

struct State {
    pipe: Pipeline,
    texs: HashMap<isize, TexEntry>,
    strip: StripGpu,
    fly: FlyGpu,
    drag: Option<DragOverlay>,
    tf_label: Option<IDWriteTextFormat>,
    shadow_brush: Option<ID2D1RadialGradientBrush>,
}

static STATE: Global<Option<State>> = Global::new(None);
static FLYING: AtomicBool = AtomicBool::new(false);

fn st() -> &'static mut State {
    STATE.get().get_or_insert_with(|| State {
        pipe: Pipeline {
            tried: false,
            ok: false,
            dev: None,
            ctx: None,
            factory: None,
            dcomp: None,
            vs: None,
            ps: None,
            layout: None,
            vbuf: None,
            cbuf: None,
            sampler: None,
            raster: None,
            blend: None,
            msaa_samples: 1,
        },
        texs: HashMap::new(),
        strip: StripGpu::default(),
        fly: FlyGpu::default(),
        drag: None,
        tf_label: None,
        shadow_brush: None,
    })
}

fn ensure_pipeline() -> bool {
    let p = &mut st().pipe;
    if p.tried {
        return p.ok;
    }
    p.tried = true;
    let (Some(d3d), Some(dcomp)) = (ui::d3d(), ui::comp()) else { return false };
    unsafe {
        let Ok(ctx) = d3d.GetImmediateContext() else { return false };
        let Ok(dxgi) = d3d.cast::<IDXGIDevice>() else { return false };
        let Ok(adapter) = dxgi.GetAdapter() else { return false };
        let Ok(factory) = adapter.GetParent::<IDXGIFactory2>() else { return false };

        let vsb = match compile_hlsl(s!("vs\0"), s!("vs_4_0\0")) {
            Ok(b) => b,
            Err(e) => {
                log!("palco_gpu: vs erro: {e}");
                return false;
            }
        };
        let psb = match compile_hlsl(s!("ps\0"), s!("ps_4_0\0")) {
            Ok(b) => b,
            Err(e) => {
                log!("palco_gpu: ps erro: {e}");
                return false;
            }
        };
        let mut vs = None;
        let mut ps = None;
        if d3d.CreateVertexShader(&vsb, None, Some(&mut vs)).is_err() || d3d.CreatePixelShader(&psb, None, Some(&mut ps)).is_err() {
            return false;
        }
        let elems = [
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("POSITION\0"),
                Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD\0"),
                Format: DXGI_FORMAT_R32G32_FLOAT,
                AlignedByteOffset: 16,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            },
        ];
        let mut layout = None;
        if d3d.CreateInputLayout(&elems, &vsb, Some(&mut layout)).is_err() {
            return false;
        }
        let mut vbuf = None;
        let mut cbuf = None;
        if d3d
            .CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: (4 * std::mem::size_of::<CardVertex>()) as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut vbuf),
            )
            .is_err()
        {
            return false;
        }
        if d3d
            .CreateBuffer(
                &D3D11_BUFFER_DESC {
                    ByteWidth: std::mem::size_of::<CardConsts>() as u32,
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut cbuf),
            )
            .is_err()
        {
            return false;
        }
        let mut sampler = None;
        let _ = d3d.CreateSamplerState(
            &D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_ANISOTROPIC,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxAnisotropy: 8,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            },
            Some(&mut sampler),
        );
        let mut raster = None;
        let _ = d3d.CreateRasterizerState(
            &D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                MultisampleEnable: TRUE,
                ..Default::default()
            },
            Some(&mut raster),
        );
        let mut blend_desc = D3D11_BLEND_DESC::default();
        blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: TRUE,
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let mut blend = None;
        let _ = d3d.CreateBlendState(&blend_desc, Some(&mut blend));

        let q4 = d3d.CheckMultisampleQualityLevels(DXGI_FORMAT_B8G8R8A8_UNORM, 4).unwrap_or(0);
        p.msaa_samples = if q4 > 0 { 4 } else { 1 };
        p.dev = Some(d3d);
        p.ctx = Some(ctx);
        p.factory = Some(factory);
        p.dcomp = Some(dcomp);
        p.vs = vs;
        p.ps = ps;
        p.layout = layout;
        p.vbuf = vbuf;
        p.cbuf = cbuf;
        p.sampler = sampler;
        p.raster = raster;
        p.blend = blend;
        p.ok = true;
    }
    log!("palco_gpu: pronto ({}x MSAA)", st().pipe.msaa_samples);
    true
}

pub fn available() -> bool {
    ensure_pipeline()
}

pub fn is_flying() -> bool {
    FLYING.load(Ordering::Relaxed)
}

fn create_msaa_target(dev: &ID3D11Device, w: u32, h: u32, samples: u32) -> Option<(ID3D11Texture2D, ID3D11RenderTargetView)> {
    unsafe {
        let mut tex = None;
        dev.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: samples, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                ..Default::default()
            },
            None,
            Some(&mut tex),
        )
        .ok()?;
        let tex = tex?;
        let mut rtv = None;
        dev.CreateRenderTargetView(&tex, None, Some(&mut rtv)).ok()?;
        Some((tex, rtv?))
    }
}

fn create_comp_swap(factory: &IDXGIFactory2, dev: &ID3D11Device, w: u32, h: u32) -> Option<IDXGISwapChain1> {
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: w.max(1),
        Height: h.max(1),
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        ..Default::default()
    };
    unsafe { factory.CreateSwapChainForComposition(dev, &desc, None).ok() }
}

fn draw_card_internal(
    p: &Pipeline,
    verts: &[CardVertex; 4],
    consts: &CardConsts,
    srv: Option<&ID3D11ShaderResourceView>,
) {
    let (Some(ctx), Some(vbuf), Some(cbuf)) = (&p.ctx, &p.vbuf, &p.cbuf) else { return };
    unsafe {
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        if ctx.Map(vbuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
            std::ptr::copy_nonoverlapping(verts.as_ptr(), m.pData as *mut CardVertex, 4);
            ctx.Unmap(vbuf, 0);
        }
        let mut mc = D3D11_MAPPED_SUBRESOURCE::default();
        if ctx.Map(cbuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mc)).is_ok() {
            *(mc.pData as *mut CardConsts) = *consts;
            ctx.Unmap(cbuf, 0);
        }
        let srvs = [srv.cloned()];
        ctx.PSSetShaderResources(0, Some(&srvs));
        ctx.Draw(4, 0);
    }
}

fn bind_pipeline(p: &Pipeline, rtv: &ID3D11RenderTargetView, vp_w: u32, vp_h: u32) {
    let Some(ctx) = &p.ctx else { return };
    unsafe {
        let clear = [0.0f32; 4];
        ctx.ClearRenderTargetView(rtv, &clear);
        ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: vp_w as f32,
            Height: vp_h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        ctx.RSSetViewports(Some(&[vp]));
        if let Some(rs) = &p.raster {
            ctx.RSSetState(rs);
        }
        if let Some(bs) = &p.blend {
            ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        ctx.IASetInputLayout(p.layout.as_ref());
        ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        let stride = std::mem::size_of::<CardVertex>() as u32;
        let offset = 0u32;
        ctx.IASetVertexBuffers(0, 1, Some(&p.vbuf), Some(&stride), Some(&offset));
        ctx.VSSetShader(p.vs.as_ref(), None);
        ctx.VSSetConstantBuffers(0, Some(&[p.cbuf.clone()]));
        ctx.PSSetShader(p.ps.as_ref(), None);
        ctx.PSSetConstantBuffers(0, Some(&[p.cbuf.clone()]));
        ctx.PSSetSamplers(0, Some(&[p.sampler.clone()]));
    }
}

fn resolve_and_present(p: &Pipeline, swap: &IDXGISwapChain1, msaa_tex: &ID3D11Texture2D) {
    let Some(ctx) = &p.ctx else { return };
    unsafe {
        ctx.PSSetShaderResources(0, Some(&[None]));
        ctx.OMSetRenderTargets(None, None);
        if let Ok(back) = swap.GetBuffer::<ID3D11Texture2D>(0) {
            if p.msaa_samples > 1 {
                ctx.ResolveSubresource(&back, 0, msaa_tex, 0, DXGI_FORMAT_B8G8R8A8_UNORM);
            } else {
                ctx.CopyResource(&back, msaa_tex);
            }
        }
        let _ = swap.Present(0, DXGI_PRESENT(0));
    }
}

pub fn window_visible_src(h: HWND) -> Option<RECT> {
    unsafe {
        if !IsWindow(h).as_bool() {
            return None;
        }
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_err() {
            return None;
        }
        let mut efb = wr;
        let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut efb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32);
        let src = RECT {
            left: (efb.left - wr.left).max(0),
            top: (efb.top - wr.top).max(0),
            right: (efb.right - wr.left).min(wr.right - wr.left),
            bottom: (efb.bottom - wr.top).min(wr.bottom - wr.top),
        };
        if src.right - src.left >= 8 && src.bottom - src.top >= 8 {
            Some(src)
        } else if wr.right - wr.left >= 8 && wr.bottom - wr.top >= 8 {
            Some(RECT { left: 0, top: 0, right: wr.right - wr.left, bottom: wr.bottom - wr.top })
        } else {
            None
        }
    }
}

pub fn capture_window(h: HWND, force: bool) -> bool {
    if !ensure_pipeline() {
        return false;
    }
    let key = h.0 as isize;
    let now = unsafe { GetTickCount() };
    if !force {
        if let Some(e) = st().texs.get(&key) {
            if now.wrapping_sub(e.tick) < TEX_MAX_AGE_MS {
                return true;
            }
        }
    }
    let Some(src) = window_visible_src(h) else { return false };
    let Some((px, w, hh)) = fotojanela::window(h, src, 0.0) else { return false };
    let state = st();
    let (Some(dev), Some(ctx)) = (&state.pipe.dev, &state.pipe.ctx) else { return false };
    unsafe {
        let mut tex = None;
        if dev
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: hh,
                    MipLevels: 0,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                    MiscFlags: D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32,
                    ..Default::default()
                },
                None,
                Some(&mut tex),
            )
            .is_err()
        {
            return false;
        }
        let Some(tex) = tex else { return false };
        ctx.UpdateSubresource(&tex, 0, None, px.as_ptr() as *const c_void, w * 4, 0);
        let mut srv = None;
        if dev.CreateShaderResourceView(&tex, None, Some(&mut srv)).is_err() {
            return false;
        }
        let Some(srv) = srv else { return false };
        ctx.GenerateMips(&srv);
        state.texs.insert(key, TexEntry { srv, w, h: hh, tick: now });
        true
    }
}

pub fn prune_textures(alive: &HashSet<isize>) {
    st().texs.retain(|k, _| alive.contains(k));
}

pub struct StripTileRender {
    pub wins: Vec<HWND>,
    pub thumb_rect: RectF,
    pub y_offset: f32,
    pub hover_t: f32,
    pub icon_rects: Vec<RectF>,
    pub icons: Vec<ID2D1Bitmap>,
    pub label: String,
}

fn ensure_strip_gpu(strip_hwnd: HWND, w: u32, h: u32) -> bool {
    if !ensure_pipeline() {
        return false;
    }
    let state = st();
    let (Some(dev), Some(factory), Some(dcomp), Some(dc)) = (
        state.pipe.dev.clone(),
        state.pipe.factory.clone(),
        state.pipe.dcomp.clone(),
        ui::gpu(),
    ) else {
        return false;
    };
    let s = &mut state.strip;
    let hwnd_key = strip_hwnd.0 as isize;
    unsafe {
        if s.hwnd != hwnd_key || s.cards_swap.is_none() || s.ui_swap.is_none() {
            dc.SetTarget(None);
            s.ui_back = None;
            s.msaa_rtv = None;
            s.msaa_tex = None;
            s.cards_swap = None;
            s.ui_swap = None;
            s.cards_vis = None;
            s.ui_vis = None;
            s.root = None;
            s.target = None;

            let Some(cards_swap) = create_comp_swap(&factory, &dev, w, h) else { return false };
            let Some(ui_swap) = create_comp_swap(&factory, &dev, w, h) else { return false };
            let Ok(target) = dcomp.CreateTargetForHwnd(strip_hwnd, true) else { return false };
            let Ok(root) = dcomp.CreateVisual() else { return false };
            let Ok(cards_vis) = dcomp.CreateVisual() else { return false };
            let Ok(ui_vis) = dcomp.CreateVisual() else { return false };
            if cards_vis.SetContent(&cards_swap).is_err()
                || ui_vis.SetContent(&ui_swap).is_err()
                || root.AddVisual(&cards_vis, false, None).is_err()
                || root.AddVisual(&ui_vis, true, &cards_vis).is_err()
                || target.SetRoot(&root).is_err()
                || dcomp.Commit().is_err()
            {
                return false;
            }
            s.hwnd = hwnd_key;
            s.target = Some(target);
            s.root = Some(root);
            s.cards_vis = Some(cards_vis);
            s.ui_vis = Some(ui_vis);
            s.cards_swap = Some(cards_swap);
            s.ui_swap = Some(ui_swap);
            s.w = 0;
            s.h = 0;
        }
        if s.w != w || s.h != h || s.msaa_rtv.is_none() || s.ui_back.is_none() {
            dc.SetTarget(None);
            s.ui_back = None;
            s.msaa_rtv = None;
            s.msaa_tex = None;
            let (Some(cs), Some(us)) = (&s.cards_swap, &s.ui_swap) else { return false };
            if cs.ResizeBuffers(2, w.max(1), h.max(1), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0)).is_err()
                || us.ResizeBuffers(2, w.max(1), h.max(1), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0)).is_err()
            {
                return false;
            }
            let Some((mtex, mrtv)) = create_msaa_target(&dev, w.max(1), h.max(1), state.pipe.msaa_samples) else {
                return false;
            };
            let Ok(surf) = us.GetBuffer::<IDXGISurface>(0) else { return false };
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let Ok(back) = dc.CreateBitmapFromDxgiSurface(&surf, Some(&props)) else { return false };
            s.msaa_tex = Some(mtex);
            s.msaa_rtv = Some(mrtv);
            s.ui_back = Some(back);
            s.w = w.max(1);
            s.h = h.max(1);
        }
    }
    true
}

fn label_format() -> Option<IDWriteTextFormat> {
    let state = st();
    if state.tf_label.is_none() {
        let fam = ui::family();
        state.tf_label = cjk::format(ui::dw(), &fam, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 11.5, "");
        if let Some(tf) = &state.tf_label {
            unsafe {
                let _ = tf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                let tr = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                if let Ok(el) = ui::dw().CreateEllipsisTrimmingSign(tf) {
                    let _ = tf.SetTrimming(&tr, Some(&el));
                }
            }
        }
    }
    state.tf_label.clone()
}

pub fn render_strip(
    strip_hwnd: HWND,
    wpx: i32,
    hpx: i32,
    scale: f32,
    slide_px: f32,
    right_side: bool,
    tiles: &[StripTileRender],
    flying_hwnds: &HashSet<isize>,
    drag_tile_idx: Option<usize>,
) -> bool {
    let (w, h) = (wpx.max(1) as u32, hpx.max(1) as u32);
    if !ensure_strip_gpu(strip_hwnd, w, h) {
        return false;
    }

    // Ensure at least initial captures for visible cards
    for t in tiles {
        for &wh in &t.wins {
            if !flying_hwnds.contains(&(wh.0 as isize)) && !st().texs.contains_key(&(wh.0 as isize)) {
                let _ = capture_window(wh, false);
            }
        }
    }

    let dark = ui::dark();
    let state = st();
    let (Some(rtv), Some(msaa_tex), Some(cards_swap)) = (&state.strip.msaa_rtv, &state.strip.msaa_tex, &state.strip.cards_swap) else {
        return false;
    };

    bind_pipeline(&state.pipe, rtv, w, h);

    let dir = if right_side { -1.0f32 } else { 1.0f32 };
    let z_cam = 720.0 * scale;
    let margin = 24.0 * scale;

    for (ti, tile) in tiles.iter().enumerate() {
        if drag_tile_idx == Some(ti) {
            continue;
        }
        let n_cards = tile.wins.len().min(3);
        if n_cards == 0 {
            continue;
        }
        let ht = tile.hover_t.clamp(0.0, 1.0);
        let bw = (tile.thumb_rect.right - tile.thumb_rect.left) * scale;
        let bh = (tile.thumb_rect.bottom - tile.thumb_rect.top) * scale;
        let base_cx = (tile.thumb_rect.left + tile.thumb_rect.right) * 0.5 * scale;
        let base_cy = ((tile.thumb_rect.top + tile.thumb_rect.bottom) * 0.5 + tile.y_offset) * scale;
        let yaw_deg = (24.0 - 18.0 * ht) * dir;
        let yaw = yaw_deg.to_radians();
        let hover_scale = 1.0 + 0.07 * ht;
        let nudge_x = 9.0 * ht * dir * scale;

        // Draw back-to-front so front card sits on top
        for si in (0..n_cards).rev() {
            let wh = tile.wins[si];
            if flying_hwnds.contains(&(wh.0 as isize)) {
                continue;
            }
            let stack_f = si as f32;
            let tex = state.texs.get(&(wh.0 as isize));
            let (cw, ch) = if let Some(te) = tex {
                let kk = (bw / te.w as f32).min(bh / te.h as f32);
                ((te.w as f32 * kk).max(24.0 * scale), (te.h as f32 * kk).max(20.0 * scale))
            } else {
                (bw, bh)
            };

            let stack_scale = 1.0 - stack_f * 0.055;
            let card_w = cw * hover_scale * stack_scale;
            let card_h = ch * hover_scale * stack_scale;
            let off_x = dir * stack_f * (10.0 + 5.0 * ht) * scale + nudge_x;
            let off_y = -stack_f * (7.0 + 3.0 * ht) * scale;
            let pitch = (-stack_f * 2.5).to_radians();

            let verts = project_card_quad(
                base_cx + off_x,
                base_cy + off_y,
                card_w,
                card_h,
                margin,
                yaw,
                pitch,
                w as f32,
                h as f32,
                z_cam,
            );
            let consts = CardConsts {
                card_size: [card_w, card_h],
                radius: 10.0 * scale * stack_scale,
                alpha: 1.0 - stack_f * 0.08,
                shadow_strength: if si == 0 { 0.42 + 0.12 * ht } else { 0.28 },
                shadow_sigma: 13.0 * scale,
                shadow_drop: 6.0 * scale,
                brightness: 1.0 - stack_f * 0.12,
                rim_alpha: if dark { 0.24 } else { 0.38 },
                rim_color: [1.0, 1.0, 1.0],
                use_tex: if tex.is_some() { 1.0 } else { 0.0 },
                fill_rgba: if dark { [0.18, 0.19, 0.22, 0.92] } else { [0.94, 0.95, 0.97, 0.94] },
                _pad: [0.0; 3],
            };
            draw_card_internal(&state.pipe, &verts, &consts, tex.map(|t| &t.srv));
        }
    }

    resolve_and_present(&state.pipe, cards_swap, msaa_tex);

    // Draw D2D overlay icons + hover pill label on ui_vis
    let tf = label_format();
    if let (Some(dc), Some(ui_back), Some(ui_swap)) = (ui::gpu(), &state.strip.ui_back, &state.strip.ui_swap) {
        unsafe {
            dc.SetTarget(ui_back);
            dc.SetDpi(96.0 * scale, 96.0 * scale);
            dc.BeginDraw();
            dc.SetTransform(&mat::ident());
            dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));

            let br_sh = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.34), None).ok();
            let br_pill = dc.CreateSolidColorBrush(&if dark { col(0.11, 0.11, 0.13, 0.86) } else { col(0.97, 0.97, 0.99, 0.90) }, None).ok();
            let br_border = dc.CreateSolidColorBrush(&if dark { col(1.0, 1.0, 1.0, 0.18) } else { col(0.0, 0.0, 0.0, 0.12) }, None).ok();
            let br_txt = dc.CreateSolidColorBrush(&if dark { col(1.0, 1.0, 1.0, 0.96) } else { col(0.08, 0.08, 0.10, 0.96) }, None).ok();

            let strip_w_dip = w as f32 / scale;
            let strip_h_dip = h as f32 / scale;

            for (ti, tile) in tiles.iter().enumerate() {
                if drag_tile_idx == Some(ti) {
                    continue;
                }
                let all_flying = !tile.wins.is_empty() && tile.wins.iter().all(|wh| flying_hwnds.contains(&(wh.0 as isize)));
                if all_flying {
                    continue;
                }
                let ht = tile.hover_t.clamp(0.0, 1.0);
                let nudge_dip = 9.0 * ht * dir;

                for (ii, bmp) in tile.icons.iter().enumerate() {
                    if let Some(ir) = tile.icon_rects.get(ii) {
                        let r = rf(ir.left + nudge_dip, ir.top + tile.y_offset, ir.right + nudge_dip, ir.bottom + tile.y_offset);
                        if let Some(sh) = &br_sh {
                            let el = D2D1_ELLIPSE {
                                point: D2D_POINT_2F { x: (r.left + r.right) * 0.5, y: (r.top + r.bottom) * 0.5 + 2.0 },
                                radiusX: (r.right - r.left) * 0.48,
                                radiusY: (r.bottom - r.top) * 0.44,
                            };
                            dc.FillEllipse(&el, sh);
                        }
                        dc.DrawBitmap(bmp, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                    }
                }

                if ht > 0.05 && !tile.label.is_empty() {
                    if let (Some(tf), Some(bp), Some(bb), Some(bt)) = (&tf, &br_pill, &br_border, &br_txt) {
                        let cx = (tile.thumb_rect.left + tile.thumb_rect.right) * 0.5 + nudge_dip;
                        let cy_bot = tile.thumb_rect.bottom + tile.y_offset + 12.0;
                        let pw = (tile.label.chars().count() as f32 * 6.8 + 18.0).clamp(48.0, strip_w_dip - 16.0);
                        let ph = 20.0;
                        let px0 = (cx - pw * 0.5).clamp(8.0, (strip_w_dip - pw - 8.0).max(8.0));
                        let py0 = (cy_bot).clamp(6.0, (strip_h_dip - ph - 6.0).max(6.0));
                        let pr = rf(px0, py0, px0 + pw, py0 + ph);
                        let rr = D2D1_ROUNDED_RECT { rect: pr, radiusX: 10.0, radiusY: 10.0 };
                        bp.SetOpacity(ht);
                        bb.SetOpacity(ht);
                        bt.SetOpacity(ht);
                        dc.FillRoundedRectangle(&rr, bp);
                        dc.DrawRoundedRectangle(&rr, bb, 1.0, None);
                        let tw = comum::w(&tile.label);
                        dc.DrawText(&tw, tf, &rf(pr.left + 6.0, pr.top, pr.right - 6.0, pr.bottom), bt, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    }
                }
            }

            let _ = dc.EndDraw(None, None);
            let _ = ui_swap.Present(0, DXGI_PRESENT(0));
            dc.SetTarget(None);
        }
    }

    if let (Some(root), Some(dcomp)) = (&state.strip.root, &state.pipe.dcomp) {
        unsafe {
            let _ = root.SetOffsetX2(slide_px);
            let _ = dcomp.Commit();
        }
    }
    true
}

pub fn set_strip_offset(slide_px: f32) {
    let state = st();
    if let (Some(root), Some(dcomp)) = (&state.strip.root, &state.pipe.dcomp) {
        unsafe {
            let _ = root.SetOffsetX2(slide_px);
            let _ = dcomp.Commit();
        }
    }
}

pub fn free_strip_gpu() {
    let state = st();
    if let Some(dc) = ui::gpu() {
        unsafe {
            dc.SetTarget(None);
        }
    }
    state.strip = StripGpu::default();
}

unsafe extern "system" fn fly_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SM_FLY => {
            ui::frame_ack(h, WM_SM_FLY);
            tick_fly();
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}

fn ensure_fly_gpu(w: u32, h: u32) -> bool {
    if !ensure_pipeline() {
        return false;
    }
    let state = st();
    let (Some(dev), Some(factory), Some(dcomp)) = (state.pipe.dev.clone(), state.pipe.factory.clone(), state.pipe.dcomp.clone()) else {
        return false;
    };
    let f = &mut state.fly;
    unsafe {
        if !f.created {
            f.created = true;
            let hi = crate::shell::inst();
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(fly_proc),
                hInstance: hi,
                lpszClassName: w!("ShellPalcoFly"),
                ..Default::default()
            });
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT,
                w!("ShellPalcoFly"),
                w!(""),
                WS_POPUP,
                0,
                0,
                8,
                8,
                None,
                None,
                hi,
                None,
            )
            .unwrap_or_default();
            if hwnd.0.is_null() {
                return false;
            }
            apps::ours().push(hwnd);

            let Some(swap) = create_comp_swap(&factory, &dev, w, h) else { return false };
            let Ok(target) = dcomp.CreateTargetForHwnd(hwnd, true) else { return false };
            let Ok(root) = dcomp.CreateVisual() else { return false };
            if root.SetContent(&swap).is_err() || target.SetRoot(&root).is_err() || dcomp.Commit().is_err() {
                return false;
            }
            f.hwnd = hwnd;
            f.target = Some(target);
            f.root = Some(root);
            f.swap = Some(swap);
        }
        if f.hwnd.0.is_null() {
            return false;
        }
        if f.w != w || f.h != h || f.msaa_rtv.is_none() {
            f.msaa_rtv = None;
            f.msaa_tex = None;
            let Some(swap) = &f.swap else { return false };
            if swap.ResizeBuffers(2, w.max(1), h.max(1), DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0)).is_err() {
                return false;
            }
            let Some((mtex, mrtv)) = create_msaa_target(&dev, w.max(1), h.max(1), state.pipe.msaa_samples) else {
                return false;
            };
            f.msaa_tex = Some(mtex);
            f.msaa_rtv = Some(mrtv);
            f.w = w.max(1);
            f.h = h.max(1);
            let _ = dcomp.Commit();
        }
    }
    true
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn render_fly_frame() {
    let state = st();
    let (Some(rtv), Some(msaa_tex), Some(swap)) = (&state.fly.msaa_rtv, &state.fly.msaa_tex, &state.fly.swap) else {
        return;
    };
    let w = state.fly.w;
    let h = state.fly.h;
    let scale = state.fly.scale.max(0.5);
    let mon = state.fly.mon;
    let z_cam = 960.0 * scale;
    let margin = 28.0 * scale;
    let dark = ui::dark();

    bind_pipeline(&state.pipe, rtv, w, h);

    if state.fly.drag_mode {
        if let Some(d) = &state.drag {
            let tex = state.texs.get(&(d.hwnd.0 as isize));
            let cx = d.cx - mon.left as f32;
            let cy = d.cy - mon.top as f32;
            let cw = d.w * scale;
            let ch = d.h * scale;
            let verts = project_card_quad(cx, cy, cw, ch, margin, d.yaw, 0.0, w as f32, h as f32, z_cam);
            let consts = CardConsts {
                card_size: [cw, ch],
                radius: 10.0 * scale,
                alpha: 0.96,
                shadow_strength: 0.54,
                shadow_sigma: 16.0 * scale,
                shadow_drop: 10.0 * scale,
                brightness: 1.0,
                rim_alpha: if d.over_stage { 0.72 } else if dark { 0.30 } else { 0.45 },
                rim_color: if d.over_stage { [0.25, 0.62, 1.0] } else { [1.0, 1.0, 1.0] },
                use_tex: if tex.is_some() { 1.0 } else { 0.0 },
                fill_rgba: if dark { [0.18, 0.19, 0.22, 0.94] } else { [0.94, 0.95, 0.97, 0.94] },
                _pad: [0.0; 3],
            };
            draw_card_internal(&state.pipe, &verts, &consts, tex.map(|t| &t.srv));
        }
        resolve_and_present(&state.pipe, swap, msaa_tex);
        return;
    }

    // Outgoing cards first, then incoming cards on top
    for pass_incoming in [false, true] {
        for c in &state.fly.cards {
            if c.incoming != pass_incoming {
                continue;
            }
            let p = c.spring.value.clamp(0.0, 1.0);
            let arc = 4.0 * p * (1.0 - p);
            let l = lerp(c.from.left, c.to.left, p) + c.arc_x * scale * arc - mon.left as f32;
            let t = lerp(c.from.top, c.to.top, p) + c.arc_y * scale * arc - mon.top as f32;
            let r = lerp(c.from.right, c.to.right, p) + c.arc_x * scale * arc - mon.left as f32;
            let b = lerp(c.from.bottom, c.to.bottom, p) + c.arc_y * scale * arc - mon.top as f32;
            let cw = (r - l).max(8.0);
            let ch = (b - t).max(8.0);
            let cx = (l + r) * 0.5;
            let cy = (t + b) * 0.5;
            let yaw = lerp(c.from_yaw, c.to_yaw, p);
            let rad = lerp(c.from_r, c.to_r, p) * scale;
            let tex = state.texs.get(&(c.hwnd.0 as isize));

            let verts = project_card_quad(cx, cy, cw, ch, margin, yaw, 0.0, w as f32, h as f32, z_cam);
            let consts = CardConsts {
                card_size: [cw, ch],
                radius: rad,
                alpha: 1.0,
                shadow_strength: 0.44,
                shadow_sigma: 14.0 * scale,
                shadow_drop: 7.0 * scale,
                brightness: 1.0,
                rim_alpha: if dark { 0.22 } else { 0.35 },
                rim_color: [1.0, 1.0, 1.0],
                use_tex: if tex.is_some() { 1.0 } else { 0.0 },
                fill_rgba: if dark { [0.18, 0.19, 0.22, 0.92] } else { [0.94, 0.95, 0.97, 0.94] },
                _pad: [0.0; 3],
            };
            draw_card_internal(&state.pipe, &verts, &consts, tex.map(|t| &t.srv));
        }
    }

    resolve_and_present(&state.pipe, swap, msaa_tex);
}

pub fn start_fly(
    mon_rect: RECT,
    scale: f32,
    cards: Vec<FlyCard>,
    on_bring: fn(),
    on_done: fn(),
) -> bool {
    let wpx = (mon_rect.right - mon_rect.left).max(1) as u32;
    let hpx = (mon_rect.bottom - mon_rect.top).max(1) as u32;
    if cards.is_empty() || !ensure_fly_gpu(wpx, hpx) {
        return false;
    }

    {
        let f = &mut st().fly;
        f.active = true;
        f.drag_mode = false;
        f.brought = false;
        f.settle_frames = 0;
        f.t0 = anim::now();
        f.last_ms = f.t0;
        f.mon = mon_rect;
        f.scale = scale;
        f.cards = cards;
        f.on_bring = Some(on_bring);
        f.on_done = Some(on_done);
    }
    FLYING.store(true, Ordering::Relaxed);

    let hwnd = st().fly.hwnd;
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            mon_rect.left,
            mon_rect.top,
            mon_rect.right - mon_rect.left,
            mon_rect.bottom - mon_rect.top,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    render_fly_frame();
    ui::frame_clock(hwnd, WM_SM_FLY, true);
    true
}

fn tick_fly() {
    let f = &mut st().fly;
    if !f.active || f.drag_mode {
        return;
    }
    let now = anim::now();
    let dt = ((now - f.last_ms) / 1000.0).clamp(0.001, 0.05) as f32;
    f.last_ms = now;
    let mut all_settled = true;
    let mut in_p = 1.0f32;
    let mut has_in = false;
    for c in f.cards.iter_mut() {
        c.spring.step(dt);
        if !c.spring.is_settled() {
            all_settled = false;
        }
        if c.incoming {
            has_in = true;
            in_p = in_p.min(c.spring.value);
        }
    }

    let elapsed = anim::now() - f.t0;
    if !f.brought && (!has_in || in_p >= 0.82 || elapsed >= 290.0) {
        f.brought = true;
        if let Some(cb) = f.on_bring {
            cb();
        }
        unsafe {
            let _ = SetWindowPos(st().fly.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    render_fly_frame();

    let f = &mut st().fly;
    if elapsed >= FLY_TIMEOUT_MS {
        if !f.brought {
            f.brought = true;
            if let Some(cb) = f.on_bring {
                cb();
            }
        }
        finish_fly();
        return;
    }

    if all_settled && f.brought {
        f.settle_frames += 1;
        if f.settle_frames >= 2 {
            finish_fly();
        }
    }
}

pub fn finish_fly() {
    let hwnd = st().fly.hwnd;
    let on_done = st().fly.on_done.take();
    {
        let f = &mut st().fly;
        if !f.active && !f.drag_mode {
            return;
        }
        f.active = false;
        f.drag_mode = false;
        f.cards.clear();
        f.on_bring = None;
    }
    st().drag = None;
    FLYING.store(false, Ordering::Relaxed);
    if !hwnd.0.is_null() {
        ui::frame_clock(hwnd, WM_SM_FLY, false);
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
    if let Some(cb) = on_done {
        cb();
    }
}

pub fn update_drag_overlay(
    mon_rect: RECT,
    scale: f32,
    hwnd: HWND,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    yaw: f32,
    over_stage: bool,
) -> bool {
    let wpx = (mon_rect.right - mon_rect.left).max(1) as u32;
    let hpx = (mon_rect.bottom - mon_rect.top).max(1) as u32;
    if !ensure_fly_gpu(wpx, hpx) {
        return false;
    }
    let state = st();
    let was_drag = state.fly.drag_mode;
    state.fly.drag_mode = true;
    state.fly.active = false;
    state.fly.mon = mon_rect;
    state.fly.scale = scale;
    state.drag = Some(DragOverlay { hwnd, cx, cy, w, h, yaw, over_stage });

    if !was_drag {
        unsafe {
            let _ = SetWindowPos(
                state.fly.hwnd,
                HWND_TOPMOST,
                mon_rect.left,
                mon_rect.top,
                mon_rect.right - mon_rect.left,
                mon_rect.bottom - mon_rect.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
    render_fly_frame();
    true
}

pub fn end_drag_overlay() {
    let state = st();
    if !state.fly.drag_mode {
        return;
    }
    state.fly.drag_mode = false;
    state.drag = None;
    if !state.fly.hwnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(state.fly.hwnd, SW_HIDE);
        }
    }
}

pub fn free_all() {
    finish_fly();
    free_strip_gpu();
    let state = st();
    state.texs.clear();
    state.tf_label = None;
    state.shadow_brush = None;
    if !state.fly.hwnd.0.is_null() {
        let h = state.fly.hwnd;
        apps::ours().retain(|&x| x != h);
        unsafe {
            let _ = DestroyWindow(h);
        }
        state.fly = FlyGpu::default();
    }
}

#[cfg(test)]
mod palco_gpu_tests {
    use super::*;

    #[test]
    fn d3dcompiler_compiles_stage_manager_shaders() {
        assert_eq!(std::mem::size_of::<CardConsts>() % 16, 0);
        let vs = compile_hlsl(s!("vs\0"), s!("vs_4_0\0")).expect("VS shader compile");
        let ps = compile_hlsl(s!("ps\0"), s!("ps_4_0\0")).expect("PS shader compile");
        assert!(!vs.is_empty());
        assert!(!ps.is_empty());
    }

    #[test]
    fn perspective_tilt_left_vs_right_symmetry() {
        let q_left = project_card_quad(100.0, 200.0, 140.0, 96.0, 0.0, 24.0f32.to_radians(), 0.0, 204.0, 900.0, 720.0);
        // NDC y = clip_pos[1] / clip_pos[3]; top-left (0) vs bottom-left (2), top-right (1) vs bottom-right (3)
        let left_h = (q_left[0].clip_pos[1] / q_left[0].clip_pos[3]) - (q_left[2].clip_pos[1] / q_left[2].clip_pos[3]);
        let right_h = (q_left[1].clip_pos[1] / q_left[1].clip_pos[3]) - (q_left[3].clip_pos[1] / q_left[3].clip_pos[3]);
        assert!(left_h > right_h * 1.04, "left strip yaw>0 must make left edge taller: {left_h} vs {right_h}");

        let q_right = project_card_quad(100.0, 200.0, 140.0, 96.0, 0.0, (-24.0f32).to_radians(), 0.0, 204.0, 900.0, 720.0);
        let r_left_h = (q_right[0].clip_pos[1] / q_right[0].clip_pos[3]) - (q_right[2].clip_pos[1] / q_right[2].clip_pos[3]);
        let r_right_h = (q_right[1].clip_pos[1] / q_right[1].clip_pos[3]) - (q_right[3].clip_pos[1] / q_right[3].clip_pos[3]);
        assert!(r_right_h > r_left_h * 1.04, "right strip yaw<0 must mirror symmetrically: {r_right_h} vs {r_left_h}");
        assert!((left_h - r_right_h).abs() < 1e-4);
    }

    #[test]
    fn sm_spring_critically_damped_and_interruptible() {
        let mut s = SmSpring::at(0.0, 20.0);
        s.set_target(1.0);
        let mut prev = 0.0f32;
        for _ in 0..10 {
            let v = s.step(0.016);
            assert!(v >= prev && v <= 1.0001, "must converge monotonically without overshoot: {v}");
            prev = v;
        }
        assert!(s.velocity > 0.0);
        let vel_before = s.velocity;
        s.set_target(0.0);
        let next = s.step(0.004);
        assert!(vel_before > 0.0 && next > 0.0, "velocity preserved across mid-flight target reversal");
        for _ in 0..80 {
            s.step(0.016);
        }
        assert!(s.is_settled() && s.value == 0.0);
    }
}
