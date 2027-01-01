//! Captura de Tela (src\captura\main.cpp): Cmd+Shift+3/4/5 do macOS. Fica residente ("SequoiaCapturaMsg" recebe a
//! mensagem registrada "SequoiaCaptura": wParam 3 tela inteira, 4 região/janela, 5 barra; lParam 1 = só para a área de
//! transferência). A tela é congelada no atalho; janelas por monitor mostram a foto com a mira, o escurecimento e a barra.
//! A janela sozinha vem pela Windows.Graphics.Capture, com cantos e a sombra do Mac em PNG transparente.
//! Linha de comando: /3 /4 /5 [/c], /residente, /sair (como o C++).
//! Teste sem tocar na tela de verdade: --foto saida.png desenha a barra do Win+Shift+5 sobre uma tela sintética;
//! --foto-sombra saida.png grava uma janela sintética com os cantos e a sombra.
#![windows_subsystem = "windows"]

use std::ffi::c_void;

use comum::app2d::{self, d2d, dw, salvar_png};
use comum::windows::core::*;
use comum::windows::Graphics::Capture::*;
use comum::windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use comum::windows::Graphics::DirectX::DirectXPixelFormat;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Dxgi::IDXGIDevice;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::System::Com::StructuredStorage::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::*;
use comum::windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::System::Ole::*;
use comum::windows::Win32::System::Performance::*;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::System::WinRT::Direct3D11::*;
use comum::windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const WM_APP_KEY: u32 = WM_APP + 1;
const T_COUNT: usize = 7;

// ---------------------------------------------------------------- opções (Shell\captura.txt)
#[derive(Clone)]
struct Cfg {
    dest: i32, // 0 Mesa, 1 Documentos, 2 Área de Transferência, 3 Imagens › Capturas de Tela, 4 Outro Local
    other: String,
    timer: i32,
    mode: i32,
    thumb: bool,
    remember: bool,
    pointer: bool,
    copiar: bool,
    has_sel: bool,
    sel: RECT,
}
impl Default for Cfg {
    fn default() -> Self {
        Cfg { dest: 3, other: String::new(), timer: 0, mode: 2, thumb: true, remember: true, pointer: false, copiar: true, has_sel: false, sel: RECT::default() }
    }
}
fn load_cfg() -> Cfg {
    let mut c = Cfg::default();
    for l in app2d::read_lines(&data_path("captura.txt")) {
        let l = l.trim_end();
        if l.starts_with('#') {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else { continue };
        let n: i32 = v.trim().parse().unwrap_or(0);
        match k {
            "destino" => c.dest = n.clamp(0, 4),
            "outro" => c.other = v.to_string(),
            "temporizador" => c.timer = if n == 5 || n == 10 { n } else { 0 },
            "modo" => c.mode = n.clamp(0, 2),
            "miniatura" => c.thumb = n != 0,
            "lembrar" => c.remember = n != 0,
            "ponteiro" => c.pointer = n != 0,
            "copiar" => c.copiar = n != 0,
            "selecao" => {
                let p: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if p.len() == 4 && p[2] - p[0] >= 4 && p[3] - p[1] >= 4 {
                    c.sel = RECT { left: p[0], top: p[1], right: p[2], bottom: p[3] };
                    c.has_sel = true;
                }
            }
            _ => {}
        }
    }
    c
}
fn save_cfg() {
    if a().foto {
        return;
    }
    let c = &a().cfg;
    let b = |x: bool| x as i32;
    let mut l = vec![
        "# Captura de Tela (WacOSScreenshot.exe): opções do menu Opções da barra (Win+Shift+5)".to_string(),
        format!("destino={}", c.dest),
        format!("temporizador={}", c.timer),
        format!("modo={}", c.mode),
        format!("miniatura={}", b(c.thumb)),
        format!("lembrar={}", b(c.remember)),
        format!("ponteiro={}", b(c.pointer)),
        format!("copiar={}", b(c.copiar)),
    ];
    if c.has_sel {
        l.push(format!("selecao={},{},{},{}", c.sel.left, c.sel.top, c.sel.right, c.sel.bottom));
    }
    if !c.other.is_empty() {
        l.push(format!("outro={}", c.other));
    }
    app2d::write_lines(&data_path("captura.txt"), &l);
}

// ---------------------------------------------------------------- monitores
#[allow(dead_code)] // h: o C++ guarda para a captura por monitor
#[derive(Clone, Copy, Default)]
struct Mon {
    h: HMONITOR,
    rc: RECT,
    work: RECT,
    sc: f32,
    primary: bool,
}
fn monitors() -> Vec<Mon> {
    unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(hm, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        (*(lp.0 as *mut Vec<Mon>)).push(Mon { h: hm, rc: mi.rcMonitor, work: mi.rcWork, sc: dx as f32 / 96.0, primary: mi.dwFlags & MONITORINFOF_PRIMARY != 0 });
        TRUE
    }
    let mut v: Vec<Mon> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
fn in_rc(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn mon_index_at(ms: &[Mon], p: POINT) -> Option<usize> {
    ms.iter().position(|m| in_rc(&m.rc, p)).or_else(|| ms.iter().position(|m| m.primary)).or(if ms.is_empty() { None } else { Some(0) })
}
fn center(r: &RECT) -> POINT {
    POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }
}
fn offset(r: RECT, dx: i32, dy: i32) -> RECT {
    RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}
fn norm(p: POINT, q: POINT) -> RECT {
    RECT { left: p.x.min(q.x), top: p.y.min(q.y), right: p.x.max(q.x), bottom: p.y.max(q.y) }
}

// ---------------------------------------------------------------- imagens (BGRA, alfa direto)
#[derive(Clone, Default)]
struct Img {
    w: i32,
    h: i32,
    px: Vec<u8>,
    alpha: bool,
}
#[derive(Default)]
struct Shot {
    vr: RECT,
    img: Img,
    cur: HCURSOR,
    cur_pt: POINT,
}
fn snap(s: &mut Shot) -> bool {
    unsafe {
        s.vr = RECT { left: GetSystemMetrics(SM_XVIRTUALSCREEN), top: GetSystemMetrics(SM_YVIRTUALSCREEN), right: 0, bottom: 0 };
        s.vr.right = s.vr.left + GetSystemMetrics(SM_CXVIRTUALSCREEN);
        s.vr.bottom = s.vr.top + GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let (w_, h) = (s.vr.right - s.vr.left, s.vr.bottom - s.vr.top);
        // vidro real do Shell: Dock, barra de menus e painéis ficam fora das capturas; na hora da foto, o Shell os mostra
        let vis = reg_msg("ShellCapturaVisivel");
        let vidro = find_window("ShellMensagens");
        if let Some(v) = vidro {
            let _ = SendMessageTimeoutW(v, vis, WPARAM(1), LPARAM(0), SMTO_ABORTIFHUNG, 300, None);
        }
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let mut ok = false;
        if let Ok(bm) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mdc, bm);
            ok = BitBlt(mdc, 0, 0, w_, h, sdc, s.vr.left, s.vr.top, SRCCOPY | CAPTUREBLT).is_ok();
            if let Some(v) = vidro {
                let _ = SendMessageTimeoutW(v, vis, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 300, None);
            }
            let _ = GdiFlush();
            if ok {
                let mut px = std::slice::from_raw_parts(bits as *const u8, (w_ * h * 4) as usize).to_vec();
                for i in (3..px.len()).step_by(4) {
                    px[i] = 255;
                }
                s.img = Img { w: w_, h, px, alpha: false };
            }
            SelectObject(mdc, old);
            let _ = DeleteObject(bm);
        }
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        s.cur = if GetCursorInfo(&mut ci).is_ok() && ci.flags == CURSOR_SHOWING { ci.hCursor } else { HCURSOR::default() };
        s.cur_pt = ci.ptScreenPos;
        ok
    }
}
fn crop(s: &Img, r: RECT) -> Img {
    let l = r.left.clamp(0, s.w);
    let rr_ = r.right.clamp(0, s.w);
    let t = r.top.clamp(0, s.h);
    let b = r.bottom.clamp(0, s.h);
    let (w_, h) = (rr_ - l, b - t);
    if w_ <= 0 || h <= 0 {
        return Img { alpha: s.alpha, ..Default::default() };
    }
    let mut px = vec![0u8; (w_ * h * 4) as usize];
    for y in 0..h as usize {
        let src = ((t as usize + y) * s.w as usize + l as usize) * 4;
        px[y * w_ as usize * 4..(y + 1) * w_ as usize * 4].copy_from_slice(&s.px[src..src + w_ as usize * 4]);
    }
    Img { w: w_, h, px, alpha: s.alpha }
}
/// o ponteiro do mouse (opção "Mostrar Ponteiro do Mouse") por cima de uma imagem opaca
fn draw_pointer(im: &mut Img, origin: POINT, c: HCURSOR, p: POINT) {
    if c.is_invalid() || im.w <= 0 || im.alpha {
        return;
    }
    unsafe {
        let mut ii = ICONINFO::default();
        if GetIconInfo(HICON(c.0), &mut ii).is_err() {
            return;
        }
        let (x, y) = (p.x - ii.xHotspot as i32 - origin.x, p.y - ii.yHotspot as i32 - origin.y);
        let _ = DeleteObject(ii.hbmMask);
        let _ = DeleteObject(ii.hbmColor);
        if x > im.w || y > im.h || x < -256 || y < -256 {
            return;
        }
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: im.w, biHeight: -im.h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut c_void = std::ptr::null_mut();
        if let Ok(bm) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            std::ptr::copy_nonoverlapping(im.px.as_ptr(), bits as *mut u8, im.px.len());
            let old = SelectObject(mdc, bm);
            let _ = DrawIconEx(mdc, x, y, HICON(c.0), 0, 0, 0, None, DI_NORMAL);
            let _ = GdiFlush();
            std::ptr::copy_nonoverlapping(bits as *const u8, im.px.as_mut_ptr(), im.px.len());
            for i in (3..im.px.len()).step_by(4) {
                im.px[i] = 255;
            }
            SelectObject(mdc, old);
            let _ = DeleteObject(bm);
        }
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
    }
}
fn wic() -> &'static IWICImagingFactory {
    &a().wic
}
fn encode_png(im: &Img, dpi: f32, st: &IStream) -> bool {
    (|| -> Result<()> {
        unsafe {
            let enc = wic().CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            enc.Initialize(st, WICBitmapEncoderNoCache)?;
            let mut fr: Option<IWICBitmapFrameEncode> = None;
            let mut bag: Option<IPropertyBag2> = None;
            enc.CreateNewFrame(&mut fr, &mut bag)?;
            let fr = fr.ok_or_else(|| Error::from(E_FAIL))?;
            fr.Initialize(bag.as_ref())?;
            fr.SetSize(im.w as u32, im.h as u32)?;
            fr.SetResolution(dpi as f64, dpi as f64)?; // como o Mac grava 144 ppp nas telas Retina
            let mut fmt = if im.alpha { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
            fr.SetPixelFormat(&mut fmt)?;
            if fmt == GUID_WICPixelFormat32bppBGRA {
                let mut b = im.px.clone();
                if !im.alpha {
                    for i in (3..b.len()).step_by(4) {
                        b[i] = 255;
                    }
                }
                fr.WritePixels(im.h as u32, im.w as u32 * 4, &b)?;
            } else {
                let stride = (im.w as usize * 3 + 3) & !3;
                let mut b = vec![0u8; stride * im.h as usize];
                for y in 0..im.h as usize {
                    for x in 0..im.w as usize {
                        let s = (y * im.w as usize + x) * 4;
                        let d = y * stride + x * 3;
                        b[d..d + 3].copy_from_slice(&im.px[s..s + 3]);
                    }
                }
                fr.WritePixels(im.h as u32, stride as u32, &b)?;
            }
            fr.Commit()?;
            enc.Commit()
        }
    })()
    .is_ok()
}
fn save_png(im: &Img, dpi: f32, path: &str) -> bool {
    let ok = (|| unsafe {
        let s = wic().CreateStream().ok()?;
        let p = wz(path);
        s.InitializeFromFilename(pc(&p), GENERIC_WRITE.0).ok()?;
        encode_png(im, dpi, &s.cast().ok()?).then_some(())
    })()
    .is_some();
    if !ok {
        let _ = std::fs::remove_file(path);
    }
    ok
}
/// área de transferência: "PNG" (com transparência) e CF_DIB (sobre branco, para quem não lê PNG)
fn to_clipboard(im: &Img, dpi: f32) -> bool {
    unsafe {
        let mut png = HGLOBAL::default();
        if let Ok(ms) = CreateStreamOnHGlobal(HGLOBAL::default(), true) {
            if encode_png(im, dpi, &ms) {
                let mut stt = STATSTG::default();
                let _ = ms.Stat(&mut stt, STATFLAG_NONAME);
                if let Ok(src) = GetHGlobalFromStream(&ms) {
                    let n = stt.cbSize as usize;
                    if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, n) {
                        std::ptr::copy_nonoverlapping(GlobalLock(src) as *const u8, GlobalLock(g) as *mut u8, n);
                        let _ = GlobalUnlock(g);
                        let _ = GlobalUnlock(src);
                        png = g;
                    }
                }
            }
        }
        let row = im.w as usize * 4;
        let hdr = std::mem::size_of::<BITMAPINFOHEADER>();
        let mut dib = HGLOBAL::default();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, hdr + row * im.h as usize) {
            let p = GlobalLock(g) as *mut u8;
            let ppm = (dpi / 0.0254).round() as i32;
            let bh = BITMAPINFOHEADER { biSize: hdr as u32, biWidth: im.w, biHeight: im.h, biPlanes: 1, biBitCount: 32, biXPelsPerMeter: ppm, biYPelsPerMeter: ppm, ..Default::default() };
            std::ptr::copy_nonoverlapping(&bh as *const _ as *const u8, p, hdr);
            let d = std::slice::from_raw_parts_mut(p.add(hdr), row * im.h as usize);
            for y in 0..im.h as usize {
                // de baixo para cima
                let s = &im.px[(im.h as usize - 1 - y) * row..][..row];
                let o = &mut d[y * row..][..row];
                for x in 0..im.w as usize {
                    let al = if im.alpha { s[x * 4 + 3] as u32 } else { 255 };
                    for k in 0..3 {
                        o[x * 4 + k] = ((s[x * 4 + k] as u32 * al + 255 * (255 - al) + 127) / 255) as u8;
                    }
                    o[x * 4 + 3] = 255;
                }
            }
            let _ = GlobalUnlock(g);
            dib = g;
        }
        let mut ok = false;
        for _ in 0..10 {
            ok = OpenClipboard(a().msg).is_ok();
            if ok {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if ok {
            let _ = EmptyClipboard();
            if !dib.is_invalid() && SetClipboardData(8 /* CF_DIB */, HANDLE(dib.0)).is_ok() {
                dib = HGLOBAL::default();
            }
            if !png.is_invalid() && SetClipboardData(RegisterClipboardFormatW(w!("PNG")), HANDLE(png.0)).is_ok() {
                png = HGLOBAL::default();
            }
            let _ = CloseClipboard();
        }
        if !dib.is_invalid() {
            let _ = GlobalFree(dib);
        }
        if !png.is_invalid() {
            let _ = GlobalFree(png);
        }
        ok
    }
}

// ---------------------------------------------------------------- janelas
#[derive(Clone, Copy)]
struct WinItem {
    h: HWND,
    r: RECT,
}
fn efb_of(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut c_void, std::mem::size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    r
}
fn list_windows() -> Vec<WinItem> {
    let mut v = Vec::new();
    unsafe {
        let me = GetCurrentProcessId();
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            let next = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            let mut cloaked = BOOL(0);
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, 4);
            let mut skip = !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || pid == me || ex & WS_EX_TRANSPARENT.0 != 0 || cloaked.as_bool();
            if !skip && ex & WS_EX_LAYERED.0 != 0 {
                let (mut key, mut al, mut fl) = (COLORREF(0), 255u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
                if GetLayeredWindowAttributes(h, Some(&mut key), Some(&mut al), Some(&mut fl)).is_ok() && fl.0 & LWA_ALPHA.0 != 0 && al == 0 {
                    skip = true;
                }
            }
            if !skip {
                let r = efb_of(h);
                let mut cls = [0u16; 64];
                let n = GetClassNameW(h, &mut cls);
                let c = from_w(&cls[..n as usize]);
                if r.right - r.left >= 8 && r.bottom - r.top >= 8 && !matches!(c.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd") {
                    v.push(WinItem { h, r });
                }
            }
            h = next;
        }
    }
    v
}
/// Windows.Graphics.Capture de uma janela só (ou de um monitor): a imagem inteira mesmo coberta.
/// Numa thread MTA com o próprio dispositivo Direct3D (como o C++, que não pode travar a thread da janela).
fn wgc_capture(h: HWND, efb: RECT, mon: Option<HMONITOR>) -> Option<Img> {
    let (hh, mm) = (h.0 as isize, mon.map(|m| m.0 as isize));
    std::thread::spawn(move || -> Option<Img> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let r = (|| -> Result<Option<Img>> {
                let (mut dev, mut ctx) = (None, None);
                D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
                let (dev, ctx): (ID3D11Device, ID3D11DeviceContext) = (dev.unwrap(), ctx.unwrap());
                let dx: IDXGIDevice = dev.cast()?;
                let wdev: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dx)?.cast()?;
                if !GraphicsCaptureSession::IsSupported()? {
                    return Ok(None);
                }
                let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
                let item: GraphicsCaptureItem = match mm {
                    Some(m) => interop.CreateForMonitor(HMONITOR(m as *mut c_void))?,
                    None => interop.CreateForWindow(HWND(hh as *mut c_void))?,
                };
                let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&wdev, DirectXPixelFormat::B8G8R8A8UIntNormalized, 1, item.Size()?)?;
                let ses = pool.CreateCaptureSession(&item)?;
                let _ = ses.SetIsCursorCaptureEnabled(false);
                let _ = ses.SetIsBorderRequired(false);
                ses.StartCapture()?;
                let mut f = None;
                for _ in 0..120 {
                    if let Ok(x) = pool.TryGetNextFrame() {
                        f = Some(x);
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let mut out = None;
                if let Some(f) = f {
                    let access: IDirect3DDxgiInterfaceAccess = f.Surface()?.cast()?;
                    let tex: ID3D11Texture2D = access.GetInterface()?;
                    let mut d = D3D11_TEXTURE2D_DESC::default();
                    tex.GetDesc(&mut d);
                    let cs = f.ContentSize()?;
                    let (fw, fh) = (cs.Width.min(d.Width as i32), cs.Height.min(d.Height as i32));
                    // o quadro é a janela inteira (com a borda invisível) ou só a parte visível (EXTENDED_FRAME_BOUNDS)
                    let mut wr = efb;
                    if mm.is_none() {
                        let _ = GetWindowRect(HWND(hh as *mut c_void), &mut wr);
                    }
                    let mut s = RECT { left: 0, top: 0, right: efb.right - efb.left, bottom: efb.bottom - efb.top };
                    if fw == wr.right - wr.left && fh == wr.bottom - wr.top {
                        s = offset(s, efb.left - wr.left, efb.top - wr.top);
                    }
                    s = RECT { left: s.left.clamp(0, fw), right: s.right.clamp(0, fw), top: s.top.clamp(0, fh), bottom: s.bottom.clamp(0, fh) };
                    let sd = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, MipLevels: 1, ArraySize: 1, ..d };
                    let mut stg = None;
                    if s.right - s.left >= 4 && s.bottom - s.top >= 4 && dev.CreateTexture2D(&sd, None, Some(&mut stg)).is_ok() {
                        let stg = stg.unwrap();
                        ctx.CopyResource(&stg, &tex);
                        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                        if ctx.Map(&stg, 0, D3D11_MAP_READ, 0, Some(&mut m)).is_ok() {
                            let (w_, h_) = (s.right - s.left, s.bottom - s.top);
                            let mut px = vec![0u8; (w_ * h_ * 4) as usize];
                            for y in 0..h_ as usize {
                                let src = (m.pData as *const u8).add((s.top as usize + y) * m.RowPitch as usize + s.left as usize * 4);
                                std::ptr::copy_nonoverlapping(src, px.as_mut_ptr().add(y * w_ as usize * 4), w_ as usize * 4);
                            }
                            ctx.Unmap(&stg, 0);
                            out = Some(Img { w: w_, h: h_, px, alpha: true });
                        }
                    }
                    let _ = f.Close();
                }
                let _ = ses.Close();
                let _ = pool.Close();
                Ok(out)
            })();
            CoUninitialize();
            r.ok().flatten()
        }
    })
    .join()
    .ok()
    .flatten()
}
/// cantos arredondados do Windows 11 (alfa direto)
fn corners(im: &mut Img, r: f32) {
    let rr_ = r.ceil() as i32;
    for y in 0..rr_.min(im.h) {
        for x in 0..rr_.min(im.w) {
            let (dx, dy) = (r - (x as f32 + 0.5), r - (y as f32 + 0.5));
            let al = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
            if al >= 1.0 {
                continue;
            }
            for xx in [x, im.w - 1 - x] {
                for yy in [y, im.h - 1 - y] {
                    let i = ((yy * im.w + xx) * 4 + 3) as usize;
                    im.px[i] = (im.px[i] as f32 * al).round() as u8;
                }
            }
        }
    }
}
fn erf(x: f32) -> f32 {
    // Abramowitz e Stegun 7.1.26 (o Rust estável não tem erf)
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    if x >= 0.0 {
        y
    } else {
        -y
    }
}
/// perfil 1D do desfoque gaussiano de um intervalo [a, b] (a sombra de um retângulo é o produto de dois)
fn profile(n: i32, a_: f32, b: f32, sig: f32) -> Vec<f32> {
    let k = 1.0 / (sig * std::f32::consts::SQRT_2);
    (0..n).map(|i| 0.5 * (erf((i as f32 + 0.5 - a_) * k) - erf((i as f32 + 0.5 - b) * k))).collect()
}
/// a sombra das janelas do Mac em volta da foto (PNG transparente)
fn with_shadow(win: &Img, sc: f32) -> Img {
    let (sig, off) = (17.0 * sc, 13.0 * sc);
    let side = (2.6 * sig).ceil() as i32;
    let top = (side - off as i32).max(0);
    let bot = side + off as i32;
    let (ow, oh) = (win.w + 2 * side, win.h + top + bot);
    let mut px = vec![0u8; (ow * oh * 4) as usize];
    let (x0, x1, y0, y1) = (side as f32, (side + win.w) as f32, top as f32, (top + win.h) as f32);
    let (pxs, pys) = (profile(ow, x0 + 2.0 * sc, x1 - 2.0 * sc, sig), profile(oh, y0 + off, y1 + off, sig));
    let (qx, qy) = (profile(ow, x0, x1, 1.2 * sc), profile(oh, y0 + 0.5 * sc, y1 + 0.5 * sc, 1.2 * sc));
    for y in 0..oh {
        for x in 0..ow {
            let (a1, a2) = (0.48 * pxs[x as usize] * pys[y as usize], 0.28 * qx[x as usize] * qy[y as usize]);
            let as_ = 1.0 - (1.0 - a1) * (1.0 - a2);
            let (wx, wy) = (x - side, y - top);
            let s = (wx >= 0 && wy >= 0 && wx < win.w && wy < win.h).then(|| ((wy * win.w + wx) * 4) as usize);
            let aw = s.map(|i| win.px[i + 3] as f32 / 255.0).unwrap_or(0.0);
            let ao = aw + as_ * (1.0 - aw);
            if ao <= 0.0 {
                continue;
            }
            let d = ((y * ow + x) * 4) as usize;
            if let Some(i) = s {
                for k in 0..3 {
                    px[d + k] = (win.px[i + k] as f32 * aw / ao).round() as u8;
                }
            }
            px[d + 3] = (ao * 255.0).round() as u8;
        }
    }
    Img { w: ow, h: oh, px, alpha: true }
}
fn win11() -> bool {
    type Fn_ = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> i32;
    unsafe {
        let nt = GetModuleHandleW(w!("ntdll.dll")).unwrap_or_default();
        let Some(f) = comum::windows::Win32::System::LibraryLoader::GetProcAddress(nt, s!("RtlGetVersion")) else { return false };
        let f: Fn_ = std::mem::transmute(f);
        let mut os = OSVERSIONINFOW { dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32, ..Default::default() };
        f(&mut os) == 0 && os.dwBuildNumber >= 22000
    }
}
fn window_image(h: HWND, efb: RECT, shot: Option<&Shot>, shadow: bool, sc: f32) -> Img {
    let (ex, st) = unsafe { (GetWindowLongW(h, GWL_EXSTYLE) as u32, GetWindowLongW(h, GWL_STYLE) as u32) };
    let layered = ex & WS_EX_LAYERED.0 != 0;
    let mut im = match wgc_capture(h, efb, None) {
        Some(mut im) => {
            if layered {
                // transparência de verdade: tira a pré-multiplicação
                for p in im.px.chunks_mut(4) {
                    let al = p[3] as u32;
                    if al > 0 && al < 255 {
                        for k in 0..3 {
                            p[k] = (p[k] as u32 * 255 / al).min(255) as u8;
                        }
                    }
                }
            } else {
                for i in (3..im.px.len()).step_by(4) {
                    im.px[i] = 255;
                }
            }
            im
        }
        None => match shot {
            // sem a captura do Windows: o pedaço da foto da tela
            Some(s) => crop(&s.img, offset(efb, -s.vr.left, -s.vr.top)),
            None => Img::default(),
        },
    };
    if im.w <= 0 {
        return im;
    }
    im.alpha = true;
    if win11() && unsafe { !IsZoomed(h).as_bool() } && !layered && st & (WS_CAPTION.0 | WS_THICKFRAME.0) != 0 {
        corners(&mut im, 8.0 * sc);
    }
    if shadow {
        im = with_shadow(&im, sc);
    }
    im
}

// ---------------------------------------------------------------- desenho (Direct2D)
fn fmt(px: f32, wt: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    let key = ((px * 10.0).round() as i32, wt.0);
    if let Some(f) = a().fonts.iter().find(|x| x.0 == key) {
        return f.1.clone();
    }
    let f = cjk::format(dw(), &a().family, wt, DWRITE_FONT_STYLE_NORMAL, px, idioma::locale()).expect("fonte");
    unsafe {
        let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    }
    a().fonts.push((key, f.clone()));
    f
}
fn text_w(s: &str, f: &IDWriteTextFormat) -> f32 {
    unsafe {
        let Ok(l) = dw().CreateTextLayout(&w(s), f, 4000.0, 100.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.widthIncludingTrailingWhitespace
    }
}
fn text(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, s: &str, f: &IDWriteTextFormat, r: RectF, c: Cor, al: DWRITE_TEXT_ALIGNMENT) {
    unsafe {
        let _ = comum::cjk::alinhar(f, al);
        br.SetColor(&c);
        rt.DrawText(&w(s), f, &r, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
}
const LEAD: DWRITE_TEXT_ALIGNMENT = DWRITE_TEXT_ALIGNMENT_LEADING;

/// janela em camadas (miniatura, contagem regressiva): Direct2D num DIB e UpdateLayeredWindow
#[derive(Default)]
struct Layer {
    h: HWND,
    mdc: HDC,
    bm: HBITMAP,
    old: HGDIOBJ,
    bits: usize,
    w: i32,
    hh: i32,
    rt: Option<ID2D1DCRenderTarget>,
}
impl Layer {
    fn create(&mut self, cls: PCWSTR, proc_: WNDPROC, w_: i32, h: i32, ex: WINDOW_EX_STYLE) -> bool {
        unsafe {
            let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let mut wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, ..Default::default() };
            if GetClassInfoExW(hi, cls, &mut wc).is_err() {
                wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: proc_, hInstance: hi, lpszClassName: cls, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
                RegisterClassExW(&wc);
            }
            self.h = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | ex, cls, w!(""), WS_POPUP, 0, 0, w_, h, None, None, hi, None).unwrap_or_default();
            self.w = w_;
            self.hh = h;
            self.mdc = CreateCompatibleDC(None);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits: *mut c_void = std::ptr::null_mut();
            self.bm = CreateDIBSection(self.mdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap_or_default();
            self.bits = bits as usize;
            self.old = SelectObject(self.mdc, self.bm);
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            if let Ok(rt) = d2d().CreateDCRenderTarget(&props) {
                let rc = RECT { left: 0, top: 0, right: w_, bottom: h };
                let _ = rt.BindDC(self.mdc, &rc);
                self.rt = Some(rt);
            }
            !self.h.0.is_null() && !self.bm.is_invalid() && self.rt.is_some()
        }
    }
    fn show(&self, p: POINT, alpha: u8) {
        unsafe {
            let z = POINT::default();
            let sz = SIZE { cx: self.w, cy: self.hh };
            let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(self.h, None, Some(&p), Some(&sz), self.mdc, Some(&z), COLORREF(0), Some(&bf), ULW_ALPHA);
            if !IsWindowVisible(self.h).as_bool() {
                let _ = SetWindowPos(self.h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }
    fn destroy(&mut self) {
        unsafe {
            self.rt = None;
            if !self.mdc.is_invalid() {
                SelectObject(self.mdc, self.old);
                let _ = DeleteDC(self.mdc);
                self.mdc = HDC::default();
            }
            if !self.bm.is_invalid() {
                let _ = DeleteObject(self.bm);
                self.bm = HBITMAP::default();
            }
            if !self.h.0.is_null() {
                let _ = DestroyWindow(self.h);
                self.h = HWND::default();
            }
        }
    }
}

// ---------------------------------------------------------------- som, nome do arquivo, entrega
fn shutter() {
    let p = wz(&install_dir().join("sons").join("mac").join("Screen_Capture.wav").to_string_lossy());
    unsafe {
        let _ = PlaySoundW(pc(&p), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
    }
}
fn known(id: &GUID, flags: KNOWN_FOLDER_FLAG) -> String {
    unsafe {
        match SHGetKnownFolderPath(id, flags, None) {
            Ok(p) => {
                let s = from_w(p.as_wide());
                CoTaskMemFree(Some(p.0 as *const c_void));
                s
            }
            Err(_) => String::new(),
        }
    }
}
fn shots_folder() -> String {
    let d = known(&FOLDERID_Screenshots, KF_FLAG_CREATE);
    if !d.is_empty() {
        return d;
    }
    let p = known(&FOLDERID_Pictures, KNOWN_FOLDER_FLAG(0));
    if p.is_empty() {
        return p;
    }
    let d = format!("{p}\\Screenshots");
    let _ = std::fs::create_dir_all(&d);
    d
}
fn dest_folder() -> String {
    let c = &a().cfg;
    if c.dest == 4 && !c.other.is_empty() && std::path::Path::new(&c.other).is_dir() {
        return c.other.clone();
    }
    if c.dest == 3 || c.dest == 4 {
        let d = shots_folder();
        if !d.is_empty() {
            return d;
        }
    }
    known(if c.dest == 1 { &FOLDERID_Documents } else { &FOLDERID_Desktop }, KNOWN_FOLDER_FLAG(0))
}
/// "Outro Local…": escolher a pasta
fn pick_other_folder(owner: HWND) -> bool {
    unsafe {
        let Ok(d) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return false };
        let o = d.GetOptions().unwrap_or_default();
        let _ = d.SetOptions(o | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST);
        let t = wz(&tr("Salvar Capturas de Tela em"));
        let _ = d.SetTitle(pc(&t));
        let cur = wz(&dest_folder());
        if let Ok(it) = SHCreateItemFromParsingName::<_, _, IShellItem>(pc(&cur), None) {
            let _ = d.SetFolder(&it);
        }
        if d.Show(owner).is_err() {
            return false;
        }
        let Ok(it) = d.GetResult() else { return false };
        let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) else { return false };
        a().cfg.other = from_w(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const c_void));
        true
    }
}
/// a pasta da instalação atual (a do Shell, se estiver rodando), para abrir a Pré-Visualização e o Finder certos
fn app_dir() -> std::path::PathBuf {
    unsafe {
        if let Some(sh) = find_window("ShellMensagens") {
            let mut pid = 0;
            GetWindowThreadProcessId(sh, Some(&mut pid));
            if let Ok(pr) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid) {
                let mut b = [0u16; 520];
                let mut n = b.len() as u32;
                let ok = QueryFullProcessImageNameW(pr, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
                let _ = CloseHandle(pr);
                if ok {
                    if let Some(d) = std::path::Path::new(&from_w(&b[..n as usize])).parent() {
                        if d.join("WacOSPreview.exe").exists() {
                            return d.to_path_buf();
                        }
                    }
                }
            }
        }
    }
    let me = exe_dir();
    if me.join("WacOSPreview.exe").exists() {
        return me;
    }
    let inst = install_dir().join("bin");
    if inst.join("WacOSPreview.exe").exists() {
        return inst;
    }
    me
}
fn open_shot(path: &str) {
    let pv = app_dir().join("WacOSPreview.exe");
    if pv.exists() {
        unsafe {
            let mut cmd = wz(&format!("\"{}\" \"{path}\"", pv.display()));
            let (exe, dir) = (wz(&pv.to_string_lossy()), wz(&pv.parent().unwrap().to_string_lossy()));
            let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
            let mut pi = PROCESS_INFORMATION::default();
            if CreateProcessW(pc(&exe), PWSTR(cmd.as_mut_ptr()), None, None, FALSE, PROCESS_CREATION_FLAGS(0), None, pc(&dir), &si, &mut pi).is_ok() {
                let _ = AllowSetForegroundWindow(pi.dwProcessId);
                let _ = CloseHandle(pi.hThread);
                let _ = CloseHandle(pi.hProcess);
                return;
            }
        }
    }
    shell_open(path, None);
}
/// a ilha do Shell mostra "Captura feita" / "Captura copiada"
fn avisa_shell(clip: bool) {
    if let Some(sh) = find_window("ShellMensagens") {
        unsafe {
            let _ = PostMessageW(sh, reg_msg("ShellCapturaFeita"), WPARAM(clip as usize), LPARAM(0));
        }
    }
}
fn deliver(ims: &mut [Img], dpis: &[f32], clip: bool, wh: &Mon) {
    if ims.is_empty() || ims[0].w <= 0 {
        return;
    }
    shutter();
    if clip {
        if to_clipboard(&ims[0], dpis[0]) {
            avisa_shell(true);
        }
        return;
    }
    let folder = dest_folder();
    let st = app2d::local_now();
    let base = cf!(tr("Captura de Tela %04d-%02d-%02d às %02d.%02d.%02d"), st.wYear as i32, st.wMonth as i32, st.wDay as i32, st.wHour as i32, st.wMinute as i32, st.wSecond as i32);
    let mut first = String::new();
    for (i, im) in ims.iter().enumerate() {
        if im.w <= 0 {
            continue;
        }
        let name = if ims.len() > 1 { format!("{base} ({})", i + 1) } else { base.clone() };
        let mut path = format!("{folder}\\{name}.png");
        let mut n = 2;
        while std::path::Path::new(&path).exists() {
            path = format!("{folder}\\{name} {n}.png");
            n += 1;
        }
        if save_png(im, dpis[i], &path) {
            let p = wz(&path);
            unsafe { SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW | SHCNF_FLUSHNOWAIT, Some(p.as_ptr() as *const c_void), None) };
            if first.is_empty() {
                first = path;
            }
        }
    }
    if !first.is_empty() && a().cfg.copiar {
        to_clipboard(&ims[0], dpis[0]);
    }
    if !first.is_empty() {
        avisa_shell(false);
    }
    if a().cfg.thumb && !first.is_empty() {
        show_thumb(&ims[0], &first, wh);
    }
}

// ---------------------------------------------------------------- capturas
#[derive(Clone, Copy, PartialEq)]
enum JobKind {
    Screens,
    Region,
    Window,
}
#[derive(Clone, Copy)]
struct Job {
    kind: JobKind,
    r: RECT,
    w: HWND,
    mon: i32,
    clip: bool,
    shadow: bool,
}
impl Default for Job {
    fn default() -> Self {
        Job { kind: JobKind::Screens, r: RECT::default(), w: HWND::default(), mon: -1, clip: false, shadow: true }
    }
}
// Only the window thread touches the screenshot UI and output configuration.
const WM_WINDOW_READY: u32 = WM_APP + 2;
struct CaptureResult {
    pixels: Img,
    bounds: RECT,
    scale: f32,
    clip: bool,
}
static CAPTURE_RESULT: std::sync::Mutex<Option<CaptureResult>> = std::sync::Mutex::new(None);
static WINDOW_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn capture_window(j: Job, frozen: Option<Shot>) {
    use std::sync::atomic::Ordering;
    if !unsafe { IsWindow(j.w).as_bool() } || WINDOW_BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    let bounds = efb_of(j.w);
    let mons = monitors();
    let scale = mon_index_at(&mons, center(&bounds)).map(|i| mons[i].sc).unwrap_or(1.0);
    let (window, notify) = (j.w.0 as isize, a().msg.0 as isize);
    let fallback = frozen.map(|s| (s.vr, s.img));
    let (shadow, clip) = (j.shadow, j.clip);
    if std::thread::Builder::new().name("screenshot-window".into()).spawn(move || {
        let shot = fallback.map(|(vr, img)| Shot { vr, img, ..Default::default() });
        let pixels = window_image(HWND(window as *mut _), bounds, shot.as_ref(), shadow, scale);
        *CAPTURE_RESULT.lock().unwrap() = Some(CaptureResult { pixels, bounds, scale, clip });
        unsafe {
            if PostMessageW(HWND(notify as *mut _), WM_WINDOW_READY, WPARAM(0), LPARAM(0)).is_err() {
                CAPTURE_RESULT.lock().unwrap().take();
                WINDOW_BUSY.store(false, Ordering::Release);
            }
        }
    }).is_err() {
        WINDOW_BUSY.store(false, Ordering::Release);
    }
}

fn run(j: Job, frozen: Option<Shot>) {
    if j.kind == JobKind::Window {
        capture_window(j, frozen);
        return;
    }
    let mut fresh = Shot::default();
    let mons = monitors();
    let shot: &Shot = match frozen.as_ref() {
        Some(s) => s,
        None => {
            if j.kind != JobKind::Window {
                unsafe {
                    let _ = DwmFlush();
                }
                if !snap(&mut fresh) {
                    return;
                }
            }
            &fresh
        }
    };
    let mut ims: Vec<Img> = Vec::new();
    let mut dpis: Vec<f32> = Vec::new();
    let mut wh = mon_index_at(&mons, center(&j.r));
    let pointer = |im: &mut Img, o: POINT| {
        if a().cfg.pointer {
            draw_pointer(im, o, shot.cur, shot.cur_pt);
        }
    };
    match j.kind {
        JobKind::Screens => {
            for (i, m) in mons.iter().enumerate() {
                if j.mon >= 0 && i as i32 != j.mon {
                    continue;
                }
                let mut im = crop(&shot.img, offset(m.rc, -shot.vr.left, -shot.vr.top));
                pointer(&mut im, POINT { x: m.rc.left, y: m.rc.top });
                ims.push(im);
                dpis.push(96.0 * m.sc);
            }
            // a miniatura vai para o monitor principal (ou o escolhido); o principal primeiro, como a numeração do Mac
            wh = if j.mon >= 0 { Some(j.mon as usize) } else { mon_index_at(&mons, POINT::default()) };
            if j.mon < 0 {
                if let Some(p) = mons.iter().position(|m| m.primary).filter(|&p| p > 0 && p < ims.len()) {
                    ims.swap(0, p);
                    dpis.swap(0, p);
                }
            }
        }
        JobKind::Region => {
            let mut im = crop(&shot.img, offset(j.r, -shot.vr.left, -shot.vr.top));
            pointer(&mut im, POINT { x: j.r.left, y: j.r.top });
            ims.push(im);
            dpis.push(wh.map(|i| 96.0 * mons[i].sc).unwrap_or(96.0));
        }
        JobKind::Window => return,
    }
    let Some(wh) = wh else { return };
    deliver(&mut ims, &dpis, j.clip, &mons[wh]);
}

// ---------------------------------------------------------------- sessão interativa (Win+Shift+4 / 5)
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Screen,
    Window,
    Region,
}
#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    New,
    Move,
    Size,
    Bar,
    Click,
}
const B_CLOSE: usize = 0;
const B_SCREEN: usize = 1;
const B_WINDOW: usize = 2;
const B_REGION: usize = 3;
const B_RSCREEN: usize = 4;
const B_RREGION: usize = 5;
const B_OPTIONS: usize = 6;
const B_CAPTURE: usize = 7;
const B_COUNT: usize = 8;

#[derive(Default)]
struct Ov {
    h: HWND,
    m: Mon,
    rt: Option<ID2D1RenderTarget>,
    hrt: Option<ID2D1HwndRenderTarget>,
    bmp: Option<ID2D1Bitmap>,
    dash: Option<ID2D1StrokeStyle>,
}
struct Sess {
    on: bool,
    bar: bool,
    clip: bool,
    mode: Mode,
    shot: Shot,
    mons: Vec<Mon>,
    wins: Vec<WinItem>,
    hover: i32,
    drag: Drag,
    handle: i32,
    p0: POINT,
    cur: POINT,
    last: POINT,
    sel: RECT,
    sel0: RECT,
    has_sel: bool,
    moved: bool,
    space: bool,
    alt: bool,
    bar_ov: usize,
    btn: [RECT; B_COUNT],
    bar_rc: RECT,
    hot: i32,
    press: i32,
    kb: HHOOK,
    /// o jogo que segurava o ponteiro (ClipCursor) quando a captura abriu: volta para a frente no fim
    jogo: HWND,
}
impl Default for Sess {
    fn default() -> Self {
        Sess {
            on: false,
            bar: false,
            clip: false,
            mode: Mode::Region,
            shot: Shot::default(),
            mons: Vec::new(),
            wins: Vec::new(),
            hover: -1,
            drag: Drag::None,
            handle: -1,
            p0: POINT::default(),
            cur: POINT::default(),
            last: POINT::default(),
            sel: RECT::default(),
            sel0: RECT::default(),
            has_sel: false,
            moved: false,
            space: false,
            alt: false,
            bar_ov: 0,
            btn: [RECT::default(); B_COUNT],
            bar_rc: RECT::default(),
            hot: -1,
            press: -1,
            kb: HHOOK::default(),
            jogo: HWND::default(),
        }
    }
}
struct Count {
    l: Layer,
    j: Job,
    left: i32,
    sc: f32,
    pos: POINT,
}
#[allow(dead_code)]
#[derive(Default)]
struct Thumb {
    l: Layer,
    path: String,
    sc: f32,
    home: POINT,
    phase: i32,
    t0: f64,
    stay_until: f64,
    off: f32,
    out_from: f32,
    alpha: u8,
    hover: bool,
    down: bool,
    swipe: bool,
    dragging: bool,
    decided: bool,
    down_pt: POINT,
    img_w: f32,
    img_h: f32,
    margin: f32,
}

struct App {
    wic: IWICImagingFactory,
    family: String,
    fonts: Vec<((i32, i32), IDWriteTextFormat)>,
    cfg: Cfg,
    msg: HWND,
    wm_captura: u32,
    ov: Vec<Ov>,
    s: Sess,
    cross: HCURSOR,
    camera: HCURSOR,
    cursor_sc: f32,
    count: Option<Box<Count>>,
    thumb: Option<Box<Thumb>>,
    foto: bool,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
fn ss() -> &'static mut Sess {
    &mut a().s
}
fn now_ms() -> f64 {
    let (mut f, mut c) = (0i64, 0i64);
    unsafe {
        let _ = QueryPerformanceFrequency(&mut f);
        let _ = QueryPerformanceCounter(&mut c);
    }
    c as f64 * 1000.0 / f.max(1) as f64
}
fn sel_now() -> RECT {
    let s = ss();
    if s.drag == Drag::New {
        let p = if s.alt { POINT { x: 2 * s.p0.x - s.cur.x, y: 2 * s.p0.y - s.cur.y } } else { s.p0 }; // Option: a partir do centro
        return norm(p, s.cur);
    }
    s.sel
}
fn cursor_from_px(px: &[u32], n: i32, hx: u32, hy: u32) -> HCURSOR {
    unsafe {
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: n, biHeight: -n, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let dc = GetDC(None);
        let mut bits: *mut c_void = std::ptr::null_mut();
        let col = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, dc);
        let Ok(col) = col else { return LoadCursorW(None, IDC_CROSS).unwrap_or_default() };
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
        let mask = CreateBitmap(n, n, 1, 1, None);
        let ii = ICONINFO { fIcon: FALSE, xHotspot: hx, yHotspot: hy, hbmMask: mask, hbmColor: col };
        let c = CreateIconIndirect(&ii);
        let _ = DeleteObject(mask);
        let _ = DeleteObject(col);
        c.map(|c| HCURSOR(c.0)).unwrap_or_else(|_| LoadCursorW(None, IDC_CROSS).unwrap_or_default())
    }
}
/// a mira do Mac: cruz fina preta com contorno branco
fn make_cross(sc: f32) -> HCURSOR {
    let r = 8.max((11.0 * sc).round() as i32);
    let n = 2 * r + 1;
    let mut px = vec![0u32; (n * n) as usize];
    let t = 1.max(sc.round() as i32);
    let o = 1.max(sc.round() as i32);
    let mut bx = |x0: i32, y0: i32, x1: i32, y1: i32, c: u32| {
        for y in y0.max(0)..=y1.min(n - 1) {
            for x in x0.max(0)..=x1.min(n - 1) {
                px[(y * n + x) as usize] = c;
            }
        }
    };
    let (a_, b) = (r - t / 2, r - t / 2 + t - 1);
    bx(a_ - o, 0, b + o, n - 1, 0xFFFFFFFF);
    bx(0, a_ - o, n - 1, b + o, 0xFFFFFFFF);
    bx(a_, o, b, n - 1 - o, 0xFF000000);
    bx(o, a_, n - 1 - o, b, 0xFF000000);
    cursor_from_px(&px, n, r as u32, r as u32)
}
/// o ponteiro de câmera do modo janela (o símbolo camera.fill com contorno branco)
fn make_camera(sc: f32) -> HCURSOR {
    let n = 24.max((30.0 * sc).round() as i32);
    unsafe {
        let mdc = CreateCompatibleDC(None);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: n, biHeight: -n, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(colbmp) = CreateDIBSection(mdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else { return LoadCursorW(None, IDC_HAND).unwrap_or_default() };
        let old = SelectObject(mdc, colbmp);
        let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        let mut drawn = false;
        if let Ok(rt) = d2d().CreateDCRenderTarget(&props) {
            let rc = RECT { left: 0, top: 0, right: n, bottom: n };
            let _ = rt.BindDC(mdc, &rc);
            if let Ok(b) = rt.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) {
                rt.BeginDraw();
                rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                let m = 3.5 * sc;
                let caixa = rf(m, m, n as f32 - m, n as f32 - m);
                let rtb: ID2D1RenderTarget = rt.cast().unwrap();
                let bb: ID2D1Brush = b.cast().unwrap();
                // contorno branco: o símbolo branco deslocado em volta; por cima, cinza-escuro
                let d = 1.3 * sc;
                for (dx, dy) in [(-d, 0.0), (d, 0.0), (0.0, -d), (0.0, d), (-d, -d), (d, d), (-d, d), (d, -d)] {
                    drawn |= simbolo::draw(&rtb, "camera.fill", rf(caixa.left + dx, caixa.top + dy, caixa.right + dx, caixa.bottom + dy), &bb);
                }
                b.SetColor(&col(0.13, 0.13, 0.14, 1.0));
                simbolo::draw(&rtb, "camera.fill", caixa, &bb);
                let _ = rt.EndDraw(None, None);
            }
        }
        SelectObject(mdc, old);
        let _ = DeleteDC(mdc);
        if !drawn {
            let _ = DeleteObject(colbmp);
            return LoadCursorW(None, IDC_HAND).unwrap_or_default();
        }
        let mask = CreateBitmap(n, n, 1, 1, None);
        let ii = ICONINFO { fIcon: FALSE, xHotspot: (n / 2) as u32, yHotspot: (n / 2) as u32, hbmMask: mask, hbmColor: colbmp };
        let c = CreateIconIndirect(&ii);
        let _ = DeleteObject(mask);
        let _ = DeleteObject(colbmp);
        c.map(|c| HCURSOR(c.0)).unwrap_or_else(|_| LoadCursorW(None, IDC_HAND).unwrap_or_default())
    }
}
fn ensure_cursors() {
    let sc = unsafe { GetDpiForSystem() } as f32 / 96.0;
    if !a().cross.is_invalid() && a().cursor_sc == sc {
        return;
    }
    unsafe {
        if !a().cross.is_invalid() {
            let _ = DestroyCursor(a().cross);
        }
        if !a().camera.is_invalid() {
            let _ = DestroyCursor(a().camera);
        }
    }
    a().cross = make_cross(sc);
    a().camera = make_camera(sc);
    a().cursor_sc = sc;
}
fn invalidate_all() {
    for o in &a().ov {
        unsafe {
            let _ = InvalidateRect(o.h, None, FALSE);
        }
    }
}
fn layout_bar(m: &Mon) {
    let sc = m.sc;
    let (bh, pad, bw, ih, cw, sep) = (52.0 * sc, 8.0 * sc, 44.0 * sc, 38.0 * sc, 34.0 * sc, 17.0 * sc);
    let f = fmt(13.0 * sc, DWRITE_FONT_WEIGHT_NORMAL);
    let opt_w = text_w(&tr("Opções"), &f) + 34.0 * sc;
    let cap_w = text_w(&tr("Capturar"), &f) + 30.0 * sc;
    let total = pad + cw + sep + 3.0 * bw + sep + 2.0 * bw + sep + opt_w + 4.0 * sc + cap_w + pad;
    let cx = (m.rc.left + m.rc.right) as f32 / 2.0;
    let bottom = (m.rc.bottom as f32 - 120.0 * sc).min(m.work.bottom as f32 - 24.0 * sc);
    let mut x = cx - total / 2.0;
    let (y0, iy) = (bottom - bh, bottom - bh + (bh - ih) / 2.0);
    let s = ss();
    s.bar_rc = RECT { left: x as i32, top: y0 as i32, right: (x + total) as i32, bottom: bottom as i32 };
    let mut put = |b: usize, wd: f32, x: &mut f32| {
        s.btn[b] = RECT { left: *x as i32, top: iy as i32, right: (*x + wd) as i32, bottom: (iy + ih) as i32 };
        *x += wd;
    };
    x += pad;
    put(B_CLOSE, cw, &mut x);
    x += sep;
    for b in [B_SCREEN, B_WINDOW, B_REGION] {
        put(b, bw, &mut x);
    }
    x += sep;
    put(B_RSCREEN, bw, &mut x);
    put(B_RREGION, bw, &mut x);
    x += sep;
    put(B_OPTIONS, opt_w, &mut x);
    x += 4.0 * sc;
    put(B_CAPTURE, cap_w, &mut x);
}
fn btn_enabled(b: usize) -> bool {
    match b {
        B_RSCREEN | B_RREGION => false, // gravar a tela: ainda não
        B_CAPTURE => ss().mode != Mode::Window,
        _ => true,
    }
}
/// -1 fora da barra, -2 o fundo dela, senão o botão
fn bar_hit(p: POINT) -> i32 {
    let s = ss();
    if !s.bar || !in_rc(&s.bar_rc, p) {
        return -1;
    }
    s.btn.iter().position(|r| in_rc(r, p)).map(|b| b as i32).unwrap_or(-2)
}
fn handle_points(r: &RECT) -> [POINT; 8] {
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let p = |x, y| POINT { x, y };
    [p(r.left, r.top), p(cx, r.top), p(r.right, r.top), p(r.right, cy), p(r.right, r.bottom), p(cx, r.bottom), p(r.left, r.bottom), p(r.left, cy)]
}
fn handle_hit(p: POINT) -> i32 {
    let s = ss();
    if !s.bar || !s.has_sel || s.mode != Mode::Region {
        return -1;
    }
    let sc = mon_index_at(&s.mons, p).map(|i| s.mons[i].sc).unwrap_or(1.0);
    let tol = (9.0 * sc).round() as i32;
    handle_points(&s.sel).iter().position(|h| (p.x - h.x).abs() <= tol && (p.y - h.y).abs() <= tol).map(|i| i as i32).unwrap_or(-1)
}
fn window_at(p: POINT) -> i32 {
    ss().wins.iter().position(|w| in_rc(&w.r, p)).map(|i| i as i32).unwrap_or(-1)
}
fn cursor_now() -> HCURSOR {
    let s = ss();
    let c = |id: PCWSTR| unsafe { LoadCursorW(None, id).unwrap_or_default() };
    if s.drag == Drag::Bar || (s.drag == Drag::None && bar_hit(s.cur) != -1) {
        return c(IDC_ARROW);
    }
    if s.mode != Mode::Region {
        return a().camera;
    }
    let h = match s.drag {
        Drag::Size => s.handle,
        Drag::None => handle_hit(s.cur),
        _ => -1,
    };
    if h >= 0 {
        return c([IDC_SIZENWSE, IDC_SIZENS, IDC_SIZENESW, IDC_SIZEWE][(h % 4) as usize]);
    }
    if s.drag == Drag::Move || (s.drag == Drag::None && s.bar && s.has_sel && in_rc(&s.sel, s.cur)) {
        return c(IDC_SIZEALL);
    }
    a().cross
}
unsafe fn draw_icon(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, dash: Option<&ID2D1StrokeStyle>, b: usize, c: Ponto, sc: f32, alpha: f32) {
    let white = col(0.93, 0.93, 0.94, alpha);
    br.SetColor(&white);
    let lw = 1.35 * sc;
    let rrr = |w_: f32, h: f32, dx: f32, dy: f32| rr(rf(c.x - w_ / 2.0 + dx, c.y - h / 2.0 + dy, c.x + w_ / 2.0 + dx, c.y + h / 2.0 + dy), 2.0 * sc, 2.0 * sc);
    match b {
        B_CLOSE => {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.22 * alpha));
            rt.FillEllipse(&ell(c, 8.5 * sc, 8.5 * sc), br);
            br.SetColor(&white);
            let k = 3.3 * sc;
            draw_strokes(rt, br, &[(pt(c.x - k, c.y - k), pt(c.x + k, c.y + k)), (pt(c.x + k, c.y - k), pt(c.x - k, c.y + k))], 1.5 * sc, None);
        }
        B_SCREEN => {
            rt.DrawRoundedRectangle(&rrr(24.0 * sc, 17.0 * sc, 0.0, 0.0), br, lw, None);
            rt.FillRoundedRectangle(&rrr(17.0 * sc, 10.0 * sc, 0.0, 0.0), br);
        }
        B_WINDOW => {
            rt.DrawRoundedRectangle(&rrr(24.0 * sc, 17.0 * sc, 0.0, 0.0), br, lw, None);
            rt.DrawRoundedRectangle(&rrr(14.0 * sc, 9.5 * sc, 0.0, 0.5 * sc), br, 1.1 * sc, None);
            rt.FillRectangle(&rf(c.x - 7.0 * sc, c.y - 4.25 * sc, c.x + 7.0 * sc, c.y - 1.5 * sc), br);
        }
        B_REGION => rt.DrawRoundedRectangle(&rrr(24.0 * sc, 17.0 * sc, 0.0, 0.0), br, lw, dash),
        _ => {
            rt.DrawRoundedRectangle(&rrr(24.0 * sc, 17.0 * sc, 0.0, 0.0), br, lw, if b == B_RREGION { dash } else { None });
            rt.FillEllipse(&ell(pt(c.x + 9.0 * sc, c.y + 6.0 * sc), 4.6 * sc, 4.6 * sc), br);
            br.SetColor(&col(0.16, 0.16, 0.17, alpha));
            rt.FillEllipse(&ell(pt(c.x + 9.0 * sc, c.y + 6.0 * sc), 2.4 * sc, 2.4 * sc), br);
        }
    }
}
unsafe fn draw_bar(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, o: &Ov) {
    let s = ss();
    let (sc, ox, oy) = (o.m.sc, o.m.rc.left as f32, o.m.rc.top as f32);
    let l = |r: &RECT| rf(r.left as f32 - ox, r.top as f32 - oy, r.right as f32 - ox, r.bottom as f32 - oy);
    let bar = l(&s.bar_rc);
    for i in (1..=4).rev() {
        br.SetColor(&col(0.0, 0.0, 0.0, 0.05));
        let g = i as f32 * 2.5 * sc;
        rt.FillRoundedRectangle(&rr(rf(bar.left - g, bar.top - g + 3.0 * sc, bar.right + g, bar.bottom + g + 3.0 * sc), 12.0 * sc + g, 12.0 * sc + g), br);
    }
    // "Animações líquidas": a barra é vidro THICK do rust-glass
    let liq = comum::liquido::ligado() && comum::tema::vidro();
    // o fundo de verdade da barra: o pedaço da tela congelada atrás dela (o alvo é um HwndRenderTarget: o vidro é
    // montado à parte e precisa do que está atrás)
    let mut fundo = |d: &ID2D1DeviceContext| {
        let img = &s.shot.img;
        if img.w <= 0 || img.px.is_empty() {
            return;
        }
        let m = 60.0 * sc;
        let (dx, dy) = (ox - s.shot.vr.left as f32, oy - s.shot.vr.top as f32);
        let x0 = ((bar.left - m + dx).floor() as i32).clamp(0, img.w);
        let y0 = ((bar.top - m + dy).floor() as i32).clamp(0, img.h);
        let x1 = ((bar.right + m + dx).ceil() as i32).clamp(0, img.w);
        let y1 = ((bar.bottom + m + dy).ceil() as i32).clamp(0, img.h);
        if x1 - x0 < 1 || y1 - y0 < 1 {
            return;
        }
        let (cw, ch) = ((x1 - x0) as usize, (y1 - y0) as usize);
        let mut px = Vec::with_capacity(cw * ch * 4);
        for y in y0 as usize..y1 as usize {
            let i = (y * img.w as usize + x0 as usize) * 4;
            px.extend_from_slice(&img.px[i..i + cw * 4]);
        }
        let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: std::mem::ManuallyDrop::new(None) };
        if let Ok(b) = d.CreateBitmap(D2D_SIZE_U { width: cw as u32, height: ch as u32 }, Some(px.as_ptr() as *const c_void), (cw * 4) as u32, &bp) {
            let dest = rf(x0 as f32 - dx, y0 as f32 - dy, x1 as f32 - dx, y1 as f32 - dy);
            d.DrawBitmap(&b, Some(&dest), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
        }
        // inclui o véu escuro da seleção e o realce da janela no fundo do vidro
        if let Ok(br_f) = d.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) {
            let (ww, hh) = ((o.m.rc.right - o.m.rc.left) as f32, (o.m.rc.bottom - o.m.rc.top) as f32);
            let show_sel = s.mode == Mode::Region && ((s.drag == Drag::New && s.moved) || (s.bar && s.has_sel));
            if show_sel {
                let r = sel_now();
                let f = rf(r.left as f32 - ox, r.top as f32 - oy, r.right as f32 - ox, r.bottom as f32 - oy);
                let (l_, rr_, t_, b_) = (f.left.clamp(0.0, ww), f.right.clamp(0.0, ww), f.top.clamp(0.0, hh), f.bottom.clamp(0.0, hh));
                br_f.SetColor(&col(0.0, 0.0, 0.0, if s.bar { 0.42 } else { 0.32 }));
                d.FillRectangle(&rf(0.0, 0.0, ww, t_), &br_f);
                d.FillRectangle(&rf(0.0, b_, ww, hh), &br_f);
                d.FillRectangle(&rf(0.0, t_, l_, b_), &br_f);
                d.FillRectangle(&rf(rr_, t_, ww, b_), &br_f);
                if rr_ > l_ && b_ > t_ {
                    br_f.SetColor(&col(1.0, 1.0, 1.0, 0.85));
                    d.DrawRectangle(&inflate(f, -0.5), &br_f, 1.0, None);
                }
                if s.bar {
                    for p in handle_points(&r) {
                        let e = ell(pt(p.x as f32 - ox, p.y as f32 - oy), 4.5 * sc, 4.5 * sc);
                        br_f.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                        d.FillEllipse(&e, &br_f);
                        br_f.SetColor(&col(0.0, 0.0, 0.0, 0.35));
                        d.DrawEllipse(&e, &br_f, 1.0, None);
                    }
                }
            }
            if s.mode == Mode::Window && s.hover >= 0 && (s.hover as usize) < s.wins.len() {
                let r = s.wins[s.hover as usize].r;
                br_f.SetColor(&col(0.30, 0.56, 1.0, 0.30));
                d.FillRectangle(&rf(r.left as f32 - ox, r.top as f32 - oy, r.right as f32 - ox, r.bottom as f32 - oy), &br_f);
            }
        }
    };
    let mut drew_glass = false;
    if liq {
        // recorta o vidro exatamente ao contorno arredondado da barra (com ID2D1Layer explícito no HwndRenderTarget)
        // para que a margem retangular de desenhar_sem_d3d não sobreponha o overlay escuro ao redor da barra
        if let (Ok(mask), Ok(layer)) = (d2d().CreateRoundedRectangleGeometry(&rr(bar, 12.0 * sc, 12.0 * sc)), rt.CreateLayer(None)) {
            let mask_geom: ID2D1Geometry = mask.into();
            let lp = D2D1_LAYER_PARAMETERS {
                contentBounds: bar,
                geometricMask: std::mem::ManuallyDrop::new(Some(mask_geom)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: mat::ident(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            rt.PushLayer(&lp, Some(&layer));
            drew_glass = comum::kit::vidro_liquido_fundo(rt, bar, 12.0 * sc, true, comum::liquido::Material::THICK, false, Some(&mut fundo));
            rt.PopLayer();
            let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
        }
    }
    if !drew_glass {
        br.SetColor(&col(0.15, 0.15, 0.16, 0.94));
        rt.FillRoundedRectangle(&rr(bar, 12.0 * sc, 12.0 * sc), br);
    }
    br.SetColor(&col(1.0, 1.0, 1.0, 0.13));
    rt.DrawRoundedRectangle(&rr(inflate(bar, -0.5), 12.0 * sc, 12.0 * sc), br, 1.0, None);
    for after in [B_CLOSE, B_REGION, B_RREGION] {
        let x = (l(&s.btn[after]).right + l(&s.btn[after + 1]).left) / 2.0;
        br.SetColor(&col(1.0, 1.0, 1.0, 0.18));
        rt.FillRectangle(&rf(x - 0.5 * sc, bar.top + 14.0 * sc, x + 0.5 * sc, bar.bottom - 14.0 * sc), br);
    }
    let f13 = fmt(13.0 * sc, DWRITE_FONT_WEIGHT_NORMAL);
    for b in 0..B_COUNT {
        let r = l(&s.btn[b]);
        let en = btn_enabled(b);
        let selected = (b == B_SCREEN && s.mode == Mode::Screen) || (b == B_WINDOW && s.mode == Mode::Window) || (b == B_REGION && s.mode == Mode::Region);
        let hot = en && s.hot == b as i32;
        let down = en && s.press == b as i32 && hot;
        let mut al = if selected {
            0.24
        } else if down {
            0.2
        } else if hot {
            0.1
        } else {
            0.0
        };
        if b == B_CAPTURE && en {
            al = if down {
                0.3
            } else if hot {
                0.24
            } else {
                0.16
            };
        }
        // os botões sobre o vidro: incham, esticam para o dedo e acendem (Button do rust-glass)
        let fundo_b = rf(r.left + sc, r.top, r.right - sc, r.bottom);
        let (fundo_b, luz) = if liq && en { comum::kit::aperto_em_vidro(rt, fundo_b).unwrap_or((fundo_b, 0.0)) } else { (fundo_b, 0.0) };
        if (al > 0.0 || luz > 0.003) && b != B_CLOSE {
            br.SetColor(&col(1.0, 1.0, 1.0, al + luz));
            rt.FillRoundedRectangle(&rr(fundo_b, 7.0 * sc, 7.0 * sc), br);
        }
        let c = pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let a_ = if !en {
            0.32
        } else if b == B_CLOSE && !hot {
            0.85
        } else {
            1.0
        };
        match b {
            B_OPTIONS => {
                text(rt, br, &tr("Opções"), &f13, rf(r.left + 12.0 * sc, r.top, r.right, r.bottom), col(0.93, 0.93, 0.94, a_), LEAD);
                br.SetColor(&col(0.93, 0.93, 0.94, a_));
                let (x, k) = (r.right - 15.0 * sc, 3.2 * sc);
                draw_polyline(rt, br, &[pt(x - k, c.y - k / 2.0), pt(x, c.y + k / 2.0), pt(x + k, c.y - k / 2.0)], 1.4 * sc, false, None);
            }
            B_CAPTURE => text(rt, br, &tr("Capturar"), &f13, r, col(0.95, 0.95, 0.96, if en { 1.0 } else { 0.32 }), DWRITE_TEXT_ALIGNMENT_CENTER),
            _ => draw_icon(rt, br, o.dash.as_ref(), b, c, sc, a_),
        }
    }
}
unsafe fn draw_label(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, o: &Ov) {
    let s = ss();
    let (sc, ox, oy) = (o.m.sc, o.m.rc.left as f32, o.m.rc.top as f32);
    let (a_, b) = if s.drag == Drag::New && s.moved {
        let r = sel_now();
        (((r.right - r.left) as f32 / sc).round(), ((r.bottom - r.top) as f32 / sc).round())
    } else {
        (((s.cur.x - o.m.rc.left) as f32 / sc).round(), ((s.cur.y - o.m.rc.top) as f32 / sc).round())
    };
    let t = [(a_ as i32).to_string(), (b as i32).to_string()];
    let f = fmt(11.5 * sc, DWRITE_FONT_WEIGHT_MEDIUM);
    let wd = text_w(&t[0], &f).max(text_w(&t[1], &f)) + 2.0 * sc;
    let lh = 14.0 * sc;
    let mut x = s.cur.x as f32 - ox + 13.0 * sc;
    let mut y = s.cur.y as f32 - oy + 4.0 * sc;
    let (ww, hh) = ((o.m.rc.right - o.m.rc.left) as f32, (o.m.rc.bottom - o.m.rc.top) as f32);
    if x + wd > ww - 2.0 * sc {
        x = s.cur.x as f32 - ox - 13.0 * sc - wd;
    }
    if y + 2.0 * lh > hh - 2.0 * sc {
        y = s.cur.y as f32 - oy - 4.0 * sc - 2.0 * lh;
    }
    for (i, ti) in t.iter().enumerate() {
        let r = rf(x, y + i as f32 * lh, x + wd + 4.0 * sc, y + (i + 1) as f32 * lh);
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (1.0, 1.0)] {
            let k = sc * 0.8;
            text(rt, br, ti, &f, rf(r.left + dx * k, r.top + dy * k, r.right + dx * k, r.bottom + dy * k), col(0.0, 0.0, 0.0, 0.55), LEAD);
        }
        text(rt, br, ti, &f, r, col(1.0, 1.0, 1.0, 1.0), LEAD);
    }
}
fn create_target(o: &mut Ov) -> bool {
    if o.rt.is_some() {
        return true;
    }
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(o.h, &mut rc);
        let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: o.h, pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY };
        let Ok(h) = d2d().CreateHwndRenderTarget(&props, &hp) else { return false };
        o.rt = h.cast().ok();
        o.hrt = Some(h);
        make_dash(o);
    }
    true
}
fn make_dash(o: &mut Ov) {
    if o.dash.is_none() {
        let sp = D2D1_STROKE_STYLE_PROPERTIES { dashStyle: D2D1_DASH_STYLE_CUSTOM, miterLimit: 10.0, ..Default::default() };
        o.dash = unsafe { d2d().CreateStrokeStyle(&sp, Some(&[2.2, 1.6])).ok() };
    }
}
/// a foto congelada do monitor vira o bitmap do fundo
fn upload(o: &mut Ov) {
    let s = ss();
    let Some(rt) = o.rt.clone() else { return };
    if s.shot.img.w <= 0 {
        return;
    }
    let (w_, h) = (o.m.rc.right - o.m.rc.left, o.m.rc.bottom - o.m.rc.top);
    let off = (((o.m.rc.top - s.shot.vr.top) * s.shot.img.w + (o.m.rc.left - s.shot.vr.left)) * 4) as usize;
    let src = s.shot.img.px[off..].as_ptr();
    let pitch = s.shot.img.w as u32 * 4;
    unsafe {
        if let Some(b) = &o.bmp {
            let sz = b.GetPixelSize();
            if sz.width as i32 == w_ && sz.height as i32 == h && b.CopyFromMemory(None, src as *const c_void, pitch).is_ok() {
                return;
            }
        }
        let bp = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0 };
        o.bmp = rt.CreateBitmap(D2D_SIZE_U { width: w_ as u32, height: h as u32 }, Some(src as *const c_void), pitch, &bp).ok();
    }
}
unsafe fn render_into(rt: &ID2D1RenderTarget, o: &Ov, is_bar: bool) {
    let s = ss();
    rt.SetTransform(&mat::ident());
    let (ww, hh, sc) = ((o.m.rc.right - o.m.rc.left) as f32, (o.m.rc.bottom - o.m.rc.top) as f32, o.m.sc);
    let (ox, oy) = (o.m.rc.left as f32, o.m.rc.top as f32);
    match &o.bmp {
        Some(b) => rt.DrawBitmap(b, Some(&rf(0.0, 0.0, ww, hh)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None),
        None => rt.Clear(Some(&col(0.0, 0.0, 0.0, 1.0))),
    }
    if !s.on {
        return;
    }
    let Ok(br) = rt.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
    let show_sel = s.mode == Mode::Region && ((s.drag == Drag::New && s.moved) || (s.bar && s.has_sel));
    if show_sel {
        let r = sel_now();
        let f = rf(r.left as f32 - ox, r.top as f32 - oy, r.right as f32 - ox, r.bottom as f32 - oy);
        let (l, rr_, t, b) = (f.left.clamp(0.0, ww), f.right.clamp(0.0, ww), f.top.clamp(0.0, hh), f.bottom.clamp(0.0, hh));
        br.SetColor(&col(0.0, 0.0, 0.0, if s.bar { 0.42 } else { 0.32 }));
        rt.FillRectangle(&rf(0.0, 0.0, ww, t), &br);
        rt.FillRectangle(&rf(0.0, b, ww, hh), &br);
        rt.FillRectangle(&rf(0.0, t, l, b), &br);
        rt.FillRectangle(&rf(rr_, t, ww, b), &br);
        if rr_ > l && b > t {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.85));
            rt.DrawRectangle(&inflate(f, -0.5), &br, 1.0, None);
        }
        if s.bar {
            for p in handle_points(&r) {
                let e = ell(pt(p.x as f32 - ox, p.y as f32 - oy), 4.5 * sc, 4.5 * sc);
                br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                rt.FillEllipse(&e, &br);
                br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
                rt.DrawEllipse(&e, &br, 1.0, None);
            }
        }
    }
    if s.mode == Mode::Window && s.hover >= 0 && (s.hover as usize) < s.wins.len() {
        let r = s.wins[s.hover as usize].r;
        br.SetColor(&col(0.30, 0.56, 1.0, 0.30));
        rt.FillRectangle(&rf(r.left as f32 - ox, r.top as f32 - oy, r.right as f32 - ox, r.bottom as f32 - oy), &br);
    }
    if s.mode == Mode::Region && !(s.bar && s.drag != Drag::New) && in_rc(&o.m.rc, s.cur) && bar_hit(s.cur) == -1 {
        draw_label(rt, &br, o);
    }
    if s.bar && is_bar {
        draw_bar(rt, &br, o);
    }
}
fn render(i: usize) {
    let o = &mut a().ov[i];
    if !create_target(o) {
        return;
    }
    if o.bmp.is_none() {
        upload(o);
    }
    let o = &a().ov[i];
    let Some(rt) = o.rt.clone() else { return };
    let is_bar = i == ss().bar_ov;
    unsafe {
        rt.BeginDraw();
        render_into(&rt, o, is_bar);
        if let Err(e) = rt.EndDraw(None, None) {
            if e.code() == D2DERR_RECREATE_TARGET {
                let o = &mut a().ov[i];
                o.bmp = None;
                o.rt = None;
                o.hrt = None;
                let _ = InvalidateRect(o.h, None, FALSE);
            }
        }
    }
}
fn destroy_overlays() {
    for o in a().ov.drain(..) {
        if !o.h.0.is_null() {
            unsafe {
                let _ = DestroyWindow(o.h);
            }
        }
    }
}
const OVERLAY_EX_STYLE: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0);

fn ensure_overlays(ms: &[Mon]) {
    let same = ms.len() == a().ov.len() && ms.iter().zip(a().ov.iter()).all(|(m, o)| m.rc == o.m.rc && m.sc == o.m.sc);
    if same {
        for (m, o) in ms.iter().zip(a().ov.iter_mut()) {
            o.m = *m;
        }
        return;
    }
    destroy_overlays();
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let mut wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, ..Default::default() };
        if GetClassInfoExW(hi, w!("SequoiaCapturaTela"), &mut wc).is_err() {
            wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(ov_proc), hInstance: hi, lpszClassName: w!("SequoiaCapturaTela"), style: CS_DBLCLKS, ..Default::default() };
            RegisterClassExW(&wc);
        }
        for m in ms {
            let h = CreateWindowExW(OVERLAY_EX_STYLE, w!("SequoiaCapturaTela"), w!("Captura de Tela"), WS_POPUP, m.rc.left, m.rc.top, m.rc.right - m.rc.left, m.rc.bottom - m.rc.top, None, None, hi, None).unwrap_or_default();
            let t = BOOL(1);
            let _ = DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, &t as *const _ as *const c_void, 4);
            let corner = 1i32; // sem cantos arredondados
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const c_void, 4);
            a().ov.push(Ov { h, m: *m, ..Default::default() });
        }
    }
    for o in a().ov.iter_mut() {
        create_target(o);
    }
}
unsafe extern "system" fn kb_proc(c: i32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if c == HC_ACTION as i32 && A.get().is_some() && ss().on && !ctxmenu::is_open() {
        let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let down = k.flags.0 & LLKHF_UP.0 == 0;
        let vk = k.vkCode as u16;
        if vk == VK_ESCAPE.0 || vk == VK_SPACE.0 || vk == VK_RETURN.0 {
            let _ = PostMessageW(a().msg, WM_APP_KEY, WPARAM(vk as usize), LPARAM(down as isize));
            return LRESULT(1);
        }
        if vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0 {
            ss().alt = down;
            let _ = PostMessageW(a().msg, WM_APP_KEY, WPARAM(VK_MENU.0 as usize), LPARAM(down as isize));
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, c, w_, l)
}
fn end_session() {
    let s = ss();
    if !s.on {
        return;
    }
    s.on = false;
    unsafe {
        if !s.kb.is_invalid() {
            let _ = UnhookWindowsHookEx(s.kb);
            s.kb = HHOOK::default();
        }
        if !GetCapture().0.is_null() {
            let _ = ReleaseCapture();
        }
        for o in &a().ov {
            let _ = ShowWindow(o.h, SW_HIDE);
        }
    }
    // a foto congelada também na GPU: cada camada guardava a tela inteira (≈15 MB por monitor de 2560×1440) depois da
    // captura, e a última foto da tela ficava na memória do residente; a próxima captura a sobe de novo (upload)
    for o in a().ov.iter_mut() {
        o.bmp = None;
    }
    s.wins.clear();
    s.drag = Drag::None;
    s.shot = Shot::default(); // a foto congelada da tela (~20 MB) não fica na memória do residente
    let jogo = std::mem::take(&mut s.jogo);
    unsafe {
        if !jogo.0.is_null() && IsWindow(jogo).as_bool() {
            let _ = SetForegroundWindow(jogo); // o jogo volta para a frente (e prende o ponteiro de novo)
        }
    }
}
/// o ponteiro está preso numa área menor que a tela toda (ClipCursor de um jogo em primeiro plano)
fn ponteiro_preso() -> bool {
    unsafe {
        let mut c = RECT::default();
        if GetClipCursor(&mut c).is_err() {
            return false;
        }
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        c.left > x || c.top > y || c.right < x + w || c.bottom < y + h
    }
}
fn launch(mut j: Job) {
    let s = ss();
    j.clip = j.clip || s.clip || unsafe { GetAsyncKeyState(VK_CONTROL.0 as i32) } < 0 || a().cfg.dest == 2;
    let timer = if s.bar { a().cfg.timer } else { 0 };
    if s.bar {
        a().cfg.mode = match s.mode {
            Mode::Screen => 0,
            Mode::Window => 1,
            Mode::Region => 2,
        };
        if s.has_sel {
            a().cfg.sel = s.sel;
            a().cfg.has_sel = true;
        }
        save_cfg();
    }
    let shot = std::mem::take(&mut s.shot);
    end_session();
    if timer > 0 {
        start_countdown(j, timer);
        return;
    }
    run(j, Some(shot));
}
fn capture_now() {
    let s = ss();
    let j = match s.mode {
        Mode::Region if s.has_sel => Job { kind: JobKind::Region, r: s.sel, ..Default::default() },
        Mode::Screen => Job { kind: JobKind::Screens, mon: -1, ..Default::default() },
        _ => return,
    };
    launch(j);
}
fn default_sel() -> RECT {
    ss().mons.iter().find(|m| m.primary).map(|m| {
        let (w_, h) = ((m.rc.right - m.rc.left) / 2, (m.rc.bottom - m.rc.top) / 2);
        let (x, y) = ((m.rc.left + m.rc.right - w_) / 2, (m.rc.top + m.rc.bottom - h) / 2 - h / 6);
        RECT { left: x, top: y, right: x + w_, bottom: y + h }
    })
    .unwrap_or(RECT { left: 0, top: 0, right: 400, bottom: 300 })
}
fn show_options() {
    use ctxmenu::Item;
    let c = a().cfg.clone();
    let mut items = vec![
        Item::new(tr("Salvar em"), 0).disabled(true),
        Item::new(tr("Mesa"), 101).checked(c.dest == 0),
        Item::new(tr("Documentos"), 102).checked(c.dest == 1),
        Item::new(tr("Imagens › Capturas de Tela"), 104).checked(c.dest == 3),
        Item::new(tr("Área de Transferência"), 103).checked(c.dest == 2),
    ];
    // a pasta escolhida em "Outro Local…" aparece com o nome dela, como no Mac
    let other = c.other.rsplit('\\').next().filter(|x| !x.is_empty()).map(|x| x.to_string()).unwrap_or(c.other.clone());
    if !other.is_empty() {
        items.push(Item::new(other, 106).checked(c.dest == 4));
    }
    items.extend([
        Item::new(tr("Outro Local…"), 105),
        Item::sep(),
        Item::new(tr("Temporizador"), 0).disabled(true),
        Item::new(tr("Nenhum"), 201).checked(c.timer == 0),
        Item::new(tr("5 Segundos"), 202).checked(c.timer == 5),
        Item::new(tr("10 Segundos"), 203).checked(c.timer == 10),
        Item::sep(),
        Item::new(tr("Opções"), 0).disabled(true),
        Item::new(tr("Mostrar Miniatura Flutuante"), 301).checked(c.thumb),
        Item::new(tr("Lembrar Última Seleção"), 302).checked(c.remember),
        Item::new(tr("Mostrar Ponteiro do Mouse"), 303).checked(c.pointer),
        Item::new(tr("Copiar Também para a Área de Transferência"), 304).checked(c.copiar),
    ]);
    let o = &a().ov[ss().bar_ov];
    let oh = o.h;
    // abre para cima do botão, centrado nele, como no Mac (para baixo saía da tela: a barra fica no pé dela)
    let b = ss().btn[B_OPTIONS];
    let p = POINT { x: (b.left + b.right) / 2, y: b.top - (6.0 * o.m.sc) as i32 };
    ctxmenu::above_next();
    let prev = unsafe {
        let prev = GetForegroundWindow();
        focus_for_menu(oh);
        prev
    };
    let mut id = ctxmenu::show_items(oh, p, &items);
    unsafe {
        if !prev.0.is_null() && prev != oh && IsWindow(prev).as_bool() && GetForegroundWindow() == oh {
            let _ = SetForegroundWindow(prev);
        }
    }
    if !ss().on {
        return;
    }
    let cfg = &mut a().cfg;
    match id {
        101 => cfg.dest = 0,
        102 => cfg.dest = 1,
        103 => cfg.dest = 2,
        104 => cfg.dest = 3,
        106 => cfg.dest = 4,
        105 => {
            if pick_other_folder(oh) {
                a().cfg.dest = 4;
            } else {
                id = 0;
            }
        }
        201 => cfg.timer = 0,
        202 => cfg.timer = 5,
        203 => cfg.timer = 10,
        301 => cfg.thumb = !cfg.thumb,
        302 => cfg.remember = !cfg.remember,
        303 => cfg.pointer = !cfg.pointer,
        304 => cfg.copiar = !cfg.copiar,
        _ => {}
    }
    if id > 0 {
        save_cfg();
    }
    ss().hot = -1;
    ss().press = -1;
    invalidate_all();
}
fn bar_click(b: usize) {
    let s = ss();
    match b {
        B_CLOSE => end_session(),
        B_SCREEN => s.mode = Mode::Screen,
        B_WINDOW => {
            s.mode = Mode::Window;
            s.hover = window_at(s.cur);
        }
        B_REGION => {
            s.mode = Mode::Region;
            if !s.has_sel {
                s.sel = default_sel();
                s.has_sel = true;
            }
        }
        B_OPTIONS => show_options(),
        B_CAPTURE if btn_enabled(b) => capture_now(),
        _ => {}
    }
    invalidate_all();
}
fn start_session(kind: i32, clip: bool) {
    if ss().on {
        return;
    }
    let had = a().thumb.is_some();
    destroy_thumb();
    if had {
        unsafe {
            let _ = DwmFlush(); // a miniatura não pode sair na foto
        }
    }
    if kind == 3 {
        let mut sh = Shot::default();
        if !snap(&mut sh) {
            return;
        }
        run(Job { kind: JobKind::Screens, clip: clip || a().cfg.dest == 2, ..Default::default() }, Some(sh));
        return;
    }
    a().s = Sess::default();
    let s = ss();
    s.mons = monitors();
    if !snap(&mut s.shot) {
        return;
    }
    s.on = true;
    s.bar = kind == 5;
    s.clip = clip;
    s.wins = list_windows();
    unsafe {
        let _ = GetCursorPos(&mut s.cur);
    }
    s.last = s.cur;
    if s.bar {
        s.mode = [Mode::Screen, Mode::Window, Mode::Region][a().cfg.mode as usize];
        let c = &a().cfg;
        let vr = s.shot.vr;
        let dentro = c.sel.left >= vr.left && c.sel.top >= vr.top && c.sel.right <= vr.right && c.sel.bottom <= vr.bottom;
        s.sel = if c.remember && c.has_sel && dentro { c.sel } else { default_sel() };
        s.has_sel = true;
    }
    ensure_cursors();
    let mons = s.mons.clone();
    ensure_overlays(&mons);
    for o in a().ov.iter_mut() {
        upload(o);
    }
    if s.bar {
        s.bar_ov = a().ov.iter().position(|o| o.m.primary).unwrap_or(0);
        let m = a().ov[s.bar_ov].m;
        layout_bar(&m);
    }
    s.hover = if s.mode == Mode::Window { window_at(s.cur) } else { -1 };
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        s.kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_proc), hi, 0).unwrap_or_default();
        // escondidas (cloak) enquanto o primeiro quadro é desenhado: a tela não pisca
        for o in &a().ov {
            let c = BOOL(1);
            let _ = DwmSetWindowAttribute(o.h, DWMWA_CLOAK, &c as *const _ as *const c_void, 4);
            let _ = SetWindowPos(o.h, HWND_TOPMOST, o.m.rc.left, o.m.rc.top, o.m.rc.right - o.m.rc.left, o.m.rc.bottom - o.m.rc.top, SWP_SHOWWINDOW | SWP_NOACTIVATE);
        }
        for i in 0..a().ov.len() {
            render(i);
            let _ = ValidateRect(a().ov[i].h, None);
        }
        for o in &a().ov {
            let c = BOOL(0);
            let _ = DwmSetWindowAttribute(o.h, DWMWA_CLOAK, &c as *const _ as *const c_void, 4);
        }
        // um jogo (Minecraft e outros) prende o ponteiro na janela dele (ClipCursor) e o recentra a cada quadro enquanto
        // está na frente: as camadas da captura não ativam (WS_EX_NOACTIVATE) e o ponteiro ficava preso no meio da tela,
        // sem como escolher a área. Com o ponteiro preso, a captura vem para a frente (o jogo solta o ponteiro ao perder
        // o foco) e o jogo volta para a frente no fim
        if ponteiro_preso() {
            let fg = GetForegroundWindow();
            let i = a().ov.iter().position(|o| s.cur.x >= o.m.rc.left && s.cur.x < o.m.rc.right && s.cur.y >= o.m.rc.top && s.cur.y < o.m.rc.bottom).unwrap_or(0);
            if let Some(o) = a().ov.get(i) {
                focus_for_menu(o.h);
            }
            let _ = ClipCursor(None);
            ss().jogo = fg;
        }
        SetCursor(cursor_now());
    }
}
fn on_move(p: POINT) {
    let s = ss();
    let d = POINT { x: p.x - s.last.x, y: p.y - s.last.y };
    s.cur = p;
    match s.drag {
        Drag::New => {
            if s.space {
                s.p0.x += d.x; // Espaço seguro: move a seleção
                s.p0.y += d.y;
            }
            if (s.cur.x - s.p0.x).abs() > 2 || (s.cur.y - s.p0.y).abs() > 2 {
                s.moved = true;
            }
        }
        Drag::Move => {
            let mut r = offset(s.sel0, p.x - s.p0.x, p.y - s.p0.y);
            let v = s.shot.vr;
            if r.left < v.left {
                r = offset(r, v.left - r.left, 0);
            }
            if r.top < v.top {
                r = offset(r, 0, v.top - r.top);
            }
            if r.right > v.right {
                r = offset(r, v.right - r.right, 0);
            }
            if r.bottom > v.bottom {
                r = offset(r, 0, v.bottom - r.bottom);
            }
            s.sel = r;
        }
        Drag::Size => {
            let mut r = s.sel0;
            let (dx, dy, h) = (p.x - s.p0.x, p.y - s.p0.y, s.handle);
            if matches!(h, 0 | 6 | 7) {
                r.left += dx;
            }
            if matches!(h, 2..=4) {
                r.right += dx;
            }
            if matches!(h, 0..=2) {
                r.top += dy;
            }
            if matches!(h, 4..=6) {
                r.bottom += dy;
            }
            s.sel = norm(POINT { x: r.left, y: r.top }, POINT { x: r.right, y: r.bottom });
        }
        _ => {}
    }
    s.last = p;
    if s.bar && matches!(s.drag, Drag::None | Drag::Bar) {
        let b = bar_hit(p);
        s.hot = if b >= 0 && btn_enabled(b as usize) { b } else { -1 };
    }
    if s.mode == Mode::Window && s.drag != Drag::Bar {
        s.hover = if bar_hit(p) == -1 { window_at(p) } else { -1 };
    }
    invalidate_all();
}
fn on_down(h: HWND, p: POINT) {
    let s = ss();
    s.cur = p;
    s.last = p;
    unsafe {
        SetCapture(h);
    }
    let b = bar_hit(p);
    if b != -1 {
        s.drag = Drag::Bar;
        s.press = b;
        invalidate_all();
        return;
    }
    s.moved = false;
    if s.mode == Mode::Region {
        let hh = handle_hit(p);
        if hh >= 0 {
            (s.drag, s.handle, s.sel0, s.p0) = (Drag::Size, hh, s.sel, p);
        } else if s.bar && s.has_sel && in_rc(&s.sel, p) {
            (s.drag, s.sel0, s.p0) = (Drag::Move, s.sel, p);
        } else {
            (s.drag, s.p0) = (Drag::New, p);
        }
    } else {
        s.drag = Drag::Click;
    }
    invalidate_all();
}
fn on_up(p: POINT) {
    let s = ss();
    s.cur = p;
    let d = s.drag;
    s.drag = Drag::None;
    unsafe {
        if !GetCapture().0.is_null() {
            let _ = ReleaseCapture();
        }
    }
    match d {
        Drag::Bar => {
            let b = s.press;
            s.press = -1;
            if b >= 0 && bar_hit(p) == b && btn_enabled(b as usize) {
                bar_click(b as usize);
            }
            invalidate_all();
            return;
        }
        Drag::New => {
            s.drag = Drag::New; // para sel_now ver a seleção do arraste
            let r = sel_now();
            s.drag = Drag::None;
            let big = s.moved && r.right - r.left >= 3 && r.bottom - r.top >= 3;
            if s.bar {
                if big {
                    s.sel = r;
                }
            } else if big {
                launch(Job { kind: JobKind::Region, r, ..Default::default() });
                return;
            }
        }
        Drag::Click => {
            if s.mode == Mode::Window {
                let i = window_at(p);
                if i >= 0 {
                    let w_ = s.wins[i as usize];
                    launch(Job { kind: JobKind::Window, w: w_.h, r: w_.r, shadow: !s.alt, ..Default::default() });
                    return;
                }
            } else if s.mode == Mode::Screen {
                if let Some(m) = mon_index_at(&s.mons, p) {
                    launch(Job { kind: JobKind::Screens, mon: m as i32, r: s.mons[m].rc, ..Default::default() });
                    return;
                }
            }
        }
        _ => {}
    }
    invalidate_all();
}
fn on_key(vk: u16, down: bool) {
    let s = ss();
    if !s.on {
        return;
    }
    if vk == VK_ESCAPE.0 && down {
        if s.drag == Drag::New && s.bar {
            s.drag = Drag::None;
            unsafe {
                let _ = ReleaseCapture();
            }
            invalidate_all();
            return;
        }
        end_session();
        return;
    }
    if vk == VK_SPACE.0 {
        if down && !s.space {
            if s.drag == Drag::New {
                s.space = true;
            } else if !s.bar && s.drag == Drag::None {
                // Cmd+Shift+4 e Espaço: alterna a mira e a câmera de janela
                s.mode = if s.mode == Mode::Window { Mode::Region } else { Mode::Window };
                unsafe {
                    let _ = GetCursorPos(&mut s.cur);
                }
                s.hover = if s.mode == Mode::Window { window_at(s.cur) } else { -1 };
                unsafe {
                    SetCursor(cursor_now());
                }
                invalidate_all();
            }
            s.space = true;
        } else if !down {
            s.space = false;
        }
        return;
    }
    if vk == VK_RETURN.0 && down && s.bar && s.drag == Drag::None {
        capture_now();
        return;
    }
    if vk == VK_MENU.0 {
        invalidate_all();
    }
}
extern "system" fn ov_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    unsafe {
        if A.get().is_none() {
            return DefWindowProcW(h, m, w_, l);
        }
        let vp = || {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            p
        };
        let on = ss().on;
        match m {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                if let Some(i) = a().ov.iter().position(|o| o.h == h) {
                    render(i);
                }
                let _ = EndPaint(h, &ps);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SETCURSOR if on => {
                SetCursor(cursor_now());
                return LRESULT(1);
            }
            WM_MOUSEMOVE if on => on_move(vp()),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if on => on_down(h, vp()),
            WM_LBUTTONUP if on => on_up(vp()),
            WM_RBUTTONUP | WM_DPICHANGED => {}
            WM_CAPTURECHANGED => {
                if on && ss().drag != Drag::None && HWND(l.0 as *mut c_void) != h {
                    ss().drag = Drag::None;
                    invalidate_all();
                }
            }
            WM_CLOSE => {
                if on {
                    end_session();
                }
            }
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}

// ---------------------------------------------------------------- contagem regressiva (Temporizador)
fn paint_count() {
    let Some(c) = a().count.as_mut() else { return };
    let Some(rt) = c.l.rt.clone() else { return };
    unsafe {
        let rtb: ID2D1RenderTarget = rt.cast().unwrap();
        let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else { return };
        rt.BeginDraw();
        rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        let wd = c.l.w as f32;
        br.SetColor(&col(0.1, 0.1, 0.11, 0.72));
        rt.FillRoundedRectangle(&rr(rf(0.0, 0.0, wd, wd), 22.0 * c.sc, 22.0 * c.sc), &br);
        let f = fmt(54.0 * c.sc, DWRITE_FONT_WEIGHT_SEMI_BOLD);
        text(&rtb, &br, &c.left.to_string(), &f, rf(0.0, 0.0, wd, wd), col(1.0, 1.0, 1.0, 0.95), DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = rt.EndDraw(None, None);
    }
    c.l.show(c.pos, 255);
}
extern "system" fn def_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w_, l) }
}
fn start_countdown(j: Job, secs: i32) {
    let ms = monitors();
    let todas = j.kind == JobKind::Screens && j.mon < 0;
    let mut ctr = if todas { POINT::default() } else { center(&j.r) };
    let Some(mi) = mon_index_at(&ms, ctr) else { return };
    if todas {
        ctr = center(&ms[mi].rc);
    }
    let sc = ms[mi].sc;
    let n = (110.0 * sc).round() as i32;
    let mut c = Box::new(Count { l: Layer::default(), j, left: secs, sc, pos: POINT { x: ctr.x - n / 2, y: ctr.y - n / 2 } });
    c.l.create(w!("SequoiaCapturaContagem"), Some(def_proc), n, n, WS_EX_TRANSPARENT | WS_EX_NOACTIVATE);
    a().count = Some(c);
    paint_count();
    unsafe {
        SetTimer(a().msg, T_COUNT, 1000, None);
    }
}
fn tick_count() {
    let j = unsafe {
        let Some(c) = a().count.as_mut() else {
            let _ = KillTimer(a().msg, T_COUNT);
            return;
        };
        c.left -= 1;
        if c.left > 0 {
            paint_count();
            return;
        }
        let _ = KillTimer(a().msg, T_COUNT);
        let mut c = a().count.take().unwrap();
        c.l.destroy();
        let _ = DwmFlush();
        c.j
    };
    run(j, None); // foto nova: o temporizador existe para pegar a tela de agora
}

// ---------------------------------------------------------------- miniatura flutuante
fn destroy_thumb() {
    if let Some(mut t) = a().thumb.take() {
        t.l.destroy();
    }
}
fn thumb_out() {
    if let Some(t) = a().thumb.as_mut() {
        if t.phase != 2 {
            t.phase = 2;
            t.t0 = now_ms();
            t.out_from = t.off;
        }
    }
}
fn thumb_place() {
    if let Some(t) = a().thumb.as_ref() {
        t.l.show(POINT { x: t.home.x + t.off.round() as i32, y: t.home.y }, t.alpha);
    }
}
fn thumb_tick() {
    let Some(t) = a().thumb.as_mut() else { return };
    let now = now_ms();
    if t.dragging {
        return;
    }
    if t.phase == 0 {
        let k = ((now - t.t0) / 300.0).min(1.0) as f32;
        let e = 1.0 - (1.0 - k).powi(3);
        t.off = (1.0 - e) * 70.0 * t.sc;
        t.alpha = (255.0 * (k * 1.6).min(1.0)).round() as u8;
        if k >= 1.0 {
            t.phase = 1;
            t.stay_until = now + 5000.0;
        }
    } else if t.phase == 1 {
        t.alpha = 255;
        if !t.swipe {
            t.off = 0.0;
        }
        if !t.hover && !t.down && now > t.stay_until {
            thumb_out();
        }
    }
    let t = a().thumb.as_mut().unwrap();
    if t.phase == 2 {
        let k = ((now - t.t0) / 260.0).min(1.0) as f32;
        t.off = t.out_from + k * k * (t.l.w as f32 + 60.0 * t.sc);
        t.alpha = (255.0 * (1.0 - k)).round() as u8;
        if k >= 1.0 {
            destroy_thumb();
            return;
        }
    }
    thumb_place();
}
fn focus_for_menu(h: HWND) {
    unsafe {
        let m = 0x53484C4Cusize;
        keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), m);
        keybd_event(0xE8, 0, KEYBD_EVENT_FLAGS(0), m);
        keybd_event(0xE8, 0, KEYEVENTF_KEYUP, m);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, m);
        let _ = SetForegroundWindow(h);
        // issue #336: o menu fecha na hora se a dona não está na frente (o laço do ctxmenu confere). A barra é
        // WS_EX_NOACTIVATE e o truque do Alt nem sempre destrava o foco (o Shell segura o Alt com o mapeamento do Mac):
        // o botão Opções "não fazia nada". Segunda tentativa: ligada à fila da janela da frente, como o Windows permite
        if GetForegroundWindow() != h {
            let fg = GetForegroundWindow();
            let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
            let me = GetCurrentThreadId();
            let ligou = ft != 0 && ft != me && AttachThreadInput(ft, me, true).as_bool();
            let _ = BringWindowToTop(h);
            let _ = SetForegroundWindow(h);
            if ligou {
                let _ = AttachThreadInput(ft, me, false);
            }
        }
    }
}
fn thumb_menu(h: HWND) {
    use ctxmenu::Item;
    let items = [Item::new(tr("Abrir"), 1), Item::new(tr("Editar"), 2), Item::sep(), Item::new(tr("Mostrar no Finder"), 3), Item::new(tr("Copiar"), 4), Item::sep(), Item::new(tr("Apagar"), 5), Item::new(tr("Fechar"), 6)];
    {
        let t = a().thumb.as_mut().unwrap();
        t.down = false;
        t.hover = true;
    }
    focus_for_menu(h);
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    let id = ctxmenu::show_items(h, p, &items);
    let Some(path) = a().thumb.as_ref().map(|t| t.path.clone()) else { return };
    match id {
        1 | 2 => {
            open_shot(&path); // Editar: a marcação é da Pré-Visualização, como no Mac
            destroy_thumb();
        }
        3 => {
            let folder = std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            let finder = app_dir().join("WacOSFinder.exe");
            if finder.exists() {
                shell_open(&finder.to_string_lossy(), Some(&format!("\"{folder}\"")));
            } else {
                shell_open(&folder, None);
            }
            thumb_out();
        }
        4 => {
            let im = (|| unsafe {
                let p = wz(&path);
                let dec = wic().CreateDecoderFromFilename(pc(&p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
                let fr = dec.GetFrame(0).ok()?;
                let cv = wic().CreateFormatConverter().ok()?;
                cv.Initialize(&fr, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
                let (mut wd, mut ht) = (0, 0);
                cv.GetSize(&mut wd, &mut ht).ok()?;
                let mut px = vec![0u8; (wd * ht * 4) as usize];
                cv.CopyPixels(std::ptr::null(), wd * 4, &mut px).ok()?;
                let (mut dx, mut dy) = (96.0, 96.0);
                let _ = fr.GetResolution(&mut dx, &mut dy);
                Some((Img { w: wd as i32, h: ht as i32, px, alpha: true }, dx as f32))
            })();
            if let Some((im, dpi)) = im {
                if to_clipboard(&im, dpi) {
                    avisa_shell(true);
                }
            }
        }
        5 => {
            // para a Lixeira (dá para desfazer); o que não cabe nela seria apagado de vez e aí o Windows pergunta
            let mut from = w(&path);
            from.extend([0, 0]);
            let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(from.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_SILENT).0 as u16, ..Default::default() };
            unsafe {
                let _ = SHFileOperationW(&mut op);
            }
            destroy_thumb();
        }
        6 => thumb_out(),
        _ => {}
    }
}
fn thumb_drag(h: HWND) {
    let path = {
        let t = a().thumb.as_mut().unwrap();
        t.dragging = true;
        t.path.clone()
    };
    unsafe {
        let p = wz(&path);
        if let Ok(si) = SHCreateItemFromParsingName::<_, _, IShellItem>(pc(&p), None) {
            if let Ok(dobj) = si.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) {
                let _ = ShowWindow(h, SW_HIDE);
                let r = SHDoDragDrop(h, &dobj, None, DROPEFFECT_COPY);
                let eff = r.as_ref().copied().unwrap_or(DROPEFFECT_NONE);
                let hr = r.map(|_| ());
                if a().thumb.is_none() {
                    return;
                }
                if hr.is_ok() && eff != DROPEFFECT_NONE {
                    destroy_thumb();
                    return;
                }
                a().thumb.as_mut().unwrap().stay_until = now_ms() + 3000.0;
            }
        }
    }
    if let Some(t) = a().thumb.as_mut() {
        t.dragging = false;
        t.down = false;
    }
    thumb_place();
}
extern "system" fn thumb_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if A.get().is_none() || a().thumb.is_none() {
            return DefWindowProcW(h, m, w_, l);
        }
        let t = a().thumb.as_mut().unwrap();
        match m {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_TIMER => thumb_tick(),
            WM_MOUSEMOVE => {
                if !t.hover {
                    let mut tm = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut tm);
                    t.hover = true;
                }
                if t.down && t.phase != 2 {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let (dx, dy) = (p.x - t.down_pt.x, p.y - t.down_pt.y);
                    if !t.decided && dx.abs() + dy.abs() > (6.0 * t.sc) as i32 {
                        t.decided = true;
                        if dx > 0 && dx as f32 > dy.abs() as f32 * 1.3 {
                            t.swipe = true; // para a direita: guardar
                        } else {
                            thumb_drag(h); // para os lados/cima: arrastar o arquivo
                            return LRESULT(0);
                        }
                    }
                    if t.swipe {
                        t.off = dx.max(0) as f32;
                        thumb_place();
                    }
                }
            }
            0x02A3 /* WM_MOUSELEAVE */ => {
                t.hover = false;
                t.stay_until = t.stay_until.max(now_ms() + 1500.0);
            }
            WM_LBUTTONDOWN => {
                t.down = true;
                t.decided = false;
                t.swipe = false;
                let _ = GetCursorPos(&mut t.down_pt);
                SetCapture(h);
            }
            WM_LBUTTONUP => {
                let was = t.down;
                t.down = false;
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                let Some(t) = a().thumb.as_mut().filter(|_| was) else { return LRESULT(0) };
                if t.swipe {
                    t.swipe = false;
                    if t.off > 30.0 * t.sc {
                        thumb_out();
                    } else {
                        t.off = 0.0;
                    }
                    thumb_place();
                } else if !t.decided {
                    // clique: abre na Pré-Visualização (como no Mac) e a miniatura some
                    let p = t.path.clone();
                    open_shot(&p);
                    destroy_thumb();
                }
            }
            WM_RBUTTONUP => thumb_menu(h),
            WM_CAPTURECHANGED => {
                if t.down && !t.dragging {
                    t.down = false;
                    if t.swipe {
                        t.swipe = false;
                        t.off = 0.0;
                    }
                }
            }
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}
fn show_thumb(im: &Img, path: &str, m: &Mon) {
    destroy_thumb();
    let sc = m.sc;
    let (box_w, box_h) = (230.0 * sc, 150.0 * sc);
    let k = (box_w / im.w as f32).min(box_h / im.h as f32).min(1.0);
    let (img_w, img_h) = ((im.w as f32 * k).round().max(24.0 * sc), (im.h as f32 * k).round().max(24.0 * sc));
    let margin = (18.0 * sc).round();
    let (ww, hh) = ((img_w + 2.0 * margin) as i32, (img_h + 2.0 * margin) as i32);
    let mut t = Box::new(Thumb { path: path.to_string(), sc, img_w, img_h, margin, ..Default::default() });
    if !t.l.create(w!("SequoiaCapturaMiniatura"), Some(thumb_proc), ww, hh, WS_EX_NOACTIVATE) {
        t.l.destroy();
        return;
    }
    unsafe {
        let rt = t.l.rt.clone().unwrap();
        // a imagem reduzida (WIC, alta qualidade) e pré-multiplicada para o Direct2D
        let bmp = (|| {
            let wb = wic().CreateBitmapFromMemory(im.w as u32, im.h as u32, &GUID_WICPixelFormat32bppBGRA, im.w as u32 * 4, &im.px).ok()?;
            let cv = wic().CreateFormatConverter().ok()?;
            cv.Initialize(&wb, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            let scl = wic().CreateBitmapScaler().ok()?;
            scl.Initialize(&cv, img_w as u32, img_h as u32, WICBitmapInterpolationModeHighQualityCubic).ok()?;
            rt.CreateBitmapFromWicBitmap(&scl, None).ok()
        })();
        let bits = std::slice::from_raw_parts_mut(t.l.bits as *mut u8, (ww * hh * 4) as usize);
        if !im.alpha {
            // sombra própria da miniatura (a foto de janela já traz a dela)
            let sig = 7.0 * sc;
            let (ax, ay) = (profile(ww, margin, margin + img_w, sig), profile(hh, margin + 3.0 * sc, margin + img_h + 3.0 * sc, sig));
            for y in 0..hh as usize {
                for x in 0..ww as usize {
                    bits[(y * ww as usize + x) * 4 + 3] = (255.0 * 0.38 * ax[x] * ay[y]).round() as u8;
                }
            }
        } else {
            bits.fill(0);
        }
        let Ok(br) = rt.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
        rt.BeginDraw();
        let r = rf(margin, margin, margin + img_w, margin + img_h);
        let rad = if im.alpha { 0.0 } else { 5.0 * sc };
        if let Some(b) = bmp {
            if let Ok(bb) = rt.CreateBitmapBrush(&b, None, None) {
                bb.SetTransform(&mat::trans(r.left, r.top));
                bb.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                rt.FillRoundedRectangle(&rr(r, rad, rad), &bb);
            }
        }
        if !im.alpha {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.55));
            rt.DrawRoundedRectangle(&rr(inflate(r, -0.5), rad, rad), &br, 1.0, None);
            br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
            rt.DrawRoundedRectangle(&rr(inflate(r, 0.5), rad + 0.5, rad + 0.5), &br, 1.0, None);
        }
        let _ = rt.EndDraw(None, None);
    }
    // canto inferior direito da área de trabalho do monitor
    let gap = (14.0 * sc).round() as i32;
    t.home = POINT { x: m.work.right - gap - (margin + img_w) as i32, y: m.work.bottom - gap - (margin + img_h) as i32 };
    t.phase = 0;
    t.t0 = now_ms();
    t.off = 70.0 * sc;
    let th = t.l.h;
    a().thumb = Some(t);
    thumb_place();
    unsafe {
        SetTimer(th, 1, 15, None);
    }
}

// ---------------------------------------------------------------- janela de mensagens e início
extern "system" fn msg_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if A.get().is_none() {
            return DefWindowProcW(h, m, w_, l);
        }
        if m == a().wm_captura && m != 0 {
            let kind = w_.0 as i32;
            let clip = l.0 & 1 != 0;
            if matches!(kind, 3..=5) {
                if a().count.is_some() || WINDOW_BUSY.load(std::sync::atomic::Ordering::Acquire) {
                    return LRESULT(0); // contagem em andamento
                }
                if ss().on {
                    if kind == 5 && !ss().bar {
                        end_session();
                        start_session(5, clip);
                    }
                    return LRESULT(0);
                }
                start_session(kind, clip);
            } else if kind == 0 {
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        match m {
            WM_WINDOW_READY => {
                let Some(result) = CAPTURE_RESULT.lock().unwrap().take() else { return LRESULT(0) };
                WINDOW_BUSY.store(false, std::sync::atomic::Ordering::Release);
                let mons = monitors();
                if let Some(i) = mon_index_at(&mons, center(&result.bounds)) {
                    deliver(&mut [result.pixels], &[96.0 * result.scale], result.clip, &mons[i]);
                }
            }
            WM_APP_KEY => on_key(w_.0 as u16, l.0 != 0),
            WM_TIMER if w_.0 == T_COUNT => tick_count(),
            WM_DISPLAYCHANGE => {
                if !ss().on {
                    destroy_overlays();
                }
            }
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}

/// --foto: a barra do Win+Shift+5 desenhada sobre uma tela sintética (degradê com "janelas"), sem foto da tela real
fn foto_barra(caminho: &str) -> Result<()> {
    let mons = monitors();
    let m = *mons.iter().find(|m| m.primary).unwrap_or(&mons[0]);
    let (ww, hh) = (m.rc.right - m.rc.left, m.rc.bottom - m.rc.top);
    let mut px = vec![0u8; (ww * hh * 4) as usize];
    for y in 0..hh {
        for x in 0..ww {
            let i = ((y * ww + x) * 4) as usize;
            let (fx, fy) = (x as f32 / ww as f32, y as f32 / hh as f32);
            let janela = (fx > 0.12 && fx < 0.46 && fy > 0.15 && fy < 0.62) || (fx > 0.52 && fx < 0.88 && fy > 0.3 && fy < 0.8);
            let (r, g, b) = if janela { (236.0, 236.0, 240.0) } else { (40.0 + 120.0 * fx, 70.0 + 90.0 * fy, 160.0 + 60.0 * (1.0 - fx)) };
            px[i..i + 4].copy_from_slice(&[b as u8, g as u8, r as u8, 255]);
        }
    }
    let s = ss();
    s.mons = mons.clone();
    s.shot = Shot { vr: m.rc, img: Img { w: ww, h: hh, px, alpha: false }, ..Default::default() };
    s.on = true;
    s.bar = true;
    s.mode = Mode::Region;
    s.sel = default_sel();
    s.has_sel = true;
    s.cur = POINT { x: s.sel.right + 60, y: s.sel.top + 40 };
    s.hot = B_CAPTURE as i32;
    layout_bar(&m);
    unsafe {
        let bmp = wic().CreateBitmap(ww as u32, hh as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        let rt: ID2D1RenderTarget = d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
        let mut o = Ov { m, rt: Some(rt.clone()), ..Default::default() };
        make_dash(&mut o);
        upload(&mut o);
        rt.BeginDraw();
        render_into(&rt, &o, true);
        rt.EndDraw(None, None)?;
        salvar_png(&bmp, caminho)
    }
}
/// --foto-sombra: uma janela sintética com os cantos do Windows 11 e a sombra do Mac (o PNG transparente da captura)
fn foto_sombra(caminho: &str) -> bool {
    let (ww, hh) = (420, 280);
    let mut px = vec![0u8; ww * hh * 4];
    for y in 0..hh {
        for x in 0..ww {
            let c: [u8; 4] = if y < 40 { [235, 235, 235, 255] } else if (x / 30 + y / 30) % 2 == 0 { [250, 250, 250, 255] } else { [220, 228, 240, 255] };
            px[(y * ww + x) * 4..][..4].copy_from_slice(&c);
        }
    }
    let mut im = Img { w: ww as i32, h: hh as i32, px, alpha: true };
    corners(&mut im, 8.0);
    let im = with_shadow(&im, 1.0);
    save_png(&im, 96.0, caminho)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut kind, mut clip) = (0, false);
    for x in &args {
        match x.as_str() {
            "/3" | "--tela" => kind = 3,
            "/4" | "--regiao" => kind = 4,
            "/5" | "--barra" => kind = 5,
            "/c" | "--copiar" => clip = true,
            "/sair" | "--sair" => kind = -1,
            _ => {}
        }
    }
    let foto = arg_valor("--foto");
    let foto_sombra_p = arg_valor("--foto-sombra");
    let teste = foto.is_some() || foto_sombra_p.is_some();
    let wm_captura = reg_msg("SequoiaCaptura");
    unsafe {
        if !teste {
            let _ = CreateMutexW(None, true, w!("SequoiaCapturaUmaInstancia"));
            if GetLastError() == ERROR_ALREADY_EXISTS {
                // já residente: repassa o pedido
                if let Some(wd) = find_window("SequoiaCapturaMsg") {
                    if kind != 0 {
                        let _ = PostMessageW(wd, wm_captura, WPARAM(if kind == -1 { 0 } else { kind as usize }), LPARAM(clip as isize));
                    }
                }
                return;
            }
            if kind == -1 {
                return;
            }
        }
    }
    if !app2d::init() {
        std::process::exit(1);
    }
    unsafe {
        let _ = OleInitialize(None);
    }
    let Ok(wic) = (unsafe { CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }) else { std::process::exit(1) };
    let family = ["SF Pro Text", "SF Pro", "Segoe UI Variable Text", "Segoe UI"].into_iter().find(|f| app2d::has_font(f)).unwrap_or("Segoe UI").to_string();
    *A.get() = Some(App {
        wic,
        family,
        fonts: Vec::new(),
        cfg: if teste { Cfg::default() } else { load_cfg() },
        msg: HWND::default(),
        wm_captura,
        ov: Vec::new(),
        s: Sess::default(),
        cross: HCURSOR::default(),
        camera: HCURSOR::default(),
        cursor_sc: 0.0,
        count: None,
        thumb: None,
        foto: teste,
    });
    if let Some(p) = foto {
        println!("foto: {p} {:?}", foto_barra(&p));
        return;
    }
    if let Some(p) = foto_sombra_p {
        println!("foto-sombra: {p} {}", foto_sombra(&p));
        return;
    }
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(msg_proc), hInstance: hi, lpszClassName: w!("SequoiaCapturaMsg"), ..Default::default() };
        RegisterClassExW(&wc);
        let msg = CreateWindowExW(WS_EX_TOOLWINDOW, w!("SequoiaCapturaMsg"), w!("Captura de Tela"), WS_POPUP, 0, 0, 0, 0, None, None, hi, None).unwrap_or_default();
        a().msg = msg;
        app2d::s().wnd = msg;
        let _ = ChangeWindowMessageFilterEx(msg, wm_captura, MSGFLT_ALLOW, None); // o Shell pode estar com outro nível de integridade
        // aquece o que demora na primeira vez (janelas por monitor, alvos do Direct2D, ponteiros)
        ensure_cursors();
        ensure_overlays(&monitors());
        if kind > 0 {
            let _ = PostMessageW(msg, wm_captura, WPARAM(kind as usize), LPARAM(clip as isize));
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        end_session();
        destroy_thumb();
        destroy_overlays();
        OleUninitialize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_ex_style_prevents_foreground_activation() {
        assert_ne!(OVERLAY_EX_STYLE.0 & WS_EX_TOPMOST.0, 0);
        assert_ne!(OVERLAY_EX_STYLE.0 & WS_EX_TOOLWINDOW.0, 0);
        assert_ne!(OVERLAY_EX_STYLE.0 & WS_EX_NOACTIVATE.0, 0);
    }

    #[test]
    fn overlay_mouse_activate_does_not_steal_focus() {
        let res = ov_proc(HWND::default(), WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0));
        assert_eq!(res, LRESULT(MA_NOACTIVATE as isize));
    }
}
