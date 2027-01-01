//! D3D11 4x MSAA + DirectComposition GPU Genie engine with SDF rounded corners & drop shadow.
//! Zero extra crate dependencies: loads `D3DCompile` dynamically from `d3dcompiler_47.dll`.

#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct3D::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::DirectComposition::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Dxgi::*;
use comum::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, dock, genio, log, ui};

const ROWS: usize = 64;
const T_GUARD: usize = 30;
const T_RELEASE: usize = 31;
const WM_GG_FRAME: u32 = WM_APP + 195;
const WM_GG_HIDE_CAP: u32 = WM_APP + 196;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Consts {
    size: [f32; 2],
    alpha: f32,
    radius: f32,
    win: [f32; 2],
    sigma: f32,
    shadow: f32,
    drop: f32,
    _pad: [f32; 3],
}

const SHADER: &str = r#"
cbuffer C : register(b0) {
    float2 size;
    float alpha;
    float radius;
    float2 win;
    float sigma;
    float shadow;
    float drop;
    float3 _pad;
};
struct V {
    float2 pos : POSITION;
    float2 uv  : TEXCOORD;
};
struct P {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD;
};
P vs(V v) {
    P o;
    o.pos = float4(v.pos.x / size.x * 2.0 - 1.0, 1.0 - v.pos.y / size.y * 2.0, 0.0, 1.0);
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
    float2 px = p.uv * win;
    float2 half_ = win * 0.5;
    float d = rbox(px - half_, half_, radius);
    float inside = saturate(0.5 - d / max(fwidth(d), 1e-4));
    float3 c = tex.Sample(smp, saturate(p.uv)).rgb;
    float sh = 0.0;
    if (shadow > 0.001) {
        float ds = rbox(px - half_ - float2(0.0, drop), half_, radius);
        sh = shadow * (0.5 - 0.5 * tanh(0.8 * ds / max(sigma, 1.0)));
    }
    return float4(c * inside, inside + (1.0 - inside) * sh) * alpha;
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

fn compile_hlsl(entry: PCSTR, target: PCSTR) -> std::result::Result<Vec<u8>, String> {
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

pub fn shadow_strength(p: f32, base_shadow: f32) -> f32 {
    let t = ((p - 0.65) / 0.35).clamp(0.0, 1.0);
    let fade = 1.0 - t * t * (3.0 - 2.0 * t);
    base_shadow * fade
}

pub fn build_mesh_vertices(
    p: f32,
    win_w: f32,
    win_h: f32,
    margin: f32,
    ov_left: f32,
    ov_top: f32,
    strip_fn: impl Fn(f32, f32, f32) -> (f32, f32, f32, f32),
) -> [Vertex; (ROWS + 1) * 2] {
    let mut verts = [Vertex { pos: [0.0; 2], uv: [0.0; 2] }; (ROWS + 1) * 2];
    let ww = win_w.max(1.0);
    let wh = win_h.max(1.0);
    let v_min = -margin / wh;
    let v_max = 1.0 + margin / wh;
    let (_, _, y0, _) = strip_fn(p, 0.0, 0.0);
    let (_, _, y1, _) = strip_fn(p, 1.0, 1.0);
    let span_y = (y1 - y0).max(1.0);
    for r in 0..=ROWS {
        let frac = r as f32 / ROWS as f32;
        let v_uv = v_min + (v_max - v_min) * frac;
        let v_clamped = v_uv.clamp(0.0, 1.0);
        let (l, rr, y_base, _) = strip_fn(p, v_clamped, v_clamped);
        let y = if v_uv < 0.0 {
            y0 + v_uv * span_y
        } else if v_uv > 1.0 {
            y1 + (v_uv - 1.0) * span_y
        } else {
            y_base
        };
        let sx = ((rr - l) / ww).clamp(0.02, 2.0);
        let m_x = margin * sx;
        let xl = l - m_x - ov_left;
        let xr = rr + m_x - ov_left;
        let yp = y - ov_top;
        let u_margin = margin / ww;
        verts[2 * r] = Vertex { pos: [xl, yp], uv: [-u_margin, v_uv] };
        verts[2 * r + 1] = Vertex { pos: [xr, yp], uv: [1.0 + u_margin, v_uv] };
    }
    verts
}

struct GpuState {
    hwnd: HWND,
    generation: u32,
    hide_gen: u32,
    duration: f32,
    raised: bool,
    ok: bool,
    active: bool,
    restore: bool,
    target_hwnd: HWND,
    t0: f64,
    ov_left: f32,
    ov_top: f32,
    ov_w: u32,
    ov_h: u32,
    win_w: f32,
    win_h: f32,
    corner_r: f32,
    margin: f32,
    shadow: f32,
    sigma: f32,
    drop: f32,
    ctx: Option<ID3D11DeviceContext>,
    dev: Option<ID3D11Device>,
    swap: Option<IDXGISwapChain1>,
    dcomp: Option<IDCompositionDevice>,
    dcomp_target: Option<IDCompositionTarget>,
    visual: Option<IDCompositionVisual>,
    vs: Option<ID3D11VertexShader>,
    ps: Option<ID3D11PixelShader>,
    layout: Option<ID3D11InputLayout>,
    vbuf: Option<ID3D11Buffer>,
    cbuf: Option<ID3D11Buffer>,
    sampler: Option<ID3D11SamplerState>,
    raster: Option<ID3D11RasterizerState>,
    blend: Option<ID3D11BlendState>,
    msaa_tex: Option<ID3D11Texture2D>,
    msaa_rtv: Option<ID3D11RenderTargetView>,
    msaa_supported: bool,
    msaa_samples: u32,
    tex_srv: Option<ID3D11ShaderResourceView>,
}

static GS: Global<Option<GpuState>> = Global::new(None);
static ACTIVE_FLAG: AtomicBool = AtomicBool::new(false);
static PREWARM_STARTED: AtomicBool = AtomicBool::new(false);
static SHADER_CACHE: std::sync::Mutex<Option<(Vec<u8>, Vec<u8>)>> = std::sync::Mutex::new(None);

fn get_or_compile_shaders_with<F>(
    cache: &std::sync::Mutex<Option<(Vec<u8>, Vec<u8>)>>,
    compile: F,
) -> std::result::Result<(Vec<u8>, Vec<u8>), String>
where
    F: FnOnce() -> std::result::Result<(Vec<u8>, Vec<u8>), String>,
{
    if let Some(hit) = cache.lock().unwrap().as_ref().cloned() {
        return Ok(hit);
    }
    let compiled = compile()?;
    let mut guard = cache.lock().unwrap();
    if let Some(hit) = guard.as_ref().cloned() {
        return Ok(hit);
    }
    *guard = Some(compiled.clone());
    Ok(compiled)
}

fn compiled_shaders() -> std::result::Result<(Vec<u8>, Vec<u8>), String> {
    get_or_compile_shaders_with(&SHADER_CACHE, || {
        let vs = compile_hlsl(s!("vs\0"), s!("vs_4_0\0"))?;
        let ps = compile_hlsl(s!("ps\0"), s!("ps_4_0\0"))?;
        Ok((vs, ps))
    })
}

pub fn prewarm_shaders() {
    if !PREWARM_STARTED.swap(true, Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("genio-gpu-prewarm".into()).spawn(|| {
            let _ = compiled_shaders();
        });
    }
}

fn gs() -> &'static mut GpuState {
    GS.get().get_or_insert_with(|| GpuState {
        hwnd: HWND::default(),
        generation: ui::gpu_geracao(),
        hide_gen: 0,
        duration: genio::DURATION,
        raised: false,
        ok: false,
        active: false,
        restore: false,
        target_hwnd: HWND::default(),
        t0: 0.0,
        ov_left: 0.0,
        ov_top: 0.0,
        ov_w: 8,
        ov_h: 8,
        win_w: 1.0,
        win_h: 1.0,
        corner_r: 8.0,
        margin: 28.0,
        shadow: 0.34,
        sigma: 14.0,
        drop: 8.0,
        ctx: None,
        dev: None,
        swap: None,
        dcomp: None,
        dcomp_target: None,
        visual: None,
        vs: None,
        ps: None,
        layout: None,
        vbuf: None,
        cbuf: None,
        sampler: None,
        raster: None,
        blend: None,
        msaa_tex: None,
        msaa_rtv: None,
        msaa_supported: false,
        msaa_samples: 1,
        tex_srv: None,
    })
}

unsafe extern "system" fn gpu_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER if w_.0 == T_GUARD => {
            watchdog();
            LRESULT(0)
        }
        WM_TIMER if w_.0 == T_RELEASE => {
            let _ = KillTimer(h, T_RELEASE);
            if !gs().active {
                release_targets();
            }
            LRESULT(0)
        }
        WM_GG_FRAME => {
            ui::frame_ack(h, WM_GG_FRAME);
            tick_frame();
            LRESULT(0)
        }
        WM_GG_HIDE_CAP => {
            if should_hide_cap_for_msg(gs().active, gs().hide_gen, w_.0) {
                genio::hide_cap();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}

fn reset() {
    let h = gs().hwnd;
    *GS.get() = None;
    if !h.0.is_null() {
        ui::frame_clock(h, WM_GG_FRAME, false);
        apps::ours().retain(|&v| v != h);
        unsafe { let _ = DestroyWindow(h); }
    }
}
fn release_targets() {
    let g = gs();
    g.msaa_rtv = None;
    g.msaa_tex = None;
    if let Some(swap) = &g.swap {
        unsafe { let _ = swap.ResizeBuffers(2, 8, 8, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0)); }
    }
}
fn ensure_init(hi: HINSTANCE) -> bool {
    if gs().generation != ui::gpu_geracao() {
        reset();
    }
    if gs().ok {
        return true;
    }
    if initialize(hi) {
        true
    } else {
        reset();
        false
    }
}
fn initialize(hi: HINSTANCE) -> bool {
    let g = gs();
    let Some(d3d) = ui::d3d() else { return false };
    unsafe {
        let Ok(ctx) = d3d.GetImmediateContext() else { return false };
        let Ok(dxgi) = d3d.cast::<IDXGIDevice>() else { return false };
        let Ok(adapter) = dxgi.GetAdapter() else { return false };
        let Ok(factory) = adapter.GetParent::<IDXGIFactory2>() else { return false };

        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(gpu_proc),
            hInstance: hi,
            lpszClassName: w!("ShellGenioGpu"),
            ..Default::default()
        });
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT,
            w!("ShellGenioGpu"),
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
        g.hwnd = hwnd;
        apps::ours().push(hwnd);

        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: 8,
            Height: 8,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            ..Default::default()
        };
        let Ok(swap) = factory.CreateSwapChainForComposition(&d3d, &desc, None) else { return false };
        let Ok(dcomp) = DCompositionCreateDevice::<_, IDCompositionDevice>(&dxgi) else { return false };
        let Ok(target) = dcomp.CreateTargetForHwnd(hwnd, true) else { return false };
        let Ok(visual) = dcomp.CreateVisual() else { return false };
        if visual.SetContent(&swap).is_err() || target.SetRoot(&visual).is_err() || dcomp.Commit().is_err() {
            return false;
        }

        let (vsb, psb) = match compiled_shaders() {
            Ok(pair) => pair,
            Err(e) => {
                log!("gênio_gpu: shader compile erro: {e}");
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
                Format: DXGI_FORMAT_R32G32_FLOAT,
                AlignedByteOffset: 0,
                InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
                ..Default::default()
            },
            D3D11_INPUT_ELEMENT_DESC {
                SemanticName: s!("TEXCOORD\0"),
                Format: DXGI_FORMAT_R32G32_FLOAT,
                AlignedByteOffset: 8,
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
                    ByteWidth: ((ROWS + 1) * 2 * std::mem::size_of::<Vertex>()) as u32,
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
                    ByteWidth: std::mem::size_of::<Consts>() as u32,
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
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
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
        g.msaa_supported = q4 > 0;
        if vs.is_none() || ps.is_none() || layout.is_none() || vbuf.is_none() || cbuf.is_none()
            || sampler.is_none() || raster.is_none() || blend.is_none()
        {
            return false;
        }
        g.dev = Some(d3d);
        g.ctx = Some(ctx);
        g.swap = Some(swap);
        g.dcomp = Some(dcomp);
        g.dcomp_target = Some(target);
        g.visual = Some(visual);
        g.vs = vs;
        g.ps = ps;
        g.layout = layout;
        g.vbuf = vbuf;
        g.cbuf = cbuf;
        g.sampler = sampler;
        g.raster = raster;
        g.blend = blend;
        g.ok = true;
    }
    log!("gênio_gpu: pronto (suporte a 4x MSAA: {})", gs().msaa_supported);
    true
}

// Two swap-chain buffers plus the offscreen target. Fall back to the
// compositor if even single sampling would exceed the overlay budget.
fn target_samples(w: u32, h: u32, supports_msaa: bool) -> Option<u32> {
    const BUDGET: u64 = 256 * 1024 * 1024;
    if !(8..=16384).contains(&w) || !(8..=16384).contains(&h) {
        return None;
    }
    let bytes = u64::from(w) * u64::from(h) * 4;
    if supports_msaa && bytes * 6 <= BUDGET {
        Some(4)
    } else if bytes * 3 <= BUDGET {
        Some(1)
    } else {
        None
    }
}

fn ensure_targets(w: u32, h: u32, samples: u32) -> bool {
    let g = gs();
    if g.ov_w == w && g.ov_h == h && g.msaa_samples == samples && g.msaa_rtv.is_some() {
        return true;
    }
    let (Some(dev), Some(swap)) = (&g.dev, &g.swap) else { return false };
    g.msaa_rtv = None;
    g.msaa_tex = None;
    unsafe {
        if swap.ResizeBuffers(2, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0)).is_err() {
            return false;
        }
        let mut tex = None;
        if dev
            .CreateTexture2D(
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
            .is_err()
        {
            return false;
        }
        let Some(tex) = tex else { return false };
        let mut rtv = None;
        if dev.CreateRenderTargetView(&tex, None, Some(&mut rtv)).is_err() {
            return false;
        }
        if rtv.is_none() { return false }
        g.msaa_samples = samples;
        g.msaa_tex = Some(tex);
        g.msaa_rtv = rtv;
        g.ov_w = w;
        g.ov_h = h;
        if let Some(dc) = &g.dcomp {
            if dc.Commit().is_err() { return false }
        }
    }
    true
}

fn upload_texture(w: u32, h: u32, px_bgra: &[u32]) -> bool {
    let g = gs();
    if !(4..=16384).contains(&w) || !(4..=16384).contains(&h) || (w as usize).checked_mul(h as usize) != Some(px_bgra.len()) {
        return false;
    }
    let Some(dev) = &g.dev else { return false };
    g.tex_srv = None;
    unsafe {
        let mut tex = None;
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: px_bgra.as_ptr() as *const c_void,
            SysMemPitch: w * 4,
            SysMemSlicePitch: 0,
        };
        if dev
            .CreateTexture2D(
                &D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_IMMUTABLE,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    ..Default::default()
                },
                Some(&data),
                Some(&mut tex),
            )
            .is_err()
        {
            return false;
        }
        let Some(tex) = tex else { return false };
        let mut srv = None;
        if dev.CreateShaderResourceView(&tex, None, Some(&mut srv)).is_err() {
            return false;
        }
        g.tex_srv = srv;
    }
    g.tex_srv.is_some()
}

fn handoff_opacity(p: f32, restored: bool) -> f32 {
    if !restored { return 1.0; }
    let t = (p / 0.08).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[test]
fn gpu_handoff_only_fades_the_last_part_of_a_successful_restore() {
    assert_eq!(handoff_opacity(0.0, false), 1.0);
    assert_eq!(handoff_opacity(0.10, true), 1.0);
    assert_eq!(handoff_opacity(0.04, true), 0.5);
    assert_eq!(handoff_opacity(0.0, true), 0.0);
}

fn render_at(p: f32) -> bool {
    let g = gs();
    let (Some(ctx), Some(swap), Some(rtv), Some(msaa_tex), Some(srv)) =
        (&g.ctx, &g.swap, &g.msaa_rtv, &g.msaa_tex, &g.tex_srv)
    else {
        return false;
    };
    // Side Dock: the mesh is built as if the Dock were at the bottom, then turned.
    let lado = genio::lado();
    let (mw, mh) = lado.medidas(g.win_w, g.win_h);
    let (ox, oy) = lado.origem(g.ov_left, g.ov_top);
    let mut verts = build_mesh_vertices(p, mw, mh, g.margin, ox, oy, |pp, v0, v1| {
        genio::strip_at(pp, v0, v1)
    });
    for v in &mut verts {
        *v = Vertex { pos: lado.ponto(v.pos), uv: lado.uv(v.uv) };
    }
    let consts = Consts {
        size: [g.ov_w as f32, g.ov_h as f32],
        // Fade the shadow with the image, only once there is a window
        // underneath. The target can still be iconic after real_back().
        alpha: genio::genie_fade(p) * handoff_opacity(p,
            g.restore && g.raised && p < 0.08 && unsafe {
                IsWindowVisible(g.target_hwnd).as_bool() && !IsIconic(g.target_hwnd).as_bool()
            }),
        radius: g.corner_r,
        win: [g.win_w, g.win_h],
        sigma: g.sigma,
        shadow: shadow_strength(p, g.shadow),
        drop: g.drop,
        _pad: [0.0; 3],
    };

    unsafe {
        if let Some(vbuf) = &g.vbuf {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if ctx.Map(vbuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                std::ptr::copy_nonoverlapping(verts.as_ptr(), m.pData as *mut Vertex, verts.len());
                ctx.Unmap(vbuf, 0);
            } else { return false; }
        } else { return false; }
        if let Some(cbuf) = &g.cbuf {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            if ctx.Map(cbuf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
                *(m.pData as *mut Consts) = consts;
                ctx.Unmap(cbuf, 0);
            } else { return false; }
        } else { return false; }
        let clear = [0.0f32; 4];
        ctx.ClearRenderTargetView(rtv, &clear);
        ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: g.ov_w as f32,
            Height: g.ov_h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        ctx.RSSetViewports(Some(&[vp]));
        if let Some(rs) = &g.raster {
            ctx.RSSetState(rs);
        }
        if let Some(bs) = &g.blend {
            ctx.OMSetBlendState(bs, Some(&[0.0; 4]), 0xFFFF_FFFF);
        }
        ctx.IASetInputLayout(g.layout.as_ref());
        ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        let stride = std::mem::size_of::<Vertex>() as u32;
        let offset = 0u32;
        ctx.IASetVertexBuffers(0, 1, Some(&g.vbuf), Some(&stride), Some(&offset));
        ctx.VSSetShader(g.vs.as_ref(), None);
        ctx.VSSetConstantBuffers(0, Some(&[g.cbuf.clone()]));
        ctx.PSSetShader(g.ps.as_ref(), None);
        ctx.PSSetConstantBuffers(0, Some(&[g.cbuf.clone()]));
        ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
        ctx.PSSetSamplers(0, Some(&[g.sampler.clone()]));
        ctx.Draw(verts.len() as u32, 0);
        ctx.PSSetShaderResources(0, Some(&[None]));
        ctx.OMSetRenderTargets(None, None);

        if let Ok(back) = swap.GetBuffer::<ID3D11Texture2D>(0) {
            if g.msaa_samples > 1 {
                ctx.ResolveSubresource(&back, 0, msaa_tex, 0, DXGI_FORMAT_B8G8R8A8_UNORM);
            } else {
                ctx.CopyResource(&back, msaa_tex);
            }
        } else {
            return false;
        }
        swap.Present(0, DXGI_PRESENT(0)).is_ok()
    }
}

fn transition_duration(speed: f32) -> f32 {
    genio::DURATION * speed
}

// Mark the crossing before restoring the window, which can dispatch messages.
fn advance(elapsed: f32, duration: f32, restore: bool, raised: &mut bool) -> (f32, bool) {
    let u = (elapsed / duration).clamp(0.0, 1.0);
    let raise = restore && !*raised && u >= 0.45;
    *raised |= raise;
    (u, raise)
}

fn tick_frame() {
    let g = gs();
    if !g.active {
        return;
    }
    let elapsed = ((anim::now() - g.t0) / 1000.0) as f32;
    let (u, raise) = advance(elapsed, g.duration, g.restore, &mut g.raised);
    // strip_at already applies the two-phase Genie curve.
    let p = if g.restore { 1.0 - u } else { u };
    if raise {
        genio::real_back();
        unsafe {
            let _ = SetWindowPos(g.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        dock::raise();
    }
    if !render_at(p) {
        finish();
        reset();
    } else if u >= 1.0 {
        finish();
    }
}

pub fn busy(h: HWND) -> bool {
    ACTIVE_FLAG.load(Ordering::Relaxed) && gs().target_hwnd == h
}

pub fn phase(h: HWND) -> i32 {
    if busy(h) {
        if gs().restore { 2 } else { 1 }
    } else {
        0
    }
}

pub fn is_active() -> bool {
    ACTIVE_FLAG.load(Ordering::Relaxed)
}

pub fn watchdog() {
    let g = gs();
    if g.active && anim::now() - g.t0 > f64::from(g.duration) * 1000.0 + 500.0 {
        finish();
    }
}
pub fn finish() {
    let g = gs();
    if !g.active {
        return;
    }
    g.active = false;
    g.hide_gen = g.hide_gen.wrapping_add(1);
    ACTIVE_FLAG.store(false, Ordering::Relaxed);
    ui::frame_clock(g.hwnd, WM_GG_FRAME, false);
    let release_now = unsafe {
        let _ = KillTimer(g.hwnd, T_GUARD);
        let _ = ShowWindow(g.hwnd, SW_HIDE);
        SetTimer(g.hwnd, T_RELEASE, 2000, None) == 0
    };
    g.tex_srv = None;
    if release_now { release_targets(); }
    genio::hide_cap();
    genio::end_common();
}

fn should_hide_cap_for_msg(active: bool, current_gen: u32, msg_gen: usize) -> bool {
    active && msg_gen == current_gen as usize
}

pub fn prepare_for_capture(hi: HINSTANCE, ov_rect: RECT) -> bool {
    if ACTIVE_FLAG.load(Ordering::Relaxed) {
        finish();
    }
    if !ensure_init(hi) {
        return false;
    }
    let ov_w = ov_rect.right.saturating_sub(ov_rect.left) as u32;
    let ov_h = ov_rect.bottom.saturating_sub(ov_rect.top) as u32;
    target_samples(ov_w, ov_h, gs().msaa_supported).is_some()
}

pub fn start_with_capture(hi: HINSTANCE, target_h: HWND, ov_rect: RECT, restore: bool, px: Vec<u32>, w: i32, h: i32, radius: f32) -> bool {
    if ACTIVE_FLAG.load(Ordering::Relaxed) {
        finish();
    }
    if !ensure_init(hi) {
        return false;
    }
    let ov_w = ov_rect.right.saturating_sub(ov_rect.left) as u32;
    let ov_h = ov_rect.bottom.saturating_sub(ov_rect.top) as u32;
    let Some(samples) = target_samples(ov_w, ov_h, gs().msaa_supported) else { return false };
    if !ensure_targets(ov_w, ov_h, samples) || !upload_texture(w as u32, h as u32, &px) {
        genio::hide_cap();
        reset();
        return false;
    }
    let g = gs();
    g.raised = false;
    g.duration = transition_duration(anim::velocidade());
    g.restore = restore;
    g.target_hwnd = target_h;
    g.ov_left = ov_rect.left as f32;
    g.ov_top = ov_rect.top as f32;
    g.win_w = w as f32;
    g.win_h = h as f32;
    g.corner_r = radius;
    g.shadow = if radius > 0.0 { 0.34 } else { 0.0 };
    if !render_at(if restore { 1.0 } else { 0.0 }) {
        genio::hide_cap();
        reset();
        return false;
    }
    let g = gs();
    g.t0 = anim::now();
    unsafe {
        let _ = KillTimer(g.hwnd, T_RELEASE);
        if SetTimer(g.hwnd, T_GUARD, 250, None) == 0
            || SetWindowPos(g.hwnd, HWND_TOPMOST, ov_rect.left, ov_rect.top, ov_w as i32, ov_h as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW).is_err()
        {
            genio::hide_cap();
            reset();
            return false;
        }
    }
    g.active = true;
    ACTIVE_FLAG.store(true, Ordering::Relaxed);
    dock::raise();
    if !restore {
        g.hide_gen = g.hide_gen.wrapping_add(1);
        genio::schedule_async_flush_post(g.hwnd, WM_GG_HIDE_CAP, g.hide_gen);
    }
    ui::frame_clock(g.hwnd, WM_GG_FRAME, true);
    dock::update();
    true
}

pub fn start(hi: HINSTANCE, target_h: HWND, ov_rect: RECT, restore: bool) -> bool {
    if !prepare_for_capture(hi, ov_rect) {
        return false;
    }
    let Some((px, w, h, radius)) = genio::capture_raw(target_h, !restore) else {
        return false;
    };
    start_with_capture(hi, target_h, ov_rect, restore, px, w, h, radius)
}

#[cfg(test)]
mod genio_gpu_tests {
    use super::*;

    #[test]
    fn restore_raises_once_even_when_frames_skip_or_repeat() {
        for speed in [0.5, 1.0, 2.0] {
            let duration = transition_duration(speed);
            assert!((duration - 0.52 * speed).abs() < 1e-6);
            for restore in [true, false] {
                let mut raised = false;
                for t in [0.0, 0.44, 0.6, 0.6, 0.8, 1.2] {
                    let prior = raised;
                    let (u, raise) = advance(t * duration, duration, restore, &mut raised);
                    assert_eq!(raise, restore && !prior && t >= 0.45);
                    assert!((u - t.min(1.0)).abs() < 1e-6);
                }
                assert_eq!(raised, restore);
            }
        }
    }

    #[test]
    fn window_fades_only_at_the_end_of_the_funnel() {
        assert_eq!(genio::genie_fade(0.88), 1.0);
        assert!((genio::genie_fade(0.94) - 0.5).abs() < 1e-5);
        assert_eq!(genio::genie_fade(1.0), 0.0);
    }

    #[test]
    fn overlay_budget_includes_both_swap_buffers_and_render_target() {
        assert_eq!(target_samples(3840, 2160, true), Some(4));
        assert_eq!(target_samples(3840, 2160, false), Some(1));
        assert_eq!(target_samples(7680, 2160, true), Some(1));
        assert_eq!(target_samples(7680, 4320, true), None);
        assert_eq!(target_samples(u32::MAX, u32::MAX, false), None);
    }

    #[test]
    fn d3dcompiler_compiles_vs_and_ps_cleanly() {
        let vs = compile_hlsl(s!("vs\0"), s!("vs_4_0\0"));
        assert!(vs.is_ok(), "VS compile failed: {:?}", vs.err());
        assert!(!vs.unwrap().is_empty());

        let ps = compile_hlsl(s!("ps\0"), s!("ps_4_0\0"));
        assert!(ps.is_ok(), "PS compile failed: {:?}", ps.err());
        assert!(!ps.unwrap().is_empty());
    }

    #[test]
    fn build_mesh_vertices_expand_margin_uvs_and_stay_finite() {
        let verts = build_mesh_vertices(0.35, 800.0, 600.0, 28.0, 0.0, 0.0, |p, v0, _| {
            let y = 100.0 + v0 * 600.0;
            let inset = p * 80.0 * v0;
            (200.0 + inset, 1000.0 - inset, y, y)
        });
        assert_eq!(verts.len(), (ROWS + 1) * 2);
        assert!(verts.first().unwrap().uv[1] < 0.0);
        assert!(verts.last().unwrap().uv[1] > 1.0);
        assert!(verts.iter().all(|v| v.pos[0].is_finite() && v.pos[1].is_finite()));
    }

    #[test]
    fn shadow_strength_fades_into_dock_slot() {
        assert!((shadow_strength(0.0, 0.34) - 0.34).abs() < 1e-6);
        assert!((shadow_strength(0.65, 0.34) - 0.34).abs() < 1e-6);
        assert!(shadow_strength(0.85, 0.34) < 0.20);
        assert!(shadow_strength(1.0, 0.34).abs() < 1e-6);
    }

    #[test]
    fn stale_hide_cap_generation_is_ignored() {
        assert!(should_hide_cap_for_msg(true, 7, 7));
        assert!(!should_hide_cap_for_msg(false, 7, 7));
        assert!(!should_hide_cap_for_msg(true, 7, 6));
    }

    #[test]
    fn compiled_shaders_are_cached_and_reused() {
        let cache = std::sync::Mutex::new(None);
        let calls = std::cell::Cell::new(0usize);
        let first = get_or_compile_shaders_with(&cache, || {
            calls.set(calls.get() + 1);
            Ok((vec![1, 2, 3], vec![4, 5, 6]))
        })
        .unwrap();
        let second = get_or_compile_shaders_with(&cache, || {
            calls.set(calls.get() + 1);
            Ok((vec![9], vec![9]))
        })
        .unwrap();
        assert_eq!(calls.get(), 1);
        assert_eq!(first, second);
    }

    #[test]
    fn transient_shader_failure_is_not_latched() {
        let cache = std::sync::Mutex::new(None);
        let err = get_or_compile_shaders_with(&cache, || Err("transient".to_string()));
        assert!(err.is_err());
        assert!(cache.lock().unwrap().is_none());
        let ok = get_or_compile_shaders_with(&cache, || Ok((vec![7], vec![8]))).unwrap();
        assert_eq!(ok, (vec![7], vec![8]));
    }
}
