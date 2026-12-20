//! ui.cpp (+ comum\gpu.h e docicone.h): desenho comum do Shell. Direct2D numa DIB de 32 bits com UpdateLayeredWindow
//! (Surface), Direct2D + DirectComposition na GPU (GpuSurface, um dispositivo para o processo todo), o relógio de
//! quadros (DwmFlush), o acrílico, fontes, o estilo dos ícones do macOS 26 (Escuro, Transparente, Tingido) e as
//! imagens do shell (ícones, miniaturas, PNGs do pacote, fotos com EXIF).
//!
//! Modo foto (--foto): não há janela nem GPU; `gpu()` devolve o contexto de um bitmap WIC e GpuBegin/Begin desenham
//! nele no lugar da janela (`foto_pos` diz onde ela estaria na tela).
#![allow(dead_code)]

use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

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
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{log, shell};

pub static FAMILY: Global<String> = Global::new(String::new());
pub static ICON_FAMILY: Global<String> = Global::new(String::new());
pub fn family() -> String {
    FAMILY.get().clone()
}
pub fn icon_family() -> String {
    ICON_FAMILY.get().clone()
}
pub fn d2d() -> &'static ID2D1Factory {
    app2d::d2d()
}
pub fn dw() -> &'static IDWriteFactory {
    app2d::dw()
}
fn has_family(name: &str) -> bool {
    app2d::has_font(name)
}
pub fn init() -> bool {
    if !app2d::init() {
        return false;
    }
    // issue #283: no tema Mac OS X (Leopard) todo o texto é em Lucida (a Lucida Sans Unicode do Windows), não a SF
    // System 1: a fonte de traço reto do tema (comum::tema::FONTE_SYSTEM1) em todo o texto do Shell
    let primeira = if comum::semaforo::system1() { comum::tema::FONTE_SYSTEM1 } else if comum::semaforo::leopard() { "Lucida Sans Unicode" } else { "SF Pro Text" };
    *FAMILY.get() = [primeira, "SF Pro Text", "Inter", "Segoe UI Variable Text", "Segoe UI"].iter().find(|f| has_family(f)).unwrap_or(&"Segoe UI").to_string();
    *ICON_FAMILY.get() = if has_family("Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" }.into();
    log!("fonte: {}, ícones: {}", family(), icon_family());
    // fontes carregadas numa thread: o DirectWrite abre o arquivo de cada fonte no primeiro texto desenhado com ela
    let (fam, ic) = (family(), icon_family());
    std::thread::spawn(move || unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        let t0 = GetTickCount();
        let Ok(dwf) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else { return };
        for f in [fam.as_str(), ic.as_str(), "SF Pro Display", "SF Pro Rounded", "Segoe UI"] {
            for wt in [DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_WEIGHT_BOLD] {
                let Some(tf) = cjk::format(&dwf, f, wt, DWRITE_FONT_STYLE_NORMAL, 13.0, "") else { continue };
                let txt = w("Ag 0123 \u{E7B8}\u{E8C8}\u{E73E}\u{E7C3}");
                if let Ok(tl) = dwf.CreateTextLayout(&txt, &tf, 400.0, 40.0) {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    let _ = tl.GetMetrics(&mut m);
                }
                if f == ic {
                    break; // ícones: um peso basta
                }
            }
        }
        log!("fontes: carregadas em {} ms (fora da interface)", GetTickCount() - t0);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
    });
    true
}
/// tema escuro do Windows, relido só quando a chave muda (aviso do Registro)
fn tema_do_windows_escuro() -> bool {
    struct T {
        k: isize,
        mudou: isize,
        pronto: bool,
        escuro: bool,
    }
    static ST: Mutex<Option<T>> = Mutex::new(None);
    unsafe {
        let mut g = ST.lock().unwrap();
        if let Some(t) = g.as_ref() {
            if t.pronto && (t.mudou == 0 || WaitForSingleObject(HANDLE(t.mudou as *mut c_void), 0) != WAIT_OBJECT_0) {
                return t.escuro;
            }
        }
        if g.is_none() {
            let mut k = HKEY::default();
            let ok = RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), 0, KEY_QUERY_VALUE | KEY_NOTIFY, &mut k).is_ok();
            let mudou = if ok { CreateEventW(None, false, false, PCWSTR::null()).unwrap_or_default() } else { HANDLE::default() };
            *g = Some(T { k: if ok { k.0 as isize } else { 0 }, mudou: mudou.0 as isize, pronto: false, escuro: false });
        }
        let t = g.as_mut().unwrap();
        if t.k != 0 {
            let k = HKEY(t.k as *mut c_void);
            if t.mudou != 0 {
                let _ = RegNotifyChangeKeyValue(k, false, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC, HANDLE(t.mudou as *mut c_void), true);
            }
            let (mut v, mut cb) = (1u32, 4u32);
            let _ = RegGetValueW(k, PCWSTR::null(), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut c_void), Some(&mut cb));
            t.escuro = v == 0;
        }
        t.pronto = true;
        t.escuro
    }
}
/// ajuste "tema": auto (segue o Windows), claro ou escuro
pub fn dark() -> bool {
    if crate::liquid::system1() {
        return false; // System 1: 1 bit, preto no branco (o Mac de 1984 não tinha modo escuro)
    }
    match shell::setting("tema", "auto").as_str() {
        "claro" => false,
        "escuro" => true,
        _ => tema_do_windows_escuro(),
    }
}
pub fn scale(h: HWND) -> f32 {
    if h.0.is_null() {
        return foto_scale();
    }
    unsafe { GetDpiForWindow(h) as f32 / 96.0 }
}
/// Retângulo do monitor sob o cursor, em pixels do desktop virtual.
pub(crate) fn cursor_monitor_rect() -> RECT {
    unsafe {
        let mut pt = POINT::default();
        let monitor = if GetCursorPos(&mut pt).is_ok() {
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)
        };
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        info.rcMonitor
    }
}

/// a escala de um monitor. Um painel que vai abrir em outro monitor mede o tamanho por ela: a da janela ainda é a do
/// monitor antigo (Discord: no monitor de 200 % o Spotlight e os alertas abriam cortados na 1ª vez)
pub fn scale_mon(hm: HMONITOR) -> f32 {
    use comum::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    let (mut dx, mut dy) = (0u32, 0u32);
    unsafe {
        if !hm.is_invalid() && GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 {
            return dx as f32 / 96.0;
        }
        comum::windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0
    }
}
// ---------------------------------------------------------------------------
// modo foto: um bitmap WIC no lugar da tela
pub struct Foto {
    pub dc: ID2D1DeviceContext,
    pub bmp: IWICBitmap,
    pub scale: f32,
}
static FOTO: Global<Option<Foto>> = Global::new(None);
pub fn foto() -> Option<&'static Foto> {
    FOTO.get().as_ref()
}
pub fn em_foto() -> bool {
    FOTO.get().is_some()
}
pub fn foto_scale() -> f32 {
    foto().map(|f| f.scale).unwrap_or(1.0)
}
/// cria a "tela" da foto: w × h pixels, desenho a scale × 96 dpi
pub fn foto_begin(wpx: u32, hpx: u32, scale: f32) -> Result<()> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bmp = wic.CreateBitmap(wpx, hpx, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        let rt = d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
        let dc: ID2D1DeviceContext = rt.cast()?;
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        dc.BeginDraw();
        dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        *FOTO.get() = Some(Foto { dc, bmp, scale });
    }
    Ok(())
}
pub fn foto_end(caminho: &str) -> Result<()> {
    let f = FOTO.get().take().ok_or(Error::from(E_FAIL))?;
    unsafe {
        f.dc.EndDraw(None, None)?;
    }
    app2d::salvar_png(&f.bmp, caminho)
}
/// posiciona o desenho de uma janela na foto: origem (px de tela) e escala
unsafe fn foto_place(dc: &ID2D1DeviceContext, x: f32, y: f32, scale: f32) {
    dc.SetDpi(96.0, 96.0);
    dc.SetTransform(&mat::mul(&mat::scale(scale, scale, 0.0, 0.0), &mat::trans(x, y)));
}
// ---------------------------------------------------------------------------
// Surface: Direct2D em DIB (alfa preservado) + UpdateLayeredWindow
#[derive(Default)]
pub struct Surface {
    pub hwnd: HWND,
    pub mem: HDC,
    pub dib: HBITMAP,
    pub bits: *mut c_void,
    pub w: i32,
    pub h: i32,
    pub rt: Option<ID2D1DCRenderTarget>,
    pub scale: f32,
    /// modo foto: onde a janela estaria (px de tela)
    pub foto_pos: (f32, f32),
}
pub fn begin(s: &mut Surface, w: i32, h: i32, scale: f32) -> Option<ID2D1RenderTarget> {
    let (w, h) = (w.max(1), h.max(1));
    unsafe {
        if let Some(f) = foto() {
            s.w = w;
            s.h = h;
            s.scale = scale;
            foto_place(&f.dc, s.foto_pos.0, s.foto_pos.1, scale);
            return f.dc.cast().ok();
        }
        if s.w != w || s.h != h || s.mem.is_invalid() {
            s.rt = None;
            if !s.dib.is_invalid() {
                let _ = DeleteObject(s.dib);
            }
            if s.mem.is_invalid() {
                s.mem = CreateCompatibleDC(None);
            }
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
            s.dib = CreateDIBSection(s.mem, &bi, DIB_RGB_COLORS, &mut s.bits, None, 0).unwrap_or_default();
            SelectObject(s.mem, s.dib);
            s.w = w;
            s.h = h;
        }
        if s.rt.is_none() {
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let rt = d2d().CreateDCRenderTarget(&props).ok()?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            s.rt = Some(rt);
        }
        s.scale = scale;
        let rt = s.rt.clone()?;
        let rc = RECT { left: 0, top: 0, right: w, bottom: h };
        rt.BindDC(s.mem, &rc).ok()?;
        rt.SetDpi(96.0 * scale, 96.0 * scale);
        rt.BeginDraw();
        rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        Some(rt.into())
    }
}
/// layered = UpdateLayeredWindow (alfa por pixel, partes vazias deixam o clique passar); senão BitBlt
pub fn end(s: &mut Surface, layered: bool, pos: POINT) {
    unsafe {
        if let Some(f) = foto() {
            f.dc.SetTransform(&mat::ident());
            return;
        }
        let Some(rt) = s.rt.clone() else { return };
        if rt.EndDraw(None, None).is_err() {
            s.rt = None;
            return;
        }
        if comum::semaforo::system1() && !s.bits.is_null() {
            // System 1: a superfície em 1 bit antes de ir para a tela
            comum::tema::limiar_1bit(std::slice::from_raw_parts_mut(s.bits as *mut u8, (s.w.max(0) * s.h.max(0) * 4) as usize), s.w.max(1) as usize);
        }
        if layered {
            let sz = SIZE { cx: s.w, cy: s.h };
            let src = POINT::default();
            let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(s.hwnd, None, Some(&pos), Some(&sz), s.mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
        } else {
            let dc = GetDC(s.hwnd);
            let _ = BitBlt(dc, 0, 0, s.w, s.h, s.mem, 0, 0, SRCCOPY);
            ReleaseDC(s.hwnd, dc);
        }
    }
}
pub fn free(s: &mut Surface) {
    unsafe {
        s.rt = None;
        if !s.dib.is_invalid() {
            let _ = DeleteObject(s.dib);
        }
        if !s.mem.is_invalid() {
            let _ = DeleteDC(s.mem);
        }
    }
    let h = s.hwnd;
    *s = Surface { hwnd: h, ..Default::default() };
}
// ---------------------------------------------------------------------------
// GPU: um dispositivo para o processo todo; cada janela tem sua swap chain na composição
struct Gpu {
    d3d: ID3D11Device,
    dxgi: IDXGIDevice,
    dc: ID2D1DeviceContext,
    dcomp: IDCompositionDevice,
}
static GPU: Global<Option<Gpu>> = Global::new(None);
/// o adaptador que liga o monitor principal (o mesmo do DWM): num notebook híbrido o "padrão" pode ser a placa dedicada
/// e cada quadro atravessava as duas (issue #33)
unsafe fn adaptador_da_tela() -> Option<IDXGIAdapter> {
    #[repr(C)]
    struct AbrirPorNome {
        device_name: [u16; 32],
        h_adapter: u32,
        luid: LUID,
        vid_pn_source_id: u32,
    }
    #[repr(C)]
    struct Fechar {
        h_adapter: u32,
    }
    let gdi = GetModuleHandleW(w!("gdi32.dll")).ok()?;
    let abrir: unsafe extern "system" fn(*mut AbrirPorNome) -> i32 = std::mem::transmute(GetProcAddress(gdi, s!("D3DKMTOpenAdapterFromGdiDisplayName"))?);
    let fechar = GetProcAddress(gdi, s!("D3DKMTCloseAdapter"));
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
        return None;
    }
    let mut a = AbrirPorNome { device_name: [0; 32], h_adapter: 0, luid: LUID::default(), vid_pn_source_id: 0 };
    a.device_name.copy_from_slice(&mi.szDevice);
    if abrir(&mut a) != 0 {
        return None;
    }
    if let Some(f) = fechar {
        let f: unsafe extern "system" fn(*mut Fechar) -> i32 = std::mem::transmute(f);
        let mut x = Fechar { h_adapter: a.h_adapter };
        f(&mut x);
    }
    let f4: IDXGIFactory4 = CreateDXGIFactory1().ok()?;
    f4.EnumAdapterByLuid(a.luid).ok()
}
unsafe fn nome_do_adaptador(dev: &ID3D11Device) -> String {
    let Ok(dx) = dev.cast::<IDXGIDevice>() else { return String::new() };
    let Ok(ad) = dx.GetAdapter() else { return String::new() };
    ad.GetDesc().map(|d| from_w(&d.Description)).unwrap_or_default()
}
fn gpu_init() -> Option<&'static Gpu> {
    if GPU.get().is_some() {
        return GPU.get().as_ref();
    }
    unsafe {
        // o dispositivo do processo, se os menus ou o vidro real já criaram (comum::gpu: um só, ~32 MB do driver cada)
        let mut d3d: Option<ID3D11Device> = comum::gpu::compartilhado();
        let mut na_tela = d3d.is_some();
        if d3d.is_some() {
        } else if let Some(ad) = adaptador_da_tela() {
            na_tela = D3D11CreateDevice(&ad, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None).is_ok();
        }
        if d3d.is_none() {
            let _ = D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None);
        }
        if d3d.is_none() {
            let _ = D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None);
        }
        let Some(d3d) = d3d else {
            log!("erro: D3D11");
            return None;
        };
        let d3d = comum::gpu::compartilhar(d3d);
        log!("GPU: interface em {}{}", nome_do_adaptador(&d3d), if na_tela { " (a placa da tela)" } else { " (padrão)" });
        let dxgi: IDXGIDevice = d3d.cast().ok()?;
        // a captura de janelas escreve quadros neste dispositivo de outras threads
        if let Ok(mt) = d3d.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        // a MESMA fábrica do ui::d2d(): as geometrias e os traços (ilha, Central, Dock...) saem dela, e o D2D recusa
        // no EndDraw (D2DERR_WRONG_FACTORY 88990012) o que veio de outra fábrica; só cria uma nova se não der o cast
        let f1: ID2D1Factory1 = match d2d().cast::<ID2D1Factory1>() {
            Ok(f) => f,
            Err(_) => D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?,
        };
        let dev = f1.CreateDevice(&dxgi).ok()?;
        let dc = dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE).ok()?;
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi).ok()?;
        *GPU.get() = Some(Gpu { d3d, dxgi, dc, dcomp });
    }
    GPU.get().as_ref()
}
/// contexto compartilhado (bitmaps criados nele valem para todas as superfícies); na foto, o do bitmap da foto
pub fn gpu() -> Option<ID2D1DeviceContext> {
    if let Some(f) = foto() {
        return Some(f.dc.clone());
    }
    gpu_init().map(|g| g.dc.clone())
}
pub fn comp() -> Option<IDCompositionDevice> {
    if em_foto() {
        return None;
    }
    gpu_init().map(|g| g.dcomp.clone())
}
pub fn d3d() -> Option<ID3D11Device> {
    if em_foto() {
        return None;
    }
    gpu_init().map(|g| g.d3d.clone())
}
#[derive(Default)]
pub struct GpuSurface {
    pub hwnd: HWND,
    pub swap: Option<IDXGISwapChain1>,
    pub target: Option<IDCompositionTarget>,
    pub visual: Option<IDCompositionVisual>,
    pub back: Option<ID2D1Bitmap1>,
    pub w: i32,
    pub h: i32,
    /// modo foto: onde a janela estaria (px de tela)
    pub foto_pos: (f32, f32),
    /// geração do dispositivo em que a swap chain foi criada (muda quando o dispositivo é recriado)
    pub ger: u32,
    /// quadros seguidos desta superfície em erro: o contador geral zera quando OUTRA superfície desenha, e uma que
    /// ficou presa a um recurso do dispositivo morto nunca chegaria aos 30 do abort
    pub falhas: u32,
    /// System 1: o alvo de verdade enquanto o quadro é desenhado à parte (comum::tema::um_bit_comeca)
    pub alvo_1bit: Option<ID2D1Image>,
}
unsafe fn bind_back(s: &mut GpuSurface, dc: &ID2D1DeviceContext) {
    let Some(sw) = &s.swap else { return };
    let Ok(surf) = sw.GetBuffer::<IDXGISurface>(0) else { return };
    let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, colorContext: std::mem::ManuallyDrop::new(None) };
    s.back = dc.CreateBitmapFromDxgiSurface(&surf, Some(&props)).ok();
}
/// já limpo e com BeginDraw
pub fn gpu_begin(s: &mut GpuSurface, w: i32, h: i32, scale: f32) -> Option<ID2D1DeviceContext> {
    let (w, h) = (w.max(1), h.max(1));
    unsafe {
        if let Some(f) = foto() {
            s.w = w;
            s.h = h;
            foto_place(&f.dc, s.foto_pos.0, s.foto_pos.1, scale);
            return Some(f.dc.clone());
        }
        diag::quadro_comeca();
        let g = gpu_init()?;
        let ger = GPU_GER.load(Ordering::Relaxed);
        if s.ger != ger {
            // o dispositivo foi recriado: a swap chain, o alvo e o bitmap pertencem ao morto
            s.swap = None;
            s.target = None;
            s.visual = None;
            s.back = None;
            s.ger = ger;
        }
        if s.swap.is_none() {
            let fac: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).ok()?;
            let d = DXGI_SWAP_CHAIN_DESC1 {
                Width: w as u32,
                Height: h as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let sw = match fac.CreateSwapChainForComposition(&g.d3d, &d, None) {
                Ok(sw) => sw,
                Err(e) => {
                    log!("erro: swap chain {:08X}", e.code().0 as u32);
                    return None;
                }
            };
            let target = g.dcomp.CreateTargetForHwnd(s.hwnd, true).ok()?;
            let visual = g.dcomp.CreateVisual().ok()?;
            let _ = visual.SetContent(&sw);
            let _ = target.SetRoot(&visual);
            let _ = g.dcomp.Commit();
            s.swap = Some(sw);
            s.target = Some(target);
            s.visual = Some(visual);
            s.w = w;
            s.h = h;
            bind_back(s, &g.dc);
        } else if s.w != w || s.h != h {
            g.dc.SetTarget(None);
            s.back = None;
            if let Some(sw) = &s.swap {
                let _ = sw.ResizeBuffers(2, w as u32, h as u32, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0));
            }
            s.w = w;
            s.h = h;
            bind_back(s, &g.dc);
        }
        match &s.back {
            Some(b) => g.dc.SetTarget(b),
            None => g.dc.SetTarget(None),
        }
        g.dc.SetDpi(96.0 * scale, 96.0 * scale);
        g.dc.BeginDraw();
        g.dc.SetTransform(&mat::ident());
        g.dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        s.alvo_1bit = comum::tema::um_bit_comeca(&g.dc);
        Some(g.dc.clone())
    }
}
/// gpu_end avisando o DWM de que só `sujo` (px do buffer) mudou: o quadro inteiro foi desenhado (o buffer continua
/// válido), mas a composição refaz só esse pedaço. None = o quadro inteiro
pub fn gpu_end_sujo(s: &mut GpuSurface, sujo: Option<RECT>) {
    let Some(mut r) = sujo else { return gpu_end(s) };
    r.left = r.left.max(0);
    r.top = r.top.max(0);
    r.right = r.right.min(s.w);
    r.bottom = r.bottom.min(s.h);
    if r.right <= r.left || r.bottom <= r.top || foto().is_some() {
        return gpu_end(s);
    }
    unsafe {
        let Some(g) = GPU.get().as_ref() else { return };
        if let Some(v) = s.alvo_1bit.take() {
            comum::tema::um_bit_termina(&g.dc, v);
        }
        // a mesma contagem do gpu_end: sem ela, a Ilha (a única que usa este caminho) ficava em erro para sempre
        // depois de uma queda do dispositivo, sem recriar nem cair no abort
        let caiu = conta_end_draw(s, g.dc.EndDraw(None, None));
        if let Some(sw) = &s.swap {
            let p = DXGI_PRESENT_PARAMETERS { DirtyRectsCount: 1, pDirtyRects: &mut r, pScrollRect: std::ptr::null_mut(), pScrollOffset: std::ptr::null_mut() };
            if sw.Present1(0, DXGI_PRESENT(0), &p).is_err() {
                let _ = sw.Present(0, DXGI_PRESENT(0));
            }
        }
        g.dc.SetTarget(None);
        ULTIMO_DESENHO.store(GetTickCount() | 1, Ordering::Relaxed);
        diag::quadro_termina(s.hwnd);
        if caiu {
            abortar_sem_desenho(s);
        }
    }
}
/// EndDraw + Present (sem esperar a tela: o ritmo vem do FrameClock)
/// Dispositivo gráfico caído (D2DERR_RECREATE_TARGET 8899000C, dispositivo removido 887A0005, reiniciado 887A0007):
/// sem tratamento, TODO EndDraw falha para sempre e a UI fica branca até reiniciar o Shell na mão. Aqui: no 3º
/// quadro seguido em erro (e de novo no 10º) o dispositivo é recriado no processo e cada superfície refaz a sua
/// swap chain no quadro seguinte (a geração GPU_GER avisa as que ficaram com o dispositivo morto). Se mesmo assim
/// chegar a 30 seguidos, o Shell sai com o código de abort e o vigia da mesa abre ele de novo (o mesmo caminho de
/// um pânico). Um erro isolado só é anotado.
static GPU_FALHAS: AtomicU32 = AtomicU32::new(0);
/// geração do dispositivo: gpu_recria aumenta; as superfícies com geração velha refazem a swap chain
static GPU_GER: AtomicU32 = AtomicU32::new(0);
/// a geração do dispositivo da interface: o conteúdo desenhado dentro do vidro (backdrop::content_begin) usa o
/// dispositivo D2D dela e refaz a superfície quando ela muda
pub fn gpu_geracao() -> u32 {
    GPU_GER.load(Ordering::Relaxed)
}
/// O dispositivo novo sem passar pelo compartilhado do processo (comum::gpu: quem registrou primeiro ficou com o
/// morto). Volta false se nem a placa da tela, nem o padrão, nem o WARP criaram: aí o abort continua valendo.
fn gpu_recria() -> bool {
    unsafe {
        let mut d3d: Option<ID3D11Device> = None;
        if let Some(ad) = adaptador_da_tela() {
            let _ = D3D11CreateDevice(&ad, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None);
        }
        if d3d.is_none() {
            let _ = D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None);
        }
        if d3d.is_none() {
            let _ = D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None);
        }
        let Some(d3d) = d3d else { return false };
        let Ok(dxgi) = d3d.cast::<IDXGIDevice>() else { return false };
        if let Ok(mt) = d3d.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        let Ok(f1) = d2d().cast::<ID2D1Factory1>() else { return false };
        let Ok(dev) = f1.CreateDevice(&dxgi) else { return false };
        let Ok(dc) = dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) else { return false };
        dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let Ok(dcomp) = DCompositionCreateDevice(&dxgi) else { return false };
        log!("GPU: dispositivo recriado ({})", nome_do_adaptador(&d3d));
        // o dispositivo do processo (menus, vidro real, captura) passa a ser o novo
        comum::gpu::trocar(d3d.clone());
        *GPU.get() = Some(Gpu { d3d, dxgi, dc, dcomp });
        GPU_GER.fetch_add(1, Ordering::Relaxed);
        true
    }
}
pub fn gpu_end(s: &mut GpuSurface) {
    unsafe {
        if let Some(f) = foto() {
            f.dc.SetTransform(&mat::ident());
            return;
        }
        let Some(g) = GPU.get().as_ref() else { return };
        if let Some(v) = s.alvo_1bit.take() {
            comum::tema::um_bit_termina(&g.dc, v);
        }
        let caiu = conta_end_draw(s, g.dc.EndDraw(None, None));
        if let Some(sw) = &s.swap {
            let hr = sw.Present(0, DXGI_PRESENT(0));
            if hr.is_err() {
                let codigo = hr.0 as u32;
                if codigo == 0x887A_0005 || codigo == 0x887A_0007 {
                    // DEVICE_REMOVED / DEVICE_RESET: o EndDraw seguinte falha; só o registro vale aqui
                    log!("erro: Present {:08X} (dispositivo gráfico)", codigo);
                }
            }
        }
        g.dc.SetTarget(None);
        ULTIMO_DESENHO.store(GetTickCount() | 1, Ordering::Relaxed);
        diag::quadro_termina(s.hwnd);
        if caiu {
            abortar_sem_desenho(s);
        }
    }
}
/// apaga a imagem guardada pela janela (apresenta um quadro transparente). Para os painéis que se escondem: ao
/// reaparecerem, o DWM pode mostrar por um quadro a última imagem apresentada antes de receber a nova
pub fn gpu_limpa(s: &mut GpuSurface) {
    if s.swap.is_none() || foto().is_some() {
        return;
    }
    let (w, h) = (s.w, s.h);
    if gpu_begin(s, w, h, 1.0).is_some() {
        gpu_end(s);
    }
}
/// O resultado do EndDraw de uma superfície (gpu_end e gpu_end_sujo): um erro isolado só é anotado; no 3º quadro
/// seguido (e no 10º) o dispositivo é recriado; true = 30 seguidos, o Shell tem de sair (abortar_sem_desenho)
fn conta_end_draw(s: &mut GpuSurface, res: Result<()>) -> bool {
    let Err(e) = res else {
        GPU_FALHAS.store(0, Ordering::Relaxed);
        s.falhas = 0;
        return false;
    };
    let codigo = e.code().0 as u32;
    let n = GPU_FALHAS.fetch_add(1, Ordering::Relaxed) + 1;
    if n == 1 || s.falhas == 0 {
        log!("erro: EndDraw {:08X}", codigo);
    }
    s.falhas += 1;
    if n == 3 || n == 10 || s.falhas == 3 || s.falhas == 10 {
        // o quadro se perde; no próximo, cada superfície refaz a sua swap chain no dispositivo novo
        if gpu_recria() {
            // os bitmaps de ícone (Dock, Alt+Tab, Launchpad, Apps, notificações) eram do dispositivo morto:
            // usados no contexto novo, o EndDraw falharia para sempre. Os outros caches presos ao morto fazem
            // a superfície continuar em erro e caem no abort dos 30 quadros dela (o vigia reabre o Shell)
            // fora deste quadro (reload_icons repinta o Dock, que pode ser esta mesma superfície)
            unsafe extern "system" fn icones_de_novo(_: HWND, _: u32, id: usize, _: u32) {
                let _ = KillTimer(None, id);
                crate::apps::reload_icons();
            }
            unsafe {
                let _ = SetTimer(None, 0, 0, Some(icones_de_novo));
            }
        }
    }
    n >= 30 || s.falhas >= 30
}
fn abortar_sem_desenho(s: &GpuSurface) -> ! {
    let n = GPU_FALHAS.load(Ordering::Relaxed).max(s.falhas);
    log!("erro: {n} quadros seguidos sem desenhar: o dispositivo gráfico caiu; o vigia abre o Shell de novo");
    crate::shell::log_descarrega();
    std::process::abort(); // código 3: o vigia da mesa reinicia o Shell sozinho
}
pub fn gpu_free(s: &mut GpuSurface) {
    let h = s.hwnd;
    *s = GpuSurface { hwnd: h, ..Default::default() };
}
/// Diagnóstico do vazamento (diag_memoria=1 no ajustes.txt; desligado por padrão): mede a memória de vídeo e a privada
/// antes e depois de cada quadro de cada janela da GPU (e da montagem do vidro real) e soma por classe de janela; o que
/// cresce fora dos quadros vai para "fora dos quadros". memoria.rs escreve o relatório no shell.log a cada 10 s.
pub mod diag {
    use super::*;
    use std::collections::HashMap;
    static LIGADO: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    pub fn ligado() -> bool {
        let v = LIGADO.load(Ordering::Relaxed);
        if v >= 0 {
            return v == 1;
        }
        let on = shell::setting("diag_memoria", "0") == "1";
        LIGADO.store(on as i32, Ordering::Relaxed);
        on
    }
    pub fn medir() -> (f64, f64) {
        use comum::windows::Win32::System::ProcessStatus::*;
        let mut pm = PROCESS_MEMORY_COUNTERS_EX::default();
        let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut pm as *mut _ as *mut PROCESS_MEMORY_COUNTERS, std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32) };
        (gpu_uso_mb().unwrap_or(0.0), pm.PrivateUsage as f64 / 1048576.0)
    }
    // Once per diagnostic report, never per frame. Keep only a five-minute baseline.
    #[derive(Default)]
    struct ResourceTrend {
        baseline: Option<[i64; 4]>,
        intervals: u32,
    }
    impl ResourceTrend {
        fn sample(&mut self, current: [i64; 4]) -> Option<[i64; 4]> {
            let base = self.baseline.get_or_insert(current);
            self.intervals += 1;
            if self.intervals <= 30 {
                return None;
            }
            let delta = std::array::from_fn(|i| current[i] - base[i]);
            *base = current;
            self.intervals = 1;
            Some(delta)
        }
    }
    #[test]
    fn resources_report_net_change_and_roll_over() {
        let mut trend = ResourceTrend::default();
        for i in 0..=60 {
            let d = trend.sample([200 + i, 500 - i, 30, 10 + i * 2]);
            assert_eq!(d, if i == 30 || i == 60 { Some([30, -30, 0, 60]) } else { None });
        }
    }

    fn report_resources(private_mb: f64) {
        use comum::windows::Win32::System::Threading::*;
        static TREND: Global<ResourceTrend> = Global::new(ResourceTrend { baseline: None, intervals: 0 });
        let mut handles = 0;
        let (gdi, user) = unsafe {
            let process = GetCurrentProcess();
            if GetProcessHandleCount(process, &mut handles).is_err() {
                return;
            }
            (GetGuiResources(process, GR_GDIOBJECTS), GetGuiResources(process, GR_USEROBJECTS))
        };
        if private_mb <= 0.0 || gdi == 0 || user == 0 {
            return;
        }
        let now = [private_mb.round() as i64, handles as i64, gdi as i64, user as i64];
        if let Some([mb, h, g, u]) = TREND.get().sample(now) {
            log!("diag recursos: privada {} MB ({mb:+}), handles {handles} ({h:+}), GDI {gdi} ({g:+}), USER {user} ({u:+}) em 30 intervalos", now[0]);
        }
    }

    struct D {
        ultimo: Option<(f64, f64)>,
        antes: Option<(f64, f64)>,
        soma: HashMap<String, (f64, f64, u32)>,
    }
    static ST: Global<Option<D>> = Global::new(None);
    fn st() -> &'static mut D {
        ST.get().get_or_insert_with(|| D { ultimo: None, antes: None, soma: HashMap::new() })
    }
    fn soma(nome: &str, d: (f64, f64)) {
        let e = st().soma.entry(nome.to_string()).or_insert((0.0, 0.0, 0));
        e.0 += d.0;
        e.1 += d.1;
        e.2 += 1;
    }
    pub fn quadro_comeca() {
        if !ligado() {
            return;
        }
        let m = medir();
        if let Some(u) = st().ultimo {
            soma("fora dos quadros", (m.0 - u.0, m.1 - u.1));
        }
        st().antes = Some(m);
    }
    pub fn quadro_termina(h: HWND) {
        let Some(a) = st().antes.take() else { return };
        let m = medir();
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
        soma(&String::from_utf16_lossy(&buf[..n]), (m.0 - a.0, m.1 - a.1));
        st().ultimo = Some(m);
    }
    /// um trecho com nome (a montagem do vidro real)
    pub fn trecho(nome: &str, f: impl FnOnce()) {
        if !ligado() {
            return f();
        }
        quadro_comeca();
        let a = st().antes.take();
        f();
        if let Some(a) = a {
            let m = medir();
            soma(nome, (m.0 - a.0, m.1 - a.1));
            st().ultimo = Some(m);
        }
    }
    pub fn relatorio() {
        if !ligado() {
            return;
        }
        let mut v: Vec<(String, (f64, f64, u32))> = st().soma.drain().collect();
        v.retain(|(_, x)| x.0.abs() >= 0.5 || x.1.abs() >= 0.5);
        v.sort_by(|a, b| (b.1 .0.abs() + b.1 .1.abs()).total_cmp(&(a.1 .0.abs() + a.1 .1.abs())));
        let m = medir();
        report_resources(m.1);
        let t: Vec<String> = v.iter().take(8).map(|(k, x)| format!("{k}: vídeo {:+.1} privada {:+.1} ({} quadros)", x.0, x.1, x.2)).collect();
        log!("diag memória: vídeo {:.0} MB, privada {:.0} MB; 10 s: {}", m.0, m.1, if t.is_empty() { "nada mudou".into() } else { t.join("; ") });
    }
}
/// quando a GPU desenhou pela última vez (GetTickCount | 1; 0 = nunca): memoria.rs só solta a memória com o Shell parado
static ULTIMO_DESENHO: AtomicU32 = AtomicU32::new(0);
pub fn ms_desde_o_ultimo_desenho() -> u32 {
    match ULTIMO_DESENHO.load(Ordering::Relaxed) {
        0 => u32::MAX,
        t => unsafe { GetTickCount() }.wrapping_sub(t),
    }
}
/// memória de vídeo local que o Shell usa agora (MB), pelo adaptador do dispositivo do processo
pub fn gpu_uso_mb() -> Option<f64> {
    let d = comum::gpu::compartilhado()?;
    unsafe {
        let ad: IDXGIAdapter3 = d.cast::<IDXGIDevice>().ok()?.GetAdapter().ok()?.cast().ok()?;
        let mut vi = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
        ad.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut vi).ok()?;
        Some(vi.CurrentUsage as f64 / 1048576.0)
    }
}
/// Vazamento de memória (Discord, Blitz, 04/12/2026: 212 MB -> 1,1 GB que só voltava reabrindo o WacOS). Cada painel que
/// abre, fecha ou muda de tamanho (a Ilha, a Central, menus, o vidro real das janelas) cria e solta texturas de tamanhos
/// diferentes. O D3D só destrói o que foi solto no próximo Flush, e o driver (NVIDIA: blocos zerados de 32 MB na memória
/// privada) guarda as alocações soltas para reusar até alguém chamar IDXGIDevice3::Trim; o D2D guarda as texturas
/// intermediárias (camadas, efeitos) até ClearResources. Medido num teste à parte (ferramentas d2dcache): 600 alvos de
/// tamanhos variados deixavam 944 MB na GPU e 1,3 GB de memória privada; Flush + ClearResources + Trim voltava a 7 MB / 60
/// MB. O Shell nunca chamava nenhum dos três (o Trim só na pressão de memória, e só para os apps em soneca).
/// Chamar na thread da interface, fora de um BeginDraw (os D2D do Shell e do vidro real são desta thread).
pub fn soltar_gpu() {
    if em_foto() {
        return;
    }
    let Some(d) = comum::gpu::compartilhado() else { return };
    unsafe {
        let trava = d.cast::<ID3D11Multithread>().ok(); // a captura das janelas usa o dispositivo de outras threads
        if let Some(t) = &trava {
            t.Enter();
        }
        if let Ok(ctx) = d.GetImmediateContext() {
            ctx.Flush(); // destrói de vez o que já foi solto
        }
        if let Some(g) = GPU.get().as_ref() {
            if let Ok(dev) = g.dc.GetDevice() {
                dev.ClearResources(0);
            }
        }
        if let Some(dev) = crate::backdrop::rg::d2d_device() {
            dev.ClearResources(0);
        }
        if let Ok(dx) = d.cast::<IDXGIDevice3>() {
            dx.Trim(); // o driver devolve as alocações que guardava para reusar
        }
        if let Some(t) = &trava {
            t.Leave();
        }
    }
}
/// superfície do compositor desenhada uma vez com Direct2D (pixels, 96 dpi)
pub fn comp_surface(w: i32, h: i32, draw: &dyn Fn(&ID2D1DeviceContext)) -> Option<IDCompositionSurface> {
    let g = if em_foto() { None } else { gpu_init() }?;
    if w < 1 || h < 1 {
        return None;
    }
    unsafe {
        let cs = g.dcomp.CreateSurface(w as u32, h as u32, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED).ok()?;
        let mut off = POINT::default();
        let ds: IDXGISurface = cs.BeginDraw(None, &mut off).ok()?;
        let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, colorContext: std::mem::ManuallyDrop::new(None) };
        let mut ok = false;
        if let Ok(bm) = g.dc.CreateBitmapFromDxgiSurface(&ds, Some(&props)) {
            g.dc.SetTarget(&bm);
            g.dc.SetDpi(96.0, 96.0);
            g.dc.BeginDraw();
            g.dc.SetTransform(&mat::trans(off.x as f32, off.y as f32));
            g.dc.PushAxisAlignedClip(&rf(0.0, 0.0, w as f32, h as f32), D2D1_ANTIALIAS_MODE_ALIASED);
            g.dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
            draw(&g.dc);
            g.dc.PopAxisAlignedClip();
            g.dc.SetTransform(&mat::ident());
            ok = g.dc.EndDraw(None, None).is_ok();
            g.dc.SetTarget(None);
        }
        let _ = cs.EndDraw();
        ok.then_some(cs)
    }
}
/// curva suave pelos pontos (igualmente espaçados em dur): Hermite com inclinações de Catmull-Rom
pub fn comp_curve(v: &[f32], dur: f32) -> Option<IDCompositionAnimation> {
    let g = comp()?;
    if v.len() < 2 {
        return None;
    }
    unsafe {
        let an = g.CreateAnimation().ok()?;
        let k_ = v.len();
        let dt = dur / (k_ - 1) as f32;
        let slope = |k: usize| {
            if k == 0 {
                (v[1] - v[0]) / dt
            } else if k == k_ - 1 {
                (v[k_ - 1] - v[k_ - 2]) / dt
            } else {
                (v[k + 1] - v[k - 1]) / (2.0 * dt)
            }
        };
        for k in 0..k_ - 1 {
            let (p0, p1, m0, m1) = (v[k], v[k + 1], slope(k), slope(k + 1));
            let d = (p1 - p0) / dt;
            let _ = an.AddCubic(k as f64 * dt as f64, p0, m0, (3.0 * d - 2.0 * m0 - m1) / dt, (m0 + m1 - 2.0 * d) / (dt * dt));
        }
        let _ = an.End(dur as f64, v[k_ - 1]);
        Some(an)
    }
}
pub fn gpu_scale(s: &GpuSurface, scale: f32, cx: f32, cy: f32) {
    let (Some(v), Some(g)) = (&s.visual, comp()) else { return };
    unsafe {
        let _ = v.SetTransform2(&mat::scale(scale, scale, cx, cy));
        let _ = g.Commit();
    }
}
/// escala e opacidade (a mola dos painéis)
pub fn gpu_motion(s: &GpuSurface, scale: f32, cx: f32, cy: f32, opacity: f32) {
    let (Some(v), Some(g)) = (&s.visual, comp()) else { return };
    unsafe {
        let _ = v.SetTransform2(&mat::scale(scale, scale, cx, cy));
        if let Ok(e) = g.CreateEffectGroup() {
            let _ = e.SetOpacity2(opacity.clamp(0.0, 1.0));
            let _ = v.SetEffect(&e);
        }
        let _ = g.Commit();
    }
}
/// a mesma coisa animada pelo compositor: a curva amostrada a cada passo_ms, tocada pelo DWM no vsync
pub fn gpu_motion_anim(s: &GpuSurface, cx: f32, cy: f32, escala: &[f32], opac: &[f32], passo_ms: f32) {
    let (Some(v), Some(g)) = (&s.visual, comp()) else { return };
    if escala.len() < 2 || opac.len() < 2 {
        return;
    }
    let dt = passo_ms.max(1.0) / 1000.0;
    unsafe {
        let curva = |vv: &[f32]| -> Option<IDCompositionAnimation> {
            let an = g.CreateAnimation().ok()?;
            for i in 0..vv.len() - 1 {
                let _ = an.AddCubic(i as f64 * dt as f64, vv[i], (vv[i + 1] - vv[i]) / dt, 0.0, 0.0);
            }
            let _ = an.End((vv.len() - 1) as f64 * dt as f64, *vv.last().unwrap());
            Some(an)
        };
        if let Ok(st) = g.CreateScaleTransform() {
            let _ = st.SetCenterX2(cx);
            let _ = st.SetCenterY2(cy);
            if let Some(a) = curva(escala) {
                let _ = st.SetScaleX(&a);
                let _ = st.SetScaleY(&a);
            }
            let _ = v.SetTransform(&st);
        }
        if let Ok(e) = g.CreateEffectGroup() {
            if let Some(a) = curva(opac) {
                let _ = e.SetOpacity(&a);
            }
            let _ = v.SetEffect(&e);
        }
        let _ = g.Commit();
    }
}
/// desloca o conteúdo dentro da janela (px)
pub fn gpu_offset(s: &GpuSurface, x: f32, y: f32) {
    let (Some(v), Some(g)) = (&s.visual, comp()) else { return };
    unsafe {
        let _ = v.SetOffsetX2(x);
        let _ = v.SetOffsetY2(y);
        let _ = g.Commit();
    }
}
/// desliza o conteúdo de (fx, fy) até (tx, ty) em ms, com ease-out cúbico, pelo próprio compositor
pub fn gpu_slide(s: &GpuSurface, fx: f32, fy: f32, tx: f32, ty: f32, ms: f32) {
    let (Some(v), Some(g)) = (&s.visual, comp()) else { return };
    let t = ms.max(1.0) / 1000.0;
    unsafe {
        let curve = |a: f32, b: f32| -> Option<IDCompositionAnimation> {
            let an = g.CreateAnimation().ok()?;
            let d = b - a;
            let _ = an.AddCubic(0.0, a, 3.0 * d / t, -3.0 * d / (t * t), d / (t * t * t));
            let _ = an.End(t as f64, b);
            Some(an)
        };
        match curve(fx, tx) {
            Some(a) => drop(v.SetOffsetX(&a)),
            None => drop(v.SetOffsetX2(tx)),
        }
        match curve(fy, ty) {
            Some(a) => drop(v.SetOffsetY(&a)),
            None => drop(v.SetOffsetY2(ty)),
        }
        let _ = g.Commit();
    }
}
struct Soltavel {
    s: *mut GpuSurface,
    escondida: u64,
}
static LISTA_SOLTAVEL: Global<Vec<Soltavel>> = Global::new(Vec::new());
/// modo jogo (Fortnite, 07/12/2026: a placa de 8 GB cheia fazia o jogo travar): solta já os buffers dos painéis de tela
/// cheia escondidos (Mission Control, Launchpad, Espaços, Dashboard), sem esperar os 2 min. Chamar na thread da interface
pub fn gpu_soltar_escondidas_agora() {
    let mut n = 0;
    for x in LISTA_SOLTAVEL.get().iter_mut() {
        let s = unsafe { &mut *x.s };
        if s.swap.is_none() || s.hwnd.0.is_null() || unsafe { IsWindowVisible(s.hwnd) }.as_bool() {
            continue;
        }
        gpu_free(s);
        x.escondida = 0;
        n += 1;
    }
    if n > 0 {
        if let Some(g) = comp() {
            let _ = unsafe { g.Commit() };
        }
    }
    soltar_gpu();
    log!("GPU: modo jogo: {n} painéis escondidos soltos");
}
/// painéis de tela cheia: solta os buffers depois de 2 min escondidos (a próxima pintura cria de novo)
pub fn gpu_soltar_escondida(s: *mut GpuSurface) {
    use LISTA_SOLTAVEL as LISTA;
    if LISTA.get().iter().any(|x| x.s == s) {
        return;
    }
    LISTA.get().push(Soltavel { s, escondida: 0 });
    unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
        let agora = comum::windows::Win32::System::SystemInformation::GetTickCount64();
        for x in LISTA.get().iter_mut() {
            let s = &mut *x.s;
            if s.swap.is_none() || s.hwnd.0.is_null() || IsWindowVisible(s.hwnd).as_bool() {
                x.escondida = 0;
                continue;
            }
            if x.escondida == 0 {
                x.escondida = agora;
                continue;
            }
            if agora - x.escondida < 120_000 {
                continue;
            }
            log!("GPU: janela escondida há 2 min: buffers de {}x{} soltos", s.w, s.h);
            gpu_free(s);
            if let Some(g) = comp() {
                let _ = g.Commit();
            }
            x.escondida = 0;
        }
    }
    if LISTA.get().len() == 1 {
        unsafe {
            SetTimer(None, 0, 20000, Some(tick));
        }
    }
}
// ---------------------------------------------------------------------------
// relógio de quadros: uma thread espera a composição da tela (DwmFlush) e avisa a janela
struct Clock {
    hwnd: isize,
    msg: u32,
    on: AtomicBool,
    closed: AtomicBool,
    wake: OwnedHandle,
    pending: AtomicBool,
    acks: AtomicBool,
    posted_at: AtomicU32,
    // medições (desempenho.rs): classe da janela, pedido desta corrida, último quadro tratado e último aviso (ms, QPC)
    nome: String,
    pedido: std::sync::atomic::AtomicU64,
    ultimo: std::sync::atomic::AtomicU64,
    aviso: std::sync::atomic::AtomicU64,
    // um WM_TIMER venceu enquanto a fila tinha quadros: o relógio pula uma atualização da tela para ele sair
    yield_: AtomicBool,
    yielded_at: AtomicU32,
}
fn ms_set(a: &std::sync::atomic::AtomicU64, v: f64) {
    a.store(v.to_bits(), Ordering::Relaxed);
}
fn ms_get(a: &std::sync::atomic::AtomicU64) -> f64 {
    f64::from_bits(a.load(Ordering::Relaxed))
}
// A lista e a thread possuem o relógio. O evento só fecha quando a última
// referência sai, nunca enquanto a thread está em WaitForSingleObject.
static CLOCKS: Mutex<Vec<Arc<Clock>>> = Mutex::new(Vec::new());
fn clocks() -> std::sync::MutexGuard<'static, Vec<Arc<Clock>>> {
    CLOCKS.lock().unwrap_or_else(|e| e.into_inner())
}
fn find_clock(hwnd: HWND, msg: u32) -> Option<Arc<Clock>> {
    clocks().iter().find(|c| c.hwnd == hwnd.0 as isize && c.msg == msg).cloned()
}
unsafe extern "system" fn clock_window(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, id: usize, _: usize) -> LRESULT {
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(clock_window), id);
        // Uma janela pode ter vários relógios. Acorde também os pausados,
        // sem esperar pela composição da tela na thread da interface.
        clocks().retain(|c| {
            if c.hwnd != hwnd.0 as isize {
                return true;
            }
            c.closed.store(true, Ordering::Release);
            let _ = SetEvent(HANDLE(c.wake.as_raw_handle()));
            false
        });
    }
    DefSubclassProc(hwnd, msg, w, l)
}
/// no começo do tratamento do quadro: o próximo só vem depois deste (sem fila)
pub fn frame_ack(hwnd: HWND, msg: u32) {
    if let Some(c) = find_clock(hwnd, msg) {
        c.acks.store(true, Ordering::Relaxed);
        c.pending.store(false, Ordering::Relaxed);
        timer_vez(&c);
        if crate::desempenho::ligado() {
            let agora = crate::anim::now();
            let (ult, ped) = (ms_get(&c.ultimo), ms_get(&c.pedido));
            ms_set(&c.ultimo, agora);
            ms_set(&c.pedido, 0.0);
            crate::desempenho::quadro(&c.nome, if ult > 0.0 { agora - ult } else { 0.0 }, (agora - ms_get(&c.aviso)).max(0.0), if ped > 0.0 { agora - ped } else { 0.0 });
        }
    }
}
/// WM_TIMER só sai quando a fila não tem mensagens postadas: com um quadro sempre na fila, os timers da thread
/// (fim do gênio, esconder o Dock...) nunca vencem e a animação não termina. Se há um timer vencido, o próximo
/// quadro espera uma atualização da tela (no máximo um a cada 250 ms)
fn timer_vez(c: &Clock) {
    unsafe {
        if (GetQueueStatus(QS_TIMER) >> 16) & QS_TIMER.0 != 0 {
            let now = GetTickCount();
            if now.wrapping_sub(c.yielded_at.load(Ordering::Relaxed)) >= 250 {
                c.yielded_at.store(now, Ordering::Relaxed);
                c.yield_.store(true, Ordering::Relaxed);
            }
        }
    }
}
unsafe extern "system" fn quadro_saiu(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && w.0 == PM_REMOVE.0 as usize && l.0 != 0 {
        let m = &*(l.0 as *const MSG);
        if m.message >= WM_USER {
            if let Some(c) = find_clock(m.hwnd, m.message) {
                c.pending.store(false, Ordering::Relaxed);
                timer_vez(&c);
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}
fn light_frame_step(refresh_hz: f64) -> u32 {
    if refresh_hz > 75.0 { (refresh_hz / 60.0).round() as u32 } else { 1 }
}

fn monitor_refresh(hwnd: HWND) -> Option<f64> {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool() {
            return None;
        }
        let mut mode = DEVMODEW::default();
        mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(PCWSTR(info.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode).as_bool()
            && (24..=1000).contains(&mode.dmDisplayFrequency)
        {
            return Some(f64::from(mode.dmDisplayFrequency));
        }
        None
    }
}

#[test]
fn light_frame_step_uses_the_target_refresh_rate() {
    for (rate, step) in [(60.0, 1), (75.0, 1), (120.0, 2), (144.0, 2), (240.0, 4)] {
        assert_eq!(light_frame_step(rate), step);
    }
}

/// quadros no ritmo do monitor: enquanto `on`, manda `msg` para `hwnd` a cada atualização da tela
pub fn frame_clock(hwnd: HWND, msg: u32, on: bool) {
    if em_foto() || hwnd.0.is_null() {
        return;
    }
    if let Some(c) = find_clock(hwnd, msg) {
        if on && !c.on.load(Ordering::Relaxed) {
            ms_set(&c.pedido, crate::anim::now());
            ms_set(&c.ultimo, 0.0);
            c.on.store(true, Ordering::Release);
            unsafe {
                let _ = SetEvent(HANDLE(c.wake.as_raw_handle()));
            }
        } else if !on {
            c.on.store(false, Ordering::Release);
        }
        return;
    }
    if !on {
        return;
    }
    unsafe {
        let owner = GetWindowThreadProcessId(hwnd, None);
        if owner == 0 {
            return;
        }
        let Ok(wake) = CreateEventW(None, false, false, PCWSTR::null()) else {
            log!("relógio de quadros: falha ao criar evento");
            return;
        };
        let c = Arc::new(Clock {
            hwnd: hwnd.0 as isize,
            msg,
            on: AtomicBool::new(true),
            closed: AtomicBool::new(false),
            wake: OwnedHandle::from_raw_handle(wake.0),
            pending: AtomicBool::new(false),
            acks: AtomicBool::new(false),
            posted_at: AtomicU32::new(0),
            nome: crate::desempenho::nome_janela(hwnd),
            pedido: std::sync::atomic::AtomicU64::new(crate::anim::now().to_bits()),
            ultimo: std::sync::atomic::AtomicU64::new(0),
            aviso: std::sync::atomic::AtomicU64::new(0),
            yield_: AtomicBool::new(false),
            yielded_at: AtomicU32::new(0),
        });
        thread_local!(static GANCHO: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });
        let me = GetCurrentThreadId();
        let watched = owner == me && SetWindowSubclass(hwnd, Some(clock_window), 1, 0).as_bool();
        if owner == me {
            if GANCHO.with(|g| g.get()) == 0 {
                if let Ok(h) = SetWindowsHookExW(WH_GETMESSAGE, Some(quadro_saiu), None, me) {
                    GANCHO.with(|g| g.set(h.0 as isize));
                }
            }
            c.acks.store(GANCHO.with(|g| g.get()) != 0, Ordering::Relaxed);
        }
        {
            let mut list = clocks();
            if list.iter().any(|other| other.hwnd == c.hwnd && other.msg == msg) {
                return;
            }
            list.push(c.clone());
        }
        let entry = Arc::clone(&c);
        let worker = std::thread::Builder::new().spawn(move || {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            let (mut since, mut frames, mut vsync, mut passo) = (GetTickCount(), 0u32, 0u32, 1u32);
            // modo leve: numa tela rápida, um quadro a cada `passo` da tela (~60 por segundo)
            let h = HWND(c.hwnd as *mut c_void);
            let mede_passo = |passo: &mut u32| {
                if let Some(hz) = monitor_refresh(h) {
                    *passo = light_frame_step(hz);
                    return;
                }
                *passo = 1;
                let mut ti = DWM_TIMING_INFO { cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
                if DwmGetCompositionTimingInfo(HWND::default(), &mut ti).is_ok() && ti.rateRefresh.uiDenominator != 0 {
                    let hz = ti.rateRefresh.uiNumerator as f64 / ti.rateRefresh.uiDenominator as f64;
                    *passo = light_frame_step(hz);
                }
            };
            if crate::leve::ativo() {
                mede_passo(&mut passo);
            }
            let mut last_measure = GetTickCount();
            while !c.closed.load(Ordering::Acquire) {
                if !c.on.load(Ordering::Acquire) {
                    // SetWindowSubclass exige a thread dona. Só no caminho
                    // alternativo verifique a janela durante a pausa.
                    let wait = WaitForSingleObject(HANDLE(c.wake.as_raw_handle()), if watched { INFINITE } else { 1000 });
                    if wait == WAIT_FAILED || (!watched && GetWindowThreadProcessId(h, None) != owner) {
                        break;
                    }
                    since = GetTickCount();
                    frames = 0;
                    vsync = 0;
                    if crate::leve::ativo() {
                        mede_passo(&mut passo);
                    } else {
                        passo = 1;
                    }
                    continue;
                }
                let _ = DwmFlush();
                if c.closed.load(Ordering::Acquire) || GetWindowThreadProcessId(h, None) != owner {
                    break;
                }
                if !c.on.load(Ordering::Acquire) {
                    continue;
                }
                let now = GetTickCount();
                if now.wrapping_sub(last_measure) >= 1500 {
                    last_measure = now;
                    if crate::leve::ativo() {
                        mede_passo(&mut passo);
                    } else {
                        passo = 1;
                    }
                }
                if c.yield_.swap(false, Ordering::Relaxed) {
                    continue; // um timer da thread está esperando: esta atualização fica para ele
                }
                if passo > 1 {
                    vsync = vsync.wrapping_add(1).max(1);
                    if (vsync - 1) % passo != 0 {
                        continue; // modo leve: pula este quadro da tela
                    }
                }
                // issue #490: na bateria, um relógio ligado há mais de 2 s (visualizador, mola que não assenta, painel
                // animado) vai a ~30 quadros por segundo; as animações curtas (abrir, Dock) continuam inteiras
                if crate::leve::economia() && GetTickCount().wrapping_sub(since) > 2000 && GetTickCount().wrapping_sub(c.posted_at.load(Ordering::Relaxed)) < 30 {
                    continue;
                }
                if c.acks.load(Ordering::Relaxed) && c.pending.load(Ordering::Relaxed) && GetTickCount().wrapping_sub(c.posted_at.load(Ordering::Relaxed)) < 250 {
                    crate::desempenho::perdido(&c.nome);
                    continue; // o anterior ainda não foi tratado
                }
                ms_set(&c.aviso, crate::anim::now());
                c.pending.store(true, Ordering::Relaxed);
                c.posted_at.store(GetTickCount(), Ordering::Relaxed);
                let _ = PostMessageW(h, c.msg, WPARAM(0), LPARAM(0));
                frames += 1;
                if frames == 60 * 20 {
                    log!("relógio de quadros: msg {} ligado há {} s", c.msg, GetTickCount().wrapping_sub(since) / 1000);
                }
            }
            // Uma janela nova já pode ter reutilizado o mesmo HWND.
            clocks().retain(|other| !Arc::ptr_eq(other, &c));
        });
        if let Err(e) = worker {
            clocks().retain(|other| !Arc::ptr_eq(other, &entry));
            log!("relógio de quadros: falha ao iniciar thread: {e}");
        }
    }
}
#[cfg(test)]
mod frame_clock_tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn window() -> HWND {
        unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0),
                0, 0, 0, 0, HWND_MESSAGE, None, None, None).unwrap()
        }
    }

    fn wait_until(mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !done() {
            assert!(Instant::now() < deadline, "frame clock timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn pause_reuses_clock_and_resume_posts_frames() {
        let h = window();
        let msg = WM_APP + 41;
        frame_clock(h, msg, false);
        assert!(find_clock(h, msg).is_none());
        frame_clock(h, msg, true);
        let first = find_clock(h, msg).unwrap();
        for _ in 0..3 {
            wait_until(|| unsafe { PeekMessageW(&mut MSG::default(), h, msg, msg, PM_REMOVE).as_bool() });
            frame_ack(h, msg);
            frame_clock(h, msg, false);
            assert!(!first.on.load(Ordering::Acquire));
            frame_clock(h, msg, true);
            assert!(Arc::ptr_eq(&first, &find_clock(h, msg).unwrap()));
        }
        unsafe { DestroyWindow(h).unwrap() };
        assert!(first.closed.load(Ordering::Acquire));
        assert!(find_clock(h, msg).is_none());
    }

    #[test]
    fn destroy_releases_active_and_paused_clocks_only_for_that_window() {
        let other = window();
        let msg = WM_APP + 42;
        frame_clock(other, msg, true);
        for _ in 0..6 {
            let h = window();
            frame_clock(h, msg, true);
            frame_clock(h, msg, false);
            frame_clock(h, msg + 1, true);
            let paused = Arc::downgrade(&find_clock(h, msg).unwrap());
            let active = Arc::downgrade(&find_clock(h, msg + 1).unwrap());
            unsafe { DestroyWindow(h).unwrap() };
            assert!(find_clock(h, msg).is_none() && find_clock(h, msg + 1).is_none());
            wait_until(|| paused.upgrade().is_none() && active.upgrade().is_none());
            assert!(find_clock(other, msg).is_some());
        }
        unsafe { DestroyWindow(other).unwrap() };
    }

    #[test]
    fn paused_clock_exits_when_another_thread_owns_the_window() {
        let (created, hwnd) = std::sync::mpsc::channel();
        let (close, done) = std::sync::mpsc::channel();
        let owner = std::thread::spawn(move || {
            let h = window();
            created.send(h.0 as isize).unwrap();
            let _ = done.recv_timeout(Duration::from_secs(3));
            unsafe { DestroyWindow(h).unwrap() };
        });
        let h = HWND(hwnd.recv().unwrap() as *mut c_void);
        let msg = WM_APP + 43;
        frame_clock(h, msg, true);
        frame_clock(h, msg, false);
        let paused = Arc::downgrade(&find_clock(h, msg).unwrap());
        close.send(()).unwrap();
        owner.join().unwrap();
        wait_until(|| paused.upgrade().is_none());
    }
}
// ---------------------------------------------------------------------------
// estilo dos ícones do macOS 26 (Aparência > Estilo de ícones e widgets)
const ACCENTS: [(&str, u32); 9] = [("azul", 0x007AFF), ("roxo", 0x953D96), ("rosa", 0xF74F9E), ("vermelho", 0xE0383E), ("laranja", 0xF7821B), ("amarelo", 0xFCB827), ("verde", 0x62BA46), ("grafite", 0x8C8C8C), ("lavanda", 0x98A8D9)];
/// Ajustes > Aparência > Cor de destaque (destaque=); "multicor" = azul
pub fn accent() -> Cor {
    let d = shell::setting("destaque", "azul");
    let c = ACCENTS.iter().find(|(n, _)| *n == d).map(|x| x.1).unwrap_or(0x007AFF);
    col(((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0)
}
/// a cor de destaque escolhida nos Ajustes; com o azul (ou multicor) fica o azul próprio de cada lugar
pub fn destaque_ou(padrao: Cor) -> Cor {
    let d = shell::setting("destaque", "azul");
    if ACCENTS.iter().skip(1).any(|(n, _)| *n == d) {
        accent()
    } else {
        padrao
    }
}
/// icon_style e icon_style_key memorizados por (geração dos ajustes, modo escuro): eram 2 a 4 leituras de ajuste e um
/// format! por ícone por quadro no Dock, no Launchpad e no Spotlight
fn estilo_memo() -> (String, String) {
    // o Liquid Glass vem do estilo do backdrop (relido depois do ajuste): entra na chave também
    static M: Mutex<Option<(u64, bool, bool, String, String)>> = Mutex::new(None);
    let (g, d, lq) = (shell::geracao(), dark(), crate::liquid::on());
    if let Some(m) = M.lock().unwrap().as_ref().filter(|m| m.0 == g && m.1 == d && m.2 == lq) {
        return (m.3.clone(), m.4.clone());
    }
    let (st, k) = (icon_style_calc(), icon_style_key_calc());
    *M.lock().unwrap() = Some((g, d, lq, st.clone(), k.clone()));
    (st, k)
}
pub fn icon_style_key() -> String {
    estilo_memo().1
}
pub fn icon_style() -> String {
    estilo_memo().0
}
/// estilo + cor de destaque (para os caches: trocar a cor refaz os ícones Tingidos)
fn icon_style_key_calc() -> String {
    let st = icon_style_calc();
    if st == "padrao" {
        st
    } else {
        // "/g": com o vidro pela GPU o corpo do ícone de vidro fica quase transparente (a lente do shader faz o vidro)
        format!("{st}/{}{}{}", shell::setting("destaque", "azul"), if dark() { "/e" } else { "/c" }, if crate::backdrop::vidro_gpu() { "/g" } else { "" })
    }
}
/// padrao | escuro | transparente | tingido (só com o Liquid Glass)
fn icon_style_calc() -> String {
    if !crate::liquid::on() {
        return "padrao".into();
    }
    let st = shell::setting("estilo_icones", "padrao");
    // macOS 27: Escuro com "Auto" só vale no modo escuro
    if st == "escuro" && shell::setting("estilo_escuro_auto", "0") == "1" && !dark() {
        return "padrao".into();
    }
    st
}
fn lr(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}
/// Transparente e Tingido: o ícone vira uma peça de Liquid Glass (corpo translúcido, desenho branco gravado, brilho
/// especular na borda). Tudo nos pixels (BGRA pré-multiplicado).
fn glass_icon(w: u32, h: u32, px: &mut [u8], tinted: bool, tr: f32, tg: f32, tb: f32, dark: bool) {
    let (w_, h_) = (w as usize, h as usize);
    let n = w_ * h_;
    // 1) cor de fundo do ícone: a média numa faixa a ~14 % da borda do desenho
    let (mut sr, mut sg, mut sb, mut cnt) = (0f64, 0f64, 0f64, 0);
    let mut amostras: Vec<(f32, f32, f32)> = Vec::new();
    let mut at = |x: usize, y: usize| {
        let q = &px[(y * w_ + x) * 4..(y * w_ + x) * 4 + 4];
        if q[3] < 200 {
            return;
        }
        let a = q[3] as f64 / 255.0;
        sb += q[0] as f64 / 255.0 / a;
        sg += q[1] as f64 / 255.0 / a;
        sr += q[2] as f64 / 255.0 / a;
        amostras.push(((q[2] as f64 / 255.0 / a) as f32, (q[1] as f64 / 255.0 / a) as f32, (q[0] as f64 / 255.0 / a) as f32));
        cnt += 1;
    };
    let m = (w_ * 14 / 100).max(2);
    let mut k = m;
    while k + m < w_ {
        at(k, m);
        at(k, h_ - 1 - m);
        k += 1;
    }
    k = m;
    while k + m < h_ {
        at(m, k);
        at(w_ - 1 - m, k);
        k += 1;
    }
    let (br_, bg_, bb_) = if cnt > 0 { ((sr / cnt as f64) as f32, (sg / cnt as f64) as f32, (sb / cnt as f64) as f32) } else { (1.0, 1.0, 1.0) };
    // o quanto a borda do ícone varia de cor: num fundo de várias cores (o Mapas: ruas, verde, bege) a média não é
    // "o fundo" e quase tudo virava desenho branco
    let mut espalho = if amostras.is_empty() { 0.0 } else { amostras.iter().map(|&(r, g, b)| ((r - br_).powi(2) + (g - bg_).powi(2) + (b - bb_).powi(2)).sqrt()).sum::<f32>() / amostras.len() as f32 };
    // fundo de duas cores com uma que manda (as Notas: a faixa amarela no alto, o resto branco): a média ficava entre
    // as duas e o ícone inteiro virava desenho leitoso. Com uma cor em ≥ 55 % da faixa, o fundo é ela (o resto vira
    // desenho), e o Mapas (de muitas cores, nenhuma manda) segue com a média
    let (br_, bg_, bb_) = match cor_dominante(&amostras) {
        Some(c) if espalho > 0.06 => {
            espalho = 0.0;
            c
        }
        _ => (br_, bg_, bb_),
    };
    // 2) distância até a borda do formato (chamfer, duas passadas)
    let dentro: Vec<bool> = (0..n).map(|i| px[i * 4 + 3] >= 128).collect();
    let dist = distancia_borda(w_, h_, &dentro);
    let s = w as f32 / 128.0;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    // 3) a placa própria do ícone: um quadrado arredondado de cor quase lisa dentro do formato (o ícone do Windows
    // dentro da cela cinza, Epic e afins). O desenho passa a ser o que foge da cor da placa, e a placa some
    let placa = placa_propria(w_, h_, px, &dist, (br_, bg_, bb_));
    let (fr, fg, fb) = placa.as_ref().map(|p| p.cor).unwrap_or((br_, bg_, bb_));
    let fundo_l = 0.2126 * fr + 0.7152 * fg + 0.0722 * fb;
    glass_icon_pintar(w, h, px, tinted, tr, tg, tb, dark, &dist, s, cx, cy, (fr, fg, fb), fundo_l, if placa.is_some() { 0.0 } else { espalho }, placa.as_ref());
}
/// a placa própria achada num ícone: a máscara (cheia, com os furos do desenho), a distância até a borda dela e a cor
struct Placa {
    mascara: Vec<bool>,
    dist: Vec<f32>,
    cor: (f32, f32, f32),
}
/// a cor de um pixel pré-multiplicado, sem o alfa (None se quase transparente)
fn cor_px(px: &[u8], i: usize) -> Option<(f32, f32, f32)> {
    let a = px[i * 4 + 3] as f32 / 255.0;
    if a < 0.5 {
        return None;
    }
    Some((px[i * 4 + 2] as f32 / 255.0 / a, px[i * 4 + 1] as f32 / 255.0 / a, px[i * 4] as f32 / 255.0 / a))
}
fn dist_cor(a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt()
}
/// matiz (graus) e saturação de uma cor
fn matiz_sat(r: f32, g: f32, b: f32) -> (f32, f32) {
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let c = mx - mn;
    let sat = if mx > 1e-3 { c / mx } else { 0.0 };
    if c < 1e-4 {
        return (0.0, sat);
    }
    let h = if mx == r {
        ((g - b) / c).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / c + 2.0
    } else {
        (r - g) / c + 4.0
    };
    (h * 60.0, sat)
}
/// a cor que manda numa lista de amostras: a média das que ficam perto da amostra com mais vizinhas, se elas forem
/// ≥ 55 % do total
fn cor_dominante(amostras: &[(f32, f32, f32)]) -> Option<(f32, f32, f32)> {
    if amostras.len() < 8 {
        return None;
    }
    // candidatos a centro com passo ímpar (as amostras vêm aos pares, de cima e de baixo, da esquerda e da direita:
    // um passo par só pegava um dos lados); as vizinhas contam em todas
    let passo = (amostras.len() / 300) | 1;
    let v = amostras;
    let (centro, n) = v.iter().step_by(passo).map(|&c| (c, v.iter().filter(|&&o| dist_cor(c, o) < 0.12).count())).max_by_key(|x| x.1)?;
    if (n as f32) < v.len() as f32 * 0.55 {
        return None;
    }
    let media = |v: &[&(f32, f32, f32)]| {
        let k = v.len().max(1) as f32;
        (v.iter().map(|c| c.0).sum::<f32>() / k, v.iter().map(|c| c.1).sum::<f32>() / k, v.iter().map(|c| c.2).sum::<f32>() / k)
    };
    let (perto, resto): (Vec<_>, Vec<_>) = v.iter().partition(|&&o| dist_cor(centro, o) < 0.12);
    let m = media(&perto);
    // o resto tem de ser outra cor de verdade (a faixa amarela das Notas), não a continuação de um degradê (o fundo
    // do Proton VPN, do branco ao cinza): aí a média é o fundo certo
    if resto.is_empty() || dist_cor(media(&resto), m) < 0.25 {
        return None;
    }
    Some(m)
}
/// a faixa rente à borda de uma placa onde nada vira desenho: os ícones do pacote (Tahoe) trazem um fio claro de ~1 %
/// gravado na borda da placa, e o ícone recortado tem o serrilhado da placa; os dois viravam um segundo contorno por
/// dentro do vidro. 0 até 1,2 % do lado, sobe até 1 em 3 %
fn fora_da_faixa(d: f32, w: f32) -> f32 {
    let (b0, b1) = (w * 0.012, w * 0.03);
    ((d - b0) / (b1 - b0).max(1e-3)).clamp(0.0, 1.0)
}
/// a placa própria de um ícone (dentro do formato): o que não é o fundo da borda nem alcançável a partir dela pelo
/// fundo, numa peça só, quase quadrada, cheia como um quadrado arredondado (não um círculo nem uma engrenagem), com
/// boa parte do formato e de cor quase lisa perto da borda. None se o ícone não tem placa (o desenho já está no fundo)
fn placa_propria(w_: usize, h_: usize, px: &[u8], dist: &[f32], fundo: (f32, f32, f32)) -> Option<Placa> {
    let n = w_ * h_;
    if w_ < 16 || h_ < 16 {
        return None;
    }
    let faixa = (w_ as f32 * 0.03).max(2.0);
    let perto = |i: usize| cor_px(px, i).is_some_and(|c| dist_cor(c, fundo) < 0.12);
    // o fundo de fora: da beirada do formato para dentro, pela faixa da borda e pelos pixels da cor do fundo
    let mut fora = vec![false; n];
    let mut fila: Vec<usize> = Vec::new();
    for i in 0..n {
        if dist[i] > 0.0 && dist[i] <= faixa {
            fora[i] = true;
            fila.push(i);
        }
    }
    while let Some(i) = fila.pop() {
        let (x, y) = (i % w_, i / w_);
        for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w_, i + 1), (y > 0, i.wrapping_sub(w_)), (y + 1 < h_, i + w_)] {
            if ok && !fora[j] && dist[j] > 0.0 && perto(j) {
                fora[j] = true;
                fila.push(j);
            }
        }
    }
    // a maior peça do que sobrou (pixels de outra cor)
    let resto: Vec<bool> = (0..n).map(|i| dist[i] > 0.0 && !fora[i] && px[i * 4 + 3] >= 128 && !perto(i)).collect();
    let mut rotulo = vec![0u32; n];
    let (mut melhor, mut melhor_n, mut prox) = (0u32, 0usize, 1u32);
    for s0 in 0..n {
        if !resto[s0] || rotulo[s0] != 0 {
            continue;
        }
        let mut cnt = 0;
        rotulo[s0] = prox;
        fila.push(s0);
        while let Some(i) = fila.pop() {
            cnt += 1;
            let (x, y) = (i % w_, i / w_);
            for (ok, j) in [(x > 0, i.wrapping_sub(1)), (x + 1 < w_, i + 1), (y > 0, i.wrapping_sub(w_)), (y + 1 < h_, i + w_)] {
                if ok && resto[j] && rotulo[j] == 0 {
                    rotulo[j] = prox;
                    fila.push(j);
                }
            }
        }
        if cnt > melhor_n {
            (melhor, melhor_n) = (prox, cnt);
        }
        prox += 1;
    }
    let formato = dist.iter().filter(|&&d| d > 0.0).count();
    if melhor == 0 || (melhor_n as f32) < formato as f32 * 0.30 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w_, h_, 0usize, 0usize);
    for i in 0..n {
        if rotulo[i] == melhor {
            let (x, y) = (i % w_, i / w_);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
    if bw / bh < 0.8 || bw / bh > 1.25 {
        return None;
    }
    // a peça cheia: tudo da caixa que não se liga à beirada da caixa por fora da peça (os furos do desenho entram)
    let (cw, ch) = (x1 - x0 + 1, y1 - y0 + 1);
    let mut vazio = vec![false; cw * ch];
    for yy in 0..ch {
        for xx in 0..cw {
            if (xx == 0 || yy == 0 || xx + 1 == cw || yy + 1 == ch) && rotulo[(yy + y0) * w_ + xx + x0] != melhor {
                vazio[yy * cw + xx] = true;
                fila.push(yy * cw + xx);
            }
        }
    }
    while let Some(k) = fila.pop() {
        let (xx, yy) = (k % cw, k / cw);
        for (ok, j) in [(xx > 0, k.wrapping_sub(1)), (xx + 1 < cw, k + 1), (yy > 0, k.wrapping_sub(cw)), (yy + 1 < ch, k + cw)] {
            if ok && !vazio[j] && rotulo[(j / cw + y0) * w_ + j % cw + x0] != melhor {
                vazio[j] = true;
                fila.push(j);
            }
        }
    }
    let cheia = vazio.iter().filter(|v| !**v).count();
    // quadrado arredondado: ≥ 85 % da caixa (o círculo dá 78,5 %: engrenagem, logo redondo); e a própria peça cobre a
    // maior parte de si (o anel de uma engrenagem não)
    if (cheia as f32) < bw * bh * 0.85 || (melhor_n as f32) < cheia as f32 * 0.60 {
        return None;
    }
    let mut mascara = vec![false; n];
    for yy in 0..ch {
        for xx in 0..cw {
            if !vazio[yy * cw + xx] {
                mascara[(yy + y0) * w_ + xx + x0] = true;
            }
        }
    }
    let pd = distancia_borda(w_, h_, &mascara);
    // a cor da placa: logo para dentro da borda dela; quase lisa (≥ 75 % das amostras perto da média)
    let amostras: Vec<(f32, f32, f32)> = (0..n).filter(|&i| rotulo[i] == melhor && pd[i] >= faixa && pd[i] <= 2.0 * faixa).filter_map(|i| cor_px(px, i)).collect();
    if amostras.len() < 16 {
        return None;
    }
    let media = |v: &[(f32, f32, f32)]| {
        let k = v.len().max(1) as f32;
        let s = v.iter().fold((0f32, 0f32, 0f32), |a, c| (a.0 + c.0, a.1 + c.1, a.2 + c.2));
        (s.0 / k, s.1 / k, s.2 / k)
    };
    let m0 = media(&amostras);
    let perto_m: Vec<(f32, f32, f32)> = amostras.iter().copied().filter(|&c| dist_cor(c, m0) < 0.12).collect();
    if (perto_m.len() as f32) < amostras.len() as f32 * 0.75 {
        return None;
    }
    let cor = media(&perto_m);
    if dist_cor(cor, fundo) < 0.12 {
        return None;
    }
    Some(Placa { mascara, dist: pd, cor })
}
/// distância (px) até a borda da máscara (chamfer, duas passadas); a beirada da imagem conta como borda
fn distancia_borda(w_: usize, h_: usize, dentro: &[bool]) -> Vec<f32> {
    let inf = 1e9f32;
    let mut dist: Vec<f32> = dentro.iter().map(|&d| if d { inf } else { 0.0 }).collect();
    for y in 0..h_ {
        for x in 0..w_ {
            let i = y * w_ + x;
            if dist[i] == 0.0 {
                continue;
            }
            let mut d = dist[i];
            if x > 0 {
                d = d.min(dist[i - 1] + 1.0);
            }
            if y > 0 {
                d = d.min(dist[i - w_] + 1.0);
            }
            if x > 0 && y > 0 {
                d = d.min(dist[i - w_ - 1] + 1.4142);
            }
            if x + 1 < w_ && y > 0 {
                d = d.min(dist[i - w_ + 1] + 1.4142);
            }
            if x == 0 || y == 0 || x + 1 == w_ {
                d = d.min(1.0);
            }
            dist[i] = d;
        }
    }
    for y in (0..h_).rev() {
        for x in (0..w_).rev() {
            let i = y * w_ + x;
            if dist[i] == 0.0 {
                continue;
            }
            let mut d = dist[i];
            if x + 1 < w_ {
                d = d.min(dist[i + 1] + 1.0);
            }
            if y + 1 < h_ {
                d = d.min(dist[i + w_] + 1.0);
            }
            if x + 1 < w_ && y + 1 < h_ {
                d = d.min(dist[i + w_ + 1] + 1.4142);
            }
            if x > 0 && y + 1 < h_ {
                d = d.min(dist[i + w_ - 1] + 1.4142);
            }
            if y + 1 == h_ || x == 0 {
                d = d.min(1.0);
            }
            dist[i] = d;
        }
    }
    dist
}
/// o resto do glass_icon: corpo de vidro, desenho e fio de luz, com a cor de fundo (a da placa, se o ícone tem uma)
#[allow(clippy::too_many_arguments)]
fn glass_icon_pintar(w: u32, h: u32, px: &mut [u8], tinted: bool, tr: f32, tg: f32, tb: f32, dark: bool, dist: &[f32], s: f32, cx: f32, cy: f32, fundo: (f32, f32, f32), bg_l: f32, espalho: f32, placa: Option<&Placa>) {
    let (w_, n) = (w as usize, w as usize * h as usize);
    let (br_, bg_, bb_) = fundo;
    // vidro pela GPU: o shader desenha a lente atrás do ícone; o corpo daqui vira só um véu e o desenho fica branco
    // translúcido, como o Clear do macOS 26 (com o corpo cheio os ícones ficavam escuros e pesados)
    let lente = crate::backdrop::vidro_gpu() && !tinted;
    let body_a = if lente {
        if dark {
            0.05
        } else {
            0.07
        }
    } else if tinted {
        if dark {
            0.30
        } else {
            0.36
        }
    } else if dark {
        0.10
    } else {
        0.16
    };
    let (b_r, b_g, b_b) = if tinted { (tr, tg, tb) } else { (1.0, 1.0, 1.0) };
    // o desenho: o quanto cada pixel foge da cor de fundo do ícone
    let mut fm = vec![0f32; n];
    let mut lm = vec![0f32; n];
    // a luz do desenho: num fundo claro o desenho escuro (o "1" do Calendário, as linhas das Notas e dos Lembretes)
    // conta como claro; senão ficava cinza apagado no escuro, e no Clear do macOS 26 todo desenho é branco
    let mut lg = vec![0f32; n];
    let (fundo_mat, fundo_sat) = matiz_sat(br_, bg_, bb_);
    for i in 0..n {
        let p = &px[i * 4..i * 4 + 4];
        let a = p[3] as f32 / 255.0;
        if a <= 0.004 {
            continue;
        }
        let (b, g, r) = (p[0] as f32 / 255.0 / a, p[1] as f32 / 255.0 / a, p[2] as f32 / 255.0 / a);
        lm[i] = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        lg[i] = if bg_l > 0.6 && lm[i] < bg_l { lm[i].max(1.0 - lm[i]) } else { lm[i] };
        let dc = ((r - br_).powi(2) + (g - bg_).powi(2) + (b - bb_).powi(2)).sqrt();
        fm[i] = ((dc - 0.10) / 0.30).clamp(0.0, 1.0);
        // sombra e degradê da placa: o mesmo matiz do fundo colorido, só mais escuro ou mais claro (a sombra embaixo
        // do balão das Mensagens, o alto mais claro do Música e do Finder); não é desenho, virava um borrão branco. O
        // mais claro só conta se a saturação quase não cai: o desenho claro tingido (a nota do Música, o envelope do
        // Mail) é a cor do fundo misturada com branco
        let (mat, sat) = matiz_sat(r, g, b);
        if fundo_sat > 0.30 && sat > 0.35 && (lm[i] < bg_l || sat > fundo_sat * 0.75) {
            let dm = (mat - fundo_mat).abs().min(360.0 - (mat - fundo_mat).abs());
            fm[i] *= ((dm - 15.0) / 15.0).clamp(0.0, 1.0);
        }
        // Tingido: o que é claro no original vira branco de verdade (o fundo do ícone escuro vira o vidro colorido)
        if tinted && bg_l < 0.62 {
            fm[i] = fm[i].max(((lm[i] - 0.62) / 0.22).clamp(0.0, 1.0));
        }
    }
    if espalho > 0.25 {
        // fundo de muitas cores: o desenho é só o que é branco ou cinza-claro (no macOS 26 o Mapas Transparente fica
        // com o círculo, a seta e as ruas em branco e o resto de vidro); vale se isso pinta menos que a regra da cor
        let mut claro = vec![0f32; n];
        let (mut so, mut sc, mut nb) = (0f32, 0f32, 0f32);
        for i in 0..n {
            let p = &px[i * 4..i * 4 + 4];
            let a = p[3] as f32 / 255.0;
            if a <= 0.004 {
                continue;
            }
            let (b, g, r) = (p[0] as f32 / 255.0 / a, p[1] as f32 / 255.0 / a, p[2] as f32 / 255.0 / a);
            let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
            let sat = if mx > 1e-3 { (mx - mn) / mx } else { 0.0 };
            claro[i] = ((lm[i] - 0.70) / 0.15).clamp(0.0, 1.0) * (1.0 - (sat - 0.15) / 0.25).clamp(0.0, 1.0);
            if p[3] >= 128 {
                so += fm[i];
                sc += claro[i];
                nb += 1.0;
            }
        }
        if nb > 0.0 && sc < so {
            fm = claro;
        }
    }
    // a placa não vira desenho: fora dela nada, e rente à borda dela (ou à do formato, quando a placa é o próprio
    // formato, como nos ícones do pacote) a faixa do fio gravado e do serrilhado fica de vidro liso. Senão a borda da
    // placa aparecia como um segundo contorno dentro do vidro
    for i in 0..n {
        fm[i] *= match placa {
            Some(p) if !p.mascara[i] => 0.0,
            Some(p) => fora_da_faixa(p.dist[i], w as f32),
            None => fora_da_faixa(dist[i], w as f32),
        };
    }
    if dark {
        // escuro: peça de vidro grafite com o desenho em cinza-claro em degradê vertical
        for i in 0..n {
            let p = &mut px[i * 4..i * 4 + 4];
            let a = p[3] as f32 / 255.0;
            if a <= 0.004 {
                continue;
            }
            if dist[i] == 0.0 {
                // serrilhado fora do formato: fio cinza fraco (com a lente, o mesmo tom do fio de luz e mais fraco: o
                // cinza ficava como rebarba em volta do ícone)
                let k = if lente { if a > 0.4 { a * 0.16 } else { 0.0 } } else if a > 0.25 { a * 0.35 } else { 0.0 };
                let v = lr(k * if lente { 0.9 } else { 0.8 });
                p[0] = v;
                p[1] = v;
                p[2] = v;
                p[3] = lr(k);
                continue;
            }
            let (x, y) = ((i % w_) as f32, (i / w_) as f32);
            let (yy, l, f, d) = (y / h as f32, lg[i], fm[i], dist[i]);
            let (mut o_r, mut o_g, mut o_b, mut oa) = if lente { (1.0f32, 1.0f32, 1.0f32, body_a) } else { (0.06f32, 0.06f32, 0.065f32, 0.24f32) };
            if tinted {
                o_r = tr * 0.30;
                o_g = tg * 0.30;
                o_b = tb * 0.30;
                oa = 0.62;
            }
            let top = 0.015 * (1.0 - yy / 0.45).clamp(0.0, 1.0);
            o_r += (1.0 - o_r) * top;
            o_g += (1.0 - o_g) * top;
            o_b += (1.0 - o_b) * top;
            let grad = 0.93 - 0.27 * yy;
            let gv = if lente { (0.80 + 0.20 * l).clamp(0.0, 1.0) * (1.0 - 0.10 * yy) } else { (grad * (0.58 + 0.48 * l)).clamp(0.30, 0.97) };
            let (mut g_r, mut g_g, mut g_b) = (gv, gv, (gv + 0.01).min(1.0));
            if tinted {
                g_r = gv * (0.62 + 0.38 * tr);
                g_g = gv * (0.62 + 0.38 * tg);
                g_b = gv * (0.62 + 0.38 * tb);
            }
            o_r += (g_r - o_r) * f;
            o_g += (g_g - o_g) * f;
            o_b += (g_b - o_b) * f;
            oa += (if lente { 0.86 } else { 0.96 } - oa) * f;
            let (mut nx, mut ny) = (x + 0.5 - cx, y + 0.5 - cy);
            let nl = (nx * nx + ny * ny).sqrt();
            if nl > 0.0 {
                nx /= nl;
                ny /= nl;
            }
            let key = (-(nx + ny) * 0.70711).max(0.0);
            let mut rim = if d <= 1.2 * s { 0.22 + 0.22 * key } else { 0.0 };
            rim += (-(d - 1.0).max(0.0) / (1.0 * s)).exp() * 0.10 * key;
            let rim = rim.clamp(0.0, 0.5);
            o_r += (0.85 - o_r) * rim;
            o_g += (0.85 - o_g) * rim;
            o_b += (0.87 - o_b) * rim;
            oa += (1.0 - oa) * rim * 0.6;
            let oa = oa.clamp(0.0, 1.0) * a;
            p[0] = lr(o_b.clamp(0.0, 1.0) * oa);
            p[1] = lr(o_g.clamp(0.0, 1.0) * oa);
            p[2] = lr(o_r.clamp(0.0, 1.0) * oa);
            p[3] = lr(oa);
        }
        return;
    }
    let sh = (2.0 * s).round().max(1.0) as usize; // sombra do desenho, 2 px (a 128) para baixo
    for i in 0..n {
        let a = px[i * 4 + 3] as f32 / 255.0;
        if a <= 0.004 {
            continue;
        }
        if dist[i] == 0.0 {
            let k = if lente { if a > 0.4 { a * 0.30 } else { 0.0 } } else if a > 0.25 { a * 0.6 } else { 0.0 };
            let v = lr(k);
            px[i * 4..i * 4 + 4].copy_from_slice(&[v, v, v, v]);
            continue;
        }
        let (l, f) = (lg[i], fm[i]);
        let (x, y) = (i % w_, i / w_);
        let shadow = if y >= sh { fm[i - sh * w_] * (1.0 - f) } else { 0.0 };
        let d = dist[i];
        let (mut nx, mut ny) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
        let nl = (nx * nx + ny * ny).sqrt();
        if nl > 0.0 {
            nx /= nl;
            ny /= nl;
        }
        let key = (-(nx + ny) * 0.70711).max(0.0);
        let fill = ((nx + ny) * 0.70711).max(0.0) * 0.5;
        let edge = (-(d - 1.0).max(0.0) / (2.2 * s)).exp();
        let rim = ((if d <= 1.3 * s { 0.70 } else { 0.0 }) + edge * (0.30 + 0.70 * (key + fill).powf(1.5))).clamp(0.0, 1.0);
        let yy = y as f32 / h as f32;
        let top = if lente { 0.06 } else { 0.16 } * (1.0 - yy / 0.55).clamp(0.0, 1.0);
        let mut oa = body_a + top;
        let (mut o_r, mut o_g, mut o_b) = (b_r, b_g, b_b);
        o_r *= 1.0 - 0.55 * shadow;
        o_g *= 1.0 - 0.55 * shadow;
        o_b *= 1.0 - 0.55 * shadow;
        oa += 0.16 * shadow;
        let gv = (0.92 + 0.16 * (l - 0.5)).clamp(0.0, 1.0);
        let ga = if tinted { 1.0 } else { 0.96 };
        o_r += (gv - o_r) * f;
        o_g += (gv - o_g) * f;
        o_b += (gv - o_b) * f;
        oa += (ga - oa) * f;
        o_r += (1.0 - o_r) * rim;
        o_g += (1.0 - o_g) * rim;
        o_b += (1.0 - o_b) * rim;
        oa += (1.0 - oa) * rim * 0.9;
        let oa = oa.clamp(0.0, 1.0) * a;
        px[i * 4] = lr(o_b.clamp(0.0, 1.0) * oa);
        px[i * 4 + 1] = lr(o_g.clamp(0.0, 1.0) * oa);
        px[i * 4 + 2] = lr(o_r.clamp(0.0, 1.0) * oa);
        px[i * 4 + 3] = lr(oa);
    }
}
/// Escuro: o fundo claro do ícone vira grafite; Transparente e Tingido: o ícone vira vidro (glass_icon)
pub fn style_icon(w: u32, h: u32, px: &mut [u8], style: &str) {
    style_icon_com(w, h, px, style, dark());
}
/// o mesmo, com o claro/escuro já lido (a grade de Apps chama de uma thread)
pub fn style_icon_com(w: u32, h: u32, px: &mut [u8], style: &str, dk: bool) {
    if style == "padrao" || style.is_empty() || px.len() < (w * h * 4) as usize {
        return;
    }
    let (mut tr, mut tg, mut tb) = (0.04f32, 0.52f32, 1.0f32); // azul do Mac
    let d = shell::setting("destaque", "azul");
    if let Some((_, c)) = ACCENTS.iter().skip(1).find(|(n, _)| *n == d) {
        tr = ((c >> 16) & 255) as f32 / 255.0;
        tg = ((c >> 8) & 255) as f32 / 255.0;
        tb = (c & 255) as f32 / 255.0;
    }
    if style == "transparente" || style == "tingido" {
        glass_icon(w, h, px, style == "tingido", tr, tg, tb, dk);
        return;
    }
    // Escuro: só ícone de fundo claro tem o fundo trocado
    let (w_, h_) = (w as usize, h as usize);
    let mut light_bg = false;
    if style == "escuro" {
        let (mut sum, mut n) = (0f64, 0);
        let mut at = |x: usize, y: usize| {
            let q = &px[(y * w_ + x) * 4..(y * w_ + x) * 4 + 4];
            if q[3] < 200 {
                return;
            }
            sum += (0.2126 * q[2] as f64 + 0.7152 * q[1] as f64 + 0.0722 * q[0] as f64) / q[3] as f64;
            n += 1;
        };
        let m = (w_ * 12 / 100).max(2);
        let mut k = m;
        while k + m < w_ {
            at(k, m);
            at(k, h_ - 1 - m);
            k += 1;
        }
        k = m;
        while k + m < h_ {
            at(m, k);
            at(w_ - 1 - m, k);
            k += 1;
        }
        light_bg = n > 0 && sum / n as f64 > 0.6;
    }
    for i in 0..w_ * h_ {
        let p = &mut px[i * 4..i * 4 + 4];
        let a = p[3] as f32 / 255.0;
        if a <= 0.0 {
            continue;
        }
        let (b, g, r) = (p[0] as f32 / 255.0 / a, p[1] as f32 / 255.0 / a, p[2] as f32 / 255.0 / a);
        let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
        let (mut nr, mut ng, mut nb, mut na) = (r, g, b, a);
        if style == "escuro" {
            if !light_bg {
                continue;
            }
            let bgk = ((l - 0.62) / 0.3).clamp(0.0, 1.0) * (1.0 - sat / 0.3).clamp(0.0, 1.0);
            let dd = 0.13 + 0.10 * (1.0 - l);
            nr = r + (dd - r) * bgk;
            ng = g + (dd - g) * bgk;
            nb = b + (dd - b) * bgk;
        } else if style == "transparente" {
            let v = ((if dk { 0.72 } else { 0.86 }) + 0.70 * (l - 0.5)).clamp(0.0, 1.0);
            nr = v;
            ng = v;
            nb = (v + 0.02).min(1.0);
            na = a * if dk { 0.74 } else { 0.80 };
        } else if style == "tingido" {
            let v = (0.25 + 0.85 * l).clamp(0.0, 1.0);
            let k = ((v - 0.75) / 0.25).clamp(0.0, 1.0);
            nr = tr * v + (1.0 - tr * v) * k * 0.8;
            ng = tg * v + (1.0 - tg * v) * k * 0.8;
            nb = tb * v + (1.0 - tb * v) * k * 0.8;
            if dk {
                nr *= 0.85;
                ng *= 0.85;
                nb *= 0.85;
            }
        }
        p[0] = lr(nb.clamp(0.0, 1.0) * na);
        p[1] = lr(ng.clamp(0.0, 1.0) * na);
        p[2] = lr(nr.clamp(0.0, 1.0) * na);
        p[3] = lr(na);
    }
}
/// desfoque atrás da janela (SetWindowCompositionAttribute), com a mesma regra de tinta do vidro
pub fn acrylic(h: HWND, tint: u32) {
    #[repr(C)]
    struct AccentPolicy {
        state: i32,
        flags: i32,
        gradient: u32,
        anim: i32,
    }
    #[repr(C)]
    struct WcaData {
        attr: i32,
        data: *mut c_void,
        size: usize,
    }
    unsafe {
        let Ok(u) = GetModuleHandleW(w!("user32.dll")) else { return };
        let Some(f) = GetProcAddress(u, s!("SetWindowCompositionAttribute")) else { return };
        let f: unsafe extern "system" fn(HWND, *mut WcaData) -> BOOL = std::mem::transmute(f);
        let a = crate::backdrop::adjust_alpha((tint >> 24) as f32 / 255.0);
        let tint = (tint & 0x00FF_FFFF) | (((a.clamp(0.0, 1.0) * 255.0).round() as u32) << 24);
        let mut ap = AccentPolicy { state: 4, flags: 0, gradient: tint, anim: 0 }; // ACCENT_ENABLE_ACRYLICBLURBEHIND
        if crate::backdrop::sem_transparencia() {
            // issue #335: sem transparência no Windows o acrílico vira a cor da tinta, opaca (preta no escuro)
            ap.state = 1; // ACCENT_ENABLE_GRADIENT
            ap.gradient = if dark() { 0xFF26_2423 } else { 0xFFED_EBEB };
        }
        let mut d = WcaData { attr: 19, data: &mut ap as *mut _ as *mut c_void, size: std::mem::size_of::<AccentPolicy>() };
        let _ = f(h, &mut d);
    }
}
pub fn format(size: f32, wt: DWRITE_FONT_WEIGHT, icons: bool, a: DWRITE_TEXT_ALIGNMENT) -> IDWriteTextFormat {
    let fam = if icons { icon_family() } else { family() };
    let tf = cjk::format(dw(), &fam, wt, DWRITE_FONT_STYLE_NORMAL, size, "pt-br").or_else(|| cjk::format(dw(), "Segoe UI", wt, DWRITE_FONT_STYLE_NORMAL, size, "pt-br")).expect("fonte");
    unsafe {
        let _ = comum::cjk::alinhar(&tf, a);
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
    }
    tf
}
pub fn fmt(size: f32, wt: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    format(size, wt, false, DWRITE_TEXT_ALIGNMENT_LEADING)
}
/// família escolhida (Leopard: Lucida)
pub fn format_face(face: &str, size: f32, wt: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    match cjk::format(dw(), face, wt, DWRITE_FONT_STYLE_NORMAL, size, "pt-br") {
        Some(tf) => unsafe {
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
            tf
        },
        None => fmt(size, wt),
    }
}
pub fn text_width(tf: &IDWriteTextFormat, s: &str) -> f32 {
    unsafe {
        let ws = w(s);
        match dw().CreateTextLayout(&ws, tf, 10000.0, 100.0) {
            Ok(tl) => {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = tl.GetMetrics(&mut m);
                m.widthIncludingTrailingWhitespace
            }
            Err(_) => 0.0,
        }
    }
}
/// texto num retângulo (com recorte)
pub unsafe fn text(rt: &ID2D1RenderTarget, s: &str, tf: &IDWriteTextFormat, r: RectF, b: &ID2D1Brush) {
    if s.is_empty() {
        return;
    }
    // um ícone da Segoe (ui::format com icons=true) vira o SF Symbol do macOS ou o desenho próprio
    if comum::simbolo::texto_icone(rt, s, tf, r, b) {
        return;
    }
    let ws = w(s);
    rt.DrawText(&ws, tf, &r, b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
pub fn bitmap(rt: &ID2D1RenderTarget, w: u32, h: u32, bgra: &[u8]) -> Option<ID2D1Bitmap> {
    if w == 0 || h == 0 || bgra.len() < (w * h * 4) as usize {
        return None;
    }
    unsafe { bitmap_bgra(rt, w, h, bgra) }
}
// ---------------------------------------------------------------------------
// imagens do shell
pub struct Img {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}
unsafe fn imagem_do_item(f: &IShellItemImageFactory, px: i32, icon_only: bool, nome: Option<&str>) -> Option<Img> {
    // acima de 48 px: o quadro grande do ícone (256) como está e a redução aqui, uma vez só e com filtro bom (reduz). Com
    // RESIZETOFIT num tamanho quebrado (128 × escala = 160) o próprio Windows reduzia o 256 e o ícone do Dock saía mole
    let grande = px > 48;
    let pedido = if grande { px.max(256) } else { px };
    let flags = (if grande { SIIGBF_BIGGERSIZEOK } else { SIIGBF_RESIZETOFIT }) | if icon_only { SIIGBF_ICONONLY } else { SIIGBF(0) };
    let hb = f.GetImage(SIZE { cx: pedido, cy: pedido }, flags).ok()?;
    let img = bitmap_em_img(hb)?;
    let (w, h) = (img.w, img.h);
    if grande && (w as i32 > px || h as i32 > px) {
        // sem o quadro de 256 o Windows põe o ícone de 48 no meio de uma tela de 256, quase toda vazia (com uma moldura
        // quase invisível em volta, que não conta): aí o ícone vem do próprio arquivo (fonte_do_icone) ou, sem ele, do
        // pedido antigo (o Windows amplia o ícone até px). Senão o ícone ficava minúsculo no Dock
        if pequeno_na_tela(&img) {
            if let Some((arq, idx, i)) = nome.map(fontes_do_icone).unwrap_or_default().into_iter().find_map(|(arq, idx)| icone_do_arquivo(&arq, idx).map(|i| (arq, idx, i))) {
                log!("ícone: {} pequeno no Windows, tirado de {arq},{idx}", nome.unwrap_or_default());
                return Some(reduz(i, px as u32));
            }
            let flags = SIIGBF_RESIZETOFIT | if icon_only { SIIGBF_ICONONLY } else { SIIGBF(0) };
            if let Ok(hb) = f.GetImage(SIZE { cx: px, cy: px }, flags) {
                if let Some(i) = bitmap_em_img(hb) {
                    return Some(i);
                }
            }
        }
        return Some(reduz(img, px as u32));
    }
    Some(img)
}
/// o desenho ocupa menos da metade da imagem: um ícone pequeno no meio de uma tela grande. A moldura fina que o Windows
/// desenha rente às bordas nesse caso (e os pixels quase transparentes) não conta
fn pequeno_na_tela(img: &Img) -> bool {
    let (w, h) = (img.w, img.h);
    let (mx, my) = (w / 16, h / 16);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
    for y in my..h - my {
        for x in mx..w - mx {
            if img.px[((y * w + x) * 4 + 3) as usize] > 64 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    x1 > x0 && (x1 - x0).max(y1 - y0) * 2 < w.max(h)
}
/// de onde o ícone de um item pode vir de verdade, na ordem de tentar: o ícone escolhido no atalho (ou o programa dele);
/// o próprio programa; nos jogos da Unreal (`Jogo-Win64-Shipping.exe`), o `Jogo.exe` da pasta do jogo; e o atalho do
/// menu Iniciar com o mesmo nome, que muitas vezes traz um .ico grande à parte (os lançadores de jogos fazem isso)
fn fontes_do_icone(nome: &str) -> Vec<(String, i32)> {
    let mut v: Vec<(String, i32)> = Vec::new();
    let baixo = nome.to_lowercase();
    if baixo.ends_with(".lnk") {
        let (icone, alvo) = icone_do_atalho(nome);
        if let Some(i) = icone {
            v.push(i);
        }
        if let Some(a) = alvo.filter(|a| a.to_lowercase().ends_with(".exe")) {
            v.extend(fontes_do_icone(&a));
        }
        return v;
    }
    if !baixo.ends_with(".exe") {
        return v;
    }
    v.push((nome.to_string(), 0));
    let arq = std::path::Path::new(nome);
    let Some(base) = arq.file_stem().map(|b| b.to_string_lossy().to_string()) else { return v };
    let jogo = base.strip_suffix("-Win64-Shipping").or_else(|| base.strip_suffix("-win64-shipping")).map(str::to_string);
    if let Some(jogo) = &jogo {
        let mut pasta = arq.parent();
        for _ in 0..5 {
            let Some(d) = pasta else { break };
            let lancador = d.join(format!("{jogo}.exe"));
            if lancador.is_file() {
                v.push((lancador.to_string_lossy().to_string(), 0));
                break;
            }
            pasta = d.parent();
        }
    }
    let chave = so_letras(jogo.as_deref().unwrap_or(&base));
    if !chave.is_empty() {
        for lnk in atalhos_do_iniciar().iter().filter(|(k, _)| *k == chave).map(|(_, l)| l.clone()).collect::<Vec<_>>() {
            if let (Some(i), _) = icone_do_atalho(&lnk) {
                v.push(i);
            }
        }
    }
    v
}
/// o ícone escolhido num atalho (com as variáveis de ambiente expandidas) e o programa que ele abre
fn icone_do_atalho(lnk: &str) -> (Option<(String, i32)>, Option<String>) {
    unsafe {
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return (None, None) };
        let Ok(pf) = sl.cast::<IPersistFile>() else { return (None, None) };
        let ln = wz(lnk);
        if pf.Load(pc(&ln), STGM_READ).is_err() {
            return (None, None);
        }
        let mut icone = None;
        let mut p = [0u16; 260];
        let mut idx = 0i32;
        if sl.GetIconLocation(&mut p, &mut idx).is_ok() && p[0] != 0 {
            let mut e = [0u16; 520];
            let n = comum::windows::Win32::System::Environment::ExpandEnvironmentStringsW(PCWSTR(p.as_ptr()), Some(&mut e));
            icone = Some((if n > 1 { from_w(&e) } else { from_w(&p) }, idx));
        }
        let mut t = [0u16; 260];
        let alvo = if sl.GetPath(&mut t, std::ptr::null_mut(), 0).is_ok() && t[0] != 0 { Some(from_w(&t)) } else { None };
        (icone, alvo)
    }
}
/// só as letras e os números, em minúsculas ("Meu-Jogo" e "Meu Jogo" viram "meujogo")
pub fn so_letras(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}
/// os atalhos do menu Iniciar (do PC e do usuário) pelo nome, lidos uma vez
fn atalhos_do_iniciar() -> &'static Vec<(String, String)> {
    static LISTA: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    LISTA.get_or_init(|| {
        fn varre(d: &std::path::Path, nivel: u32, v: &mut Vec<(String, String)>) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    if nivel < 4 {
                        varre(&p, nivel + 1, v);
                    }
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                    if let Some(st) = p.file_stem() {
                        v.push((so_letras(&st.to_string_lossy()), p.to_string_lossy().to_string()));
                    }
                }
            }
        }
        let mut v = Vec::new();
        for raiz in ["ProgramData", "APPDATA"] {
            if let Ok(r) = std::env::var(raiz) {
                varre(&std::path::Path::new(&r).join("Microsoft\\Windows\\Start Menu\\Programs"), 0, &mut v);
            }
        }
        v
    })
}
/// o maior quadro do ícone no arquivo (.ico, ou o grupo `idx` de um .exe/.dll: >= 0 é a posição, < 0 o número do
/// recurso), lido do cabeçalho; None se não der para saber
fn maior_quadro(arq: &str, idx: i32) -> Option<u32> {
    let lado = |b: u8| if b == 0 { 256 } else { b as u32 };
    if arq.to_lowercase().ends_with(".ico") {
        let b = std::fs::read(arq).ok()?;
        let n = u16::from_le_bytes([*b.get(4)?, *b.get(5)?]) as usize;
        return (0..n).filter_map(|i| b.get(6 + 16 * i).map(|w| lado(*w))).max();
    }
    unsafe {
        use comum::windows::Win32::System::LibraryLoader::*;
        let an = wz(arq);
        let m = LoadLibraryExW(pc(&an), None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE).ok()?;
        unsafe extern "system" fn junta(_: HMODULE, _: PCWSTR, nome: PCWSTR, l: isize) -> BOOL {
            let v = &mut *(l as *mut Vec<usize>);
            v.push(nome.0 as usize); // só os números servem de volta; os nomes em texto valem só durante a enumeração
            BOOL(1)
        }
        let mut nomes: Vec<usize> = Vec::new();
        let _ = EnumResourceNamesW(m, RT_GROUP_ICON, Some(junta), &mut nomes as *mut _ as isize);
        let alvo = if idx >= 0 { nomes.get(idx as usize).copied() } else { Some((-idx) as usize) };
        let mut r = None;
        if let Some(n) = alvo.filter(|n| *n >> 16 == 0) {
            let h = FindResourceW(m, PCWSTR(n as *const u16), RT_GROUP_ICON);
            if !h.is_invalid() {
                if let Ok(g) = LoadResource(m, h) {
                    let (dados, tam) = (LockResource(g) as *const u8, SizeofResource(m, h) as usize);
                    if !dados.is_null() && tam >= 6 {
                        let b = std::slice::from_raw_parts(dados, tam);
                        let n = u16::from_le_bytes([b[4], b[5]]) as usize;
                        r = (0..n).filter_map(|i| b.get(6 + 14 * i).map(|w| lado(*w))).max();
                    }
                }
            }
        }
        let _ = FreeLibrary(m);
        r
    }
}
/// O ícone grande de um item da pasta Aplicativos que só entrega um pequeno: o do programa por trás dele (fontes_do_icone
/// não conhece os nomes dessa pasta). Só vale se for o mesmo desenho: um atalho de ícone próprio não vira o do programa
pub fn icone_grande(alvo: &str, pequeno: &Img) -> Option<Img> {
    let direto = alvo.as_bytes().get(1) == Some(&b':');
    let prog = if direto {
        alvo.to_string()
    } else {
        unsafe {
            let n = wz(&format!("shell:AppsFolder\\{alvo}"));
            let it: IShellItem2 = SHCreateItemFromParsingName(pc(&n), None).ok()?;
            let t = it.GetString(&comum::windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath).ok()?;
            let r = from_w(t.as_wide());
            comum::windows::Win32::System::Com::CoTaskMemFree(Some(t.0 as *const c_void));
            r
        }
    };
    maior_igual(fontes_do_icone(&prog), alvo, pequeno)
}
/// o primeiro ícone grande de `fontes` (arquivo, posição) que é o mesmo desenho do pequeno
pub fn maior_igual(fontes: Vec<(String, i32)>, alvo: &str, pequeno: &Img) -> Option<Img> {
    fontes.into_iter().find_map(|(arq, idx)| {
        let mut g = icone_do_arquivo(&arq, idx)?;
        trim_to_square(&mut g);
        (g.w >= 128 && parecidos(pequeno, &g)).then(|| {
            log!("ícone: {alvo} pequeno no Windows, tirado de {arq},{idx}");
            g
        })
    })
}
/// o mesmo desenho em tamanhos diferentes? Compara os dois em 12 × 12 sobre um cinza médio
pub fn parecidos(a: &Img, b: &Img) -> bool {
    let mini = |i: &Img| {
        let m = reduz(Img { w: i.w, h: i.h, px: i.px.clone() }, 12);
        m.px.chunks_exact(4).flat_map(|p| [0, 1, 2].map(|c| p[c] as i32 + (255 - p[3] as i32) / 2)).collect::<Vec<_>>()
    };
    let (x, y) = (mini(a), mini(b));
    x.len() == y.len() && x.iter().zip(&y).map(|(p, q)| (p - q).abs()).sum::<i32>() < 24 * x.len() as i32
}
/// o ícone tirado direto do arquivo (.ico, .exe, .dll) em 256 px, o maior quadro dele reduzido pelo próprio Windows;
/// só vale se o desenho encher a imagem (um ícone que só existe pequeno fica com o pedido antigo)
pub fn icone_do_arquivo(arq: &str, idx: i32) -> Option<Img> {
    // um ícone que só existe em 48 o Windows amplia até 256 sem avisar: o cabeçalho diz o tamanho de verdade
    if maior_quadro(arq, idx).is_some_and(|m| m < 128) {
        return None;
    }
    let mut nome = [0u16; 260];
    for (i, c) in arq.encode_utf16().take(259).enumerate() {
        nome[i] = c;
    }
    unsafe {
        let mut hi = [HICON::default()];
        if PrivateExtractIconsW(&nome, idx, 256, 256, Some(&mut hi), None, 0) != 1 || hi[0].is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let ok = GetIconInfo(hi[0], &mut info).is_ok();
        let _ = DestroyIcon(hi[0]);
        if !ok {
            return None;
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(info.hbmMask);
        }
        if info.hbmColor.is_invalid() {
            return None;
        }
        let img = bitmap_em_img(info.hbmColor)?;
        if img.w < 128 || pequeno_na_tela(&img) {
            return None;
        }
        Some(img)
    }
}
/// o HBITMAP de 32 bits do shell em BGRA pré-multiplicado (e o bitmap apagado)
unsafe fn bitmap_em_img(hb: HBITMAP) -> Option<Img> {
    let mut bm = BITMAP::default();
    GetObjectW(hb, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut c_void));
    let (w, h) = (bm.bmWidth as u32, bm.bmHeight.unsigned_abs());
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
    let mut v = vec![0u8; (w * h * 4) as usize];
    let screen = GetDC(None);
    GetDIBits(screen, hb, 0, h, Some(v.as_mut_ptr() as *mut c_void), &bi as *const _ as *mut _, DIB_RGB_COLORS);
    ReleaseDC(None, screen);
    let _ = DeleteObject(hb);
    let any_alpha = v.chunks_exact(4).any(|p| p[3] != 0);
    // alfa "reto" só quando muitos pixels passam do alfa: um ícone já pré-multiplicado com uns poucos arredondamentos
    // para cima era pré-multiplicado de novo e as bordas escureciam (ficavam sujas e moles); esses só são aparados
    let semi = v.chunks_exact(4).filter(|p| p[3] > 0 && p[3] < 255).count();
    let acima = v.chunks_exact(4).filter(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]).count();
    let straight = acima > (semi / 50).max(8);
    if !any_alpha {
        v.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    } else if straight {
        // alfa "reto": pré-multiplica (sem isso fica uma borda clara serrilhada)
        for p in v.chunks_exact_mut(4) {
            for c in 0..3 {
                p[c] = (p[c] as u32 * p[3] as u32 / 255) as u8;
            }
        }
    } else {
        for p in v.chunks_exact_mut(4) {
            for c in 0..3 {
                p[c] = p[c].min(p[3]);
            }
        }
    }
    Some(Img { w, h, px: v })
}
/// reduz a imagem (BGRA pré-multiplicado) para caber em lado × lado com o cúbico de alta qualidade do WIC, numa
/// passada só; sem o WIC, fica como veio
pub fn reduz(img: Img, lado: u32) -> Img {
    let k = lado as f64 / img.w.max(img.h) as f64;
    let (nw, nh) = (((img.w as f64 * k).round() as u32).max(1), ((img.h as f64 * k).round() as u32).max(1));
    let r = (|| unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let src = wic.CreateBitmapFromMemory(img.w, img.h, &GUID_WICPixelFormat32bppPBGRA, img.w * 4, &img.px).ok()?;
        let sc = wic.CreateBitmapScaler().ok()?;
        sc.Initialize(&src, nw, nh, WICBitmapInterpolationModeHighQualityCubic).ok()?;
        let mut out = vec![0u8; (nw * nh * 4) as usize];
        sc.CopyPixels(std::ptr::null(), nw * 4, &mut out).ok()?;
        Some(Img { w: nw, h: nh, px: out })
    })();
    r.unwrap_or(img)
}
/// issue #499: app da Loja com fundo "transparent" (WhatsApp): o Windows entrega o ícone "com placa", o logo pequeno num
/// quadrado da cor de destaque (vermelho no PC de quem relatou). A barra de tarefas usa o logo sem placa do pacote
/// (<logo>.targetsize-N_altform-unplated.png): o mesmo aqui, o menor que cubra px (ou o maior que houver)
fn logo_sem_placa(aumid: &str, px: i32) -> Option<Img> {
    let (familia, app_id) = aumid.split_once('!')?;
    let dir = pasta_do_pacote(familia)?;
    let man = std::fs::read_to_string(format!("{dir}\\AppxManifest.xml")).ok()?;
    logo_do_manifesto(&man, app_id, &dir, px)
}
/// a pasta instalada agora do pacote desta família (Nome_editor): muda a cada atualização do app
/// (WindowsApps\Nome_versão_arquitetura__editor)
pub fn pasta_do_pacote(familia: &str) -> Option<String> {
    use comum::windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
    unsafe {
        let fam = wz(familia);
        let (mut n, mut buf) = (0u32, 0u32);
        let _ = GetPackagesByPackageFamily(pc(&fam), &mut n, None, &mut buf, PWSTR::null());
        if n == 0 || buf == 0 {
            return None;
        }
        let mut nomes = vec![PWSTR::null(); n as usize];
        let mut b = vec![0u16; buf as usize];
        if GetPackagesByPackageFamily(pc(&fam), &mut n, Some(nomes.as_mut_ptr()), &mut buf, PWSTR(b.as_mut_ptr())).is_err() || n == 0 {
            return None;
        }
        let mut len = 0u32;
        let _ = GetPackagePathByFullName(PCWSTR(nomes[0].0), &mut len, PWSTR::null());
        if len == 0 {
            return None;
        }
        let mut p = vec![0u16; len as usize];
        if GetPackagePathByFullName(PCWSTR(nomes[0].0), &mut len, PWSTR(p.as_mut_ptr())).is_err() {
            return None;
        }
        Some(from_w(&p))
    }
}
fn logo_do_manifesto(man: &str, app_id: &str, dir: &str, px: i32) -> Option<Img> {
    let dir = dir.to_string();
    // o Square44x44Logo da <Application Id="..."> deste app (ou o primeiro do manifesto)
    let bloco = man.find(&format!("Id=\"{app_id}\"")).map(|i| &man[i..]).unwrap_or(&man);
    let k = bloco.find("Square44x44Logo=\"")? + "Square44x44Logo=\"".len();
    let logo = &bloco[k..k + bloco[k..].find('"')?];
    let (pasta, nome) = match logo.rfind(['\\', '/']) {
        Some(i) => (format!("{dir}\\{}", &logo[..i].replace('/', "\\")), &logo[i + 1..]),
        None => (dir.clone(), logo),
    };
    let base = nome.strip_suffix(".png").unwrap_or(nome).to_lowercase();
    let mut opcoes: Vec<(i32, String)> = Vec::new();
    for e in std::fs::read_dir(&pasta).ok()?.flatten() {
        let f = e.file_name().to_string_lossy().to_lowercase();
        // as duas ordens valem no pacote: targetsize-256_altform-unplated e altform-unplated_targetsize-256 (o app de
        // gráficos da Intel só tem o de 256 na segunda, e ficava com o de 24 px)
        let Some(resto) = f.strip_prefix(&format!("{base}.")) else { continue };
        let a = resto.strip_prefix("targetsize-").and_then(|r| r.strip_suffix("_altform-unplated.png"));
        let Some(n) = a.or_else(|| resto.strip_prefix("altform-unplated_targetsize-").and_then(|r| r.strip_suffix(".png"))) else { continue };
        if let Ok(n) = n.parse::<i32>() {
            opcoes.push((n, e.path().to_string_lossy().to_string()));
        }
    }
    opcoes.sort();
    let escolha = opcoes.iter().find(|o| o.0 >= px).or(opcoes.last())?;
    load_png(&escolha.1)
}
/// pixels BGRA pré-multiplicados de um item do shell (exe, atalho, pasta, shell:AppsFolder\...)
pub fn shell_image(name: &str, px: i32, icon_only: bool) -> Option<Img> {
    if let Some(aumid) = name.strip_prefix("shell:AppsFolder\\").filter(|a| a.contains('!') && !a.contains('\\')) {
        if let Some(i) = logo_sem_placa(aumid, px) {
            return Some(i);
        }
    }
    unsafe {
        let wn = wz(name);
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(pc(&wn), None).ok()?;
        imagem_do_item(&f, px, icon_only, Some(name))
    }
}
/// o mesmo pelos bytes do PIDL (itens cujo nome não volta a virar item)
pub fn shell_image_id(id_list: &[u8], px: i32) -> Option<Img> {
    if id_list.is_empty() {
        return None;
    }
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromIDList(id_list.as_ptr() as *const comum::windows::Win32::UI::Shell::Common::ITEMIDLIST).ok()?;
        imagem_do_item(&f, px, true, None)
    }
}
pub fn doc_ext(name: &str) -> String {
    let (dot, sl) = (name.rfind('.'), name.rfind(['\\', '/']));
    match dot {
        Some(d) if sl.map_or(true, |s| d > s) => name[d + 1..].to_lowercase(),
        _ => String::new(),
    }
}
/// programas e atalhos mostram o próprio ícone (como os apps no Mac)
pub fn doc_is_app(path: &str) -> bool {
    ["exe", "msi", "lnk", "url", "appref-ms", "scr", "com", "cpl"].contains(&doc_ext(path).as_str())
}
/// Miniatura real ou ícone da associação. O documento desenhado é o último recurso.
pub fn file_image(path: &str, px: i32) -> Option<Img> {
    file_image_info(path, px).map(|(img, _)| img)
}

pub fn file_image_info(path: &str, px: i32) -> Option<(Img, String)> {
    if !std::path::Path::new(path).is_file() || doc_is_app(path) {
        return shell_image(path, px, false).or_else(|| shell_image(path, px, true)).map(|img| (img, String::new()));
    }
    let ext = doc_ext(path);
    let mut assoc = comum::abrircom::consultar(&format!(".{ext}"));
    if assoc.icone.is_none() && crate::shell::setting("midia_padrao", "1") != "0" {
        if let Some(exe) = comum::nomes::app_mac_para(path) {
            assoc.nome = crate::apps::our_name(&exe);
            assoc.icone = Some(exe);
        }
    }
    let icon = || {
        assoc.icone.as_deref().and_then(|p| shell_image(p, px, true)).or_else(|| {
            (!assoc.nome.is_empty()).then(|| shell_image(path, px, true)).flatten()
        })
    };
    let preview = || unsafe {
        let wp = wz(path);
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(pc(&wp), None).ok()?;
        let hb = f.GetImage(SIZE { cx: px, cy: px }, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY).ok()?;
        bitmap_em_img(hb)
    };
    let img = if comum::abrircom::icone_primeiro(&ext) {
        icon().or_else(preview)
    } else {
        preview().or_else(icon)
    }.or_else(|| doc_pixels(path, px)).or_else(|| shell_image(path, px, true))?;
    Some((img, assoc.nome))
}
/// issue #189: uma pasta comum (sem ícone próprio no desktop.ini) com a pasta do Mac do tema, como na mesa; o ícone do
/// Windows (com a borda escura) aparecia na Pilha do Dock e na Grade/Leque dos Downloads
pub fn mac_folder_image(path: &str, px: i32) -> Option<Img> {
    if !std::path::Path::new(path).is_dir() || crate::mesa::icone_proprio(path) {
        return None;
    }
    let png = pack_icon("folder default");
    if png.is_empty() {
        return None;
    }
    let mut i = load_png(&png)?;
    if px > 0 {
        downscale(&mut i, px as u32);
    }
    Some(i)
}
/// ícone de documento do Mac para arquivo sem miniatura (comum\docicone.h): folha com o canto dobrado e o tipo
pub fn doc_pixels(name: &str, px: i32) -> Option<Img> {
    if px < 8 {
        return None;
    }
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let f: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
        let dwf: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let bmp = wic.CreateBitmap(px as u32, px as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad).ok()?;
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        let rt = f.CreateWicBitmapRenderTarget(&bmp, &props).ok()?;
        let br = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None).ok()?;
        let s = px as f32;
        let (pw, ph) = (0.74 * s, 0.94 * s);
        let fold = 0.24 * pw;
        let r = (0.04 * s).max(1.0);
        let mut pg = rf(s / 2.0 - pw / 2.0, s - ph, s / 2.0 + pw / 2.0, s - 0.5);
        rt.BeginDraw();
        rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        let arc = |p: Ponto, cw: bool| D2D1_ARC_SEGMENT { point: p, size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: if cw { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE }, arcSize: D2D1_ARC_SIZE_SMALL };
        let page = |pg: &RectF, dy: f32| -> Option<ID2D1PathGeometry> {
            let g = f.CreatePathGeometry().ok()?;
            let sk = g.Open().ok()?;
            sk.BeginFigure(pt(pg.left, pg.top + r + dy), D2D1_FIGURE_BEGIN_FILLED);
            sk.AddArc(&arc(pt(pg.left + r, pg.top + dy), true));
            sk.AddLine(pt(pg.right - fold, pg.top + dy));
            sk.AddLine(pt(pg.right, pg.top + fold + dy));
            sk.AddLine(pt(pg.right, pg.bottom - r + dy));
            sk.AddArc(&arc(pt(pg.right - r, pg.bottom + dy), true));
            sk.AddLine(pt(pg.left + r, pg.bottom + dy));
            sk.AddArc(&arc(pt(pg.left, pg.bottom - r + dy), true));
            sk.EndFigure(D2D1_FIGURE_END_CLOSED);
            sk.Close().ok()?;
            Some(g)
        };
        pg.bottom -= 0.8;
        if let Some(sh) = page(&pg, 0.8) {
            br.SetColor(&col(0.0, 0.0, 0.0, 0.22));
            rt.FillGeometry(&sh, &br, None);
        }
        if let Some(body) = page(&pg, 0.0) {
            br.SetColor(&col(0.985, 0.985, 0.985, 1.0));
            rt.FillGeometry(&body, &br, None);
            br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
            rt.DrawGeometry(&body, &br, 0.8, None);
        }
        if let Ok(tri) = f.CreatePathGeometry() {
            if let Ok(sk) = tri.Open() {
                // canto dobrado
                sk.BeginFigure(pt(pg.right - fold, pg.top), D2D1_FIGURE_BEGIN_FILLED);
                sk.AddLine(pt(pg.right - fold, pg.top + fold - r));
                sk.AddArc(&arc(pt(pg.right - fold + r, pg.top + fold), false));
                sk.AddLine(pt(pg.right, pg.top + fold));
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sk.Close();
                br.SetColor(&col(0.86, 0.86, 0.87, 1.0));
                rt.FillGeometry(&tri, &br, None);
                br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
                rt.DrawGeometry(&tri, &br, 0.8, None);
            }
        }
        let ext = doc_ext(name);
        let is = |l: &[&str]| l.contains(&ext.as_str());
        let mx = (pg.left + pg.right) / 2.0;
        let text = |t: &str, fam: &str, size: f32, wt: DWRITE_FONT_WEIGHT, bx: RectF| {
            let Some(tf) = cjk::format(&dwf, fam, wt, DWRITE_FONT_STYLE_NORMAL, size, "pt-br") else { return };
            let _ = comum::cjk::alinhar(&tf, DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
            let ws = w(t);
            // o glifo da Segoe no papel do documento vira o SF Symbol do macOS (ou o desenho próprio)
            if comum::simbolo::texto_icone(&rt.cast().unwrap(), t, &tf, bx, &br.cast().unwrap()) {
                return;
            }
            rt.DrawText(&ws, &tf, &bx, &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        };
        if is(&["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "cab", "iso"]) {
            // zíper
            let zw = 0.16 * pw;
            let zx = mx - zw / 2.0;
            let step = (0.05 * s).max(2.0);
            br.SetColor(&col(0.55, 0.55, 0.57, 1.0));
            let (mut y, mut k) = (pg.top + step * 0.5, 0);
            while y < pg.top + 0.55 * ph {
                let left = k % 2 == 0;
                rt.FillRectangle(&rf(if left { zx } else { mx }, y, if left { mx } else { zx + zw }, y + step * 0.55), &br);
                y += step;
                k += 1;
            }
            let pull = rf(zx - 0.02 * s, pg.top + 0.56 * ph, zx + zw + 0.02 * s, pg.top + 0.72 * ph);
            rt.FillRoundedRectangle(&comum::rr(pull, 0.02 * s, 0.02 * s), &br);
        } else if is(&["txt", "md", "log", "json", "xml", "csv", "ini", "cfg", "yaml", "yml", "cpp", "c", "h", "hpp", "py", "js", "ts", "html", "css", "rtf", "cmd", "bat", "ps1", "sh", "toml"]) {
            // linhas de texto
            br.SetColor(&col(0.62, 0.62, 0.64, 1.0));
            let (lx, lw, lh, gap) = (pg.left + 0.16 * pw, pw * 0.68, (0.018 * s).max(0.8), 0.065 * s);
            let bottom = if ext == "md" || ext == "json" || ext == "csv" { pg.bottom - 0.30 * ph } else { pg.bottom - 0.12 * ph };
            let (mut y, mut lines) = (pg.top + 0.30 * ph, 0);
            while y < bottom {
                rt.FillRectangle(&rf(lx, y, lx + if lines % 4 == 3 { lw * 0.55 } else { lw }, y + lh), &br);
                y += gap;
                lines += 1;
            }
            if bottom < pg.bottom - 0.2 * ph && s >= 28.0 {
                br.SetColor(&col(0.50, 0.50, 0.52, 1.0));
                text(&ext.to_uppercase(), "SF Pro Text", (0.13 * s).max(6.0).round(), DWRITE_FONT_WEIGHT_BOLD, rf(pg.left, pg.bottom - 0.27 * ph, pg.right, pg.bottom - 0.06 * ph));
            }
        } else {
            let mut glyph = 0u16;
            let mut gc = col(0.45, 0.45, 0.48, 1.0);
            if is(&["wav", "mp3", "flac", "aac", "m4a", "ogg", "aif", "aiff", "wma", "mid", "midi", "opus"]) {
                glyph = 0xE8D6;
                gc = col(0.93, 0.27, 0.45, 1.0);
            } else if is(&["mp4", "mov", "mkv", "avi", "webm", "wmv", "m4v"]) {
                glyph = 0xE714;
                gc = col(0.35, 0.45, 0.95, 1.0);
            } else if is(&["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "tif", "tiff", "svg", "ico"]) {
                glyph = 0xE91B;
                gc = col(0.25, 0.62, 0.95, 1.0);
            }
            if ext == "pdf" {
                gc = col(0.86, 0.22, 0.20, 1.0);
            }
            if glyph != 0 {
                br.SetColor(&gc);
                text(&String::from_utf16_lossy(&[glyph]), &icon_family(), (0.34 * s).round(), DWRITE_FONT_WEIGHT_NORMAL, rf(pg.left, pg.top + 0.15 * ph, pg.right, pg.top + 0.65 * ph));
            }
            let label: String = ext.chars().take(4).collect::<String>().to_uppercase();
            if !label.is_empty() && s >= 28.0 {
                br.SetColor(&if glyph != 0 { col(0.50, 0.50, 0.52, 1.0) } else { gc });
                let bx = if glyph != 0 { rf(pg.left, pg.top + 0.66 * ph, pg.right, pg.top + 0.86 * ph) } else { rf(pg.left, pg.top + 0.45 * ph, pg.right, pg.top + 0.75 * ph) };
                text(&label, "SF Pro Text", (0.15 * s).max(6.0).round(), DWRITE_FONT_WEIGHT_BOLD, bx);
            }
        }
        rt.EndDraw(None, None).ok()?;
        let mut v = vec![0u8; (px * px * 4) as usize];
        bmp.CopyPixels(std::ptr::null(), (px * 4) as u32, &mut v).ok()?;
        Some(Img { w: px as u32, h: px as u32, px: v })
    }
}
/// BGRA pré-multiplicado de um PNG
pub fn load_png(path: &str) -> Option<Img> {
    let (w, h, px) = png_pixels(std::path::Path::new(path))?;
    Some(Img { w, h, px })
}
pub fn png_pixels(file: &std::path::Path) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let wf = wz(&file.to_string_lossy());
        let dec = wic.CreateDecoderFromFilename(pc(&wf), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0, 0);
        cv.GetSize(&mut w, &mut h).ok()?;
        // a imagem pode vir da internet (seletor de ícones, GitHub #69): tamanho absurdo não vira alocação gigante
        if w == 0 || h == 0 || w as u64 * h as u64 > 80_000_000 {
            return None;
        }
        let mut px = vec![0u8; (w * h * 4) as usize];
        cv.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
        Some((w, h, px))
    }
}
/// foto inteira (JPG, PNG, WebP, HEIC...) pelo WIC, girada pelo EXIF e reduzida até max_side (o Quick Look)
pub fn load_photo(path: &str, max_side: u32) -> Option<Img> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let wf = wz(path);
        let dec = wic.CreateDecoderFromFilename(pc(&wf), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let (mut fw, mut fh) = (0, 0);
        let _ = fr.GetSize(&mut fw, &mut fh);
        let mut orient = 1u16; // 1 normal, 3 = 180°, 6 = 90° horário, 8 = 90° anti-horário (2/4/5/7: espelhadas)
        if let Ok(q) = fr.GetMetadataQueryReader() {
            for key in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}", "System.Photo.Orientation"] {
                let kw = wz(key);
                let mut v = PROPVARIANT::default();
                if q.GetMetadataByName(pc(&kw), &mut v).is_ok() {
                    if let Ok(x) = u16::try_from(&v) {
                        orient = x;
                        break;
                    }
                }
            }
        }
        let mut src: IWICBitmapSource = fr.cast().ok()?;
        if fw > 0 && fh > 0 && max_side > 0 && (fw > max_side || fh > max_side) {
            let k = max_side as f64 / fw.max(fh) as f64;
            if let Ok(sc) = wic.CreateBitmapScaler() {
                if sc.Initialize(&src, ((fw as f64 * k) as u32).max(1), ((fh as f64 * k) as u32).max(1), WICBitmapInterpolationModeFant).is_ok() {
                    src = sc.cast().ok()?;
                }
            }
        }
        let tr = match orient {
            2 => WICBitmapTransformFlipHorizontal,
            3 => WICBitmapTransformRotate180,
            4 => WICBitmapTransformFlipVertical,
            5 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
            6 => WICBitmapTransformRotate90,
            7 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
            8 => WICBitmapTransformRotate270,
            _ => WICBitmapTransformRotate0,
        };
        if tr != WICBitmapTransformRotate0 {
            if let Ok(rot) = wic.CreateBitmapFlipRotator() {
                if rot.Initialize(&src, tr).is_ok() {
                    src = rot.cast().ok()?;
                }
            }
        }
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0, 0);
        cv.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w as u64 * h as u64 > 80_000_000 {
            return None;
        }
        let mut px = vec![0u8; (w * h * 4) as usize];
        cv.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
        Some(Img { w, h, px })
    }
}
/// "icones\<tema>\<nome>.png" se existir (Leopard, extra, Golden Gate, Tahoe, o pacote do Sequoia), senão ""
pub fn pack_icon(name: &str) -> String {
    let root = install_dir().join("icones");
    let ex = |p: std::path::PathBuf| p.exists().then(|| p.to_string_lossy().into_owned());
    let file = format!("{name}.png");
    if crate::liquid::system1() {
        // System 1: os ícones próprios em 1 bit (tools/icones-system1.py) antes de qualquer outro
        if let Some(p) = ex(root.join("system1").join(&file)) {
            return p;
        }
    }
    if crate::liquid::leopard() {
        if let Some(p) = ex(root.join("leopard").join(&file)) {
            return p;
        }
    }
    if let Some(p) = ex(root.join("extra").join(&file)) {
        return p; // escolhidos pelo usuário vencem
    }
    if crate::liquid::golden() {
        if let Some(p) = ex(root.join("goldengate").join(&file)) {
            return p;
        }
    }
    if crate::liquid::on() {
        if let Some(p) = ex(root.join("tahoe").join(&file)) {
            return p;
        }
    }
    let dir = shell::setting("icones", "");
    let dir = if dir.is_empty() { root.join("sequoia") } else { std::path::PathBuf::from(dir) };
    ex(dir.join(&file)).unwrap_or_default()
}
/// corta a margem transparente e centraliza num quadrado (todos os ícones ocupam o mesmo espaço, como no Mac)
/// quando o app só tem ícone pequeno (32/48 px) e se pede 256, o Windows devolve o desenho do modo "Ícones extra
/// grandes" do Explorador: uma moldura de sombra fraca colada na borda, o miolo transparente e o ícone pequeno no centro
/// (PR #262: 7-Zip, Cheat Engine, Cloudflare WARP minúsculos dentro de um quadro). Reconhece a moldura pelo meio de cada
/// lado (fraca na borda, vazia logo depois) e devolve a largura a pular; 0 = não é a moldura.
fn moldura_do_windows(img: &Img) -> i32 {
    let (w, h) = (img.w as i32, img.h as i32);
    if w != h || w < 96 || img.px.len() < (w * h * 4) as usize {
        return 0;
    }
    let n = w;
    let t = 3.max((n as f64 * 6.0 / 256.0).round() as i32);
    let a = |x: i32, y: i32| img.px[((y * w + x) * 4 + 3) as usize] as i32;
    for lado in 0..4 {
        let (mut max_borda, mut max_miolo) = (0, 0);
        for d in 0..n / 4 {
            let x = if lado < 2 { n / 2 } else if lado == 2 { d } else { n - 1 - d };
            let y = if lado == 0 { d } else if lado == 1 { n - 1 - d } else { n / 2 };
            if d < t {
                max_borda = max_borda.max(a(x, y));
            } else {
                max_miolo = max_miolo.max(a(x, y));
            }
        }
        if max_borda == 0 || max_borda > 100 || max_miolo > 8 {
            return 0;
        }
    }
    t + 2
}
/// amplia (bilinear, pixels pré-multiplicados) um quadrado pequeno
fn amplia(img: &mut Img, alvo: u32) {
    let s = img.w;
    if s >= alvo || s < 2 {
        return;
    }
    let mut out = vec![0u8; (alvo * alvo * 4) as usize];
    let k = s as f32 / alvo as f32;
    for y in 0..alvo {
        for x in 0..alvo {
            let sx = ((x as f32 + 0.5) * k - 0.5).clamp(0.0, s as f32 - 1.0);
            let sy = ((y as f32 + 0.5) * k - 0.5).clamp(0.0, s as f32 - 1.0);
            let (ix, iy) = ((sx as u32).min(s - 2), (sy as u32).min(s - 2));
            let (fx, fy) = (sx - ix as f32, sy - iy as f32);
            let p00 = ((iy * s + ix) * 4) as usize;
            let (p01, p10) = (p00 + 4, p00 + (s * 4) as usize);
            let p11 = p10 + 4;
            let o = ((y * alvo + x) * 4) as usize;
            for c in 0..4 {
                let v = (img.px[p00 + c] as f32 * (1.0 - fx) + img.px[p01 + c] as f32 * fx) * (1.0 - fy)
                    + (img.px[p10 + c] as f32 * (1.0 - fx) + img.px[p11 + c] as f32 * fx) * fy;
                out[o + c] = v.round() as u8;
            }
        }
    }
    img.px = out;
    img.w = alvo;
    img.h = alvo;
}
pub fn trim_to_square(img: &mut Img) {
    let (w, h) = (img.w as i32, img.h as i32);
    let m = moldura_do_windows(img); // > 0: a moldura do Windows fica de fora
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, -1, -1);
    for y in m..h - m {
        for x in m..w - m {
            if img.px[((y * w + x) * 4 + 3) as usize] > 24 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
    }
    if x1 < 0 {
        return;
    }
    let (cw, ch) = (x1 - x0 + 1, y1 - y0 + 1);
    let s = cw.max(ch);
    if m == 0 && s >= w - 1 && s >= h - 1 {
        return; // já sem margem
    }
    let mut out = vec![0u8; (s * s * 4) as usize];
    let (ox, oy) = ((s - cw) / 2, (s - ch) / 2);
    for y in 0..ch {
        let d = (((y + oy) * s + ox) * 4) as usize;
        let o = (((y + y0) * w + x0) * 4) as usize;
        out[d..d + (cw * 4) as usize].copy_from_slice(&img.px[o..o + (cw * 4) as usize]);
    }
    img.px = out;
    img.w = s as u32;
    img.h = s as u32;
    if m > 0 {
        let alvo = 4 * img.w;
        amplia(img, alvo); // o ícone pequeno de dentro da moldura (32/48 px): 4x
    }
}
/// pasta azul (as cores medidas do Arquivos), com símbolo opcional
pub unsafe fn draw_folder(rt: &ID2D1RenderTarget, bx: RectF, glyph: u16) {
    let s = bx.right - bx.left;
    let (x0, y0) = (bx.left, bx.top);
    let r_ = |a: f32, b: f32, c: f32, d: f32| rf(x0 + a * s, y0 + b * s, x0 + c * s, y0 + d * s);
    let rad = 0.06 * s;
    let Ok(br) = rt.CreateSolidColorBrush(&col(0.06, 0.49, 0.78, 1.0), None) else { return };
    rt.FillRoundedRectangle(&comum::rr(r_(0.03, 0.08, 0.38, 0.20), 0.035 * s, 0.035 * s), &br);
    rt.FillRoundedRectangle(&comum::rr(r_(0.03, 0.13, 0.97, 0.90), rad, rad), &br);
    let front = r_(0.03, 0.19, 0.97, 0.90);
    let st = [D2D1_GRADIENT_STOP { position: 0.0, color: col(0.32, 0.78, 0.98, 1.0) }, D2D1_GRADIENT_STOP { position: 1.0, color: col(0.14, 0.63, 0.87, 1.0) }];
    if let Ok(sc) = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
        let lp = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(0.0, front.top), endPoint: pt(0.0, front.bottom) };
        if let Ok(lg) = rt.CreateLinearGradientBrush(&lp, None, &sc) {
            rt.FillRoundedRectangle(&comum::rr(front, rad, rad), &lg);
        }
    }
    br.SetColor(&col(1.0, 1.0, 1.0, 0.28));
    rt.DrawLine(pt(front.left + rad, front.top + 0.6), pt(front.right - rad, front.top + 0.6), &br, 1.0, None);
    if glyph != 0 {
        let tf = format((0.40 * s).round(), DWRITE_FONT_WEIGHT_NORMAL, true, DWRITE_TEXT_ALIGNMENT_CENTER);
        br.SetColor(&col(0.05, 0.42, 0.72, 0.9));
        let g = [glyph];
        rt.DrawText(&g, &tf, &r_(0.03, 0.25, 0.97, 0.86), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
}
/// lixeira: cesto de tela translúcido (vazio) ou com papéis (cheio)
pub unsafe fn draw_trash(rt: &ID2D1RenderTarget, bx: RectF, full: bool) {
    let s = bx.right - bx.left;
    let cx = (bx.left + bx.right) / 2.0;
    let (top, bottom) = (bx.top + 0.14 * s, bx.bottom - 0.04 * s);
    let (wt, wb) = (0.62 * s, 0.50 * s);
    let Ok(g) = d2d().CreatePathGeometry() else { return };
    let Ok(sk) = g.Open() else { return };
    sk.BeginFigure(pt(cx - wt / 2.0, top), D2D1_FIGURE_BEGIN_FILLED);
    sk.AddLine(pt(cx + wt / 2.0, top));
    sk.AddLine(pt(cx + wb / 2.0, bottom));
    sk.AddLine(pt(cx - wb / 2.0, bottom));
    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
    let _ = sk.Close();
    let Ok(br) = rt.CreateSolidColorBrush(&col(0.86, 0.88, 0.90, 0.55), None) else { return };
    if full {
        // papéis amassados aparecendo por cima
        br.SetColor(&col(0.97, 0.97, 0.96, 1.0));
        rt.FillEllipse(&ell(pt(cx - 0.10 * s, top + 0.02 * s), 0.15 * s, 0.10 * s), &br);
        br.SetColor(&col(0.90, 0.92, 0.95, 1.0));
        rt.FillEllipse(&ell(pt(cx + 0.10 * s, top + 0.04 * s), 0.14 * s, 0.09 * s), &br);
        br.SetColor(&col(0.86, 0.88, 0.90, 0.55));
    }
    rt.FillGeometry(&g, &br, None);
    br.SetColor(&col(0.55, 0.58, 0.62, 0.85)); // tela: linhas verticais
    for k in 1..7 {
        let t = k as f32 / 7.0;
        rt.DrawLine(pt(cx - wt / 2.0 + wt * t, top + 0.06 * s), pt(cx - wb / 2.0 + wb * t, bottom - 0.02 * s), &br, (0.012 * s).max(0.8), None);
    }
    rt.DrawGeometry(&g, &br, (0.02 * s).max(1.0), None);
    br.SetColor(&col(0.78, 0.80, 0.83, 1.0)); // aro
    rt.FillRoundedRectangle(&comum::rr(rf(cx - wt / 2.0 - 0.03 * s, top - 0.035 * s, cx + wt / 2.0 + 0.03 * s, top + 0.035 * s), 0.03 * s, 0.03 * s), &br);
}
/// reduz (média por área, sem serrilhado) se passar de max_side
pub fn downscale(img: &mut Img, max_side: u32) {
    let (w, h) = (img.w, img.h);
    if w == 0 || h == 0 || (w <= max_side && h <= max_side) || img.px.len() < (w * h * 4) as usize {
        return;
    }
    let k = max_side as f64 / w.max(h) as f64;
    let (nw, nh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
    let (sx, sy) = (w as f64 / nw as f64, h as f64 / nh as f64);
    let mut out = vec![0u8; (nw * nh * 4) as usize];
    for y in 0..nh {
        let (y0, y1) = (y as f64 * sy, y as f64 * sy + sy);
        for x in 0..nw {
            let (x0, x1) = (x as f64 * sx, x as f64 * sx + sx);
            let (mut acc, mut area) = ([0f64; 4], 0f64);
            let mut yy = y0 as u32;
            while yy < h && (yy as f64) < y1 {
                let wy = ((yy + 1) as f64).min(y1) - (yy as f64).max(y0);
                let mut xx = x0 as u32;
                while xx < w && (xx as f64) < x1 {
                    let wg = wy * (((xx + 1) as f64).min(x1) - (xx as f64).max(x0));
                    let p = ((yy * w + xx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += img.px[p + c] as f64 * wg;
                    }
                    area += wg;
                    xx += 1;
                }
                yy += 1;
            }
            let o = ((y * nw + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (acc[c] / area).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    img.px = out;
    img.w = nw;
    img.h = nh;
}

/// Normaliza um ícone personalizado para o padrão visual do macOS (corpo de ~824/1024 = 80,47% do quadrado,
/// centralizado). Ignora sombras fracas (alfa < 180) e saliências 3D (VS Code, Preview) ao detectar o corpo
/// quadrado arredondado, preservando o tamanho de quem já está dentro da tolerância (77,5%..83,0%).
pub fn normalize_mac_icon(img: &mut Img) {
    const SOLID_A: u8 = 180;
    const FALLBACK_A: u8 = 25;
    const TARGET_BODY: f32 = 824.0 / 1024.0;

    let (w, h) = (img.w, img.h);
    if w == 0 || h == 0 || img.px.len() < w as usize * h as usize * 4 {
        return;
    }

    let scan = |thresh: u8| -> Option<(u32, u32, u32, u32, Vec<u32>, Vec<u32>, u32, u32)> {
        let mut x0 = w;
        let mut y0 = h;
        let mut x1 = 0u32;
        let mut y1 = 0u32;
        let mut found = false;
        let mut row_cnt = vec![0u32; h as usize];
        let mut col_cnt = vec![0u32; w as usize];
        for y in 0..h {
            let row_off = (y * w) as usize;
            for x in 0..w {
                if img.px[(row_off + x as usize) * 4 + 3] >= thresh {
                    found = true;
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                    row_cnt[y as usize] += 1;
                    col_cnt[x as usize] += 1;
                }
            }
        }
        if !found {
            return None;
        }
        let max_row = *row_cnt.iter().max().unwrap_or(&0);
        let max_col = *col_cnt.iter().max().unwrap_or(&0);
        Some((x0, y0, x1, y1, row_cnt, col_cnt, max_row, max_col))
    };

    let (thresh, all_x0, all_y0, all_x1, all_y1, row_cnt, col_cnt, max_row, max_col) =
        if let Some(s) = scan(SOLID_A) {
            (SOLID_A, s.0, s.1, s.2, s.3, s.4, s.5, s.6, s.7)
        } else if let Some(s) = scan(FALLBACK_A) {
            (FALLBACK_A, s.0, s.1, s.2, s.3, s.4, s.5, s.6, s.7)
        } else {
            return;
        };

    let mut core_x0 = w;
    let mut core_x1 = 0u32;
    for (x, &c) in col_cnt.iter().enumerate() {
        if c * 2 >= max_col {
            let xu = x as u32;
            core_x0 = core_x0.min(xu);
            core_x1 = core_x1.max(xu);
        }
    }
    let mut core_y0 = h;
    let mut core_y1 = 0u32;
    for (y, &c) in row_cnt.iter().enumerate() {
        if c * 2 >= max_row {
            let yu = y as u32;
            core_y0 = core_y0.min(yu);
            core_y1 = core_y1.max(yu);
        }
    }

    let all_max = (all_x1 - all_x0 + 1).max(all_y1 - all_y0 + 1) as f32;
    let (bx0, by0, bx1, by1) = if core_x0 <= core_x1 && core_y0 <= core_y1 {
        let core_w = (core_x1 - core_x0 + 1) as f32;
        let core_h = (core_y1 - core_y0 + 1) as f32;
        let aspect_ok = core_h > 0.0 && (0.88..=1.14).contains(&(core_w / core_h));
        let eps = (all_max * 0.025).max(2.0);
        let flush_edges = [
            (core_x0 - all_x0) as f32 <= eps,
            (all_x1 - core_x1) as f32 <= eps,
            (core_y0 - all_y0) as f32 <= eps,
            (all_y1 - core_y1) as f32 <= eps,
        ]
        .into_iter()
        .filter(|&b| b)
        .count();
        let sample_ok = |fx: f32, fy: f32| -> bool {
            let sx = (core_x0 as f32 + fx * (core_w - 1.0)).round().clamp(0.0, (w - 1) as f32) as u32;
            let sy = (core_y0 as f32 + fy * (core_h - 1.0)).round().clamp(0.0, (h - 1) as f32) as u32;
            img.px[((sy * w + sx) * 4 + 3) as usize] >= thresh
        };
        let midpoints_ok = [(0.5, 0.06), (0.5, 0.94), (0.06, 0.5), (0.94, 0.5), (0.5, 0.5)]
            .iter()
            .all(|&(fx, fy)| sample_ok(fx, fy));
        if aspect_ok && flush_edges >= 2 && midpoints_ok {
            (core_x0 as f32, core_y0 as f32, (core_x1 + 1) as f32, (core_y1 + 1) as f32)
        } else {
            (all_x0 as f32, all_y0 as f32, (all_x1 + 1) as f32, (all_y1 + 1) as f32)
        }
    } else {
        (all_x0 as f32, all_y0 as f32, (all_x1 + 1) as f32, (all_y1 + 1) as f32)
    };

    let body_w = bx1 - bx0;
    let body_h = by1 - by0;
    let body_side = body_w.max(body_h);
    if body_side <= 0.0 {
        return;
    }
    let body_cx = bx0 + body_w * 0.5;
    let body_cy = by0 + body_h * 0.5;

    if w == h {
        let wf = w as f32;
        let fill = body_side / wf;
        if (0.775..=0.830).contains(&fill)
            && (body_cx - wf * 0.5).abs() <= 0.03 * wf
            && (body_cy - wf * 0.5).abs() <= 0.03 * wf
        {
            return;
        }
    }

    let out_side = w.max(h);
    let out_f = out_side as f32;
    let mut scale = (TARGET_BODY * out_f) / body_side;
    let dx_max = (body_cx - all_x0 as f32).max((all_x1 + 1) as f32 - body_cx);
    let dy_max = (body_cy - all_y0 as f32).max((all_y1 + 1) as f32 - body_cy);
    let max_half = dx_max.max(dy_max);
    if max_half > 0.0 {
        scale = scale.min((out_f * 0.5) / max_half);
    }
    if scale <= 0.0 {
        return;
    }

    let mut out = vec![0u8; (out_side * out_side * 4) as usize];
    let inv_scale = 1.0f64 / scale as f64;
    let half_out = out_f as f64 * 0.5;
    let cx = body_cx as f64;
    let cy = body_cy as f64;

    if scale < 1.0 {
        let (wf, hf) = (w as f64, h as f64);
        for y in 0..out_side {
            let sy0 = cy + (y as f64 - half_out) * inv_scale;
            let sy1 = cy + ((y + 1) as f64 - half_out) * inv_scale;
            if sy1 <= 0.0 || sy0 >= hf {
                continue;
            }
            let total_sy = sy1 - sy0;
            let iy0 = sy0.floor().max(0.0) as u32;
            let iy1 = sy1.ceil().min(hf) as u32;
            for x in 0..out_side {
                let sx0 = cx + (x as f64 - half_out) * inv_scale;
                let sx1 = cx + ((x + 1) as f64 - half_out) * inv_scale;
                if sx1 <= 0.0 || sx0 >= wf {
                    continue;
                }
                let box_area = (sx1 - sx0) * total_sy;
                if box_area <= 0.0 {
                    continue;
                }
                let ix0 = sx0.floor().max(0.0) as u32;
                let ix1 = sx1.ceil().min(wf) as u32;
                let mut acc = [0.0f64; 4];
                for yy in iy0..iy1 {
                    let wy = ((yy + 1) as f64).min(sy1) - (yy as f64).max(sy0);
                    if wy <= 0.0 {
                        continue;
                    }
                    let row_off = (yy * w) as usize;
                    for xx in ix0..ix1 {
                        let wx = ((xx + 1) as f64).min(sx1) - (xx as f64).max(sx0);
                        if wx <= 0.0 {
                            continue;
                        }
                        let wg = wx * wy;
                        let p = (row_off + xx as usize) * 4;
                        for c in 0..4 {
                            acc[c] += img.px[p + c] as f64 * wg;
                        }
                    }
                }
                let o = ((y * out_side + x) * 4) as usize;
                for c in 0..4 {
                    out[o + c] = (acc[c] / box_area).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    } else {
        let sample_px = |ix: i32, iy: i32, c: usize| -> f64 {
            if ix < 0 || iy < 0 || ix >= w as i32 || iy >= h as i32 {
                0.0
            } else {
                img.px[((iy as u32 * w + ix as u32) * 4) as usize + c] as f64
            }
        };
        for y in 0..out_side {
            let sy = cy + (y as f64 + 0.5 - half_out) * inv_scale - 0.5;
            if sy < -1.0 || sy > h as f64 {
                continue;
            }
            let iy = sy.floor() as i32;
            let fy = sy - iy as f64;
            for x in 0..out_side {
                let sx = cx + (x as f64 + 0.5 - half_out) * inv_scale - 0.5;
                if sx < -1.0 || sx > w as f64 {
                    continue;
                }
                let ix = sx.floor() as i32;
                let fx = sx - ix as f64;
                let o = ((y * out_side + x) * 4) as usize;
                for c in 0..4 {
                    let v00 = sample_px(ix, iy, c);
                    let v01 = sample_px(ix + 1, iy, c);
                    let v10 = sample_px(ix, iy + 1, c);
                    let v11 = sample_px(ix + 1, iy + 1, c);
                    let v = (v00 * (1.0 - fx) + v01 * fx) * (1.0 - fy)
                        + (v10 * (1.0 - fx) + v11 * fx) * fy;
                    out[o + c] = v.round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    img.px = out;
    img.w = out_side;
    img.h = out_side;
}

/// chave dos caches de bitmaps: o dispositivo da GPU quando o alvo é um contexto dele (a superfície do vidro devolve um
/// contexto novo a cada BeginDraw, e o cache por contexto era jogado fora a cada quadro: ícones piscando), senão o alvo
pub fn chave_alvo(rt: &ID2D1RenderTarget) -> usize {
    rt.cast::<ID2D1DeviceContext>()
        .ok()
        .and_then(|dc| unsafe { dc.GetDevice() }.ok())
        .map(|d| d.as_raw() as usize)
        .unwrap_or(rt.as_raw() as usize)
}

#[cfg(test)]
mod normalize_tests {
    use super::*;

    fn make_squircle(w: u32, h: u32, x0: u32, y0: u32, x1: u32, y1: u32, r_frac: f32) -> Img {
        let mut px = vec![0u8; (w * h * 4) as usize];
        let bw = (x1 - x0) as f32;
        let bh = (y1 - y0) as f32;
        let r = bw.min(bh) * r_frac;
        let cx = x0 as f32 + bw * 0.5;
        let cy = y0 as f32 + bh * 0.5;
        for y in 0..h {
            for x in 0..w {
                let qx = ((x as f32 + 0.5 - cx).abs() - (bw * 0.5 - r)).max(0.0);
                let qy = ((y as f32 + 0.5 - cy).abs() - (bh * 0.5 - r)).max(0.0);
                if (qx * qx + qy * qy).sqrt() <= r {
                    let o = ((y * w + x) * 4) as usize;
                    px[o] = 200;
                    px[o + 1] = 120;
                    px[o + 2] = 60;
                    px[o + 3] = 255;
                }
            }
        }
        Img { w, h, px }
    }

    fn make_circle(size: u32, cx: f32, cy: f32, radius: f32) -> Img {
        let mut px = vec![0u8; (size * size * 4) as usize];
        for y in 0..size {
            for x in 0..size {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                if dx * dx + dy * dy <= radius * radius {
                    let o = ((y * size + x) * 4) as usize;
                    px[o] = 40;
                    px[o + 1] = 180;
                    px[o + 2] = 220;
                    px[o + 3] = 255;
                }
            }
        }
        Img { w: size, h: size, px }
    }

    fn solid_bbox(img: &Img) -> (u32, u32, u32, u32) {
        let (mut x0, mut y0, mut x1, mut y1) = (img.w, img.h, 0u32, 0u32);
        for y in 0..img.h {
            for x in 0..img.w {
                if img.px[((y * img.w + x) * 4 + 3) as usize] >= 180 {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        (x0, y0, x1, y1)
    }

    fn fill_ratio(img: &Img) -> (f32, f32, f32) {
        let (x0, y0, x1, y1) = solid_bbox(img);
        let bw = (x1 - x0 + 1) as f32;
        let bh = (y1 - y0 + 1) as f32;
        let cx = x0 as f32 + bw * 0.5;
        let cy = y0 as f32 + bh * 0.5;
        (bw.max(bh) / img.w as f32, cx / img.w as f32, cy / img.h as f32)
    }

    #[test]
    fn hig_squircle_is_untouched() {
        let orig = make_squircle(512, 512, 52, 52, 460, 460, 0.225);
        let mut img = Img { w: orig.w, h: orig.h, px: orig.px.clone() };
        normalize_mac_icon(&mut img);
        assert_eq!(img.w, orig.w);
        assert_eq!(img.h, orig.h);
        assert_eq!(img.px, orig.px);
    }

    #[test]
    fn hig_squircle_with_protrusion_is_untouched() {
        let mut orig = make_squircle(512, 512, 52, 52, 460, 460, 0.225);
        for y in 4..492 {
            for x in 240..272 {
                let o = ((y * 512 + x) * 4) as usize;
                orig.px[o] = 255;
                orig.px[o + 1] = 255;
                orig.px[o + 2] = 255;
                orig.px[o + 3] = 255;
            }
        }
        let mut img = Img { w: orig.w, h: orig.h, px: orig.px.clone() };
        normalize_mac_icon(&mut img);
        assert_eq!(img.px, orig.px);
    }

    #[test]
    fn full_bleed_squircle_scales_to_hig() {
        let mut img = make_squircle(256, 256, 0, 0, 256, 256, 0.225);
        normalize_mac_icon(&mut img);
        let (fill, cx, cy) = fill_ratio(&img);
        assert!((0.79..=0.82).contains(&fill), "fill={fill}");
        assert!((0.48..=0.52).contains(&cx), "cx={cx}");
        assert!((0.48..=0.52).contains(&cy), "cy={cy}");
    }

    #[test]
    fn mt_squircle_scales_to_hig() {
        let mut img = make_squircle(128, 128, 8, 8, 120, 120, 0.225);
        normalize_mac_icon(&mut img);
        let (fill, cx, cy) = fill_ratio(&img);
        assert!((0.79..=0.82).contains(&fill), "fill={fill}");
        assert!((0.48..=0.52).contains(&cx), "cx={cx}");
        assert!((0.48..=0.52).contains(&cy), "cy={cy}");
    }

    #[test]
    fn full_bleed_circle_scales_diameter_to_hig() {
        let mut img = make_circle(256, 128.0, 128.0, 127.0);
        normalize_mac_icon(&mut img);
        let (fill, cx, cy) = fill_ratio(&img);
        assert!((0.79..=0.82).contains(&fill), "circle fill={fill}");
        assert!((0.48..=0.52).contains(&cx), "cx={cx}");
        assert!((0.48..=0.52).contains(&cy), "cy={cy}");
    }

    #[test]
    fn hig_circle_is_untouched() {
        let orig = make_circle(256, 128.0, 128.0, 103.0);
        let mut img = Img { w: orig.w, h: orig.h, px: orig.px.clone() };
        normalize_mac_icon(&mut img);
        assert_eq!(img.px, orig.px);
    }

    #[test]
    fn undersized_offcenter_scales_up_and_centers() {
        let mut img = make_squircle(256, 256, 10, 20, 150, 160, 0.225);
        normalize_mac_icon(&mut img);
        let (fill, cx, cy) = fill_ratio(&img);
        assert!((0.79..=0.82).contains(&fill), "fill={fill}");
        assert!((0.48..=0.52).contains(&cx), "cx={cx}");
        assert!((0.48..=0.52).contains(&cy), "cy={cy}");
    }

    #[test]
    fn nonsquare_rect_squares_and_normalizes() {
        let mut img = make_squircle(200, 100, 0, 0, 200, 100, 0.15);
        normalize_mac_icon(&mut img);
        assert_eq!(img.w, 200);
        assert_eq!(img.h, 200);
        let (fill, cx, cy) = fill_ratio(&img);
        assert!((0.79..=0.82).contains(&fill), "fill={fill}");
        assert!((0.48..=0.52).contains(&cx), "cx={cx}");
        assert!((0.48..=0.52).contains(&cy), "cy={cy}");
    }

    #[test]
    fn idempotent_after_first_pass() {
        let mut img = make_squircle(256, 256, 0, 0, 256, 256, 0.225);
        normalize_mac_icon(&mut img);
        let once = img.px.clone();
        normalize_mac_icon(&mut img);
        assert_eq!(img.px, once);
    }

    #[test]
    fn protrusion_safety_clamp_prevents_clipping() {
        let mut img = make_squircle(256, 256, 38, 38, 218, 218, 0.225);
        for y in 0..256 {
            for x in 120..136 {
                let o = ((y * 256 + x) * 4) as usize;
                img.px[o] = 255;
                img.px[o + 1] = 255;
                img.px[o + 2] = 255;
                img.px[o + 3] = 255;
            }
        }
        normalize_mac_icon(&mut img);
        let (_, y0, _, y1) = solid_bbox(&img);
        assert!(y0 <= 4 && y1 >= 251, "y0={y0}, y1={y1}");
    }
}
