//! Papel de parede dinâmico: os formatos que o motor (papel_din.rs) entende.
//! - vídeo (.mp4 .webm .mov .mkv .wmv .m4v .avi): toca pelo Media Engine do Media Foundation (papel_din.rs)
//! - imagem animada: .gif (WIC), .webp animado e .png animado (APNG). O WIC só lê o 1º quadro do WebP e do APNG:
//!   cada quadro vira um arquivo de um quadro só, montado aqui, e o WIC lê esse (sem biblioteca nova)
//! - .heic dinâmico do macOS: os metadados XMP apple_desktop:h24 (hora do dia), :solar (posição do Sol) e :apr
//!   (claro/escuro) são um plist binário em base64 que diz qual imagem do arquivo vale agora
//! - pastas do Wallpaper Engine (project.json: "video", "web"; "scene" e "application" mostram a prévia) e do Lively
//!   (LivelyInfo.json: vídeo, GIF, imagem, página web)
//! - .html solto: página web (WebView2)
#![allow(dead_code)]

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::*;

use crate::log;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tipo {
    Video,
    Animada,
    Heic,
    Web,
    /// só uma imagem parada (a prévia de uma cena do Wallpaper Engine, uma foto)
    Imagem,
    /// um programa (.exe) que desenha o papel: "application" do Wallpaper Engine, app/Unity/Godot do Lively
    App,
}

#[derive(Clone, Debug)]
pub struct Fonte {
    pub tipo: Tipo,
    /// o arquivo (ou o endereço, na web) que toca
    pub arquivo: String,
    pub titulo: String,
    /// a prévia que o projeto traz (Wallpaper Engine / Lively), para o quadro parado
    pub previa: String,
    /// argumentos do programa (só no App)
    pub args: String,
}

const VIDEO: [&str; 8] = ["mp4", "m4v", "webm", "mov", "mkv", "wmv", "avi", "mpg"];
const IMAGEM: [&str; 8] = ["jpg", "jpeg", "png", "bmp", "webp", "jxr", "tif", "tiff"];

fn ext(p: &str) -> String {
    std::path::Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}
fn nome(p: &str) -> String {
    std::path::Path::new(p).file_stem().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
}
fn junta(pasta: &str, f: &str) -> String {
    if f.contains(":\\") || f.contains(":/") || f.starts_with("\\\\") {
        return f.to_string();
    }
    format!("{}\\{}", pasta.trim_end_matches(['\\', '/']), f.replace('/', "\\"))
}
fn ler_json(p: &str) -> Option<serde_json::Value> {
    let t = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()
}
/// file:///C:/pasta/index.html
pub fn url_de_arquivo(p: &str) -> String {
    let mut s = String::from("file:///");
    for c in p.replace('\\', "/").chars() {
        match c {
            ' ' => s.push_str("%20"),
            '#' => s.push_str("%23"),
            '%' => s.push_str("%25"),
            _ => s.push(c),
        }
    }
    s
}

/// o que o caminho escolhido no Ajustes é (arquivo ou pasta)
pub fn resolver(caminho: &str) -> std::result::Result<Fonte, String> {
    let caminho = caminho.trim().trim_matches('"');
    if caminho.is_empty() {
        return Err("vazio".into());
    }
    if caminho.starts_with("http://") || caminho.starts_with("https://") {
        return Ok(Fonte { tipo: Tipo::Web, arquivo: caminho.into(), titulo: caminho.into(), previa: String::new(), args: String::new() });
    }
    let p = std::path::Path::new(caminho);
    // escolheu o project.json / LivelyInfo.json: vale a pasta dele
    let fname = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    if fname == "project.json" || fname == "livelyinfo.json" {
        if let Some(d) = p.parent() {
            return resolver(&d.to_string_lossy());
        }
    }
    if p.is_dir() {
        let pasta = caminho.trim_end_matches(['\\', '/']).to_string();
        let pj = format!("{pasta}\\project.json");
        if let Some(v) = ler_json(&pj) {
            return projeto_wallpaper_engine(&pasta, &v);
        }
        let lv = format!("{pasta}\\LivelyInfo.json");
        if let Some(v) = ler_json(&lv) {
            return projeto_lively(&pasta, &v);
        }
        // pasta sem projeto: o primeiro vídeo ou GIF dela
        let mut achados: Vec<String> = std::fs::read_dir(&pasta).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        achados.sort();
        if let Some(f) = achados.iter().find(|f| VIDEO.contains(&ext(f).as_str()) || ext(f) == "gif") {
            return resolver(f);
        }
        return Err(format!("pasta sem project.json, LivelyInfo.json, vídeo ou GIF: {pasta}"));
    }
    if !p.exists() {
        return Err(format!("não existe: {caminho}"));
    }
    let e = ext(caminho);
    let titulo = nome(caminho);
    let tipo = if VIDEO.contains(&e.as_str()) {
        Tipo::Video
    } else if e == "gif" {
        Tipo::Animada
    } else if e == "heic" || e == "heif" {
        Tipo::Heic
    } else if e == "html" || e == "htm" {
        return Ok(Fonte { tipo: Tipo::Web, arquivo: url_de_arquivo(caminho), titulo, previa: String::new(), args: String::new() });
    } else if e == "png" || e == "apng" || e == "webp" {
        if animada(caminho) { Tipo::Animada } else { Tipo::Imagem }
    } else if IMAGEM.contains(&e.as_str()) {
        Tipo::Imagem
    } else {
        return Err(format!("formato não suportado: .{e}"));
    };
    Ok(Fonte { tipo, arquivo: caminho.into(), titulo, previa: String::new(), args: String::new() })
}

/// a prévia como fonte: GIF anima, o resto fica parado
fn so_previa(pasta: &str, previa: &str, titulo: String, porque: &str) -> std::result::Result<Fonte, String> {
    if previa.is_empty() || !std::path::Path::new(previa).exists() {
        return Err(format!("{porque} e o projeto não tem prévia: {pasta}"));
    }
    log!("papel dinâmico: {porque}; fica a prévia do projeto ({previa})");
    let tipo = if ext(previa) == "gif" || ((ext(previa) == "webp" || ext(previa) == "png") && animada(previa)) { Tipo::Animada } else { Tipo::Imagem };
    Ok(Fonte { tipo, arquivo: previa.into(), titulo, previa: previa.into(), args: String::new() })
}

/// project.json do Wallpaper Engine (pasta steamapps\workshop\content\431960\<id> ou um projeto exportado)
fn projeto_wallpaper_engine(pasta: &str, v: &serde_json::Value) -> std::result::Result<Fonte, String> {
    let tipo = v["type"].as_str().unwrap_or("").to_lowercase();
    let file = v["file"].as_str().unwrap_or("");
    let previa = v["preview"].as_str().map(|f| junta(pasta, f)).unwrap_or_default();
    let titulo = v["title"].as_str().map(|s| s.to_string()).unwrap_or_else(|| nome(pasta));
    let arq = junta(pasta, file);
    match tipo.as_str() {
        "video" if !file.is_empty() && std::path::Path::new(&arq).exists() => Ok(Fonte { tipo: Tipo::Video, arquivo: arq, titulo, previa, args: String::new() }),
        "web" if !file.is_empty() && std::path::Path::new(&arq).exists() => Ok(Fonte { tipo: Tipo::Web, arquivo: url_de_arquivo(&arq), titulo, previa, args: String::new() }),
        "scene" => so_previa(pasta, &previa, titulo, "cenas do Wallpaper Engine (scene.pkg) ainda não são suportadas"),
        "application" if !file.is_empty() && std::path::Path::new(&arq).exists() && ext(&arq) == "exe" => Ok(Fonte { tipo: Tipo::App, arquivo: arq, titulo, previa, args: String::new() }),
        _ => so_previa(pasta, &previa, titulo, &format!("tipo \"{tipo}\" do Wallpaper Engine não suportado")),
    }
}

/// LivelyInfo.json do Lively Wallpaper (Type: 0 app, 1 web, 2 webaudio, 3 url, 4 bizhawk, 5 unity, 6 godot, 7 video,
/// 8 gif, 9 unityaudio, 10 videostream, 11 picture)
fn projeto_lively(pasta: &str, v: &serde_json::Value) -> std::result::Result<Fonte, String> {
    let campo = |k: &str| v[k].as_str().or_else(|| v[k.to_lowercase()].as_str()).unwrap_or("").to_string();
    let tipo = v["Type"].as_i64().or_else(|| v["type"].as_i64()).unwrap_or(-1);
    let file = campo("FileName");
    let titulo = Some(campo("Title")).filter(|t| !t.is_empty()).unwrap_or_else(|| nome(pasta));
    let previa = lively_previa(pasta, &campo("Preview"), &campo("Thumbnail"));
    let arq = if file.starts_with("http") { file.clone() } else { lively_arquivo(pasta, &file) };
    let existe = !file.is_empty() && std::path::Path::new(&arq).exists();
    match tipo {
        7 | 10 if existe => Ok(Fonte { tipo: Tipo::Video, arquivo: arq, titulo, previa, args: String::new() }),
        8 if existe => Ok(Fonte { tipo: Tipo::Animada, arquivo: arq, titulo, previa, args: String::new() }),
        11 if existe => Ok(Fonte { tipo: if animada(&arq) || ext(&arq) == "gif" { Tipo::Animada } else { Tipo::Imagem }, arquivo: arq, titulo, previa, args: String::new() }),
        1 | 2 if existe => Ok(Fonte { tipo: Tipo::Web, arquivo: url_de_arquivo(&arq), titulo, previa, args: String::new() }),
        0 | 5 | 6 | 9 if existe && ext(&arq) == "exe" => Ok(Fonte { tipo: Tipo::App, arquivo: arq, titulo, previa, args: campo("Arguments") }),
        3 if file.starts_with("http") => Ok(Fonte { tipo: Tipo::Web, arquivo: file, titulo, previa, args: String::new() }),
        _ => so_previa(pasta, &previa, titulo, &format!("tipo {tipo} do Lively não suportado")),
    }
}

/// um arquivo citado no LivelyInfo.json: relativo à pasta do papel ou um caminho inteiro. Caminho inteiro que não existe
/// mais (a biblioteca do Lively mudou de lugar, a versão da Loja) vale o mesmo nome dentro da pasta do papel
pub fn lively_arquivo(pasta: &str, f: &str) -> String {
    let a = junta(pasta, f);
    if f.is_empty() || std::path::Path::new(&a).exists() {
        return a;
    }
    match std::path::Path::new(&f.replace('/', "\\")).file_name() {
        Some(n) => {
            let b = format!("{}\\{}", pasta.trim_end_matches(['\\', '/']), n.to_string_lossy());
            if std::path::Path::new(&b).exists() { b } else { a }
        }
        None => a,
    }
}
/// a miniatura de um papel do Lively: a do LivelyInfo.json (Thumbnail, senão Preview) ou a que o Lively grava na pasta
/// (lively_t.jpg, a miniatura; lively_p.gif/.mp4 é a prévia animada)
pub fn lively_previa(pasta: &str, preview: &str, thumb: &str) -> String {
    for f in [thumb, preview] {
        let a = lively_arquivo(pasta, f);
        if !f.is_empty() && std::path::Path::new(&a).exists() && IMAGEM.iter().chain(["gif"].iter()).any(|e| *e == ext(&a)) {
            return a;
        }
    }
    for n in ["lively_t.jpg", "lively_t.png", "thumbnail.jpg", "thumbnail.png", "lively_p.gif", "preview.gif", "preview.jpg", "preview.png"] {
        let a = format!("{}\\{n}", pasta.trim_end_matches(['\\', '/']));
        if std::path::Path::new(&a).exists() {
            return a;
        }
    }
    String::new()
}
/// o papel do Lively toca aqui? (vídeo, GIF, página web, endereço e programa; o BizHawk e o vídeo da internet não)
pub fn lively_toca(pasta: &str) -> bool {
    // a prévia no lugar do papel (tipo não suportado) e a foto parada não contam
    resolver(pasta).is_ok_and(|f| f.tipo != Tipo::Imagem && !f.previa.eq_ignore_ascii_case(&f.arquivo))
}

/// a lista para o Ajustes: projetos do Wallpaper Engine (Workshop) e do Lively achados no PC (pasta, título, prévia)
/// as pastas da Steam (a instalação, pelo Registro, e as outras bibliotecas do libraryfolders.vdf)
pub fn bibliotecas_steam() -> Vec<String> {
    let mut steams = vec!["C:\\Program Files (x86)\\Steam".to_string(), "C:\\Program Files\\Steam".to_string()];
    unsafe {
        use comum::windows::Win32::System::Registry::*;
        let mut buf = [0u16; 512];
        let mut n = (buf.len() * 2) as u32;
        if RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut n)).is_ok() {
            let p = from_w(&buf).replace('/', "\\");
            if !p.is_empty() && !steams.iter().any(|s| s.eq_ignore_ascii_case(&p)) {
                steams.insert(0, p);
            }
        }
    }
    for raiz in steams.clone() {
        if let Ok(t) = std::fs::read_to_string(format!("{raiz}\\steamapps\\libraryfolders.vdf")) {
            for l in t.lines() {
                if let Some(r) = l.trim().strip_prefix("\"path\"") {
                    let p = r.trim().trim_matches('"').replace("\\\\", "\\");
                    if !p.is_empty() && !steams.iter().any(|s| s.eq_ignore_ascii_case(&p)) {
                        steams.push(p);
                    }
                }
            }
        }
    }
    steams
}
pub fn projetos_instalados() -> Vec<(String, String, String)> {
    let mut pastas: Vec<String> = Vec::new();
    let steams = bibliotecas_steam();
    for s in &steams {
        let ws = format!("{s}\\steamapps\\workshop\\content\\431960");
        if let Ok(rd) = std::fs::read_dir(&ws) {
            pastas.extend(rd.filter_map(|e| e.ok()).map(|e| e.path().to_string_lossy().into_owned()));
        }
        // os projetos que vêm com o próprio Wallpaper Engine
        let prop = format!("{s}\\steamapps\\common\\wallpaper_engine\\projects\\myprojects");
        if let Ok(rd) = std::fs::read_dir(&prop) {
            pastas.extend(rd.filter_map(|e| e.ok()).map(|e| e.path().to_string_lossy().into_owned()));
        }
    }
    for lv in comum::pastas_lively() {
        if let Ok(rd) = std::fs::read_dir(&lv) {
            pastas.extend(rd.filter_map(|e| e.ok()).map(|e| e.path().to_string_lossy().into_owned()));
        }
    }
    let mut out = Vec::new();
    for p in pastas {
        if out.len() >= 200 {
            break;
        }
        let (titulo, previa) = if let Some(v) = ler_json(&format!("{p}\\project.json")) {
            (v["title"].as_str().unwrap_or("").to_string(), v["preview"].as_str().map(|f| junta(&p, f)).unwrap_or_default())
        } else if let Some(v) = ler_json(&format!("{p}\\LivelyInfo.json")) {
            if !lively_toca(&p) {
                continue;
            }
            let c = |k: &str| v[k].as_str().unwrap_or("").to_string();
            (c("Title"), lively_previa(&p, &c("Preview"), &c("Thumbnail")))
        } else {
            continue;
        };
        out.push((p.clone(), if titulo.is_empty() { nome(&p) } else { titulo }, previa));
    }
    out
}

// ------------------------------------------------------------------ WIC
pub fn wic() -> Option<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok() }
}
/// o quadro em PBGRA (largura, altura, pixels)
unsafe fn ler_fonte(wic: &IWICImagingFactory, src: &IWICBitmapSource) -> Option<(u32, u32, Vec<u32>)> {
    let cv = wic.CreateFormatConverter().ok()?;
    cv.Initialize(src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
    let (mut w, mut h) = (0, 0);
    cv.GetSize(&mut w, &mut h).ok()?;
    if w == 0 || h == 0 || w as u64 * h as u64 > 16384 * 16384 {
        return None;
    }
    let mut px = vec![0u32; (w * h) as usize];
    let bytes = std::slice::from_raw_parts_mut(px.as_mut_ptr() as *mut u8, px.len() * 4);
    cv.CopyPixels(std::ptr::null(), w * 4, bytes).ok()?;
    Some((w, h, px))
}
unsafe fn decodificar_bytes(wic: &IWICImagingFactory, b: &[u8]) -> Option<(u32, u32, Vec<u32>)> {
    let st = wic.CreateStream().ok()?;
    st.InitializeFromMemory(b).ok()?;
    let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
    let fr = dec.GetFrame(0).ok()?;
    ler_fonte(wic, &fr.cast().ok()?)
}
fn meta_u32(q: &IWICMetadataQueryReader, k: &str) -> Option<u32> {
    let kw = wz(k);
    let mut v = PROPVARIANT::default();
    unsafe { q.GetMetadataByName(pc(&kw), &mut v).ok()? };
    u32::try_from(&v).ok().or_else(|| u16::try_from(&v).ok().map(|x| x as u32)).or_else(|| {
        let r = v.as_raw();
        unsafe { (r.Anonymous.Anonymous.vt == 17).then(|| r.Anonymous.Anonymous.Anonymous.bVal as u32) }
    })
}
/// grava PBGRA em PNG (o quadro parado que a mesa mostra)
pub fn salvar_png(caminho: &str, w: u32, h: u32, px: &[u32]) -> bool {
    unsafe {
        let Some(wic) = wic() else { return false };
        let r = (|| -> Result<()> {
            let tmp = format!("{caminho}.tmp");
            {
                let st = wic.CreateStream()?;
                st.InitializeFromFilename(pc(&wz(&tmp)), GENERIC_WRITE.0)?;
                let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
                enc.Initialize(&st, WICBitmapEncoderNoCache)?;
                let mut fr: Option<IWICBitmapFrameEncode> = None;
                enc.CreateNewFrame(&mut fr, std::ptr::null_mut())?;
                let fr = fr.ok_or_else(|| Error::from(E_FAIL))?;
                fr.Initialize(None)?;
                fr.SetSize(w, h)?;
                let mut f = GUID_WICPixelFormat32bppBGRA;
                fr.SetPixelFormat(&mut f)?;
                // a mesa é opaca: alfa cheio (um GIF com fundo transparente ficaria preto de qualquer jeito)
                let opaco: Vec<u32> = px.iter().map(|c| c | 0xFF00_0000).collect();
                let bytes = std::slice::from_raw_parts(opaco.as_ptr() as *const u8, opaco.len() * 4);
                fr.WritePixels(h, w * 4, bytes)?;
                fr.Commit()?;
                enc.Commit()?;
            }
            let _ = std::fs::remove_file(caminho);
            std::fs::rename(&tmp, caminho).map_err(|_| Error::from(E_FAIL))?;
            Ok(())
        })();
        if let Err(e) = &r {
            log!("papel dinâmico: não deu para gravar o quadro parado {caminho}: {e:?}");
        }
        r.is_ok()
    }
}

// ------------------------------------------------------------------ imagem animada
/// um quadro antes de montar na tela lógica
struct Quadro {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    ms: u32,
    /// 0 deixa, 1 apaga o retângulo (fundo), 2 volta ao que era antes deste quadro
    descarte: u8,
    /// mistura por cima (alfa) ou troca os pixels
    sobre: bool,
    px: Vec<u32>,
}
/// um quadro do APNG ou do WebP já como arquivo de um quadro só (o WIC lê)
struct Pedaco {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    ms: u32,
    descarte: u8,
    sobre: bool,
    arquivo: Vec<u8>,
}
enum Leitor {
    Gif(IWICBitmapDecoder),
    Pedacos(Vec<Pedaco>),
}
/// a animação montada quadro a quadro. Pequena (até ~64 MB montada): os quadros ficam guardados depois da 1ª volta e
/// nada mais é decodificado; grande: decodifica cada quadro na hora (só a tela lógica fica na memória)
pub struct Animacao {
    pub w: u32,
    pub h: u32,
    pub n: usize,
    leitor: Leitor,
    wic: IWICImagingFactory,
    tela: Vec<u32>,
    antes: Option<Vec<u32>>,
    pendente: Option<(u8, u32, u32, u32, u32)>,
    i: usize,
    guardar: bool,
    guardados: Vec<(Vec<u32>, u32)>,
    ultimo_ms: u32,
}
const ANIM_GUARDA_MAX: u64 = 64 * 1024 * 1024;

/// o arquivo tem mais de um quadro? (PNG com acTL, WebP com o bit de animação)
pub fn animada(p: &str) -> bool {
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    use std::io::Read;
    let mut cab = vec![0u8; 4096];
    let n = f.read(&mut cab).unwrap_or(0);
    let cab = &cab[..n];
    if cab.starts_with(b"\x89PNG") {
        // o acTL vem antes do primeiro IDAT
        return cab.windows(4).any(|w| w == b"acTL");
    }
    if cab.len() > 30 && &cab[0..4] == b"RIFF" && &cab[8..12] == b"WEBP" && &cab[12..16] == b"VP8X" {
        return cab[20] & 0x02 != 0;
    }
    if cab.starts_with(b"GIF8") {
        return true; // a contagem de quadros fica para o WIC
    }
    false
}

impl Animacao {
    pub fn abrir(p: &str) -> Option<Animacao> {
        let wic = wic()?;
        let dados = std::fs::read(p).ok()?;
        let (w, h, leitor) = if dados.starts_with(b"GIF8") {
            unsafe {
                let dec = wic.CreateDecoderFromFilename(pc(&wz(p)), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
                let gq = dec.GetMetadataQueryReader().ok();
                let (mut w, mut h) = (gq.as_ref().and_then(|q| meta_u32(q, "/logscrdesc/Width")).unwrap_or(0), gq.as_ref().and_then(|q| meta_u32(q, "/logscrdesc/Height")).unwrap_or(0));
                if w == 0 || h == 0 {
                    dec.GetFrame(0).ok()?.GetSize(&mut w, &mut h).ok()?;
                }
                (w, h, Leitor::Gif(dec))
            }
        } else if dados.starts_with(b"\x89PNG") {
            let (w, h, v) = apng(&dados)?;
            (w, h, Leitor::Pedacos(v))
        } else if dados.len() > 16 && &dados[0..4] == b"RIFF" && &dados[8..12] == b"WEBP" {
            let (w, h, v) = webp(&dados)?;
            (w, h, Leitor::Pedacos(v))
        } else {
            return None;
        };
        let n = match &leitor {
            Leitor::Gif(d) => unsafe { d.GetFrameCount().ok()? as usize },
            Leitor::Pedacos(v) => v.len(),
        };
        if n == 0 || w == 0 || h == 0 || w > 16384 || h > 16384 {
            return None;
        }
        let guardar = w as u64 * h as u64 * 4 * n as u64 <= ANIM_GUARDA_MAX;
        log!("papel dinâmico: animação {w}x{h}, {n} quadros ({})", if guardar { "guardados na memória depois da 1ª volta" } else { "decodificados a cada volta" });
        Some(Animacao { w, h, n, leitor, wic, tela: vec![0; (w * h) as usize], antes: None, pendente: None, i: 0, guardar, guardados: Vec::new(), ultimo_ms: 100 })
    }
    fn quadro(&self, k: usize) -> Option<Quadro> {
        unsafe {
            match &self.leitor {
                Leitor::Gif(dec) => {
                    let fr = dec.GetFrame(k as u32).ok()?;
                    let q = fr.GetMetadataQueryReader().ok();
                    let m = |key: &str| q.as_ref().and_then(|q| meta_u32(q, key)).unwrap_or(0);
                    let (fx, fy, desc, atraso) = (m("/imgdesc/Left"), m("/imgdesc/Top"), m("/grctlext/Disposal"), m("/grctlext/Delay"));
                    let (fw, fh, px) = ler_fonte(&self.wic, &fr.cast().ok()?)?;
                    // atraso em centésimos; 0 ou 1 os navegadores tratam como 100 ms
                    let ms = if atraso <= 1 { 100 } else { atraso * 10 };
                    let descarte = match desc {
                        2 => 1,
                        3 => 2,
                        _ => 0,
                    };
                    Some(Quadro { x: fx, y: fy, w: fw, h: fh, ms, descarte, sobre: true, px })
                }
                Leitor::Pedacos(v) => {
                    let pd = v.get(k)?;
                    let (fw, fh, px) = decodificar_bytes(&self.wic, &pd.arquivo)?;
                    // o tamanho que vale é o da imagem decodificada (o pixel de cada linha depende dele)
                    Some(Quadro { x: pd.x, y: pd.y, w: fw, h: fh, ms: pd.ms, descarte: pd.descarte, sobre: pd.sobre, px })
                }
            }
        }
    }
    fn limpar(&mut self, x: u32, y: u32, w: u32, h: u32) {
        let (tw, th) = (self.w, self.h);
        for yy in y..(y + h).min(th) {
            let a = (yy * tw + x.min(tw)) as usize;
            let b = (yy * tw + (x + w).min(tw)) as usize;
            self.tela[a..b].fill(0);
        }
    }
    fn montar(&mut self, q: &Quadro) {
        match self.pendente.take() {
            Some((1, x, y, w, h)) => self.limpar(x, y, w, h),
            Some((2, ..)) => {
                if let Some(a) = self.antes.take() {
                    self.tela = a;
                }
            }
            _ => {}
        }
        if q.descarte == 2 {
            self.antes = Some(self.tela.clone());
        }
        let (tw, th) = (self.w, self.h);
        for yy in 0..q.h {
            let ty = q.y + yy;
            if ty >= th {
                break;
            }
            for xx in 0..q.w {
                let tx = q.x + xx;
                if tx >= tw {
                    break;
                }
                let Some(&s) = q.px.get((yy * q.w + xx) as usize) else { continue };
                let d = &mut self.tela[(ty * tw + tx) as usize];
                if !q.sobre {
                    *d = s;
                    continue;
                }
                let sa = s >> 24;
                if sa == 255 {
                    *d = s;
                } else if sa > 0 {
                    // pré-multiplicado: d = s + d·(1 - as)
                    let k = 255 - sa;
                    let mix = |c: u32| (((*d >> c) & 0xFF) * k + 127) / 255;
                    *d = s.wrapping_add((mix(24) << 24) | (mix(16) << 16) | (mix(8) << 8) | mix(0));
                }
            }
        }
        self.pendente = Some((q.descarte, q.x, q.y, q.w, q.h));
    }
    /// o próximo quadro montado (tela lógica inteira, PBGRA) e quanto tempo ele fica na tela
    pub fn proximo(&mut self) -> Option<(&[u32], u32)> {
        if self.guardar && self.guardados.len() == self.n {
            let k = self.i % self.n;
            self.i = k + 1;
            let (px, ms) = &self.guardados[k];
            return Some((px.as_slice(), *ms));
        }
        if self.i >= self.n {
            // volta ao começo: a tela limpa
            self.i = 0;
            self.tela.fill(0);
            self.antes = None;
            self.pendente = None;
        }
        let k = self.i;
        self.i += 1;
        match self.quadro(k) {
            Some(q) => {
                self.ultimo_ms = q.ms.max(16);
                self.montar(&q);
            }
            None => log!("papel dinâmico: quadro {k} ilegível (repete o anterior)"),
        }
        if self.guardar && self.guardados.len() == k {
            self.guardados.push((self.tela.clone(), self.ultimo_ms));
        }
        Some((self.tela.as_slice(), self.ultimo_ms))
    }
    /// libera os quadros guardados (pausa longa)
    pub fn esvaziar(&mut self) {
        self.guardados = Vec::new();
        self.i = self.n;
    }
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}
fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}
fn le24(b: &[u8]) -> u32 {
    b[0] as u32 | (b[1] as u32) << 8 | (b[2] as u32) << 16
}
fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}
fn crc32(partes: &[&[u8]]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for p in partes {
        for &b in *p {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
    }
    !c
}
fn png_chunk(out: &mut Vec<u8>, tipo: &[u8], dados: &[u8]) {
    out.extend_from_slice(&(dados.len() as u32).to_be_bytes());
    out.extend_from_slice(tipo);
    out.extend_from_slice(dados);
    out.extend_from_slice(&crc32(&[tipo, dados]).to_be_bytes());
}

/// APNG: cada fcTL + os IDAT/fdAT dele viram um PNG comum (mesmo IHDR com o tamanho do quadro, PLTE/tRNS de antes)
fn apng(b: &[u8]) -> Option<(u32, u32, Vec<Pedaco>)> {
    let mut pos = 8usize;
    let mut ihdr: Vec<u8> = Vec::new();
    let mut extras: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut tem_actl = false;
    let mut viu_idat = false;
    struct Atual {
        fc: Vec<u8>,
        dados: Vec<u8>,
    }
    let mut atual: Option<Atual> = None;
    let mut fcs: Vec<Atual> = Vec::new();
    while pos + 12 <= b.len() {
        let len = be32(&b[pos..]) as usize;
        let tipo = &b[pos + 4..pos + 8];
        if pos + 12 + len > b.len() {
            break;
        }
        let d = &b[pos + 8..pos + 8 + len];
        match tipo {
            b"IHDR" => ihdr = d.to_vec(),
            b"acTL" => tem_actl = true,
            b"fcTL" if len >= 26 => {
                if let Some(a) = atual.take() {
                    fcs.push(a);
                }
                atual = Some(Atual { fc: d.to_vec(), dados: Vec::new() });
            }
            b"IDAT" => {
                viu_idat = true;
                // o IDAT só é quadro da animação se um fcTL veio antes dele
                if let Some(a) = atual.as_mut() {
                    a.dados.extend_from_slice(d);
                }
            }
            b"fdAT" if len > 4 => {
                if let Some(a) = atual.as_mut() {
                    a.dados.extend_from_slice(&d[4..]);
                }
            }
            b"IEND" => break,
            _ => {
                if !viu_idat && tipo != b"IHDR" {
                    extras.push((tipo.to_vec(), d.to_vec()));
                }
            }
        }
        pos += 12 + len;
    }
    if let Some(a) = atual.take() {
        fcs.push(a);
    }
    if !tem_actl || ihdr.len() != 13 || fcs.is_empty() {
        return None;
    }
    let (w, h) = (be32(&ihdr[0..]), be32(&ihdr[4..]));
    let mut out = Vec::new();
    for a in fcs {
        if a.dados.is_empty() {
            continue;
        }
        let fc = &a.fc;
        let (fw, fh, fx, fy) = (be32(&fc[4..]), be32(&fc[8..]), be32(&fc[12..]), be32(&fc[16..]));
        let (num, den) = (be16(&fc[20..]) as u32, be16(&fc[22..]) as u32);
        let den = if den == 0 { 100 } else { den };
        let ms = if num == 0 { 100 } else { (num * 1000 / den).max(16) };
        let mut ih = ihdr.clone();
        ih[0..4].copy_from_slice(&fw.to_be_bytes());
        ih[4..8].copy_from_slice(&fh.to_be_bytes());
        let mut arq = b"\x89PNG\r\n\x1a\n".to_vec();
        png_chunk(&mut arq, b"IHDR", &ih);
        for (t, d) in &extras {
            if t.as_slice() != b"acTL" && t.as_slice() != b"fcTL" {
                png_chunk(&mut arq, t, d);
            }
        }
        png_chunk(&mut arq, b"IDAT", &a.dados);
        png_chunk(&mut arq, b"IEND", &[]);
        out.push(Pedaco { x: fx, y: fy, w: fw, h: fh, ms, descarte: fc[24].min(2), sobre: fc[25] == 1, arquivo: arq });
    }
    // o descarte "anterior" no 1º quadro vale como "fundo" (especificação do APNG)
    if let Some(p) = out.first_mut() {
        if p.descarte == 2 {
            p.descarte = 1;
        }
    }
    (!out.is_empty()).then_some((w, h, out))
}

fn riff_chunk(out: &mut Vec<u8>, tipo: &[u8], dados: &[u8]) {
    out.extend_from_slice(tipo);
    out.extend_from_slice(&(dados.len() as u32).to_le_bytes());
    out.extend_from_slice(dados);
    if dados.len() % 2 == 1 {
        out.push(0);
    }
}
/// WebP animado: cada ANMF (ALPH + VP8, ou VP8L) vira um WebP de um quadro só
fn webp(b: &[u8]) -> Option<(u32, u32, Vec<Pedaco>)> {
    let mut pos = 12usize;
    let (mut w, mut h, mut anim) = (0u32, 0u32, false);
    let mut out = Vec::new();
    while pos + 8 <= b.len() {
        let tipo = &b[pos..pos + 4];
        let len = le32(&b[pos + 4..]) as usize;
        if pos + 8 + len > b.len() {
            break;
        }
        let d = &b[pos + 8..pos + 8 + len];
        match tipo {
            b"VP8X" if len >= 10 => {
                anim = d[0] & 0x02 != 0;
                w = le24(&d[4..]) + 1;
                h = le24(&d[7..]) + 1;
            }
            b"ANMF" if len >= 16 => {
                let (fx, fy, fw, fh, dur, fl) = (le24(&d[0..]) * 2, le24(&d[3..]) * 2, le24(&d[6..]) + 1, le24(&d[9..]) + 1, le24(&d[12..]), d[15]);
                // os pedaços de dentro do quadro: ALPH (opcional) e VP8 ou VP8L
                let mut p2 = 16usize;
                let (mut alph, mut img): (Option<&[u8]>, Option<(&[u8], &[u8])>) = (None, None);
                while p2 + 8 <= d.len() {
                    let t2 = &d[p2..p2 + 4];
                    let l2 = le32(&d[p2 + 4..]) as usize;
                    if p2 + 8 + l2 > d.len() {
                        break;
                    }
                    let dd = &d[p2 + 8..p2 + 8 + l2];
                    match t2 {
                        b"ALPH" => alph = Some(dd),
                        b"VP8 " | b"VP8L" => img = Some((t2, dd)),
                        _ => {}
                    }
                    p2 += 8 + l2 + (l2 & 1);
                }
                let Some((it, id)) = img else {
                    pos += 8 + len + (len & 1);
                    continue;
                };
                let mut corpo = b"WEBP".to_vec();
                if let (Some(a), b"VP8 ") = (alph, it) {
                    let mut x = vec![0x10u8, 0, 0, 0];
                    x.extend_from_slice(&(fw - 1).to_le_bytes()[..3]);
                    x.extend_from_slice(&(fh - 1).to_le_bytes()[..3]);
                    riff_chunk(&mut corpo, b"VP8X", &x);
                    riff_chunk(&mut corpo, b"ALPH", a);
                }
                riff_chunk(&mut corpo, it, id);
                let mut arq = b"RIFF".to_vec();
                arq.extend_from_slice(&(corpo.len() as u32).to_le_bytes());
                arq.extend_from_slice(&corpo);
                let ms = if dur <= 10 { 100 } else { dur };
                out.push(Pedaco { x: fx, y: fy, w: fw, h: fh, ms, descarte: if fl & 0x01 != 0 { 1 } else { 0 }, sobre: fl & 0x02 == 0, arquivo: arq });
            }
            _ => {}
        }
        pos += 8 + len + (len & 1);
    }
    (anim && w > 0 && h > 0 && !out.is_empty()).then_some((w, h, out))
}

// ------------------------------------------------------------------ HEIC dinâmico do macOS
#[derive(Debug, Clone)]
enum Pv {
    Int(i64),
    Real(f64),
    Str(String),
    Arr(Vec<Pv>),
    Dict(Vec<(String, Pv)>),
    Nada,
}
impl Pv {
    fn get(&self, k: &str) -> Option<&Pv> {
        match self {
            Pv::Dict(v) => v.iter().find(|(kk, _)| kk == k).map(|(_, v)| v),
            _ => None,
        }
    }
    fn num(&self) -> Option<f64> {
        match self {
            Pv::Int(i) => Some(*i as f64),
            Pv::Real(r) => Some(*r),
            _ => None,
        }
    }
    fn arr(&self) -> &[Pv] {
        match self {
            Pv::Arr(v) => v,
            _ => &[],
        }
    }
}
fn base64(t: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in t.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}
/// plist binário (bplist00): só o que os metadados do macOS usam (números, textos, listas e dicionários)
fn bplist(b: &[u8]) -> Option<Pv> {
    if !b.starts_with(b"bplist00") || b.len() < 40 {
        return None;
    }
    let t = &b[b.len() - 32..];
    let (osz, rsz) = (t[6] as usize, t[7] as usize);
    let be = |s: &[u8]| s.iter().fold(0u64, |a, &x| (a << 8) | x as u64);
    let (nobj, top, otab) = (be(&t[8..16]) as usize, be(&t[16..24]) as usize, be(&t[24..32]) as usize);
    if osz == 0 || rsz == 0 || nobj > 100_000 {
        return None;
    }
    let mut offs = Vec::with_capacity(nobj);
    for i in 0..nobj {
        offs.push(be(b.get(otab + i * osz..otab + (i + 1) * osz)?) as usize);
    }
    fn obj(b: &[u8], offs: &[usize], rsz: usize, i: usize, prof: u32) -> Option<Pv> {
        if prof > 32 {
            return None;
        }
        let be = |s: &[u8]| s.iter().fold(0u64, |a, &x| (a << 8) | x as u64);
        let o = *offs.get(i)?;
        let m = *b.get(o)?;
        let (hi, lo) = (m >> 4, (m & 0xF) as usize);
        // contagem: no nibble baixo, ou 0xF + um inteiro logo depois
        let conta = |o: usize| -> Option<(usize, usize)> {
            if lo != 0xF {
                return Some((lo, o + 1));
            }
            let mi = *b.get(o + 1)?;
            let n = 1usize << (mi & 0xF);
            Some((be(b.get(o + 2..o + 2 + n)?) as usize, o + 2 + n))
        };
        Some(match hi {
            0x1 => {
                let n = 1usize << lo;
                let v = be(b.get(o + 1..o + 1 + n)?);
                Pv::Int(if n == 8 { v as i64 } else { v as i64 })
            }
            0x2 => {
                let n = 1usize << lo;
                let s = b.get(o + 1..o + 1 + n)?;
                match n {
                    4 => Pv::Real(f32::from_be_bytes([s[0], s[1], s[2], s[3]]) as f64),
                    8 => Pv::Real(f64::from_be_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]])),
                    _ => Pv::Nada,
                }
            }
            0x5 => {
                let (n, d) = conta(o)?;
                Pv::Str(String::from_utf8_lossy(b.get(d..d + n)?).into_owned())
            }
            0x6 => {
                let (n, d) = conta(o)?;
                let u: Vec<u16> = b.get(d..d + n * 2)?.chunks(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
                Pv::Str(String::from_utf16_lossy(&u))
            }
            0xA => {
                let (n, d) = conta(o)?;
                let mut v = Vec::with_capacity(n.min(4096));
                for k in 0..n.min(4096) {
                    let r = be(b.get(d + k * rsz..d + (k + 1) * rsz)?) as usize;
                    v.push(obj(b, offs, rsz, r, prof + 1)?);
                }
                Pv::Arr(v)
            }
            0xD => {
                let (n, d) = conta(o)?;
                let mut v = Vec::with_capacity(n.min(4096));
                for k in 0..n.min(4096) {
                    let kr = be(b.get(d + k * rsz..d + (k + 1) * rsz)?) as usize;
                    let vr = be(b.get(d + (n + k) * rsz..d + (n + k + 1) * rsz)?) as usize;
                    let Pv::Str(ks) = obj(b, offs, rsz, kr, prof + 1)? else { continue };
                    v.push((ks, obj(b, offs, rsz, vr, prof + 1)?));
                }
                Pv::Dict(v)
            }
            _ => Pv::Nada,
        })
    }
    obj(b, &offs, rsz, top, 0)
}

#[derive(Clone, Debug, PartialEq)]
pub enum ModoHeic {
    /// apple_desktop:h24: (fração do dia 0..1, imagem)
    Hora(Vec<(f64, usize)>),
    /// apple_desktop:solar: (altitude, azimute, imagem)
    Solar(Vec<(f64, f64, usize)>),
    /// apple_desktop:apr: (imagem clara, imagem escura)
    Aparencia(usize, usize),
}
#[derive(Clone, Debug)]
pub struct Heic {
    pub modo: ModoHeic,
    pub quadros: usize,
}
/// os metadados do .heic dinâmico. O XMP fica em texto dentro do arquivo (no do Sonoma, no fim): lê o arquivo todo uma
/// vez (numa thread) e guarda só o resultado
pub fn heic(p: &str) -> Option<Heic> {
    let b = std::fs::read(p).ok()?;
    let mut achado: Option<(String, Vec<u8>)> = None;
    for k in ["h24", "solar", "apr"] {
        let chave = format!("apple_desktop:{k}");
        let Some(i) = b.windows(chave.len()).position(|w| w == chave.as_bytes()) else { continue };
        // atributo (apple_desktop:h24="...") ou elemento (<apple_desktop:h24>...</...>)
        let resto = &b[i + chave.len()..(i + chave.len() + 64 * 1024).min(b.len())];
        let ini = resto.iter().position(|&c| c == b'"' || c == b'>')? + 1;
        let fim = resto[ini..].iter().position(|&c| c == b'"' || c == b'<')? + ini;
        achado = Some((k.to_string(), base64(&String::from_utf8_lossy(&resto[ini..fim]))));
        break;
    }
    let (k, plist) = achado?;
    let v = bplist(&plist)?;
    let modo = match k.as_str() {
        "h24" => {
            let mut l: Vec<(f64, usize)> = v.get("ti")?.arr().iter().filter_map(|e| Some((e.get("t")?.num()?, e.get("i")?.num()? as usize))).collect();
            l.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            ModoHeic::Hora(l)
        }
        "solar" => ModoHeic::Solar(v.get("si")?.arr().iter().filter_map(|e| Some((e.get("a")?.num()?, e.get("z")?.num()?, e.get("i")?.num()? as usize))).collect()),
        _ => {
            let (l, d) = (v.get("l").and_then(|x| x.num()).unwrap_or(0.0), v.get("d").and_then(|x| x.num()).unwrap_or(1.0));
            ModoHeic::Aparencia(l as usize, d as usize)
        }
    };
    let quadros = unsafe {
        let w = wic()?;
        let dec = w.CreateDecoderFromFilename(pc(&wz(p)), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        dec.GetFrameCount().ok()? as usize
    };
    log!("papel dinâmico: HEIC dinâmico {} ({quadros} imagens)", match &modo { ModoHeic::Hora(l) => format!("por hora, {} trocas", l.len()), ModoHeic::Solar(l) => format!("solar, {} posições", l.len()), ModoHeic::Aparencia(l, d) => format!("claro {l} / escuro {d}") });
    Some(Heic { modo, quadros })
}

/// a posição do Sol (altitude e azimute em graus, azimute a partir do norte no sentido horário)
pub fn sol(lat: f64, lon: f64, unix: f64) -> (f64, f64) {
    let d = unix / 86400.0 + 2440587.5 - 2451545.0;
    let rad = std::f64::consts::PI / 180.0;
    let g = (357.529 + 0.98560028 * d) * rad;
    let q = 280.459 + 0.98564736 * d;
    let l = (q + 1.915 * g.sin() + 0.020 * (2.0 * g).sin()) * rad;
    let e = (23.439 - 0.00000036 * d) * rad;
    let ra = (e.cos() * l.sin()).atan2(l.cos());
    let dec = (e.sin() * l.sin()).asin();
    let gmst = (18.697374558 + 24.06570982441908 * d).rem_euclid(24.0);
    let ha = (gmst * 15.0 + lon) * rad - ra;
    let la = lat * rad;
    let alt = (la.sin() * dec.sin() + la.cos() * dec.cos() * ha.cos()).asin();
    let az = (-ha.sin()).atan2(dec.tan() * la.cos() - la.sin() * ha.cos());
    (alt / rad, (az / rad).rem_euclid(360.0))
}

/// qual imagem do HEIC vale agora
pub fn heic_indice(h: &Heic, escuro: bool, lat: f64, lon: f64) -> usize {
    let i = match &h.modo {
        ModoHeic::Aparencia(l, d) => {
            if escuro {
                *d
            } else {
                *l
            }
        }
        ModoHeic::Hora(l) => {
            let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
            let f = (st.wHour as f64 * 3600.0 + st.wMinute as f64 * 60.0 + st.wSecond as f64) / 86400.0;
            // a última troca que já passou (antes da primeira do dia: a última de ontem)
            l.iter().rev().find(|(t, _)| *t <= f).or(l.last()).map(|x| x.1).unwrap_or(0)
        }
        ModoHeic::Solar(l) => {
            let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
            let (a, z) = sol(lat, lon, agora);
            let rad = std::f64::consts::PI / 180.0;
            let mut melhor = (f64::MIN, 0usize);
            for (aa, zz, i) in l {
                let c = (a * rad).sin() * (aa * rad).sin() + (a * rad).cos() * (aa * rad).cos() * ((z - zz) * rad).cos();
                if c > melhor.0 {
                    melhor = (c, *i);
                }
            }
            melhor.1
        }
    };
    i.min(h.quadros.saturating_sub(1))
}

/// uma imagem do arquivo (HEIC, JPG...) reduzida e cortada para cobrir w x h (o quadro parado da mesa)
pub fn imagem_cobrindo(p: &str, quadro: u32, w: u32, h: u32) -> Option<(u32, u32, Vec<u32>)> {
    unsafe {
        let wic = wic()?;
        let dec = wic.CreateDecoderFromFilename(pc(&wz(p)), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(quadro).ok()?;
        let (mut iw, mut ih) = (0u32, 0u32);
        fr.GetSize(&mut iw, &mut ih).ok()?;
        if iw == 0 || ih == 0 || w == 0 || h == 0 {
            return None;
        }
        let k = (w as f64 / iw as f64).max(h as f64 / ih as f64).min(1.0);
        let (sw, sh) = (((iw as f64 * k).round() as u32).max(1), ((ih as f64 * k).round() as u32).max(1));
        let mut src: IWICBitmapSource = fr.cast().ok()?;
        if sw != iw || sh != ih {
            let sc = wic.CreateBitmapScaler().ok()?;
            sc.Initialize(&src, sw, sh, WICBitmapInterpolationModeFant).ok()?;
            src = sc.cast().ok()?;
        }
        // corta o centro no formato da tela
        let aspecto = w as f64 / h as f64;
        let (cw, ch) = if sw as f64 / sh as f64 > aspecto { (((sh as f64 * aspecto).round() as u32).clamp(1, sw), sh) } else { (sw, ((sw as f64 / aspecto).round() as u32).clamp(1, sh)) };
        let clip = wic.CreateBitmapClipper().ok()?;
        let rc = WICRect { X: ((sw - cw) / 2) as i32, Y: ((sh - ch) / 2) as i32, Width: cw as i32, Height: ch as i32 };
        clip.Initialize(&src, &rc).ok()?;
        ler_fonte(&wic, &clip.cast().ok()?)
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn bplist_apr_do_sonoma() {
        let b = base64("YnBsaXN0MDDSAQIDBFFsUWQQABABCA0PERMAAAAAAAABAQAAAAAAAAAFAAAAAAAAAAAAAAAAAAAAFQ==");
        let v = bplist(&b).expect("plist");
        assert_eq!(v.get("l").and_then(|x| x.num()), Some(0.0));
        assert_eq!(v.get("d").and_then(|x| x.num()), Some(1.0));
    }
    #[test]
    fn sol_ao_meio_dia_no_equador_fica_alto() {
        // 20/03/2024 12:00 UTC, longitude 0: o Sol quase a pino no equador
        let (alt, _) = sol(0.0, 0.0, 1710936000.0);
        assert!(alt > 80.0, "{alt}");
        let (alt_noite, _) = sol(0.0, 0.0, 1710936000.0 + 12.0 * 3600.0);
        assert!(alt_noite < -60.0, "{alt_noite}");
    }
    #[test]
    fn crc_do_iend() {
        assert_eq!(crc32(&[b"IEND", &[]]), 0xAE42_6082);
    }
}
