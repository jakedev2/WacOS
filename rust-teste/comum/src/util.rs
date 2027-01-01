//! Pequenas ajudas que o C++ tinha de graça: D2D1::RectF, D2D1::ColorF, GET_X_LPARAM, wstring <-> String...

use windows::core::PCWSTR;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::System::LibraryLoader::GetModuleFileNameW;

pub type RectF = D2D_RECT_F;
pub type Cor = D2D1_COLOR_F;
pub type Ponto = D2D_POINT_2F;

#[inline]
pub const fn rf(l: f32, t: f32, r: f32, b: f32) -> RectF {
    D2D_RECT_F { left: l, top: t, right: r, bottom: b }
}
#[inline]
pub const fn col(r: f32, g: f32, b: f32, a: f32) -> Cor {
    D2D1_COLOR_F { r, g, b, a }
}
/// app2d::Rgb(r, g, b, a)
#[inline]
pub fn rgb(r: i32, g: i32, b: i32, a: f32) -> Cor {
    col(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
}
#[inline]
pub const fn pt(x: f32, y: f32) -> Ponto {
    D2D_POINT_2F { x, y }
}
#[inline]
pub fn in_rect(r: &RectF, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
#[inline]
pub fn rr(r: RectF, rx: f32, ry: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT { rect: r, radiusX: rx, radiusY: ry }
}
#[inline]
pub fn ell(c: Ponto, rx: f32, ry: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE { point: c, radiusX: rx, radiusY: ry }
}
pub fn inflate(r: RectF, d: f32) -> RectF {
    rf(r.left - d, r.top - d, r.right + d, r.bottom + d)
}

/// Traça uma polilinha num único PathGeometry (evita sobreposição dupla de alfa nos vértices).
pub unsafe fn draw_polyline(
    rt: &ID2D1RenderTarget,
    b: &ID2D1Brush,
    pts: &[Ponto],
    w_: f32,
    closed: bool,
    style: Option<&ID2D1StrokeStyle>,
) {
    if pts.len() < 2 {
        return;
    }
    let Ok(f) = rt.GetFactory() else { return };
    let Ok(g) = f.CreatePathGeometry() else { return };
    if let Ok(sk) = g.Open() {
        sk.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
        for p in &pts[1..] {
            sk.AddLine(*p);
        }
        sk.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        let _ = sk.Close();
        rt.DrawGeometry(&g, b, w_, style);
    }
}

/// Traça vários segmentos num único PathGeometry (evita sobreposição dupla de alfa nos cruzamentos/vértices).
pub unsafe fn draw_strokes(
    rt: &ID2D1RenderTarget,
    b: &ID2D1Brush,
    segs: &[(Ponto, Ponto)],
    w_: f32,
    style: Option<&ID2D1StrokeStyle>,
) {
    if segs.is_empty() {
        return;
    }
    let Ok(f) = rt.GetFactory() else { return };
    let Ok(g) = f.CreatePathGeometry() else { return };
    if let Ok(sk) = g.Open() {
        for &(p1, p2) in segs {
            sk.BeginFigure(p1, D2D1_FIGURE_BEGIN_HOLLOW);
            sk.AddLine(p2);
            sk.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        let _ = sk.Close();
        rt.DrawGeometry(&g, b, w_, style);
    }
}

/// texto para UTF-16 sem o zero do fim (DrawText, CreateTextLayout)
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
/// texto para UTF-16 com o zero do fim (PCWSTR)
pub fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
/// UTF-16 (até o primeiro zero) para String
pub fn from_w(v: &[u16]) -> String {
    let n = v.iter().position(|&c| c == 0).unwrap_or(v.len());
    String::from_utf16_lossy(&v[..n])
}
pub unsafe fn from_pcwstr(p: PCWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(p.as_wide())
}

/// Um PCWSTR que vive enquanto o Vec viver: `let t = wz("x"); f(pc(&t))`
#[inline]
pub fn pc(v: &[u16]) -> PCWSTR {
    PCWSTR(v.as_ptr())
}

#[inline]
pub fn get_x_lparam(l: LPARAM) -> i32 {
    (l.0 & 0xFFFF) as i16 as i32
}
#[inline]
pub fn get_y_lparam(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xFFFF) as i16 as i32
}
#[inline]
pub fn loword(v: usize) -> u32 {
    (v & 0xFFFF) as u32
}
#[inline]
pub fn hiword(v: usize) -> u32 {
    ((v >> 16) & 0xFFFF) as u32
}
#[inline]
pub fn makelparam(lo: i32, hi: i32) -> LPARAM {
    LPARAM(((lo as u16 as u32) | ((hi as u16 as u32) << 16)) as i32 as isize)
}

/// pasta do executável (bin\)
pub fn exe_dir() -> std::path::PathBuf {
    let mut b = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(None, &mut b) } as usize;
    let p = std::path::PathBuf::from(String::from_utf16_lossy(&b[..n]));
    p.parent().map(|p| p.to_path_buf()).unwrap_or_default()
}
/// pasta da instalação (a de cima do bin\): onde ficam icones\, docs\...
/// No teste em Rust (target\release) não existe icones\: cai na instalação do WacOS, se houver.
pub fn install_dir() -> std::path::PathBuf {
    let d = exe_dir();
    if let Some(p) = d.parent() {
        if p.join("icones").exists() {
            return p.to_path_buf();
        }
    }
    if let Some(la) = std::env::var_os("LOCALAPPDATA") {
        let p = std::path::PathBuf::from(la).join("Programs").join(crate::edicao::PASTA);
        if p.join("icones").exists() {
            return p;
        }
    }
    d.parent().map(|p| p.to_path_buf()).unwrap_or(d)
}

/// %APPDATA%\Shell\<nome> (cria a pasta)
pub fn data_path(nome: &str) -> std::path::PathBuf {
    let ad = std::env::var_os("APPDATA").unwrap_or_default();
    let d = std::path::PathBuf::from(ad).join("Shell");
    // a pasta é criada uma vez por processo: a barra chama isto a cada quadro e, com o disco ocupado,
    // cada create_dir_all chegava a travar a interface por segundos
    static CRIADA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !CRIADA.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let _ = std::fs::create_dir_all(&d);
    }
    d.join(nome)
}

/// Pincel sólido temporário (o C++ fazia CreateSolidColorBrush + Release)
pub unsafe fn brush(rt: &ID2D1RenderTarget, c: Cor) -> Option<ID2D1SolidColorBrush> {
    rt.CreateSolidColorBrush(&c, None).ok()
}

pub unsafe fn linear(rt: &ID2D1RenderTarget, stops: &[(f32, Cor)], a: Ponto, b: Ponto) -> Option<ID2D1LinearGradientBrush> {
    let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
    let gs = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
    let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: a, endPoint: b };
    rt.CreateLinearGradientBrush(&props, None, &gs).ok()
}

pub unsafe fn radial(rt: &ID2D1RenderTarget, stops: &[(f32, Cor)], centro: Ponto, ofs: Ponto, rx: f32, ry: f32) -> Option<ID2D1RadialGradientBrush> {
    let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
    let gs = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: centro, gradientOriginOffset: ofs, radiusX: rx, radiusY: ry };
    rt.CreateRadialGradientBrush(&props, None, &gs).ok()
}

/// Matrix3x2 (D2D1::Matrix3x2F)
pub mod mat {
    use windows::Foundation::Numerics::Matrix3x2;
    pub fn ident() -> Matrix3x2 {
        Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 }
    }
    pub fn trans(x: f32, y: f32) -> Matrix3x2 {
        Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y }
    }
    pub fn scale(sx: f32, sy: f32, cx: f32, cy: f32) -> Matrix3x2 {
        Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: cx - sx * cx, M32: cy - sy * cy }
    }
    pub fn rot(graus: f32, cx: f32, cy: f32) -> Matrix3x2 {
        let a = graus.to_radians();
        let (s, c) = a.sin_cos();
        Matrix3x2 { M11: c, M12: s, M21: -s, M22: c, M31: cx - c * cx + s * cy, M32: cy - s * cx - c * cy }
    }
    /// a * b (primeiro a, depois b), como D2D1::Matrix3x2F
    pub fn mul(a: &Matrix3x2, b: &Matrix3x2) -> Matrix3x2 {
        Matrix3x2 {
            M11: a.M11 * b.M11 + a.M12 * b.M21,
            M12: a.M11 * b.M12 + a.M12 * b.M22,
            M21: a.M21 * b.M11 + a.M22 * b.M21,
            M22: a.M21 * b.M12 + a.M22 * b.M22,
            M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
            M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
        }
    }
}

/// RegisterWindowMessageW com cache por nome
pub fn reg_msg(nome: &str) -> u32 {
    use std::collections::HashMap;
    static CACHE: crate::Global<Option<HashMap<String, u32>>> = crate::Global::new(None);
    let m = CACHE.get().get_or_insert_with(HashMap::new);
    if let Some(v) = m.get(nome) {
        return *v;
    }
    let t = wz(nome);
    let v = unsafe { windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(pc(&t)) };
    m.insert(nome.to_string(), v);
    v
}

/// FindWindowW(classe, NULL)
pub fn find_window(classe: &str) -> Option<HWND> {
    let t = wz(classe);
    unsafe { windows::Win32::UI::WindowsAndMessaging::FindWindowW(pc(&t), PCWSTR::null()).ok().filter(|h| !h.0.is_null()) }
}

/// Valor do argumento `--nome valor` na linha de comando
pub fn arg_valor(nome: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter().position(|x| x == nome).and_then(|i| a.get(i + 1).cloned())
}
pub fn tem_arg(nome: &str) -> bool {
    std::env::args().any(|x| x == nome)
}

/// Leave space before the end of a media item when its duration permits it.
pub fn media_seek_position(seconds: f64, duration: f64) -> f64 {
    if !seconds.is_finite() {
        return 0.0;
    }
    if duration.is_finite() && duration > 0.0 {
        seconds.clamp(0.0, (duration - 0.05).max(0.0))
    } else {
        seconds.max(0.0)
    }
}

#[test]
fn media_seek_handles_short_items_and_unknown_durations() {
    assert_eq!(media_seek_position(0.01, 0.02), 0.0);
    assert_eq!(media_seek_position(3.0, 2.0), 1.95);
    assert_eq!(media_seek_position(3.0, 0.0), 3.0);
    assert_eq!(media_seek_position(-1.0, 2.0), 0.0);
    assert_eq!(media_seek_position(f64::NAN, 2.0), 0.0);
}

/// ShellExecuteW(nullptr, "open", arquivo, params, nullptr, SW_SHOWNORMAL)
pub fn shell_open(arquivo: &str, params: Option<&str>) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let f = wz(arquivo);
    let p = params.map(wz);
    let op = wz("open");
    let r = unsafe { ShellExecuteW(None, pc(&op), pc(&f), p.as_ref().map(|v| pc(v)).unwrap_or(PCWSTR::null()), PCWSTR::null(), SW_SHOWNORMAL) };
    r.0 as isize > 32
}

/// um caminho entre aspas na linha de comando: "D:\" virava D:" (a barra final escapa a aspa no CommandLineToArgvW)
pub fn aspas_caminho(caminho: &str) -> String {
    if caminho.ends_with('\\') {
        format!("\"{caminho}\\\"")
    } else {
        format!("\"{caminho}\"")
    }
}

/// "Mostrar no Finder" / "Mostrar na pasta": com o Finder no lugar das pastas (finder_padrao=1, fora do modo só Dock)
/// abre o Finder direto, na pasta do item e com ele selecionado (`--selecionar <caminho>`); senão o Explorador
/// (`/select`). Direto, sem o Explorador no meio: SHOpenFolderAndSelectItems passa pela thread da mesa do explorer.exe
/// e, com ela parada (18/12: o Lively Wallpaper dentro da Progman travou a thread), nunca volta e nada abre.
pub fn mostrar_no_finder(caminho: &str) -> bool {
    if caminho.is_empty() {
        return false;
    }
    let finder = exe_dir().join(crate::nomes::EXE_FINDER);
    let no_finder = crate::ajustes::setting("finder_padrao", "1") == "1" && crate::ajustes::setting("modo", "completo") != "dock";
    if no_finder && finder.is_file() && shell_open(&finder.to_string_lossy(), Some(&format!("--selecionar {}", aspas_caminho(caminho)))) {
        return true;
    }
    shell_open("explorer.exe", Some(&format!("/select,{}", aspas_caminho(caminho))))
}

/// Texto na área de transferência (CF_UNICODETEXT)
pub fn clipboard_set_text(owner: HWND, s: &str) -> bool {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let v = wz(s);
    unsafe {
        if OpenClipboard(owner).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut ok = false;
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, v.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len());
                let _ = GlobalUnlock(g);
                ok = SetClipboardData(13 /* CF_UNICODETEXT */, HANDLE(g.0)).is_ok();
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

/// Texto da área de transferência
pub fn clipboard_get_text(owner: HWND) -> Option<String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        OpenClipboard(owner).ok()?;
        let r = (|| {
            let h = GetClipboardData(13).ok()?;
            let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0;
            while *p.add(n) != 0 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(s)
        })();
        let _ = CloseClipboard();
        r
    }
}

/// Miniatura do Shell (IShellItemImageFactory) em BGRA (alfa 255): a capa de um .mp3, a foto, o ícone
pub fn shell_thumbnail(path: &str, size: i32, flags: windows::Win32::UI::Shell::SIIGBF) -> Option<(u32, u32, Vec<u8>)> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let p = wz(path);
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(pc(&p), None).ok()?;
        let hb = f.GetImage(SIZE { cx: size, cy: size }, flags).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(hb, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let (w_, h_) = (bm.bmWidth as u32, bm.bmHeight.unsigned_abs());
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_ as i32, biHeight: -(h_ as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut px = vec![0u8; (w_ * h_ * 4) as usize];
        let dc = GetDC(None);
        GetDIBits(dc, hb, 0, h_, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(hb);
        Some((w_, h_, px))
    }
}

/// Bitmap do Direct2D a partir de BGRA pré-multiplicado. No tema System 1 toda imagem vira 1 bit (um_bit): ícones,
/// miniaturas e fotos saem em preto e branco, como na tela do Mac de 1984
pub unsafe fn bitmap_bgra(rt: &ID2D1RenderTarget, w_: u32, h_: u32, px: &[u8]) -> Option<ID2D1Bitmap> {
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    let bp = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 0.0, dpiY: 0.0 };
    if crate::semaforo::system1() && px.len() >= (w_ * h_ * 4) as usize {
        let v = um_bit(px, w_, h_);
        return rt.CreateBitmap(D2D_SIZE_U { width: w_, height: h_ }, Some(v.as_ptr() as *const _), w_ * 4, &bp).ok();
    }
    rt.CreateBitmap(D2D_SIZE_U { width: w_, height: h_ }, Some(px.as_ptr() as *const _), w_ * 4, &bp).ok()
}
/// System 1: a imagem (BGRA pré-multiplicado) em 1 bit — só preto, branco e transparente. O brilho vira pontilhado
/// ordenado (Bayer 8x8, o mesmo xadrez fino da mesa) e a borda de tudo que é opaco ganha o contorno preto de 1 pixel,
/// como os ícones desenhados à mão de 1984
pub fn um_bit(px: &[u8], w_: u32, h_: u32) -> Vec<u8> {
    let (w, h) = (w_ as usize, h_ as usize);
    // ícones (até 512 px): primeiro reduzidos à grade de 32 x 32 dos ícones de 1984 (a média de cada bloco); o pontilhado
    // e o contorno são feitos nessa grade e cada ponto vira um bloco cheio, como o pixel grande da tela antiga
    if w == h && w > 32 && w <= 512 {
        let n = 32usize;
        let mut peq = vec![0u8; n * n * 4];
        for by in 0..n {
            for bx in 0..n {
                let (x0, x1, y0, y1) = (bx * w / n, ((bx + 1) * w / n).max(bx * w / n + 1), by * h / n, ((by + 1) * h / n).max(by * h / n + 1));
                let mut soma = [0u32; 4];
                for y in y0..y1 {
                    for x in x0..x1 {
                        for c in 0..4 {
                            soma[c] += px[(y * w + x) * 4 + c] as u32;
                        }
                    }
                }
                let q = ((x1 - x0) * (y1 - y0)) as u32;
                for c in 0..4 {
                    peq[(by * n + bx) * 4 + c] = (soma[c] / q) as u8;
                }
            }
        }
        let p1 = um_bit_grade(&peq, n, n);
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let s = ((y * n / h) * n + x * n / w) * 4;
                out[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&p1[s..s + 4]);
            }
        }
        return out;
    }
    um_bit_grade(px, w, h)
}
fn um_bit_grade(px: &[u8], w: usize, h: usize) -> Vec<u8> {
    const BAYER: [[u8; 8]; 8] = crate::tema::BAYER8;
    let opaco = |x: usize, y: usize| px[(y * w + x) * 4 + 3] >= 128;
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) * 4;
            if !opaco(x, y) {
                continue; // transparente
            }
            let borda = x == 0 || y == 0 || x + 1 == w || y + 1 == h || !opaco(x - 1, y) || !opaco(x + 1, y) || !opaco(x, y - 1) || !opaco(x, y + 1);
            let a = px[i + 3] as f32;
            // o brilho sem o alfa, com um pouco mais de contraste (os ícones coloridos viravam cinza chapado)
            let l = (0.114 * px[i] as f32 + 0.587 * px[i + 1] as f32 + 0.299 * px[i + 2] as f32) / a;
            let l = ((l - 0.5) * 1.35 + 0.5).clamp(0.0, 1.0);
            let limiar = (BAYER[y & 7][x & 7] as f32 + 0.5) / 64.0;
            let v = if !borda && l > limiar { 255 } else { 0 };
            out[i..i + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    out
}

/// Uma propriedade de texto do Shell (PKEY_Title...) de um arquivo
pub fn prop_text(ps: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore, k: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY) -> String {
    unsafe {
        let Ok(v) = ps.GetValue(k) else { return String::new() };
        match windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&v) {
            Ok(p) => {
                let s = from_pcwstr(PCWSTR(p.0));
                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
                s.split("; ").next().unwrap_or("").to_string()
            }
            Err(_) => String::new(),
        }
    }
}
pub fn prop_u64(ps: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore, k: &windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY) -> u64 {
    unsafe { ps.GetValue(k).ok().and_then(|v| windows::Win32::System::Com::StructuredStorage::PropVariantToUInt64(&v).ok()).unwrap_or(0) }
}
pub fn property_store(path: &str) -> Option<windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore> {
    use windows::Win32::UI::Shell::PropertiesSystem::*;
    let p = wz(path);
    unsafe { SHGetPropertyStoreFromParsingName(pc(&p), None, GPS_DEFAULT).ok() }
}

/// SetWindowLongPtrW que compila nos dois tamanhos (em 32 bits o Windows só tem o SetWindowLongW, de i32): a
/// WacOSWindow.dll sai também em 32 bits, para o rundll32 de 32 bits
pub unsafe fn set_wlp(h: HWND, i: windows::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX, v: isize) -> isize {
    #[cfg(target_pointer_width = "64")]
    return windows::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(h, i, v);
    #[cfg(target_pointer_width = "32")]
    return windows::Win32::UI::WindowsAndMessaging::SetWindowLongW(h, i, v as i32) as isize;
}
/// GetWindowLongPtrW nos dois tamanhos (ver `set_wlp`)
pub unsafe fn get_wlp(h: HWND, i: windows::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX) -> isize {
    #[cfg(target_pointer_width = "64")]
    return windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(h, i);
    #[cfg(target_pointer_width = "32")]
    return windows::Win32::UI::WindowsAndMessaging::GetWindowLongW(h, i) as isize;
}
/// GetClassLongPtrW nos dois tamanhos (ver `set_wlp`)
pub unsafe fn get_clp(h: HWND, i: windows::Win32::UI::WindowsAndMessaging::GET_CLASS_LONG_INDEX) -> usize {
    #[cfg(target_pointer_width = "64")]
    return windows::Win32::UI::WindowsAndMessaging::GetClassLongPtrW(h, i);
    #[cfg(target_pointer_width = "32")]
    return windows::Win32::UI::WindowsAndMessaging::GetClassLongW(h, i) as usize;
}
/// SetClassLongPtrW nos dois tamanhos (ver `set_wlp`)
pub unsafe fn set_clp(h: HWND, i: windows::Win32::UI::WindowsAndMessaging::GET_CLASS_LONG_INDEX, v: isize) -> usize {
    #[cfg(target_pointer_width = "64")]
    return windows::Win32::UI::WindowsAndMessaging::SetClassLongPtrW(h, i, v);
    #[cfg(target_pointer_width = "32")]
    return windows::Win32::UI::WindowsAndMessaging::SetClassLongW(h, i, v as i32) as usize;
}

/// Discord: o Helium (e outros navegadores feitos do Chromium) roda como chrome.exe e aparecia como "Chrome" na busca
/// e no Monitor de Atividade. Se o chrome.exe/chromium.exe não é o da Google e a descrição do arquivo é a genérica
/// ("Google Chrome", "Chromium"...), o nome vem da pasta do produto: <Empresa>\<Produto>\Application\chrome.exe
/// -> "Produto" (sem "Application", sem pastas de versão)
pub fn nome_chromium(exe: &str, descricao: &str) -> Option<String> {
    let low = exe.to_lowercase().replace('/', "\\");
    let base = low.rsplit('\\').next().unwrap_or("");
    if base != "chrome.exe" && base != "chromium.exe" {
        return None;
    }
    if low.contains("\\google\\chrome") {
        return None;
    }
    let d = descricao.trim().to_lowercase();
    let generica = d.is_empty() || d == "chrome" || d == "google chrome" || d == "chromium" || d.starts_with("google chrome ") || d.contains("chromium");
    if !generica {
        return None;
    }
    let partes: Vec<&str> = exe.split(['\\', '/']).collect();
    for p in partes.iter().rev().skip(1) {
        let pl = p.to_lowercase();
        let versao = !p.is_empty() && p.chars().all(|c| c.is_ascii_digit() || c == '.');
        if p.is_empty() || versao || pl == "application" || pl == "bin" || pl == "app" || pl.ends_with(':') {
            continue;
        }
        if ["program files", "program files (x86)", "local", "appdata", "programs", "users"].contains(&pl.as_str()) {
            return None;
        }
        let mut n = p.to_string();
        if let Some(c) = n.get_mut(0..1) {
            c.make_ascii_uppercase();
        }
        return Some(n);
    }
    None
}

// ---- foto: um "agora" fixo, para nenhuma foto mostrar a hora nem o fuso da pessoa
/// Só no modo foto (--foto/--captura): WACOS_FOTO_AGORA="AAAA-MM-DD HH:MM" é o agora em UTC e WACOS_FOTO_FUSO o fuso
/// do Windows usado como local (padrão "Pacific Standard Time", o de Cupertino). Fora disso, None e vale o relógio do PC
pub fn foto_agora_utc() -> Option<windows::Win32::Foundation::SYSTEMTIME> {
    if !std::env::args().any(|a| a.starts_with("--foto") || a.starts_with("--captura")) {
        return None;
    }
    let v = std::env::var("WACOS_FOTO_AGORA").ok()?;
    let (d, h) = v.trim().split_once([' ', 'T'])?;
    let mut d = d.split('-').map(|x| x.parse::<u16>().ok());
    let mut h = h.split(':').map(|x| x.parse::<u16>().ok());
    Some(windows::Win32::Foundation::SYSTEMTIME { wYear: d.next()??, wMonth: d.next()??, wDay: d.next()??, wHour: h.next()??, wMinute: h.next()??, ..Default::default() })
}
/// o fuso das fotos com o agora fixo
pub fn foto_fuso() -> Option<windows::Win32::System::Time::DYNAMIC_TIME_ZONE_INFORMATION> {
    use windows::Win32::System::Time::*;
    let nome = std::env::var("WACOS_FOTO_FUSO").unwrap_or_else(|_| "Pacific Standard Time".into());
    let mut k = 0u32;
    loop {
        let mut d = DYNAMIC_TIME_ZONE_INFORMATION::default();
        if unsafe { EnumDynamicTimeZoneInformation(k, &mut d) } != 0 {
            return None;
        }
        let n = d.TimeZoneKeyName.iter().position(|&c| c == 0).unwrap_or(d.TimeZoneKeyName.len());
        if String::from_utf16_lossy(&d.TimeZoneKeyName[..n]) == nome {
            return Some(d);
        }
        k += 1;
    }
}
/// agora em UTC (o fixo na foto, se houver)
pub fn agora_utc() -> windows::Win32::Foundation::SYSTEMTIME {
    foto_agora_utc().unwrap_or_else(|| unsafe { windows::Win32::System::SystemInformation::GetSystemTime() })
}
/// agora na hora local (na foto com o agora fixo: no fuso da foto)
pub fn agora_local() -> windows::Win32::Foundation::SYSTEMTIME {
    use windows::Win32::System::Time::*;
    // Do not enumerate Windows time zones on every live clock read.
    // The tuple evaluated foto_fuso() even without WACOS_FOTO_AGORA.
    if let Some(u) = foto_agora_utc() {
        if let Some(z) = foto_fuso() {
            let mut out = windows::Win32::Foundation::SYSTEMTIME::default();
            if unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(&z), &u, &mut out) }.is_ok() {
                return out;
            }
        }
    }
    unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }
}
/// agora em segundos desde 1970 (o fixo na foto, se houver)
pub fn agora_unix() -> i64 {
    if let Some(u) = foto_agora_utc() {
        let mut f = windows::Win32::Foundation::FILETIME::default();
        if unsafe { windows::Win32::System::Time::SystemTimeToFileTime(&u, &mut f) }.is_ok() {
            let t = ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64;
            return t / 10_000_000 - 11_644_473_600;
        }
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
/// As bibliotecas do Lively Wallpaper (as pastas `wallpapers`, uma subpasta com LivelyInfo.json por papel): a da versão
/// do instalador (%LOCALAPPDATA%\Lively Wallpaper\Library), a da Microsoft Store
/// (%LOCALAPPDATA%\Packages\12030rocksdanister.LivelyWallpaper_*\LocalCache\Local\Lively Wallpaper\Library) e a que o
/// usuário escolheu no Lively ("WallpaperDir" do Settings.json de cada uma). Só leitura: nada do Lively é mexido.
pub fn pastas_lively() -> Vec<String> {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    if local.is_empty() {
        return Vec::new();
    }
    // as pastas "Lively Wallpaper" (dados do Lively): a do instalador e a de cada pacote da Loja
    let mut bases = vec![format!("{local}\\Lively Wallpaper")];
    if let Ok(rd) = std::fs::read_dir(format!("{local}\\Packages")) {
        for e in rd.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if n.starts_with("12030rocksdanister.livelywallpaper_") {
                bases.push(format!("{}\\LocalCache\\Local\\Lively Wallpaper", e.path().to_string_lossy()));
            }
        }
    }
    let mut libs: Vec<String> = Vec::new();
    for b in &bases {
        libs.push(format!("{b}\\Library"));
        if let Ok(t) = std::fs::read_to_string(format!("{b}\\Settings.json")) {
            if let Some(d) = json_texto(&t, "WallpaperDir").filter(|d| !d.is_empty()) {
                libs.push(d);
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for l in libs {
        let p = format!("{}\\wallpapers", l.trim_end_matches(['\\', '/']));
        if std::path::Path::new(&p).is_dir() && !out.iter().any(|o| o.eq_ignore_ascii_case(&p)) {
            out.push(p);
        }
    }
    out
}
/// o texto de uma chave de um JSON simples ("chave": "valor"), sem o crate de JSON (o comum não depende dele)
fn json_texto(t: &str, chave: &str) -> Option<String> {
    let i = t.find(&format!("\"{chave}\""))? + chave.len() + 2;
    let resto = t[i..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let mut s = String::new();
    let mut esc = false;
    for c in resto.chars() {
        if esc {
            s.push(match c {
                'n' => '\n',
                't' => '\t',
                _ => c,
            });
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            return Some(s);
        } else {
            s.push(c);
        }
    }
    None
}
#[test]
fn json_texto_le_a_pasta_do_lively() {
    let t = "{\r\n  \"SavedURL\": \"https://x\",\r\n  \"WallpaperDir\": \"D:\\\\Lively\\\\Library\",\r\n  \"X\": 1\r\n}";
    assert_eq!(json_texto(t, "WallpaperDir").as_deref(), Some("D:\\Lively\\Library"));
    assert_eq!(json_texto(t, "Nada"), None);
}

/// Cor de destaque por nome ("azul", "roxo", ...). No Golden Gate usa os valores Claro/Escuro do macOS 27.
pub fn accent_rgb(name: &str, dark: bool, golden: bool) -> Option<u32> {
    if !golden {
        return match name {
            "azul" => Some(0x007AFF),
            "roxo" => Some(0x953D96),
            "rosa" => Some(0xF74F9E),
            "vermelho" => Some(0xE0383E),
            "laranja" => Some(0xF7821B),
            "amarelo" => Some(0xFCB827),
            "verde" => Some(0x62BA46),
            "grafite" => Some(0x8C8C8C),
            "lavanda" => Some(0x98A8D9),
            _ => None,
        };
    }
    match name {
        "azul" => Some(0x007AFF),
        "roxo" => Some(if dark { 0xA550A7 } else { 0x953D96 }),
        "rosa" => Some(0xF74F9E),
        "vermelho" => Some(if dark { 0xFF5257 } else { 0xE0383E }),
        "laranja" => Some(0xF7821B),
        "amarelo" => Some(if dark { 0xFFC600 } else { 0xFFC726 }),
        "verde" => Some(0x62BA46),
        "grafite" => Some(if dark { 0x8C8C8C } else { 0x989898 }),
        "lavanda" => Some(0x98A8D9),
        _ => None,
    }
}

/// Converte cores de sistema (Sequoia) para os equivalentes Claro/Escuro do macOS 27 (Golden Gate).
pub fn system_color_27(color: u32, dark: bool) -> u32 {
    match color {
        0x0A84FF => if dark { 0x0091FF } else { 0x0088FF },
        0x34C759 => if dark { 0x30D158 } else { 0x34C759 },
        0x8E8E93 => if dark { 0x98989D } else { 0x8E8E93 },
        0xFF3B30 => if dark { 0xFF4245 } else { 0xFF383C },
        0xFF2D55 => if dark { 0xFF375F } else { 0xFF2D55 },
        0x5856D6 => if dark { 0x6D7CFF } else { 0x6155F5 },
        0xAF52DE => if dark { 0xDB34F2 } else { 0xCB30E0 },
        0x32ADE6 => if dark { 0x3CD3FE } else { 0x00C0E8 },
        0xFF9500 => if dark { 0xFF9230 } else { 0xFF8D28 },
        0x30B0C7 => if dark { 0x00D2E0 } else { 0x00C3D0 },
        other => other,
    }
}

/// Extensões de texto/código suportadas pelo Quick Look (compartilhada entre Finder e Shell/Golden Gate).
pub const QUICKLOOK_TEXT_EXTS: [&str; 38] = [
    "txt", "md", "log", "json", "xml", "csv", "ini", "cfg", "yaml", "yml",
    "cpp", "c", "h", "hpp", "cs", "py", "js", "ts", "tsx", "jsx",
    "html", "htm", "css", "cmd", "bat", "ps1", "sh", "toml", "rs", "go",
    "java", "kt", "lua", "sql", "gitignore", "reg", "srt", "inc",
];

/// Verifica se a extensão (com ou sem ponto inicial, sem diferenciar maiúsculas) é texto suportado no Quick Look.
pub fn is_quicklook_text_ext(ext: &str) -> bool {
    let e = ext.trim().trim_start_matches('.');
    QUICKLOOK_TEXT_EXTS.iter().any(|&k| k.eq_ignore_ascii_case(e))
}

#[cfg(test)]
mod golden_tokens_tests {
    use super::*;

    #[test]
    fn accent_rgb_preserves_legacy_when_not_golden_and_shifts_in_golden_dark() {
        assert_eq!(accent_rgb("amarelo", false, false), Some(0xFCB827));
        assert_eq!(accent_rgb("amarelo", true, false), Some(0xFCB827));
        assert_eq!(accent_rgb("vermelho", true, false), Some(0xE0383E));
        assert_eq!(accent_rgb("multicor", false, false), None);

        assert_eq!(accent_rgb("roxo", false, true), Some(0x953D96));
        assert_eq!(accent_rgb("roxo", true, true), Some(0xA550A7));
        assert_eq!(accent_rgb("vermelho", false, true), Some(0xE0383E));
        assert_eq!(accent_rgb("vermelho", true, true), Some(0xFF5257));
        assert_eq!(accent_rgb("amarelo", false, true), Some(0xFFC726));
        assert_eq!(accent_rgb("amarelo", true, true), Some(0xFFC600));
        assert_eq!(accent_rgb("grafite", false, true), Some(0x989898));
        assert_eq!(accent_rgb("grafite", true, true), Some(0x8C8C8C));
        assert_eq!(accent_rgb("multicor", true, true), None);
    }

    #[test]
    fn system_color_27_maps_all_system_palette_entries_and_keeps_unknown() {
        let cases = [
            (0x0A84FF, 0x0088FF, 0x0091FF),
            (0x34C759, 0x34C759, 0x30D158),
            (0x8E8E93, 0x8E8E93, 0x98989D),
            (0xFF3B30, 0xFF383C, 0xFF4245),
            (0xFF2D55, 0xFF2D55, 0xFF375F),
            (0x5856D6, 0x6155F5, 0x6D7CFF),
            (0xAF52DE, 0xCB30E0, 0xDB34F2),
            (0x32ADE6, 0x00C0E8, 0x3CD3FE),
            (0xFF9500, 0xFF8D28, 0xFF9230),
            (0x30B0C7, 0x00C3D0, 0x00D2E0),
        ];
        for (src, light, dark) in cases {
            assert_eq!(system_color_27(src, false), light);
            assert_eq!(system_color_27(src, true), dark);
        }
        assert_eq!(system_color_27(0x123456, false), 0x123456);
        assert_eq!(system_color_27(0x123456, true), 0x123456);
    }

    #[test]
    fn quicklook_text_ext_matches_shared_extensions() {
        for ext in ["txt", ".RS", "tsx", ".inc", "gitignore", ".srt", "sql"] {
            assert!(is_quicklook_text_ext(ext), "expected {ext} to be supported");
        }
        assert!(!is_quicklook_text_ext("png"));
        assert!(!is_quicklook_text_ext(".exe"));
    }
}
