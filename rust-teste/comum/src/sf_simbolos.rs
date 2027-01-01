//! SF Symbols pela fonte SF Pro da Apple que o próprio usuário baixou da Apple (developer.apple.com/fonts) no PC dele.
//! A fonte nunca vai no repositório nem no pacote do WacOS: o instalador e o Shell a baixam da Apple
//! (tools\baixar-apple.ps1). Sem a fonte, quem chama cai nos .svg de icones\simbolos e nos desenhos próprios.
//!
//! Os símbolos ficam na área de uso privado da SF-Pro.ttf (U+100000 em diante), sem nome. O nome de cada um sai da
//! própria fonte, na hora: o contorno de cada glifo (instância padrão, peso 400) é comparado com o .svg de mesmo nome
//! em icones\simbolos (a mesma forma em outra escala). Fica o glifo de maior IoU, se for bem maior que o segundo. O
//! resultado vai para um cache em %LOCALAPPDATA%\WacOS, com o tamanho e a data da fonte como chave. Nenhum código de
//! símbolo fica no código-fonte.
//!
//! O desenho é pelo contorno do glifo (IDWriteFontFace::GetGlyphRunOutline) no peso pedido (o eixo wght da fonte
//! variável), centralizado na caixa como o simbolo::draw: troca direta dos .svg, com o peso certo de cada lugar.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

use crate::{mat, Global, RectF};

include!("sf_impressoes.rs");

/// pesos do eixo wght da SF Pro (iguais aos do macOS)
pub const REGULAR: f32 = 400.0;
pub const MEDIUM: f32 = 510.0;
pub const SEMIBOLD: f32 = 590.0;
pub const BOLD: f32 = 700.0;

/// nomes que saem espelhando outro símbolo do pacote (o glifo procurado é o espelho horizontal do .svg)
const ESPELHOS: &[(&str, &str)] = &[("backward.fill", "forward.fill")];
const VERSAO_CACHE: &str = "sf12";

struct Mapa {
    arq: PathBuf,
    glifos: HashMap<String, u16>,
}
static MAPA: Mutex<Option<Arc<Mapa>>> = Mutex::new(None);
static INICIADO: AtomicBool = AtomicBool::new(false);
static GERACAO: AtomicU32 = AtomicU32::new(0);
static LOG: Mutex<Option<fn(&str)>> = Mutex::new(None);

/// quem registra o que acontece (o Shell passa o log dele)
pub fn set_log(f: fn(&str)) {
    *LOG.lock().unwrap() = Some(f);
}
fn log(s: &str) {
    if let Some(f) = *LOG.lock().unwrap() {
        f(&format!("sf-simbolos: {s}"));
    }
}

/// a pasta onde o Shell guarda a SF-Pro.ttf que baixa sozinho (sem instalar no Windows)
pub fn pasta_baixada() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("WacOS").join("apple")
}
/// as pastas onde uma fonte da Apple pode estar: instalada no Windows (para todos ou só para o usuário) ou baixada
fn pastas() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(w) = std::env::var("WINDIR") {
        v.push(PathBuf::from(w).join("Fonts"));
    }
    if let Ok(l) = std::env::var("LOCALAPPDATA") {
        v.push(PathBuf::from(l).join("Microsoft").join("Windows").join("Fonts"));
    }
    v.push(pasta_baixada());
    v
}
/// a fonte `nome` nas `pastas`, com os símbolos dentro (as SF Pro antigas, sem eles, têm menos de 1 MB)
fn achar(pastas: &[PathBuf], nome: &str) -> Option<PathBuf> {
    pastas.iter().map(|d| d.join(nome)).find(|p| std::fs::metadata(p).map(|m| m.len() > 1_000_000).unwrap_or(false))
}
/// A SF-Pro.ttf (a variável, com todos os pesos) do PC. É ela que o Shell baixa quando falta
pub fn arquivo_variavel() -> Option<PathBuf> {
    // WACOS_SEM_SF=1: como num PC sem a fonte (para comparar e testar a reserva)
    if std::env::var("WACOS_SEM_SF").is_ok_and(|v| v == "1") {
        return None;
    }
    achar(&pastas(), VARIAVEL)
}
const VARIAVEL: &str = "SF-Pro.ttf";
/// as SF Pro de um peso só: também trazem os SF Symbols, um arquivo por peso
const FIXAS: &[&str] = &["SF-Pro-Text-Regular.otf", "SF-Pro-Display-Regular.otf"];
fn escolher(pastas: &[PathBuf]) -> Option<PathBuf> {
    achar(pastas, VARIAVEL).or_else(|| FIXAS.iter().find_map(|n| achar(pastas, n)))
}
/// A fonte dos símbolos: a SF-Pro.ttf ou, sem ela, uma SF Pro de peso fixo. Antes só valia a variável: com as .otf no
/// PC e sem a .ttf, a maçã da barra de menus e os outros símbolos saíam no desenho próprio (issue #1717)
pub fn arquivo() -> Option<PathBuf> {
    if std::env::var("WACOS_SEM_SF").is_ok_and(|v| v == "1") {
        return None;
    }
    escolher(&pastas())
}
/// o arquivo irmão da fonte fixa `arq` no peso pedido ("SF-Pro-Text-Bold.otf"); None na variável ou no próprio Regular
fn irma_do_peso(arq: &Path, wght: f32) -> Option<PathBuf> {
    let nome = arq.file_name()?.to_str()?;
    let base = nome.strip_suffix("-Regular.otf")?;
    let peso = match wght {
        w if w < 455.0 => return None,
        w if w < 550.0 => "Medium",
        w if w < 645.0 => "Semibold",
        _ => "Bold",
    };
    let p = arq.with_file_name(format!("{base}-{peso}.otf"));
    p.is_file().then_some(p)
}

/// começa a montar a tabela (numa thread; o cache deixa isso instantâneo depois da primeira vez)
pub fn iniciar() {
    if INICIADO.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(montar);
}
/// a fonte acabou de chegar: monta de novo e troca os símbolos sem reiniciar (os caches de desenho seguem a geração)
pub fn recarregar() {
    INICIADO.store(true, Ordering::SeqCst);
    std::thread::spawn(montar);
}
/// a geração da tabela: muda quando a fonte chega ou some (quem guarda desenhos em cache refaz)
pub fn geracao() -> u32 {
    GERACAO.load(Ordering::SeqCst)
}
/// espera a primeira tabela (o modo foto desenha uma vez só e não pode sair antes dela)
pub fn esperar(max: std::time::Duration) {
    iniciar();
    let t0 = std::time::Instant::now();
    while geracao() == 0 && t0.elapsed() < max {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
pub fn pronto() -> bool {
    MAPA.lock().unwrap().is_some()
}
/// o símbolo existe na fonte instalada
pub fn tem(nome: &str) -> bool {
    iniciar();
    MAPA.lock().unwrap().as_ref().is_some_and(|m| m.glifos.contains_key(nome))
}
/// quantos nomes a fonte resolveu (para o log e os testes)
pub fn quantos() -> usize {
    MAPA.lock().unwrap().as_ref().map_or(0, |m| m.glifos.len())
}

fn chave_cache(arq: &Path) -> String {
    let m = std::fs::metadata(arq).ok();
    let tam = m.as_ref().map_or(0, |m| m.len());
    let data = m.and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
    format!("{VERSAO_CACHE}|{}|{tam}|{data}|{}", arq.display(), IMPRESSOES.len())
}
fn arquivo_cache() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("WacOS").join("sf-simbolos.txt")
}

fn montar() {
    let Some(arq) = arquivo() else {
        log("nenhuma SF Pro com os símbolos no PC; ficam os desenhos próprios do WacOS");
        *MAPA.lock().unwrap() = None;
        GERACAO.fetch_add(1, Ordering::SeqCst);
        return;
    };
    let chave = chave_cache(&arq);
    if let Ok(t) = std::fs::read_to_string(arquivo_cache()) {
        let mut l = t.lines();
        if l.next() == Some(chave.as_str()) {
            let glifos: HashMap<String, u16> = l.filter_map(|x| x.split_once('\t')).filter_map(|(n, g)| Some((n.to_string(), g.parse().ok()?))).collect();
            log(&format!("{} símbolos do cache ({})", glifos.len(), arq.display()));
            *MAPA.lock().unwrap() = Some(Arc::new(Mapa { arq, glifos }));
            GERACAO.fetch_add(1, Ordering::SeqCst);
            return;
        }
    }
    let t0 = std::time::Instant::now();
    let glifos = unsafe { comparar(&arq) }.unwrap_or_default();
    log(&format!("{} símbolos achados na {} em {} ms", glifos.len(), arq.display(), t0.elapsed().as_millis()));
    if !glifos.is_empty() {
        let mut s = chave.clone();
        let mut v: Vec<_> = glifos.iter().collect();
        v.sort();
        for (n, g) in v {
            s.push_str(&format!("\n{n}\t{g}"));
        }
        let _ = std::fs::create_dir_all(arquivo_cache().parent().unwrap());
        let _ = std::fs::write(arquivo_cache(), s);
    }
    *MAPA.lock().unwrap() = if glifos.is_empty() { None } else { Some(Arc::new(Mapa { arq, glifos })) };
    GERACAO.fetch_add(1, Ordering::SeqCst);
}

fn fabrica_dw() -> Option<IDWriteFactory6> {
    unsafe { DWriteCreateFactory::<IDWriteFactory6>(DWRITE_FACTORY_TYPE_SHARED).ok() }
}
/// a SF Pro no peso `wght`: a instância do eixo wght da fonte variável ou, na de peso fixo, o arquivo desse peso. Os
/// números dos glifos saem do Regular: um arquivo irmão com outra quantidade de glifos (outra versão) não serve
unsafe fn face(arq: &Path, wght: f32) -> Option<IDWriteFontFace> {
    if let Some(irma) = irma_do_peso(arq, wght) {
        if let (Some(r), Some(i)) = (face_do_arquivo(arq, wght), face_do_arquivo(&irma, wght)) {
            return Some(if r.GetGlyphCount() == i.GetGlyphCount() { i } else { r });
        }
    }
    face_do_arquivo(arq, wght)
}
unsafe fn face_do_arquivo(arq: &Path, wght: f32) -> Option<IDWriteFontFace> {
    let f = fabrica_dw()?;
    let w = crate::wz(&arq.to_string_lossy());
    let file = f.CreateFontFileReference(crate::pc(&w), None).ok()?;
    // tamanho óptico de texto (17): os símbolos não mudam com ele, mas fica igual ao uso do macOS nas interfaces
    let opsz = 17.0;
    let eixos = [DWRITE_FONT_AXIS_VALUE { axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT, value: wght }, DWRITE_FONT_AXIS_VALUE { axisTag: DWRITE_FONT_AXIS_TAG_OPTICAL_SIZE, value: opsz }];
    let r = f.CreateFontFaceReference(&file, 0, DWRITE_FONT_SIMULATIONS_NONE, &eixos).ok()?;
    r.CreateFontFace().ok()?.cast().ok()
}
/// o contorno do glifo `g` (em 100) como geometria de `fab`
unsafe fn contorno(fab: &ID2D1Factory, face: &IDWriteFontFace, g: u16) -> Option<ID2D1PathGeometry> {
    let geo = fab.CreatePathGeometry().ok()?;
    let sink = geo.Open().ok()?;
    face.GetGlyphRunOutline(100.0, &g, None, None, 1, false, false, &sink).ok()?;
    sink.Close().ok()?;
    Some(geo)
}

/// lado da máscara usada na comparação (a forma inteira cabe com 1 px de folga)
const N: usize = 64;
struct Raster {
    n: usize,
    rt: ID2D1RenderTarget,
    bmp: IWICBitmap,
    br: ID2D1SolidColorBrush,
}
unsafe fn raster_novo(fab: &ID2D1Factory, n: usize) -> Option<Raster> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let bmp = wic.CreateBitmap(n as u32, n as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad).ok()?;
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        ..Default::default()
    };
    let rt = fab.CreateWicBitmapRenderTarget(&bmp, &props).ok()?;
    let br = rt.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None).ok()?;
    Some(Raster { n, rt, bmp, br })
}
/// a forma `g` (caixa `b`) centrada num quadrado de N px, em bits (espelhada na horizontal se pedido)
unsafe fn mascara(r: &Raster, g: &ID2D1Geometry, b: D2D_RECT_F, espelho: bool) -> Option<Vec<u64>> {
    let (w, h) = (b.right - b.left, b.bottom - b.top);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let (nn, n) = (r.n, r.n as f32);
    let k = (n - 2.0) / w.max(h);
    let (ox, oy) = ((n - w * k) / 2.0 - b.left * k, (n - h * k) / 2.0 - b.top * k);
    let mut m = mat::mul(&mat::scale(k, k, 0.0, 0.0), &mat::trans(ox, oy));
    if espelho {
        m = mat::mul(&m, &mat::scale(-1.0, 1.0, n / 2.0, 0.0));
    }
    r.rt.BeginDraw();
    r.rt.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
    r.rt.SetTransform(&m);
    r.rt.FillGeometry(g, &r.br, None);
    r.rt.EndDraw(None, None).ok()?;
    let mut px = vec![0u8; nn * nn * 4];
    r.bmp.CopyPixels(std::ptr::null(), (nn * 4) as u32, &mut px).ok()?;
    let mut bits = vec![0u64; nn * nn / 64];
    for i in 0..nn * nn {
        if px[i * 4 + 3] >= 128 {
            bits[i / 64] |= 1 << (i % 64);
        }
    }
    Some(bits)
}
fn iou(a: &[u64], b: &[u64]) -> f32 {
    let (mut i, mut u) = (0u32, 0u32);
    for (x, y) in a.iter().zip(b) {
        i += (x & y).count_ones();
        u += (x | y).count_ones();
    }
    i as f32 / u.max(1) as f32
}

/// os glifos de símbolo da fonte (uso privado, U+100000 em diante): (glifo, largura/altura, máscara de 64 × 64)
unsafe fn glifos_da_fonte(fab: &ID2D1Factory, face: &IDWriteFontFace, ras: &Raster) -> Option<Vec<(u16, f32, Vec<u64>)>> {
    let face = face.clone();
    let f1: IDWriteFontFace1 = face.cast().ok()?;
    let mut n = 0u32;
    let _ = f1.GetUnicodeRanges(None, &mut n);
    let mut faixas = vec![DWRITE_UNICODE_RANGE::default(); n as usize];
    f1.GetUnicodeRanges(Some(&mut faixas), &mut n).ok()?;
    let mut glifos: Vec<(u16, f32, Vec<u64>)> = Vec::new();
    for fx in faixas.iter().filter(|f| f.last >= 0x10_0000) {
        let cps: Vec<u32> = (fx.first.max(0x10_0000)..=fx.last).collect();
        let mut gs = vec![0u16; cps.len()];
        face.GetGlyphIndices(cps.as_ptr(), cps.len() as u32, gs.as_mut_ptr()).ok()?;
        for g in gs.into_iter().filter(|&g| g != 0) {
            let Some(geo) = contorno(fab, &face, g) else { continue };
            let Ok(geo) = geo.cast::<ID2D1Geometry>() else { continue };
            let Ok(b) = geo.GetBounds(None) else { continue };
            let (w, h) = (b.right - b.left, b.bottom - b.top);
            if w <= 0.01 || h <= 0.01 {
                continue;
            }
            if let Some(m) = mascara(ras, &geo, b, false) {
                glifos.push((g, w / h, m));
            }
        }
    }
    Some(glifos)
}

/// A impressão de uma máscara de 64 × 64: um pHash (os 64 primeiros termos da DCT de uma redução a 32 × 32, acima
/// ou abaixo da mediana) e um dHash (9 × 8, cada célula maior que a vizinha). São só 128 bits que separam os
/// desenhos, sem dar para refazer a forma: é o que fica no código no lugar dos .svg da Apple.
pub(crate) fn impressao(m: &[u64]) -> (u64, u64) {
    let bit = |x: usize, y: usize| (m[(y * N + x) / 64] >> ((y * N + x) % 64)) & 1;
    let mut g = [[0f32; 32]; 32];
    for (y, linha) in g.iter_mut().enumerate() {
        for (x, v) in linha.iter_mut().enumerate() {
            *v = (bit(2 * x, 2 * y) + bit(2 * x + 1, 2 * y) + bit(2 * x, 2 * y + 1) + bit(2 * x + 1, 2 * y + 1)) as f32;
        }
    }
    let cosv = |k: usize, n: usize| ((2 * n + 1) as f32 * k as f32 * std::f32::consts::PI / 64.0).cos();
    let mut linhas = [[0f32; 8]; 32];
    for y in 0..32 {
        for u in 0..8 {
            linhas[y][u] = (0..32).map(|x| g[y][x] * cosv(u, x)).sum();
        }
    }
    let mut d = [0f32; 64];
    for v in 0..8 {
        for u in 0..8 {
            d[v * 8 + u] = (0..32).map(|y| linhas[y][u] * cosv(v, y)).sum();
        }
    }
    let mut ord: Vec<f32> = d[1..].to_vec();
    ord.sort_by(|a, b| a.total_cmp(b));
    let med = ord[ord.len() / 2];
    let ph = d.iter().enumerate().fold(0u64, |h, (i, &x)| if x > med { h | (1 << i) } else { h });
    let mut cel = [[0f32; 9]; 8];
    for (r, linha) in cel.iter_mut().enumerate() {
        for (c, v) in linha.iter_mut().enumerate() {
            let (x0, x1) = (c * N / 9, (c + 1) * N / 9);
            let mut soma = 0u32;
            for y in r * 8..r * 8 + 8 {
                for x in x0..x1 {
                    soma += bit(x, y) as u32;
                }
            }
            *v = soma as f32 / ((x1 - x0) * 8) as f32;
        }
    }
    let mut dh = 0u64;
    for r in 0..8 {
        for c in 0..8 {
            if cel[r][c] > cel[r][c + 1] {
                dh |= 1 << (r * 8 + c);
            }
        }
    }
    (ph, dh)
}

/// os nomes da tabela de impressões achados na fonte instalada, e os das camadas de cor da própria fonte
unsafe fn comparar(arq: &Path) -> Option<HashMap<String, u16>> {
    let fab: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None).ok()?;
    let face = face(arq, REGULAR)?;
    let ras = raster_novo(&fab, N)?;
    let glifos = glifos_da_fonte(&fab, &face, &ras)?;
    log(&format!("{} glifos de símbolo na fonte", glifos.len()));
    let imps: Vec<(u64, u64)> = glifos.iter().map(|(_, _, m)| impressao(m)).collect();
    let mut out = HashMap::new();
    for &(nome, asp, ph, dh) in IMPRESSOES {
        let mut notas: Vec<(u32, usize)> = glifos
            .iter()
            .enumerate()
            .filter(|(_, (_, a, _))| (a - asp).abs() < 0.04 * asp.max(1.0))
            .map(|(i, _)| ((imps[i].0 ^ ph).count_ones() + (imps[i].1 ^ dh).count_ones(), i))
            .collect();
        notas.sort();
        let Some(&(d0, i0)) = notas.first() else {
            log(&format!("{nome}: nenhum glifo com a proporção dele"));
            continue;
        };
        let segundo = notas.get(1).copied();
        // vale se for perto e o segundo bem mais longe, ou se o segundo for o mesmo desenho noutro código
        let unico = match segundo {
            None => true,
            // igual bit a bit (a mesma versão da fonte que gerou a tabela): basta o segundo não ser igual também
            Some((d1, i1)) => d1 >= d0 + 4 || (d0 == 0 && d1 > 0) || iou(&glifos[i0].2, &glifos[i1].2) >= 0.97,
        };
        if d0 <= 10 && unico {
            out.insert(nome.to_string(), glifos[i0].0);
        } else {
            log(&format!("{nome}: sem par certo na fonte (distância {d0}, segundo {:?})", segundo.map(|x| x.0)));
        }
    }
    let fab = &fab;
    let ras = &ras;
    let face = &face;
    // a segunda fonte de nomes: os glifos com nome da própria fonte. As camadas de cor inteiras ("house.color",
    // "camera.fill.color") têm o desenho do símbolo; o glifo de uso privado igual a uma delas ganha o nome dela
    // (sem os pedaços: ".tag", ".crop", ".badge", ".for"). Só entra o que o pacote de .svg não resolveu
    let mut extra = 0;
    for (gid, nome) in nomes_post(face) {
        let Some(base) = nome.strip_suffix(".color") else { continue };
        if base.is_empty() || out.contains_key(base) || [".tag", ".crop", "badge", ".for.", ".layer", "condensed", ".rtl", ".ar"].iter().any(|t| base.contains(t)) {
            continue;
        }
        let Some(geo) = contorno(fab, face, gid) else { continue };
        let Ok(geo) = geo.cast::<ID2D1Geometry>() else { continue };
        let Ok(b) = geo.GetBounds(None) else { continue };
        let asp = (b.right - b.left) / (b.bottom - b.top).max(0.01);
        let Some(alvo) = mascara(ras, &geo, b, false) else { continue };
        let mut notas: Vec<(f32, u16)> = glifos.iter().filter(|(_, a, _)| (a - asp).abs() < 0.05 * asp.max(1.0)).map(|(g, _, m)| (iou(m, &alvo), *g)).collect();
        notas.sort_by(|a, b| b.0.total_cmp(&a.0));
        let segundo = notas.get(1).map_or(0.0, |x| x.0);
        if let Some(&(nota, g)) = notas.first() {
            if nota >= 0.9 && nota - segundo >= 0.08 {
                out.insert(base.to_string(), g);
                extra += 1;
            }
        }
    }
    log(&format!("{extra} nomes a mais pelas camadas de cor da fonte"));
    let parentes = parentes(&glifos, &mut out);
    log(&format!("{parentes} nomes a mais pelos parentes (cheio/contorno ao lado, espelhos)"));
    Some(out)
}

/// Só no PC de quem desenvolve: acha cada nome dos .svg locais de `svg` na fonte (pela forma, como antes) e devolve
/// a tabela de impressões (nome, proporção, pHash, dHash) do glifo da fonte, para o sf_impressoes.rs. Os .svg não
/// saem do PC; nem eles nem a fonte vão para o código, só os 128 bits de cada símbolo.
pub fn gerar_impressoes(svg: &Path) -> String {
    unsafe { gerar(svg) }.unwrap_or_default()
}
unsafe fn gerar(svg: &Path) -> Option<String> {
    let arq = arquivo()?;
    let fab: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None).ok()?;
    let face = face(&arq, REGULAR)?;
    let ras = raster_novo(&fab, N)?;
    let fino = raster_novo(&fab, 192)?;
    let glifos = glifos_da_fonte(&fab, &face, &ras)?;
    let (fab, face, ras, fino) = (&fab, &face, &ras, &fino);
    let modo = D2D1_FILL_MODE_WINDING;
    let mut out = HashMap::new();
    let mut nomes: Vec<(String, String, bool)> = std::fs::read_dir(svg)
        .ok()?
        .filter_map(|e| e.ok()?.path().file_stem()?.to_str().map(|s| s.to_string()))
        .filter(|s| !s.starts_with("proprio.") && !s.starts_with("LEIA"))
        .map(|s| (s.clone(), s, false))
        .collect();
    for (alvo, base) in ESPELHOS {
        nomes.push((alvo.to_string(), base.to_string(), true));
    }
    for (nome, base, espelho) in nomes {
        let Some(sg) = crate::simbolo::geometria_arquivo(fab, &svg.join(format!("{base}.svg")), modo) else { continue };
        let Ok(sgeo) = sg.cast::<ID2D1Geometry>() else { continue };
        let Ok(sb) = sgeo.GetBounds(None) else { continue };
        let asp = (sb.right - sb.left) / (sb.bottom - sb.top).max(0.01);
        let Some(alvo) = mascara(ras, &sgeo, sb, espelho) else { continue };
        let mut notas: Vec<(f32, u16)> = glifos.iter().filter(|(_, a, _)| (a - asp).abs() < 0.1 * asp.max(1.0)).map(|(g, _, m)| (iou(m, &alvo), *g)).collect();
        notas.sort_by(|a, b| b.0.total_cmp(&a.0));
        if let (Some(&(topo, _)), Some(alvo2)) = (notas.first(), mascara(fino, &sgeo, sb, espelho)) {
            let mut finas: Vec<(f32, u16, Vec<u64>)> = notas
                .iter()
                .take_while(|x| x.0 >= topo - 0.04)
                .take(8)
                .filter_map(|&(_, g)| {
                    let geo: ID2D1Geometry = contorno(fab, face, g)?.cast().ok()?;
                    let b = geo.GetBounds(None).ok()?;
                    let m = mascara(fino, &geo, b, false)?;
                    Some((iou(&m, &alvo2), g, m))
                })
                .collect();
            if finas.len() > 1 {
                finas.sort_by(|a, b| b.0.total_cmp(&a.0));
                // a nota da máscara grande decide a ordem; a de 64 px continua valendo para aceitar
                let ordem: Vec<u16> = finas.iter().map(|x| x.1).collect();
                notas.sort_by_key(|x| ordem.iter().position(|g| *g == x.1).unwrap_or(usize::MAX));
                let melhor = notas[0].0.max(topo);
                notas[0].0 = melhor;
                let seg_fino = finas[1].0;
                if finas[0].0 - seg_fino < 0.01 {
                    // empate também na grande: vale se os dois forem o mesmo desenho em dois códigos (chevron.left e
                    // chevron.backward); se forem variantes (a pasta com "?" e a com "!") nenhum é o do nome
                    if iou(&finas[0].2, &finas[1].2) >= 0.97 {
                        notas.truncate(1);
                    } else {
                        notas[0].0 = 0.0;
                    }
                }
            }
        }
        let segundo = notas.get(1).map_or(0.0, |x| x.0);
        match notas.first() {
            // glifos quase iguais (chevron.left e chevron.backward...) servem os dois: vale o melhor se for alto
            Some(&(nota, g)) if nota >= 0.85 || (nota >= 0.78 && nota - segundo >= 0.1) => {
                if nota < 0.93 {
                    log(&format!("{nome}: IoU {nota:.2} (segundo {segundo:.2})"));
                }
                out.insert(nome, g);
            }
            Some(&(nota, _)) => log(&format!("{nome}: sem par certo na fonte (melhor IoU {nota:.2}, segundo {segundo:.2})")),
            None => log(&format!("{nome}: nenhum glifo parecido na fonte")),
        }
    }
    let mut linhas: Vec<String> = Vec::new();
    for (nome, g) in &out {
        let Some((_, asp, m)) = glifos.iter().find(|x| x.0 == *g) else { continue };
        let (ph, dh) = impressao(m);
        linhas.push(format!("    (\"{nome}\", {asp:.3}, 0x{ph:016x}, 0x{dh:016x}),"));
    }
    linhas.sort();
    Some(format!("// gerado por sf_simbolos::gerar_impressoes (WacOSShell --gerar-impressoes-sf=<pasta dos .svg>)\npub const IMPRESSOES: &[(&str, f32, u64, u64)] = &[\n{}\n];\n", linhas.join("\n")))
}

/// os nomes que o WacOS desenha em algum lugar (os da troca da Segoe e os dos desenhos próprios)
fn nomes_desejados() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = crate::simbolo_vetor::nomes().collect();
    for cp in 0xE000u16..=0xF8FF {
        v.extend(crate::simbolo::de_segoe(cp).iter().copied());
    }
    v.sort();
    v.dedup();
    v
}
/// a máscara com os furos tapados (o contorno de um símbolo "vira" o cheio)
fn tapar(m: &[u64]) -> Vec<u64> {
    let bit = |i: usize| (m[i / 64] >> (i % 64)) & 1 == 1;
    let mut fora = vec![false; N * N];
    let mut pilha: Vec<usize> = Vec::new();
    for i in 0..N {
        for j in [i, (N - 1) * N + i, i * N, i * N + N - 1] {
            if !bit(j) && !fora[j] {
                fora[j] = true;
                pilha.push(j);
            }
        }
    }
    while let Some(j) = pilha.pop() {
        let (x, y) = (j % N, j / N);
        let viz = [(x > 0).then(|| j - 1), (x + 1 < N).then(|| j + 1), (y > 0).then(|| j - N), (y + 1 < N).then(|| j + N)];
        for k in viz.into_iter().flatten() {
            if !bit(k) && !fora[k] {
                fora[k] = true;
                pilha.push(k);
            }
        }
    }
    let mut out = vec![0u64; N * N / 64];
    for (i, f) in fora.iter().enumerate() {
        if !f {
            out[i / 64] |= 1 << (i % 64);
        }
    }
    out
}
fn espelhar(m: &[u64], vertical: bool) -> Vec<u64> {
    let mut out = vec![0u64; N * N / 64];
    for y in 0..N {
        for x in 0..N {
            let i = y * N + x;
            if (m[i / 64] >> (i % 64)) & 1 == 1 {
                let j = if vertical { (N - 1 - y) * N + x } else { y * N + (N - 1 - x) };
                out[j / 64] |= 1 << (j % 64);
            }
        }
    }
    out
}
fn area(m: &[u64]) -> u32 {
    m.iter().map(|x| x.count_ones()).sum()
}
/// Nomes que a fonte não dá mas que saem com certeza de um parente já conhecido:
/// - "X.fill" conhecido e "X" não (ou o contrário): o glifo a até 3 posições dele cujo contorno, com os furos
///   tapados, é o cheio (IoU ≥ 0,9) e com bem menos tinta; só vale se for um candidato só;
/// - os espelhos (arrow.clockwise do counterclockwise, chevron.up do chevron.down...): o glifo igual ao espelho do
///   conhecido (IoU ≥ 0,95), bem à frente do segundo.
fn parentes(glifos: &[(u16, f32, Vec<u64>)], out: &mut HashMap<String, u16>) -> usize {
    let idx: HashMap<u16, usize> = glifos.iter().enumerate().map(|(i, g)| (g.0, i)).collect();
    let mut novos = 0;
    const ESPELHOS: &[(&str, &str, bool)] = &[
        ("arrow.clockwise", "arrow.counterclockwise", false),
        ("arrow.counterclockwise", "arrow.clockwise", false),
        ("arrow.uturn.forward", "arrow.uturn.backward", false),
        ("arrow.uturn.backward", "arrow.uturn.forward", false),
        ("arrow.forward", "arrow.backward", false),
        ("arrow.backward", "arrow.forward", false),
        ("chevron.up", "chevron.down", true),
        ("chevron.down", "chevron.up", true),
        ("chevron.right", "chevron.left", false),
        ("chevron.left", "chevron.right", false),
        ("text.alignright", "text.alignleft", false),
        ("text.alignleft", "text.alignright", false),
        ("goforward.10", "gobackward.10", false),
        ("gobackward.10", "goforward.10", false),
        ("sidebar.right", "sidebar.left", false),
    ];
    // duas voltas: um nome achado agora pode ser o parente de outro
    for _ in 0..2 {
        for alvo in nomes_desejados() {
            if out.contains_key(alvo) {
                continue;
            }
            let (irmao, alvo_cheio) = match alvo.strip_suffix(".fill") {
                Some(b) => (b.to_string(), true),
                None => (format!("{alvo}.fill"), false),
            };
            if let Some(&i) = out.get(&irmao).and_then(|g| idx.get(g)) {
                let conhecido = &glifos[i].2;
                let mut achados: Vec<u16> = Vec::new();
                for d in [-3i32, -2, -1, 1, 2, 3] {
                    let Some(c) = glifos.get((i as i32 + d) as usize) else { continue };
                    if out.values().any(|g| *g == c.0) {
                        continue;
                    }
                    let (cheio, contorno) = if alvo_cheio { (&c.2, conhecido) } else { (conhecido, &c.2) };
                    if iou(&tapar(contorno), cheio) >= 0.9 && (area(contorno) as f32) < area(cheio) as f32 * 0.85 {
                        achados.push(c.0);
                    }
                }
                if achados.len() == 1 {
                    out.insert(alvo.to_string(), achados[0]);
                    novos += 1;
                    continue;
                }
            }
            if let Some(&(_, base, vertical)) = ESPELHOS.iter().find(|e| e.0 == alvo) {
                if let Some(&i) = out.get(base).and_then(|g| idx.get(g)) {
                    let alvo_m = espelhar(&glifos[i].2, vertical);
                    let mut notas: Vec<(f32, u16)> = glifos.iter().filter(|g| g.0 != glifos[i].0).map(|g| (iou(&g.2, &alvo_m), g.0)).collect();
                    notas.sort_by(|a, b| b.0.total_cmp(&a.0));
                    if let (Some(&(n0, g0)), n1) = (notas.first(), notas.get(1).map_or(0.0, |x| x.0)) {
                        if n0 >= 0.95 && (n0 - n1 >= 0.03 || n1 < 0.95) {
                            out.insert(alvo.to_string(), g0);
                            novos += 1;
                        }
                    }
                }
            }
        }
    }
    novos
}

/// (glifo, nome) da tabela "post" (formato 2) da fonte: os nomes que a própria fonte dá aos glifos
unsafe fn nomes_post(face: &IDWriteFontFace) -> Vec<(u16, String)> {
    let mut dados: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut tam = 0u32;
    let mut ctx: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut existe = windows::Win32::Foundation::BOOL(0);
    let tag = u32::from_le_bytes(*b"post");
    if face.TryGetFontTable(tag, &mut dados, &mut tam, &mut ctx, &mut existe).is_err() || !existe.as_bool() || dados.is_null() {
        return Vec::new();
    }
    let t = std::slice::from_raw_parts(dados as *const u8, tam as usize).to_vec();
    face.ReleaseFontTable(ctx);
    let be16 = |i: usize| -> usize { t.get(i..i + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize) };
    if t.len() < 34 || t[0..4] != [0, 2, 0, 0] {
        return Vec::new();
    }
    let n = be16(32);
    let idx: Vec<usize> = (0..n).map(|i| be16(34 + 2 * i)).collect();
    let mut p = 34 + 2 * n;
    let mut strs: Vec<String> = Vec::new();
    while p < t.len() {
        let l = t[p] as usize;
        let s = t.get(p + 1..p + 1 + l).map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        strs.push(s);
        p += 1 + l;
    }
    idx.iter().enumerate().filter_map(|(g, &k)| if k >= 258 { strs.get(k - 258).map(|s| (g as u16, s.clone())) } else { None }).collect()
}

struct Geo {
    geo: ID2D1PathGeometry,
    caixa: D2D_RECT_F,
}
/// (fábrica, glifo, peso×10, geração) → contorno; só na thread da interface, como o cache do simbolo
static GEOS: Global<Option<HashMap<(usize, u16, u32, u32), Option<Geo>>>> = Global::new(None);
static FACES: Global<Option<HashMap<(u32, u32), Option<IDWriteFontFace>>>> = Global::new(None);

/// Desenha o símbolo `nome` da SF Pro no peso `wght`, centralizado em `caixa` mantendo a proporção (como o
/// simbolo::draw). `traco` engrossa o contorno em px de tela de cada lado (o "peso" extra do Sequoia). false se a fonte
/// não estiver no PC ou não tiver esse símbolo: quem chama usa o .svg ou o desenho próprio.
pub unsafe fn draw(rt: &ID2D1RenderTarget, nome: &str, caixa: RectF, b: &ID2D1Brush, wght: f32, traco: f32) -> bool {
    let Some((geo, gb)) = contorno_de(rt, nome, wght) else { return false };
    let gw = (gb.right - gb.left).max(0.01);
    let gh = (gb.bottom - gb.top).max(0.01);
    let bw = caixa.right - caixa.left;
    let bh = caixa.bottom - caixa.top;
    let k = (bw / gw).min(bh / gh);
    let x = caixa.left + (bw - gw * k) / 2.0 - gb.left * k;
    let y = caixa.top + (bh - gh * k) / 2.0 - gb.top * k;
    pintar(rt, &geo, b, k, x, y, traco);
    true
}
/// Como o `draw`, mas no tamanho de fonte `em` (pt), como o macOS põe um SF Symbol: cada símbolo fica no tamanho
/// dele (a lua menor que o Wi-Fi no mesmo botão), com o meio da caixa do glifo em `centro`
pub unsafe fn draw_em(rt: &ID2D1RenderTarget, nome: &str, centro: (f32, f32), em: f32, b: &ID2D1Brush, wght: f32) -> bool {
    let Some((geo, gb)) = contorno_de(rt, nome, wght) else { return false };
    let k = em / 100.0;
    let x = centro.0 - (gb.left + gb.right) / 2.0 * k;
    let y = centro.1 - (gb.top + gb.bottom) / 2.0 * k;
    pintar(rt, &geo, b, k, x, y, 0.0);
    true
}
/// a largura e a altura (pt) do símbolo no tamanho `em`
pub unsafe fn tamanho_em(rt: &ID2D1RenderTarget, nome: &str, em: f32, wght: f32) -> Option<(f32, f32)> {
    let (_, gb) = contorno_de(rt, nome, wght)?;
    Some(((gb.right - gb.left) * em / 100.0, (gb.bottom - gb.top) * em / 100.0))
}
unsafe fn pintar(rt: &ID2D1RenderTarget, geo: &ID2D1PathGeometry, b: &ID2D1Brush, k: f32, x: f32, y: f32, traco: f32) {
    let mut old = mat::ident();
    rt.GetTransform(&mut old);
    rt.SetTransform(&mat::mul(&mat::mul(&mat::scale(k, k, 0.0, 0.0), &mat::trans(x, y)), &old));
    rt.FillGeometry(geo, b, None);
    if traco > 0.0 {
        rt.DrawGeometry(geo, b, 2.0 * traco / k, None);
    }
    rt.SetTransform(&old);
}
/// o contorno (em 100) do símbolo no peso pedido e a caixa dele; None sem a fonte ou sem o símbolo
unsafe fn contorno_de(rt: &ID2D1RenderTarget, nome: &str, wght: f32) -> Option<(ID2D1PathGeometry, D2D_RECT_F)> {
    contorno_f(&rt.GetFactory().ok()?, nome, wght)
}
/// a largura sobre a altura do glifo (None: a SF Pro não tem o símbolo, vale o desenho próprio)
pub unsafe fn proporcao(f: &ID2D1Factory, nome: &str, wght: f32) -> Option<f32> {
    let (_, gb) = contorno_f(f, nome, wght)?;
    Some((gb.right - gb.left).max(0.01) / (gb.bottom - gb.top).max(0.01))
}
/// como `tamanho_em`, só com a fábrica do Direct2D
pub unsafe fn tamanho_em_f(f: &ID2D1Factory, nome: &str, em: f32, wght: f32) -> Option<(f32, f32)> {
    let (_, gb) = contorno_f(f, nome, wght)?;
    Some(((gb.right - gb.left) * em / 100.0, (gb.bottom - gb.top) * em / 100.0))
}
unsafe fn contorno_f(f: &ID2D1Factory, nome: &str, wght: f32) -> Option<(ID2D1PathGeometry, D2D_RECT_F)> {
    iniciar();
    let (arq, g) = {
        let m = MAPA.lock().unwrap();
        let m = m.as_ref()?;
        let &g = m.glifos.get(nome)?;
        (m.arq.clone(), g)
    };
    let ger = geracao();
    let pw = (wght * 10.0).round() as u32;
    let faces = FACES.get().get_or_insert_with(HashMap::new);
    let fc = faces.entry((pw, ger)).or_insert_with(|| face(&arq, wght)).clone()?;
    let geos = GEOS.get().get_or_insert_with(HashMap::new);
    let s = geos.entry((f.as_raw() as usize, g, pw, ger)).or_insert_with(|| {
        let geo = contorno(&f, &fc, g)?;
        let caixa = geo.GetBounds(None).ok()?;
        Some(Geo { geo, caixa })
    });
    let s = s.as_ref()?;
    Some((s.geo.clone(), s.caixa))
}

#[cfg(test)]
mod testes {
    use super::*;

    fn pasta_de_teste(nome: &str, arqs: &[(&str, usize)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wacos-sf-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for (a, tam) in arqs {
            std::fs::write(d.join(a), vec![0u8; *tam]).unwrap();
        }
        d
    }

    /// a variável vence; sem ela vale a de peso fixo; uma SF Pro antiga (pequena, sem os símbolos) não serve
    #[test]
    fn escolhe_a_sf_pro() {
        const MB2: usize = 2_000_000;
        let d = pasta_de_teste("escolhe", &[("SF-Pro-Text-Regular.otf", MB2), ("SF-Pro-Display-Regular.otf", MB2)]);
        let p = [d.clone()];
        assert_eq!(escolher(&p), Some(d.join("SF-Pro-Text-Regular.otf")));
        std::fs::write(d.join("SF-Pro.ttf"), vec![0u8; MB2]).unwrap();
        assert_eq!(escolher(&p), Some(d.join("SF-Pro.ttf")));
        let velha = pasta_de_teste("velha", &[("SF-Pro-Text-Regular.otf", 300_000)]);
        assert_eq!(escolher(&[velha.clone()]), None);
        let _ = std::fs::remove_dir_all(d);
        let _ = std::fs::remove_dir_all(velha);
    }

    #[test]
    fn irma_do_peso_fixo() {
        let d = pasta_de_teste("irma", &[("SF-Pro-Text-Regular.otf", 1), ("SF-Pro-Text-Bold.otf", 1)]);
        let reg = d.join("SF-Pro-Text-Regular.otf");
        assert_eq!(irma_do_peso(&reg, REGULAR), None);
        assert_eq!(irma_do_peso(&reg, BOLD), Some(d.join("SF-Pro-Text-Bold.otf")));
        assert_eq!(irma_do_peso(&reg, MEDIUM), None); // o arquivo não está lá: fica o Regular
        assert_eq!(irma_do_peso(&d.join("SF-Pro.ttf"), BOLD), None);
        let _ = std::fs::remove_dir_all(d);
    }

    /// Com uma SF Pro de peso fixo no PC (sem ela, não testa nada): os símbolos saem dela, com a maçã certa, e cada
    /// peso desenha o mesmo glifo (issue #1717)
    #[test]
    fn simbolos_da_sf_pro_fixa() {
        let Some(arq) = FIXAS.iter().find_map(|n| achar(&pastas(), n)) else { return };
        unsafe {
            let m = comparar(&arq).unwrap();
            println!("{} símbolos em {}", m.len(), arq.display());
            let g = *m.get("apple.logo").expect("a maçã");
            let fab: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None).unwrap();
            for w in [REGULAR, MEDIUM, SEMIBOLD, BOLD] {
                let geo = contorno(&fab, &face(&arq, w).unwrap(), g).unwrap();
                let b = geo.GetBounds(None).unwrap();
                let asp = (b.right - b.left) / (b.bottom - b.top);
                assert!((asp - 0.814).abs() < 0.02, "peso {w}: {asp}");
            }
            assert!(m.len() > IMPRESSOES.len() / 2, "só {} de {}", m.len(), IMPRESSOES.len());
        }
    }
}
