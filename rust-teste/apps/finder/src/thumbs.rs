//! thumbs.cpp: miniaturas e ícones em threads de fundo. Os pedidos mais recentes saem primeiro (o que acabou de
//! aparecer na tela tem prioridade).
mod cache;
mod gpu;

use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Condvar, Mutex};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use comum::{pc, wz};
pub use gpu::GpuCache;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Image,
    /// Ícone associado, não é uma prévia do conteúdo.
    Associated,
    /// documento sem miniatura
    Document,
    /// atalho para pasta
    Folder,
}
pub struct Resultado {
    pub gen: u32,
    pub key: String,
    pub w: u32,
    pub h: u32,
    /// BGRA pré-multiplicado, de cima para baixo (Image e Associated)
    pub bgra: Vec<u8>,
    pub kind: Kind,
}
pub struct Request {
    pub gen: u32,
    pub path: String,
    pub key: String,
    pub px: i32,
    pub priority: bool,
    pub cached: bool,
}

#[derive(Default)]
struct Queue {
    target: Option<(isize, u32)>,
    pending: Vec<Request>,
    wanted: HashSet<String>,
    running: HashSet<String>,
}

impl Queue {
    fn set_viewport(&mut self, gen: u32, mut requests: Vec<Request>) {
        self.pending.retain(|request| !request.cached);
        let first = self.pending.len();
        self.wanted.clear();
        requests.sort_by_key(|request| !request.priority);
        for request in requests {
            if request.gen == gen && self.wanted.insert(request.key.clone()) && !self.running.contains(&request.key) {
                self.pending.push(request);
            }
        }
        // Os trabalhadores retiram do fim. Pré-visualizações grandes e os primeiros ícones saem primeiro.
        self.pending[first..].reverse();
    }
}

static Q: std::sync::LazyLock<Mutex<Queue>> = std::sync::LazyLock::new(|| Mutex::new(Queue::default()));
static CV: Condvar = Condvar::new();
static GEN: AtomicU32 = AtomicU32::new(0);

pub fn ext(path: &str) -> String {
    let name = path.rsplit('\\').next().unwrap_or(path);
    match name.rfind('.') {
        Some(i) => name[i + 1..].to_lowercase(),
        None => String::new(),
    }
}

fn is_application(extension: &str) -> bool {
    ["exe", "msi", "lnk", "url", "appref-ms", "scr", "com"].contains(&extension)
}
/// o destino de um atalho .lnk (vazio se não der)
pub fn link_target(lnk: &str) -> String {
    unsafe {
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return String::new() };
        let Ok(pf) = sl.cast::<IPersistFile>() else { return String::new() };
        let l = wz(lnk);
        if pf.Load(pc(&l), STGM_READ).is_err() {
            return String::new();
        }
        let mut t = [0u16; 260];
        if sl.GetPath(&mut t, std::ptr::null_mut(), 0).is_err() {
            return String::new();
        }
        comum::from_w(&t)
    }
}
fn link_to_folder(lnk: &str) -> bool {
    let t = link_target(lnk);
    !t.is_empty() && std::path::Path::new(&t).is_dir()
}
/// Programas mostram o próprio ícone (como os apps no Mac); o resto só usa miniatura de verdade (foto, vídeo...).
/// Sem miniatura, quem desenha é o app: folha branca no estilo do Mac.
pub fn render(gen: u32, path: &str, key: &str, px: i32) -> Option<Resultado> {
    let e = ext(path);
    // Quick Look ("|Q"): a foto lida do próprio arquivo pelo WIC. A miniatura do Windows, mesmo pedida grande, pode vir
    // do cache em tamanho menor e ficava borrada ampliada no painel
    if key.ends_with("|Q") {
        if let Some((w_, h_, bgra)) = unsafe { foto_inteira(path, px as u32) } {
            return Some(Resultado { gen, key: key.into(), w: w_, h: h_, bgra, kind: Kind::Image });
        }
    }
    if e == "lnk" && link_to_folder(path) {
        return Some(Resultado { gen, key: key.into(), w: 0, h: 0, bgra: Vec::new(), kind: Kind::Folder });
    }
    let app = is_application(&e);
    // Aparelho portátil (MTP) e outros itens só do Shell: o caminho começa por "::" e não tem extensão de ficheiro.
    // A associação (".{e}") não devolve tipo nenhum para um telefone e o ícone saía como folha branca; aqui o
    // próprio item do Shell dá o ícone dele (o do aparelho), sem passar pela associação
    let do_shell = path.starts_with("::{");
    unsafe {
        let p = wz(path);
        let f = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(pc(&p), None).ok();
        let large = key.ends_with("|Q") || key.ends_with("|G");
        let size = SIZE { cx: px, cy: px };
        let preview = || {
            if app || key.ends_with("|I") { return None; }
            f.as_ref()?.GetImage(size, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY).ok().filter(|h| !h.is_invalid())
                .map(|h| (h, Kind::Image))
        };
        let icon = || {
            if large && !app { return None; }
            let flags = SIIGBF_RESIZETOFIT | SIIGBF_ICONONLY;
            if do_shell {
                return f.as_ref()?.GetImage(size, flags).ok().filter(|h| !h.is_invalid()).map(|h| (h, Kind::Associated));
            }
            if !app {
                let assoc = comum::abrircom::consultar(&format!(".{e}"));
                if let Some(target) = assoc.icone {
                    if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(pc(&wz(&target)), None) {
                        if let Ok(h) = item.GetImage(size, flags) {
                            if !h.is_invalid() { return Some((h, Kind::Associated)); }
                        }
                    }
                }
                if assoc.nome.is_empty() { return None; }
            }
            f.as_ref()?.GetImage(size, flags).ok().filter(|h| !h.is_invalid())
                .map(|h| (h, if app { Kind::Image } else { Kind::Associated }))
        };
        // PDF sem miniatura do Windows (sem Adobe/PowerToys instalado): a capa pelo Windows.Data.Pdf, como o Quick Look
        if e == "pdf" && !key.ends_with("|I") {
            if let Some(r) = preview() {
                return Some(bitmap_para_resultado(gen, key, r.0, r.1));
            }
            if let Some((w_, h_, bgra)) = pdf_capa(path, px.max(16) as u32) {
                return Some(Resultado { gen, key: key.into(), w: w_, h: h_, bgra, kind: Kind::Image });
            }
        }
        let result = if comum::abrircom::icone_primeiro(&e) { icon().or_else(preview) } else { preview().or_else(icon) };
        let Some((hb, kind)) = result else {
            return Some(Resultado { gen, key: key.into(), w: 0, h: 0, bgra: Vec::new(), kind: Kind::Document });
        };
        Some(bitmap_para_resultado(gen, key, hb, kind))
    }
}
/// o HBITMAP da miniatura do Windows em BGRA (e libera o HBITMAP)
unsafe fn bitmap_para_resultado(gen: u32, key: &str, hb: HBITMAP, kind: Kind) -> Resultado {
    let mut bm = BITMAP::default();
    GetObjectW(hb, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
    let (w_, h_) = (bm.bmWidth as u32, bm.bmHeight.unsigned_abs());
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_ as i32, biHeight: -(h_ as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut px_ = vec![0u8; (w_ * h_ * 4) as usize];
    let dc = GetDC(None);
    GetDIBits(dc, hb, 0, h_, Some(px_.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
    ReleaseDC(None, dc);
    let _ = DeleteObject(hb);
    // miniaturas de foto às vezes vêm com alfa zerado: nesse caso a imagem é opaca
    if !px_.iter().skip(3).step_by(4).any(|&a| a != 0) {
        px_.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    }
    Resultado { gen, key: key.into(), w: w_, h: h_, bgra: px_, kind }
}
/// a capa (1ª página) do PDF pelo Windows.Data.Pdf, com o lado maior em `max` px e fundo branco. O WinRT espera com
/// .get(): roda numa thread MTA própria, como o load_pdf do Quick Look
fn pdf_capa(path: &str, max: u32) -> Option<(u32, u32, Vec<u8>)> {
    use comum::windows::Data::Pdf::*;
    use comum::windows::Storage::Streams::InMemoryRandomAccessStream;
    use comum::windows::Storage::StorageFile;
    use comum::windows::UI::Color;
    use comum::windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;
    let p = path.to_string();
    std::thread::spawn(move || -> Option<(u32, u32, Vec<u8>)> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let r = (|| -> Result<Option<(u32, u32, Vec<u8>)>> {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(&p))?.get()?;
            let doc = PdfDocument::LoadFromFileAsync(&file)?.get()?;
            if doc.PageCount()? == 0 {
                return Ok(None);
            }
            let page = doc.GetPage(0)?;
            let sz = page.Size()?;
            let ms = InMemoryRandomAccessStream::new()?;
            let opt = PdfPageRenderOptions::new()?;
            if sz.Width >= sz.Height {
                opt.SetDestinationWidth(max)?;
            } else {
                opt.SetDestinationHeight(max)?;
            }
            opt.SetBackgroundColor(Color { A: 255, R: 255, G: 255, B: 255 })?;
            page.RenderWithOptionsToStreamAsync(&ms, &opt)?.get()?;
            ms.Seek(0)?;
            unsafe {
                let st: IStream = CreateStreamOverRandomAccessStream(&ms.cast::<IUnknown>()?)?;
                let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
                let dec = f.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
                let fr = dec.GetFrame(0)?;
                let cv = f.CreateFormatConverter()?;
                cv.Initialize(&fr, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
                let (mut w, mut h) = (0u32, 0u32);
                cv.GetSize(&mut w, &mut h)?;
                let mut px = vec![0u8; (w * h * 4) as usize];
                cv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
                Ok(Some((w, h, px)))
            }
        })();
        unsafe { CoUninitialize() };
        r.ok().flatten()
    })
    .join()
    .ok()
    .flatten()
}
/// a foto inteira, decodificada pelo WIC, girada conforme o EXIF e reduzida (Fant) para caber em `max` px
unsafe fn foto_inteira(path: &str, max: u32) -> Option<(u32, u32, Vec<u8>)> {
    let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let p = wz(path);
    let dec = f.CreateDecoderFromFilename(pc(&p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
    let fr = dec.GetFrame(0).ok()?;
    let mut src: IWICBitmapSource = fr.cast().ok()?;
    // orientação do EXIF (fotos de celular): 3 = 180, 6 = 90 horário, 8 = 270
    let mut ori = 1u16;
    if let Ok(q) = fr.GetMetadataQueryReader() {
        for nome in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"] {
            let n = wz(nome);
            let mut v = PROPVARIANT::default();
            if q.GetMetadataByName(pc(&n), &mut v).is_ok() {
                if let Ok(x) = u16::try_from(&v) {
                    ori = x;
                    break;
                }
            }
        }
    }
    let rot = match ori {
        3 => Some(WICBitmapTransformRotate180),
        6 => Some(WICBitmapTransformRotate90),
        8 => Some(WICBitmapTransformRotate270),
        _ => None,
    };
    let (mut w_, mut h_) = (0u32, 0u32);
    src.GetSize(&mut w_, &mut h_).ok()?;
    if w_ == 0 || h_ == 0 {
        return None;
    }
    let k = (max as f32 / w_.max(h_) as f32).min(1.0);
    if k < 1.0 {
        let sc = f.CreateBitmapScaler().ok()?;
        let (nw, nh) = (((w_ as f32 * k).round() as u32).max(1), ((h_ as f32 * k).round() as u32).max(1));
        sc.Initialize(&src, nw, nh, WICBitmapInterpolationModeFant).ok()?;
        src = sc.cast().ok()?;
    }
    if let Some(t) = rot {
        let fl = f.CreateBitmapFlipRotator().ok()?;
        fl.Initialize(&src, t).ok()?;
        src = fl.cast().ok()?;
    }
    let cv = f.CreateFormatConverter().ok()?;
    cv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
    cv.GetSize(&mut w_, &mut h_).ok()?;
    let mut px = vec![0u8; (w_ * h_ * 4) as usize];
    cv.CopyPixels(std::ptr::null(), w_ * 4, &mut px).ok()?;
    Some((w_, h_, px))
}

fn embedded_jpeg(r: &Request) -> Option<Resultado> {
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let path = wz(&r.path);
        let decoder = factory.CreateDecoderFromFilename(pc(&path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let reader = frame.GetMetadataQueryReader().ok()?;
        let mut orientation = PROPVARIANT::default();
        let tag = wz("/app1/ifd/{ushort=274}");
        // Deixa a orientação EXIF não trivial com o provedor do Shell.
        if reader.GetMetadataByName(pc(&tag), &mut orientation).is_ok() && u16::try_from(&orientation).ok() != Some(1) {
            return None;
        }
        let thumbnail = frame.GetThumbnail().ok()?;
        let (mut w, mut h) = (0, 0);
        thumbnail.GetSize(&mut w, &mut h).ok()?;
        let longest = w.max(h);
        let px = r.px as u32;
        if w == 0 || h == 0 || longest < px {
            return None;
        }
        let (mut original_w, mut original_h) = (0, 0);
        frame.GetSize(&mut original_w, &mut original_h).ok()?;
        let aspect = (f64::from(w) * f64::from(original_h)) / (f64::from(h) * f64::from(original_w));
        if !(0.95..=1.05).contains(&aspect) {
            return None;
        }
        let scaled_w = ((u64::from(w) * u64::from(px)) / u64::from(longest)).max(1) as u32;
        let scaled_h = ((u64::from(h) * u64::from(px)) / u64::from(longest)).max(1) as u32;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler.Initialize(&thumbnail, scaled_w, scaled_h, WICBitmapInterpolationModeFant).ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut bgra = vec![0; (scaled_w * scaled_h * 4) as usize];
        converter.CopyPixels(std::ptr::null(), scaled_w * 4, &mut bgra).ok()?;
        Some(Resultado { gen: r.gen, key: r.key.clone(), w: scaled_w, h: scaled_h, bgra, kind: Kind::Image })
    }
}

fn uses_disk_cache(key: &str) -> bool {
    !key.ends_with("|Q") && !key.ends_with("|I")
}

fn render_cached(r: &Request) -> Option<Resultado> {
    // Quick Look precisa da imagem inteira. Ícones associados nunca devem exibir o conteúdo.
    if !uses_disk_cache(&r.key) {
        return render(r.gen, &r.path, &r.key, r.px);
    }
    let extension = ext(&r.path);
    let Some(key) = (!is_application(&extension)).then(|| cache::Key::new(&r.path, r.px)).flatten() else {
        return render(r.gen, &r.path, &r.key, r.px);
    };
    let root = cache::root();
    if let Some(image) = root.as_deref().and_then(|root| key.read(root, r.gen, &r.key)) {
        return Some(image);
    }
    let image = match extension.as_str() {
        "jpg" | "jpeg" | "jpe" => embedded_jpeg(r),
        _ => None,
    }
    .or_else(|| render(r.gen, &r.path, &r.key, r.px))?;
    if let Some(root) = root.filter(|_| still_wanted(r)) {
        let _ = key.write(&root, &image);
    }
    Some(image)
}

fn still_wanted(r: &Request) -> bool {
    let queue = Q.lock().unwrap();
    r.gen == GEN.load(Ordering::Relaxed) && queue.wanted.contains(&r.key)
}

fn work() {
    let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
    loop {
        let r = {
            let mut q = Q.lock().unwrap();
            while q.target.is_some() && q.pending.is_empty() {
                q = CV.wait(q).unwrap();
            }
            if q.target.is_none() {
                break;
            }
            let r = q.pending.pop().unwrap();
            if r.cached {
                q.running.insert(r.key.clone());
            }
            r
        };
        if r.gen != GEN.load(Ordering::Relaxed) {
            continue;
        }
        let result = if r.cached {
            let result = render_cached(&r);
            let mut q = Q.lock().unwrap();
            if r.gen != GEN.load(Ordering::Relaxed) {
                continue;
            }
            if !q.wanted.contains(&r.key) {
                q.running.remove(&r.key);
                continue;
            }
            Some(result.unwrap_or_else(|| Resultado { gen: r.gen, key: r.key.clone(), w: 0, h: 0, bgra: Vec::new(), kind: Kind::Document }))
        } else {
            render(r.gen, &r.path, &r.key, r.px)
        };
        if let Some(res) = result {
            let mut q = Q.lock().unwrap();
            let Some((hwnd, msg)) = q.target else { break };
            if r.gen != GEN.load(Ordering::Relaxed) {
                continue;
            }
            let raw = Box::into_raw(Box::new(res));
            unsafe {
                if PostMessageW(HWND(hwnd as *mut _), msg, WPARAM(r.cached as usize), LPARAM(raw as isize)).is_err() {
                    drop(Box::from_raw(raw));
                    if r.cached {
                        q.running.remove(&r.key);
                    }
                }
            }
        }
    }
    if initialized {
        unsafe { CoUninitialize() };
    }
}

pub struct Workers(Vec<std::thread::JoinHandle<()>>);

impl Workers {
    pub fn wait(&self, ms: u32) -> bool {
        use std::os::windows::io::AsRawHandle;
        use comum::windows::Win32::System::Threading::WaitForMultipleObjects;
        let handles: Vec<_> = self.0.iter().map(|t| HANDLE(t.as_raw_handle())).collect();
        unsafe { WaitForMultipleObjects(&handles, true, ms) == WAIT_OBJECT_0 }
    }

    pub fn shutdown(self) {
        stop();
        // A shell extension may be busy inside a thumbnail request.
        // Bound the entire wait, outside WM_DESTROY and without the queue lock.
        if !self.wait(250) {
            eprintln!("Finder: thumbnail shutdown timed out");
        }
    }
}

pub fn stop() {
    let mut q = Q.lock().unwrap();
    q.target = None;
    q.pending.clear();
    q.wanted.clear();
    q.running.clear();
    CV.notify_all();
}

/// Os resultados usam wParam para identificar pedidos da área visível e lParam para Box<Resultado>.
pub fn start(notify: HWND, msg: u32) -> Workers {
    Q.lock().unwrap().target = Some((notify.0 as isize, msg));
    // 2 a 4 threads (metade dos núcleos): pastas de fotos e vídeos se enchem mais rápido
    let n = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2).clamp(2, 4);
    Workers((0..n).map(|_| std::thread::spawn(work)).collect())
}
/// descarta pedidos de pastas anteriores
pub fn set_generation(gen: u32) {
    let mut q = Q.lock().unwrap();
    GEN.store(gen, Ordering::Relaxed);
    q.pending.clear();
    q.wanted.clear();
    q.running.clear();
}
pub fn request(gen: u32, path: &str, key: &str, px: i32) {
    Q.lock().unwrap().pending.push(Request { gen, path: path.into(), key: key.into(), px, priority: false, cached: false });
    CV.notify_one();
}

pub fn set_viewport(requests: Vec<Request>) {
    let mut q = Q.lock().unwrap();
    q.set_viewport(GEN.load(Ordering::Relaxed), requests);
    CV.notify_all();
}

#[cfg(test)]
mod tests {
    use super::{uses_disk_cache, Queue, Request};

    #[test]
    fn quick_look_and_icon_only_requests_skip_cached_previews() {
        assert!(!uses_disk_cache("photo.jpg|Q"));
        assert!(!uses_disk_cache("photo.jpg|I"));
        assert!(uses_disk_cache("photo.jpg|G"));
        assert!(uses_disk_cache("photo.jpg"));
    }

    fn request(gen: u32, key: &str, priority: bool) -> Request {
        Request { gen, path: key.into(), key: key.into(), px: 128, priority, cached: true }
    }

    #[test]
    fn viewport_drops_stale_requests_and_prioritizes_previews() {
        let mut queue = Queue::default();
        queue.set_viewport(2, vec![request(2, "scrolled away", false), request(2, "running", false)]);
        queue.running.insert("running".into());
        queue.set_viewport(2, vec![
            request(2, "first", false),
            request(1, "previous folder", true),
            request(2, "running", false),
            request(2, "first", false),
            request(2, "preview", true),
            request(2, "second", false),
        ]);
        assert_eq!(queue.pending.iter().rev().map(|r| r.key.as_str()).collect::<Vec<_>>(), ["preview", "first", "second"]);
        assert!(queue.wanted.contains("running"));
        assert!(!queue.wanted.contains("scrolled away"));
        assert!(!queue.wanted.contains("previous folder"));
    }
}

pub fn finish(gen: u32, key: &str) -> bool {
    let mut q = Q.lock().unwrap();
    if gen != GEN.load(Ordering::Relaxed) {
        return false;
    }
    !q.running.remove(key) || q.wanted.contains(key)
}
