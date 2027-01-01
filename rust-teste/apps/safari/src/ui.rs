//! O desenho do Safari nos três temas. Medidas (pt):
//! - Golden Gate (macOS 27), das capturas do 512 Pixels (2x): barra de 52; semáforos de 14 com 23 entre centros, o
//!   1º a 25,75; cápsulas de 36 a 8 do topo: barra lateral 95..158, voltar/avançar 166,5..239, campo centrado na
//!   janela (455 numa janela de 1108), compartilhar/+/abas numa cápsula de 111 a 8 da borda. Página Inicial (227):
//!   coluna de 726, títulos em negrito de 20, ícones de 68 a cada 93, linhas de 131. Visão Geral: cartões de
//!   238 × 170 com faixa de título de 26, 19 entre eles.
//! - Tahoe (Safari 26): as mesmas cápsulas de vidro (36 pt, como nos apps do Tahoe), barra clara que segue o fundo
//!   da página, abas em pílulas numa canaleta.
//! - Sequoia (Safari 18): botões soltos (só ganham fundo no hover), campo arredondado (raio 8) cinza, semáforos de
//!   12 a cada 20, barra de abas separada de 30 com a aba ativa da cor da barra.

use comum::app2d::{self, *};
use comum::ctxmenu::{self, Item};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::core::Interface;
use comum::*;

use crate::texto::t;
use crate::{a, cmd, dados, tf, Acao, Secao, Tema, Vista};

pub const BARRA: f32 = 52.0;
const LATERAL_W: f32 = 250.0;

pub struct Layout {
    pub w: f32,
    pub h: f32,
    pub lateral: RectF,
    pub barra: RectF,
    pub abas: RectF,
    pub favs: RectF,
    pub busca: RectF,
    /// faixa "Adicionar ao Safari" numa página de extensão da Chrome Web Store
    pub loja: RectF,
    /// faixa da tradução ("Esta página está em japonês. Traduzir para português")
    pub traducao: RectF,
    pub pagina: RectF,
}

// ------------------------------------------------------------------ animações
// cada uma é (início, duração) em ms; o timer 5 da janela redesenha a ~60 qps enquanto alguma corre
static ANIM: Global<Vec<(&'static str, u32, u32)>> = Global::new(Vec::new());
pub fn animar(nome: &'static str, dur: u32) {
    if app2d::modo_foto() {
        return;
    }
    let v = ANIM.get();
    v.retain(|x| x.0 != nome);
    // Ajustes > "Velocidade das animações": 2× = metade do tempo
    let dur = ((dur as f32) / comum::liquido::velocidade()).round().max(1.0) as u32;
    v.push((nome, crate::tick(), dur));
    unsafe {
        comum::windows::Win32::UI::WindowsAndMessaging::SetTimer(a().hwnd, 5, 15, None);
    }
}
/// a animação `nome` ainda está correndo
pub fn anim_rodando(nome: &str) -> bool {
    ANIM.get().iter().any(|x| x.0 == nome)
}
/// 0..1 com desaceleração (a curva "ease out" do macOS); 1 quando parada
/// a mola (como a do SwiftUI: resposta ~0,4 s, amortecimento 0,72): passa um pouco do ponto e assenta; 1 parada
pub fn anim(nome: &str) -> f32 {
    let Some(x) = ANIM.get().iter().find(|x| x.0 == nome) else { return 1.0 };
    let t = crate::tick().wrapping_sub(x.1) as f32 / 1000.0;
    if t * 1000.0 >= x.2 as f32 {
        return 1.0;
    }
    mola(t, 0.40, 0.72)
}
fn mola(t: f32, resposta: f32, amort: f32) -> f32 {
    let w0 = 2.0 * std::f32::consts::PI / resposta;
    let wd = w0 * (1.0 - amort * amort).sqrt();
    let e = (-amort * w0 * t).exp();
    1.0 - e * ((wd * t).cos() + (amort * w0 / wd) * (wd * t).sin())
}
/// sem passar do ponto (esmaecer, cores): ease-out
pub fn anim_suave(nome: &str) -> f32 {
    let Some(x) = ANIM.get().iter().find(|x| x.0 == nome) else { return 1.0 };
    let t = (crate::tick().wrapping_sub(x.1) as f32 / (x.2.max(1) as f32 * 0.6)).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}
/// timer 5: avança; devolve se a página precisa ser reposicionada (barra lateral, busca)
pub fn tique_anim() -> bool {
    let agora = crate::tick();
    let v = ANIM.get();
    // a barra lateral anima só o painel: a janela do motor muda de tamanho uma vez, no fim (redimensionar a página a
    // cada quadro da mola fazia o Chromium refazer o layout em todo quadro: travava e piscava uma barra de rolagem)
    let tinha_lateral = v.iter().any(|x| x.0 == "lateral");
    let mexe_pagina = v.iter().any(|x| x.0 == "busca");
    v.retain(|x| agora.wrapping_sub(x.1) < x.2 + 20);
    let mexe_pagina = mexe_pagina || (tinha_lateral && !v.iter().any(|x| x.0 == "lateral"));
    if v.is_empty() {
        unsafe {
            let _ = comum::windows::Win32::UI::WindowsAndMessaging::KillTimer(a().hwnd, 5);
        }
    }
    crate::invalidar();
    mexe_pagina
}

/// o efeito da borda de rolagem (Safari 26/27): só nos temas de vidro
pub fn borda_de_rolagem() -> bool {
    a().tema != Tema::Sequoia
}

fn liquid() -> bool {
    a().tema != Tema::Sequoia
}
fn tem_barra_abas() -> bool {
    a().app_web.is_empty() && a().ajustes.layout != "compacto" && (a().abas.len() > 1 || a().ajustes.sempre_barra_abas) && a().vista != Vista::VisaoAbas
}

pub fn layout() -> Layout {
    let mut l = layout_base();
    if crate::barra_oculta() {
        // tela cheia: a página ocupa tudo; a barra volta com o mouse no alto
        l.pagina = rf(0.0, 0.0, l.w, l.h);
    }
    l
}
/// onde termina a moldura (barra + abas + favoritos) na tela cheia revelada
pub fn layout_cheio() -> f32 {
    layout_base().pagina.top
}
fn layout_base() -> Layout {
    let sz = size();
    let (w, h) = (sz.width, sz.height);
    // a barra lateral entra e sai deslizando pela esquerda
    let p = anim("lateral");
    let abertura = if a().ajustes.barra_lateral { p } else { 1.0 - p };
    // janela estreita demais para a barra lateral e a página (menos de 360 pt de página): a barra recolhe sozinha, como
    // no Safari do Mac, em vez de deixar a página com largura quase zero
    let lat = abertura > 0.001 && a().vista == Vista::Pagina && a().app_web.is_empty() && w >= LATERAL_W + 16.0 + 360.0;
    let fora = (1.0 - abertura) * (LATERAL_W + 16.0);
    let lateral = if !lat {
        rf(0.0, 0.0, 0.0, h)
    } else if liquid() {
        rf(8.0 - fora, 8.0, 8.0 + LATERAL_W - fora, h - 8.0)
    } else {
        rf(-fora, 0.0, LATERAL_W - fora, h)
    };
    let x0 = if lat { lateral.right.max(0.0) } else { 0.0 };
    let barra = rf(x0, 0.0, w, BARRA);
    let mut y = BARRA;
    let ab = if tem_barra_abas() { if liquid() { 38.0 } else { 30.0 } } else { 0.0 };
    let abas = rf(x0, y, w, y + ab);
    y += ab;
    let fv = if a().ajustes.barra_favoritos && a().vista == Vista::Pagina && a().app_web.is_empty() { 28.0 } else { 0.0 };
    let favs = rf(x0, y, w, y + fv);
    y += fv;
    let bh = if a().busca.is_some() && a().vista == Vista::Pagina { 34.0 * anim("busca") } else { 0.0 };
    let busca = rf(x0, y, w, y + bh);
    y += bh;
    let lh = if a().vista == Vista::Pagina && !a().privado && !a().abas.is_empty() && !a().cur().inicio && crate::extensoes::id_da_loja(&a().cur().url).is_some() { 44.0 } else { 0.0 };
    let loja = rf(x0, y, w, y + lh);
    y += lh;
    let th = if a().vista == Vista::Pagina && !a().abas.is_empty() && !a().cur().inicio && matches!(a().cur().traducao, crate::traducao::OFERECIDA | crate::traducao::TRADUZINDO | crate::traducao::TRADUZIDA) { 38.0 } else { 0.0 };
    let traducao = rf(x0, y, w, y + th);
    y += th;
    // barra lateral sobre a página: a página ocupa a largura toda e a barra flutua por cima dela
    let pagina = if lat && a().ajustes.lateral_sobre {
        rf(0.0, y, w, h)
    } else {
        rf(if lat && liquid() { (lateral.right + 8.0 * abertura).max(0.0) } else { x0 }, y, w, h)
    };
    Layout { w, h, lateral, barra, abas, favs, busca, loja, traducao, pagina }
}

// ------------------------------------------------------------------ cores
pub fn fundo_pagina() -> Cor {
    let e = crate::escuro();
    match a().tema {
        Tema::Golden => if e { rgb(30, 30, 30, 1.0) } else { rgb(227, 227, 227, 1.0) },
        Tema::Tahoe => if e { rgb(30, 30, 32, 1.0) } else { rgb(245, 245, 247, 1.0) },
        Tema::Sequoia => if e { rgb(36, 36, 38, 1.0) } else { rgb(240, 240, 240, 1.0) },
    }
}
fn cor_barra_base() -> Cor {
    let e = crate::escuro();
    match a().tema {
        Tema::Golden => if e { rgb(40, 40, 40, 1.0) } else { rgb(242, 242, 242, 1.0) },
        Tema::Tahoe => if e { rgb(36, 36, 38, 1.0) } else { rgb(250, 250, 251, 1.0) },
        Tema::Sequoia => if e { rgb(50, 50, 52, 1.0) } else { rgb(244, 244, 244, 1.0) },
    }
}
/// a cor da barra: a do site (Ajustes > Abas > Mostrar cor na barra de abas) ou a do tema
fn cor_barra() -> Cor {
    let usa_site = a().ajustes.cor_na_barra && a().vista == Vista::Pagina && !a().privado;
    if usa_site {
        if let Some(c) = a().cur().cor.filter(|_| !a().cur().inicio) {
            return c;
        }
    }
    if a().privado && a().tema == Tema::Sequoia {
        return if crate::escuro() { rgb(40, 40, 42, 1.0) } else { rgb(236, 236, 238, 1.0) };
    }
    cor_barra_base()
}
fn luminancia(c: Cor) -> f32 {
    0.299 * c.r + 0.587 * c.g + 0.114 * c.b
}
/// texto e ícones sobre a barra
fn tinta(fundo: Cor) -> Cor {
    if luminancia(fundo) < 0.5 {
        rgb(240, 240, 242, 1.0)
    } else {
        rgb(40, 40, 42, 1.0)
    }
}
fn tinta2(fundo: Cor) -> Cor {
    if luminancia(fundo) < 0.5 {
        rgb(255, 255, 255, 0.55)
    } else {
        rgb(0, 0, 0, 0.45)
    }
}
fn mistura(a_: Cor, b: Cor, k: f32) -> Cor {
    col(a_.r + (b.r - a_.r) * k, a_.g + (b.g - a_.g) * k, a_.b + (b.b - a_.b) * k, 1.0)
}
fn texto_c() -> Cor {
    if crate::escuro() {
        rgb(236, 236, 238, 1.0)
    } else {
        rgb(29, 29, 31, 1.0)
    }
}
fn cinza_c() -> Cor {
    if crate::escuro() {
        rgb(152, 152, 157, 1.0)
    } else {
        rgb(110, 110, 115, 1.0)
    }
}
/// a cor de destaque do WacOS: azul do macOS ou grafite (Ajustes > Aparência)
pub fn azul() -> Cor {
    if semaforo::grafite() {
        rgb(118, 126, 140, 1.0)
    } else {
        rgb(0, 122, 255, 1.0)
    }
}
/// "rgb(36, 56, 74)" / "#24384a" -> cor
pub fn cor_css(s: &str) -> Option<Cor> {
    let s = s.trim();
    if let Some(h) = s.strip_prefix('#') {
        let h: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.to_string() };
        if h.len() >= 6 {
            let v = u32::from_str_radix(&h[..6], 16).ok()?;
            return Some(rgb((v >> 16) as i32 & 255, (v >> 8) as i32 & 255, v as i32 & 255, 1.0));
        }
        return None;
    }
    let i = s.find('(')?;
    let n: Vec<f32> = s[i + 1..].trim_end_matches(')').split([',', ' ', '/']).filter_map(|x| x.trim().parse().ok()).collect();
    if n.len() < 3 {
        return None;
    }
    if n.len() > 3 && n[3] < 0.9 {
        return None;
    }
    Some(rgb(n[0] as i32, n[1] as i32, n[2] as i32, 1.0))
}

// ------------------------------------------------------------------ fontes e ícones
pub fn fontes() {
    use DWRITE_TEXT_ALIGNMENT_CENTER as C;
    use DWRITE_TEXT_ALIGNMENT_LEADING as L;
    use DWRITE_TEXT_ALIGNMENT_TRAILING as T;
    let disp = if has_font("SF Pro Display") { Some("SF Pro Display".to_string()) } else { None };
    let ic = icon_family();
    let f = |s: f32, w_: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, fam: Option<&str>| fmt_full(s, w_, al, false, fam);
    let wrap = fmt_full(13.0, DWRITE_FONT_WEIGHT_NORMAL, L, true, None);
    let wrapc = fmt_full(12.0, DWRITE_FONT_WEIGHT_NORMAL, C, true, None);
    unsafe {
        let _ = wrap.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = wrapc.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    }
    let n = DWRITE_FONT_WEIGHT_NORMAL;
    let m = DWRITE_FONT_WEIGHT_MEDIUM;
    let b = DWRITE_FONT_WEIGHT_BOLD;
    let sb = DWRITE_FONT_WEIGHT_SEMI_BOLD;
    let t_ = &mut a().tf;
    for (k, v) in [
        ("campo", f(13.0, n, C, None)),
        ("campoL", f(13.0, n, L, None)),
        ("aba", f(12.0, n, C, None)),
        ("abaL", f(12.0, n, L, None)),
        ("abaB", f(12.0, m, C, None)),
        ("secao", f(20.0, b, L, disp.as_deref())),
        ("rotulo", f(12.0, n, C, None)),
        ("mono", f(30.0, m, C, disp.as_deref())),
        ("corpo", f(13.0, n, L, None)),
        ("corpoB", f(13.0, sb, L, None)),
        ("corpoC", f(13.0, n, C, None)),
        ("corpoR", f(13.0, n, T, None)),
        ("peq", f(11.0, n, L, None)),
        ("peqC", f(11.0, n, C, None)),
        ("lat", f(13.0, n, L, None)),
        ("latB", f(11.0, sb, L, None)),
        ("titulo", f(22.0, b, L, disp.as_deref())),
        ("grande", f(40.0, b, L, disp.as_deref())),
        ("wrap", wrap),
        // a assinatura digitada no PDF
        ("assinatura", f(26.0, n, L, Some("Segoe Script"))),
        ("wrapc", wrapc),
        ("i11", f(11.0, n, C, Some(&ic))),
        ("i12", f(12.0, n, C, Some(&ic))),
        ("i14", f(14.0, n, C, Some(&ic))),
        ("i16", f(16.0, n, C, Some(&ic))),
        ("i18", f(18.0, n, C, Some(&ic))),
        ("i24", f(24.0, n, C, Some(&ic))),
        ("i32", f(32.0, n, C, Some(&ic))),
    ] {
        t_.insert(k, v);
    }
}

pub fn carregar_icones() {
    let p = dados::pasta().join("icones");
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if let Some(d) = n.strip_suffix(".png") {
                if let Ok(b) = std::fs::read(e.path()) {
                    a().icones_dom.insert(d.to_string(), b);
                }
            }
        }
    }
}

pub fn vidro_dos_menus() {
    ctxmenu::init();
    ctxmenu::set_glass(ctxmenu::Glass { liquid: liquid(), golden: a().tema == Tema::Golden, leopard: false, system1: false, alpha: None });
}

/// PNG -> bitmap do Direct2D no rt atual (cache por chave e pelo rt: no modo --foto o rt é outro)
/// as páginas do PDF (pdf.rs) usam o mesmo cache de imagens
pub fn bitmap_pdf(chave: (u32, u8), img: &[u8]) -> Option<ID2D1Bitmap> {
    bitmap(chave, img)
}
pub fn desenhar_bitmap(b: &ID2D1Bitmap, r: RectF) {
    desenha_bmp(b, r, 1.0)
}
pub fn quente_pub(r: &RectF) -> bool {
    quente(r)
}
fn bitmap(chave: (u32, u8), png: &[u8]) -> Option<ID2D1Bitmap> {
    let rtp = rt().as_raw() as usize;
    if let Some((r, n, b)) = a().bitmaps.get(&chave) {
        if *r == rtp && *n == png.len() {
            return Some(b.clone());
        }
    }
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let st = wic.CreateStream().ok()?;
        st.InitializeFromMemory(png).ok()?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let b = rt().CreateBitmapFromWicBitmap(&cv, None).ok()?;
        a().bitmaps.insert(chave, (rtp, png.len(), b.clone()));
        Some(b)
    }
}
fn chave_dom(d: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for b in d.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    h | 0x8000_0000
}
fn desenha_bmp(b: &ID2D1Bitmap, r: RectF, alpha: f32) {
    unsafe {
        rt().DrawBitmap(b, Some(&r), alpha, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    }
}
/// imagem cobrindo r (corta o que sobra embaixo/à direita, como a miniatura do Safari)
fn desenha_bmp_cobre(b: &ID2D1Bitmap, r: RectF) {
    unsafe {
        let s = b.GetSize();
        if s.width <= 0.0 || s.height <= 0.0 {
            return;
        }
        let k = ((r.right - r.left) / s.width).max((r.bottom - r.top) / s.height);
        let src = rf(0.0, 0.0, (r.right - r.left) / k, (r.bottom - r.top) / k);
        rt().DrawBitmap(b, Some(&r), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, Some(&src));
    }
}
fn icone_do_site(url: &str, chave_aba: Option<u32>) -> Option<ID2D1Bitmap> {
    if let Some(id) = chave_aba {
        if let Some(png) = a().aba(id).and_then(|t| t.icone.clone()) {
            return bitmap((id, 0), &png);
        }
    }
    let d = dados::dominio(url);
    let png = a().icones_dom.get(&d)?.clone();
    bitmap((chave_dom(&d), 2), &png)
}

// ------------------------------------------------------------------ peças
pub fn hit(r: RectF, ac: Acao) {
    a().hits.push((r, ac));
}
fn quente(r: &RectF) -> bool {
    let (x, y) = a().mouse;
    in_rect(r, x, y)
}
fn glifo(g: &str, tam: &str, r: RectF, c: Cor) {
    text(g, tf(tam), r, c);
}
fn centro(r: &RectF) -> Ponto {
    pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}
fn linha(x0: f32, y0: f32, x1: f32, y1: f32, c: Cor, w_: f32) {
    line(pt(x0, y0), pt(x1, y1), c, w_);
}
/// sombra leve embaixo de um cartão
fn sombra(r: RectF, rad: f32, forte: f32) {
    for k in 1..=3 {
        let k = k as f32;
        fill(rf(r.left - k * 0.3, r.top + k * 0.5, r.right + k * 0.3, r.bottom + k), col(0.0, 0.0, 0.0, 0.025 * forte), rad + k);
    }
}
/// o aro do Liquid Glass do WacOS (comum::vidro::borda, o mesmo da Central de Controle e dos menus): o fio claro
/// em volta e o brilho especular nos cantos, que vira para o lado do ponteiro quando ele chega perto (como no macOS 26)
fn aro_vidro(r: RectF, rad: f32, e: bool, forca: f32) {
    if r.right - r.left < 4.0 || r.bottom - r.top < 4.0 {
        return;
    }
    let (mx, my) = a().mouse;
    // (-1, -1): o ponteiro saiu da janela
    let (lx, ly) = if mx >= 0.0 && my >= 0.0 && in_rect(&inflate(r, 24.0), mx, my) {
        (((mx - r.left) / (r.right - r.left)).clamp(0.0, 1.0), ((my - r.top) / (r.bottom - r.top)).clamp(0.0, 1.0))
    } else {
        (-1.0, -1.0)
    };
    let spec = if lx >= 0.0 { 1.25 } else { 1.0 };
    unsafe {
        comum::vidro::borda(rt(), r, rad, 1.0, e, forca, true, spec, lx, ly);
    }
}
/// cápsula de vidro (Tahoe e Golden Gate) sobre a barra de cor `fundo`
fn capsula(r: RectF, fundo: Cor) {
    let rad = (r.bottom - r.top) / 2.0;
    let e = luminancia(fundo) < 0.5;
    // Animações líquidas: o vidro do rust-glass com o toque (cresce, estica para o dedo, acende onde tocou)
    if crate::liq::capsula(r, e) {
        return;
    }
    match a().tema {
        Tema::Tahoe => {
            // Liquid Glass (Safari 26): sombra curta e difusa, corpo claro que deixa passar a cor da barra (a do site),
            // o aro especular do WacOS e um fio escuro bem fino por fora para separar do fundo
            sombra(r, rad, if e { 2.5 } else { 1.4 });
            fill(r, if e { mistura(fundo, rgb(255, 255, 255, 1.0), 0.13) } else { mistura(fundo, rgb(255, 255, 255, 1.0), 0.85) }, rad);
            aro_vidro(r, rad, e, 1.0);
            stroke_rect(r, if e { col(0.0, 0.0, 0.0, 0.35) } else { col(0.0, 0.0, 0.0, 0.07) }, rad, 0.5);
        }
        _ => {
            // macOS 27: quase chapado, um tom acima da barra e um fio fino
            fill(r, if e { mistura(fundo, rgb(255, 255, 255, 1.0), 0.08) } else { mistura(fundo, rgb(255, 255, 255, 1.0), 0.55) }, rad);
            stroke_rect(r, if e { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.075) }, rad, 0.75);
        }
    }
}
/// botão com glifo: no Sequoia é solto (fundo só no hover); nos outros fica dentro da cápsula
fn botao(r: RectF, ac: Acao, g: &str, tam: &str, fundo: Cor, ligado: bool) {
    let hot = quente(&r) && ligado;
    if hot {
        let c = if luminancia(fundo) < 0.5 { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.065) };
        if liquid() {
            // dentro da cápsula: uma pílula da altura do ícone (28 pt), nunca mais alta que larga; em botão estreito
            // (a setinha) ela fica redonda e do tamanho dele, igual nos dois grupos
            let w = (r.right - r.left - 4.0).max(0.0);
            let h = (r.bottom - r.top - 8.0).min(28.0).min(w);
            let cx = (r.left + r.right) / 2.0;
            let cy = (r.top + r.bottom) / 2.0;
            let rr = rf(cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0);
            fill(rr, c, h.min(w) / 2.0);
        } else {
            fill(r, c, 6.0);
        }
    }
    let mut c = tinta(fundo);
    if !ligado {
        c.a = 0.3;
    }
    glifo(g, tam, r, c);
    if ligado {
        hit(r, ac);
    }
}
/// o ícone da barra lateral (retângulo com a coluna da esquerda)
fn icone_lateral(r: RectF, c: Cor) {
    let p = centro(&r);
    let (w_, h) = (17.0, 13.0);
    let q = rf(p.x - w_ / 2.0, p.y - h / 2.0, p.x + w_ / 2.0, p.y + h / 2.0);
    stroke_rect(q, c, 3.0, 1.3);
    linha(q.left + 6.0, q.top, q.left + 6.0, q.bottom, c, 1.3);
    for k in 0..3 {
        let y = q.top + 3.2 + k as f32 * 2.3;
        linha(q.left + 2.0, y, q.left + 4.2, y, c, 1.0);
    }
}
/// o ícone da Visão Geral das abas (dois quadrados sobrepostos)
fn icone_abas(r: RectF, c: Cor) {
    let p = centro(&r);
    stroke_rect(rf(p.x - 5.5, p.y - 4.0, p.x + 6.0, p.y + 7.5), c, 2.5, 1.3);
    linha(p.x - 8.0, p.y + 3.0, p.x - 8.0, p.y - 5.5, c, 1.3);
    linha(p.x - 8.0, p.y - 6.5, p.x - 8.0, p.y - 6.5, c, 1.3);
    linha(p.x - 7.0, p.y - 7.5, p.x + 2.5, p.y - 7.5, c, 1.3);
}
/// o ícone do menu da página (três linhas, a de baixo mais curta)
fn icone_menu_pagina(r: RectF, c: Cor) {
    let p = centro(&r);
    linha(p.x - 7.0, p.y - 4.0, p.x + 7.0, p.y - 4.0, c, 1.3);
    linha(p.x - 7.0, p.y, p.x + 7.0, p.y, c, 1.3);
    linha(p.x - 7.0, p.y + 4.0, p.x + 2.0, p.y + 4.0, c, 1.3);
}
fn icone_compartilhar(r: RectF, c: Cor) {
    let p = centro(&r);
    let q = rf(p.x - 6.0, p.y - 2.0, p.x + 6.0, p.y + 8.0);
    linha(q.left, q.top, q.left - 0.0, q.bottom, c, 1.3);
    linha(q.left, q.bottom, q.right, q.bottom, c, 1.3);
    linha(q.right, q.bottom, q.right, q.top, c, 1.3);
    linha(q.left, q.top, q.left + 3.0, q.top, c, 1.3);
    linha(q.right - 3.0, q.top, q.right, q.top, c, 1.3);
    linha(p.x, p.y + 3.0, p.x, p.y - 9.0, c, 1.3);
    linha(p.x - 3.5, p.y - 5.5, p.x, p.y - 9.0, c, 1.3);
    linha(p.x + 3.5, p.y - 5.5, p.x, p.y - 9.0, c, 1.3);
}
fn icone_mais(r: RectF, c: Cor) {
    let p = centro(&r);
    linha(p.x - 7.5, p.y, p.x + 7.5, p.y, c, 1.4);
    linha(p.x, p.y - 7.5, p.x, p.y + 7.5, c, 1.4);
}
fn chevron(r: RectF, c: Cor, dir: i32, k: f32) {
    let p = centro(&r);
    match dir {
        0 => {
            // esquerda
            linha(p.x + 2.5 * k, p.y - 6.0 * k, p.x - 3.5 * k, p.y, c, 1.5);
            linha(p.x - 3.5 * k, p.y, p.x + 2.5 * k, p.y + 6.0 * k, c, 1.5);
        }
        1 => {
            linha(p.x - 2.5 * k, p.y - 6.0 * k, p.x + 3.5 * k, p.y, c, 1.5);
            linha(p.x + 3.5 * k, p.y, p.x - 2.5 * k, p.y + 6.0 * k, c, 1.5);
        }
        _ => {
            // para baixo
            linha(p.x - 4.0 * k, p.y - 2.0 * k, p.x, p.y + 2.0 * k, c, 1.4);
            linha(p.x, p.y + 2.0 * k, p.x + 4.0 * k, p.y - 2.0 * k, c, 1.4);
        }
    }
}
fn icone_recarregar(r: RectF, c: Cor) {
    glifo("\u{E72C}", "i12", r, c);
}
fn icone_lupa(r: RectF, c: Cor) {
    let p = centro(&r);
    circle(pt(p.x - 1.5, p.y - 1.5), 5.0, c, false, 1.4);
    linha(p.x + 2.2, p.y + 2.2, p.x + 6.0, p.y + 6.0, c, 1.5);
}

fn semaforos(cy: f32, x0: f32) {
    let e = crate::escuro();
    let golden = a().tema == Tema::Golden;
    let (raio, passo, x1) = if liquid() { (7.0, 23.0, 25.75) } else { (6.0, 20.0, 20.0) };
    let aceso = a().ativo || a().luzes;
    let cores = semaforo::pick([rgb(255, 95, 87, 1.0), rgb(254, 188, 46, 1.0), rgb(40, 200, 64, 1.0)], semaforo::Kind::Fill);
    for (i, c) in cores.into_iter().enumerate() {
        let x = x0 + x1 + i as f32 * passo;
        let p = pt(x, cy);
        // "Apple Liquid Glass" (experimental): the button stretches when pulled
        let _puxa = comum::elastico::puxar(rt(), a().hwnd, i as i32, p, raio);
        if aceso && golden {
            unsafe { semaforo::draw_mac27(rt(), i, p, raio, if e { 0.14 } else { 0.0 }) };
        } else {
            let face = if aceso { c } else { semaforo::apagado(e) };
            circle(p, raio, face, true, 0.0);
            circle(p, raio - 0.3, col(0.0, 0.0, 0.0, 0.15), false, 0.6);
        }
        hit(rf(x - 10.0, cy - 10.0, x + 10.0, cy + 10.0), [Acao::Fechar, Acao::Minimizar, Acao::Ampliar][i]);
        if a().luzes {
            let k = col(0.1, 0.06, 0.04, 0.72);
            match i {
                0 => {
                    linha(x - 2.6, cy - 2.6, x + 2.6, cy + 2.6, k, 1.15);
                    linha(x - 2.6, cy + 2.6, x + 2.6, cy - 2.6, k, 1.15);
                }
                1 => linha(x - 3.2, cy, x + 3.2, cy, k, 1.15),
                _ => {
                    linha(x - 3.0, cy + 2.5, x + 2.5, cy - 3.0, k, 1.15);
                    linha(x - 3.0, cy + 2.5, x - 3.0, cy, k, 1.15);
                    linha(x + 2.5, cy - 3.0, x, cy - 3.0, k, 1.15);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ barra de ferramentas
static COR_CAMPO: Global<Cor> = Global::new(col(1.0, 1.0, 1.0, 1.0));
static RET_CAMPO: Global<RectF> = Global::new(rf(0.0, 0.0, 0.0, 0.0));
static RET_BUSCA: Global<RectF> = Global::new(rf(0.0, 0.0, 0.0, 0.0));

fn texto_do_campo() -> (String, bool) {
    if a().vista != Vista::Pagina {
        return (String::new(), true);
    }
    let tb = a().cur();
    if tb.inicio || tb.url.is_empty() {
        return (String::new(), true);
    }
    if let Some(q) = dados::termo_da_busca(&tb.url) {
        return (q, false);
    }
    if a().ajustes.endereco_completo {
        return (tb.url.clone(), false);
    }
    let d = dados::dominio(&tb.url);
    (if d.is_empty() { tb.url.clone() } else { d }, false)
}

fn barra(l: &Layout) {
    let fundo = cor_barra();
    let golden = a().tema == Tema::Golden;
    let r = l.barra;
    // fundo da barra (na lateral do Sequoia a barra começa depois dela)
    fill(rf(if liquid() { 0.0 } else { r.left }, 0.0, l.w, BARRA), fundo, 0.0);
    let lat_aberta = l.lateral.right > l.lateral.left;
    if liquid() {
        // Tahoe: sem fio, uma sombra curta (o efeito da borda de rolagem); Golden Gate: um fio
        if a().tema == Tahoe_() {
            for k in 0..6 {
                fill(rf(r.left, BARRA + k as f32, l.w, BARRA + k as f32 + 1.0), col(0.0, 0.0, 0.0, 0.035 * (1.0 - k as f32 / 6.0)), 0.0);
            }
        } else {
            fill(rf(r.left, BARRA - 0.5, l.w, BARRA), col(0.0, 0.0, 0.0, if luminancia(fundo) < 0.5 { 0.5 } else { 0.1 }), 0.0);
        }
    } else {
        fill(rf(r.left, BARRA - 1.0, l.w, BARRA), if luminancia(fundo) < 0.5 { col(0.0, 0.0, 0.0, 0.5) } else { col(0.0, 0.0, 0.0, 0.11) }, 0.0);
    }
    let tc = tinta(fundo);
    let tb = a().cur();
    let (pode_voltar, pode_avancar) = (tb.voltar && !tb.inicio, tb.avancar && !tb.inicio);
    let tem_dl = !a().downloads.is_empty();
    // --- esquerda
    let mut x;
    if liquid() {
        // abrindo/fechando a barra lateral: os semáforos ficam parados (como no Mac), o botão da barra lateral anda
        // entre o lugar dele na barra e na lateral (desenhado por cima do painel, em botoes_lateral_animando) e o
        // Voltar/Avançar desliza junto, sem trocar de lugar de repente no fim
        let animando = anim_rodando("lateral");
        let ab = abertura_lateral(l);
        if !lat_aberta || animando {
            semaforos(25.75, 0.0);
        }
        if animando {
            x = liquido_lerp(95.0 + 63.0 + 8.5, 8.0 + LATERAL_W + 8.0, ab);
        } else if !lat_aberta {
            x = 95.0;
        } else {
            x = r.left + 8.0;
        }
        if !lat_aberta && !animando {
            let c1 = rf(x, 8.0, x + 63.0, 44.0);
            capsula(c1, fundo);
            botao(rf(c1.left + 2.0, 8.0, c1.left + 40.0, 44.0), Acao::Lateral, "", "i16", fundo, true);
            icone_lateral(rf(c1.left + 2.0, 8.0, c1.left + 40.0, 44.0), tc);
            botao(rf(c1.left + 38.0, 8.0, c1.right - 2.0, 44.0), Acao::Grupos, "", "i12", fundo, true);
            chevron(rf(c1.left + 38.0, 8.0, c1.right - 4.0, 44.0), tc, 2, 1.0);
            x = c1.right + 8.5;
        }
        let c2 = rf(x, 8.0, x + 72.5, 44.0);
        capsula(c2, fundo);
        let (bv, ba) = (rf(c2.left + 2.0, 8.0, c2.left + 36.0, 44.0), rf(c2.left + 36.5, 8.0, c2.right - 2.0, 44.0));
        botao(bv, Acao::Voltar, "", "i14", fundo, pode_voltar);
        botao(ba, Acao::Avancar, "", "i14", fundo, pode_avancar);
        let mut cv = tc;
        if !pode_voltar {
            cv.a = 0.3;
        }
        chevron(bv, cv, 0, 1.0);
        let mut ca = tc;
        if !pode_avancar {
            ca.a = 0.3;
        }
        chevron(ba, ca, 1, 1.0);
        linha(c2.left + 36.25, 17.0, c2.left + 36.25, 35.0, tinta2(fundo), 0.6);
        x = c2.right;
    } else {
        if !lat_aberta {
            semaforos(26.0, 0.0);
            x = 78.0;
            let bl = rf(x, 12.0, x + 30.0, 40.0);
            botao(bl, Acao::Lateral, "", "i16", fundo, true);
            icone_lateral(bl, tc);
            let bg = rf(bl.right, 12.0, bl.right + 16.0, 40.0);
            botao(bg, Acao::Grupos, "", "i12", fundo, true);
            chevron(bg, tc, 2, 0.9);
            x = bg.right + 12.0;
        } else {
            x = r.left + 10.0;
        }
        let bv = rf(x, 12.0, x + 30.0, 40.0);
        let ba = rf(bv.right + 4.0, 12.0, bv.right + 34.0, 40.0);
        botao(bv, Acao::Voltar, "", "i14", fundo, pode_voltar);
        botao(ba, Acao::Avancar, "", "i14", fundo, pode_avancar);
        let mut cv = tc;
        if !pode_voltar {
            cv.a = 0.3;
        }
        chevron(bv, cv, 0, 1.0);
        let mut ca = tc;
        if !pode_avancar {
            ca.a = 0.3;
        }
        chevron(ba, ca, 1, 1.0);
        x = ba.right;
    }
    // web app: só voltar/avançar e o nome do site no meio (sem campo, abas nem botões da direita)
    if !a().app_web.is_empty() {
        let tb = a().cur();
        let titulo = if tb.titulo.is_empty() { dados::dominio(&tb.url) } else { tb.titulo.clone() };
        let esq = x + 12.0;
        text(&titulo, tf("aba"), rf(esq.max(l.w * 0.2), 0.0, l.w - esq.max(l.w * 0.2), BARRA), tc);
        if a().cur().carregando {
            let p = rf(esq.max(l.w * 0.2), BARRA - 3.0, l.w - esq.max(l.w * 0.2), BARRA - 1.0);
            fill(p, col(tc.r, tc.g, tc.b, 0.15), 1.0);
        }
        return;
    }
    // --- direita
    let dir_ini;
    if liquid() {
        let passo = 35.5;
        // o botão de Ajustes entra e sai abrindo espaço (a cápsula cresce com uma mola)
        let ke = engrenagem();
        let c3 = rf(l.w - 8.0 - 111.0 - passo * ke, 8.0, l.w - 8.0, 44.0);
        capsula(c3, fundo);
        let x0 = c3.left + 2.0 + passo * ke;
        if ke > 0.02 {
            let bg = rf(c3.left + 2.0, 8.0, x0, 44.0);
            botao(bg, Acao::Ajustes, "\u{E713}", "i14", fundo, true);
        }
        let bs = [rf(x0, 8.0, x0 + passo, 44.0), rf(x0 + passo, 8.0, x0 + 2.0 * passo, 44.0), rf(x0 + 2.0 * passo, 8.0, c3.right - 2.0, 44.0)];
        let tem_pagina = !a().cur().inicio && a().vista == Vista::Pagina;
        botao(bs[0], Acao::Compartilhar, "", "i14", fundo, tem_pagina);
        let mut cs = tc;
        if !tem_pagina {
            cs.a = 0.3;
        }
        icone_compartilhar(bs[0], cs);
        botao(bs[1], Acao::NovaAba, "", "i14", fundo, true);
        icone_mais(bs[1], tc);
        botao(bs[2], Acao::VisaoAbas, "", "i14", fundo, true);
        icone_abas(bs[2], tc);
        dir_ini = if tem_dl {
            let d = rf(c3.left - 44.0, 8.0, c3.left - 8.0, 44.0);
            capsula(d, fundo);
            botao(d, Acao::Downloads, "\u{E896}", "i14", fundo, true);
            progresso_dl(d, tc);
            d.left
        } else {
            c3.left
        };
    } else {
        let bt = rf(l.w - 44.0, 12.0, l.w - 14.0, 40.0);
        let bm = rf(bt.left - 36.0, 12.0, bt.left - 6.0, 40.0);
        let ke = engrenagem();
        let bs = rf(bm.left - 36.0, 12.0, bm.left - 6.0, 40.0);
        let bs = if ke > 0.02 {
            let bg = rf(bs.left, 12.0, bs.right, 40.0);
            let bs2 = rf(bs.left - 36.0 * ke, 12.0, bs.right - 36.0 * ke, 40.0);
            botao(rf(bg.left, bg.top, bg.right, bg.bottom), Acao::Ajustes, "\u{E713}", "i14", fundo, true);
            bs2
        } else {
            bs
        };
        let tem_pagina = !a().cur().inicio && a().vista == Vista::Pagina;
        botao(bs, Acao::Compartilhar, "", "i14", fundo, tem_pagina);
        let mut cs = tc;
        if !tem_pagina {
            cs.a = 0.3;
        }
        icone_compartilhar(bs, cs);
        botao(bm, Acao::NovaAba, "", "i14", fundo, true);
        icone_mais(bm, tc);
        botao(bt, Acao::VisaoAbas, "", "i14", fundo, true);
        icone_abas(bt, tc);
        dir_ini = if tem_dl {
            let d = rf(bs.left - 36.0, 12.0, bs.left - 6.0, 40.0);
            botao(d, Acao::Downloads, "\u{E896}", "i14", fundo, true);
            progresso_dl(d, tc);
            d.left
        } else {
            bs.left
        };
    }
    // --- extensões ligadas: ícones numa cápsula (Tahoe/Golden) ou soltos (Sequoia), à esquerda dos botões da direita
    let mut dir_ini = dir_ini;
    let ocultas = dados::extensoes_ocultas();
    let exts: Vec<usize> = if a().privado { Vec::new() } else { (0..a().extensoes.len()).filter(|i| a().extensoes[*i].ativa && !ocultas.contains(&a().extensoes[*i].id)).take(6).collect() };
    if !exts.is_empty() && l.w > 760.0 {
        let passo = if liquid() { 34.0 } else { 32.0 };
        let largura = exts.len() as f32 * passo + if liquid() { 6.0 } else { 0.0 };
        let cap = if liquid() { rf(dir_ini - 8.0 - largura, 8.0, dir_ini - 8.0, 44.0) } else { rf(dir_ini - 6.0 - largura, 12.0, dir_ini - 6.0, 40.0) };
        if liquid() {
            capsula(cap, fundo);
        }
        for (k, i) in exts.iter().enumerate() {
            let x0 = cap.left + if liquid() { 3.0 } else { 0.0 } + k as f32 * passo;
            let b = rf(x0, cap.top + if liquid() { 2.0 } else { 0.0 }, x0 + passo, cap.bottom - if liquid() { 2.0 } else { 0.0 });
            botao(b, Acao::Extensao(*i), "", "i14", fundo, true);
            let e = &a().extensoes[*i];
            let (id, png) = (e.id.clone(), e.icone.clone());
            let c = centro(&b);
            let ic = rf(c.x - 9.0, c.y - 9.0, c.x + 9.0, c.y + 9.0);
            if crate::escuro() && png.as_ref().is_some_and(|p| crate::extensoes::icone_escuro(p)) {
                fill(inflate(ic, 3.0), col(1.0, 1.0, 1.0, 0.85), 6.0);
            }
            match png.and_then(|p| bitmap((chave_dom(&id), 2), &p)) {
                Some(bm) => desenha_bmp(&bm, ic, 1.0),
                None => glifo("\u{EA86}", "i14", b, tc),
            }
        }
        dir_ini = cap.left;
    }
    // --- campo de endereço (ou, no layout compacto, as abas com o campo na ativa)
    let esq = x + if liquid() { 12.0 } else { 14.0 };
    let dir = dir_ini - if liquid() { 12.0 } else { 14.0 };
    if a().ajustes.layout == "compacto" && a().abas.len() > 1 && a().vista == Vista::Pagina {
        abas_compactas(esq, dir, fundo);
        return;
    }
    let larg_desejada = if liquid() { (l.w * 0.41).clamp(260.0, 700.0) } else { ((l.w - r.left) * 0.5).clamp(260.0, 760.0) };
    let larg = larg_desejada.min(dir - esq).max(120.0);
    let mut cx = l.w / 2.0;
    if cx - larg / 2.0 < esq {
        cx = esq + larg / 2.0;
    }
    if cx + larg / 2.0 > dir {
        cx = dir - larg / 2.0;
    }
    let campo = if liquid() { rf(cx - larg / 2.0, 8.0, cx + larg / 2.0, 44.0) } else { rf(cx - larg / 2.0, 11.0, cx + larg / 2.0, 41.0) };
    // Animações líquidas: o campo cresce numa mola ao focar (até 80 pt, dentro do espaço livre) e volta ao sair
    let campo = if a().editando && crate::liq::ligado() {
        let extra = ((dir - esq) - larg).clamp(0.0, 80.0) / 2.0;
        let mut c = rf(campo.left - extra, campo.top, campo.right + extra, campo.bottom);
        if c.left < esq {
            c = rf(esq, c.top, esq + (c.right - c.left), c.bottom);
        }
        if c.right > dir {
            c = rf(dir - (c.right - c.left), c.top, dir, c.bottom);
        }
        c
    } else {
        campo
    };
    let campo = crate::liq::campo(campo);
    campo_endereco(campo, fundo, golden);
}

#[allow(non_snake_case)]
fn Tahoe_() -> Tema {
    Tema::Tahoe
}

fn progresso_dl(r: RectF, c: Cor) {
    let ativos: Vec<&crate::Download> = a().downloads.iter().filter(|d| d.estado == 0).collect();
    if ativos.is_empty() {
        return;
    }
    let (rec, tot): (i64, i64) = ativos.iter().fold((0, 0), |s, d| (s.0 + d.recebido, s.1 + d.total.max(1)));
    let p = (rec as f32 / tot.max(1) as f32).clamp(0.0, 1.0);
    let y = r.bottom - 9.0;
    let (x0, x1) = (r.left + 8.0, r.right - 8.0);
    fill(rf(x0, y, x1, y + 2.0), col(c.r, c.g, c.b, 0.2), 1.0);
    fill(rf(x0, y, x0 + (x1 - x0) * p, y + 2.0), azul(), 1.0);
}

fn campo_endereco(campo: RectF, fundo: Cor, golden: bool) {
    let e = luminancia(fundo) < 0.5;
    let rad = if liquid() { (campo.bottom - campo.top) / 2.0 } else { 8.0 };
    // janela privada: o campo fica escuro com texto branco
    let privado = a().privado;
    let cor_fundo_campo;
    if privado {
        cor_fundo_campo = rgb(62, 62, 66, 1.0);
        if liquid() {
            sombra(campo, rad, 1.0);
        }
        fill(campo, cor_fundo_campo, rad);
        if a().tema == Tema::Tahoe {
            aro_vidro(campo, rad, true, 0.8);
        }
    } else if liquid() {
        capsula(campo, fundo);
        cor_fundo_campo = if a().tema == Tema::Tahoe {
            if e { mistura(fundo, rgb(255, 255, 255, 1.0), 0.13) } else { mistura(fundo, rgb(255, 255, 255, 1.0), 0.85) }
        } else if e {
            mistura(fundo, rgb(255, 255, 255, 1.0), 0.08)
        } else {
            mistura(fundo, rgb(255, 255, 255, 1.0), 0.55)
        };
    } else {
        cor_fundo_campo = if e { mistura(fundo, rgb(255, 255, 255, 1.0), 0.12) } else { mistura(fundo, rgb(0, 0, 0, 1.0), 0.065) };
        fill(campo, cor_fundo_campo, rad);
    }
    *COR_CAMPO.get() = cor_fundo_campo;
    *RET_CAMPO.get() = campo;
    let tc = if privado { rgb(245, 245, 247, 1.0) } else { tinta(fundo) };
    let t2 = if privado { rgb(255, 255, 255, 0.55) } else { tinta2(fundo) };
    let (txt, vazio) = texto_do_campo();
    let tb_carregando = a().cur().carregando && !a().cur().inicio;
    hit(campo, crate::Acao::Endereco);
    if a().editando {
        // em foco: a lupa à esquerda e o endereço inteiro, desenhado aqui
        icone_lupa(rf(campo.left + 10.0, campo.top, campo.left + 30.0, campo.bottom), t2);
        desenhar_campo_aberto(tc);
        return;
    }
    if vazio {
        // "Buscar ou digitar o nome do site": no Golden Gate com o campo vazio a lupa fica à esquerda (foco) ou
        // centrada com o texto (Visão Geral)
        let ph = t("Search or enter website name");
        let f = tf("campo");
        let tw = text_w(f, &ph);
        let centralizado = a().vista == Vista::VisaoAbas || !golden;
        let x_txt = if centralizado { (campo.left + campo.right) / 2.0 - (tw + 22.0) / 2.0 + 22.0 } else { campo.left + 36.0 };
        let lupa = rf(x_txt - 24.0, campo.top, x_txt - 4.0, campo.bottom);
        icone_lupa(lupa, t2);
        text(&ph, tf("campoL"), rf(x_txt, campo.top, campo.right - 12.0, campo.bottom), t2);
        if privado {
            text(&t("Private"), tf("campoL"), rf(campo.right - 70.0, campo.top, campo.right - 10.0, campo.bottom), rgb(255, 255, 255, 0.7));
        }
    } else {
        let bm = rf(campo.left + 6.0, campo.top, campo.left + 34.0, campo.bottom);
        // o menu da página: no Sequoia fica um botãozinho à esquerda; com Leitor ligado, fica azul
        let leitor = a().cur().leitor;
        if quente(&bm) {
            fill(inflate(bm, -4.0), if e || privado { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.07) }, 6.0);
        }
        icone_menu_pagina(bm, if leitor { azul() } else { tc });
        hit(bm, Acao::MenuPagina);
        let br_ = rf(campo.right - 32.0, campo.top, campo.right - 6.0, campo.bottom);
        if quente(&br_) {
            fill(inflate(br_, -4.0), if e || privado { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.07) }, 6.0);
        }
        if tb_carregando {
            glifo("\u{E711}", "i11", br_, tc);
        } else {
            icone_recarregar(br_, tc);
        }
        hit(br_, Acao::Recarregar);
        // pop-up bloqueado: o ícone no campo (clicar abre a janela)
        if !a().popup_bloqueado.is_empty() {
            let pb = rf(br_.left - 50.0, (campo.top + campo.bottom) / 2.0 - 9.0, br_.left - 30.0, (campo.top + campo.bottom) / 2.0 + 9.0);
            glifo("\u{E8A7}", "i12", pb, rgb(255, 149, 0, 1.0));
            hit(pb, Acao::AbrirPopup);
        }
        // a aba toca som: o alto-falante à direita no campo (clicar deixa muda)
        let at = a().atual;
        if a().abas[at].som || a().abas[at].mudo {
            alto_falante(rf(br_.left - 24.0, (campo.top + campo.bottom) / 2.0 - 9.0, br_.left - 4.0, (campo.top + campo.bottom) / 2.0 + 9.0), at, tc);
        }
        let f = tf("campo");
        let zona = rf(campo.left + 36.0, campo.top, campo.right - 34.0, campo.bottom);
        // https: cadeado discreto antes do domínio (como o Safari, só quando não é seguro aparece o aviso)
        let url = a().cur().url.clone();
        let seguro = url.starts_with("https://");
        let tw = text_w(f, &txt).min(zona.right - zona.left - 20.0);
        let cx = (zona.left + zona.right) / 2.0;
        if !seguro && url.starts_with("http://") {
            let aviso = t("Not Secure");
            let aw = text_w(f, &aviso) + 8.0;
            text(&aviso, tf("campoL"), rf(cx - (tw + aw) / 2.0, campo.top, cx - (tw + aw) / 2.0 + aw, campo.bottom), rgb(220, 60, 50, 1.0));
            text(&txt, tf("campoL"), rf(cx - (tw + aw) / 2.0 + aw, campo.top, zona.right, campo.bottom), tc);
        } else {
            text(&txt, f, zona, tc);
        }
        // progresso do carregamento: a linha azul embaixo do campo
        if tb_carregando {
            let y = campo.bottom - 2.0;
            push_clip(rf(campo.left + rad / 2.0, y, campo.right - rad / 2.0, campo.bottom));
            let fase = (unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() } % 1600) as f32 / 1600.0;
            let w_ = campo.right - campo.left;
            fill(rf(campo.left, y, campo.left + w_ * (0.3 + 0.6 * fase), campo.bottom), azul(), 0.0);
            pop_clip();
            unsafe {
                let _ = comum::windows::Win32::UI::WindowsAndMessaging::SetTimer(a().hwnd, 3, 120, None);
            }
        }
    }
}

fn abas_compactas(esq: f32, dir: f32, fundo: Cor) {
    // a aba ativa é o próprio campo; as outras ficam ao lado como pílulas com ícone e título
    let n = a().abas.len();
    let atual = a().atual;
    let outras = (n - 1) as f32;
    let largura = dir - esq;
    let w_outra = ((largura * 0.45) / outras).clamp(36.0, 170.0);
    let w_ativa = (largura - w_outra * outras - 6.0 * outras).max(160.0);
    let mut x = esq;
    for i in 0..n {
        let w_ = if i == atual { w_ativa } else if a().abas[i].fixada { 36.0 } else { w_outra };
        let r = if liquid() { rf(x, 8.0, x + w_, 44.0) } else { rf(x, 11.0, x + w_, 41.0) };
        if i == atual {
            campo_endereco(r, fundo, a().tema == Tema::Golden);
        } else {
            if quente(&r) {
                fill(r, if luminancia(fundo) < 0.5 { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.05) }, if liquid() { 18.0 } else { 8.0 });
            }
            let tbx = &a().abas[i];
            let (url, id, titulo) = (tbx.url.clone(), tbx.id, if tbx.inicio { t("Start Page") } else { tbx.titulo.clone() });
            let ic = rf(r.left + 8.0, r.top + (r.bottom - r.top) / 2.0 - 8.0, r.left + 24.0, r.top + (r.bottom - r.top) / 2.0 + 8.0);
            if let Some(b) = icone_do_site(&url, Some(id)) {
                desenha_bmp(&b, ic, 1.0);
            } else {
                glifo("\u{E774}", "i12", ic, tinta2(fundo));
            }
            if w_ > 60.0 && !a().abas[i].fixada {
                text(&titulo, tf("abaL"), rf(ic.right + 6.0, r.top, r.right - 8.0, r.bottom), tinta(fundo));
            }
            hit(r, Acao::Aba(i));
        }
        x += w_ + 6.0;
    }
}

// ------------------------------------------------------------------ barra de abas (layout separado)
fn barra_abas(l: &Layout) {
    let r = l.abas;
    if r.bottom <= r.top {
        // a barra de abas sumiu (sobrou 1 aba): a prévia que estava aberta some junto
        esconder_previa();
        return;
    }
    push_clip(r);
    barra_abas_dentro(l);
    pop_clip();
    previa_aba();
}
fn barra_abas_dentro(l: &Layout) {
    let r = l.abas;
    let fundo = cor_barra();
    let e = luminancia(fundo) < 0.5;
    let n = a().abas.len();
    let atual = a().atual;
    match a().tema {
        Tema::Sequoia => {
            // trilho mais escuro; a aba ativa tem a cor da barra; fios entre as inativas
            fill(r, mistura(fundo, if e { rgb(0, 0, 0, 1.0) } else { rgb(0, 0, 0, 1.0) }, if e { 0.28 } else { 0.075 }), 0.0);
            fill(rf(r.left, r.bottom - 1.0, r.right, r.bottom), col(0.0, 0.0, 0.0, if e { 0.5 } else { 0.12 }), 0.0);
            let mais = rf(r.right - 30.0, r.top, r.right, r.bottom);
            let pos = posicoes_abas(r.left, mais.left);
            for i in 0..n {
                let (x, w_) = pos[i];
                let ab = rf(x, r.top, x + w_, r.bottom - 1.0);
                if i == atual {
                    fill(rf(ab.left, ab.top, ab.right, ab.bottom + 1.0), fundo, 0.0);
                } else {
                    if quente(&ab) {
                        fill(ab, col(0.0, 0.0, 0.0, if e { 0.12 } else { 0.035 }), 0.0);
                    }
                    if i + 1 != atual && i + 1 < n {
                        fill(rf(ab.right - 1.0, ab.top + 7.0, ab.right, ab.bottom - 6.0), col(0.0, 0.0, 0.0, if e { 0.5 } else { 0.13 }), 0.0);
                    }
                }
                conteudo_aba(i, ab, fundo, i == atual);
            }
            botao(inflate(mais, -3.0), Acao::NovaAba, "", "i12", fundo, true);
            let p = centro(&mais);
            let tc = tinta2(fundo);
            linha(p.x - 5.0, p.y, p.x + 5.0, p.y, tc, 1.2);
            linha(p.x, p.y - 5.0, p.x, p.y + 5.0, tc, 1.2);
        }
        _ => {
            // Safari 26: pílulas afundadas numa canaleta; a ativa se destaca
            fill(r, fundo, 0.0);
            let canal = rf(r.left + 8.0, r.top + 3.0, r.right - 8.0, r.bottom - 7.0);
            let rad = (canal.bottom - canal.top) / 2.0;
            fill(canal, if e { col(0.0, 0.0, 0.0, 0.28) } else { col(0.0, 0.0, 0.0, 0.055) }, rad);
            let pos = posicoes_abas(canal.left + 2.0, canal.right - 2.0);
            // Animações líquidas: as abas andam e abrem espaço numa mola; a ativa é a gota da TabBar do rust-glass
            let dt = crate::liq::abas_inicio();
            for i in 0..n {
                let (x, w_) = pos[i];
                let alvo = rf(x + 1.0, canal.top + 2.0, x + w_ - 1.0, canal.bottom - 2.0);
                let ab = crate::liq::aba(a().abas[i].id, alvo, dt);
                let rr_ = (ab.bottom - ab.top) / 2.0;
                if i == atual {
                    let branco = if e { mistura(fundo, rgb(255, 255, 255, 1.0), 0.16) } else { rgb(255, 255, 255, 1.0) };
                    if let Some((g, lift)) = crate::liq::gota(ab, a().arrastando == Some(i), dt) {
                        // parada é a pílula clara; levantada (arrastando) some no vidro da lente, desenhada no fim
                        let k = (1.0 - lift * 1.5).max(0.0);
                        let gr = (g.bottom - g.top) / 2.0;
                        sombra(g, gr, k);
                        fill(g, Cor { a: branco.a * k, ..branco }, gr);
                        aro_vidro(g, gr, e, 0.9 * k);
                    } else {
                        sombra(ab, rr_, 1.0);
                        fill(ab, branco, rr_);
                        if a().tema == Tema::Tahoe {
                            // a aba ativa é uma gota de vidro dentro da canaleta
                            aro_vidro(ab, rr_, e, 0.9);
                        }
                    }
                } else {
                    if quente(&ab) {
                        fill(ab, col(0.0, 0.0, 0.0, if e { 0.15 } else { 0.04 }), rr_);
                    }
                    if i + 1 != atual && i + 1 < n {
                        fill(rf(ab.right + 0.5, ab.top + 6.0, ab.right + 1.0, ab.bottom - 6.0), col(0.0, 0.0, 0.0, if e { 0.4 } else { 0.12 }), 0.0);
                    }
                }
                conteudo_aba(i, ab, fundo, i == atual);
            }
            let vivas: Vec<u32> = a().abas.iter().map(|t| t.id).collect();
            crate::liq::abas_fim(&vivas);
            // a gota levantada vira lente (presa na barra de abas); o título da aba vai nítido por cima, como os rótulos
            // dentro da gota do rust-glass
            if let Some(gr) = crate::liq::lente_da_gota(e, rf(r.left, r.top, r.right, r.bottom)) {
                if atual < n {
                    conteudo_aba(atual, gr, fundo, true);
                }
            }
        }
    }
}
/// as posições das abas na barra: as fixadas são quadradinhas (só o ícone), as outras dividem o resto
fn posicoes_abas(x0: f32, x1: f32) -> Vec<(f32, f32)> {
    let n = a().abas.len();
    let fix = a().abas.iter().filter(|t| t.fixada).count();
    const W_FIX: f32 = 42.0;
    // muitas abas: cada uma tem pelo menos 110 pt e a barra rola (rodinha ou a aba ativa sempre à vista)
    const W_MIN: f32 = 110.0;
    let resto = ((x1 - x0) - fix as f32 * W_FIX).max(0.0);
    let mut w_comum = if n > fix { resto / (n - fix) as f32 } else { 0.0 };
    let mut desloc = 0.0;
    if w_comum < W_MIN && n > fix {
        w_comum = W_MIN;
        let total = fix as f32 * W_FIX + (n - fix) as f32 * W_MIN;
        let max_rol = (total - (x1 - x0)).max(0.0);
        // a aba ativa entra na vista
        let atual = a().atual;
        if atual >= fix {
            let ax = fix as f32 * W_FIX + (atual - fix) as f32 * W_MIN;
            let r = &mut a().rolagem_abas;
            if ax < *r + fix as f32 * W_FIX {
                *r = (ax - fix as f32 * W_FIX).max(0.0);
            } else if ax + W_MIN > *r + (x1 - x0) {
                *r = ax + W_MIN - (x1 - x0);
            }
        }
        a().rolagem_abas = a().rolagem_abas.clamp(0.0, max_rol);
        desloc = a().rolagem_abas;
    } else {
        a().rolagem_abas = 0.0;
    }
    let mut x = x0 - desloc;
    a().abas
        .iter()
        .map(|t| {
            let w_ = if t.fixada { W_FIX } else { w_comum };
            let r = if t.fixada { (x + desloc, w_) } else { (x, w_) };
            x += w_;
            r
        })
        .collect()
}

/// o alto-falante (aba tocando som; riscado quando muda): clicar deixa muda
fn alto_falante(r: RectF, i: usize, c: Cor) {
    let mudo = a().abas[i].mudo;
    if quente(&r) {
        fill(inflate(r, -1.0), col(c.r, c.g, c.b, 0.12), 4.0);
    }
    glifo(if mudo { "\u{E74F}" } else { "\u{E767}" }, "i11", r, if mudo { col(c.r, c.g, c.b, 0.6) } else { azul() });
    hit(r, Acao::Som(i));
}

fn conteudo_aba(i: usize, ab: RectF, fundo: Cor, ativa: bool) {
    // Containers: uma faixa na cor do container embaixo da aba
    if let Some(c) = crate::cor_container(&a().abas[i].container) {
        fill(rf(ab.left + 10.0, ab.bottom - 3.0, ab.right - 10.0, ab.bottom - 1.0), c, 1.0);
    }
    // Economia de memória: a aba suspensa fica mais apagada
    if a().abas[i].suspensa && !ativa {
        fill(ab, col(fundo.r, fundo.g, fundo.b, 0.35), 0.0);
    }
    if a().abas[i].fixada {
        // fixada: só o ícone do site, centrado
        let (url, id) = (a().abas[i].url.clone(), a().abas[i].id);
        let cy = (ab.top + ab.bottom) / 2.0;
        let cx = (ab.left + ab.right) / 2.0;
        let ic = rf(cx - 8.0, cy - 8.0, cx + 8.0, cy + 8.0);
        if let Some(b) = icone_do_site(&url, Some(id)) {
            desenha_bmp(&b, ic, if ativa { 1.0 } else { 0.85 });
        } else {
            let d = dados::dominio(&url);
            let letra: String = d.trim_start_matches("www.").chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
            fill(ic, mistura(fundo, tinta(fundo), 0.35), 4.0);
            text(&letra, tf("abaB"), ic, fundo);
        }
        if a().abas[i].som || a().abas[i].mudo {
            fill(rf(ab.right - 9.0, ab.top + 4.0, ab.right - 4.0, ab.top + 9.0), azul(), 2.5);
        }
        hit(ab, Acao::Aba(i));
        return;
    }
    let tb = &a().abas[i];
    let (url, id) = (tb.url.clone(), tb.id);
    let titulo = if tb.inicio { t("Start Page") } else if tb.titulo.is_empty() { dados::dominio(&tb.url) } else { tb.titulo.clone() };
    let mut tc = tinta(fundo);
    if !ativa {
        tc.a = 0.75;
    }
    let f = tf(if ativa { "abaB" } else { "aba" });
    let tw = text_w(f, &titulo).min(ab.right - ab.left - 56.0);
    let cx = (ab.left + ab.right) / 2.0;
    let ic = rf(cx - tw / 2.0 - 22.0, (ab.top + ab.bottom) / 2.0 - 8.0, cx - tw / 2.0 - 6.0, (ab.top + ab.bottom) / 2.0 + 8.0);
    if ab.right - ab.left > 70.0 {
        if let Some(b) = icone_do_site(&url, Some(id)) {
            desenha_bmp(&b, ic, 1.0);
        } else if !a().abas[i].inicio {
            glifo("\u{E774}", "i12", ic, tinta2(fundo));
        }
    }
    text(&titulo, f, rf(ab.left + 26.0, ab.top, ab.right - 26.0, ab.bottom), tc);
    hit(ab, Acao::Aba(i));
    if (a().abas[i].som || a().abas[i].mudo) && ab.right - ab.left > 70.0 {
        let cy = (ab.top + ab.bottom) / 2.0;
        alto_falante(rf(ab.right - 24.0, cy - 8.0, ab.right - 6.0, cy + 8.0), i, tinta(fundo));
    }
    // o x de fechar aparece no hover, à esquerda (como no Safari)
    if quente(&ab) || (ativa && a().abas.len() > 1 && !liquid()) {
        let x = rf(ab.left + 6.0, (ab.top + ab.bottom) / 2.0 - 8.0, ab.left + 22.0, (ab.top + ab.bottom) / 2.0 + 8.0);
        if quente(&ab) {
            if quente(&x) {
                fill(x, col(0.0, 0.0, 0.0, if luminancia(fundo) < 0.5 { 0.0 } else { 0.08 }), 4.0);
            }
            glifo("\u{E711}", "i11", x, tinta2(fundo));
            hit(x, Acao::FecharAba(i));
        }
    }
}

fn barra_favoritos(l: &Layout) {
    let r = l.favs;
    if r.bottom <= r.top {
        return;
    }
    let fundo = cor_barra();
    fill(r, fundo, 0.0);
    fill(rf(r.left, r.bottom - 0.5, r.right, r.bottom), col(0.0, 0.0, 0.0, 0.1), 0.0);
    let mut x = r.left + 12.0;
    let favs = a().favoritos.clone();
    let mut botoes: Vec<(String, Acao, bool)> = favs.iter().enumerate().filter(|(_, f)| f.pasta.is_empty()).map(|(i, f)| (f.titulo.clone(), Acao::Link(4, i), false)).collect();
    for (k, pn) in dados::pastas(&favs).into_iter().enumerate() {
        botoes.push((pn, Acao::Pasta(k), true));
    }
    for (titulo, ac, pasta) in botoes {
        let tw = text_w(tf("aba"), &titulo).min(150.0) + if pasta { 30.0 } else { 16.0 };
        if x + tw > r.right - 8.0 {
            break;
        }
        let b = rf(x, r.top + 3.0, x + tw, r.bottom - 4.0);
        if quente(&b) {
            fill(b, col(0.0, 0.0, 0.0, 0.07), 5.0);
        }
        if pasta {
            text(&titulo, tf("aba"), rf(b.left, b.top, b.right - 14.0, b.bottom), tinta(fundo));
            chevron(rf(b.right - 16.0, b.top, b.right - 4.0, b.bottom), tinta2(fundo), 2, 0.6);
        } else {
            text(&titulo, tf("aba"), b, tinta(fundo));
        }
        hit(b, ac);
        x += tw + 4.0;
    }
}

/// numa página de extensão da Chrome Web Store: "Esta extensão funciona no Safari. [Adicionar ao Safari]"
fn faixa_loja(l: &Layout) {
    let r = l.loja;
    if r.bottom <= r.top {
        return;
    }
    let fundo = cor_barra();
    let e = luminancia(fundo) < 0.5;
    fill(r, if e { rgb(40, 52, 72, 1.0) } else { rgb(232, 241, 254, 1.0) }, 0.0);
    fill(rf(r.left, r.bottom - 0.5, r.right, r.bottom), col(0.0, 0.0, 0.0, 0.14), 0.0);
    let id = crate::extensoes::id_da_loja(&a().cur().url).unwrap_or_default();
    let instalada = crate::extensoes::ids_instalados().contains(&id);
    let baixando = a().instalando.contains(&id);
    let tc = texto_c();
    glifo("\u{EA86}", "i16", rf(r.left + 14.0, r.top, r.left + 40.0, r.bottom), azul());
    let msg = if !a().aviso_ext.is_empty() {
        a().aviso_ext.clone()
    } else if instalada {
        t("This extension is installed in Safari.")
    } else {
        t("This Chrome extension also works in Safari.")
    };
    text(&msg, tf("corpo"), rf(r.left + 46.0, r.top, r.right - 200.0, r.bottom), tc);
    let rot = if baixando { t("Adding…") } else if instalada { t("Manage…") } else { t("Add to Safari") };
    let tw = text_w(tf("corpoC"), &rot) + 28.0;
    let b = rf(r.right - 14.0 - tw, r.top + 8.0, r.right - 14.0, r.bottom - 8.0);
    let rad = if liquid() { (b.bottom - b.top) / 2.0 } else { 6.0 };
    fill(b, if baixando { col(0.0, 0.0, 0.0, 0.15) } else if instalada { if e { rgb(70, 70, 74, 1.0) } else { rgb(255, 255, 255, 1.0) } } else { azul() }, rad);
    text(&rot, tf("corpoC"), b, if instalada || baixando { tc } else { rgb(255, 255, 255, 1.0) });
    if !baixando {
        hit(b, if instalada { Acao::Ajuste(27) } else { Acao::InstalarExt });
    }
}

/// a faixa da tradução: o idioma da página e os botões (Traduzir / Mostrar Original) e o X
fn faixa_traducao(l: &Layout) {
    let r = l.traducao;
    if r.bottom <= r.top {
        return;
    }
    let fundo = cor_barra();
    let e = luminancia(fundo) < 0.5;
    fill(r, mistura(fundo, rgb(0, 0, 0, 1.0), if e { 0.15 } else { 0.03 }), 0.0);
    fill(rf(r.left, r.bottom - 0.5, r.right, r.bottom), col(0.0, 0.0, 0.0, 0.14), 0.0);
    let tc = tinta(fundo);
    let tb = a().cur();
    let (estado, idioma) = (tb.traducao, tb.idioma.clone());
    glifo("\u{E8C1}", "i16", rf(r.left + 12.0, r.top, r.left + 38.0, r.bottom), azul());
    let destino = crate::traducao::nome_do_idioma(&comum::idioma::code().to_ascii_lowercase());
    let msg = match estado {
        crate::traducao::TRADUZINDO => t("Translating…"),
        crate::traducao::TRADUZIDA => t("Translated to %").replace('%', &destino),
        _ if !idioma.is_empty() => t("This page is in %.").replace('%', &crate::traducao::nome_do_idioma(&idioma)),
        _ => String::new(),
    };
    text(&msg, tf("corpo"), rf(r.left + 44.0, r.top, r.right - 260.0, r.bottom), tc);
    let fechar = rf(r.right - 34.0, r.top + 7.0, r.right - 10.0, r.bottom - 7.0);
    botao(fechar, Acao::FecharTraducao, "\u{E711}", "i11", fundo, true);
    if estado == crate::traducao::TRADUZINDO {
        return;
    }
    let (rot, ac) = if estado == crate::traducao::TRADUZIDA { (t("Show Original"), Acao::MostrarOriginal) } else { (t("Translate to %").replace('%', &destino), Acao::Traduzir) };
    let tw = text_w(tf("corpoC"), &rot) + 28.0;
    let b = rf(fechar.left - 8.0 - tw, r.top + 7.0, fechar.left - 8.0, r.bottom - 7.0);
    let rad = if liquid() { (b.bottom - b.top) / 2.0 } else { 6.0 };
    // "Mostrar Original" é vidro (com as animações líquidas); "Traduzir" fica na cor de destaque
    if !(estado == crate::traducao::TRADUZIDA && crate::liq::botao(b, rad, e)) {
        fill(b, if estado == crate::traducao::TRADUZIDA { if e { rgb(70, 70, 74, 1.0) } else { rgb(255, 255, 255, 1.0) } } else { azul() }, rad);
    }
    text(&rot, tf("corpoC"), b, if estado == crate::traducao::TRADUZIDA { tc } else { rgb(255, 255, 255, 1.0) });
    hit(b, ac);
}

/// a foto da aba (a miniatura que a Visão de Abas usa) cobrindo `r`, com o canto `raio`
fn foto_da_aba(id: u32, r: RectF, raio: f32) {
    let mini = a().aba(id).and_then(|t| t.miniatura.clone());
    sombra(r, raio.max(1.0), 2.0);
    unsafe {
        let Ok(g) = d2d().CreateRoundedRectangleGeometry(&rr(r, raio, raio)) else { return };
        let lp = D2D1_LAYER_PARAMETERS { contentBounds: r, geometricMask: std::mem::ManuallyDrop::new(g.cast().ok()), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: comum::windows::Foundation::Numerics::Matrix3x2::identity(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
        rt().PushLayer(&lp, None);
        match mini.and_then(|png| bitmap((id, 1), &png)) {
            Some(b) => desenha_bmp_cobre(&b, r),
            None => fill(r, fundo_pagina(), 0.0),
        }
        rt().PopLayer();
        let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
    }
}

/// a Tela dividida: o vão entre as duas páginas, com uma alça no meio
fn divisoria(l: &Layout) {
    if a().vista != Vista::Pagina || a().dividida.is_none() {
        return;
    }
    let (p1, p2) = crate::areas_divididas(l.pagina);
    let Some(p2) = p2 else { return };
    let x = if p2.left > p1.right { (p1.right + p2.left) / 2.0 } else { (p2.right + p1.left) / 2.0 };
    let e = crate::escuro();
    fill(rf(x - 3.0, l.pagina.top, x + 3.0, l.pagina.bottom), fundo_pagina(), 0.0);
    let cy = (l.pagina.top + l.pagina.bottom) / 2.0;
    fill(rf(x - 1.5, cy - 18.0, x + 1.5, cy + 18.0), if e { col(1.0, 1.0, 1.0, 0.35) } else { col(0.0, 0.0, 0.0, 0.25) }, 1.5);
    // a aba ativa (a que a barra mostra) ganha um fio de destaque em cima
    fill(rf(p1.left, p1.top, p1.right, p1.top + 2.0), azul(), 0.0);
}

/// onde o painel de vidro está (o buraco da janela do motor sem a foto)
static RET_SOBRE: Global<RectF> = Global::new(rf(0.0, 0.0, 0.0, 0.0));
pub fn ret_sobre() -> RectF {
    *RET_SOBRE.get()
}
/// os painéis de vidro sobre a página (QR, Resumo, Gerenciador de Tarefas): THICK do rust-glass saindo do campo de
/// endereço (Surgir); clicar fora fecha
fn painel_sobre(l: &Layout) {
    let Some(s) = a().sobre.clone() else {
        crate::liq::esquecer("sobre");
        return;
    };
    let campo = *RET_CAMPO.get();
    let e = crate::escuro();
    let tc = texto_c();
    let (w, h) = match &s {
        crate::extras::Sobre::Qr(..) => (300.0f32, 360.0f32),
        crate::extras::Sobre::Resumindo(..) => (420.0, 130.0),
        crate::extras::Sobre::Resumo(_, f, _) => (560.0, (110.0 + f.iter().map(|x| 20.0 * ((text_w(tf("wrap"), x) / 500.0).ceil().max(1.0)) + 10.0).sum::<f32>()).min(l.h - campo.bottom - 30.0)),
        crate::extras::Sobre::Tarefas(v) => (580.0, (96.0 + v.len().min(14) as f32 * 30.0).min(l.h - campo.bottom - 30.0)),
    };
    let w = w.min(l.w - 16.0);
    let x0 = ((campo.left + campo.right) / 2.0 - w / 2.0).clamp(8.0, (l.w - w - 8.0).max(8.0));
    let cheio = rf(x0, campo.bottom + 8.0, x0 + w, campo.bottom + 8.0 + h);
    let mudou = *RET_SOBRE.get() != cheio;
    *RET_SOBRE.get() = cheio;
    if mudou && a().sobre_sem_foto {
        crate::recortar_paginas();
    }
    // clicar fora fecha (o painel inteiro segura os cliques dele)
    hit(rf(0.0, 0.0, l.w, l.h), Acao::FecharSobre);
    hit(cheio, Acao::Nada);
    let fundo = if e { rgb(44, 44, 46, 0.98) } else { rgb(250, 250, 252, 0.98) };
    let (forma, raio, mostrar) = match crate::liq::surgir("sobre", true, campo, cheio) {
        Some(q) => {
            if !crate::liq::corpo_popup(&q, e) {
                fill(q.shape, fundo, q.raio);
            }
            (q.shape, q.raio, q.show)
        }
        None => {
            sombra(cheio, 16.0, 2.0);
            fill(cheio, fundo, 16.0);
            (cheio, 16.0, 1.0)
        }
    };
    stroke_rect(inflate(forma, -0.5), if e { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.1) }, raio - 0.5, 1.0);
    push_clip(forma);
    crate::liq::camada_inicio(mostrar);
    match &s {
        crate::extras::Sobre::Qr(url, m) => {
            text(&t("Scan to open this page on your phone"), tf("corpoB"), rf(cheio.left + 16.0, cheio.top + 14.0, cheio.right - 16.0, cheio.top + 36.0), tc);
            // o código em quadradinhos pretos num cartão branco (com a margem de 4 módulos que os leitores pedem)
            let n = m.len() as f32;
            let lado = 236.0;
            let cartao = rf((cheio.left + cheio.right) / 2.0 - lado / 2.0, cheio.top + 48.0, (cheio.left + cheio.right) / 2.0 + lado / 2.0, cheio.top + 48.0 + lado);
            fill(cartao, rgb(255, 255, 255, 1.0), 12.0);
            let k = (lado - 24.0) / n;
            for (y, linha) in m.iter().enumerate() {
                for (x, escuro) in linha.iter().enumerate() {
                    if *escuro {
                        let (px, py) = (cartao.left + 12.0 + x as f32 * k, cartao.top + 12.0 + y as f32 * k);
                        fill(rf(px, py, px + k + 0.3, py + k + 0.3), rgb(0, 0, 0, 1.0), 0.0);
                    }
                }
            }
            text(&dados::dominio(url), tf("corpo"), rf(cheio.left + 16.0, cartao.bottom + 12.0, cheio.right - 16.0, cartao.bottom + 34.0), cinza_c());
        }
        crate::extras::Sobre::Resumindo(titulo, servico) => {
            glifo("\u{E8BD}", "i16", rf(cheio.left + 16.0, cheio.top + 14.0, cheio.left + 40.0, cheio.top + 38.0), azul());
            text(&t("Summary"), tf("corpoB"), rf(cheio.left + 46.0, cheio.top + 14.0, cheio.right - 16.0, cheio.top + 38.0), tc);
            text(titulo, tf("corpo"), rf(cheio.left + 46.0, cheio.top + 36.0, cheio.right - 16.0, cheio.top + 56.0), cinza_c());
            // os três pontinhos andando enquanto o serviço responde
            let fase = (crate::tick() / 300) % 4;
            let pontos = ".".repeat(fase as usize);
            text(&format!("{} {servico}{pontos}", t("Summarizing with")), tf("corpo"), rf(cheio.left + 46.0, cheio.top + 70.0, cheio.right - 16.0, cheio.top + 92.0), tc);
            text(&t("Close the panel to cancel."), tf("peq"), rf(cheio.left + 46.0, cheio.top + 94.0, cheio.right - 16.0, cheio.top + 112.0), cinza_c());
            animar("resumindo", 400);
        }
        crate::extras::Sobre::Resumo(titulo, frases, origem) => {
            glifo("\u{E8BD}", "i16", rf(cheio.left + 16.0, cheio.top + 14.0, cheio.left + 40.0, cheio.top + 38.0), azul());
            text(&t("Summary"), tf("corpoB"), rf(cheio.left + 46.0, cheio.top + 14.0, cheio.right - 16.0, cheio.top + 38.0), tc);
            text(titulo, tf("corpo"), rf(cheio.left + 46.0, cheio.top + 36.0, cheio.right - 16.0, cheio.top + 56.0), cinza_c());
            let mut y = cheio.top + 66.0;
            for f in frases {
                let alt = 20.0 * ((text_w(tf("wrap"), f) / 500.0).ceil().max(1.0));
                fill(rf(cheio.left + 20.0, y + 7.0, cheio.left + 24.0, y + 11.0), azul(), 2.0);
                text(f, tf("wrap"), rf(cheio.left + 34.0, y, cheio.right - 20.0, y + alt), tc);
                y += alt + 10.0;
            }
            let b = rf(cheio.right - 16.0 - 90.0, cheio.bottom - 40.0, cheio.right - 16.0, cheio.bottom - 14.0);
            if !crate::liq::botao(b, 13.0, e) {
                fill(b, if e { rgb(70, 70, 74, 1.0) } else { rgb(236, 236, 240, 1.0) }, 13.0);
            }
            text(&t("Copy"), tf("corpoC"), b, tc);
            hit(b, Acao::CopiarResumo);
            let rodape = if origem.is_empty() { t("Made on this computer from the page's own sentences.") } else { origem.trim_start_matches('!').to_string() };
            text(&rodape, tf("peqC"), rf(cheio.left + 16.0, cheio.bottom - 40.0, b.left - 8.0, cheio.bottom - 14.0), cinza_c());
        }
        crate::extras::Sobre::Tarefas(v) => {
            text(&t("Browser Task Manager"), tf("corpoB"), rf(cheio.left + 16.0, cheio.top + 14.0, cheio.right - 16.0, cheio.top + 38.0), tc);
            let total: f64 = v.iter().map(|p| p.mb).sum();
            text(&format!("{} {:.0} MB", t("Total memory:"), total), tf("corpo"), rf(cheio.left + 16.0, cheio.top + 36.0, cheio.right - 16.0, cheio.top + 56.0), cinza_c());
            let mut y = cheio.top + 66.0;
            for p in v.iter().take(14) {
                let r = rf(cheio.left + 10.0, y, cheio.right - 10.0, y + 28.0);
                if quente(&r) {
                    fill(r, if e { col(1.0, 1.0, 1.0, 0.06) } else { col(0.0, 0.0, 0.0, 0.04) }, 7.0);
                }
                text(&p.tipo, tf("corpo"), rf(r.left + 8.0, r.top, r.left + 120.0, r.bottom), cinza_c());
                text(&p.nome, tf("corpo"), rf(r.left + 124.0, r.top, r.right - 200.0, r.bottom), tc);
                text(&format!("{:.0} MB", p.mb), tf("corpoR"), rf(r.right - 196.0, r.top, r.right - 110.0, r.bottom), tc);
                if p.pode_encerrar {
                    let b = rf(r.right - 100.0, r.top + 2.0, r.right - 4.0, r.bottom - 2.0);
                    if !crate::liq::botao(b, 12.0, e) {
                        fill(b, if e { rgb(70, 70, 74, 1.0) } else { rgb(236, 236, 240, 1.0) }, 12.0);
                    }
                    text(&t("End Process"), tf("peqC"), b, tc);
                    hit(b, Acao::EncerrarProcesso(p.pid));
                }
                y += 30.0;
            }
        }
    }
    crate::liq::camada_fim(mostrar);
    pop_clip();
}

/// onde o painel de senha estava (para a forma voltar ao campo)
static RET_SENHA: Global<RectF> = Global::new(rf(0.0, 0.0, 0.0, 0.0));
pub fn ret_senha() -> RectF {
    *RET_SENHA.get()
}
/// "Salvar senha?" como o balão do Safari: vidro grosso (THICK) saindo do campo de endereço (Surgir), com "Salvar
/// Senha", "Agora Não" e "Nunca Neste Site" (os dois últimos de vidro, com o toque). A página fica na foto dela
fn painel_senha(l: &Layout) {
    let campo = *RET_CAMPO.get();
    let e = crate::escuro();
    let Some((site, usuario, _)) = a().senha_pedido.clone() else {
        crate::liq::senha_volta(campo, e);
        return;
    };
    let existe = crate::senhas::todas().iter().any(|s| s.site == site && s.usuario == usuario);
    let botoes = [(t("Never for This Website"), Acao::SenhaNunca, false), (t("Not Now"), Acao::SenhaAgoraNao, false), (t("Save Password"), Acao::SenhaSalvar, true)];
    let larg_botoes: f32 = botoes.iter().map(|b| text_w(tf("corpoC"), &b.0) + 28.0).sum::<f32>() + 8.0 * 2.0;
    let w = (larg_botoes + 32.0).max(360.0).min(l.w - 16.0);
    let h = 150.0;
    let x0 = ((campo.left + campo.right) / 2.0 - w / 2.0).clamp(8.0, (l.w - w - 8.0).max(8.0));
    let cheio = rf(x0, campo.bottom + 8.0, x0 + w, campo.bottom + 8.0 + h);
    // sem a foto da página o painel fica num buraco da janela do motor: refaz o buraco quando o lugar muda
    let mudou = *RET_SENHA.get() != cheio;
    *RET_SENHA.get() = cheio;
    if mudou && a().senha_sem_foto {
        crate::recortar_paginas();
    }
    let fundo = if e { rgb(44, 44, 46, 0.98) } else { rgb(250, 250, 252, 0.98) };
    let (forma, raio, mostrar) = match crate::liq::surgir("senha", true, campo, cheio) {
        Some(q) => {
            if !crate::liq::corpo_popup(&q, e) {
                fill(q.shape, fundo, q.raio);
            }
            (q.shape, q.raio, q.show)
        }
        None => {
            sombra(cheio, 16.0, 2.0);
            fill(cheio, fundo, 16.0);
            (cheio, 16.0, 1.0)
        }
    };
    stroke_rect(inflate(forma, -0.5), if e { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.1) }, raio - 0.5, 1.0);
    push_clip(forma);
    crate::liq::camada_inicio(mostrar);
    let tc = texto_c();
    glifo("\u{E8D7}", "i16", rf(cheio.left + 18.0, cheio.top + 18.0, cheio.left + 46.0, cheio.top + 46.0), azul());
    let titulo = if existe { t("Update the saved password?") } else { t("Would you like to save this password?") };
    text(&titulo, tf("corpoB"), rf(cheio.left + 56.0, cheio.top + 14.0, cheio.right - 16.0, cheio.top + 36.0), tc);
    let quem = if usuario.is_empty() { site.clone() } else { format!("{usuario} — {site}") };
    text(&quem, tf("corpo"), rf(cheio.left + 56.0, cheio.top + 38.0, cheio.right - 16.0, cheio.top + 58.0), cinza_c());
    text(&t("Saved passwords are encrypted for your Windows account and filled in on the sign-in page."), tf("wrap"), rf(cheio.left + 56.0, cheio.top + 60.0, cheio.right - 16.0, cheio.top + 96.0), cinza_c());
    let mut x = cheio.right - 16.0;
    for (rot, ac, principal) in botoes.iter().rev() {
        let tw = text_w(tf("corpoC"), rot) + 28.0;
        let b = rf(x - tw, cheio.bottom - 44.0, x, cheio.bottom - 16.0);
        let rb = (b.bottom - b.top) / 2.0;
        if *principal {
            fill(b, azul(), rb);
            text(rot, tf("corpoC"), b, rgb(255, 255, 255, 1.0));
        } else {
            if !crate::liq::botao(b, rb, e) {
                fill(b, if e { rgb(70, 70, 74, 1.0) } else { rgb(236, 236, 240, 1.0) }, rb);
            }
            text(rot, tf("corpoC"), b, tc);
        }
        hit(b, ac.clone());
        x = b.left - 8.0;
    }
    crate::liq::camada_fim(mostrar);
    pop_clip();
}

fn barra_busca(l: &Layout) {
    let r = l.busca;
    if r.bottom <= r.top {
        return;
    }
    let fundo = cor_barra();
    let e = luminancia(fundo) < 0.5;
    fill(r, mistura(fundo, rgb(0, 0, 0, 1.0), if e { 0.15 } else { 0.03 }), 0.0);
    fill(rf(r.left, r.bottom - 0.5, r.right, r.bottom), col(0.0, 0.0, 0.0, 0.14), 0.0);
    let tc = tinta(fundo);
    let fim = rf(r.right - 70.0, r.top + 5.0, r.right - 12.0, r.bottom - 5.0);
    // Animações líquidas: "OK" é um botão de vidro do rust-glass com o toque
    if !crate::liq::botao(fim, (fim.bottom - fim.top) / 2.0, e) {
        fill(fim, if e { col(1.0, 1.0, 1.0, 0.12) } else { col(1.0, 1.0, 1.0, 1.0) }, if liquid() { 12.0 } else { 5.0 });
        stroke_rect(fim, col(0.0, 0.0, 0.0, 0.12), if liquid() { 12.0 } else { 5.0 }, 0.5);
    }
    text(&t("Done"), tf("corpoC"), fim, tc);
    hit(fim, Acao::BuscaFim);
    let campo = rf(fim.left - 250.0, r.top + 5.0, fim.left - 10.0, r.bottom - 5.0);
    let rad = if liquid() { 12.0 } else { 6.0 };
    fill(campo, if e { col(1.0, 1.0, 1.0, 0.1) } else { rgb(255, 255, 255, 1.0) }, rad);
    stroke_rect(campo, azul(), rad, 2.0);
    *RET_BUSCA.get() = campo;
    *COR_CAMPO.get() = if e { mistura(fundo, rgb(255, 255, 255, 1.0), 0.1) } else { rgb(255, 255, 255, 1.0) };
    icone_lupa(rf(campo.left + 4.0, campo.top, campo.left + 24.0, campo.bottom), tinta2(fundo));
    hit(campo, Acao::BuscaCampo);
    let (texto, total, atual) = a().busca.as_ref().map(|b| (b.texto.clone(), b.total, b.atual)).unwrap_or_default();
    if app2d::s().field.h.0.is_null() {
        text(&texto, tf("corpo"), rf(campo.left + 26.0, campo.top, campo.right - 80.0, campo.bottom), tc);
    }
    let cont = if texto.is_empty() { String::new() } else if total == 0 { t("Not Found") } else { format!("{} {} {}", atual.max(1), t("of"), total) };
    text(&cont, tf("corpoR"), rf(campo.right - 110.0, campo.top, campo.right - 8.0, campo.bottom), tinta2(fundo));
    let prox = rf(campo.left - 30.0, r.top + 5.0, campo.left - 6.0, r.bottom - 5.0);
    let ant = rf(prox.left - 26.0, r.top + 5.0, prox.left - 2.0, r.bottom - 5.0);
    botao(ant, Acao::BuscaAnterior, "", "i12", fundo, true);
    chevron(ant, tc, 0, 0.8);
    botao(prox, Acao::BuscaProxima, "", "i12", fundo, true);
    chevron(prox, tc, 1, 0.8);
}

/// o canto do painel da barra lateral: concêntrico com o da janela (o raio dela menos a margem de 8), como os painéis
/// internos do macOS; com raio próprio, os dois arcos ficavam paralelos com um vão escuro entre eles
fn raio_painel_lateral() -> f32 {
    (raio_janela() - 8.0).max(6.0)
}
fn liquido_lerp(a_: f32, b_: f32, t_: f32) -> f32 {
    a_ + (b_ - a_) * t_
}
/// quanto a barra lateral está aberta agora (0 fechada, 1 aberta), pela posição do painel
fn abertura_lateral(l: &Layout) -> f32 {
    let r = l.lateral;
    if r.right <= r.left {
        return 0.0;
    }
    let aberta_dir = if liquid() { 8.0 + LATERAL_W } else { LATERAL_W };
    (1.0 - (aberta_dir - r.right) / (LATERAL_W + 16.0)).clamp(0.0, 1.0)
}
/// durante a animação da barra lateral: o botão dela e a setinha dos grupos, por cima do painel, andando entre o lugar
/// da barra de ferramentas (fechada) e o alto da lateral (aberta)
fn botoes_lateral_animando(l: &Layout) {
    if !liquid() || !anim_rodando("lateral") {
        return;
    }
    let ab = abertura_lateral(l);
    let tc = texto_c();
    let fundo = cor_barra();
    let bx = liquido_lerp(95.0 + 2.0, 8.0 + LATERAL_W - 72.0, ab);
    let by = liquido_lerp(8.0, 12.0, ab);
    let bb = liquido_lerp(44.0, 40.0, ab);
    let bl = rf(bx, by, bx + 36.0, bb);
    botao(bl, Acao::Lateral, "", "i16", fundo, true);
    icone_lateral(bl, tc);
    let bg = rf(bl.right, by, bl.right + 22.0, bb);
    botao(bg, Acao::Grupos, "", "i12", fundo, true);
    chevron(bg, tc, 2, 0.9);
}
// ------------------------------------------------------------------ barra lateral
/// a barra lateral sobre a página: embaixo dela, a foto da página (a janela do motor é recortada ali para os cliques
/// chegarem à barra; a foto é renovada a cada 0,7 s enquanto a barra está aberta) e, por cima, o vidro do rust-glass
/// que dobra e desfoca essa foto. Nada de fora da janela entra. Sem o Liquid Glass: a foto sob um véu fosco
fn lateral_sobre_pagina(l: &Layout, r: RectF, rad: f32, e: bool, fundo_l: Cor) {
    let p = l.pagina;
    let (id, mini) = (a().cur().id, a().cur().miniatura.clone());
    // a foto recortada no canto arredondado do painel (num retângulo ela aparecia quadrada fora da curva, nos cantos)
    let mascara = unsafe { comum::squircle::squircle(d2d(), r, rad) }.and_then(|g| unsafe {
        let gm: ID2D1Geometry = comum::windows::core::Interface::cast(&g).ok()?;
        let layer = rt().CreateLayer(None).ok()?;
        let lp = D2D1_LAYER_PARAMETERS {
            contentBounds: rf(r.left, r.top, r.right, r.bottom),
            geometricMask: std::mem::ManuallyDrop::new(Some(gm)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: comum::windows::Foundation::Numerics::Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        rt().PushLayer(&lp, &layer);
        let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
        Some(())
    });
    fill(r, fundo_l, rad);
    if let Some(b) = mini.and_then(|png| bitmap((id, 1), &png)) {
        desenha_bmp(&b, rf(p.left, p.top, p.left + unsafe { b.GetSize() }.width, p.top + unsafe { b.GetSize() }.height), 1.0);
    }
    if mascara.is_some() {
        unsafe {
            rt().PopLayer();
        }
    }
    let vidro = crate::liq::ligado() && unsafe { comum::kit::vidro_liquido(rt(), r, rad, e, { let mut m = comum::liquido::Material::THICK; m.blur = 24.0; m }, false) };
    // o véu da cor do painel: a lista continua legível sobre uma página clara (ou escura, no tema claro)
    fill(r, Cor { a: if vidro { 0.55 } else { 0.80 }, ..fundo_l }, rad);
}
/// quanto o botão de Ajustes da barra está à vista (0..1), andando ao ligar e desligar
fn engrenagem() -> f32 {
    let k = anim_suave("engrenagem");
    if a().ajustes.botao_ajustes { k } else { 1.0 - k }
}
/// botão direito na barra de ferramentas: mostrar ou esconder o botão de Ajustes (e a barra de favoritos), como o
/// "Personalizar Barra de Ferramentas" do Mac
pub fn menu_barra(x: f32, y: f32) {
    let itens = vec![
        Item::new(t("Show Settings Button in Toolbar"), 1).checked(a().ajustes.botao_ajustes),
        Item::new(t("Show Favorites Bar"), 2).checked(a().ajustes.barra_favoritos),
    ];
    let id = menu_em(rf(x, y, x, y), &itens);
    match id {
        1 => crate::comando(crate::cmd::BOTAO_AJUSTES),
        2 => crate::comando(crate::cmd::BARRA_FAVORITOS),
        _ => {}
    }
}
/// a barra lateral está aberta sobre a página (para o recorte da janela do motor e a foto renovada)
pub fn lateral_sobre_aberta() -> Option<RectF> {
    let l = layout();
    (a().ajustes.lateral_sobre && a().vista == Vista::Pagina && !a().abas.is_empty() && !a().cur().inicio && l.lateral.right > l.lateral.left).then_some(l.lateral)
}
fn lateral(l: &Layout) {
    let r = l.lateral;
    if r.right <= r.left {
        if GFX.get().is_some() {
            comum::tahoe::set_panel(a().hwnd, rf(0.0, 0.0, 0.0, 0.0), 0.0);
        }
        return;
    }
    let e = crate::escuro();
    let fundo_l = if liquid() {
        if e { rgb(44, 44, 46, 1.0) } else { rgb(246, 246, 247, 1.0) }
    } else {
        tinted(if e { rgb(40, 40, 42, 1.0) } else { rgb(232, 232, 232, 1.0) })
    };
    let vidro = vidro_ativo();
    if !vidro && GFX.get().is_some() {
        comum::tahoe::set_panel(a().hwnd, rf(0.0, 0.0, 0.0, 0.0), 0.0);
    }
    if vidro {
        // o painel de vidro de baixo (tahoe::frame) aparece pelo furo, no mesmo canto
        let rad = if !liquid() { 0.0 } else { raio_painel_lateral() };
        comum::tahoe::set_panel(a().hwnd, r, rad);
    }
    if liquid() {
        let rad = raio_painel_lateral();
        sombra(r, rad, 1.6);
        let sobre = a().ajustes.lateral_sobre && a().vista == Vista::Pagina && !a().cur().inicio;
        if vidro {
            furar(r, rad);
        } else if sobre {
            lateral_sobre_pagina(l, r, rad, e, fundo_l);
        } else {
            fill(r, fundo_l, rad);
        }
        // o contorno do painel, igual em volta toda e visível sobre qualquer fundo (a página clara ou escura embaixo):
        // um fio escuro por fora e um fio claro de vidro por dentro. Antes o fio claro a 10% sumia sobre a foto da
        // página e o contorno parecia parar no meio; o aro especular (forte nos cantos) virava um arco claro
        stroke_rect(inflate(r, 0.25), if e { col(0.0, 0.0, 0.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.12) }, rad + 0.25, 0.5);
        let claro = if crate::liq::ligado() { if e { 0.16 } else { 0.6 } } else if e { 0.10 } else { 0.5 };
        stroke_rect(inflate(r, -0.75), col(1.0, 1.0, 1.0, claro), (rad - 0.75).max(0.0), 0.75);
        semaforos(25.75, 0.0);
    } else {
        if vidro {
            furar(r, 0.0);
        } else {
            fill(r, fundo_l, 0.0);
        }
        fill(rf(r.right - 1.0, 0.0, r.right, r.bottom), col(0.0, 0.0, 0.0, if e { 0.5 } else { 0.1 }), 0.0);
        semaforos(26.0, 0.0);
    }
    // botões no alto da lateral (barra lateral e grupos); animando, quem os desenha é botoes_lateral_animando
    let tc = texto_c();
    if !(liquid() && anim_rodando("lateral")) {
        let topo = if liquid() { rf(r.right - 72.0, 12.0, r.right - 8.0, 40.0) } else { rf(r.right - 66.0, 12.0, r.right - 8.0, 40.0) };
        let bl = rf(topo.left, topo.top, topo.left + 34.0, topo.bottom);
        botao(bl, Acao::Lateral, "", "i16", fundo_l, true);
        icone_lateral(bl, tc);
        let bg = rf(bl.right, topo.top, topo.right, topo.bottom);
        botao(bg, Acao::Grupos, "", "i12", fundo_l, true);
        chevron(bg, tc, 2, 0.9);
    }
    // seções
    let x0 = r.left + 10.0;
    let x1 = r.right - 10.0;
    let mut y = BARRA + 6.0;
    let linha_h = 28.0;
    let rad_sel = if liquid() { 8.0 } else { 6.0 };
    let sel = |rr: RectF| fill(rr, if e { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.08) }, rad_sel);
    // perfil (ou janela privada)
    let pr = rf(x0, y, x1, y + linha_h);
    if quente(&pr) {
        sel(pr);
    }
    glifo(if a().privado { "\u{ED1A}" } else { "\u{E77B}" }, "i14", rf(pr.left + 4.0, pr.top, pr.left + 26.0, pr.bottom), azul());
    text(&if a().privado { t("Private") } else { a().perfil.clone() }, tf("corpoB"), rf(pr.left + 32.0, pr.top, pr.right - 24.0, pr.bottom), tc);
    chevron(rf(pr.right - 22.0, pr.top, pr.right - 4.0, pr.bottom), cinza_c(), 2, 0.7);
    hit(pr, Acao::Perfil);
    y += linha_h + 10.0;
    let nome_abas = if !a().grupo.is_empty() { a().grupo.clone() } else if a().abas.len() == 1 { t("1 Tab") } else { format!("{} {}", a().abas.len(), t("Tabs")) };
    let secoes = [(Secao::Abas, nome_abas, "\u{E8A5}"), (Secao::Grupos, t("Tab Groups"), "\u{F168}"), (Secao::Favoritos, t("Bookmarks"), "\u{E8A4}"), (Secao::Leitura, t("Reading List"), "\u{E7BC}"), (Secao::Historico, t("History"), "\u{E81C}")];
    for (s, nome, g) in secoes {
        let rr_ = rf(x0, y, x1, y + linha_h);
        let ativa = a().secao == s && a().secao_aberta;
        if quente(&rr_) && !ativa {
            sel(rr_);
        }
        chevron(rf(rr_.left, rr_.top, rr_.left + 14.0, rr_.bottom), cinza_c(), if ativa { 2 } else { 1 }, 0.6);
        glifo(g, "i14", rf(rr_.left + 14.0, rr_.top, rr_.left + 36.0, rr_.bottom), azul());
        text(&nome, tf("lat"), rf(rr_.left + 42.0, rr_.top, rr_.right - 6.0, rr_.bottom), tc);
        hit(rr_, Acao::Secao(s));
        y += linha_h;
        if !ativa {
            continue;
        }
        // itens da seção
        let itens: Vec<(String, String, Acao, bool)> = match s {
            Secao::Abas => a().abas.iter().enumerate().map(|(i, tb)| (if tb.inicio { t("Start Page") } else if tb.titulo.is_empty() { dados::dominio(&tb.url) } else { tb.titulo.clone() }, tb.url.clone(), Acao::Aba(i), i == a().atual)).collect(),
            Secao::Favoritos => {
                let mut v: Vec<(String, String, Acao, bool)> = a().favoritos.iter().enumerate().filter(|(_, f)| f.pasta.is_empty()).map(|(i, f)| (f.titulo.clone(), f.url.clone(), Acao::Link(0, i), false)).collect();
                for (k, pn) in dados::pastas(&a().favoritos).into_iter().enumerate() {
                    v.push((pn, String::new(), Acao::Pasta(k), false));
                }
                v
            }
            // a janela privada não usa Grupos de Abas (trocar fecharia as abas privadas e gravaria o grupo)
            Secao::Grupos if a().privado => Vec::new(),
            Secao::Grupos => {
                let mut v: Vec<(String, String, Acao, bool)> = vec![(t("No Group"), String::new(), Acao::Grupo(usize::MAX), a().grupo.is_empty())];
                for (k, (g, _)) in dados::grupos().into_iter().enumerate() {
                    let sel = g == a().grupo;
                    v.push((g, String::new(), Acao::Grupo(k), sel));
                }
                v
            }
            Secao::Leitura => a().leitura.iter().enumerate().map(|(i, f)| (if f.titulo.is_empty() { dados::dominio(&f.url) } else { f.titulo.clone() }, f.url.clone(), Acao::Link(2, i), false)).collect(),
            Secao::Historico => a().historico.iter().take(40).enumerate().map(|(i, f)| (if f.titulo.is_empty() { dados::dominio(&f.url) } else { f.titulo.clone() }, f.url.clone(), Acao::Link(3, i), false)).collect(),
        };
        if itens.is_empty() {
            text(&t("No Items"), tf("lat"), rf(x0 + 42.0, y, x1, y + linha_h), cinza_c());
            y += linha_h;
        }
        for (titulo, url, ac, sel_) in itens {
            if y > r.bottom - linha_h {
                break;
            }
            let ir = rf(x0, y, x1, y + linha_h);
            if sel_ {
                fill(ir, if e { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.1) }, rad_sel);
            } else if quente(&ir) {
                sel(ir);
            }
            let ic = rf(ir.left + 24.0, ir.top + 6.0, ir.left + 40.0, ir.top + 22.0);
            let id = if let Acao::Aba(i) = ac { a().abas.get(i).map(|t| t.id) } else { None };
            if let Acao::Grupo(_) = ac {
                if sel_ {
                    *RET_GRUPO.get() = ir;
                }
            }
            if matches!(ac, Acao::Pasta(_)) {
                glifo("\u{E8B7}", "i14", ic, azul());
            } else if matches!(ac, Acao::Grupo(_)) {
                glifo("\u{F168}", "i12", ic, cinza_c());
            } else if let Some(b) = icone_do_site(&url, id) {
                desenha_bmp(&b, ic, 1.0);
            } else {
                glifo("\u{E774}", "i12", ic, cinza_c());
            }
            text(&titulo, tf("lat"), rf(ir.left + 46.0, ir.top, ir.right - 6.0, ir.bottom), tc);
            hit(ir, ac);
            y += linha_h;
        }
        y += 4.0;
    }
}

// ------------------------------------------------------------------ Página Inicial
/// o bloco de uma pasta de favoritos: os ícones dos 4 primeiros sites num quadro
fn tile_pasta(r: RectF, nome: &str, ac: Acao) {
    let e = crate::escuro();
    let rad = if a().tema == Tema::Golden { 15.0 } else { 14.0 };
    let hot = quente(&rf(r.left, r.top, r.right, r.bottom + 30.0));
    sombra(r, rad, if hot { 1.6 } else { 0.8 });
    fill(r, if e { rgb(58, 58, 60, 1.0) } else { rgb(255, 255, 255, 1.0) }, rad);
    let urls: Vec<String> = a().favoritos.iter().filter(|f| f.pasta == nome).take(4).map(|f| f.url.clone()).collect();
    for (k, u) in urls.iter().enumerate() {
        let (cx, cy) = ((k % 2) as f32, (k / 2) as f32);
        let q = rf(r.left + 10.0 + cx * 24.0, r.top + 10.0 + cy * 24.0, r.left + 30.0 + cx * 24.0, r.top + 30.0 + cy * 24.0);
        match icone_do_site(u, None) {
            Some(b) => desenha_bmp(&b, q, 1.0),
            None => fill(q, col(0.5, 0.5, 0.5, 0.3), 5.0),
        }
    }
    if hot {
        fill(r, col(0.0, 0.0, 0.0, 0.05), rad);
    }
    text(nome, tf("rotulo"), rf(r.left - 12.0, r.bottom + 6.0, r.right + 12.0, r.bottom + 26.0), texto_c());
    hit(rf(r.left, r.top, r.right, r.bottom + 26.0), ac);
}
fn tile(r: RectF, titulo: &str, url: &str, ac: Acao) {
    let e = crate::escuro();
    let rad = if a().tema == Tema::Golden { 15.0 } else { 14.0 };
    let hot = quente(&rf(r.left, r.top, r.right, r.bottom + 30.0));
    sombra(r, rad, if hot { 1.6 } else { 0.8 });
    if let Some(b) = icone_do_site(url, None) {
        fill(r, if e { rgb(58, 58, 60, 1.0) } else { rgb(255, 255, 255, 1.0) }, rad);
        let p = centro(&r);
        desenha_bmp(&b, rf(p.x - 16.0, p.y - 16.0, p.x + 16.0, p.y + 16.0), 1.0);
    } else {
        // monograma colorido, como o Safari faz para sites sem ícone grande
        let d = dados::dominio(url);
        let h = chave_dom(&d);
        const CORES: [(i32, i32, i32); 8] = [(255, 101, 0), (245, 166, 0), (98, 44, 213), (0, 122, 255), (52, 199, 89), (255, 45, 85), (88, 86, 214), (90, 200, 250)];
        let c = CORES[(h % 8) as usize];
        fill(r, rgb(c.0, c.1, c.2, 1.0), rad);
        let letra: String = titulo.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "•".into());
        text(&letra, tf("mono"), r, rgb(255, 255, 255, 1.0));
    }
    if hot {
        fill(r, col(0.0, 0.0, 0.0, 0.05), rad);
    }
    text(titulo, tf("rotulo"), rf(r.left - 12.0, r.bottom + 6.0, r.right + 12.0, r.bottom + 26.0), texto_c());
    hit(rf(r.left - 8.0, r.top, r.right + 8.0, r.bottom + 26.0), ac);
}

fn pagina_inicial(p: RectF) {
    let e = crate::escuro();
    fill(p, fundo_pagina(), 0.0);
    // Ajustes > Geral > "abrir com página vazia"
    if a().ajustes.abrir_aba == "vazia" && !app2d::modo_foto() {
        return;
    }
    push_clip(p);
    // a imagem de fundo escolhida (Personalizar > Imagem de Fundo), cobrindo a página, com um véu para os nomes
    let fundo = a().ajustes.fundo_inicial.clone();
    if !fundo.is_empty() && !a().privado {
        let png = FUNDO_INICIAL.get().get_or_insert_with(|| std::fs::read(&fundo).unwrap_or_default()).clone();
        if let Some(b) = (!png.is_empty()).then(|| bitmap((0x7FFF_FFF1, 3), &png)).flatten() {
            desenha_bmp_cobre(&b, p);
            fill(p, if e { col(0.0, 0.0, 0.0, 0.35) } else { col(1.0, 1.0, 1.0, 0.35) }, 0.0);
        }
    }
    let col_w = (p.right - p.left - 80.0).min(726.0);
    let x0 = (p.left + p.right) / 2.0 - col_w / 2.0;
    let mut y = p.top + 48.0 - a().rolagem;
    let y_ini = y;
    let tile_w = if a().tema == Tema::Golden { 68.0 } else { 64.0 };
    let passo = 93.0;
    let por_linha = (((col_w + passo - tile_w) / passo).floor() as usize).max(1);
    let secao = |y: &mut f32, nome: &str| {
        text(nome, tf("secao"), rf(x0, *y, x0 + col_w, *y + 30.0), texto_c());
        *y += 44.0;
    };
    // Favoritos
    let favs = a().favoritos.clone();
    if !favs.is_empty() && a().ajustes.inicial_favoritos {
        secao(&mut y, &t("Favorites"));
        // os soltos e as pastas (um bloco com a pasta; clicar abre a lista)
        let mut blocos: Vec<(String, String, Acao)> = favs.iter().enumerate().filter(|(_, f)| f.pasta.is_empty()).map(|(i, f)| (f.titulo.clone(), f.url.clone(), Acao::Link(0, i))).collect();
        for (k, pn) in dados::pastas(&favs).into_iter().enumerate() {
            blocos.push((pn, String::new(), Acao::Pasta(k)));
        }
        for (n, (titulo, url, ac)) in blocos.iter().enumerate() {
            let (cx, ly) = ((n % por_linha) as f32, (n / por_linha) as f32);
            let r = rf(x0 + cx * passo, y + ly * 131.0, x0 + cx * passo + tile_w, y + ly * 131.0 + tile_w);
            if url.is_empty() {
                tile_pasta(r, titulo, *ac);
            } else {
                tile(r, titulo, url, *ac);
            }
        }
        y += ((blocos.len() + por_linha - 1) / por_linha) as f32 * 131.0 + 20.0;
    }
    // Visitados com Frequência
    if a().ajustes.inicial_frequentes && !a().privado {
        if a().historico.is_empty() {
            a().historico = dados::historico();
        }
        let fr = dados::frequentes(&a().historico, por_linha);
        let fr: Vec<dados::Link> = fr.into_iter().filter(|l| !favs.iter().any(|f| dados::dominio(&f.url) == dados::dominio(&l.url))).collect();
        if !fr.is_empty() {
            secao(&mut y, &t("Frequently Visited"));
            for (i, f) in fr.iter().enumerate() {
                let r = rf(x0 + i as f32 * passo, y, x0 + i as f32 * passo + tile_w, y + tile_w);
                let nome = if f.titulo.is_empty() { dados::dominio(&f.url) } else { f.titulo.clone() };
                tile(r, &nome, &f.url, Acao::Link(1, i));
            }
            y += 131.0 + 20.0;
        }
    }
    // Relatório de Privacidade
    if a().ajustes.inicial_privacidade {
        secao(&mut y, &t("Privacy Report"));
        let (total, por, sites) = dados::privacidade();
        let c = rf(x0, y, x0 + col_w, y + 92.0);
        fill(c, if e { rgb(44, 44, 46, 1.0) } else { rgb(250, 250, 250, 1.0) }, if liquid() { 22.0 } else { 14.0 });
        let esc = rf(c.left + 20.0, c.top + 18.0, c.left + 76.0, c.bottom - 18.0);
        // o escudo com o número
        glifo("\u{EA18}", "i32", esc, rgb(110, 110, 115, 1.0));
        text(&total.to_string(), tf("titulo"), rf(esc.right + 6.0, c.top + 16.0, esc.right + 100.0, c.top + 48.0), texto_c());
        let frase = if !a().ajustes.bloquear_rastreadores {
            t("Tracker blocking is off. Turn on Prevent cross-site tracking in Settings > Privacy.")
        } else if total == 0 {
            t("Safari has not prevented any trackers from profiling you in the last 30 days.")
        } else {
            format!("{} {} {}", t("In the last 30 days, Safari has prevented"), total, t("trackers from profiling you."))
        };
        text_opt(&frase, tf("wrap"), rf(esc.right + 6.0, c.top + 48.0, c.left + col_w * 0.62, c.bottom - 6.0), cinza_c(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        let lado = rf(c.left + col_w * 0.64, c.top + 16.0, c.right - 20.0, c.bottom - 14.0);
        text(&format!("{} {}", sites, t("websites contacted trackers")), tf("corpo"), rf(lado.left, lado.top, lado.right, lado.top + 20.0), texto_c());
        if let Some((nome, n)) = por.first() {
            text(&format!("{} {} ({})", t("Most contacted:"), nome, n), tf("peq"), rf(lado.left, lado.top + 24.0, lado.right, lado.top + 42.0), cinza_c());
        }
        y += 92.0 + 34.0;
    }
    // Lista de Leitura
    if a().ajustes.inicial_leitura && !a().leitura.is_empty() {
        secao(&mut y, &t("Reading List"));
        let n = a().leitura.len().min(6);
        let cw = (col_w - 24.0) / 3.0;
        for i in 0..n {
            let l = a().leitura[i].clone();
            let (cx, ly) = ((i % 3) as f32, (i / 3) as f32);
            let r = rf(x0 + cx * (cw + 12.0), y + ly * 84.0, x0 + cx * (cw + 12.0) + cw, y + ly * 84.0 + 72.0);
            fill(r, if e { rgb(44, 44, 46, 1.0) } else { rgb(250, 250, 250, 1.0) }, 12.0);
            if quente(&r) {
                fill(r, col(0.0, 0.0, 0.0, 0.04), 12.0);
            }
            let ic = rf(r.left + 14.0, r.top + 18.0, r.left + 50.0, r.top + 54.0);
            fill(ic, if e { rgb(70, 70, 72, 1.0) } else { rgb(236, 236, 238, 1.0) }, 8.0);
            if let Some(b) = icone_do_site(&l.url, None) {
                desenha_bmp(&b, inflate(ic, -9.0), 1.0);
            } else {
                glifo("\u{E7BC}", "i16", ic, cinza_c());
            }
            if !l.lido {
                fill(rf(r.left + 5.0, r.top + 33.0, r.left + 11.0, r.top + 39.0), azul(), 3.0);
            }
            text(&if l.titulo.is_empty() { dados::dominio(&l.url) } else { l.titulo.clone() }, tf(if l.lido { "corpo" } else { "corpoB" }), rf(ic.right + 12.0, r.top + 16.0, r.right - 12.0, r.top + 36.0), texto_c());
            text(&dados::dominio(&l.url), tf("peq"), rf(ic.right + 12.0, r.top + 38.0, r.right - 12.0, r.top + 56.0), cinza_c());
            hit(r, Acao::Link(2, i));
        }
        y += ((n + 2) / 3) as f32 * 84.0 + 20.0;
    }
    // Abas Fechadas Recentemente
    if a().ajustes.inicial_fechadas && !a().privado && !a().fechadas.is_empty() {
        secao(&mut y, &t("Recently Closed Tabs"));
        let n = a().fechadas.len().min(por_linha);
        let lista: Vec<(String, String)> = a().fechadas.iter().rev().zip(a().fechadas_titulos.iter().rev()).take(n).map(|(u, t)| (t.clone(), u.clone())).collect();
        for (i, (titulo, url)) in lista.iter().enumerate() {
            let r = rf(x0 + i as f32 * passo, y, x0 + i as f32 * passo + tile_w, y + tile_w);
            tile(r, titulo, url, Acao::Link(5, i));
        }
        y += 131.0 + 20.0;
    }
    if a().privado {
        let c = rf(x0, y, x0 + col_w, y + 78.0);
        fill(c, if e { rgb(44, 44, 46, 1.0) } else { rgb(250, 250, 250, 1.0) }, 14.0);
        text(&t("Private Browsing"), tf("corpoB"), rf(c.left + 20.0, c.top + 14.0, c.right - 20.0, c.top + 34.0), texto_c());
        text_opt(&t("Safari won't remember the pages you visit, your search history or your AutoFill information after you close this window."), tf("wrap"), rf(c.left + 20.0, c.top + 36.0, c.right - 20.0, c.bottom - 8.0), cinza_c(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        y += 92.0;
        text(&t("Extensions are off in Private Browsing."), tf("peq"), rf(x0 + 4.0, y, x0 + col_w, y + 18.0), cinza_c());
        y += 26.0;
    }
    a().rolagem_total = (y - y_ini + 80.0 - (p.bottom - p.top - 48.0)).max(0.0);
    pop_clip();
    // o botão de personalizar no canto de baixo
    let b = match a().tema {
        Tema::Golden => rf(p.right - 18.0 - 51.0, p.bottom - 16.0 - 26.0, p.right - 18.0, p.bottom - 16.0),
        _ => rf(p.right - 16.0 - 30.0, p.bottom - 16.0 - 30.0, p.right - 16.0, p.bottom - 16.0),
    };
    let rad = (b.bottom - b.top) / 2.0;
    match a().tema {
        Tema::Golden => {
            fill(b, if quente(&b) { rgb(140, 140, 142, 1.0) } else { rgb(158, 158, 160, 1.0) }, rad);
            text(&t("Edit"), tf("corpoC"), b, rgb(255, 255, 255, 1.0));
        }
        Tema::Tahoe => {
            capsula(b, fundo_pagina());
            glifo("\u{E9E9}", "i14", b, texto_c());
        }
        Tema::Sequoia => {
            fill(b, if e { rgb(70, 70, 72, 1.0) } else { rgb(255, 255, 255, 1.0) }, rad);
            stroke_rect(b, col(0.0, 0.0, 0.0, 0.12), rad, 0.5);
            glifo("\u{E9E9}", "i14", b, texto_c());
        }
    }
    hit(b, Acao::Personalizar);
}

// ------------------------------------------------------------------ Visão Geral das Abas
fn visao_abas(p: RectF) {
    let e = crate::escuro();
    fill(p, fundo_pagina(), 0.0);
    // "Buscar nas Abas" no canto
    let bf = rf(p.right - 8.0 - 171.0, p.top + 7.0, p.right - 8.0, p.top + 7.0 + 23.0);
    fill(bf, if e { col(1.0, 1.0, 1.0, 0.08) } else { col(1.0, 1.0, 1.0, 0.9) }, 11.5);
    stroke_rect(bf, col(0.0, 0.0, 0.0, 0.12), 11.5, 0.5);
    icone_lupa(rf(bf.left + 4.0, bf.top, bf.left + 24.0, bf.bottom), cinza_c());
    // Buscar nas Abas: um filtro só desta vista (o do Histórico é outro)
    *RET_BUSCA_ABAS.get() = bf;
    let filtro = FILTRO_ABAS.get().clone();
    if app2d::s().field.h.0.is_null() {
        let (rot, cor) = if filtro.is_empty() { (t("Search Tabs"), cinza_c()) } else { (filtro.clone(), texto_c()) };
        text(&rot, tf("corpo"), rf(bf.left + 26.0, bf.top, bf.right - 8.0, bf.bottom), cor);
    }
    hit(bf, Acao::BuscaAbas);
    let (cw, ch, gap, cab) = (238.0, 170.0, 19.0, 26.0);
    let area = rf(p.left + 48.0, p.top + 60.0, p.right - 48.0, p.bottom);
    let cols = (((area.right - area.left + gap) / (cw + gap)).floor() as usize).max(1);
    let total_w = cols as f32 * (cw + gap) - gap;
    let x0 = (area.left + area.right) / 2.0 - total_w / 2.0;
    push_clip(rf(p.left, p.top + 40.0, p.right, p.bottom));
    // as abas que batem com a busca (título ou endereço); os cartões ficam em ordem, sem buracos
    let fl = filtro.to_lowercase();
    let visiveis: Vec<usize> = (0..a().abas.len())
        .filter(|&i| {
            let tb = &a().abas[i];
            fl.is_empty() || tb.titulo.to_lowercase().contains(&fl) || tb.url.to_lowercase().contains(&fl)
        })
        .collect();
    let n = visiveis.len();
    let y0 = area.top - a().rolagem;
    // Animações líquidas: os cartões entram numa mola, em onda
    let dt = crate::liq::cartoes_inicio();
    for k in 0..=n {
        let (cx, ly) = ((k % cols) as f32, (k / cols) as f32);
        let r = rf(x0 + cx * (cw + gap), y0 + ly * (ch + gap + 6.0), x0 + cx * (cw + gap) + cw, y0 + ly * (ch + gap + 6.0) + ch);
        if k == n {
            // cartão de nova aba
            fill(r, if e { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.07) }, 12.0);
            let pc_ = centro(&r);
            linha(pc_.x - 14.0, pc_.y, pc_.x + 14.0, pc_.y, cinza_c(), 2.0);
            linha(pc_.x, pc_.y - 14.0, pc_.x, pc_.y + 14.0, cinza_c(), 2.0);
            hit(r, Acao::NovaAba);
            break;
        }
        let i = visiveis[k];
        // voltando da página: a foto chega neste cartão (desenhada por cima); ele só fica clicável
        crate::liq::zoom_alvo_cartao(a().abas[i].id, r);
        if crate::liq::zoom_voltando(a().abas[i].id) {
            hit(r, Acao::Aba(i));
            continue;
        }
        let (r, entrada) = crate::liq::cartao(a().abas[i].id, k, r, dt);
        crate::liq::camada_inicio(entrada);
        let tb = &a().abas[i];
        let (id, url, inicio, mini) = (tb.id, tb.url.clone(), tb.inicio, tb.miniatura.clone());
        let titulo = if inicio { t("Start Page") } else if tb.titulo.is_empty() { dados::dominio(&tb.url) } else { tb.titulo.clone() };
        sombra(r, 12.0, if i == a().atual { 3.0 } else { 1.5 });
        fill(r, if e { rgb(50, 50, 52, 1.0) } else { rgb(255, 255, 255, 1.0) }, 12.0);
        let corpo = rf(r.left, r.top + cab, r.right, r.bottom);
        unsafe {
            if let Ok(g) = d2d().CreateRoundedRectangleGeometry(&rr(r, 12.0, 12.0)) {
                let lp = D2D1_LAYER_PARAMETERS { contentBounds: corpo, geometricMask: std::mem::ManuallyDrop::new(Some(g.cast().unwrap())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: comum::windows::Foundation::Numerics::Matrix3x2::identity(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
                rt().PushLayer(&lp, None);
                if let Some(b) = mini.and_then(|png| bitmap((id, 1), &png)) {
                    desenha_bmp_cobre(&b, corpo);
                } else if inicio {
                    fill(corpo, fundo_pagina(), 0.0);
                    glifo("\u{E80F}", "i32", corpo, cinza_c());
                } else {
                    fill(corpo, if e { rgb(40, 40, 42, 1.0) } else { rgb(246, 246, 246, 1.0) }, 0.0);
                }
                rt().PopLayer();
                // devolve a geometria da máscara (no ManuallyDrop ela vazava uma por cartão a cada quadro)
                let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
            }
        }
        if i == a().atual {
            stroke_rect(inflate(r, 2.5), azul(), 14.5, 3.0);
        }
        let cabr = rf(r.left, r.top, r.right, r.top + cab);
        let ic = rf((r.left + r.right) / 2.0 - text_w(tf("aba"), &titulo).min(cw - 70.0) / 2.0 - 22.0, cabr.top + 5.0, 0.0, cabr.bottom - 5.0);
        let ic = rf(ic.left, ic.top, ic.left + 16.0, ic.bottom);
        if let Some(b) = icone_do_site(&url, Some(id)) {
            desenha_bmp(&b, ic, 1.0);
        }
        text(&titulo, tf("aba"), rf(r.left + 30.0, cabr.top, r.right - 30.0, cabr.bottom), texto_c());
        let x = rf(r.left + 6.0, cabr.top + 4.0, r.left + 24.0, cabr.bottom - 4.0);
        glifo("\u{E711}", "i11", x, cinza_c());
        hit(r, Acao::Aba(i));
        hit(x, Acao::FecharAba(i));
        crate::liq::camada_fim(entrada);
    }
    let linhas = (n + 1).div_ceil(cols) as f32;
    a().rolagem_total = (linhas * (ch + gap + 6.0) + 80.0 - (p.bottom - area.top)).max(0.0);
    pop_clip();
}

// ------------------------------------------------------------------ Ajustes do Safari
/// uma linha de caixa dos Ajustes: rótulo, texto menor, ícone e controles da direita para a esquerda
/// (valor "0"/"1" = interruptor; "!texto" = botão simples; outro texto = botão de menu)
struct Linha {
    rot: String,
    sub: String,
    icone: Option<(u32, Vec<u8>)>,
    ctls: Vec<(String, u16)>,
}
fn ln(rot: String, valor: String, id: u16) -> Linha {
    Linha { rot, sub: String::new(), icone: None, ctls: if valor.is_empty() { Vec::new() } else { vec![(valor, id)] } }
}

/// (ícone, nome, índice do painel) na ordem dos Ajustes do Safari
const PAINEIS: [(&str, &str, u8); 12] = [
    ("\u{E713}", "General", 0),
    ("\u{E8A9}", "Tabs", 1),
    ("\u{E70F}", "AutoFill", 8),
    ("\u{E8D7}", "Passwords", 9),
    ("\u{E721}", "Search", 2),
    ("\u{EA18}", "Security", 10),
    ("\u{E72E}", "Privacy", 3),
    ("\u{E774}", "Websites", 11),
    ("\u{E77B}", "Profiles", 4),
    ("\u{EA86}", "Extensions", 5),
    ("\u{E895}", "Sync", 6),
    ("\u{E90F}", "Advanced", 7),
];

fn ajustes(p: RectF) {
    let e = crate::escuro();
    fill(p, fundo_pagina(), 0.0);
    // as abas no alto (como a barra de ícones da janela de Ajustes do Safari)
    let n = PAINEIS.len() as f32;
    let bw = ((p.right - p.left - 24.0) / n).clamp(52.0, 74.0);
    let x_ini = (p.left + p.right) / 2.0 - n * bw / 2.0;
    let topo = rf(p.left, p.top, p.right, p.top + 70.0);
    fill(topo, mistura(fundo_pagina(), cor_barra(), 0.5), 0.0);
    fill(rf(p.left, topo.bottom - 0.5, p.right, topo.bottom), col(0.0, 0.0, 0.0, if e { 0.5 } else { 0.1 }), 0.0);
    for (k, (g, rot, idx)) in PAINEIS.iter().enumerate() {
        let b = rf(x_ini + k as f32 * bw, topo.top + 8.0, x_ini + (k as f32 + 1.0) * bw - 4.0, topo.bottom - 8.0);
        let sel = a().painel == *idx;
        if sel {
            fill(b, if e { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.07) }, 8.0);
        } else if quente(&b) {
            fill(b, if e { col(1.0, 1.0, 1.0, 0.06) } else { col(0.0, 0.0, 0.0, 0.035) }, 8.0);
        }
        let c = if sel { azul() } else { cinza_c() };
        glifo(g, "i16", rf(b.left, b.top + 2.0, b.right, b.top + 28.0), c);
        text(&t(rot), tf("peqC"), rf(b.left - 4.0, b.top + 28.0, b.right + 4.0, b.bottom), if sel { azul() } else { texto_c() });
        hit(b, Acao::PainelAjustes(*idx));
    }
    let corpo = rf(p.left, topo.bottom, p.right, p.bottom);
    push_clip(corpo);
    let w_ = (corpo.right - corpo.left - 60.0).min(640.0);
    let x0 = (corpo.left + corpo.right) / 2.0 - w_ / 2.0;
    let mut y = corpo.top + 24.0 - a().rolagem;
    let y_ini = y;
    let rad = if liquid() { 12.0 } else { 9.0 };
    let caixa = |y: &mut f32, titulo: &str, linhas: &[Linha]| {
        if !titulo.is_empty() {
            text(titulo, tf("corpoB"), rf(x0 + 4.0, *y, x0 + w_, *y + 20.0), texto_c());
            *y += 26.0;
        }
        let alt = |l: &Linha| if l.sub.is_empty() { 40.0 } else { 50.0 };
        let h: f32 = linhas.iter().map(alt).sum();
        let c = rf(x0, *y, x0 + w_, *y + h);
        fill(c, if e { rgb(44, 44, 46, 1.0) } else { rgb(255, 255, 255, 1.0) }, rad);
        stroke_rect(c, col(0.0, 0.0, 0.0, if e { 0.3 } else { 0.07 }), rad, 0.5);
        let mut ly = c.top;
        for (k, l) in linhas.iter().enumerate() {
            let lr = rf(c.left, ly, c.right, ly + alt(l));
            ly = lr.bottom;
            if k > 0 {
                fill(rf(lr.left + 14.0, lr.top, lr.right - 14.0, lr.top + 0.5), col(0.0, 0.0, 0.0, if e { 0.4 } else { 0.08 }), 0.0);
            }
            let mut tx = lr.left + 14.0;
            if let Some((chave, png)) = &l.icone {
                let ic = rf(tx, (lr.top + lr.bottom) / 2.0 - 12.0, tx + 24.0, (lr.top + lr.bottom) / 2.0 + 12.0);
                match bitmap((*chave, 2), png) {
                    Some(b) => desenha_bmp(&b, ic, 1.0),
                    None => glifo("\u{EA86}", "i16", ic, cinza_c()),
                }
                tx += 34.0;
            }
            // controles da direita para a esquerda
            let mut cx = lr.right - 12.0;
            for (valor, id) in &l.ctls {
                let ctl_t = lr.top + (alt(l) - 24.0) / 2.0;
                if valor == "0" || valor == "1" {
                    let on = valor == "1";
                    let sw = rf(cx - 38.0, ctl_t + 1.0, cx, ctl_t + 23.0);
                    let sr = (sw.bottom - sw.top) / 2.0;
                    if crate::liq::ligado() {
                        // Animações líquidas: o interruptor do comum::kit (o Toggle do rust-glass, a bolinha vira lente)
                        // no trilho do tamanho dos Ajustes do WacOS (36 x 16). Num trilho de 38 x 22 a pílula do
                        // rust-glass (36 x 23 num trilho de altura 27) ocupava quase tudo e andava 5 px: parecia presa
                        // no meio, larga e encostada à direita
                        let cy = (sw.top + sw.bottom) / 2.0;
                        comum::kit::interruptor(rf(sw.right - 36.0, cy - 8.0, sw.right, cy + 8.0), on, true);
                    } else {
                        fill(sw, if on { azul() } else if e { rgb(80, 80, 84, 1.0) } else { rgb(225, 225, 228, 1.0) }, sr);
                        let ccx = if on { sw.right - sr } else { sw.left + sr };
                        circle(pt(ccx, (sw.top + sw.bottom) / 2.0), sr - 2.0, rgb(255, 255, 255, 1.0), true, 0.0);
                    }
                    hit(sw, Acao::Ajuste(*id));
                    cx = sw.left - 12.0;
                } else {
                    let simples = valor.starts_with('!');
                    let rot = valor.trim_start_matches('!');
                    let tw = text_w(tf("corpo"), rot) + if simples { 24.0 } else { 34.0 };
                    let b = rf(cx - tw, ctl_t, cx, ctl_t + 24.0);
                    let rb = if liquid() { 12.0 } else { 6.0 };
                    // Animações líquidas: os botões dos Ajustes são vidro do rust-glass com o toque
                    if !crate::liq::botao(b, rb, e) {
                        fill(b, if e { rgb(70, 70, 74, 1.0) } else { rgb(244, 244, 246, 1.0) }, rb);
                        stroke_rect(b, col(0.0, 0.0, 0.0, 0.1), rb, 0.5);
                        if quente(&b) {
                            fill(b, col(0.0, 0.0, 0.0, 0.05), rb);
                        }
                    }
                    if simples {
                        text(rot, tf("corpoC"), b, texto_c());
                    } else {
                        text(rot, tf("corpo"), rf(b.left + 10.0, b.top, b.right - 20.0, b.bottom), texto_c());
                        chevron(rf(b.right - 20.0, b.top, b.right - 6.0, b.bottom), cinza_c(), 2, 0.6);
                    }
                    hit(b, Acao::Ajuste(*id));
                    cx = b.left - 8.0;
                }
            }
            if l.sub.is_empty() {
                text(&l.rot, tf("corpo"), rf(tx, lr.top, cx - 8.0, lr.bottom), texto_c());
            } else {
                text(&l.rot, tf("corpo"), rf(tx, lr.top + 7.0, cx - 8.0, lr.top + 27.0), texto_c());
                text(&l.sub, tf("peq"), rf(tx, lr.top + 26.0, cx - 8.0, lr.bottom - 6.0), cinza_c());
            }
        }
        *y += h + 26.0;
    };
    let nota = |y: &mut f32, s: &str| {
        let alt = 18.0 * ((text_w(tf("wrap"), s) / (w_ - 8.0)).ceil().max(1.0));
        text(s, tf("wrap"), rf(x0 + 4.0, *y - 16.0, x0 + w_ - 4.0, *y - 16.0 + alt), cinza_c());
        *y += alt;
    };
    let aj = a().ajustes.clone();
    let b = |x: bool| if x { "1".to_string() } else { "0".to_string() };
    match a().painel {
        0 => {
            let padrao_txt = if crate::padrao::eh_padrao() { t("Safari is your default web browser.") } else { t("Safari is not your default web browser.") };
            caixa(
                &mut y,
                &t("General"),
                &[
                    ln(padrao_txt, if crate::padrao::eh_padrao() { String::new() } else { t("Set Default…") }, 10),
                    ln(t("Safari opens with"), if aj.abrir_com == "sessao" { t("All windows from last session") } else { t("A new window") }, 13),
                    ln(t("New windows and tabs open with"), match aj.abrir_aba.as_str() { "vazia" => t("Empty Page"), "home" => t("Homepage"), _ => t("Start Page") }, 40),
                    ln(t("Homepage"), if aj.homepage.is_empty() { t("Not Set") } else { dados::dominio(&aj.homepage) }, 41),
                    ln(t("Profile"), a().perfil.clone(), 11),
                    ln(t("File download location"), if aj.pasta_downloads.is_empty() { t("Downloads") } else { std::path::Path::new(&aj.pasta_downloads).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }, 28),
                    ln(t("Ask where to save each download"), b(aj.perguntar_download), 29),
                    ln(t("Remove history items"), match aj.remover_hist_dias { 1 => t("After one day"), 7 => t("After one week"), 14 => t("After two weeks"), 30 => t("After one month"), 365 => t("After one year"), _ => t("Manually") }, 30),
                ],
            );
        }
        1 => {
            caixa(&mut y, &t("Appearance"), &[ln(t("Use Liquid Glass"), b(aj.liquid_glass), 62), ln(t("Show Settings Button in Toolbar"), b(aj.botao_ajustes), 64), ln(t("Sidebar"), if aj.lateral_sobre { t("Over the Page") } else { t("Beside the Page") }, 63)]);
            nota(&mut y, &t("Off: Safari uses frosted glass without the liquid lens and springs, even when Liquid animations are on in System Settings."));
            caixa(
                &mut y,
                &t("Tabs"),
                &[
                    ln(t("Tab layout"), if aj.layout == "compacto" { t("Compact") } else { t("Separate") }, 1),
                    ln(t("Always show tab bar"), b(aj.sempre_barra_abas), 2),
                    ln(t("Show color in tab bar"), b(aj.cor_na_barra), 3),
                    ln(t("Show Favorites Bar"), b(aj.barra_favoritos), 5),
                ],
            );
            let mem = match aj.suspender_min {
                0 => t("Never"),
                5 => t("After 5 minutes"),
                15 => t("After 15 minutes"),
                60 => t("After 1 hour"),
                _ => t("After 30 minutes"),
            };
            caixa(&mut y, &t("Memory and Media"), &[ln(t("Put inactive tabs to sleep"), mem, 57), ln(t("Picture in Picture when leaving a tab with video"), b(aj.pip_auto), 58)]);
            caixa(&mut y, &t("Start Page"), &[ln(t("Favorites"), b(aj.inicial_favoritos), 39), ln(t("Frequently Visited"), b(aj.inicial_frequentes), 6), ln(t("Privacy Report"), b(aj.inicial_privacidade), 7), ln(t("Reading List"), b(aj.inicial_leitura), 8)]);
        }
        2 => {
            caixa(&mut y, &t("Search"), &[ln(t("Search engine"), dados::nome_motor(&aj.motor).to_string(), 0), ln(t("Show suggestions while typing"), b(aj.sugestoes), 14)]);
        }
        3 => {
            caixa(&mut y, &t("Privacy"), &[ln(t("Prevent cross-site tracking"), b(aj.bloquear_rastreadores), 4), ln(t("Clear History and Website Data"), t("Clear History…"), 12)]);
            let nivel = match aj.rastreio.as_str() {
                "nenhum" => t("Off"),
                "basico" => t("Basic"),
                "estrito" => t("Strict"),
                _ => t("Balanced"),
            };
            caixa(
                &mut y,
                "",
                &[
                    ln(t("Tracking prevention"), nivel, 54),
                    ln(t("Delete cookies and website data when Safari closes"), b(aj.limpar_ao_fechar), 55),
                ],
            );
            nota(&mut y, &t("Strict tracking prevention also blocks most third-party cookies."));
        }
        4 => {
            let perfis = dados::perfis();
            let mut v: Vec<Linha> = perfis
                .iter()
                .enumerate()
                .take(20)
                .map(|(i, nome)| {
                    let atual = *nome == a().perfil;
                    Linha { rot: nome.clone(), sub: if atual { t("This window") } else { String::new() }, icone: None, ctls: if atual { Vec::new() } else { vec![(format!("!{}", t("Open")), 200 + i as u16)] } }
                })
                .collect();
            v.push(ln(t("New Profile"), format!("!{}", t("New Profile…")), 15));
            caixa(&mut y, &t("Profiles"), &v);
            // importar do Chrome: cada perfil dele vira um perfil do Safari (ou entra neste)
            let cp = a().chrome_perfis.clone();
            let linhas: Vec<Linha> = if !crate::chrome::instalado() {
                vec![ln(t("Google Chrome isn't installed on this PC."), String::new(), 0)]
            } else if cp.is_empty() {
                vec![ln(t("No Chrome profiles found."), String::new(), 0)]
            } else {
                cp.iter().enumerate().take(19).map(|(i, c)| Linha { rot: c.nome.clone(), sub: c.email.clone(), icone: None, ctls: vec![(t("Import…"), 180 + i as u16)] }).collect()
            };
            caixa(&mut y, &t("Import from Google Chrome"), &linhas);
            if !a().aviso_import.is_empty() {
                let s_ = format!("{} {}", t("Imported:"), a().aviso_import);
                nota(&mut y, &s_);
            }
            nota(&mut y, &t("Bookmarks, history and extensions come over. Passwords and cookies stay in Chrome: Chrome encrypts them so that only Chrome can read them."));
        }
        5 => {
            let mut v: Vec<Linha> = a()
                .extensoes
                .iter()
                .enumerate()
                .take(40)
                .map(|(i, x)| Linha {
                    rot: x.nome.clone(),
                    sub: if x.versao.is_empty() { String::new() } else { format!("{} {}", t("Version"), x.versao) },
                    icone: Some((chave_dom(&x.id), x.icone.clone().unwrap_or_default())),
                    ctls: vec![
                        (if x.ativa { "1".into() } else { "0".into() }, 100 + i as u16),
                        (format!("!{}", t("Remove")), 140 + i as u16),
                        (format!("!{}", if dados::extensoes_ocultas().contains(&x.id) { t("Show in Toolbar") } else { t("Hide in Toolbar") }), (220 + i).min(299) as u16),
                        (format!("!{}", t("Details")), (600 + i).min(699) as u16),
                    ],
                })
                .collect();
            if v.is_empty() {
                v.push(ln(if a().privado { t("Extensions are off in Private Browsing.") } else { t("No extensions installed.") }, String::new(), 0));
            }
            caixa(&mut y, &t("Extensions"), &v);
            if !a().aviso_ext.is_empty() {
                let s_ = a().aviso_ext.clone();
                nota(&mut y, &s_);
            }
            caixa(
                &mut y,
                "",
                &[
                    ln(t("Get extensions from the Chrome Web Store"), format!("!{}", t("Open Store")), 16),
                    ln(t("Import extensions from Google Chrome"), format!("!{}", t("Import…")), 18),
                    ln(t("Load an extension from a folder"), format!("!{}", t("Load Unpacked…")), 17),
                ],
            );
            nota(&mut y, &t("Open an extension's page in the Chrome Web Store and click Add to Safari. Extensions with a button show it in the toolbar, next to the address field."));
        }
        6 => {
            let vin = dados::vinculo();
            let ligado = !vin.pasta.is_empty();
            let quando = if vin.ultimo > 0 { format!("{} {}", t("Last synced:"), data_de(vin.ultimo)) } else { String::new() };
            caixa(
                &mut y,
                &t("Sync with Google Chrome"),
                &[
                    Linha { rot: t("Chrome profile"), sub: quando, icone: None, ctls: vec![(if ligado { vin.nome.clone() } else { t("None") }, 19)] },
                    ln(t("Bookmarks"), b(vin.favoritos), 20),
                    ln(t("History"), b(vin.historico), 21),
                    ln(t("Extensions"), b(vin.extensoes), 22),
                    ln(t("Sync now"), if ligado { format!("!{}", t("Sync Now")) } else { String::new() }, 23),
                ],
            );
            if !a().aviso_import.is_empty() {
                let s_ = format!("{} {}", t("Synced:"), a().aviso_import);
                nota(&mut y, &s_);
            }
            nota(&mut y, &t("Safari brings what's new in the linked Chrome profile every time it opens: bookmarks, sites visited and extensions. Nothing is deleted and nothing is sent back to Chrome. Passwords and cookies stay in Chrome."));
            // entre os computadores do usuário, por uma pasta da nuvem dele
            let pasta = if aj.sync_pasta.is_empty() { t("Off") } else { std::path::Path::new(&aj.sync_pasta).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(aj.sync_pasta.clone()) };
            let mut v = vec![Linha { rot: t("Sync folder"), sub: a().aviso_sync.clone(), icone: None, ctls: vec![(pasta, 49)] }];
            if !aj.sync_pasta.is_empty() {
                v.push(ln(t("Passwords (encrypted with your passphrase)"), b(aj.sync_senhas), 50));
                if aj.sync_senhas {
                    v.push(ln(t("Passphrase"), if crate::sincronia::frase().is_empty() { t("Not Set") } else { "••••••••".into() }, 51));
                }
                v.push(ln(t("Sync now"), format!("!{}", t("Sync Now")), 52));
            }
            caixa(&mut y, &t("Sync Between Computers"), &v);
            nota(&mut y, &t("Choose a folder that OneDrive, Dropbox or Google Drive keeps in sync on every computer. Safari writes this computer's bookmarks, Reading List, history and open tabs there and brings in the other computers' when it opens. Nothing is deleted. Passwords go only if you turn them on, encrypted with a passphrase you type on each computer."));
        }
        8 => {
            caixa(&mut y, &t("AutoFill"), &[ln(t("User names and passwords"), b(aj.autofill_senhas), 32), ln(t("Other forms (addresses, contact info)"), b(aj.autofill_geral), 33)]);
            nota(&mut y, &t("AutoFill is filled in by Safari's web engine and saved in this profile."));
        }
        9 => {
            caixa(
                &mut y,
                &t("Passwords"),
                &[
                    ln(t("Offer to save passwords"), b(aj.autofill_senhas), 32),
                    ln(t("Import passwords from a CSV file (Chrome, Edge, Firefox)"), format!("!{}", t("Import…")), 43),
                    ln(t("Remove all AutoFill data"), format!("!{}", t("Remove All…")), 35),
                ],
            );
            // a lista: só depois do Windows Hello (ou da senha da conta), por 5 minutos
            if crate::senhas::aberta() {
                let v = crate::senhas::lista_ordenada();
                let mut linhas: Vec<Linha> = v
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let i = i as u16;
                        let mostra = crate::senhas::mostrando(&s.id);
                        let sub = format!("{} — {}", if s.usuario.is_empty() { "—".to_string() } else { s.usuario.clone() }, if mostra { s.senha.clone() } else { "••••••••".to_string() });
                        Linha {
                            rot: s.site.clone(),
                            sub,
                            icone: None,
                            ctls: vec![
                                (format!("!{}", t("Delete")), 16000 + i),
                                (format!("!{}", t("Edit…")), 14000 + i),
                                (format!("!{}", if mostra { t("Hide") } else { t("Show") }), 12000 + i),
                                (format!("!{}", t("Copy")), 10000 + i),
                            ],
                        }
                    })
                    .collect();
                if linhas.is_empty() {
                    linhas.push(ln(t("No saved passwords."), String::new(), 0));
                }
                caixa(&mut y, &t("Saved Passwords"), &linhas);
            } else {
                caixa(&mut y, &t("Saved Passwords"), &[ln(t("Unlock with Windows Hello to see your passwords."), format!("!{}", t("Unlock…")), 42)]);
            }
            nota(&mut y, &t("Safari keeps passwords encrypted for your Windows account and fills them in on the sign-in page. To bring passwords from Chrome, export them in Chrome (Settings > Passwords > Export) and import the CSV file here."));
        }
        10 => {
            caixa(
                &mut y,
                &t("Security"),
                &[
                    ln(t("Warn when visiting a fraudulent website"), b(aj.aviso_fraude), 36),
                    ln(t("Enable JavaScript"), b(aj.javascript), 37),
                    ln(t("Block pop-up windows"), b(aj.bloquear_popups), 38),
                ],
            );
            nota(&mut y, &t("Changes to the fraudulent website warning take effect when Safari opens again."));
        }
        11 => {
            // Sites: permissões, zoom e Leitor guardados por site
            let perms = dados::permissoes();
            let nome_tipo = |k: &str| match k {
                "camera" => t("Camera"),
                "microphone" => t("Microphone"),
                "location" => t("Location"),
                "notifications" => t("Notifications"),
                "clipboard" => t("Clipboard"),
                "downloads" => t("Downloads"),
                _ => t("Other"),
            };
            let mut v: Vec<Linha> = perms.iter().enumerate().take(60).map(|(i, (d, k, sim))| Linha { rot: d.clone(), sub: nome_tipo(k), icone: None, ctls: vec![(if *sim { t("Allow") } else { t("Deny") }, 300 + i as u16)] }).collect();
            if v.is_empty() {
                v.push(ln(t("No websites have asked for permissions."), String::new(), 0));
            }
            caixa(&mut y, &t("Permissions"), &v);
            let zs = dados::zoom_sites();
            let mut v: Vec<Linha> = zs.iter().enumerate().take(60).map(|(i, (d, z))| Linha { rot: d.clone(), sub: format!("{}%", (z * 100.0).round() as i32), icone: None, ctls: vec![(format!("!{}", t("Remove")), 400 + i as u16)] }).collect();
            if v.is_empty() {
                v.push(ln(t("No websites with a custom zoom."), String::new(), 0));
            }
            caixa(&mut y, &t("Page Zoom"), &v);
            let ls = dados::leitor_sites();
            let mut v: Vec<Linha> = ls.iter().enumerate().take(60).map(|(i, d)| Linha { rot: d.clone(), sub: String::new(), icone: None, ctls: vec![(format!("!{}", t("Remove")), 500 + i as u16)] }).collect();
            if v.is_empty() {
                v.push(ln(t("No websites open in Reader automatically."), String::new(), 0));
            }
            caixa(&mut y, &t("Reader"), &v);
        }
        _ => {
            let zoom = format!("{}%", (aj.zoom * 100.0).round() as i32);
            caixa(
                &mut y,
                &t("Advanced"),
                &[
                    ln(t("Show full website address"), b(aj.endereco_completo), 24),
                    ln(t("Default page zoom"), zoom, 25),
                    ln(t("Show features for web developers"), b(aj.menu_develop), 26),
                    ln(t("Save articles for offline reading automatically"), b(aj.leitura_offline), 31),
                ],
            );
            // Tradução dentro da página: o serviço e a chave do usuário
            let servico = match aj.traducao_servico.as_str() {
                "deepl" => "DeepL".to_string(),
                "microsoft" => "Microsoft Translator".to_string(),
                _ => t("Google Translate (opens the page)"),
            };
            let mut v = vec![ln(t("Offer to translate pages in other languages"), b(aj.traduzir_oferecer), 45), ln(t("Translation service"), servico, 46)];
            if !aj.traducao_servico.is_empty() {
                v.push(ln(t("API key"), if crate::traducao::chave().is_empty() { t("Not Set") } else { "••••••••".into() }, 47));
            }
            if aj.traducao_servico == "microsoft" {
                v.push(ln(t("Region"), if aj.traducao_regiao.is_empty() { t("Global") } else { aj.traducao_regiao.clone() }, 48));
            }
            caixa(&mut y, &t("Translation"), &v);
            // Resumo da página com o Claude: a chave da API do próprio usuário
            let servico = match aj.resumo_servico.as_str() {
                "claude_code" => t("Claude Code (local)"),
                "codex" => t("Codex (local)"),
                "api" => t("Claude API (key)"),
                "local" => t("This computer only"),
                _ => t("Automatic"),
            };
            caixa(&mut y, &t("Summary"), &[ln(t("Summarize with"), servico, 61), ln(t("Claude API key"), if crate::extras::chave_ia().is_empty() { t("Not Set") } else { "••••••••".into() }, 59)]);
            nota(&mut y, &t("Automatic uses the first one available: Claude Code, then Codex (both already installed and signed in on this computer, run with no tools and read-only), then the API key, then this computer. If one fails, the next one is tried."));
            nota(&mut y, &t("With your Claude API key (console.anthropic.com), View > Summarize Page asks Claude for the summary; the page's text goes out only when you ask. Without a key, Safari picks the page's own key sentences on this computer."));
            nota(&mut y, &t("With a DeepL or Microsoft Translator key, Safari translates the page in place. The page's text is sent to the service only when you click Translate. Without a key, the page opens through Google Translate."));
        }
    }
    a().rolagem_total = (y - y_ini + 40.0 - (corpo.bottom - corpo.top)).max(0.0);
    pop_clip();
}

/// a frase das senhas sincronizadas (campo mascarado; Enter guarda e sincroniza)
fn pedir_frase(r: RectF) {
    field_open(r, "", 13.0, false, |texto, tecla| {
        if tecla == 0x0D && !texto.is_empty() {
            crate::sincronia::guardar_frase(&texto);
            crate::sincronia::sincronizar(true);
            crate::invalidar();
        }
    });
    let fh = app2d::s().field.h;
    if !fh.0.is_null() {
        unsafe {
            let _ = SendMessageW(fh, 0x00CC /* EM_SETPASSWORDCHAR */, WPARAM(0x25CF), LPARAM(0));
        }
    }
}

pub fn mudar_ajuste(k: u16, r: RectF) {
    // Senhas: os botões da lista (copiar, mostrar, editar, apagar) e o desbloqueio
    if k >= 10000 {
        crate::senhas::acao_ajustes(k, r);
        return;
    }
    if k == 42 {
        crate::senhas::desbloquear(r);
        return;
    }
    if k == 43 {
        crate::senhas::escolher_csv();
        return;
    }
    let aj = &mut a().ajustes;
    match k {
        0 => {
            let atual = aj.motor.clone();
            let itens: Vec<Item> = dados::MOTORES.iter().enumerate().map(|(i, m)| Item::new(m.1, i as i32 + 1).checked(m.0 == atual)).collect();
            let id = menu_em(r, &itens);
            if id > 0 {
                a().ajustes.motor = dados::MOTORES[(id - 1) as usize].0.into();
            }
        }
        1 => {
            let c = aj.layout == "compacto";
            let id = menu_em(r, &[Item::new(t("Separate"), 1).checked(!c), Item::new(t("Compact"), 2).checked(c)]);
            if id > 0 {
                a().ajustes.layout = if id == 2 { "compacto".into() } else { "separado".into() };
            }
        }
        2 => aj.sempre_barra_abas = !aj.sempre_barra_abas,
        3 => aj.cor_na_barra = !aj.cor_na_barra,
        4 => aj.bloquear_rastreadores = !aj.bloquear_rastreadores,
        45 => aj.traduzir_oferecer = !aj.traduzir_oferecer,
        61 => {
            let atual = aj.resumo_servico.clone();
            let ops = [
                ("auto", t("Automatic"), true),
                ("claude_code", t("Claude Code (local)"), crate::extras::acha_claude().is_some()),
                ("codex", t("Codex (local)"), crate::extras::acha_codex().is_some()),
                ("api", t("Claude API (key)"), !crate::extras::chave_ia().is_empty()),
                ("local", t("This computer only"), true),
            ];
            let itens: Vec<Item> = ops.iter().enumerate().map(|(i, (k, n, ok))| Item::new(n.clone(), i as i32 + 1).checked(atual == *k).disabled(!ok)).collect();
            let id = menu_em(r, &itens);
            if id > 0 {
                a().ajustes.resumo_servico = ops[(id - 1) as usize].0.into();
            }
        }
        59 => {
            // a chave colada no campo, mascarada (Enter guarda; vazio apaga)
            app2d::field_open(r, "", 13.0, false, |texto, tecla| {
                if tecla == 0x0D {
                    crate::extras::guardar_chave_ia(&texto);
                    crate::invalidar();
                }
            });
            let fh = app2d::s().field.h;
            if !fh.0.is_null() {
                unsafe {
                    let _ = SendMessageW(fh, 0x00CC /* EM_SETPASSWORDCHAR */, WPARAM(0x25CF), LPARAM(0));
                }
            }
            return;
        }
        54 => {
            let atual = aj.rastreio.clone();
            let ops = [("nenhum", t("Off")), ("basico", t("Basic")), ("equilibrado", t("Balanced")), ("estrito", t("Strict"))];
            let itens: Vec<Item> = ops.iter().enumerate().map(|(i, (k, n))| Item::new(n.clone(), i as i32 + 1).checked(atual == *k)).collect();
            let id = menu_em(r, &itens);
            if id > 0 {
                a().ajustes.rastreio = ops[(id - 1) as usize].0.into();
                // vale na hora para as abas abertas (é do perfil do motor)
                for tb in &a().abas {
                    if let Some(wv) = &tb.wv {
                        crate::web::aplicar_perfil(wv);
                    }
                }
            }
        }
        55 => aj.limpar_ao_fechar = !aj.limpar_ao_fechar,
        57 => {
            let atual = aj.suspender_min;
            let ops = [(0, t("Never")), (5, t("After 5 minutes")), (15, t("After 15 minutes")), (30, t("After 30 minutes")), (60, t("After 1 hour"))];
            let itens: Vec<Item> = ops.iter().enumerate().map(|(i, (k, n))| Item::new(n.clone(), i as i32 + 1).checked(atual == *k)).collect();
            let id = menu_em(r, &itens);
            if id > 0 {
                a().ajustes.suspender_min = ops[(id - 1) as usize].0;
            }
        }
        58 => aj.pip_auto = !aj.pip_auto,
        // vale na hora: o próximo quadro já sai com (ou sem) o vidro do rust-glass e as molas
        62 => aj.liquid_glass = !aj.liquid_glass,
        64 => {
            aj.botao_ajustes = !aj.botao_ajustes;
            animar("engrenagem", 420);
        }
        63 => {
            let atual = aj.lateral_sobre;
            let itens = vec![Item::new(t("Beside the Page"), 1).checked(!atual), Item::new(t("Over the Page"), 2).checked(atual)];
            let id = menu_em(r, &itens);
            if id > 0 {
                a().ajustes.lateral_sobre = id == 2;
            }
        }
        49 => {
            // a pasta: as nuvens achadas, outra pasta ou desligado
            let nuvens = crate::sincronia::nuvens();
            let atual = aj.sync_pasta.clone();
            let mut itens: Vec<Item> = nuvens.iter().enumerate().map(|(i, (nome, p))| Item::new(format!("{nome} — {p}"), 10 + i as i32).checked(*p == atual)).collect();
            if !itens.is_empty() {
                itens.push(Item::sep());
            }
            itens.push(Item::new(t("Choose Folder…"), 1));
            itens.push(Item::new(t("Off"), 2).checked(atual.is_empty()));
            match menu_em(r, &itens) {
                1 => {
                    if let Some(p) = crate::extensoes::escolher_pasta_pub() {
                        a().ajustes.sync_pasta = p;
                    }
                }
                2 => a().ajustes.sync_pasta = String::new(),
                k if k >= 10 => {
                    if let Some((_, p)) = nuvens.get((k - 10) as usize) {
                        a().ajustes.sync_pasta = p.clone();
                    }
                }
                _ => {}
            }
            dados::salvar_ajustes(&a().ajustes);
            crate::sincronia::sincronizar(true);
        }
        50 => {
            aj.sync_senhas = !aj.sync_senhas;
            if aj.sync_senhas && crate::sincronia::frase().is_empty() {
                pedir_frase(r);
            }
        }
        51 => {
            pedir_frase(r);
            return;
        }
        52 => crate::sincronia::sincronizar(true),
        46 => {
            let atual = aj.traducao_servico.clone();
            let itens = [
                Item::new(t("Google Translate (opens the page)"), 1).checked(atual.is_empty()),
                Item::new("DeepL".to_string(), 2).checked(atual == "deepl"),
                Item::new("Microsoft Translator".to_string(), 3).checked(atual == "microsoft"),
            ];
            match menu_em(r, &itens) {
                1 => a().ajustes.traducao_servico = String::new(),
                2 => a().ajustes.traducao_servico = "deepl".into(),
                3 => a().ajustes.traducao_servico = "microsoft".into(),
                _ => {}
            }
        }
        47 => {
            // a chave colada no campo (Enter guarda; vazio apaga)
            app2d::field_open(r, "", 13.0, false, |texto, tecla| {
                if tecla == 0x0D {
                    crate::traducao::guardar_chave(&texto);
                    crate::invalidar();
                }
            });
            return;
        }
        48 => {
            let reg = aj.traducao_regiao.clone();
            app2d::field_open(r, &reg, 13.0, false, |texto, tecla| {
                if tecla == 0x0D {
                    a().ajustes.traducao_regiao = texto.trim().to_string();
                    dados::salvar_ajustes(&a().ajustes);
                    crate::invalidar();
                }
            });
            return;
        }
        5 => aj.barra_favoritos = !aj.barra_favoritos,
        6 => aj.inicial_frequentes = !aj.inicial_frequentes,
        7 => aj.inicial_privacidade = !aj.inicial_privacidade,
        8 => aj.inicial_leitura = !aj.inicial_leitura,
        10 => crate::padrao::tornar_padrao(),
        11 => menu_perfis(r),
        12 => crate::comando(cmd::LIMPAR_HIST),
        13 => {
            let s_ = aj.abrir_com == "sessao";
            let id = menu_em(r, &[Item::new(t("A new window"), 1).checked(!s_), Item::new(t("All windows from last session"), 2).checked(s_)]);
            if id > 0 {
                a().ajustes.abrir_com = if id == 2 { "sessao".into() } else { "nova".into() };
            }
        }
        14 => aj.sugestoes = !aj.sugestoes,
        15 => abrir_perfil(&novo_perfil(None)),
        16 => {
            a().vista = Vista::Pagina;
            crate::nova_aba(Some("https://chromewebstore.google.com/category/extensions"), true);
        }
        17 => crate::extensoes::carregar_de_pasta(),
        18 => {
            a().painel = 4;
            a().chrome_perfis = crate::chrome::perfis();
        }
        19 => {
            let cp = crate::chrome::perfis();
            let vin = dados::vinculo();
            let mut itens = vec![Item::new(t("None"), 1).checked(vin.pasta.is_empty()), Item::sep()];
            for (i, c) in cp.iter().enumerate() {
                itens.push(Item::new(c.nome.clone(), 10 + i as i32).checked(c.pasta == vin.pasta));
            }
            let id = menu_em(r, &itens);
            let mut v = vin.clone();
            if id == 1 {
                v.pasta.clear();
                v.nome.clear();
                dados::salvar_vinculo(&v);
            } else if id >= 10 {
                if let Some(c) = cp.get((id - 10) as usize) {
                    v.pasta = c.pasta.clone();
                    v.nome = c.nome.clone();
                    v.ultimo = 0;
                    dados::salvar_vinculo(&v);
                    crate::comando(cmd::SINCRONIZAR);
                }
            }
        }
        20 | 21 | 22 => {
            let mut v = dados::vinculo();
            match k {
                20 => v.favoritos = !v.favoritos,
                21 => v.historico = !v.historico,
                _ => v.extensoes = !v.extensoes,
            }
            dados::salvar_vinculo(&v);
        }
        23 => crate::comando(cmd::SINCRONIZAR),
        24 => aj.endereco_completo = !aj.endereco_completo,
        25 => {
            const Z: [f64; 9] = [0.5, 0.75, 0.85, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75];
            let atual = aj.zoom;
            let itens: Vec<Item> = Z.iter().enumerate().map(|(i, z)| Item::new(format!("{}%", (z * 100.0).round() as i32), i as i32 + 1).checked((z - atual).abs() < 0.01)).collect();
            let id = menu_em(r, &itens);
            if id > 0 {
                let z = Z[(id - 1) as usize];
                a().ajustes.zoom = z;
                for tb in a().abas.iter_mut() {
                    tb.zoom = z;
                    if let Some(c) = &tb.ctl {
                        unsafe {
                            let _ = c.SetZoomFactor(z);
                        }
                    }
                }
            }
        }
        26 => aj.menu_develop = !aj.menu_develop,
        28 => {
            let id = menu_em(r, &[Item::new(t("Downloads"), 1).checked(aj.pasta_downloads.is_empty()), Item::new(t("Other…"), 2).checked(!aj.pasta_downloads.is_empty())]);
            if id == 1 {
                a().ajustes.pasta_downloads.clear();
            } else if id == 2 {
                if let Some(p) = crate::extensoes::escolher_pasta_pub() {
                    a().ajustes.pasta_downloads = p;
                }
            }
        }
        29 => aj.perguntar_download = !aj.perguntar_download,
        30 => {
            const D: [(i64, &str); 6] = [(1, "After one day"), (7, "After one week"), (14, "After two weeks"), (30, "After one month"), (365, "After one year"), (0, "Manually")];
            let atual = aj.remover_hist_dias;
            let itens: Vec<Item> = D.iter().enumerate().map(|(i, (d, n))| Item::new(t(n), i as i32 + 1).checked(*d == atual)).collect();
            let id = menu_em(r, &itens);
            if id > 0 {
                a().ajustes.remover_hist_dias = D[(id - 1) as usize].0;
                dados::podar_historico(a().ajustes.remover_hist_dias);
            }
        }
        31 => aj.leitura_offline = !aj.leitura_offline,
        32 | 33 => {
            if k == 32 {
                aj.autofill_senhas = !aj.autofill_senhas;
            } else {
                aj.autofill_geral = !aj.autofill_geral;
            }
            crate::web::aplicar_seguranca();
        }
        34 | 35 => {
            let q = if k == 34 { t("Remove all saved passwords from Safari?") } else { t("Remove all AutoFill data from Safari?") };
            if message_box(&q, "Safari", MB_OKCANCEL | MB_ICONQUESTION) == IDOK {
                crate::web::limpar_senhas(k == 34);
            }
        }
        36 => aj.aviso_fraude = !aj.aviso_fraude,
        37 => {
            aj.javascript = !aj.javascript;
            crate::web::aplicar_seguranca();
        }
        38 => aj.bloquear_popups = !aj.bloquear_popups,
        39 => aj.inicial_favoritos = !aj.inicial_favoritos,
        40 => {
            let atual = aj.abrir_aba.clone();
            let id = menu_em(r, &[Item::new(t("Start Page"), 1).checked(atual == "inicio"), Item::new(t("Empty Page"), 2).checked(atual == "vazia"), Item::new(t("Homepage"), 3).checked(atual == "home")]);
            if id > 0 {
                a().ajustes.abrir_aba = ["inicio", "vazia", "home"][(id - 1) as usize].into();
            }
        }
        41 => {
            let atual = aj.homepage.clone();
            let tem_pagina = !a().cur().inicio && !a().cur().url.is_empty();
            let id = menu_em(r, &[Item::new(t("Set to Current Page"), 1).disabled(!tem_pagina), Item::new(t("Edit…"), 2), Item::new(t("Remove"), 3).disabled(atual.is_empty())]);
            match id {
                1 => a().ajustes.homepage = a().cur().url.clone(),
                2 => {
                    field_open(rf(r.left - 180.0, r.top, r.right, r.bottom), &atual, 13.0, false, |texto, tecla| {
                        if tecla == 0x0D {
                            let u = dados::para_url(&texto, &a().ajustes.motor);
                            a().ajustes.homepage = u;
                            dados::salvar_ajustes(&a().ajustes);
                        }
                        crate::invalidar();
                    });
                }
                3 => a().ajustes.homepage.clear(),
                _ => {}
            }
        }
        600..=699 => {
            if let Some(x) = a().extensoes.get((k - 600) as usize).cloned() {
                let ps = crate::extensoes::permissoes(&x.pasta);
                let mut itens = vec![Item::new(format!("{} {}", x.nome, x.versao), 0).disabled(true), Item::sep(), Item::new(t("This extension can:"), 0).disabled(true)];
                if ps.is_empty() {
                    itens.push(Item::new(t("No special permissions"), 0).disabled(true));
                }
                for p in ps.iter().take(30) {
                    itens.push(Item::new(format!("• {p}"), 0).disabled(true));
                }
                if x.opcoes.is_some() {
                    itens.push(Item::sep());
                    itens.push(Item::new(t("Options…"), 1));
                }
                if menu_em(r, &itens) == 1 {
                    if let Some(i) = a().extensoes.iter().position(|e| e.id == x.id) {
                        crate::extensoes::abrir_opcoes(i);
                    }
                }
            }
        }
        300..=399 => {
            let mut v = dados::permissoes();
            let i = (k - 300) as usize;
            if i < v.len() {
                let id = menu_em(r, &[Item::new(t("Allow"), 1).checked(v[i].2), Item::new(t("Deny"), 2).checked(!v[i].2), Item::sep(), Item::new(t("Ask"), 3)]);
                match id {
                    1 => v[i].2 = true,
                    2 => v[i].2 = false,
                    3 => {
                        v.remove(i);
                    }
                    _ => {}
                }
                dados::salvar_permissoes(&v);
            }
        }
        400..=499 => {
            if let Some((d, _)) = dados::zoom_sites().get((k - 400) as usize) {
                dados::remover_zoom(d);
            }
        }
        500..=599 => {
            if let Some(d) = dados::leitor_sites().get((k - 500) as usize).cloned() {
                dados::alternar_leitor_site(&d);
            }
        }
        27 => {
            a().vista = Vista::Ajustes;
            a().painel = 5;
        }
        100..=139 => crate::extensoes::ativar((k - 100) as usize),
        140..=179 => remover_extensao((k - 140) as usize),
        180..=199 => importar_chrome((k - 180) as usize, r),
        220..=299 => alternar_extensao_oculta((k - 220) as usize),
        200..=219 => {
            if let Some(p) = dados::perfis().get((k - 200) as usize) {
                let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                shell_open(&exe, Some(&format!("--perfil \"{p}\"")));
            }
        }
        _ => {}
    }
    dados::salvar_ajustes(&a().ajustes);
    crate::reconstruir_menu();
    crate::posicionar();
    crate::invalidar();
}

// ------------------------------------------------------------------ Histórico
static RET_BUSCA_HIST: Global<RectF> = Global::new(rf(0.0, 0.0, 0.0, 0.0));
static FILTRO_ABAS: Global<String> = Global::new(String::new());
static RET_BUSCA_ABAS: Global<RectF> = Global::new(rf(0.0, 0.0, 0.0, 0.0));
/// a Visão Geral das Abas abriu: a busca começa vazia
pub fn limpar_busca_abas() {
    FILTRO_ABAS.get().clear();
}
pub fn editar_busca_abas() {
    let r = *RET_BUSCA_ABAS.get();
    let ft = FILTRO_ABAS.get().clone();
    field_open(rf(r.left + 26.0, r.top + 2.0, r.right - 6.0, r.bottom - 2.0), &ft, 13.0, false, |texto, _tecla| {
        *FILTRO_ABAS.get() = texto;
        a().rolagem = 0.0;
        crate::invalidar();
    });
}

pub fn editar_busca_historico(_r: RectF) {
    let r = *RET_BUSCA_HIST.get();
    let ft = a().filtro.clone();
    field_open(rf(r.left + 26.0, r.top + 2.0, r.right - 6.0, r.bottom - 2.0), &ft, 13.0, false, |texto, _tecla| {
        a().filtro = texto;
        crate::invalidar();
    });
}

fn historico(p: RectF) {
    let e = crate::escuro();
    fill(p, fundo_pagina(), 0.0);
    push_clip(p);
    let w_ = (p.right - p.left - 60.0).min(760.0);
    let x0 = (p.left + p.right) / 2.0 - w_ / 2.0;
    let mut y = p.top + 24.0 - a().rolagem;
    let y_ini = y;
    text(&t("History"), tf("titulo"), rf(x0, y, x0 + w_ - 160.0, y + 32.0), texto_c());
    // a busca (como o campo "Buscar" do Histórico do Safari)
    let bb = rf(x0 + w_ - 400.0, y + 4.0, x0 + w_ - 160.0, y + 28.0);
    fill(bb, if e { rgb(58, 58, 62, 1.0) } else { rgb(255, 255, 255, 1.0) }, if liquid() { 12.0 } else { 6.0 });
    stroke_rect(bb, col(0.0, 0.0, 0.0, 0.1), if liquid() { 12.0 } else { 6.0 }, 0.5);
    icone_lupa(rf(bb.left + 4.0, bb.top, bb.left + 24.0, bb.bottom), cinza_c());
    if app2d::s().field.h.0.is_null() {
        let ft = a().filtro.clone();
        text(if ft.is_empty() { t("Search History") } else { ft }.as_str(), tf("corpo"), rf(bb.left + 26.0, bb.top, bb.right - 6.0, bb.bottom), if a().filtro.is_empty() { cinza_c() } else { texto_c() });
    }
    *RET_BUSCA_HIST.get() = bb;
    hit(bb, Acao::BuscaHistorico);
    let lim = rf(x0 + w_ - 150.0, y + 4.0, x0 + w_, y + 28.0);
    fill(lim, if e { rgb(70, 70, 74, 1.0) } else { rgb(255, 255, 255, 1.0) }, if liquid() { 12.0 } else { 6.0 });
    stroke_rect(lim, col(0.0, 0.0, 0.0, 0.1), if liquid() { 12.0 } else { 6.0 }, 0.5);
    text(&t("Clear History…"), tf("corpoC"), lim, texto_c());
    hit(lim, Acao::LimparHistorico);
    y += 48.0;
    let filtro = a().filtro.to_lowercase();
    let hist: Vec<(usize, dados::Link)> = a().historico.iter().cloned().enumerate().filter(|(_, l)| filtro.is_empty() || l.titulo.to_lowercase().contains(&filtro) || l.url.to_lowercase().contains(&filtro)).collect();
    if hist.is_empty() {
        text(&t("No History"), tf("corpoC"), rf(x0, y + 40.0, x0 + w_, y + 70.0), cinza_c());
    }
    let mut dia_atual = i64::MIN;
    let fuso = fuso_local();
    for (i, l) in hist.iter().take(600).map(|(i, l)| (*i, l)) {
        let dia = (l.quando + fuso).div_euclid(86400);
        if dia != dia_atual {
            dia_atual = dia;
            y += 6.0;
            let hoje = (dados::agora() + fuso).div_euclid(86400);
            let nome = if dia == hoje {
                t("Today")
            } else if dia == hoje - 1 {
                t("Yesterday")
            } else {
                data_de(l.quando + fuso)
            };
            text(&nome, tf("corpoB"), rf(x0, y, x0 + w_, y + 24.0), texto_c());
            y += 28.0;
        }
        let r = rf(x0, y, x0 + w_, y + 28.0);
        if y > p.top - 30.0 && y < p.bottom + 30.0 {
            if quente(&r) {
                fill(r, col(0.0, 0.0, 0.0, if e { 0.0 } else { 0.05 }), 6.0);
                if e {
                    fill(r, col(1.0, 1.0, 1.0, 0.08), 6.0);
                }
            }
            let hm = (l.quando + fuso).rem_euclid(86400);
            text(&format!("{:02}:{:02}", hm / 3600, hm % 3600 / 60), tf("peq"), rf(r.left + 8.0, r.top, r.left + 48.0, r.bottom), cinza_c());
            let ic = rf(r.left + 54.0, r.top + 6.0, r.left + 70.0, r.top + 22.0);
            if let Some(b) = icone_do_site(&l.url, None) {
                desenha_bmp(&b, ic, 1.0);
            } else {
                glifo("\u{E774}", "i12", ic, cinza_c());
            }
            text(&if l.titulo.is_empty() { l.url.clone() } else { l.titulo.clone() }, tf("corpo"), rf(r.left + 78.0, r.top, r.right - 200.0, r.bottom), texto_c());
            text(&dados::dominio(&l.url), tf("corpoR"), rf(r.right - 196.0, r.top, r.right - 8.0, r.bottom), cinza_c());
            hit(r, Acao::Link(3, i));
        }
        y += 28.0;
    }
    a().rolagem_total = (y - y_ini + 40.0 - (p.bottom - p.top)).max(0.0);
    pop_clip();
}
fn fuso_local() -> i64 {
    use comum::windows::Win32::System::Time::*;
    let mut tz = TIME_ZONE_INFORMATION::default();
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { 0 };
    -(bias as i64) * 60
}
/// agora, na hora local ("18/12/2026 14:05")
pub fn hora_agora() -> String {
    let s = dados::agora() + fuso_local();
    let hm = s.rem_euclid(86400);
    format!("{} {:02}:{:02}", data_de(s), hm / 3600, hm % 3600 / 60)
}
fn data_de(s: i64) -> String {
    // dias desde 1970 -> data civil
    let z = s.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    let st = comum::windows::Win32::Foundation::SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, ..Default::default() };
    comum::idioma::date(&st, 1)
}

// ------------------------------------------------------------------ pintura
/// o canto da janela (pt): Sequoia ~10, Tahoe 26 (janela com barra de ferramentas), Golden Gate 16 (MEDIDAS.md)
pub fn raio_janela() -> f32 {
    match a().tema {
        Tema::Sequoia => 10.0,
        Tema::Tahoe => 26.0,
        Tema::Golden => 16.0,
    }
}
fn com_cantos() -> bool {
    !a().tela_cheia && unsafe { !comum::windows::Win32::UI::WindowsAndMessaging::IsZoomed(a().hwnd).as_bool() }
}
/// PNG -> px × px BGRA pré-multiplicado (ícones nos menus)
pub fn png_bgra(png: &[u8], px: u32) -> Option<Vec<u8>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let st = wic.CreateStream().ok()?;
        st.InitializeFromMemory(png).ok()?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let sc_ = wic.CreateBitmapScaler().ok()?;
        sc_.Initialize(&fr, px, px, WICBitmapInterpolationModeFant).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&sc_, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut buf = vec![0u8; (px * px * 4) as usize];
        cv.CopyPixels(std::ptr::null(), px * 4, &mut buf).ok()?;
        Some(buf)
    }
}

fn draw_geo(g: &ID2D1PathGeometry, c: Cor, w_: f32) {
    unsafe {
        if let Ok(b) = rt().CreateSolidColorBrush(&c, None) {
            rt().DrawGeometry(g, &b, w_, None);
        }
    }
}
fn push_geo_layer(g: &ID2D1PathGeometry) {
    unsafe {
        let Ok(layer) = rt().CreateLayer(None) else { return };
        let gm: ID2D1Geometry = match comum::windows::core::Interface::cast(g) {
            Ok(x) => x,
            Err(_) => return,
        };
        let p = D2D1_LAYER_PARAMETERS {
            contentBounds: comum::windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 },
            geometricMask: std::mem::ManuallyDrop::new(Some(gm)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: comum::windows::Foundation::Numerics::Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        rt().PushLayer(&p, &layer);
        let _ = std::mem::ManuallyDrop::into_inner(p.geometricMask);
        *CAMADA.get() = true;
    }
}
fn pop_geo_layer() {
    if std::mem::replace(CAMADA.get(), false) {
        unsafe { rt().PopLayer() };
    }
}
static CAMADA: Global<bool> = Global::new(false);

/// o fio de 1 px em volta da janela (no Mac: escuro por fora e, no escuro, um brilho claro por dentro)
fn borda_janela(l: &Layout) {
    // tudo em pixel físico: o fio ocupa exatamente a 1ª coluna/linha de pixels (e o brilho do escuro a 2ª), que é
    // a margem que a página (janela do motor, posta em pixels) deixa livre. Em pontos (0,5 pt / 1 pt) o fio caía
    // entre dois pixels com escala acima de 100% e ficava desalinhado com a borda da página
    let s_ = sc();
    let px = 1.0 / s_;
    let rr = (raio_janela() * s_).round();
    let e = crate::escuro();
    unsafe {
        if let Some(g) = comum::squircle::squircle(d2d(), rf(0.5 * px, 0.5 * px, l.w - 0.5 * px, l.h - 0.5 * px), (rr - 0.5) * px) {
            draw_geo(&g, if e { col(0.0, 0.0, 0.0, 0.85) } else { col(0.0, 0.0, 0.0, 0.22) }, px);
        }
        if e {
            // o brilho claro de dentro só na moldura (barra, abas): em volta da página ele caía na margem transparente
            // e virava um arquinho claro nos cantos de baixo
            if let Some(g) = comum::squircle::squircle(d2d(), rf(1.5 * px, 1.5 * px, l.w - 1.5 * px, l.h - 1.5 * px), (rr - 1.5) * px) {
                let topo = if a().vista == Vista::Pagina { l.pagina.top } else { l.h };
                rt().PushAxisAlignedClip(&rf(0.0, 0.0, l.w, topo), D2D1_ANTIALIAS_MODE_ALIASED);
                draw_geo(&g, col(1.0, 1.0, 1.0, 0.13), px);
                rt().PopAxisAlignedClip();
            }
        }
    }
}

// ------------------------------------------------------------------ vidro (Liquid Glass)
// Tahoe e Sequoia: a janela desenha numa swap chain da Composição (comum::tahoe::Gfx, por cima das janelas-filhas:
// por baixo, o alvo do vidro (tahoe::frame) falhava com DCOMPOSITION_ERROR_WINDOW_ALREADY_COMPOSED e a lateral ficava transparente) e
// o vidro desfocado do papel de parede (tahoe::frame) aparece onde a barra lateral fica transparente (set_panel),
// como no Finder e nos Ajustes. Golden Gate: a barra lateral é quase chapada (macOS 27), sem vidro.
static GFX: Global<Option<comum::tahoe::Gfx>> = Global::new(None);
static VIDRO_FALHOU: Global<bool> = Global::new(false);
/// a janela desenha sempre pela Composição (em todos os temas): trocar de caminho ao mudar de tema deixava a
/// imagem velha da Composição por cima e a barra "travava" ao voltar para o Golden Gate
fn quer_vidro() -> bool {
    !app2d::modo_foto() && !*VIDRO_FALHOU.get()
}
/// o recorte da barra lateral para o vidro do sistema (o desktop atrás da janela): desligado. O vidro da barra lateral
/// só pode mostrar o que é da própria janela, nunca o que está atrás dela (pedido do usuário)
pub fn vidro_ativo() -> bool {
    false
}
/// o tamanho da swap chain segue a janela (WM_SIZE)
pub fn vidro_tamanho() {
    if let Some(g) = GFX.get().as_mut() {
        let mut r = RECT::default();
        unsafe {
            let _ = comum::windows::Win32::UI::WindowsAndMessaging::GetClientRect(a().hwnd, &mut r);
        }
        if r.right > 0 && r.bottom > 0 {
            g.resize(r.right as u32, r.bottom as u32);
        }
    }
}
/// tema mudou: liga/desliga o vidro
pub fn vidro_tema() {
    let h = a().hwnd;
    if GFX.get().is_some() {
        comum::tahoe::frame(h, true);
        comum::tahoe::size(h, crate::escuro(), false);
        if !vidro_ativo() {
            comum::tahoe::set_panel(h, rf(0.0, 0.0, 0.0, 0.0), 0.0);
        }
    }
}
/// apaga (deixa transparente) uma área já pintada: ali aparece o vidro de baixo
fn furar(r: RectF, rad: f32) {
    unsafe {
        let Ok(dc) = comum::windows::core::Interface::cast::<ID2D1DeviceContext>(rt()) else { return };
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
        fill(r, col(0.0, 0.0, 0.0, 0.0), rad);
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
    }
}

/// o furo da página com a forma da janela do motor: ela tem os cantos de baixo recortados (recortar_paginas, um
/// squircle a k px da borda da janela, de pixels inteiros). Com o furo retangular, o pedaço do canto fora da janela do
/// motor ficava transparente e mostrava o que está atrás da swap chain: um arco claro nos cantos de baixo. Agora o
/// furo segue a mesma curva, sem suavizar (o pixel entra quando o centro está dentro, como na região), e o resto do
/// canto fica com a cor do fundo, igual ao fio das bordas retas
fn furar_pagina(l: &Layout, p: RectF) {
    let k = crate::margem_borda() as f32;
    if k <= 0.0 {
        furar(p, 0.0);
        return;
    }
    let s_ = sc();
    let kd = k / s_;
    let raio = (((raio_janela() * s_).round() - k).max(0.0)) / s_;
    unsafe {
        rt().PushAxisAlignedClip(&p, D2D1_ANTIALIAS_MODE_ALIASED);
        rt().SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        furar(rf(kd, kd, l.w - kd, l.h - kd), raio);
        rt().SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt().PopAxisAlignedClip();
    }
}

pub fn pintar() {
    if quer_vidro() {
        let h = a().hwnd;
        if GFX.get().is_none() {
            match comum::tahoe::Gfx::init(h) {
                Some(g) => {
                    *GFX.get() = Some(g);
                    // o quadro do DWM na janela inteira: senão a superfície do Windows aparecia numa coluna de 1 px
                    // na borda (a "linha vazando" embaixo da barra), como o Arquivador faz com o vidro
                    unsafe {
                        let _ = comum::windows::Win32::Graphics::Dwm::DwmExtendFrameIntoClientArea(h, &comum::windows::Win32::UI::Controls::MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });
                    }
                    comum::tahoe::frame(h, true);
                    comum::tahoe::size(h, crate::escuro(), false);
                    vidro_tamanho();
                }
                None => *VIDRO_FALHOU.get() = true,
            }
        }
        if let Some(g) = GFX.get().as_ref() {
            if g.minimizada() {
                return; // ao restaurar, o WM_SIZE pede o quadro de novo
            }
            if let Some(dc) = g.begin(sc() * 96.0) {
                let alvo: Option<ID2D1RenderTarget> = comum::windows::core::Interface::cast(&dc).ok();
                let pincel = unsafe { dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) }.ok();
                if let (Some(alvo), Some(pincel)) = (alvo, pincel) {
                    app2d::s().rt = Some(alvo);
                    app2d::s().br = Some(pincel);
                    corpo();
                    let _ = g.end();
                    return;
                }
                let _ = g.end();
            }
        }
    }
    if !begin_paint() {
        return;
    }
    corpo();
    end_paint();
}

/// a vista (Ajustes, Histórico...) está entrando em escala (0,94 -> 1): o vidro do rust-glass é desenhado pelo shader
/// direto em pixels, sem a transformação do D2D, e saía fora do lugar (a bolinha dos interruptores fora do trilho)
static ESCALANDO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn escalando() -> bool {
    ESCALANDO.load(std::sync::atomic::Ordering::Relaxed)
}
fn corpo() {
    a().hits.clear();
    // os cantos: fora da curva fica transparente (na janela o recorte já corta; na foto vira o canto de verdade)
    let cantos = com_cantos();
    let mascara = if cantos {
        let l0 = layout();
        clear(col(0.0, 0.0, 0.0, 0.0));
        unsafe { comum::squircle::squircle(d2d(), rf(0.0, 0.0, l0.w, l0.h), (raio_janela() * sc()).round() / sc()) }
    } else {
        None
    };
    if let Some(g) = &mascara {
        push_geo_layer(g);
    }
    if a().tema != Tema::Sequoia && !app2d::modo_foto() {
        // o tema pode ter mudado nos Ajustes do WacOS
    }
    let l = layout();
    if mascara.is_some() {
        fill(rf(0.0, 0.0, l.w, l.h), fundo_pagina(), 0.0);
    } else {
        clear(fundo_pagina());
    }
    let p = l.pagina;
    // área da página
    let pv = anim("vista");
    let escala_vista = pv < 1.0 && a().vista != Vista::Pagina;
    ESCALANDO.store(escala_vista, std::sync::atomic::Ordering::Relaxed);
    if escala_vista {
        let k = 0.94 + 0.06 * pv;
        let (cx, cy) = ((l.barra.left + l.w) / 2.0, (BARRA + l.h) / 2.0);
        unsafe {
            rt().SetTransform(&comum::windows::Foundation::Numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: cx * (1.0 - k), M32: cy * (1.0 - k) });
        }
    }
    match a().vista {
        Vista::VisaoAbas => visao_abas(rf(l.barra.left, BARRA, l.w, l.h)),
        Vista::Ajustes => ajustes(rf(l.barra.left, BARRA, l.w, l.h)),
        Vista::Historico => historico(rf(l.barra.left, BARRA, l.w, l.h)),
        Vista::Favoritos => editar_favoritos(rf(l.barra.left, BARRA, l.w, l.h)),
        Vista::Pdf => crate::pdf::desenhar(rf(l.barra.left, l.pagina.top, l.w, l.h)),
        Vista::Pagina => {
            let tb = a().cur();
            let (inicio, id, mini) = (tb.inicio, tb.id, tb.miniatura.clone());
            if inicio {
                pagina_inicial(p);
            } else if crate::liq::zoom_ativo() {
                // a foto da aba está crescendo do cartão: o fundo (a foto vem por cima, logo abaixo)
                fill(p, fundo_pagina(), 0.0);
            } else if (!a().sugestoes.is_empty() || crate::pagina_coberta()) && !app2d::modo_foto() {
                // digitando no campo: a página vira a imagem dela (a janela-filha não deixa nada por cima)
                match mini.and_then(|png| bitmap((id, 1), &png)) {
                    Some(b) => desenha_bmp(&b, rf(p.left, p.top, p.left + unsafe { b.GetSize() }.width, p.top + unsafe { b.GetSize() }.height), 1.0),
                    None => fill(p, fundo_pagina(), 0.0),
                }
            } else if a().erro_motor {
                fill(p, fundo_pagina(), 0.0);
                let msg = if crate::web::tem_runtime() { t("Safari couldn't start its web engine. Quit Safari and open it again.") } else { t("Safari can't open pages because the Microsoft Edge WebView2 Runtime isn't installed.") };
                text(&msg, tf("corpoC"), rf(p.left, p.top + 80.0, p.right, p.top + 110.0), cinza_c());
            } else if !app2d::modo_foto() && GFX.get().is_some() && crate::web_visivel() {
                // só onde a janela do motor está agora (no meio da animação da barra lateral ela ainda tem o tamanho
                // de antes): o resto fica com a cor da página, nunca o que está atrás da janela
                let posta = crate::pagina_posta();
                let p = rf(p.left.max(posta.left), p.top.max(posta.top), p.right.min(posta.right), p.bottom.min(posta.bottom));
                // a página de verdade é a janela-filha do motor, e a swap chain do Safari fica POR CIMA das janelas-
                // filhas: a área dela tem de ficar transparente, senão o fundo cobre a página ("não aparece nada")
                if p.right > p.left && p.bottom > p.top {
                    furar_pagina(&l, p);
                }
            } else if app2d::modo_foto() {
                // a janela-filha do WebView2 não entra na foto: a imagem da página vem do motor (DevTools)
                if let Some(b) = mini.and_then(|png| bitmap((id, 1), &png)) {
                    desenha_bmp(&b, rf(p.left, p.top, p.left + unsafe { b.GetSize() }.width, p.top + unsafe { b.GetSize() }.height), 1.0);
                } else {
                    fill(p, rgb(255, 255, 255, 1.0), 0.0);
                }
            }
        }
    }
    if escala_vista {
        unsafe {
            rt().SetTransform(&comum::windows::Foundation::Numerics::Matrix3x2::identity());
        }
    }
    ESCALANDO.store(false, std::sync::atomic::Ordering::Relaxed);
    // Animações líquidas: a foto da aba andando entre o cartão da Visão de Abas e a página
    if let Some((id, r, raio)) = crate::liq::zoom_quadro() {
        foto_da_aba(id, r, raio);
    }
    let fv = anim_suave("vista");
    if fv < 1.0 && a().vista != Vista::Pagina {
        fill(rf(l.barra.left, BARRA, l.w, l.h), col(fundo_pagina().r, fundo_pagina().g, fundo_pagina().b, 1.0 - fv), 0.0);
    }
    barra_busca(&l);
    faixa_loja(&l);
    faixa_traducao(&l);
    barra_favoritos(&l);
    barra_abas(&l);
    barra(&l);
    lateral(&l);
    botoes_lateral_animando(&l);
    lista_sugestoes();
    divisoria(&l);
    painel_senha(&l);
    painel_sobre(&l);
    if mascara.is_some() {
        pop_geo_layer();
        borda_janela(&l);
    }
}

/// WM_CTLCOLOREDIT: o campo de texto (endereço ou busca na página) com o fundo do campo desenhado
pub fn cor_campo(dc: HDC) -> LRESULT {
    let c = *COR_CAMPO.get();
    let priv_ = a().privado && a().busca.is_none();
    let to = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    let r = field_colors(dc, colorref(to(c.r), to(c.g), to(c.b)));
    let fundo = if priv_ { c } else { c };
    unsafe {
        SetTextColor(dc, if luminancia(fundo) < 0.5 { COLORREF(0x00F0F0F0) } else { COLORREF(0x001F1D1D) });
    }
    r
}

pub fn ret_campo() -> RectF {
    *RET_CAMPO.get()
}

pub fn abrir_campo_endereco() {
    let r = *RET_CAMPO.get();
    if r.right <= r.left {
        return;
    }
    let url = if a().cur().inicio || a().vista != Vista::Pagina { String::new() } else { a().cur().url.clone() };
    let campo = rf(r.left + 34.0, r.top + 2.0, r.right - 34.0, r.bottom - 2.0);
    // as sugestões usam o histórico; a página atual vira imagem para ficar por baixo da lista
    a().historico = dados::historico();
    a().sugestoes.clear();
    a().sug_sel = -1;
    *LEN_ANTES.get() = url.chars().count();
    {
        let t = a().cur();
        if let (Some(wv), false) = (t.wv.clone(), t.inicio) {
            crate::web::capturar(t.id, &wv);
        }
    }
    let _ = campo;
    field_close();
    let n = url.chars().count();
    *CAMPO.get() = Some(Campo { txt: url.chars().collect(), cur: n, anc: 0, rol: 0.0, arrastando: false });
    unsafe {
        let _ = comum::windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(a().hwnd);
        comum::windows::Win32::UI::WindowsAndMessaging::SetTimer(a().hwnd, 9, 530, None);
    }
    *PISCA.get() = crate::tick();
    crate::invalidar();
}

// ------------------------------------------------------------------ o campo de endereço desenhado pelo Safari
// (o campo do Windows tinha a seleção azul-forte e a fonte GDI; este segue o Safari: seleção clara, cursor que pisca)
pub struct Campo {
    txt: Vec<char>,
    cur: usize,
    anc: usize,
    rol: f32,
    arrastando: bool,
}
static CAMPO: Global<Option<Campo>> = Global::new(None);
static PISCA: Global<u32> = Global::new(0);
static LEN_ANTES: Global<usize> = Global::new(0);

/// foto: o campo aberto com o texto e a parte completada selecionada
pub fn campo_foto(s: &str, digitado: usize) {
    let txt: Vec<char> = s.chars().collect();
    let n = txt.len();
    *CAMPO.get() = Some(Campo { txt, cur: n, anc: digitado.min(n), rol: 0.0, arrastando: false });
}
pub fn campo_ativo() -> bool {
    CAMPO.get().is_some()
}
fn campo_texto() -> String {
    CAMPO.get().as_ref().map(|c| c.txt.iter().collect()).unwrap_or_default()
}
/// teste: põe um texto no campo como se tivesse sido digitado
pub fn campo_definir(s: &str) {
    if let Some(c) = CAMPO.get().as_mut() {
        c.txt = s.chars().collect();
        c.cur = c.txt.len();
        c.anc = c.cur;
    }
    endereco_mudou();
}
/// fecha o campo: Enter vai para o endereço (ou a sugestão escolhida); Esc e clique fora só fecham
pub fn fechar_campo(tecla: i32) {
    let Some(c) = CAMPO.get().take() else { return };
    unsafe {
        let _ = comum::windows::Win32::UI::WindowsAndMessaging::KillTimer(a().hwnd, 9);
    }
    let texto: String = c.txt.iter().collect();
    a().editando = false;
    let escolhida = if a().sug_sel >= 0 { a().sugestoes.get(a().sug_sel as usize).cloned() } else { None };
    a().sugestoes.clear();
    a().sug_sel = -1;
    if tecla == 0x0D {
        // Enter: a sugestão escolhida (as especiais viram ação); com ">", o 1º comando; senão o texto
        let primeira = crate::rapido::sugestoes(&texto).into_iter().find(|x| x.0 == 8).map(|x| x.2);
        match escolhida.map(|s| s.url).or(primeira) {
            Some(u) if crate::rapido::usar(&u) => {}
            Some(u) => crate::ir_para(&u),
            None => crate::ir_para(&texto),
        }
    } else if let Some(wv) = a().abas.get(a().atual).filter(|t| !t.inicio).and_then(|t| t.ctl.clone()) {
        // devolve o foco à página
        unsafe {
            let _ = wv.MoveFocus(webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
    }
    crate::posicionar();
    crate::invalidar();
}
fn sel(c: &Campo) -> (usize, usize) {
    (c.cur.min(c.anc), c.cur.max(c.anc))
}
fn apagar_sel(c: &mut Campo) -> bool {
    let (i, j) = sel(c);
    if i == j {
        return false;
    }
    c.txt.drain(i..j);
    c.cur = i;
    c.anc = i;
    true
}
fn mudou() {
    *PISCA.get() = crate::tick();
    endereco_mudou();
    crate::invalidar();
}
/// a 1ª metade de um caractere fora do BMP (emoji): o WM_CHAR manda as duas metades do UTF-16 separadas
static METADE_ALTA: Global<u32> = Global::new(0);
/// WM_CHAR com o campo aberto
pub fn caracter(ch: u32) -> bool {
    let Some(c) = CAMPO.get().as_mut() else { return false };
    if (0xD800..0xDC00).contains(&ch) {
        *METADE_ALTA.get() = ch;
        return true;
    }
    let ch = if (0xDC00..0xE000).contains(&ch) {
        let alta = std::mem::take(METADE_ALTA.get());
        if alta == 0 {
            return true;
        }
        0x10000 + ((alta - 0xD800) << 10) + (ch - 0xDC00)
    } else {
        ch
    };
    let Some(ch) = char::from_u32(ch) else { return true };
    if ch < ' ' || ch == '\u{7f}' {
        return true; // Enter, Esc, Backspace e os Ctrl+letra vêm pelo WM_KEYDOWN
    }
    apagar_sel(c);
    c.txt.insert(c.cur, ch);
    c.cur += 1;
    c.anc = c.cur;
    mudou();
    true
}
/// WM_KEYDOWN com o campo aberto: true = tratada aqui
pub fn tecla_campo(vk: u16) -> bool {
    // AltGr chega como Ctrl+Alt: com ele a tecla é um caractere (vem pelo WM_CHAR), não Ctrl+A/C/X/V
    let ctrl = crate::ctrl_pressionado() && !crate::altgr();
    let shift = unsafe { (comum::windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x10) as u16 & 0x8000) != 0 };
    match vk {
        0x0D => {
            fechar_campo(0x0D);
            return true;
        }
        0x1B => {
            fechar_campo(0x1B);
            return true;
        }
        0x09 => {
            fechar_campo(0);
            return true;
        }
        0x26 | 0x28 if !a().sugestoes.is_empty() => {
            let n = a().sugestoes.len() as i32;
            let s_ = a().sug_sel;
            a().sug_sel = if vk == 0x28 { (s_ + 1).min(n - 1) } else { (s_ - 1).max(-1) };
            crate::invalidar();
            return true;
        }
        _ => {}
    }
    let Some(c) = CAMPO.get().as_mut() else { return false };
    let n = c.txt.len();
    // o começo da palavra antes/depois (Ctrl+setas, Ctrl+Backspace)
    let palavra_esq = |c: &Campo| {
        let mut k = c.cur;
        while k > 0 && !c.txt[k - 1].is_alphanumeric() {
            k -= 1;
        }
        while k > 0 && c.txt[k - 1].is_alphanumeric() {
            k -= 1;
        }
        k
    };
    let palavra_dir = |c: &Campo| {
        let mut k = c.cur;
        while k < c.txt.len() && !c.txt[k].is_alphanumeric() {
            k += 1;
        }
        while k < c.txt.len() && c.txt[k].is_alphanumeric() {
            k += 1;
        }
        k
    };
    match vk {
        0x25 | 0x27 | 0x24 | 0x23 => {
            let (i, j) = sel(c);
            let novo = match vk {
                0x25 if !shift && i != j => i,
                0x27 if !shift && i != j => j,
                0x25 if ctrl => palavra_esq(c),
                0x27 if ctrl => palavra_dir(c),
                0x25 => c.cur.saturating_sub(1),
                0x27 => (c.cur + 1).min(n),
                0x24 => 0,
                _ => n,
            };
            c.cur = novo;
            if !shift {
                c.anc = novo;
            }
        }
        0x08 => {
            if !apagar_sel(c) && c.cur > 0 {
                let ini = if ctrl { palavra_esq(c) } else { c.cur - 1 };
                c.txt.drain(ini..c.cur);
                c.cur = ini;
                c.anc = ini;
            }
            mudou();
            return true;
        }
        0x2E => {
            if !apagar_sel(c) && c.cur < n {
                let fim = if ctrl { palavra_dir(c) } else { c.cur + 1 };
                c.txt.drain(c.cur..fim);
            }
            mudou();
            return true;
        }
        _ if ctrl => match vk as u8 {
            b'A' => {
                c.anc = 0;
                c.cur = n;
            }
            b'C' | b'X' => {
                let (i, j) = sel(c);
                if i != j {
                    let s: String = c.txt[i..j].iter().collect();
                    clipboard_set_text(a().hwnd, &s);
                    if vk as u8 == b'X' {
                        apagar_sel(c);
                        mudou();
                    }
                }
                return true;
            }
            b'V' => {
                if let Some(s) = clipboard_get_text(a().hwnd) {
                    apagar_sel(c);
                    let s: Vec<char> = s.chars().filter(|ch| *ch != '\r' && *ch != '\n').collect();
                    let k = s.len();
                    for (q, ch) in s.into_iter().enumerate() {
                        c.txt.insert(c.cur + q, ch);
                    }
                    c.cur += k;
                    c.anc = c.cur;
                    mudou();
                }
                return true;
            }
            // os atalhos do Safari (Ctrl+T, Ctrl+W...) seguem para a janela
            _ => return false,
        },
        _ => return false,
    }
    *PISCA.get() = crate::tick();
    crate::invalidar();
    true
}
/// a posição do caractere mais perto de x (pt) dentro do campo
fn indice_em(x: f32) -> usize {
    let Some(c) = CAMPO.get().as_ref() else { return 0 };
    let r = area_texto();
    let f = tf("campoL");
    let alvo = x - r.left + c.rol;
    let mut ant = 0.0;
    for k in 1..=c.txt.len() {
        let s: String = c.txt[..k].iter().collect();
        let w = text_w(f, &s);
        if alvo < (ant + w) / 2.0 {
            return k - 1;
        }
        ant = w;
    }
    c.txt.len()
}
fn area_texto() -> RectF {
    let r = *RET_CAMPO.get();
    rf(r.left + 34.0, r.top, r.right - 34.0, r.bottom)
}
/// clique dentro do campo aberto: põe o cursor (Shift estende; duplo seleciona tudo)
pub fn clique_campo(x: f32, shift: bool, duplo: bool) {
    let k = indice_em(x);
    if let Some(c) = CAMPO.get().as_mut() {
        if duplo {
            c.anc = 0;
            c.cur = c.txt.len();
        } else {
            c.cur = k;
            if !shift {
                c.anc = k;
            }
            c.arrastando = true;
        }
    }
    *PISCA.get() = crate::tick();
    crate::invalidar();
}
pub fn arrastar_campo(x: f32, solto: bool) {
    let k = indice_em(x);
    if let Some(c) = CAMPO.get().as_mut() {
        if c.arrastando {
            c.cur = k;
        }
        if solto {
            c.arrastando = false;
        }
    }
    crate::invalidar();
}
pub fn campo_contem(x: f32, y: f32) -> bool {
    let r = *RET_CAMPO.get();
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
/// o texto, a seleção (azul-clara, como no Mac) e o cursor
fn desenhar_campo_aberto(cor_texto: Cor) {
    let Some(c) = CAMPO.get().as_mut() else { return };
    let r = area_texto();
    let f = tf("campoL");
    let larg = |k: usize| -> f32 {
        if k == 0 {
            0.0
        } else {
            text_w(f, &c.txt[..k].iter().collect::<String>())
        }
    };
    // rola para o cursor ficar à vista
    let xc = larg(c.cur);
    let w = r.right - r.left;
    if xc - c.rol > w - 4.0 {
        c.rol = xc - w + 4.0;
    }
    if xc - c.rol < 0.0 {
        c.rol = xc;
    }
    push_clip(r);
    let (i, j) = sel(c);
    let cy = (r.top + r.bottom) / 2.0;
    if i != j {
        let (x0, x1) = (r.left + larg(i) - c.rol, r.left + larg(j) - c.rol);
        let cor_sel = match (semaforo::grafite(), crate::escuro()) {
            (true, true) => rgb(88, 92, 100, 1.0),
            (true, false) => rgb(208, 211, 216, 1.0),
            (false, true) => rgb(63, 99, 139, 1.0),
            (false, false) => rgb(179, 215, 255, 1.0),
        };
        fill(rf(x0, cy - 9.0, x1, cy + 9.0), cor_sel, 3.0);
    }
    let s: String = c.txt.iter().collect();
    // a caixa do texto do tamanho dele: numa caixa fixa o formato corta com "…" e um endereço longo (rolado para
    // o fim) sumia
    let total = text_w(f, &s) + 40.0;
    text(&s, f, rf(r.left - c.rol, r.top, r.left - c.rol + total.max(w), r.bottom), cor_texto);
    // o cursor pisca (e fica aceso logo depois de digitar)
    let t = crate::tick().wrapping_sub(*PISCA.get());
    if i == j && (t / 530) % 2 == 0 {
        let x = r.left + xc - c.rol;
        fill(rf(x, cy - 8.5, x + 1.5, cy + 8.5), azul(), 0.75);
    }
    pop_clip();
}

/// uma linha da lista de sugestões: 0 principal resultado, 1 buscar no motor, 2 favorito/histórico
#[derive(Clone, Debug)]
pub struct Sugestao {
    pub tipo: u8,
    pub titulo: String,
    pub url: String,
}

/// EN_CHANGE do campo de endereço: refaz as sugestões e completa o domínio (como o Safari)
pub fn endereco_mudou() {
    if !campo_ativo() {
        return;
    }
    let texto = campo_texto();
    let q = texto.trim().to_string();
    let cresceu = texto.chars().count() > *LEN_ANTES.get();
    *LEN_ANTES.get() = texto.chars().count();
    a().sug_sel = -1;
    if q.is_empty() {
        a().sugestoes.clear();
        crate::posicionar();
        crate::invalidar();
        return;
    }
    if !a().ajustes.sugestoes {
        a().sugestoes.clear();
        return;
    }
    let links = dados::sugestoes(&q, &a().favoritos, &a().historico, 7);
    let ql = q.to_lowercase();
    let mut v = Vec::new();
    // o que o campo faz além de sites (rapido.rs): conta, conversão, atalho "@", "Ir para a Aba" e os comandos ">"
    let especiais = crate::rapido::sugestoes(&q);
    let so_comandos = q.starts_with('>');
    for (tipo, titulo, url) in especiais {
        v.push(Sugestao { tipo, titulo, url });
    }
    let links = if so_comandos { Vec::new() } else { links };
    let topo = links.first().filter(|l| {
        let d = dados::dominio(&l.url).to_lowercase();
        d.trim_start_matches("www.").starts_with(&ql) || d.starts_with(&ql)
    });
    if let Some(l) = topo {
        v.push(Sugestao { tipo: 0, titulo: if l.titulo.is_empty() { dados::dominio(&l.url) } else { l.titulo.clone() }, url: l.url.clone() });
    }
    if !so_comandos {
        v.push(Sugestao { tipo: 1, titulo: q.clone(), url: dados::url_de_busca(&q, &a().ajustes.motor) });
    }
    for l in links.iter().skip(if topo.is_some() { 1 } else { 0 }) {
        v.push(Sugestao { tipo: 2, titulo: if l.titulo.is_empty() { dados::dominio(&l.url) } else { l.titulo.clone() }, url: l.url.clone() });
    }
    // completa o domínio do principal resultado enquanto digita (só ao acrescentar letras, nunca ao apagar)
    // (com espaço no fim também não: "goo " é o começo de uma busca, não de "google.com")
    if cresceu && !so_comandos && !q.contains(' ') && !q.contains('/') && texto.trim_start() == q {
        if let Some(l) = topo {
            let d = dados::dominio(&l.url);
            let d = d.trim_start_matches("www.");
            let dl = d.to_lowercase();
            if dl.starts_with(&ql) && dl.len() > ql.len() {
                // o resto do domínio entra selecionado: continuar digitando substitui, Enter aceita
                let completo = format!("{}{}", texto.trim_start(), &d[ql.len()..]);
                if let Some(c) = CAMPO.get().as_mut() {
                    let ini = texto.trim_start().chars().count();
                    c.txt = completo.chars().collect();
                    c.anc = c.txt.len();
                    c.cur = ini;
                    // a seleção vai do fim digitado ao fim do domínio
                    std::mem::swap(&mut c.anc, &mut c.cur);
                    c.anc = ini;
                    c.cur = c.txt.len();
                    *LEN_ANTES.get() = ini;
                }
            }
        }
    }
    if a().sugestoes.is_empty() {
        animar("sug", 170);
    }
    a().sugestoes = v;
    crate::posicionar();
    crate::invalidar();
}

/// a lista de sugestões embaixo do campo (por cima da página, que fica como imagem enquanto se digita)
fn lista_sugestoes() {
    if a().sugestoes.is_empty() || !a().editando {
        crate::liq::esquecer("sug");
        return;
    }
    let campo = *RET_CAMPO.get();
    let e = crate::escuro();
    let larg = (campo.right - campo.left).max(420.0);
    let x0 = ((campo.left + campo.right) / 2.0 - larg / 2.0).max(8.0);
    let linha_h = 30.0;
    let cab_h = 24.0;
    // as linhas e os cabeçalhos
    let mut itens: Vec<(Option<String>, Option<usize>)> = Vec::new();
    let mut ultimo = 255u8;
    for (k, sg) in a().sugestoes.iter().enumerate() {
        let tipo = if sg.tipo == 1 { 1 } else { sg.tipo };
        if tipo != ultimo {
            let cab = match tipo {
                0 => t("Top Hit"),
                1 => format!("{} {}", dados::nome_motor(&a().ajustes.motor), t("Search")),
                5 => t("Answer"),
                6 => t("Search Shortcut"),
                7 => t("Switch to Tab"),
                8 => t("Commands"),
                _ => t("Bookmarks and History"),
            };
            itens.push((Some(cab), None));
            ultimo = tipo;
        }
        itens.push((None, Some(k)));
    }
    let altura: f32 = itens.iter().map(|x| if x.0.is_some() { cab_h } else { linha_h }).sum::<f32>() + 12.0;
    let caixa = rf(x0, campo.bottom + 6.0, x0 + larg, campo.bottom + 6.0 + altura);
    let rad = if a().tema == Tema::Sequoia { 10.0 } else { 16.0 };
    // Animações líquidas: a lista sai do campo (o Surgir dos popups do rust-glass) num vidro grosso e as linhas
    // aparecem depois que a forma se abre; senão a cortina de sempre
    let (forma, rad_f, mostrar) = match crate::liq::surgir("sug", true, campo, caixa) {
        Some(q) => {
            if !crate::liq::corpo_popup(&q, e) {
                fill(q.shape, if e { rgb(44, 44, 46, 0.98) } else { rgb(250, 250, 252, 0.98) }, q.raio);
            }
            push_clip(q.shape);
            (q.shape, q.raio, q.show)
        }
        None => {
            let abre = anim("sug");
            push_clip(rf(caixa.left - 30.0, caixa.top - 10.0, caixa.right + 30.0, caixa.top + (altura + 40.0) * abre));
            sombra(caixa, rad, 2.0);
            fill(caixa, if e { rgb(44, 44, 46, 0.98) } else { rgb(250, 250, 252, 0.98) }, rad);
            (caixa, rad, 1.0)
        }
    };
    stroke_rect(inflate(forma, -0.5), if e { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.1) }, rad_f - 0.5, 1.0);
    crate::liq::camada_inicio(mostrar);
    let mut y = caixa.top + 6.0;
    for (cab, k) in itens {
        if let Some(c) = cab {
            text(&c, tf("latB"), rf(caixa.left + 16.0, y, caixa.right - 16.0, y + cab_h), cinza_c());
            y += cab_h;
            continue;
        }
        let k = k.unwrap_or(0);
        let sg = a().sugestoes[k].clone();
        let r = rf(caixa.left + 6.0, y, caixa.right - 6.0, y + linha_h);
        let sel = a().sug_sel == k as i32 || (a().sug_sel < 0 && quente(&r));
        if sel {
            fill(r, azul(), 7.0);
        }
        let tc = if sel { rgb(255, 255, 255, 1.0) } else { texto_c() };
        let t2 = if sel { rgb(255, 255, 255, 0.8) } else { cinza_c() };
        let ic = rf(r.left + 10.0, r.top + 7.0, r.left + 26.0, r.top + 23.0);
        if sg.tipo >= 5 {
            // resposta, atalho, aba aberta, comando: um glifo e o texto
            let g = match sg.tipo {
                5 => "\u{E8EF}",
                6 => "\u{E721}",
                7 => "\u{E8A9}",
                _ => "\u{E756}",
            };
            glifo(g, "i12", ic, t2);
            text(&sg.titulo, tf("corpo"), rf(ic.right + 10.0, r.top, r.right - 10.0, r.bottom), tc);
        } else if sg.tipo == 1 {
            icone_lupa(ic, tc);
            text(&sg.titulo, tf("corpo"), rf(ic.right + 10.0, r.top, r.right - 10.0, r.bottom), tc);
        } else {
            if let Some(b) = icone_do_site(&sg.url, None) {
                desenha_bmp(&b, ic, 1.0);
            } else {
                glifo("\u{E774}", "i12", ic, t2);
            }
            let tw = text_w(tf("corpo"), &sg.titulo).min((r.right - r.left) * 0.6);
            text(&sg.titulo, tf("corpo"), rf(ic.right + 10.0, r.top, ic.right + 10.0 + tw, r.bottom), tc);
            let d = dados::dominio(&sg.url);
            text(&format!("— {}", d.trim_start_matches("www.")), tf("corpo"), rf(ic.right + 16.0 + tw, r.top, r.right - 10.0, r.bottom), t2);
        }
        hit(r, Acao::Sugestao(k));
        y += linha_h;
    }
    crate::liq::camada_fim(mostrar);
    pop_clip();
}

pub fn editar_busca() {
    let r = *RET_BUSCA.get();
    if r.right <= r.left {
        // a barra ainda não foi desenhada: desenha e abre
        crate::invalidar();
        unsafe {
            let _ = comum::windows::Win32::Graphics::Gdi::UpdateWindow(a().hwnd);
        }
    }
    let r = *RET_BUSCA.get();
    if r.right <= r.left {
        return;
    }
    let texto = a().busca.as_ref().map(|b| b.texto.clone()).unwrap_or_default();
    field_open(rf(r.left + 26.0, r.top + 2.0, r.right - 84.0, r.bottom - 2.0), &texto, 13.0, false, |texto, tecla| {
        if tecla == 0x0D {
            crate::busca_mudou(texto, true);
            // o campo fecha com o Enter; reabre para continuar buscando (Enter = próxima)
            if a().busca.is_some() {
                editar_busca();
            }
        } else if tecla == 0x1B {
            crate::comando(cmd::BUSCAR);
        }
    });
}

// ------------------------------------------------------------------ menus (vidro do WacOS)
/// History > Clear History…: o período, como no Safari
pub fn menu_limpar_historico() {
    let itens = [
        Item::new(t("Clear the Last Hour"), 1),
        Item::new(t("Clear Today"), 2),
        Item::new(t("Clear Today and Yesterday"), 3),
        Item::sep(),
        Item::new(t("Clear All History"), 4),
    ];
    let agora = dados::agora();
    let fuso = fuso_local();
    let meia_noite = (agora + fuso).div_euclid(86400) * 86400 - fuso;
    let desde = match menu_em(*RET_CAMPO.get(), &itens) {
        1 => agora - 3600,
        2 => meia_noite,
        3 => meia_noite - 86400,
        4 => 0,
        _ => return,
    };
    crate::limpar_historico_desde(desde);
}

fn menu_em(r: RectF, itens: &[Item]) -> i32 {
    let s_ = sc();
    let p = to_screen(a().hwnd, (r.left * s_) as i32, ((r.bottom + 4.0) * s_) as i32);
    let id = mostrar_menu(p, itens);
    *ULTIMO_MENU.get() = id;
    crate::invalidar();
    id
}
static ULTIMO_MENU: Global<i32> = Global::new(0);
fn menu_ultimo() -> i32 {
    *ULTIMO_MENU.get()
}

/// abre um menu de vidro vigiando os cliques na página: a página é uma janela do motor (outro processo) e o laço do
/// menu não via o clique, então o menu não fechava ao clicar nela
pub fn mostrar_menu(p: POINT, itens: &[Item]) -> i32 {
    *BOTAO_ANTES.get() = true;
    unsafe {
        comum::windows::Win32::UI::WindowsAndMessaging::SetTimer(a().hwnd, 6, 30, None);
    }
    let id = ctxmenu::show_items(a().hwnd, p, itens);
    unsafe {
        let _ = comum::windows::Win32::UI::WindowsAndMessaging::KillTimer(a().hwnd, 6);
    }
    id
}
/// timer 6: botão apertado em cima da janela do Safari (fora do menu) fecha o menu aberto
static BOTAO_ANTES: Global<bool> = Global::new(true);
pub fn vigiar_menu() {
    use comum::windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
    use comum::windows::Win32::UI::WindowsAndMessaging::*;
    if !ctxmenu::is_open() {
        return;
    }
    unsafe {
        let apertado = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| (GetAsyncKeyState(k.0 as i32) as u16 & 0x8000) != 0);
        // só um clique NOVO fecha: o botão ainda apertado do clique que abriu o menu fechava ele na hora
        let antes = std::mem::replace(BOTAO_ANTES.get(), apertado);
        if !apertado || antes {
            return;
        }
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let w = WindowFromPoint(c);
        if !w.0.is_null() && GetAncestor(w, GA_ROOT) == a().hwnd {
            ctxmenu::close();
        }
    }
}

pub fn menu_pagina(r: RectF) {
    let leitor = a().cur().leitor;
    let z = (a().cur().zoom * 100.0).round() as i32;
    let titulo = a().cur().titulo.clone();
    let dom = dados::dominio(&a().cur().url);
    let aj = a().ajustes.clone();
    let mut itens = vec![
        Item::new(if titulo.is_empty() { dados::dominio(&a().cur().url) } else { titulo.chars().take(48).collect::<String>() }, 0).disabled(true),
        Item::new(if leitor { t("Hide Reader") } else { t("Show Reader") }, 1).shortcut("Ctrl+Shift+R"),
    ];
    if leitor {
        // o menu do Leitor: fonte, tamanho e tema
        let fontes = [("sistema", "San Francisco"), ("newyork", "New York"), ("georgia", "Georgia"), ("palatino", "Palatino")];
        itens.push(Item::new(t("Font"), 0).sub(fontes.iter().enumerate().map(|(i, (k, n))| Item::new(*n, 30 + i as i32).checked(aj.leitor_fonte == *k)).collect()));
        let temas = [("auto", t("Automatic")), ("branco", t("White")), ("sepia", t("Sepia")), ("cinza", t("Gray")), ("preto", t("Black"))];
        itens.push(Item::new(t("Theme"), 0).sub(temas.iter().enumerate().map(|(i, (k, n))| Item::new(n.clone(), 40 + i as i32).checked(aj.leitor_tema == *k)).collect()));
        itens.push(Item::new(t("Bigger Text"), 20));
        itens.push(Item::new(t("Smaller Text"), 21));
    }
    itens.push(Item::new(t("Use Reader Automatically on This Website"), 22).checked(dados::leitor_sites().contains(&dom)).disabled(dom.is_empty()));
    itens.push(Item::new(t("Listen to Page"), 23));
    itens.push(Item::sep());
    itens.push(Item::new(t("Picture in Picture"), 24));
    itens.push(Item::new(t("Video Viewer"), 25));
    itens.push(Item::sep());
    itens.extend(vec![
        Item::new(t("Show Highlights"), 2),
        Item::sep(),
        Item::new(format!("{} ({z}%)", t("Zoom")), 0).disabled(true),
        Item::new(t("Zoom In"), 3).shortcut("Ctrl++"),
        Item::new(t("Zoom Out"), 4).shortcut("Ctrl+-"),
        Item::new(t("Actual Size"), 5).shortcut("Ctrl+0"),
        Item::sep(),
        Item::new(t("Find…"), 6).shortcut("Ctrl+F"),
        Item::new(t("Hide Distracting Items…"), 9),
        Item::new(t("Privacy Report"), 7),
        Item::new(t("Show Page Source"), 8).shortcut("Ctrl+Alt+U"),
    ]);
    let wv = a().cur().wv.clone();
    let reaplicar = |wv: &Option<webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2>| {
        dados::salvar_ajustes(&a().ajustes);
        if let Some(w) = wv {
            crate::web::leitor(w, true, crate::escuro());
        }
    };
    match menu_em(r, &itens) {
        x @ 30..=33 => {
            a().ajustes.leitor_fonte = ["sistema", "newyork", "georgia", "palatino"][(x - 30) as usize].into();
            reaplicar(&wv);
        }
        x @ 40..=44 => {
            a().ajustes.leitor_tema = ["auto", "branco", "sepia", "cinza", "preto"][(x - 40) as usize].into();
            reaplicar(&wv);
        }
        20 | 21 => {
            let d = if menu_ultimo() == 20 { 2 } else { -2 };
            a().ajustes.leitor_tam = (a().ajustes.leitor_tam + d).clamp(14, 36);
            reaplicar(&wv);
        }
        22 => dados::alternar_leitor_site(&dom),
        23 => {
            if let Some(w) = &wv {
                crate::web::ouvir(w);
            }
        }
        24 | 25 => {
            if let Some(w) = &wv {
                crate::web::video(w, menu_ultimo() == 24);
            }
        }
        1 => crate::comando(cmd::LEITOR),
        2 => {
            if let Some(wv) = a().cur().wv.clone() {
                crate::web::destaques(&wv, |s| {
                    *DESTAQUES.get() = s;
                    unsafe {
                        let _ = comum::windows::Win32::UI::WindowsAndMessaging::PostMessageW(a().hwnd, crate::WM_CMD, WPARAM(cmd_destaques() as usize), LPARAM(0));
                    }
                });
            }
        }
        3 => crate::comando(cmd::ZOOM_MAIS),
        4 => crate::comando(cmd::ZOOM_MENOS),
        5 => crate::comando(cmd::ZOOM_REAL),
        6 => crate::comando(cmd::BUSCAR),
        7 => {
            let (total, por, sites) = dados::privacidade();
            let mut s = format!("{} {} {}\n{} {}", t("In the last 30 days, Safari has prevented"), total, t("trackers from profiling you."), sites, t("websites contacted trackers"));
            if !a().ajustes.bloquear_rastreadores {
                s = format!("{}\n\n{s}", t("Tracker blocking is off. Turn on Prevent cross-site tracking in Settings > Privacy."));
            }
            for (n, c) in por.iter().take(5) {
                s.push_str(&format!("\n• {n} ({c})"));
            }
            message_box(&s, &t("Privacy Report"), MB_OK | MB_ICONINFORMATION);
        }
        8 => crate::comando(cmd::CODIGO),
        9 => {
            // Ocultar Itens que Distraem: clique no que quiser esconder (o próximo clique na página some com o elemento)
            if let Some(wv) = a().cur().wv.clone() {
                crate::web::script(&wv, "(function(){var h=function(e){e.preventDefault();e.stopPropagation();var t=e.target;t.style.transition='opacity .35s,transform .35s';t.style.opacity='0';t.style.transform='scale(.9)';setTimeout(function(){t.style.display='none';},360);document.removeEventListener('click',h,true);document.body.style.cursor='';};document.addEventListener('click',h,true);document.body.style.cursor='crosshair';})()", |_| {});
            }
        }
        _ => {}
    }
}
static DESTAQUES: Global<String> = Global::new(String::new());
pub const fn cmd_destaques() -> u16 {
    720
}
pub fn mostrar_destaques() {
    let s = DESTAQUES.get().clone();
    let r = *RET_CAMPO.get();
    let mut itens = vec![Item::new(t("Highlights"), 0).disabled(true)];
    if s.trim().is_empty() {
        itens.push(Item::new(t("No highlights on this page."), 0).disabled(true));
    }
    for l in s.lines().filter(|l| !l.trim().is_empty()).take(6) {
        let l: String = l.chars().take(70).collect();
        itens.push(Item::new(l, 1));
    }
    if menu_em(r, &itens) == 1 {
        clipboard_set_text(a().hwnd, &s);
    }
}

pub fn menu_compartilhar() {
    let (titulo, url) = (a().cur().titulo.clone(), a().cur().url.clone());
    if url.is_empty() {
        return;
    }
    let l = layout();
    let r = rf(l.w - 130.0, 8.0, l.w - 90.0, 44.0);
    let itens = vec![
        Item::new(if titulo.is_empty() { dados::dominio(&url) } else { titulo.chars().take(44).collect::<String>() }, 0).disabled(true),
        Item::sep(),
        Item::new(t("Email This Page"), 1),
        Item::new(t("Email Link to This Page"), 2),
        Item::new(t("Notes"), 7),
        Item::new(t("Reminders"), 8),
        Item::new(t("Add to Reading List"), 3),
        Item::new(t("Add Bookmark"), 4),
        Item::sep(),
        Item::new(t("Copy"), 5),
        Item::new(t("Show QR Code for Page"), 9),
        Item::new(t("Print…"), 6),
    ];
    match menu_em(r, &itens) {
        1 | 2 => {
            let corpo = if titulo.is_empty() { url.clone() } else { format!("{titulo}\n{url}") };
            shell_open(&format!("mailto:?subject={}&body={}", dados::codifica(&titulo).replace('+', "%20"), dados::codifica(&corpo).replace('+', "%20")), None);
        }
        3 => crate::comando(cmd::ADD_LEITURA),
        9 => crate::comando(cmd::QR_CODE),
        4 => crate::comando(cmd::ADD_FAVORITO),
        5 => {
            clipboard_set_text(a().hwnd, &url);
        }
        6 => crate::comando(cmd::IMPRIMIR),
        7 | 8 => {
            // Notas e Lembretes do WacOS recebem o link pela área de transferência e abrem
            clipboard_set_text(a().hwnd, &format!("{titulo}\n{url}"));
            let exe = exe_dir().join(if menu_compartilhar_alvo_notas() { nomes::EXE_NOTES } else { nomes::EXE_REMINDERS });
            if exe.exists() {
                shell_open(&exe.to_string_lossy(), None);
            }
        }
        _ => {}
    }
}
fn menu_compartilhar_alvo_notas() -> bool {
    true
}

pub fn menu_downloads() {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2DownloadOperation;
    let l = layout();
    let r = rf(l.w - 170.0, 8.0, l.w - 130.0, 44.0);
    let mut itens = vec![Item::new(t("Downloads"), 0).disabled(true)];
    let mb = |b: i64| if b >= 1 << 20 { format!("{:.1} MB", b as f64 / 1048576.0) } else { format!("{} KB", (b / 1024).max(1)) };
    // cada download com as ações dele (abrir, mostrar no Finder, pausar/continuar, cancelar, tirar da lista)
    for (i, d) in a().downloads.iter().enumerate().rev().take(12) {
        let nome = std::path::Path::new(&d.caminho).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let estado = match d.estado {
            1 => mb(d.total.max(d.recebido)),
            2 => t("Stopped"),
            _ if d.pausado => format!("{} — {}", t("Paused"), mb(d.recebido)),
            _ => format!("{} {} {}", mb(d.recebido), t("of"), if d.total > 0 { mb(d.total) } else { "?".into() }),
        };
        let base = 1000 + i as i32 * 10;
        let mut sub = Vec::new();
        if d.estado == 1 {
            sub.push(Item::new(t("Open"), base + 1));
        }
        sub.push(Item::new(t("Show in Finder"), base + 2));
        if d.estado == 0 {
            sub.push(if d.pausado { Item::new(t("Resume"), base + 4) } else { Item::new(t("Pause"), base + 3) });
            sub.push(Item::new(t("Cancel"), base + 5));
        }
        sub.push(Item::sep());
        sub.push(Item::new(t("Remove from List"), base + 6));
        itens.push(Item::new(format!("{nome} — {estado}"), 0).sub(sub));
    }
    if a().downloads.is_empty() {
        itens.push(Item::new(t("No Items"), 0).disabled(true));
    }
    itens.push(Item::sep());
    itens.push(Item::new(t("Clear"), 1).disabled(a().downloads.iter().all(|d| d.estado == 0)));
    let mostrar = |caminho: &str| {
        // a pasta com o download selecionado, como no Safari do Mac
        let finder = exe_dir().join(nomes::EXE_FINDER);
        if finder.exists() && !caminho.is_empty() {
            shell_open(&finder.to_string_lossy(), Some(&format!("--selecionar {}", comum::aspas_caminho(caminho))));
        } else if !caminho.is_empty() {
            shell_open("explorer.exe", Some(&format!("/select,\"{caminho}\"")));
        }
    };
    let id = menu_em(r, &itens);
    match id {
        1 => a().downloads.retain(|d| d.estado == 0),
        x if x >= 1000 => {
            let (i, k) = (((x - 1000) / 10) as usize, (x - 1000) % 10);
            let Some(d) = a().downloads.get_mut(i) else { return };
            let op: Option<ICoreWebView2DownloadOperation> = d.op.clone();
            unsafe {
                match k {
                    1 => {
                        shell_open(&d.caminho.clone(), None);
                    }
                    2 => mostrar(&d.caminho.clone()),
                    3 => {
                        if let Some(o) = op {
                            let _ = o.Pause();
                            d.pausado = true;
                        }
                    }
                    4 => {
                        if let Some(o) = op {
                            let _ = o.Resume();
                            d.pausado = false;
                            let _ = comum::windows::Win32::UI::WindowsAndMessaging::SetTimer(a().hwnd, 2, 500, None);
                        }
                    }
                    5 => {
                        if let Some(o) = op {
                            let _ = o.Cancel();
                        }
                    }
                    6 => {
                        a().downloads.remove(i);
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    crate::invalidar();
}

// ------------------------------------------------------------------ favoritos: pastas e Editar Favoritos
/// o menu com os favoritos de uma pasta (Página Inicial, barra de favoritos, barra lateral)
pub fn menu_pasta(k: usize, r: RectF) {
    let pastas = dados::pastas(&a().favoritos);
    let Some(p) = pastas.get(k).cloned() else { return };
    let mut itens: Vec<Item> = Vec::new();
    for (i, f) in a().favoritos.iter().enumerate() {
        if f.pasta == p {
            itens.push(Item::new(f.titulo.clone(), 10 + i as i32));
        }
    }
    itens.push(Item::sep());
    itens.push(Item::new(t("Open in New Tabs"), 1));
    match menu_em(r, &itens) {
        1 => {
            let urls: Vec<String> = a().favoritos.iter().filter(|f| f.pasta == p).map(|f| f.url.clone()).collect();
            for u in urls {
                crate::nova_aba(Some(&u), false);
            }
        }
        x if x >= 10 => {
            if let Some(f) = a().favoritos.get((x - 10) as usize) {
                crate::ir_para(&f.url.clone());
            }
        }
        _ => {}
    }
    crate::invalidar();
}

fn salvar_favs() {
    dados::salvar_favoritos(&a().favoritos);
    crate::reconstruir_menu();
    crate::invalidar();
}

/// Editar Favoritos: renomear, mover, apagar, subir
pub fn editar_favorito(op: u8, i: usize, r: RectF) {
    if i >= a().favoritos.len() {
        return;
    }
    match op {
        0 => crate::ir_para(&a().favoritos[i].url.clone()),
        1 => {
            let titulo = a().favoritos[i].titulo.clone();
            field_open(rf(r.left, r.top + 4.0, r.right, r.bottom - 4.0), &titulo, 13.0, false, move |texto, tecla| {
                if tecla == 0x0D && !texto.trim().is_empty() {
                    if let Some(f) = a().favoritos.get_mut(i) {
                        f.titulo = texto.trim().to_string();
                    }
                    salvar_favs();
                }
            });
        }
        2 => {
            let pastas = dados::pastas(&a().favoritos);
            let atual = a().favoritos[i].pasta.clone();
            let mut itens = vec![Item::new(t("Favorites"), 1).checked(atual.is_empty()), Item::sep()];
            for (k, p) in pastas.iter().enumerate() {
                itens.push(Item::new(p.clone(), 10 + k as i32).checked(*p == atual));
            }
            match menu_em(r, &itens) {
                1 => a().favoritos[i].pasta.clear(),
                x if x >= 10 => {
                    if let Some(p) = pastas.get((x - 10) as usize) {
                        a().favoritos[i].pasta = p.clone();
                    }
                }
                _ => return,
            }
            salvar_favs();
        }
        3 => {
            a().favoritos.remove(i);
            salvar_favs();
        }
        4 => {
            // sobe dentro da mesma pasta
            let p = a().favoritos[i].pasta.clone();
            if let Some(j) = (0..i).rev().find(|j| a().favoritos[*j].pasta == p) {
                a().favoritos.swap(i, j);
                salvar_favs();
            }
        }
        _ => {}
    }
}

pub fn favoritos_geral(op: u16, r: RectF) {
    match op {
        0 => {
            // a pasta nova aparece com um favorito de exemplo? Não: pasta vazia não existe no arquivo, então ela
            // nasce com a página atual dentro (ou fica para o próximo favorito movido para ela)
            let mut n = 1;
            let pastas = dados::pastas(&a().favoritos);
            while pastas.contains(&format!("{} {n}", t("New Folder"))) {
                n += 1;
            }
            let nome = format!("{} {n}", t("New Folder"));
            let (tt, u) = (a().cur().titulo.clone(), a().cur().url.clone());
            if u.is_empty() {
                message_box(&t("Open a page first: the new folder starts with it."), "Safari", MB_OK | MB_ICONINFORMATION);
                return;
            }
            a().favoritos.push(dados::Link { titulo: if tt.is_empty() { dados::dominio(&u) } else { tt }, url: u, pasta: nome, ..Default::default() });
            salvar_favs();
        }
        1 => crate::comando(cmd::IMPORTAR_HTML),
        2 => crate::comando(cmd::EXPORTAR_HTML),
        x if (1000..2000).contains(&x) => {
            let pastas = dados::pastas(&a().favoritos);
            let Some(p) = pastas.get((x - 1000) as usize).cloned() else { return };
            let p0 = p.clone();
            field_open(rf(r.left, r.top + 2.0, r.right, r.bottom - 2.0), &p0, 14.0, true, move |texto, tecla| {
                let novo = texto.trim().to_string();
                if tecla == 0x0D && !novo.is_empty() {
                    for f in a().favoritos.iter_mut() {
                        if f.pasta == p {
                            f.pasta = novo.clone();
                        }
                    }
                    salvar_favs();
                }
            });
        }
        x if (2000..3000).contains(&x) => {
            let pastas = dados::pastas(&a().favoritos);
            let Some(p) = pastas.get((x - 2000) as usize).cloned() else { return };
            let q = format!("{} “{}”?", t("Delete the folder and its bookmarks"), p);
            if message_box(&q, "Safari", MB_OKCANCEL | MB_ICONQUESTION) == IDOK {
                a().favoritos.retain(|f| f.pasta != p);
                salvar_favs();
            }
        }
        _ => {}
    }
}

/// a tela Editar Favoritos (como a do Safari: lista com as pastas)
fn editar_favoritos(p: RectF) {
    let e = crate::escuro();
    fill(p, fundo_pagina(), 0.0);
    push_clip(p);
    let w_ = (p.right - p.left - 60.0).min(780.0);
    let x0 = (p.left + p.right) / 2.0 - w_ / 2.0;
    let mut y = p.top + 24.0 - a().rolagem;
    let y_ini = y;
    text(&t("Bookmarks"), tf("titulo"), rf(x0, y, x0 + w_ * 0.4, y + 32.0), texto_c());
    // botões: pasta nova, importar, exportar
    let mut bx = x0 + w_;
    for (rot, op) in [(t("Export…"), 2u16), (t("Import…"), 1), (t("New Folder"), 0)] {
        let tw = text_w(tf("corpoC"), &rot) + 26.0;
        let b = rf(bx - tw, y + 4.0, bx, y + 28.0);
        fill(b, if e { rgb(70, 70, 74, 1.0) } else { rgb(255, 255, 255, 1.0) }, if liquid() { 12.0 } else { 6.0 });
        stroke_rect(b, col(0.0, 0.0, 0.0, 0.1), if liquid() { 12.0 } else { 6.0 }, 0.5);
        text(&rot, tf("corpoC"), b, texto_c());
        hit(b, Acao::FavGeral(op));
        bx = b.left - 8.0;
    }
    y += 50.0;
    let favs = a().favoritos.clone();
    let mut grupos: Vec<(String, Option<usize>)> = vec![(t("Favorites"), None)];
    for (k, pn) in dados::pastas(&favs).into_iter().enumerate() {
        grupos.push((pn, Some(k)));
    }
    for (nome, k) in grupos {
        let cab = rf(x0, y, x0 + w_, y + 30.0);
        glifo(if k.is_some() { "\u{E8B7}" } else { "\u{E734}" }, "i14", rf(cab.left, cab.top, cab.left + 22.0, cab.bottom), azul());
        text(&nome, tf("corpoB"), rf(cab.left + 28.0, cab.top, cab.right - 160.0, cab.bottom), texto_c());
        if let Some(k) = k {
            let ren = rf(cab.right - 150.0, cab.top + 4.0, cab.right - 72.0, cab.bottom - 4.0);
            let del = rf(cab.right - 66.0, cab.top + 4.0, cab.right, cab.bottom - 4.0);
            for (b, rot) in [(ren, t("Rename")), (del, t("Delete"))] {
                if quente(&b) {
                    fill(b, col(0.0, 0.0, 0.0, if e { 0.3 } else { 0.06 }), 6.0);
                }
                text(&rot, tf("peqC"), b, azul());
            }
            // faixas de 1000 (com 10+k e 30+k a 21ª pasta "Renomear" apagava a 1ª)
            if k < 1000 {
                hit(ren, Acao::FavGeral(1000 + k as u16));
                hit(del, Acao::FavGeral(2000 + k as u16));
            }
        }
        y += 32.0;
        let pasta = if k.is_some() { nome.clone() } else { String::new() };
        let lista: Vec<(usize, dados::Link)> = favs.iter().enumerate().filter(|(_, f)| f.pasta == pasta).map(|(i, f)| (i, f.clone())).collect();
        let c = rf(x0, y, x0 + w_, y + (lista.len().max(1) as f32) * 36.0);
        fill(c, if e { rgb(44, 44, 46, 1.0) } else { rgb(255, 255, 255, 1.0) }, if liquid() { 12.0 } else { 9.0 });
        stroke_rect(c, col(0.0, 0.0, 0.0, if e { 0.3 } else { 0.07 }), if liquid() { 12.0 } else { 9.0 }, 0.5);
        if lista.is_empty() {
            text(&t("No Items"), tf("corpo"), rf(c.left + 14.0, c.top, c.right, c.bottom), cinza_c());
        }
        for (n, (i, f)) in lista.iter().enumerate() {
            let lr = rf(c.left, c.top + n as f32 * 36.0, c.right, c.top + (n + 1) as f32 * 36.0);
            if n > 0 {
                fill(rf(lr.left + 14.0, lr.top, lr.right - 14.0, lr.top + 0.5), col(0.0, 0.0, 0.0, if e { 0.4 } else { 0.08 }), 0.0);
            }
            let ic = rf(lr.left + 12.0, lr.top + 10.0, lr.left + 28.0, lr.top + 26.0);
            match icone_do_site(&f.url, None) {
                Some(b) => desenha_bmp(&b, ic, 1.0),
                None => glifo("\u{E774}", "i12", ic, cinza_c()),
            }
            let corpo_r = rf(ic.right + 10.0, lr.top, lr.right - 250.0, lr.bottom);
            text(&f.titulo, tf("corpo"), rf(corpo_r.left, lr.top, corpo_r.left + (corpo_r.right - corpo_r.left) * 0.5, lr.bottom), texto_c());
            text(&f.url, tf("peq"), rf(corpo_r.left + (corpo_r.right - corpo_r.left) * 0.5 + 8.0, lr.top, corpo_r.right, lr.bottom), cinza_c());
            hit(corpo_r, Acao::Fav(0, *i));
            // ações: subir, renomear, mover, apagar
            let mut bx = lr.right - 10.0;
            for (rot, op) in [(t("Delete"), 3u8), (t("Move…"), 2), (t("Rename"), 1), ("↑".to_string(), 4)] {
                let tw = text_w(tf("peqC"), &rot) + 14.0;
                let b = rf(bx - tw, lr.top + 7.0, bx, lr.bottom - 7.0);
                if quente(&b) {
                    fill(b, col(0.0, 0.0, 0.0, if e { 0.3 } else { 0.06 }), 6.0);
                }
                text(&rot, tf("peqC"), b, if op == 3 { rgb(255, 59, 48, 1.0) } else { azul() });
                hit(if op == 1 { rf(corpo_r.left, lr.top, b.right, lr.bottom) } else { b }, Acao::Fav(op, *i));
                bx = b.left - 4.0;
            }
        }
        y = c.bottom + 24.0;
    }
    a().rolagem_total = (y - y_ini + 40.0 - (p.bottom - p.top)).max(0.0);
    pop_clip();
}

/// renomear o grupo atual: o campo aparece na linha do grupo, na barra lateral
fn renomear_grupo() {
    a().ajustes.barra_lateral = true;
    a().secao = Secao::Grupos;
    a().secao_aberta = true;
    crate::posicionar();
    crate::invalidar();
    unsafe {
        let _ = comum::windows::Win32::Graphics::Gdi::UpdateWindow(a().hwnd);
    }
    let r = *RET_GRUPO.get();
    if r.right <= r.left {
        return;
    }
    let atual = a().grupo.clone();
    let a0 = atual.clone();
    field_open(rf(r.left + 42.0, r.top + 3.0, r.right - 6.0, r.bottom - 3.0), &a0, 13.0, false, move |texto, tecla| {
        let novo = texto.trim().to_string();
        if tecla == 0x0D && !novo.is_empty() && novo != atual {
            let mut g = dados::grupos();
            if let Some(x) = g.iter_mut().find(|x| x.0 == atual) {
                x.0 = novo.clone();
            }
            dados::salvar_grupos(&g);
            a().grupo = novo;
            crate::reconstruir_menu();
        }
        crate::invalidar();
    });
}
static RET_GRUPO: Global<RectF> = Global::new(rf(0.0, 0.0, 0.0, 0.0));

pub fn menu_grupos(r: RectF) {
    let n = a().abas.len();
    let mut itens = vec![
        Item::new(if n == 1 { t("1 Tab") } else { format!("{n} {}", t("Tabs")) }, 0).checked(!a().privado && a().grupo.is_empty()),
        Item::new(t("Private"), 1).checked(a().privado),
        Item::sep(),
    ];
    let perfis = dados::perfis();
    for (i, p) in perfis.iter().enumerate() {
        itens.push(Item::new(p.clone(), 10 + i as i32).checked(*p == a().perfil && !a().privado));
    }
    // os Grupos de Abas guardados
    let grupos = dados::grupos();
    if !a().privado {
        itens.push(Item::sep());
        for (i, (g, us)) in grupos.iter().enumerate().take(40) {
            itens.push(Item::new(format!("{g} ({})", us.len()), 100 + i as i32).checked(*g == a().grupo));
        }
    }
    itens.push(Item::sep());
    itens.push(Item::new(t("New Empty Tab Group"), 2).disabled(a().privado));
    itens.push(Item::new(format!("{} ({n})", t("New Tab Group with These Tabs")), 3).disabled(a().privado));
    if !a().grupo.is_empty() {
        itens.push(Item::new(t("Rename Tab Group…"), 4));
        itens.push(Item::new(t("Delete Tab Group"), 5));
    }
    match menu_em(r, &itens) {
        0 if !a().grupo.is_empty() => crate::trocar_grupo(usize::MAX),
        1 if !a().privado => crate::comando(cmd::JANELA_PRIVADA),
        2 | 3 => {
            // um nome novo ("Grupo de Abas 2"...); a janela passa para ele (vazio ou com as abas abertas)
            let mut k = grupos.len() + 1;
            let base = t("Tab Group");
            while grupos.iter().any(|g| g.0 == format!("{base} {k}")) {
                k += 1;
            }
            let nome = format!("{base} {k}");
            let mut g = grupos.clone();
            if menu_ultimo() == 3 {
                crate::guardar_grupo_atual();
                g.push((nome.clone(), a().abas.iter().filter(|t| !t.inicio && !t.fixada).map(|t| t.url.clone()).collect()));
                dados::salvar_grupos(&g);
                // as abas já estão na janela: só muda o grupo
                if a().grupo.is_empty() {
                    a().sem_grupo.clear();
                }
                a().grupo = nome;
                crate::reconstruir_menu();
            } else {
                g.push((nome, Vec::new()));
                dados::salvar_grupos(&g);
                crate::trocar_grupo(g.len() - 1);
            }
        }
        4 => renomear_grupo(),
        5 => {
            let q = format!("{} “{}”?", t("Delete the tab group"), a().grupo);
            if message_box(&q, "Safari", MB_OKCANCEL | MB_ICONQUESTION) == IDOK {
                let nome = a().grupo.clone();
                let mut g = dados::grupos();
                g.retain(|x| x.0 != nome);
                dados::salvar_grupos(&g);
                a().grupo.clear();
                crate::trocar_grupo(usize::MAX);
            }
        }
        x if x >= 100 => crate::trocar_grupo((x - 100) as usize),
        x if x >= 10 => {
            if let Some(p) = perfis.get((x - 10) as usize) {
                if *p != a().perfil {
                    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    shell_open(&exe, Some(&format!("--perfil \"{p}\"")));
                }
            }
        }
        _ => {}
    }
}

/// cria um perfil (nome dado ou "Profile N") e abre a janela dele; devolve o nome
fn novo_perfil(nome: Option<&str>) -> String {
    let mut v = dados::perfis();
    let base = nome.map(str::to_string).unwrap_or_else(|| t("Profile"));
    let mut nome_ = if nome.is_some() && !v.contains(&base) { base.clone() } else { String::new() };
    let mut k = v.len() + 1;
    while nome_.is_empty() || v.contains(&nome_) {
        nome_ = format!("{base} {k}");
        k += 1;
    }
    v.push(nome_.clone());
    dados::salvar_perfis(&v);
    nome_
}
fn abrir_perfil(p: &str) {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    shell_open(&exe, Some(&format!("--perfil \"{p}\"")));
}

/// Ajustes > Perfis > Importar…: para este perfil ou como um perfil novo do Safari
fn importar_chrome(i: usize, r: RectF) {
    let Some(c) = a().chrome_perfis.get(i).cloned() else { return };
    let itens = [
        Item::new(format!("{} “{}”", t("Import into This Profile"), a().perfil), 1),
        Item::new(format!("{} “{}”", t("Import as a New Profile"), c.nome), 2),
    ];
    let id = menu_em(r, &itens);
    if id <= 0 {
        return;
    }
    let cursor = unsafe { SetCursor(LoadCursorW(None, IDC_WAIT).unwrap_or_default()) };
    if id == 1 {
        let destino = a().perfil.clone();
        let res = crate::chrome::importar(&c, &destino, true, true, true);
        a().favoritos = dados::favoritos();
        a().historico = dados::historico();
        crate::extensoes::instalar_pendentes();
        a().aviso_import = crate::resumo_import(&res);
    } else {
        let destino = novo_perfil(Some(&c.nome));
        let res = crate::chrome::importar(&c, &destino, true, true, true);
        a().aviso_import = format!("{} — {}", crate::resumo_import(&res), destino);
        abrir_perfil(&destino);
    }
    unsafe {
        SetCursor(cursor);
    }
    crate::reconstruir_menu();
}

fn remover_extensao(i: usize) {
    if let Some(x) = a().extensoes.get(i) {
        let q = format!("{} “{}”?", t("Remove the extension"), x.nome);
        if message_box(&q, "Safari", MB_OKCANCEL | MB_ICONQUESTION) == IDOK {
            crate::extensoes::remover(i);
        }
    }
}
fn alternar_extensao_oculta(i: usize) {
    if let Some(x) = a().extensoes.get(i) {
        let mut v = dados::extensoes_ocultas();
        if v.contains(&x.id) {
            v.retain(|y| *y != x.id);
        } else {
            v.push(x.id.clone());
        }
        dados::salvar_extensoes_ocultas(&v);
    }
}

pub fn menu_extensao(i: usize, r: RectF) {
    let Some(x) = a().extensoes.get(i).cloned() else { return };
    let itens = [
        Item::new(x.nome.clone(), 0).disabled(true),
        Item::sep(),
        Item::new(t("Options…"), 1).disabled(x.opcoes.is_none()),
        Item::new(t("Hide in Toolbar"), 5),
        Item::new(t("Turn Off"), 2),
        Item::new(t("Remove"), 3),
        Item::sep(),
        Item::new(t("Manage Extensions…"), 4),
    ];
    let escolha = menu_em(r, &itens);
    // a lista pode ter mudado enquanto o menu estava aberto: acha a extensão de novo pelo id
    let i = a().extensoes.iter().position(|e| e.id == x.id).unwrap_or(usize::MAX);
    match escolha {
        1 => crate::extensoes::abrir_opcoes(i),
        2 => crate::extensoes::ativar(i),
        // direto, sem passar pelos números dos Ajustes: com 40+ extensões 140+i e 220+i caíam em outros ajustes
        // (importar do Chrome, abrir outro perfil, permissões de site)
        3 => remover_extensao(i),
        4 => crate::comando(cmd::EXTENSOES),
        5 => alternar_extensao_oculta(i),
        _ => {}
    }
    crate::reconstruir_menu();
    crate::posicionar();
    crate::invalidar();
}

pub fn menu_perfis(r: RectF) {
    let perfis = dados::perfis();
    let mut itens: Vec<Item> = perfis.iter().enumerate().map(|(i, p)| Item::new(p.clone(), 10 + i as i32).checked(*p == a().perfil)).collect();
    itens.push(Item::sep());
    itens.push(Item::new(t("New Profile…"), 1));
    match menu_em(r, &itens) {
        1 => {
            // o nome do perfil novo no próprio campo da lateral não cabe: usa "Profile N"
            let mut v = perfis.clone();
            let mut k = v.len() + 1;
            while v.contains(&format!("{} {k}", t("Profile"))) {
                k += 1;
            }
            let nome = format!("{} {k}", t("Profile"));
            v.push(nome.clone());
            dados::salvar_perfis(&v);
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            shell_open(&exe, Some(&format!("--perfil \"{nome}\"")));
        }
        x if x >= 10 => {
            if let Some(p) = perfis.get((x - 10) as usize) {
                if *p != a().perfil {
                    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    shell_open(&exe, Some(&format!("--perfil \"{p}\"")));
                }
            }
        }
        _ => {}
    }
}

pub fn menu_aba(i: usize) {
    let Some(tb) = a().abas.get(i) else { return };
    let url = tb.url.clone();
    // o menu é modal e a página continua rodando: guarda o id e acha a aba de novo depois (ela pode ter fechado
    // ou mudado de lugar com window.close() ou uma aba nova)
    let id = tb.id;
    let r = a().hits.iter().find(|(_, ac)| *ac == Acao::Aba(i)).map(|x| x.0).unwrap_or(rf(0.0, 0.0, 0.0, 0.0));
    let itens = vec![
        Item::new(t("New Tab"), 1),
        Item::new(t("Duplicate Tab"), 2).disabled(url.is_empty()),
        Item::new(t("Move Tab to New Window"), 3).disabled(url.is_empty()),
        Item::sep(),
        Item::new(t("Copy Link"), 4).disabled(url.is_empty()),
        Item::new(t("Add to Reading List"), 5).disabled(url.is_empty()),
        Item::sep(),
        Item::new(t("Close Tab"), 6),
        Item::new(t("Close Other Tabs"), 7).disabled(a().abas.len() < 2),
    ];
    let escolha = menu_em(r, &itens);
    let agora = a().abas.iter().position(|t| t.id == id);
    match (escolha, agora) {
        (1, _) => crate::comando(cmd::NOVA_ABA),
        (2, _) => {
            crate::nova_aba(Some(&url), true);
        }
        (3, Some(i)) => {
            // a janela nova herda a privacidade e o perfil desta
            let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            shell_open(&exe, Some(format!("{} \"{url}\"", crate::args_desta_janela()).trim_start()));
            crate::fechar_aba(i);
        }
        (4, _) => {
            clipboard_set_text(a().hwnd, &url);
        }
        (5, Some(i)) => {
            let titulo = a().abas[i].titulo.clone();
            if !a().leitura.iter().any(|f| f.url == url) {
                a().leitura.insert(0, dados::Link { titulo, url, quando: dados::agora(), ..Default::default() });
                dados::salvar_leitura(&a().leitura);
            }
        }
        (6, Some(i)) => crate::fechar_aba(i),
        (7, Some(_)) => {
            // como no Safari: as fixadas ficam (fechar elas apagava o pin de vez)
            let outras: Vec<u32> = a().abas.iter().filter(|t| t.id != id && !t.fixada).map(|t| t.id).collect();
            for x in outras {
                if let Some(k) = a().abas.iter().position(|t| t.id == x) {
                    crate::fechar_aba(k);
                }
            }
        }
        _ => {}
    }
}

static FUNDO_INICIAL: Global<Option<Vec<u8>>> = Global::new(None);
pub fn menu_personalizar(r: RectF) {
    let aj = a().ajustes.clone();
    let itens = vec![
        Item::new(t("Favorites"), 8).checked(aj.inicial_favoritos),
        Item::new(t("Frequently Visited"), 1).checked(aj.inicial_frequentes),
        Item::new(t("Privacy Report"), 2).checked(aj.inicial_privacidade),
        Item::new(t("Reading List"), 3).checked(aj.inicial_leitura),
        Item::new(t("Recently Closed Tabs"), 5).checked(aj.inicial_fechadas),
        Item::sep(),
        Item::new(t("Choose Background Image…"), 6),
        Item::new(t("Remove Background Image"), 7).disabled(aj.fundo_inicial.is_empty()),
        Item::sep(),
        Item::new(t("Safari Settings…"), 4),
    ];
    match menu_em(rf(r.left - 150.0, r.top - 190.0, r.right, r.top - 190.0), &itens) {
        1 => a().ajustes.inicial_frequentes = !aj.inicial_frequentes,
        2 => a().ajustes.inicial_privacidade = !aj.inicial_privacidade,
        3 => a().ajustes.inicial_leitura = !aj.inicial_leitura,
        4 => crate::comando(cmd::AJUSTES),
        5 => a().ajustes.inicial_fechadas = !aj.inicial_fechadas,
        8 => a().ajustes.inicial_favoritos = !aj.inicial_favoritos,
        6 => {
            if let Some(f) = pick_file(false, &[(t("Images").as_str(), "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.webp"), ("*", "*.*")], None, None) {
                a().ajustes.fundo_inicial = f;
                FUNDO_INICIAL.get().take();
                a().bitmaps.remove(&(0x7FFF_FFF1, 3));
            }
        }
        7 => {
            a().ajustes.fundo_inicial.clear();
            FUNDO_INICIAL.get().take();
            a().bitmaps.remove(&(0x7FFF_FFF1, 3));
        }
        _ => {}
    }
    dados::salvar_ajustes(&a().ajustes);
    crate::invalidar();
}

/// clique num favorito, frequente, item da lista de leitura ou do histórico
pub fn abrir_link(k: u8, i: usize, direito: bool) {
    let lista = match k {
        0 | 4 => a().favoritos.clone(),
        1 => dados::frequentes(&a().historico, 12).into_iter().filter(|l| !a().favoritos.iter().any(|f| dados::dominio(&f.url) == dados::dominio(&l.url))).collect(),
        2 => a().leitura.clone(),
        5 => a().fechadas.iter().rev().zip(a().fechadas_titulos.iter().rev()).map(|(u, t)| dados::Link { titulo: t.clone(), url: u.clone(), ..Default::default() }).collect(),
        _ => a().historico.clone(),
    };
    let Some(l) = lista.get(i).cloned() else { return };
    if direito {
        let (x, y) = a().mouse;
        let r = rf(x, y, x, y);
        let mut itens = vec![Item::new(t("Open in New Tab"), 1), Item::new(t("Copy Link"), 2)];
        if k == 2 {
            itens.push(Item::sep());
            itens.push(Item::new(if l.lido { t("Mark as Unread") } else { t("Mark as Read") }, 4));
            if !l.offline.is_empty() && std::path::Path::new(&l.offline).is_file() {
                itens.push(Item::new(t("Open Saved Copy"), 5));
            }
        }
        if k == 0 || k == 2 || k == 4 {
            itens.push(Item::sep());
            itens.push(Item::new(t("Remove"), 3));
        }
        if k == 3 {
            itens.push(Item::sep());
            itens.push(Item::new(t("Delete from History"), 6));
        }
        match menu_em(r, &itens) {
            1 => {
                crate::nova_aba(Some(&l.url), false);
            }
            2 => {
                clipboard_set_text(a().hwnd, &l.url);
            }
            4 => {
                if let Some(x) = a().leitura.iter_mut().find(|x| x.url == l.url) {
                    x.lido = !x.lido;
                }
                dados::salvar_leitura(&a().leitura);
            }
            5 => crate::ir_para(&format!("file:///{}", l.offline.replace('\\', "/"))),
            6 => {
                dados::apagar_do_historico(&l.url);
                a().historico = dados::historico();
                crate::reconstruir_menu();
            }
            3 => {
                if k == 2 {
                    if !l.offline.is_empty() {
                        let _ = std::fs::remove_file(&l.offline);
                    }
                    a().leitura.retain(|x| x.url != l.url);
                    dados::salvar_leitura(&a().leitura);
                } else {
                    a().favoritos.retain(|x| x.url != l.url);
                    dados::salvar_favoritos(&a().favoritos);
                    crate::reconstruir_menu();
                }
            }
            _ => {}
        }
        crate::invalidar();
        return;
    }
    // Lista de Leitura: abrir marca como lido
    if k == 2 {
        if let Some(x) = a().leitura.iter_mut().find(|x| x.url == l.url) {
            x.lido = true;
        }
        dados::salvar_leitura(&a().leitura);
    }
    // Abas Fechadas Recentemente: reabrir tira da lista
    if k == 5 {
        if let Some(pos) = a().fechadas.iter().rposition(|u| *u == l.url) {
            a().fechadas.remove(pos);
            if pos < a().fechadas_titulos.len() {
                a().fechadas_titulos.remove(pos);
            }
        }
        crate::nova_aba(Some(&l.url), true);
        crate::reconstruir_menu();
        crate::invalidar();
        return;
    }
    if crate::ctrl_pressionado() {
        crate::nova_aba(Some(&l.url), false);
        crate::invalidar();
        return;
    }
    crate::ir_para(&l.url);
}

// ------------------------------------------------------------------ prévia da aba (passar o mouse)
static PREVIA: Global<(Option<usize>, u32, HWND)> = Global::new((None, 0, HWND(std::ptr::null_mut())));
/// a prévia que está na tela (aba, tamanho da imagem, largura, posição): igual, nada é refeito a cada pintura
static PREVIA_FEITA: Global<Option<(usize, usize, i32, i32, i32)>> = Global::new(None);
pub fn esconder_previa() {
    *PREVIA_FEITA.get() = None;
    let p = PREVIA.get();
    p.0 = None;
    if !p.2 .0.is_null() {
        unsafe {
            let _ = comum::windows::Win32::UI::WindowsAndMessaging::ShowWindow(p.2, comum::windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
        }
    }
}
/// a aba sob o mouse (não a ativa) mostra a imagem dela depois de meio segundo, como no Safari
fn previa_aba() {
    use comum::windows::Win32::UI::WindowsAndMessaging::*;
    let alvo = a().hits.iter().rev().find(|(r, ac)| matches!(ac, Acao::Aba(_)) && quente(r)).map(|(r, ac)| (*r, if let Acao::Aba(i) = ac { *i } else { 0 }));
    let Some((r, i)) = alvo.filter(|(_, i)| *i != a().atual && a().arrastando.is_none() && !app2d::modo_foto()) else {
        esconder_previa();
        return;
    };
    let p = PREVIA.get();
    let agora = crate::tick();
    if p.0 != Some(i) {
        esconder_previa();
        p.0 = Some(i);
        p.1 = agora;
        unsafe {
            SetTimer(a().hwnd, 8, 560, None);
        }
        return;
    }
    if agora.wrapping_sub(p.1) < 520 {
        return;
    }
    let Some(png) = a().abas.get(i).and_then(|t| t.miniatura.clone()) else { return };
    let s_ = sc();
    let (w, h) = ((260.0 * s_) as i32, (170.0 * s_) as i32);
    let pt0 = to_screen(a().hwnd, ((r.left + r.right) / 2.0 * s_) as i32 - w / 2, ((r.bottom + 6.0) * s_) as i32);
    let chave = (i, png.len(), w, pt0.x, pt0.y);
    if *PREVIA_FEITA.get() == Some(chave) {
        return;
    }
    let Some(mut px) = png_bgra_wh(&png, w as u32, h as u32) else { return };
    // cantos arredondados (alfa pré-multiplicado: fora do canto tudo zero)
    let rad = 10.0 * s_;
    for y in 0..h {
        for x in 0..w {
            let dx = if (x as f32) < rad { rad - x as f32 } else if (x as f32) > w as f32 - rad { x as f32 - (w as f32 - rad) } else { 0.0 };
            let dy = if (y as f32) < rad { rad - y as f32 } else if (y as f32) > h as f32 - rad { y as f32 - (h as f32 - rad) } else { 0.0 };
            if dx * dx + dy * dy > rad * rad {
                let k = ((y * w + x) * 4) as usize;
                px[k..k + 4].copy_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    unsafe {
        if p.2 .0.is_null() {
            let cls = wz("SafariPrevia");
            let inst: HINSTANCE = comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
            RegisterClassExW(&WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(previa_proc), hInstance: inst, lpszClassName: pc(&cls), ..Default::default() });
            p.2 = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, pc(&cls), None, WS_POPUP, 0, 0, w, h, a().hwnd, None, inst, None).unwrap_or_default();
        }
        if p.2 .0.is_null() {
            return;
        }
        let dc = comum::windows::Win32::Graphics::Gdi::GetDC(None);
        let mem = comum::windows::Win32::Graphics::Gdi::CreateCompatibleDC(dc);
        let bi = comum::windows::Win32::Graphics::Gdi::BITMAPINFO {
            bmiHeader: comum::windows::Win32::Graphics::Gdi::BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        if let Ok(dib) = comum::windows::Win32::Graphics::Gdi::CreateDIBSection(dc, &bi, comum::windows::Win32::Graphics::Gdi::DIB_RGB_COLORS, &mut bits, None, 0) {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
            let velho = comum::windows::Win32::Graphics::Gdi::SelectObject(mem, dib);
            let bl = comum::windows::Win32::Graphics::Gdi::BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
            let sz = SIZE { cx: w, cy: h };
            let src = POINT::default();
            let _ = UpdateLayeredWindow(p.2, dc, Some(&pt0), Some(&sz), mem, Some(&src), COLORREF(0), Some(&bl), ULW_ALPHA);
            comum::windows::Win32::Graphics::Gdi::SelectObject(mem, velho);
            let _ = comum::windows::Win32::Graphics::Gdi::DeleteObject(dib);
        }
        let _ = comum::windows::Win32::Graphics::Gdi::DeleteDC(mem);
        comum::windows::Win32::Graphics::Gdi::ReleaseDC(None, dc);
        let _ = ShowWindow(p.2, SW_SHOWNOACTIVATE);
        *PREVIA_FEITA.get() = Some(chave);
    }
}

extern "system" fn previa_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { comum::windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(h, m, w_, l) }
}
/// PNG -> w × h BGRA pré-multiplicado (cobre, cortando o excesso)
pub fn png_bgra_wh(png: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let st = wic.CreateStream().ok()?;
        st.InitializeFromMemory(png).ok()?;
        let dec = wic.CreateDecoderFromStream(&st, std::ptr::null(), WICDecodeMetadataCacheOnLoad).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let (mut iw, mut ih) = (0u32, 0u32);
        fr.GetSize(&mut iw, &mut ih).ok()?;
        // escala para cobrir e recorta o alto da página (a parte de cima é a que importa)
        let k = (w as f32 / iw.max(1) as f32).max(h as f32 / ih.max(1) as f32);
        let (sw, sh) = (((iw as f32 * k).ceil() as u32).max(w), ((ih as f32 * k).ceil() as u32).max(h));
        let scl = wic.CreateBitmapScaler().ok()?;
        scl.Initialize(&fr, sw, sh, WICBitmapInterpolationModeFant).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&scl, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let rc = WICRect { X: ((sw - w) / 2) as i32, Y: 0, Width: w as i32, Height: h as i32 };
        cv.CopyPixels(&rc, w * 4, &mut buf).ok()?;
        Some(buf)
    }
}
