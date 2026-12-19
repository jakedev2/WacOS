//! Catálogo de Fontes (Font Book): as famílias instaladas no Windows, como no Mac.
//!
//! macOS de hoje (Sequoia, Tahoe, Golden Gate): barra lateral com as coleções (Todas as Fontes, Minhas Fontes, Sistema,
//! Largura Fixa, Divertidas, Modernas, Tradicionais, Web), a grade de amostras "Aa" ou a lista com a frase de amostra,
//! e a página da família (Amostra, Caracteres, Informações) num duplo clique. "+" instala uma fonte só para o usuário
//! (como o Font Book faz por padrão) e "Remover" tira uma que o usuário instalou.
//!
//! Leopard: as três colunas do Font Book do 10.5 (Coleção, Fonte, a amostra com o controle de tamanho à direita).
//!
//! As coleções são calculadas pelo DirectWrite: largura fixa (IsMonospacedFont), divertidas (PANOSE decorativa ou
//! manuscrita), modernas (sem serifa), tradicionais (com serifa) e a lista das fontes seguras da web.
#![windows_subsystem = "windows"]

use std::collections::HashMap;

use comum::app2d::{self, *};
use comum::ctxmenu::{self, Item};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::{AddFontResourceW, RemoveFontResourceW};
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const SB: f32 = 200.0;
const BARRA: f32 = 52.0;
const TILE_W: f32 = 164.0;
const TILE_H: f32 = 150.0;
const ROW: f32 = 64.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Colecao {
    Todas,
    Minhas,
    Sistema,
    Fixa,
    Divertidas,
    Modernas,
    Tradicionais,
    Web,
}
const COLECOES: [(Colecao, &str, &str); 8] = [
    (Colecao::Todas, "Todas as Fontes", "All Fonts"),
    (Colecao::Minhas, "Minhas Fontes", "My Fonts"),
    (Colecao::Sistema, "Sistema", "Computer"),
    (Colecao::Fixa, "Largura Fixa", "Fixed Width"),
    (Colecao::Divertidas, "Divertidas", "Fun"),
    (Colecao::Modernas, "Modernas", "Modern"),
    (Colecao::Tradicionais, "Tradicionais", "Traditional"),
    (Colecao::Web, "Web", "Web"),
];
const WEB: [&str; 14] = ["Arial", "Arial Black", "Comic Sans MS", "Courier New", "Georgia", "Impact", "Lucida Console", "Palatino Linotype", "Segoe UI", "Tahoma", "Times New Roman", "Trebuchet MS", "Verdana", "Webdings"];

#[derive(Clone)]
struct Face {
    nome: String,
    peso: DWRITE_FONT_WEIGHT,
    estilo: DWRITE_FONT_STYLE,
    esticar: DWRITE_FONT_STRETCH,
    arquivo: String,
}
#[derive(Clone)]
struct Familia {
    nome: String,
    faces: Vec<Face>,
    fixa: bool,
    divertida: bool,
    serifa: bool,
    simbolo: bool,
    do_usuario: bool,
    glifos: u32,
    versao: String,
    copyright: String,
    designer: String,
    fabricante: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Pagina {
    Amostra,
    Caracteres,
    Info,
}

#[derive(Clone, Copy)]
struct Hit {
    kind: i32,
    arg: i32,
    r: RectF,
}

struct St {
    familias: Vec<Familia>,
    colecao: Colecao,
    busca: String,
    sel: i32, // índice em familias
    aberta: i32,
    face: usize,
    pagina: Pagina,
    lista: bool,
    sb_oculta: bool,
    scroll: f32,
    scroll_det: f32,
    altura_conteudo: f32,
    tamanho: f32, // Leopard: tamanho da amostra
    hits: Vec<Hit>,
    formatos: HashMap<(String, i32, i32, i32, u32), IDWriteTextFormat>,
    f_row: IDWriteTextFormat,
    f_row_b: IDWriteTextFormat,
    f_peq: IDWriteTextFormat,
    f_peq_c: IDWriteTextFormat,
    f_tit: IDWriteTextFormat,
    f_titulo: IDWriteTextFormat,
    f_centro: IDWriteTextFormat,
    f_icone: IDWriteTextFormat,
}
static A: Global<Option<St>> = Global::new(None);
fn a() -> &'static mut St {
    A.get().as_mut().unwrap()
}

fn leo() -> bool {
    comum::leopard::on()
}

// ---- fontes do sistema
unsafe fn string_loc(s: &IDWriteLocalizedStrings) -> String {
    let (mut i, mut ex) = (0u32, BOOL(0));
    let _ = s.FindLocaleName(w!("en-us"), &mut i, &mut ex);
    if !ex.as_bool() {
        i = 0;
    }
    let n = s.GetStringLength(i).unwrap_or(0);
    let mut buf = vec![0u16; n as usize + 1];
    if s.GetString(i, &mut buf).is_err() {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}
unsafe fn info(f: &IDWriteFont, id: DWRITE_INFORMATIONAL_STRING_ID) -> String {
    let mut s: Option<IDWriteLocalizedStrings> = None;
    let mut ex = BOOL(0);
    if f.GetInformationalStrings(id, &mut s, &mut ex).is_ok() && ex.as_bool() {
        if let Some(s) = s {
            return string_loc(&s);
        }
    }
    String::new()
}
unsafe fn arquivo_de(f: &IDWriteFont) -> String {
    let Ok(face) = f.CreateFontFace() else { return String::new() };
    let mut n = 0u32;
    if face.GetFiles(&mut n, None).is_err() || n == 0 {
        return String::new();
    }
    let mut files: Vec<Option<IDWriteFontFile>> = vec![None; n as usize];
    if face.GetFiles(&mut n, Some(files.as_mut_ptr())).is_err() {
        return String::new();
    }
    let Some(file) = files[0].take() else { return String::new() };
    let mut key: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut ks = 0u32;
    if file.GetReferenceKey(&mut key as *mut _ as *mut *mut core::ffi::c_void, &mut ks).is_err() {
        return String::new();
    }
    let Ok(loader) = file.GetLoader() else { return String::new() };
    let Ok(local) = loader.cast::<IDWriteLocalFontFileLoader>() else { return String::new() };
    let Ok(len) = local.GetFilePathLengthFromKey(key, ks) else { return String::new() };
    let mut buf = vec![0u16; len as usize + 1];
    if local.GetFilePathFromKey(key, ks, &mut buf).is_err() {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}
fn pasta_usuario() -> String {
    format!("{}\\Microsoft\\Windows\\Fonts\\", std::env::var("LOCALAPPDATA").unwrap_or_default()).to_lowercase()
}
fn carregar_fontes(atualizar: bool) -> Vec<Familia> {
    let mut v = Vec::new();
    unsafe {
        let mut c: Option<IDWriteFontCollection> = None;
        if dw().GetSystemFontCollection(&mut c, atualizar).is_err() {
            return v;
        }
        let Some(c) = c else { return v };
        let usuario = pasta_usuario();
        for i in 0..c.GetFontFamilyCount() {
            let Ok(fam) = c.GetFontFamily(i) else { continue };
            let Ok(nomes) = fam.GetFamilyNames() else { continue };
            let nome = string_loc(&nomes);
            if nome.is_empty() || nome.starts_with('@') {
                continue; // as famílias verticais (@MS Gothic...) não aparecem no Mac
            }
            let mut faces = Vec::new();
            let mut primeira: Option<IDWriteFont> = None;
            for k in 0..fam.GetFontCount() {
                let Ok(f) = fam.GetFont(k) else { continue };
                if f.GetSimulations() != DWRITE_FONT_SIMULATIONS_NONE {
                    continue; // negrito/itálico inventados pelo DirectWrite
                }
                let fn_ = f.GetFaceNames().map(|s| string_loc(&s)).unwrap_or_default();
                faces.push(Face { nome: fn_, peso: f.GetWeight(), estilo: f.GetStyle(), esticar: f.GetStretch(), arquivo: arquivo_de(&f) });
                if primeira.is_none() || f.GetWeight() == DWRITE_FONT_WEIGHT_NORMAL && f.GetStyle() == DWRITE_FONT_STYLE_NORMAL {
                    primeira = Some(f);
                }
            }
            let Some(f0) = primeira else { continue };
            let (mut fixa, mut divertida, mut serifa) = (false, false, false);
            if let Ok(f1) = f0.cast::<IDWriteFont1>() {
                fixa = f1.IsMonospacedFont().as_bool();
                let p = f1.GetPanose();
                let fam_kind = p.values[0];
                divertida = fam_kind == 3 || fam_kind == 4; // manuscrita ou decorativa
                // PANOSE do texto: 11..13 = sem serifa; 2..10 = com serifa
                let s = p.values[1];
                serifa = fam_kind == 2 && (2..=10).contains(&s);
            }
            let glifos = f0.CreateFontFace().map(|ff| ff.GetGlyphCount() as u32).unwrap_or(0);
            let do_usuario = faces.iter().any(|x| x.arquivo.to_lowercase().starts_with(&usuario));
            v.push(Familia {
                nome,
                faces,
                fixa,
                divertida,
                serifa,
                simbolo: f0.IsSymbolFont().as_bool(),
                do_usuario,
                glifos,
                versao: info(&f0, DWRITE_INFORMATIONAL_STRING_VERSION_STRINGS),
                copyright: info(&f0, DWRITE_INFORMATIONAL_STRING_COPYRIGHT_NOTICE),
                designer: info(&f0, DWRITE_INFORMATIONAL_STRING_DESIGNER),
                fabricante: info(&f0, DWRITE_INFORMATIONAL_STRING_MANUFACTURER),
            });
        }
    }
    v.sort_by_key(|f| f.nome.to_lowercase());
    for f in v.iter_mut() {
        f.faces.sort_by_key(|x| (x.esticar.0, x.estilo.0, x.peso.0));
    }
    v
}

fn na_colecao(f: &Familia, c: Colecao) -> bool {
    match c {
        Colecao::Todas => true,
        Colecao::Minhas => f.do_usuario,
        Colecao::Sistema => !f.do_usuario,
        Colecao::Fixa => f.fixa,
        Colecao::Divertidas => f.divertida,
        Colecao::Modernas => !f.serifa && !f.divertida && !f.simbolo && !f.fixa,
        Colecao::Tradicionais => f.serifa,
        Colecao::Web => WEB.iter().any(|w| w.eq_ignore_ascii_case(&f.nome)),
    }
}
fn visiveis() -> Vec<usize> {
    let q = a().busca.to_lowercase();
    let c = a().colecao;
    a().familias.iter().enumerate().filter(|(_, f)| na_colecao(f, c) && (q.is_empty() || f.nome.to_lowercase().contains(&q))).map(|(i, _)| i).collect()
}

/// formato de texto na própria fonte (guardado: a grade pede os mesmos a cada desenho)
fn formato(fam: &str, size: f32, peso: DWRITE_FONT_WEIGHT, estilo: DWRITE_FONT_STYLE, wrap: bool) -> IDWriteTextFormat {
    let k = (fam.to_string(), (size * 10.0) as i32, peso.0, estilo.0, wrap as u32);
    if let Some(f) = a().formatos.get(&k) {
        return f.clone();
    }
    let f = unsafe {
        let w = wz(fam);
        dw().CreateTextFormat(PCWSTR(w.as_ptr()), None, peso, estilo, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us")).unwrap_or_else(|_| fmt(size))
    };
    unsafe {
        let _ = f.SetWordWrapping(if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        let _ = f.SetParagraphAlignment(if wrap { DWRITE_PARAGRAPH_ALIGNMENT_NEAR } else { DWRITE_PARAGRAPH_ALIGNMENT_CENTER });
        if !wrap {
            let sinal = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = f.SetTrimming(&sinal, None);
        }
    }
    if a().formatos.len() > 600 {
        a().formatos.clear();
    }
    a().formatos.insert(k, f.clone());
    f
}
fn formato_c(fam: &str, size: f32) -> IDWriteTextFormat {
    let f = formato(fam, size, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, false);
    // a grade centraliza: um formato próprio (o alinhamento é do formato)
    let k = (format!("{fam}\u{1}c"), (size * 10.0) as i32, 0, 0, 0);
    if let Some(c) = a().formatos.get(&k) {
        return c.clone();
    }
    let c = unsafe {
        let w = wz(fam);
        dw().CreateTextFormat(PCWSTR(w.as_ptr()), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!("en-us")).unwrap_or(f)
    };
    unsafe {
        let _ = c.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = c.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = c.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    }
    a().formatos.insert(k, c.clone());
    c
}

fn frase() -> String {
    tr_pick("A rápida raposa marrom pula sobre o cão preguiçoso.", "The quick brown fox jumps over the lazy dog.")
}
const ALFABETO: &str = "ABCDEFGHIJKLM\nNOPQRSTUVWXYZ\nabcdefghijklm\nnopqrstuvwxyz\n1234567890";

fn hit(kind: i32, arg: i32, r: RectF) {
    a().hits.push(Hit { kind, arg, r });
}
fn cores() -> (Cor, Cor, Cor, Cor) {
    let d = dark();
    let tinta = if d { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let cinza = if d { rgb(152, 152, 157, 1.0) } else { rgb(110, 110, 115, 1.0) };
    let linha = if d { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.10) };
    let fundo = if d { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) };
    (tinta, cinza, linha, fundo)
}
fn destaque() -> Cor {
    if leo() { rgb(56, 117, 215, 1.0) } else { kit::destaque() }
}
fn estilos_txt(n: usize) -> String {
    if n == 1 { tr_pick("1 estilo", "1 style") } else { format!("{n} {}", tr_pick("estilos", "styles")) }
}

// ---- desenho: macOS de hoje
fn paint_moderno() {
    let (tinta, cinza, linha, fundo) = cores();
    let sz = size();
    let vidro = bar() > 0.0;
    let dark = dark();
    let sbw = if a().sb_oculta { 0.0 } else { SB };
    clear(fundo);
    // a barra lateral
    if sbw > 0.0 {
        fill(rf(0.0, 0.0, sbw, sz.height), sidebar_color(), 0.0);
        fill(rf(sbw - 0.5, 0.0, sbw, sz.height), linha, 0.0);
        let mut y = BARRA + 8.0;
        text(&tr_pick("Biblioteca", "Library"), &a().f_peq, rf(18.0, y, sbw - 10.0, y + 18.0), cinza);
        y += 22.0;
        for (i, (c, pt_, en)) in COLECOES.iter().enumerate() {
            if i == 3 {
                y += 10.0;
                text(&tr_pick("Coleções", "Collections"), &a().f_peq, rf(18.0, y, sbw - 10.0, y + 18.0), cinza);
                y += 22.0;
            }
            let r = rf(10.0, y, sbw - 10.0, y + 28.0);
            let sel = *c == a().colecao;
            if sel {
                fill(r, if vidro { rgb(0, 0, 0, if dark { 0.25 } else { 0.08 }) } else { destaque() }, 6.0);
            }
            let ic = match c {
                Colecao::Todas => "\u{E8D2}",
                Colecao::Minhas => "\u{E77B}",
                Colecao::Sistema => "\u{E7F4}",
                _ => "\u{E8B7}",
            };
            let cor_ic = if sel && !vidro { rgb(255, 255, 255, 1.0) } else { destaque() };
            text(ic, &a().f_icone, rf(r.left + 6.0, r.top, r.left + 28.0, r.bottom), cor_ic);
            text(&tr_pick(pt_, en), &a().f_row, rf(r.left + 34.0, r.top, r.right - 6.0, r.bottom), if sel && !vidro { rgb(255, 255, 255, 1.0) } else { tinta });
            hit(1, i as i32, r);
            y += 30.0;
        }
    }
    let x0 = sbw;
    // a barra de ferramentas (no Sequoia desenhada aqui; no Tahoe/Golden Gate a barra unificada do app2d)
    if !vidro {
        fill(rf(x0, 0.0, sz.width, BARRA), if dark { rgb(40, 40, 42, 1.0) } else { rgb(246, 246, 246, 1.0) }, 0.0);
        fill(rf(x0, BARRA - 0.5, sz.width, BARRA), linha, 0.0);
    }
    let bot = |r: RectF| {
        if vidro {
            glass_button(r, dark, false);
        }
        bar_button(r);
    };
    // esconder a barra lateral
    let r_sb = rf(if sbw > 0.0 { sbw - 44.0 } else { 80.0 }, 8.0, if sbw > 0.0 { sbw - 8.0 } else { 116.0 }, 44.0);
    bot(r_sb);
    icon_sidebar(pt((r_sb.left + r_sb.right) / 2.0, 26.0), tinta);
    hit(5, 0, r_sb);
    let mut bx = x0 + 14.0 + if sbw == 0.0 { 110.0 } else { 0.0 };
    if a().aberta >= 0 {
        let r = rf(bx, 8.0, bx + 36.0, 44.0);
        bot(r);
        text("\u{E76B}", &a().f_icone, r, tinta);
        hit(6, 0, r);
        bx += 46.0;
    }
    let titulo = if a().aberta >= 0 { a().familias[a().aberta as usize].nome.clone() } else { tr_pick("Catálogo de Fontes", "Font Book") };
    text(&titulo, &a().f_titulo, rf(bx, 4.0, bx + 260.0, 30.0), tinta);
    let sub = if a().aberta >= 0 {
        estilos_txt(a().familias[a().aberta as usize].faces.len())
    } else {
        let n = visiveis().len();
        format!("{n} {}", if n == 1 { tr_pick("família", "family") } else { tr_pick("famílias", "families") })
    };
    text(&sub, &a().f_peq, rf(bx, 28.0, bx + 260.0, 46.0), cinza);
    // à direita: grade/lista, informação, +, busca
    let d = if vidro && comum::semaforo::direita() { 84.0 } else { 0.0 };
    let sr = rf(sz.width - 14.0 - d - 190.0, 10.0, sz.width - 14.0 - d, 42.0);
    glass_field(sr, dark);
    icon_search(pt(sr.left + 18.0, 26.0), cinza, 0.9);
    let q = a().busca.clone();
    text(if q.is_empty() { "" } else { &q }, &a().f_row, rf(sr.left + 32.0, sr.top, sr.right - 8.0, sr.bottom), tinta);
    if q.is_empty() {
        text(&tr_pick("Buscar", "Search"), &a().f_row, rf(sr.left + 32.0, sr.top, sr.right - 8.0, sr.bottom), cinza);
    }
    hit(4, 0, sr);
    let mut rx = sr.left - 10.0;
    let mut botao = |kind: i32, arg: i32, glifo: &str, on: bool| {
        let r = rf(rx - 36.0, 8.0, rx, 44.0);
        bot(r);
        if on && !vidro {
            fill(inflate(r, -4.0), rgb(0, 0, 0, if dark { 0.3 } else { 0.08 }), 6.0);
        }
        text(glifo, &a().f_icone, r, if on { destaque() } else { tinta });
        hit(kind, arg, r);
        rx -= 42.0;
    };
    botao(8, 0, "\u{E710}", false); // instalar
    if a().aberta < 0 {
        botao(3, 1, "\u{E8FD}", a().lista);
        botao(3, 0, "\u{F0E2}", !a().lista);
    }
    let top = BARRA;
    push_clip(rf(x0, top, sz.width, sz.height));
    if a().aberta >= 0 {
        paint_detalhe(rf(x0, top, sz.width, sz.height));
    } else if a().lista {
        paint_lista(rf(x0, top, sz.width, sz.height));
    } else {
        paint_grade(rf(x0, top, sz.width, sz.height));
    }
    pop_clip();
}
fn paint_grade(area: RectF) {
    let (tinta, cinza, _linha, _) = cores();
    let dark = dark();
    let v = visiveis();
    let w = area.right - area.left - 24.0;
    let cols = ((w / TILE_W).floor() as usize).max(1);
    let tw = w / cols as f32;
    let y0 = area.top + 14.0 - a().scroll;
    for (k, &i) in v.iter().enumerate() {
        let (c, l) = (k % cols, k / cols);
        let r = rf(area.left + 12.0 + c as f32 * tw, y0 + l as f32 * TILE_H, area.left + 12.0 + (c + 1) as f32 * tw, y0 + (l + 1) as f32 * TILE_H);
        if r.bottom < area.top || r.top > area.bottom {
            continue;
        }
        let f = a().familias[i].clone();
        let caixa = rf(r.left + 8.0, r.top + 4.0, r.right - 8.0, r.top + 104.0);
        let sel = a().sel == i as i32;
        fill(caixa, if dark { rgb(255, 255, 255, 0.06) } else { rgb(0, 0, 0, 0.035) }, 10.0);
        if sel {
            stroke_rect(caixa, destaque(), 10.0, 3.0);
        }
        text("Aa", &formato_c(&f.nome, 52.0), caixa, tinta);
        let nr = rf(r.left + 4.0, caixa.bottom + 6.0, r.right - 4.0, caixa.bottom + 24.0);
        if sel {
            let tw_ = text_w(&a().f_peq_c, &f.nome).min(nr.right - nr.left);
            let cx = (nr.left + nr.right) / 2.0;
            fill(rf(cx - tw_ / 2.0 - 6.0, nr.top, cx + tw_ / 2.0 + 6.0, nr.bottom), destaque(), 5.0);
        }
        text(&f.nome, &a().f_peq_c, nr, if sel { rgb(255, 255, 255, 1.0) } else { tinta });
        text(&estilos_txt(f.faces.len()), &a().f_peq_c, rf(r.left, nr.bottom, r.right, nr.bottom + 16.0), cinza);
        hit(2, i as i32, caixa);
    }
    let linhas = v.len().div_ceil(cols);
    a().altura_conteudo = linhas as f32 * TILE_H + 28.0;
    if v.is_empty() {
        text(&tr_pick("Nenhuma Fonte", "No Fonts"), &a().f_centro, area, cinza);
    }
}
fn paint_lista(area: RectF) {
    let (tinta, cinza, linha, _) = cores();
    let v = visiveis();
    let mut y = area.top - a().scroll;
    for &i in &v {
        let r = rf(area.left + 10.0, y, area.right - 10.0, y + ROW);
        y += ROW;
        if r.bottom < area.top || r.top > area.bottom {
            continue;
        }
        let f = a().familias[i].clone();
        let sel = a().sel == i as i32;
        if sel {
            fill(r, destaque(), 6.0);
        }
        let c1 = if sel { rgb(255, 255, 255, 1.0) } else { tinta };
        let c2 = if sel { rgb(255, 255, 255, 0.8) } else { cinza };
        text(&f.nome, &a().f_row_b, rf(r.left + 12.0, r.top + 6.0, r.left + 240.0, r.top + 26.0), c1);
        text(&estilos_txt(f.faces.len()), &a().f_peq, rf(r.left + 12.0, r.top + 28.0, r.left + 240.0, r.top + 46.0), c2);
        text(&frase(), &formato(&f.nome, 22.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, false), rf(r.left + 250.0, r.top, r.right - 12.0, r.bottom), c1);
        if !sel {
            fill(rf(r.left + 12.0, r.bottom - 0.5, r.right, r.bottom), linha, 0.0);
        }
        hit(2, i as i32, r);
    }
    a().altura_conteudo = v.len() as f32 * ROW + 20.0;
}
fn paint_detalhe(area: RectF) {
    let (tinta, cinza, linha, _) = cores();
    let dark = dark();
    let f = a().familias[a().aberta as usize].clone();
    // Amostra | Caracteres | Informações
    let rotulos = [tr_pick("Amostra", "Sample"), tr_pick("Caracteres", "Characters"), tr_pick("Informações", "Info")];
    let cx = (area.left + area.right) / 2.0;
    let sr = rf(cx - 150.0, area.top + 12.0, cx + 150.0, area.top + 40.0);
    let refs: Vec<&str> = rotulos.iter().map(|s| s.as_str()).collect();
    let sel = match a().pagina {
        Pagina::Amostra => 0,
        Pagina::Caracteres => 1,
        Pagina::Info => 2,
    };
    for (i, r) in kit::segmentos(7, sr, &refs, sel).iter().enumerate() {
        hit(7, i as i32, *r);
    }
    let top = sr.bottom + 14.0;
    push_clip(rf(area.left, top, area.right, area.bottom));
    let mut y = top + 8.0 - a().scroll_det;
    let x = area.left + 32.0;
    let xr = area.right - 32.0;
    match a().pagina {
        Pagina::Amostra => {
            for (k, fc) in f.faces.iter().enumerate() {
                let fmt_ = formato(&f.nome, 34.0, fc.peso, fc.estilo, true);
                text(&fc.nome, &a().f_peq, rf(x, y, xr, y + 18.0), cinza);
                y += 20.0;
                let alto = 4.0 * 44.0;
                text(&format!("{}\n{}", ALFABETO.replace('\n', " ").split_at(27).0, frase()), &fmt_, rf(x, y, xr, y + alto), tinta);
                y += 100.0;
                if k + 1 < f.faces.len() {
                    fill(rf(x, y, xr, y + 0.5), linha, 0.0);
                    y += 14.0;
                }
            }
        }
        Pagina::Caracteres => {
            let cel = 52.0;
            let cols = (((xr - x) / cel).floor() as usize).max(1);
            let fmt_ = formato_c(&f.nome, 26.0);
            let mut cps: Vec<u32> = Vec::new();
            unsafe {
                let mut c: Option<IDWriteFontCollection> = None;
                let _ = dw().GetSystemFontCollection(&mut c, false);
                let w_ = wz(&f.nome);
                let (mut idx, mut ex) = (0u32, BOOL(0));
                if let Some(c) = c {
                    if c.FindFamilyName(PCWSTR(w_.as_ptr()), &mut idx, &mut ex).is_ok() && ex.as_bool() {
                        if let Ok(font) = c.GetFontFamily(idx).and_then(|fam| fam.GetFirstMatchingFont(DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL)) {
                            for (a0, b0) in [(0x21u32, 0x7E), (0xA1, 0x17F), (0x370, 0x3FF), (0x400, 0x4FF), (0x2000, 0x206F), (0x20A0, 0x20BF), (0x2100, 0x214F), (0x2190, 0x21FF), (0x2200, 0x22FF), (0x25A0, 0x25FF), (0x2600, 0x26FF), (0xF020, 0xF0FF)] {
                                for cp in a0..=b0 {
                                    if font.HasCharacter(cp).map(|b| b.as_bool()).unwrap_or(false) {
                                        cps.push(cp);
                                    }
                                }
                                if cps.len() > 1200 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            for (k, cp) in cps.iter().enumerate() {
                let (c, l) = (k % cols, k / cols);
                let r = rf(x + c as f32 * cel, y + l as f32 * cel, x + (c + 1) as f32 * cel, y + (l + 1) as f32 * cel);
                if r.bottom < top || r.top > area.bottom {
                    continue;
                }
                stroke_rect(inflate(r, -2.0), linha, 4.0, 0.75);
                if let Some(ch) = char::from_u32(*cp) {
                    text(&ch.to_string(), &fmt_, r, tinta);
                }
            }
            y += cps.len().div_ceil(cols) as f32 * cel + 10.0;
            text(&format!("{} {}", f.glifos, tr_pick("glifos na fonte", "glyphs in font")), &a().f_peq, rf(x, y, xr, y + 18.0), cinza);
            y += 24.0;
        }
        Pagina::Info => {
            let face = f.faces.get(a().face.min(f.faces.len().saturating_sub(1))).cloned();
            let mut linhas: Vec<(String, String)> = vec![
                (tr_pick("Família", "Family"), f.nome.clone()),
                (tr_pick("Estilos", "Styles"), f.faces.iter().map(|x| x.nome.clone()).collect::<Vec<_>>().join(", ")),
                (tr_pick("Tipo", "Kind"), face.as_ref().map(|x| tipo_de(&x.arquivo)).unwrap_or_default()),
                (tr_pick("Local", "Location"), face.as_ref().map(|x| x.arquivo.clone()).unwrap_or_default()),
                (tr_pick("Instalada para", "Installed for"), if f.do_usuario { tr_pick("Este usuário", "This user") } else { tr_pick("Todos os usuários", "All users") }),
                (tr_pick("Glifos", "Glyph count"), f.glifos.to_string()),
                (tr_pick("Largura fixa", "Fixed width"), if f.fixa { tr_pick("Sim", "Yes") } else { tr_pick("Não", "No") }),
                (tr_pick("Versão", "Version"), f.versao.clone()),
                (tr_pick("Fabricante", "Manufacturer"), f.fabricante.clone()),
                (tr_pick("Designer", "Designer"), f.designer.clone()),
                (tr_pick("Copyright", "Copyright"), f.copyright.clone()),
            ];
            linhas.retain(|(_, v)| !v.is_empty());
            let fw = app2d::fmt_full(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true, None);
            unsafe {
                let _ = fw.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            }
            let rot = app2d::fmt_full(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING, false, None);
            text(&f.nome, &formato(&f.nome, 40.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, false), rf(x, y, xr, y + 56.0), tinta);
            y += 70.0;
            for (k, v) in linhas {
                let alto = if v.len() > 70 { 38.0 } else { 22.0 };
                text(&k, &rot, rf(x, y, x + 130.0, y + 20.0), cinza);
                text(&v, &fw, rf(x + 144.0, y + 1.0, xr, y + alto + 2.0), tinta);
                y += alto + 8.0;
            }
            if f.do_usuario {
                y += 10.0;
                let r = rf(x + 144.0, y, x + 144.0 + 150.0, y + 30.0);
                kit::botao(kit::Botao::novo(r, &tr_pick("Remover Família…", "Remove Family…"), kit::Papel::Perigo).tema(dark, comum::tema::vidro()));
                hit(9, a().aberta, r);
                y += 40.0;
            }
        }
    }
    a().altura_conteudo = y + a().scroll_det - top + 20.0;
    pop_clip();
}
fn tipo_de(p: &str) -> String {
    let e = p.rsplit('.').next().unwrap_or("").to_lowercase();
    match e.as_str() {
        "otf" => "OpenType PostScript".into(),
        "ttf" => "TrueType".into(),
        "ttc" => tr_pick("Coleção TrueType", "TrueType Collection"),
        "fon" => tr_pick("Bitmap do Windows", "Windows Bitmap"),
        _ => e.to_uppercase(),
    }
}

// ---- desenho: Leopard (três colunas)
fn paint_leopard() {
    let sz = size();
    let dark = dark();
    let (tinta, cinza, linha, fundo) = cores();
    unsafe { comum::leopard::metal(app2d::rt(), rf(0.0, 0.0, sz.width, BARRA), true, dark, true, 0.0) };
    // a busca do Leopard: o campo redondo à direita
    let sr = rf(sz.width - 210.0, 14.0, sz.width - 14.0, 38.0);
    fill(sr, rgb(255, 255, 255, 1.0), 12.0);
    stroke_rect(sr, rgb(0, 0, 0, 0.4), 12.0, 1.0);
    icon_search(pt(sr.left + 14.0, 26.0), rgb(90, 90, 90, 1.0), 0.8);
    let q = a().busca.clone();
    text(if q.is_empty() { "" } else { &q }, &a().f_row, rf(sr.left + 26.0, sr.top, sr.right - 8.0, sr.bottom), rgb(0, 0, 0, 1.0));
    hit(4, 0, sr);
    text(&tr_pick("Catálogo de Fontes", "Font Book"), &a().f_tit, rf(0.0, 0.0, sz.width, 14.0), rgb(40, 40, 40, 1.0));
    let (c1, c2) = (170.0, 400.0);
    let base = sz.height - 26.0;
    // coluna Coleção
    fill(rf(0.0, BARRA, c1, base), comum::leopard::sidebar(true, dark), 0.0);
    text(&tr_pick("Coleção", "Collection"), &a().f_peq, rf(10.0, BARRA + 2.0, c1, BARRA + 20.0), cinza);
    let mut y = BARRA + 22.0;
    for (i, (c, pt_, en)) in COLECOES.iter().enumerate() {
        let r = rf(0.0, y, c1, y + 20.0);
        let sel = *c == a().colecao;
        if sel {
            unsafe {
                if let Some(lb) = linear(app2d::rt(), &[(0.0, rgb(96, 152, 226, 1.0)), (1.0, rgb(41, 102, 200, 1.0))], pt(0.0, r.top), pt(0.0, r.bottom)) {
                    app2d::rt().FillRectangle(&r, &lb);
                }
            }
        }
        text(&tr_pick(pt_, en), &a().f_row, rf(r.left + 24.0, r.top, r.right - 4.0, r.bottom), if sel { rgb(255, 255, 255, 1.0) } else { tinta });
        hit(1, i as i32, r);
        y += 20.0;
    }
    fill(rf(c1, BARRA, c1 + 1.0, base), rgb(0, 0, 0, 0.35), 0.0);
    // coluna Fonte
    fill(rf(c1 + 1.0, BARRA, c2, base), fundo, 0.0);
    text(&tr_pick("Fonte", "Font"), &a().f_peq, rf(c1 + 10.0, BARRA + 2.0, c2, BARRA + 20.0), cinza);
    fill(rf(c1 + 1.0, BARRA + 20.0, c2, BARRA + 21.0), linha, 0.0);
    push_clip(rf(c1 + 1.0, BARRA + 21.0, c2, base));
    let mut y = BARRA + 21.0 - a().scroll;
    let v = visiveis();
    for (k, &i) in v.iter().enumerate() {
        let r = rf(c1 + 1.0, y, c2, y + 19.0);
        y += 19.0;
        if r.bottom < BARRA || r.top > base {
            continue;
        }
        let sel = a().sel == i as i32;
        if sel {
            fill(r, rgb(56, 117, 215, 1.0), 0.0);
        } else if k % 2 == 1 {
            fill(r, rgb(237, 243, 254, if dark { 0.06 } else { 1.0 }), 0.0);
        }
        text(&a().familias[i].nome.clone(), &a().f_row, rf(r.left + 20.0, r.top, r.right - 4.0, r.bottom), if sel { rgb(255, 255, 255, 1.0) } else { tinta });
        hit(2, i as i32, r);
    }
    a().altura_conteudo = v.len() as f32 * 19.0 + 4.0;
    pop_clip();
    fill(rf(c2, BARRA, c2 + 1.0, base), rgb(0, 0, 0, 0.35), 0.0);
    // a amostra, com o controle de tamanho vertical à direita
    let ar = rf(c2 + 1.0, BARRA, sz.width, base);
    fill(ar, fundo, 0.0);
    if a().sel >= 0 {
        let f = a().familias[a().sel as usize].clone();
        let fc = f.faces.get(a().face.min(f.faces.len().saturating_sub(1))).cloned();
        let (peso, estilo) = fc.as_ref().map(|x| (x.peso, x.estilo)).unwrap_or((DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL));
        text(&format!("{} {}", f.nome, fc.map(|x| x.nome).unwrap_or_default()), &a().f_peq_c, rf(ar.left, ar.top + 6.0, ar.right - 30.0, ar.top + 24.0), cinza);
        text(ALFABETO, &formato(&f.nome, a().tamanho, peso, estilo, true), rf(ar.left + 16.0, ar.top + 34.0, ar.right - 36.0, ar.bottom - 8.0), tinta);
    }
    let sl = rf(sz.width - 20.0, BARRA + 30.0, sz.width - 16.0, base - 30.0);
    fill(sl, rgb(0, 0, 0, 0.2), 2.0);
    let f = (a().tamanho - 9.0) / (288.0 - 9.0);
    let ky = sl.bottom - (sl.bottom - sl.top) * f.sqrt();
    circle(pt((sl.left + sl.right) / 2.0, ky), 7.0, rgb(255, 255, 255, 1.0), true, 1.0);
    circle(pt((sl.left + sl.right) / 2.0, ky), 7.0, rgb(0, 0, 0, 0.4), false, 1.0);
    hit(10, 0, inflate(sl, 10.0));
    text(&format!("{} pt", a().tamanho.round()), &a().f_peq, rf(sz.width - 70.0, ar.top + 6.0, sz.width - 26.0, ar.top + 24.0), cinza);
    // a barra de baixo, com + e o total
    unsafe { comum::leopard::metal(app2d::rt(), rf(0.0, base, sz.width, sz.height), true, dark, false, 0.0) };
    let r = rf(c1 + 6.0, base + 3.0, c1 + 28.0, sz.height - 3.0);
    text("+", &a().f_centro, r, rgb(30, 30, 30, 1.0));
    hit(8, 0, r);
    if a().sel >= 0 && a().familias[a().sel as usize].do_usuario {
        let r = rf(c1 + 30.0, base + 3.0, c1 + 52.0, sz.height - 3.0);
        text("–", &a().f_centro, r, rgb(30, 30, 30, 1.0));
        hit(9, a().sel, r);
    }
    text(&format!("{} {}", v.len(), tr_pick("fontes", "fonts")), &a().f_peq_c, rf(c1, base, c2, sz.height), rgb(40, 40, 40, 1.0));
}

fn paint() {
    if !begin_paint() {
        return;
    }
    a().hits.clear();
    if leo() {
        paint_leopard();
    } else {
        paint_moderno();
    }
    end_paint();
}

// ---- ações
fn instalar() {
    let Some(p) = pick_file(false, &[(&tr_pick("Fontes", "Fonts"), "*.ttf;*.otf;*.ttc"), (&tr_pick("Todos os arquivos", "All files"), "*.*")], None, None) else { return };
    let src = std::path::Path::new(&p);
    let Some(nome) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
    let destino = format!("{}{}", pasta_usuario(), nome);
    let _ = std::fs::create_dir_all(pasta_usuario());
    if std::fs::copy(src, &destino).is_err() {
        message_box(&tr_pick("Não foi possível instalar a fonte.", "The font couldn’t be installed."), &tr_pick("Catálogo de Fontes", "Font Book"), MB_OK | MB_ICONERROR);
        return;
    }
    unsafe {
        let mut k = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows NT\\CurrentVersion\\Fonts"), 0, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut k, None).is_ok() {
            let base = nome.rsplit_once('.').map(|x| x.0).unwrap_or(&nome);
            let tipo = if nome.to_lowercase().ends_with(".otf") { "OpenType" } else { "TrueType" };
            let v = wz(&format!("{base} ({tipo})"));
            let d = wz(&destino);
            let bytes = std::slice::from_raw_parts(d.as_ptr() as *const u8, d.len() * 2);
            let _ = RegSetValueExW(k, PCWSTR(v.as_ptr()), 0, REG_SZ, Some(bytes));
            let _ = RegCloseKey(k);
        }
        let d = wz(&destino);
        AddFontResourceW(PCWSTR(d.as_ptr()));
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_FONTCHANGE, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None);
    }
    recarregar();
    if let Some(i) = a().familias.iter().position(|f| f.faces.iter().any(|x| x.arquivo.eq_ignore_ascii_case(&destino))) {
        a().colecao = Colecao::Minhas;
        a().sel = i as i32;
    }
    invalidate();
}
fn remover(i: usize) {
    let f = a().familias[i].clone();
    if !f.do_usuario {
        return;
    }
    let msg = tr_pick("Remover a família “{}”? Os apps abertos podem continuar usando a fonte até serem fechados.", "Remove the “{}” family? Open apps may keep using it until they quit.").replace("{}", &f.nome);
    if message_box(&msg, &tr_pick("Catálogo de Fontes", "Font Book"), MB_OKCANCEL | MB_ICONWARNING) != IDOK {
        return;
    }
    let usuario = pasta_usuario();
    unsafe {
        let mut k = HKEY::default();
        let ok_reg = RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows NT\\CurrentVersion\\Fonts"), 0, KEY_READ | KEY_SET_VALUE, &mut k).is_ok();
        for fc in &f.faces {
            if !fc.arquivo.to_lowercase().starts_with(&usuario) {
                continue;
            }
            let w_ = wz(&fc.arquivo);
            let _ = RemoveFontResourceW(PCWSTR(w_.as_ptr()));
            if ok_reg {
                // o valor do registro que aponta para este arquivo
                let mut idx = 0u32;
                loop {
                    let mut nome = [0u16; 512];
                    let mut nl = nome.len() as u32;
                    let mut dados = [0u8; 2048];
                    let mut dl = dados.len() as u32;
                    if RegEnumValueW(k, idx, PWSTR(nome.as_mut_ptr()), &mut nl, None, None, Some(dados.as_mut_ptr()), Some(&mut dl)).is_err() {
                        break;
                    }
                    let d16: Vec<u16> = dados[..dl as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                    let caminho = String::from_utf16_lossy(&d16);
                    if caminho.eq_ignore_ascii_case(&fc.arquivo) {
                        let _ = RegDeleteValueW(k, PCWSTR(nome.as_ptr()));
                        continue;
                    }
                    idx += 1;
                }
            }
            let _ = std::fs::remove_file(&fc.arquivo);
        }
        if ok_reg {
            let _ = RegCloseKey(k);
        }
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_FONTCHANGE, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None);
    }
    a().aberta = -1;
    a().sel = -1;
    recarregar();
    invalidate();
}
fn recarregar() {
    a().formatos.clear();
    a().familias = carregar_fontes(true);
}
fn abrir(i: i32) {
    a().aberta = i;
    a().sel = i;
    a().face = 0;
    a().scroll_det = 0.0;
    a().pagina = Pagina::Amostra;
}
fn abrir_busca(r: RectF) {
    let ins = if leo() { 26.0 } else { 32.0 };
    let q = a().busca.clone();
    field_open(rf(r.left + ins, r.top + 4.0, r.right - 8.0, r.bottom - 4.0), &q, 13.0, false, |t, key| {
        a().busca = if key == VK_ESCAPE.0 as i32 { String::new() } else { t };
        a().scroll = 0.0;
        invalidate();
    });
}
fn menu_familia(i: usize, p: POINT) {
    let f = a().familias[i].clone();
    let mut items = vec![Item::new(tr_pick("Mostrar Família", "Show Family"), 1), Item::new(tr_pick("Copiar Nome", "Copy Name"), 2)];
    if let Some(fc) = f.faces.first() {
        if !fc.arquivo.is_empty() {
            items.push(Item::new(tr_pick("Mostrar no Finder", "Show in Finder"), 3));
        }
    }
    if f.do_usuario {
        items.push(Item::sep());
        items.push(Item::new(tr_pick("Remover Família…", "Remove Family…"), 4));
    }
    match ctxmenu::show_items(wnd(), p, &items) {
        1 => abrir(i as i32),
        2 => {
            let _ = clipboard_set_text(wnd(), &f.nome);
        }
        3 => {
            if let Some(fc) = f.faces.first() {
                let _ = shell_open("explorer.exe", Some(&format!("/select,\"{}\"", fc.arquivo)));
            }
        }
        4 => remover(i),
        _ => {}
    }
    invalidate();
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s_ = sc();
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => on_size(l),
            WM_DPICHANGED => on_dpi(w_, l),
            WM_SETTINGCHANGE => invalidate(),
            m_ if m_ == WM_APP + 77 => field_close(), // a busca perdeu o foco
            WM_FONTCHANGE => {
                recarregar();
                invalidate();
            }
            WM_CTLCOLOREDIT => {
                let bg = if leo() { colorref(255, 255, 255) } else if dark() { colorref(58, 58, 60) } else { colorref(228, 228, 233) };
                return field_colors(comum::windows::Win32::Graphics::Gdi::HDC(w_.0 as *mut _), bg);
            }
            WM_COMMAND if hiword(w_.0) == 0x0300 /* EN_CHANGE */ => {
                // busca ao vivo, a cada letra
                let fh = app2d::s().field.h;
                if !fh.0.is_null() {
                    let n = GetWindowTextLengthW(fh);
                    let mut buf = vec![0u16; n as usize + 1];
                    let got = GetWindowTextW(fh, &mut buf);
                    a().busca = String::from_utf16_lossy(&buf[..got as usize]);
                    a().scroll = 0.0;
                    if a().aberta >= 0 {
                        a().aberta = -1;
                    }
                    invalidate();
                }
            }
            WM_MOUSEWHEEL => {
                let d = wheel_delta(w_) / 120.0 * 60.0;
                let vis = size().height - BARRA;
                if a().aberta >= 0 && !leo() {
                    let mx = (a().altura_conteudo - vis + 60.0).max(0.0);
                    a().scroll_det = (a().scroll_det - d).clamp(0.0, mx);
                } else {
                    let mx = (a().altura_conteudo - vis + 30.0).max(0.0);
                    a().scroll = (a().scroll - d).clamp(0.0, mx);
                }
                invalidate();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONUP => {
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                for ht in a().hits.clone() {
                    if !in_rect(&ht.r, x, y) {
                        continue;
                    }
                    match ht.kind {
                        1 => {
                            a().colecao = COLECOES[ht.arg as usize].0;
                            a().aberta = -1;
                            a().scroll = 0.0;
                        }
                        2 => {
                            a().sel = ht.arg;
                            a().face = 0;
                            if m == WM_LBUTTONDBLCLK && !leo() {
                                abrir(ht.arg);
                            } else if m == WM_RBUTTONUP {
                                let p = to_screen(h, get_x_lparam(l), get_y_lparam(l));
                                menu_familia(ht.arg as usize, p);
                                return LRESULT(0);
                            }
                        }
                        3 => {
                            a().lista = ht.arg == 1;
                            a().scroll = 0.0;
                            set_app_setting("fontes_lista", if a().lista { "1" } else { "0" });
                        }
                        4 => {
                            abrir_busca(ht.r);
                            return LRESULT(0);
                        }
                        5 => a().sb_oculta = !a().sb_oculta,
                        6 => a().aberta = -1,
                        7 => {
                            a().pagina = [Pagina::Amostra, Pagina::Caracteres, Pagina::Info][ht.arg as usize];
                            a().scroll_det = 0.0;
                        }
                        8 => instalar(),
                        9 => remover(ht.arg as usize),
                        10 => {
                            a().tamanho = tamanho_em(y, ht.r);
                            SetCapture(h);
                        }
                        _ => {}
                    }
                    invalidate();
                    return LRESULT(0);
                }
            }
            WM_MOUSEMOVE if GetCapture() == h => {
                let y = get_y_lparam(l) as f32 / s_;
                if let Some(ht) = a().hits.iter().find(|x| x.kind == 10).copied() {
                    a().tamanho = tamanho_em(y, ht.r);
                    invalidate();
                }
            }
            WM_LBUTTONUP if GetCapture() == h => {
                let _ = ReleaseCapture();
            }
            WM_KEYDOWN => {
                let v = visiveis();
                let pos = v.iter().position(|&i| i as i32 == a().sel);
                let passo = |d: i32| -> Option<usize> {
                    let p = pos.map(|p| p as i32 + d).unwrap_or(0).clamp(0, v.len() as i32 - 1);
                    v.get(p as usize).copied()
                };
                match VIRTUAL_KEY(w_.0 as u16) {
                    VK_DOWN | VK_RIGHT if a().aberta < 0 => {
                        if let Some(i) = passo(1) {
                            a().sel = i as i32;
                        }
                    }
                    VK_UP | VK_LEFT if a().aberta < 0 => {
                        if let Some(i) = passo(-1) {
                            a().sel = i as i32;
                        }
                    }
                    VK_RETURN if a().sel >= 0 && !leo() => abrir(a().sel),
                    VK_ESCAPE | VK_BACK => a().aberta = -1,
                    _ => {
                        if GetKeyState(VK_CONTROL.0 as i32) < 0 && w_.0 as u8 == b'F' {
                            if let Some(ht) = a().hits.iter().find(|x| x.kind == 4).copied() {
                                abrir_busca(ht.r);
                            }
                        }
                    }
                }
                invalidate();
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}
fn tamanho_em(y: f32, r: RectF) -> f32 {
    let sl = inflate(r, -10.0);
    let f = ((sl.bottom - y) / (sl.bottom - sl.top)).clamp(0.0, 1.0);
    9.0 + (288.0 - 9.0) * f * f
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    let fam = family();
    let mk = |s: f32, w: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT| fmt_full(s, w, al, false, Some(&fam));
    use DWRITE_TEXT_ALIGNMENT_CENTER as C;
    use DWRITE_TEXT_ALIGNMENT_LEADING as L;
    *A.get() = Some(St {
        familias: Vec::new(),
        colecao: Colecao::Todas,
        busca: String::new(),
        sel: -1,
        aberta: -1,
        face: 0,
        pagina: Pagina::Amostra,
        lista: comum::ajustes::setting("fontes_lista", "0") == "1",
        sb_oculta: false,
        scroll: 0.0,
        scroll_det: 0.0,
        altura_conteudo: 0.0,
        tamanho: 36.0,
        hits: Vec::new(),
        formatos: HashMap::new(),
        f_row: mk(13.0, DWRITE_FONT_WEIGHT_NORMAL, L),
        f_row_b: mk(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, L),
        f_peq: mk(11.0, DWRITE_FONT_WEIGHT_NORMAL, L),
        f_peq_c: mk(11.0, DWRITE_FONT_WEIGHT_NORMAL, C),
        f_tit: mk(11.0, DWRITE_FONT_WEIGHT_NORMAL, C),
        f_titulo: mk(15.0, DWRITE_FONT_WEIGHT_BOLD, L),
        f_centro: mk(14.0, DWRITE_FONT_WEIGHT_NORMAL, C),
        f_icone: fmt_full(15.0, DWRITE_FONT_WEIGHT_NORMAL, C, false, Some(&icon_family())),
    });
    a().familias = carregar_fontes(false);
    if let Some(i) = visiveis().first() {
        a().sel = *i as i32;
    }
    set_bar_wanted(BARRA);
    let Some(h) = create_main("CatalogoFontesJanela", &tr_pick("Catálogo de Fontes", "Font Book"), proc_, 1000, 680) else { std::process::exit(1) };
    show(h, SW_SHOWNORMAL);
    std::process::exit(app2d::run());
}
