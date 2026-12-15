//! Notas: o editor de texto rico (porte de src\notas\editor.cpp). Cada parágrafo vira um IDWriteTextLayout (estilo,
//! negrito/itálico/sublinhado/tachado, realces, variáveis e resultados das Notas Matemáticas); cursor amarelo,
//! seleção, listas (marcadores, traços, números, verificação), seções recolhíveis nos títulos, tabelas (TAB entre as
//! células), anexos (imagem ou cartão), desfazer/refazer, área de transferência com formatação e as Ferramentas de
//! Escrita (locais e a troca pelo texto da IA em Markdown simples).

use std::collections::HashMap;

use comum::app2d::{d2d, dw};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::*;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount64;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::*;

use crate::dados::*;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Pos {
    pub p: i32,
    pub o: i32,
}
fn pos(p: i32, o: i32) -> Pos {
    Pos { p, o }
}
const MARGIN: f32 = 24.0;
const INDENT: f32 = 26.0;
const TOP_PAD: f32 = 34.0;
const CELL_PAD: f32 = 8.0;
const ROW_PAD: f32 = 7.0;
// medidas de cada estilo (tamanho, altura da linha, espaço depois, peso)
struct StyleM {
    size: f32,
    line: f32,
    after: f32,
    w: DWRITE_FONT_WEIGHT,
}
const SM: [StyleM; 5] = [
    StyleM { size: 24.0, line: 30.0, after: 6.0, w: DWRITE_FONT_WEIGHT_BOLD },     // Título
    StyleM { size: 18.0, line: 23.0, after: 4.0, w: DWRITE_FONT_WEIGHT_BOLD },     // Cabeçalho
    StyleM { size: 14.0, line: 18.0, after: 3.0, w: DWRITE_FONT_WEIGHT_BOLD },     // Subcabeçalho
    StyleM { size: 13.0, line: 17.5, after: 0.0, w: DWRITE_FONT_WEIGHT_NORMAL },   // Corpo
    StyleM { size: 12.0, line: 16.5, after: 0.0, w: DWRITE_FONT_WEIGHT_NORMAL },   // Monoespaçado
];
pub const W_PROOF: i32 = 0;
pub const W_LIST: i32 = 1;
pub const W_TABLE: i32 = 2;
pub const W_UPPER: i32 = 3;
pub const W_LOWER: i32 = 4;
pub const W_TITLE: i32 = 5;
pub const T_ADD_ROW: i32 = 0;
pub const T_ADD_COL: i32 = 1;
pub const T_DEL_ROW: i32 = 2;
pub const T_DEL_COL: i32 = 3;
pub const T_TO_TEXT: i32 = 4;

#[derive(Default, Clone)]
struct PL {
    tl: Option<IDWriteTextLayout>,
    x: f32,
    y: f32,
    h: f32,
    w: f32,
    base: f32,
    hidden: bool,
    number: i32,
    result_at: i32,
    pad: f32,
    cols: i32,
    col_w: f32,
    table_w: f32,
    img_w: f32,
    img_h: f32,
}
struct Ed {
    n: *mut Note,
    caret: Pos,
    anchor: Pos,
    focused: bool,
    blink_on: bool,
    scroll_y: f32,
    desired_x: f32,
    area: RectF,
    family: String,
    mono: String,
    dark: bool,
    query: String,
    typing: u8,
    typing_set: bool,
    want_reveal: bool,
    hover_chevron: i32,
    click_mode: i32,
    click_a: Pos,
    click_b: Pos,
    pl: Vec<PL>,
    dirty_layout: bool,
    layout_w: f32,
    content_h: f32,
    math: Vec<MathLine>,
    last_rt: usize,
    br_accent: Option<ID2D1SolidColorBrush>,
    br_hi: Vec<ID2D1SolidColorBrush>,
    fmt: Vec<IDWriteTextFormat>,
    imgs: HashMap<String, Option<ID2D1Bitmap>>,
}
static E: Global<Option<Ed>> = Global::new(None);
fn e() -> &'static mut Ed {
    E.get().get_or_insert_with(|| Ed {
        n: std::ptr::null_mut(),
        caret: Pos::default(),
        anchor: Pos::default(),
        focused: false,
        blink_on: true,
        scroll_y: 0.0,
        desired_x: -1.0,
        area: rf(0.0, 0.0, 0.0, 0.0),
        family: "Segoe UI".into(),
        mono: "Consolas".into(),
        dark: false,
        query: String::new(),
        typing: 0,
        typing_set: false,
        want_reveal: false,
        hover_chevron: -1,
        click_mode: 0,
        click_a: Pos::default(),
        click_b: Pos::default(),
        pl: Vec::new(),
        dirty_layout: true,
        layout_w: -1.0,
        content_h: 0.0,
        math: Vec::new(),
        last_rt: 0,
        br_accent: None,
        br_hi: Vec::new(),
        fmt: Vec::new(),
        imgs: HashMap::new(),
    })
}
fn nn() -> &'static mut Note {
    unsafe { &mut *e().n }
}
fn has_note() -> bool {
    !e().n.is_null()
}
fn text_color() -> Cor {
    if e().dark {
        col(1.0, 1.0, 1.0, 0.88)
    } else {
        col(0.11, 0.11, 0.12, 1.0)
    }
}
fn text2() -> Cor {
    if e().dark {
        col(1.0, 1.0, 1.0, 0.45)
    } else {
        col(0.0, 0.0, 0.0, 0.45)
    }
}
/// realces do Sequoia: roxo, rosa, laranja, menta, azul (texto na cor, fundo claro da mesma cor)
pub fn hi_text(h: i32) -> Cor {
    let l = [(0.55, 0.27, 0.85), (0.86, 0.18, 0.45), (0.85, 0.42, 0.0), (0.0, 0.55, 0.48), (0.0, 0.45, 0.90)];
    let d = [(0.80, 0.62, 1.0), (1.0, 0.50, 0.68), (1.0, 0.68, 0.35), (0.40, 0.90, 0.80), (0.45, 0.72, 1.0)];
    let c = if e().dark { d } else { l }[(h - 1) as usize];
    col(c.0, c.1, c.2, 1.0)
}
pub fn hi_back(h: i32) -> Cor {
    let c = [(0.69, 0.42, 0.98), (1.0, 0.30, 0.55), (1.0, 0.58, 0.15), (0.20, 0.82, 0.72), (0.25, 0.60, 1.0)][(h - 1) as usize];
    col(c.0, c.1, c.2, if e().dark { 0.30 } else { 0.22 })
}
fn less(a: Pos, b: Pos) -> bool {
    a.p < b.p || (a.p == b.p && a.o < b.o)
}
fn sel_start() -> Pos {
    if less(e().caret, e().anchor) {
        e().caret
    } else {
        e().anchor
    }
}
fn sel_end() -> Pos {
    if less(e().caret, e().anchor) {
        e().anchor
    } else {
        e().caret
    }
}
fn has_sel() -> bool {
    e().caret != e().anchor
}
fn pp(i: i32) -> &'static mut Para {
    &mut nn().paras[i as usize]
}
fn count() -> i32 {
    if has_note() {
        nn().paras.len() as i32
    } else {
        0
    }
}
fn level(p: &Para) -> i32 {
    if p.kind == K_TEXT && p.style <= S_SUBHEADING {
        p.style as i32
    } else {
        99
    }
}
fn is_row(i: i32) -> bool {
    i >= 0 && i < count() && pp(i).kind == K_ROW
}
fn is_file(i: i32) -> bool {
    i >= 0 && i < count() && pp(i).kind == K_FILE
}
const TAB: u16 = 9;
fn tabs(s: &[u16]) -> i32 {
    s.iter().filter(|&&c| c == TAB).count() as i32
}
/// colunas do bloco de linhas que contém i (a linha mais larga manda)
fn table_cols(i: i32) -> i32 {
    let (mut a, mut b) = (i, i);
    while is_row(a - 1) {
        a -= 1;
    }
    while is_row(b + 1) {
        b += 1;
    }
    (a..=b).map(|k| tabs(&pp(k).text) + 1).max().unwrap_or(1)
}
fn after(i: i32) -> f32 {
    if is_file(i) {
        10.0
    } else if is_row(i) {
        if is_row(i + 1) {
            0.0
        } else {
            10.0
        }
    } else {
        SM[pp(i).style as usize].after
    }
}
fn is_image_file(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase();
    ["png", "jpg", "jpeg", "gif", "bmp", "tif", "tiff", "webp", "heic", "ico"].contains(&ext.as_str())
}
/// nome mostrado: sem o prefixo único que o add_attachment põe ("1dd7...-foto.png" -> "foto.png")
fn shown_name(path: &str) -> String {
    let n = path.rsplit(['\\', '/']).next().unwrap_or(path);
    match n.find('-') {
        Some(d) if d >= 8 && n[..d].chars().all(|c| c.is_ascii_hexdigit()) => n[d + 1..].to_string(),
        _ => n.to_string(),
    }
}
fn img(rt: &ID2D1RenderTarget, path: &str) -> Option<ID2D1Bitmap> {
    if let Some(b) = e().imgs.get(path) {
        return b.clone();
    }
    let b = (|| unsafe {
        if !is_image_file(path) {
            return None;
        }
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let p = wz(path);
        let dec = wic.CreateDecoderFromFilename(pc(&p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        rt.CreateBitmapFromWicBitmap(&cv, None).ok()
    })();
    e().imgs.insert(path.to_string(), b.clone());
    b
}
fn release_layouts() {
    e().pl.clear();
    e().dirty_layout = true;
}
fn release_brushes() {
    e().imgs.clear();
    e().br_accent = None;
    e().br_hi.clear();
}
fn clamp_pos() {
    if !has_note() {
        return;
    }
    let fix = |q: &mut Pos| {
        q.p = q.p.clamp(0, count() - 1);
        q.o = q.o.clamp(0, pp(q.p).text.len() as i32);
    };
    fix(&mut e().caret);
    fix(&mut e().anchor);
}

// ---- layout
fn compute_hidden() {
    let mut hide = -1; // escondendo até achar um título de nível <= hide
    for i in 0..count() {
        let lv = level(pp(i));
        if hide >= 0 {
            if lv <= hide {
                hide = -1;
            } else {
                e().pl[i as usize].hidden = true;
                continue;
            }
        }
        e().pl[i as usize].hidden = false;
        if pp(i).collapsed && lv < 99 {
            hide = lv;
        }
    }
}
fn build_layouts(rt: &ID2D1RenderTarget, width: f32) {
    let ed = e();
    let key = rt.as_raw() as usize;
    if key != ed.last_rt {
        release_brushes();
        release_layouts();
        ed.last_rt = key;
    }
    unsafe {
        if ed.br_accent.is_none() {
            ed.br_accent = rt.CreateSolidColorBrush(&crate::accent_text(), None).ok();
            ed.br_hi = (1..=HI_COUNT).filter_map(|h| rt.CreateSolidColorBrush(&hi_text(h), None).ok()).collect();
        }
    }
    if !ed.dirty_layout && width == ed.layout_w && ed.pl.len() as i32 == count() {
        return;
    }
    ed.pl = vec![PL::default(); count() as usize];
    ed.layout_w = width;
    ed.dirty_layout = false;
    ed.math = eval_math(&nn().paras);
    let mut counters = [0i32; 10];
    let mut y = TOP_PAD;
    for i in 0..count() {
        let p = pp(i).clone();
        let l = &mut e().pl[i as usize];
        // numeração das listas numeradas
        if p.list == L_NONE {
            counters = [0; 10];
        } else {
            let ind = (p.indent as usize).min(9);
            for c in counters.iter_mut().skip(ind + 1) {
                *c = 0;
            }
            if p.list == L_NUMBER {
                counters[ind] += 1;
                l.number = counters[ind];
            } else {
                counters[ind] = 0;
            }
        }
        let base = MARGIN + p.indent as f32 * INDENT;
        let fmts = e().fmt.clone();
        unsafe {
            if p.kind == K_FILE {
                // anexo: imagem na largura possível (até 400 de altura) ou cartão de 52
                l.x = base;
                l.base = base;
                l.w = (width - base - MARGIN).max(40.0);
                l.tl = dw().CreateTextLayout(&[], &fmts[S_BODY as usize], l.w, 10000.0).ok();
                if let Some(tl) = &l.tl {
                    let _ = tl.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, SM[3].line, SM[3].line * 0.8);
                }
                if let Some(b) = img(rt, &p.src) {
                    let px = b.GetPixelSize();
                    // desenhos do Notas são gravados em 2x; o resto, 1 pixel = 1 pt
                    let k = if shown_name(&p.src).starts_with("desenho-") || p.src.contains("\\desenho-") { 0.5 } else { 1.0 };
                    let mut wd = l.w.min((px.width as f32 * k).max(1.0));
                    let mut h = wd * px.height as f32 / px.width.max(1) as f32;
                    if h > 400.0 {
                        wd *= 400.0 / h;
                        h = 400.0;
                    }
                    (l.img_w, l.img_h) = (wd, h);
                } else {
                    (l.img_w, l.img_h) = (l.w.min(320.0), 52.0);
                }
                l.h = l.img_h;
                l.y = y;
                y += l.h + after(i);
                continue;
            }
            if p.kind == K_ROW {
                // linha de tabela: uma parada de tabulação por coluna, sem quebra
                l.cols = table_cols(i);
                l.base = base;
                l.table_w = (width - base - MARGIN).max(120.0);
                l.col_w = l.table_w / l.cols as f32;
                l.x = base + CELL_PAD;
                l.w = l.table_w - CELL_PAD;
                l.pad = ROW_PAD;
            }
            let lead = if p.kind == K_ROW {
                0.0
            } else if p.list == L_CHECK {
                28.0
            } else if p.list != L_NONE {
                24.0
            } else {
                0.0
            };
            if p.kind != K_ROW {
                l.x = base + lead;
                l.base = base;
                l.w = (width - l.x - MARGIN).max(40.0);
            }
            let mut s = p.text.clone();
            let mut result_at = -1;
            let math = e().math.get(i as usize).cloned().unwrap_or_default();
            if !math.result.is_empty() {
                if s.len() >= 2 && s[s.len() - 1] == b'=' as u16 && s[s.len() - 2] == b' ' as u16 {
                    s.push(b' ' as u16); // "x =" -> "x = 5"
                }
                result_at = s.len() as i32;
                s.extend(math.result.encode_utf16());
            }
            l.result_at = result_at;
            let m = &SM[p.style as usize];
            let Ok(tl) = dw().CreateTextLayout(&s, &fmts[p.style as usize], l.w, 10000.0) else { continue };
            let _ = tl.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, m.line, m.line * 0.8);
            if p.kind == K_ROW {
                let _ = comum::cjk::quebrar(&tl, DWRITE_WORD_WRAPPING_NO_WRAP);
                let _ = tl.SetIncrementalTabStop(l.col_w);
            }
            let n = p.text.len();
            let mut k = 0;
            while k < n {
                // corridas de atributos
                let a = p.at[k];
                let mut j = k;
                while j < n && p.at[j] == a {
                    j += 1;
                }
                let r = DWRITE_TEXT_RANGE { startPosition: k as u32, length: (j - k) as u32 };
                if a & A_BOLD != 0 {
                    let _ = tl.SetFontWeight(if p.style == S_BODY || p.style == S_MONO { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_HEAVY }, r);
                }
                if a & A_ITALIC != 0 {
                    let _ = tl.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r);
                }
                if a & A_UNDER != 0 {
                    let _ = tl.SetUnderline(TRUE, r);
                }
                if a & A_STRIKE != 0 {
                    let _ = tl.SetStrikethrough(TRUE, r);
                }
                if hi_of(a) > 0 {
                    if let Some(b) = e().br_hi.get((hi_of(a) - 1) as usize) {
                        let _ = tl.SetDrawingEffect(b, r);
                    }
                }
                k = j;
            }
            if let Some(ba) = &e().br_accent {
                for v in &math.vars {
                    let _ = tl.SetDrawingEffect(ba, DWRITE_TEXT_RANGE { startPosition: v.0 as u32, length: v.1 as u32 });
                }
                if result_at >= 0 {
                    let _ = tl.SetDrawingEffect(ba, DWRITE_TEXT_RANGE { startPosition: result_at as u32, length: math.result.encode_utf16().count() as u32 });
                }
            }
            let mut tm = DWRITE_TEXT_METRICS::default();
            let _ = tl.GetMetrics(&mut tm);
            let l = &mut e().pl[i as usize];
            l.tl = Some(tl);
            l.h = tm.height.max(m.line);
            l.y = y + l.pad;
            y += l.h + 2.0 * l.pad + after(i);
        }
    }
    compute_hidden();
    // recolhidos não ocupam espaço
    let mut y = TOP_PAD;
    for i in 0..count() {
        let a = after(i);
        let l = &mut e().pl[i as usize];
        l.y = y + l.pad;
        if !l.hidden {
            y += l.h + 2.0 * l.pad + a;
        }
    }
    e().content_h = y + 40.0;
}
fn changed() {
    if !has_note() {
        return;
    }
    let n = nn();
    n.modified = now();
    n.dirty = true;
    let ed = e();
    ed.dirty_layout = true;
    ed.want_reveal = true;
    ed.blink_on = true;
    crate::note_edited(e().n);
}
fn hit_pos(tl: &IDWriteTextLayout, o: i32) -> (f32, f32, DWRITE_HIT_TEST_METRICS) {
    let (mut x, mut y) = (0.0, 0.0);
    let mut m = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = tl.HitTestTextPosition(o as u32, FALSE, &mut x, &mut y, &mut m);
    }
    (x, y, m)
}
/// cursor em coordenadas do conteúdo (antes da rolagem)
fn caret_rect_at(q: Pos) -> RectF {
    let ed = e();
    let Some(l) = ed.pl.get(q.p as usize) else { return rf(0.0, 0.0, 0.0, 0.0) };
    let Some(tl) = &l.tl else { return rf(0.0, 0.0, 0.0, 0.0) };
    if pp(q.p).kind == K_FILE {
        return rf(l.x - 4.0, l.y, l.x - 2.0, l.y + l.h); // à esquerda do anexo
    }
    let (x, _, m) = hit_pos(tl, q.o);
    rf(l.x + x, l.y + m.top, l.x + x + 2.0, l.y + m.top + m.height)
}
/// ponto no conteúdo -> posição
fn hit_content(x: f32, y: f32) -> Pos {
    let mut r = pos(0, 0);
    if !has_note() || e().pl.is_empty() {
        return r;
    }
    let mut best = -1;
    for i in 0..count() {
        let l = &e().pl[i as usize];
        if l.hidden {
            continue;
        }
        best = i;
        if y < l.y + l.h + l.pad + after(i) {
            break;
        }
    }
    if best < 0 {
        return r;
    }
    r.p = best;
    let l = &e().pl[best as usize];
    let Some(tl) = &l.tl else { return r };
    let (mut tr_, mut inside) = (FALSE, FALSE);
    let mut m = DWRITE_HIT_TEST_METRICS::default();
    unsafe {
        let _ = tl.HitTestPoint(x - l.x, y - l.y, &mut tr_, &mut inside, &mut m);
    }
    r.o = ((m.textPosition + if tr_.as_bool() { m.length } else { 0 }) as i32).min(pp(best).text.len() as i32);
    r
}
fn reveal() {
    if !has_note() || e().pl.is_empty() {
        return;
    }
    let c = caret_rect_at(e().caret);
    let ed = e();
    let h = ed.area.bottom - ed.area.top;
    if c.top - 8.0 < ed.scroll_y {
        ed.scroll_y = c.top - 8.0;
    }
    if c.bottom + 24.0 > ed.scroll_y + h {
        ed.scroll_y = c.bottom + 24.0 - h;
    }
    ed.scroll_y = ed.scroll_y.clamp(0.0, (ed.content_h - h).max(0.0));
}

// ---- edição
fn checkpoint(kind: i32) {
    if !has_note() {
        return;
    }
    let t = unsafe { GetTickCount64() };
    let (c, a) = (e().caret, e().anchor);
    let n = nn();
    if kind == 3 || kind != n.last_edit_kind || t - n.last_edit_at > 1500 {
        n.undo.push(Snap { paras: n.paras.clone(), cp: c.p, co: c.o, ap: a.p, ao: a.o });
        if n.undo.len() > 200 {
            n.undo.remove(0);
        }
        n.redo.clear();
    }
    n.last_edit_kind = kind;
    n.last_edit_at = t;
}
fn attr_at_caret() -> u8 {
    if e().typing_set {
        return e().typing;
    }
    let c = e().caret;
    let p = pp(c.p);
    if c.o > 0 && (c.o as usize) <= p.at.len() {
        return p.at[c.o as usize - 1];
    }
    p.at.first().copied().unwrap_or(0)
}
fn delete_range(a: Pos, b: Pos) {
    if !less(a, b) {
        return;
    }
    let paras = &mut nn().paras;
    let (ai, bi) = (a.p as usize, b.p as usize);
    if a.p == b.p {
        let pa = &mut paras[ai];
        pa.text.drain(a.o as usize..b.o as usize);
        pa.at.drain(a.o as usize..b.o as usize);
    } else if paras[bi].kind == K_FILE && b.o == 0 {
        // a seleção para antes do anexo: ele fica inteiro
        if paras[ai].kind == K_FILE {
            paras.drain(ai..bi);
            e().caret = pos(a.p, 0);
            e().anchor = e().caret;
            return;
        }
        paras[ai].text.truncate(a.o as usize);
        paras[ai].at.truncate(a.o as usize);
        paras.drain(ai + 1..bi);
    } else {
        let pb = paras[bi].clone();
        let pa = &mut paras[ai];
        if pa.kind == K_FILE {
            // o anexo selecionado some
            (pa.kind, pa.src, pa.style, pa.list, pa.indent, pa.checked) = (pb.kind, pb.src.clone(), pb.style, pb.list, pb.indent, pb.checked);
        }
        let mut t = pa.text[..a.o as usize].to_vec();
        t.extend_from_slice(&pb.text[b.o as usize..]);
        let mut at = pa.at[..a.o as usize].to_vec();
        at.extend_from_slice(&pb.at[b.o as usize..]);
        pa.text = t;
        pa.at = at;
        if a.o == 0 && b.o == 0 {
            (pa.style, pa.list, pa.indent, pa.checked) = (pb.style, pb.list, pb.indent, pb.checked);
        }
        paras.drain(ai + 1..=bi);
    }
    e().caret = a;
    e().anchor = a;
}
fn delete_sel() {
    if has_sel() {
        delete_range(sel_start(), sel_end());
    }
}
fn insert_plain(s: &[u16], at: u8) {
    let c = e().caret;
    let p = pp(c.p);
    let o = c.o as usize;
    p.text.splice(o..o, s.iter().copied());
    p.at.splice(o..o, std::iter::repeat(at).take(s.len()));
    e().caret.o += s.len() as i32;
    e().anchor = e().caret;
}
fn split_para() {
    let c = e().caret;
    let p = pp(c.p);
    let o = c.o as usize;
    let np = Para { text: p.text.split_off(o), at: p.at.split_off(o), list: p.list, indent: p.indent, style: if p.style <= S_SUBHEADING { S_BODY } else { p.style }, ..Default::default() };
    p.collapsed = false;
    nn().paras.insert(c.p as usize + 1, np);
    e().caret = pos(c.p + 1, 0);
    e().anchor = e().caret;
}
fn insert_paras(mut v: Vec<Para>) {
    if v.is_empty() {
        return;
    }
    delete_sel();
    let c = e().caret;
    let o = c.o as usize;
    if v.len() == 1 {
        let p = pp(c.p);
        p.text.splice(o..o, v[0].text.iter().copied());
        p.at.splice(o..o, v[0].at.iter().copied());
        e().caret.o += v[0].text.len() as i32;
        e().anchor = e().caret;
        return;
    }
    let p = pp(c.p);
    let tail = p.text.split_off(o);
    let tail_at = p.at.split_off(o);
    let first = v.remove(0);
    p.text.extend(&first.text);
    p.at.extend(&first.at);
    if o == 0 {
        (p.style, p.list, p.indent, p.checked) = (first.style, first.list, first.indent, first.checked);
    }
    let mut at = c.p as usize + 1;
    for q in v {
        nn().paras.insert(at, q);
        at += 1;
    }
    let last = pp(at as i32 - 1);
    e().caret = pos(at as i32 - 1, last.text.len() as i32);
    e().anchor = e().caret;
    last.text.extend(tail);
    last.at.extend(tail_at);
}
fn is_word(c: u16) -> bool {
    char::from_u32(c as u32).map(|c| c.is_alphanumeric() || c == '_').unwrap_or(false)
}
fn prev_word(t: &[u16], mut i: i32) -> i32 {
    while i > 0 && !is_word(t[i as usize - 1]) {
        i -= 1;
    }
    while i > 0 && is_word(t[i as usize - 1]) {
        i -= 1;
    }
    i
}
fn next_word(t: &[u16], mut i: i32) -> i32 {
    let n = t.len() as i32;
    while i < n && !is_word(t[i as usize]) {
        i += 1;
    }
    while i < n && is_word(t[i as usize]) {
        i += 1;
    }
    i
}
/// o cursor entrou numa seção recolhida: abre os títulos que a escondem
fn uncollapse_around(i: i32) {
    if e().pl.len() as i32 != count() || !e().pl[i as usize].hidden {
        return;
    }
    let lv = level(pp(i));
    for k in (0..i).rev() {
        if pp(k).collapsed && level(pp(k)) < lv {
            pp(k).collapsed = false;
        }
    }
    e().dirty_layout = true;
}
fn prev_visible(i: i32) -> i32 {
    (0..i).rev().find(|&k| k as usize >= e().pl.len() || !e().pl[k as usize].hidden).unwrap_or(-1)
}
fn next_visible(i: i32) -> i32 {
    (i + 1..count()).find(|&k| k as usize >= e().pl.len() || !e().pl[k as usize].hidden).unwrap_or(-1)
}
/// parágrafos atingidos pela seleção (ou o do cursor)
fn sel_paras() -> (i32, i32) {
    let (s, en) = (sel_start(), sel_end());
    let b = if has_sel() && en.o == 0 && en.p > s.p { en.p - 1 } else { en.p };
    (s.p, b)
}
fn selection_paras() -> Vec<Para> {
    let (s, en) = (sel_start(), sel_end());
    (s.p..=en.p)
        .map(|i| {
            let mut p = pp(i).clone();
            let a = if i == s.p { s.o } else { 0 } as usize;
            let b = if i == en.p { en.o as usize } else { p.text.len() };
            p.text = p.text[a..b].to_vec();
            p.at = pp(i).at[a..b].to_vec();
            p.collapsed = false;
            p
        })
        .collect()
}
fn clip_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("NotasParagrafos")) }
}

// ---- interface pública (o main chama)
pub fn set_formats(fam: &str, mono: &str) {
    let ed = e();
    ed.family = fam.into();
    ed.mono = mono.into();
    ed.fmt = (0..5)
        .map(|s| {
            let f = cjk::format_ltr(dw(), if s == S_MONO as usize { mono } else { fam }, SM[s].w, DWRITE_FONT_STYLE_NORMAL, SM[s].size, "pt-br").expect("fonte");
            unsafe {
                let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_WRAP);
            }
            f
        })
        .collect();
    release_layouts();
}
pub fn set_dark(d: bool) {
    e().dark = d;
    release_brushes();
    release_layouts();
}
pub fn set_search(q: &str) {
    e().query = q.to_lowercase();
}
pub fn current() -> *mut Note {
    e().n
}
pub fn set_note(n: *mut Note) {
    let ed = e();
    if n == ed.n {
        return;
    }
    ed.n = n;
    ed.caret = Pos::default();
    ed.anchor = Pos::default();
    ed.scroll_y = 0.0;
    ed.desired_x = -1.0;
    ed.typing_set = false;
    release_layouts();
    if has_note() && nn().paras.is_empty() {
        nn().paras.push(Para::body());
    }
}
pub fn place_caret_at_end() {
    if !has_note() {
        return;
    }
    let c = pos(count() - 1, pp(count() - 1).text.len() as i32);
    (e().caret, e().anchor, e().want_reveal) = (c, c, true);
}
pub fn focus(on: bool) {
    e().focused = on;
    e().blink_on = true;
}
pub fn focused() -> bool {
    e().focused
}
#[allow(dead_code)]
pub fn blink_reset() {
    e().blink_on = true;
}
pub fn toggle_blink() {
    e().blink_on = !e().blink_on;
}
pub fn invalidate() {
    e().dirty_layout = true;
}
pub fn has_selection() -> bool {
    has_note() && has_sel()
}
/// grade da tabela que começa no parágrafo i: contorno arredondado, linhas entre as linhas e entre as colunas
unsafe fn draw_table_grid(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, i: i32, ox: f32, oy: f32) {
    let mut j = i;
    while is_row(j + 1) {
        j += 1;
    }
    let pl = &e().pl;
    let (a, b) = (&pl[i as usize], &pl[j as usize]);
    let (l, r) = (ox + a.base, ox + a.base + a.table_w);
    let (t, bt) = (oy + a.y - a.pad, oy + b.y + b.h + b.pad);
    br.SetColor(&if e().dark { col(1.0, 1.0, 1.0, 0.2) } else { col(0.0, 0.0, 0.0, 0.16) });
    for k in i..j {
        let q = &pl[k as usize];
        if q.hidden {
            continue;
        }
        let y = oy + q.y + q.h + q.pad;
        rt.DrawLine(pt(l, y), pt(r, y), br, 1.0, None);
    }
    for c in 1..a.cols {
        let x = l + c as f32 * a.col_w;
        rt.DrawLine(pt(x, t), pt(x, bt), br, 1.0, None);
    }
    rt.DrawRoundedRectangle(&rr(rf(l + 0.5, t + 0.5, r - 0.5, bt - 0.5), 6.0, 6.0), br, 1.0, None);
}
/// anexo: a imagem (cantos de 8) ou um cartão com a folha, o nome e o tamanho
unsafe fn draw_file(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, p: &Para, l: &PL, ox: f32, oy: f32, in_sel: bool, accent: Cor) {
    let r = rf(ox + l.x, oy + l.y, ox + l.x + l.img_w, oy + l.y + l.img_h);
    let dark = e().dark;
    if let Some(Some(b)) = e().imgs.get(&p.src) {
        let g = d2d().CreateRoundedRectangleGeometry(&rr(r, 8.0, 8.0)).ok();
        if let Some(g) = &g {
            let lp = D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e6, -1e6, 1e6, 1e6), geometricMask: std::mem::ManuallyDrop::new(Some(g.cast().unwrap())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
            rt.PushLayer(&lp, None);
        }
        rt.DrawBitmap(b, Some(&r), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        if g.is_some() {
            rt.PopLayer();
        }
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.10) });
        rt.DrawRoundedRectangle(&rr(inflate(r, -0.5), 7.5, 7.5), br, 1.0, None);
    } else {
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.07) } else { col(0.0, 0.0, 0.0, 0.035) });
        rt.FillRoundedRectangle(&rr(r, 10.0, 10.0), br);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.10) });
        rt.DrawRoundedRectangle(&rr(inflate(r, -0.5), 9.5, 9.5), br, 1.0, None);
        // folha com a ponta dobrada
        let (fx, fy, fw, fh, d) = (r.left + 14.0, r.top + 11.0, 22.0, 30.0, 7.0);
        if let Ok(g) = d2d().CreatePathGeometry() {
            if let Ok(k) = g.Open() {
                k.BeginFigure(pt(fx, fy), D2D1_FIGURE_BEGIN_FILLED);
                for q in [pt(fx + fw - d, fy), pt(fx + fw, fy + d), pt(fx + fw, fy + fh), pt(fx, fy + fh)] {
                    k.AddLine(q);
                }
                k.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = k.Close();
                br.SetColor(&if dark { col(0.3, 0.3, 0.32, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
                rt.FillGeometry(&g, br, None);
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.35) });
                rt.DrawGeometry(&g, br, 1.0, None);
                rt.DrawLine(pt(fx + fw - d, fy), pt(fx + fw - d, fy + d), br, 1.0, None);
                rt.DrawLine(pt(fx + fw - d, fy + d), pt(fx + fw, fy + d), br, 1.0, None);
            }
        }
        let name = shown_name(&p.src);
        let mut info = match std::fs::metadata(&p.src) {
            Ok(m) => {
                let kb = m.len() as f64 / 1024.0;
                if kb < 1024.0 {
                    format!("{:.0} KB", kb.max(1.0))
                } else {
                    format!("{:.1} MB", kb / 1024.0)
                }
            }
            Err(_) => tr("Arquivo não encontrado"),
        };
        if let Some(ext) = name.rsplit_once('.').map(|x| x.1).filter(|x| x.len() <= 5) {
            info = format!("{} · {info}", ext.to_uppercase());
        }
        let fam = e().family.clone();
        if let Some(t1) = cjk::format(dw(), &fam, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 13.0, "pt-br") {
            let _ = comum::cjk::quebrar(&t1, DWRITE_WORD_WRAPPING_NO_WRAP);
            let trm = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = t1.SetTrimming(&trm, None);
            br.SetColor(&text_color());
            rt.DrawText(&w(&name), &t1, &rf(r.left + 48.0, r.top + 9.0, r.right - 10.0, r.top + 27.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        if let Some(t2) = cjk::format(dw(), &fam, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 11.0, "pt-br") {
            br.SetColor(&text2());
            rt.DrawText(&w(&info), &t2, &rf(r.left + 48.0, r.top + 28.0, r.right - 10.0, r.top + 44.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
    if in_sel {
        br.SetColor(&col(accent.r, accent.g, accent.b, if e().focused { 0.38 } else { 0.18 }));
        rt.FillRoundedRectangle(&rr(r, 8.0, 8.0), br);
    }
}
fn round_stroke() -> Option<ID2D1StrokeStyle> {
    let sp = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() };
    unsafe { d2d().CreateStrokeStyle(&sp, None).ok() }
}
pub fn draw(rt: &ID2D1RenderTarget, a: RectF) {
    e().area = a;
    if !has_note() {
        return;
    }
    clamp_pos();
    build_layouts(rt, a.right - a.left);
    if e().want_reveal {
        reveal();
        e().want_reveal = false;
    }
    let ed = e();
    let h = a.bottom - a.top;
    ed.scroll_y = ed.scroll_y.clamp(0.0, (ed.content_h - h).max(0.0));
    let (ox, oy) = (a.left, a.top - ed.scroll_y);
    let dark = ed.dark;
    unsafe {
        rt.PushAxisAlignedClip(&a, D2D1_ANTIALIAS_MODE_ALIASED);
        let Ok(br) = rt.CreateSolidColorBrush(&text_color(), None) else { return };
        if semaforo::leopard() {
            // Leopard: o bloco amarelo das Notas do Mail, pautas a cada 24 (rolam com o texto) e a margem dupla avermelhada
            br.SetColor(&col(1.0, 0.976, 0.73, 1.0));
            rt.FillRectangle(&a, &br);
            br.SetColor(&col(0.55, 0.62, 0.80, 0.35));
            let mut y = a.top + 40.0 - e().scroll_y % 24.0;
            while y < a.bottom {
                rt.DrawLine(pt(a.left, y), pt(a.right, y), &br, 1.0, None);
                y += 24.0;
            }
            br.SetColor(&col(0.85, 0.35, 0.30, 0.45));
            rt.DrawLine(pt(a.left + 10.0, a.top), pt(a.left + 10.0, a.bottom), &br, 1.0, None);
            rt.DrawLine(pt(a.left + 13.0, a.top), pt(a.left + 13.0, a.bottom), &br, 1.0, None);
        }
        // data no alto, centralizada e cinza
        if let Some(tf) = cjk::format(dw(), &e().family, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 12.0, "pt-br") {
            let _ = comum::cjk::alinhar(&tf, DWRITE_TEXT_ALIGNMENT_CENTER);
            br.SetColor(&text2());
            rt.DrawText(&w(&crate::long_date(nn().modified)), &tf, &rf(ox, oy + 6.0, a.right, oy + 24.0), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        let (ss, se, sel) = (sel_start(), sel_end(), has_sel());
        let accent = crate::accent();
        let focused = e().focused;
        let round = round_stroke();
        for i in 0..count() {
            let l = e().pl[i as usize].clone();
            if l.hidden {
                continue;
            }
            let Some(tl) = l.tl.clone() else { continue };
            let py = oy + l.y;
            if py > a.bottom || py + l.h < a.top {
                continue;
            }
            let p = pp(i).clone();
            let px = ox + l.x;
            let in_sel = sel && i >= ss.p && i <= se.p && !(i == se.p && se.o == 0 && se.p > ss.p);
            if p.kind == K_FILE {
                draw_file(rt, &br, &p, &l, ox, oy, in_sel, accent);
                continue;
            }
            if p.kind == K_ROW && !is_row(i - 1) {
                draw_table_grid(rt, &br, i, ox, oy);
            }
            let range_rects = |from: i32, len: i32, c: Cor, pad: f32| {
                if len <= 0 {
                    return;
                }
                let mut cnt = 0u32;
                let _ = tl.HitTestTextRange(from as u32, len as u32, 0.0, 0.0, None, &mut cnt);
                let mut ms = vec![DWRITE_HIT_TEST_METRICS::default(); cnt as usize];
                let _ = tl.HitTestTextRange(from as u32, len as u32, 0.0, 0.0, Some(&mut ms), &mut cnt);
                br.SetColor(&c);
                for m in ms.iter().take(cnt as usize) {
                    rt.FillRoundedRectangle(&rr(rf(px + m.left - pad, py + m.top + 1.0, px + m.left + m.width + pad, py + m.top + m.height), 3.0, 3.0), &br);
                }
            };
            // realces
            let mut k = 0;
            while k < p.at.len() {
                let hc = hi_of(p.at[k]);
                let mut j = k;
                while j < p.at.len() && hi_of(p.at[j]) == hc {
                    j += 1;
                }
                if hc > 0 {
                    range_rects(k as i32, (j - k) as i32, hi_back(hc), 1.0);
                }
                k = j;
            }
            // resultados das contas: fundo amarelado discreto
            if let Some(m) = e().math.get(i as usize).filter(|m| !m.result.is_empty()) {
                range_rects(l.result_at, m.result.encode_utf16().count() as i32, col(accent.r, accent.g, accent.b, if dark { 0.16 } else { 0.13 }), 1.0);
            }
            // busca
            let q: Vec<u16> = e().query.encode_utf16().collect();
            if !q.is_empty() && q.len() <= p.text.len() {
                let low: Vec<u16> = String::from_utf16_lossy(&p.text).to_lowercase().encode_utf16().collect();
                let mut f = 0;
                while f + q.len() <= low.len() {
                    if low[f..f + q.len()] == q[..] {
                        range_rects(f as i32, q.len() as i32, col(1.0, 0.85, 0.1, if dark { 0.55 } else { 0.6 }), 0.5);
                        f += q.len();
                    } else {
                        f += 1;
                    }
                }
            }
            // seleção
            if sel && i >= ss.p && i <= se.p {
                let from = if i == ss.p { ss.o } else { 0 };
                let to = if i == se.p { se.o } else { p.text.len() as i32 };
                let sc = if focused { col(accent.r, accent.g, accent.b, if dark { 0.4 } else { 0.38 }) } else if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.10) };
                range_rects(from, to - from, sc, 0.0);
                if i < se.p {
                    // a quebra de linha também está selecionada
                    let c = caret_rect_at(pos(i, p.text.len() as i32));
                    br.SetColor(&sc);
                    rt.FillRectangle(&rf(ox + c.left, oy + c.top + 1.0, ox + c.left + 6.0, oy + c.bottom), &br);
                }
            }
            // marcador da lista
            let (_, _, m0) = hit_pos(&tl, 0);
            let cy = py + m0.top + m0.height / 2.0;
            let mx = ox + l.base;
            if p.list == L_CHECK {
                let c = pt(mx + 9.0, cy);
                if p.checked {
                    br.SetColor(&accent);
                    rt.FillEllipse(&ell(c, 8.5, 8.5), &br);
                    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                    simbolo::draw(rt, "checkmark", rf(c.x - 4.6, c.y - 4.2, c.x + 4.6, c.y + 4.2), &br.cast().unwrap());
                } else {
                    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.38) } else { col(0.0, 0.0, 0.0, 0.30) });
                    rt.DrawEllipse(&ell(c, 8.0, 8.0), &br, 1.1, None);
                }
            } else if p.list != L_NONE && p.kind == K_TEXT {
                let mk = match p.list {
                    L_BULLET => "•".to_string(),
                    L_DASH => "–".to_string(),
                    _ => format!("{}.", l.number),
                };
                if let Ok(ml) = dw().CreateTextLayout(&w(&mk), &e().fmt[p.style as usize], 40.0, 100.0) {
                    let sm = &SM[p.style as usize];
                    let _ = ml.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, sm.line, sm.line * 0.8);
                    let mut tm = DWRITE_TEXT_METRICS::default();
                    let _ = ml.GetMetrics(&mut tm);
                    let x = if p.list == L_NUMBER { mx + 19.0 - tm.width } else { mx + 4.0 };
                    br.SetColor(&text_color());
                    rt.DrawTextLayout(pt(x, py), &ml, &br, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
            }
            // seta das seções recolhíveis (títulos): aparece com o mouse em cima ou quando recolhida
            if level(&p) < 99 && (p.collapsed || e().hover_chevron == i) {
                br.SetColor(&text2());
                let (cx, s) = (ox + 11.0, 4.2);
                if let Ok(g) = d2d().CreatePathGeometry() {
                    if let Ok(k) = g.Open() {
                        if p.collapsed {
                            k.BeginFigure(pt(cx - s / 2.0, cy - s), D2D1_FIGURE_BEGIN_HOLLOW);
                            k.AddLine(pt(cx + s / 2.0, cy));
                            k.AddLine(pt(cx - s / 2.0, cy + s));
                        } else {
                            k.BeginFigure(pt(cx - s, cy - s / 2.0), D2D1_FIGURE_BEGIN_HOLLOW);
                            k.AddLine(pt(cx, cy + s / 2.0));
                            k.AddLine(pt(cx + s, cy - s / 2.0));
                        }
                        k.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = k.Close();
                        rt.DrawGeometry(&g, &br, 1.6, round.as_ref());
                    }
                }
            }
            br.SetColor(&text_color());
            rt.DrawTextLayout(pt(px, py), &tl, &br, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
        // cursor amarelo
        let c_ = e().caret;
        if focused && e().blink_on && !sel && (c_.p as usize) < e().pl.len() && !e().pl[c_.p as usize].hidden {
            let c = caret_rect_at(c_);
            br.SetColor(&accent);
            rt.FillRectangle(&rf(ox + c.left - 0.5, oy + c.top, ox + c.left + 1.5, oy + c.bottom), &br);
        }
        rt.PopAxisAlignedClip();
    }
}
pub fn caret_screen_rect() -> RectF {
    let c = caret_rect_at(e().caret);
    let ed = e();
    rf(ed.area.left + c.left, ed.area.top - ed.scroll_y + c.top, ed.area.left + c.right, ed.area.top - ed.scroll_y + c.bottom)
}
pub fn on_wheel(dy: f32) {
    e().scroll_y = (e().scroll_y - dy).max(0.0);
}
fn chevron_at(p: Ponto) -> i32 {
    let ed = e();
    if !has_note() || ed.pl.len() as i32 != count() || p.x < ed.area.left || p.x > ed.area.left + MARGIN {
        return -1;
    }
    let y = p.y - ed.area.top + ed.scroll_y;
    (0..count()).find(|&i| {
        let l = &ed.pl[i as usize];
        !l.hidden && level(pp(i)) < 99 && y >= l.y && y < l.y + SM[pp(i).style as usize].line + 2.0
    })
    .unwrap_or(-1)
}
pub fn over_chevron_area(p: Ponto) -> bool {
    chevron_at(p) >= 0
}
pub fn on_mouse_move(p: Ponto, dragging: bool) {
    if !has_note() {
        return;
    }
    let ed = e();
    if !dragging {
        // a seta aparece com o mouse em qualquer lugar da linha do título
        let mut hc = -1;
        if ed.pl.len() as i32 == count() && p.x >= ed.area.left && p.x < ed.area.right {
            let y = p.y - ed.area.top + ed.scroll_y;
            hc = (0..count()).find(|&i| {
                let l = &ed.pl[i as usize];
                !l.hidden && level(pp(i)) < 99 && y >= l.y && y < l.y + l.h
            })
            .unwrap_or(-1);
        }
        if hc != ed.hover_chevron {
            ed.hover_chevron = hc;
            crate::request_paint();
        }
        return;
    }
    let q = hit_content(p.x - ed.area.left, p.y - ed.area.top + ed.scroll_y);
    match ed.click_mode {
        2 => {
            let t = &pp(q.p).text;
            if less(q, ed.click_a) {
                ed.caret = pos(q.p, prev_word(t, (q.o + 1).min(t.len() as i32)));
                ed.anchor = ed.click_b;
            } else {
                ed.caret = pos(q.p, next_word(t, q.o));
                ed.anchor = ed.click_a;
            }
        }
        3 => {
            if q.p < ed.click_a.p {
                ed.caret = pos(q.p, 0);
                ed.anchor = ed.click_b;
            } else {
                ed.caret = pos(q.p, pp(q.p).text.len() as i32);
                ed.anchor = ed.click_a;
            }
        }
        _ => ed.caret = q,
    }
    if p.y < ed.area.top {
        ed.scroll_y = (ed.scroll_y - 12.0).max(0.0);
    }
    if p.y > ed.area.bottom {
        ed.scroll_y += 12.0;
    }
    ed.desired_x = -1.0;
    crate::request_paint();
}
pub fn on_mouse_down(p: Ponto, shift: bool, clicks: i32) {
    if !has_note() {
        return;
    }
    e().focused = true;
    e().blink_on = true;
    let ch = chevron_at(p);
    if ch >= 0 && clicks == 1 {
        checkpoint(3);
        pp(ch).collapsed = !pp(ch).collapsed;
        if pp(ch).collapsed && e().caret.p > ch {
            e().caret = pos(ch, pp(ch).text.len() as i32);
            e().anchor = e().caret;
        }
        nn().dirty = true;
        e().dirty_layout = true;
        crate::note_edited(e().n);
        return;
    }
    let ed = e();
    let (cx, cy) = (p.x - ed.area.left, p.y - ed.area.top + ed.scroll_y);
    // bolinha da lista de verificação
    if ed.pl.len() as i32 == count() {
        for i in 0..count() {
            let l = &ed.pl[i as usize];
            let Some(tl) = &l.tl else { continue };
            if l.hidden || pp(i).list != L_CHECK {
                continue;
            }
            let (_, _, m0) = hit_pos(tl, 0);
            let (ccx, ccy) = (l.base + 9.0, l.y + m0.top + m0.height / 2.0);
            if (cx - ccx).abs() <= 11.0 && (cy - ccy).abs() <= 11.0 {
                checkpoint(3);
                pp(i).checked = !pp(i).checked;
                changed();
                e().want_reveal = false;
                return;
            }
        }
    }
    let q = hit_content(cx, cy);
    let ed = e();
    ed.typing_set = false;
    ed.desired_x = -1.0;
    if pp(q.p).kind == K_FILE {
        // anexo: clique põe o cursor nele; clique duplo abre no programa padrão
        ed.caret = q;
        if !shift {
            ed.anchor = q;
        }
        ed.click_mode = 1;
        if clicks == 2 {
            shell_open(&pp(q.p).src.clone(), None);
        }
        crate::request_paint();
        return;
    }
    let t = &pp(q.p).text;
    let n = t.len() as i32;
    if clicks == 2 {
        let (mut a, mut b) = (q.o, q.o);
        if a < n && is_word(t[a as usize]) {
            while a > 0 && is_word(t[a as usize - 1]) {
                a -= 1;
            }
            while b < n && is_word(t[b as usize]) {
                b += 1;
            }
        } else if b < n {
            b += 1;
        }
        (ed.anchor, ed.caret) = (pos(q.p, a), pos(q.p, b));
        (ed.click_a, ed.click_b, ed.click_mode) = (ed.anchor, ed.caret, 2);
    } else if clicks >= 3 {
        (ed.anchor, ed.caret) = (pos(q.p, 0), pos(q.p, n));
        (ed.click_a, ed.click_b, ed.click_mode) = (ed.anchor, ed.caret, 3);
    } else {
        ed.caret = q;
        if !shift {
            ed.anchor = q;
        }
        ed.click_mode = 1;
    }
    crate::request_paint();
}
pub fn select_all() {
    if !has_note() {
        return;
    }
    e().anchor = pos(0, 0);
    e().caret = pos(count() - 1, pp(count() - 1).text.len() as i32);
}
fn clip_put(fmt_id: u32, s: &str) {
    let v: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, v.len() * 2) else { return };
        std::ptr::copy_nonoverlapping(v.as_ptr(), GlobalLock(g) as *mut u16, v.len());
        let _ = GlobalUnlock(g);
        if SetClipboardData(fmt_id, HANDLE(g.0)).is_err() {
            let _ = GlobalFree(g);
        }
    }
}
fn clip_get(fmt_id: u32) -> Option<String> {
    unsafe {
        let h = GetClipboardData(fmt_id).ok()?;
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
    }
}
pub fn copy(cut: bool) {
    if !has_note() || !has_sel() {
        return;
    }
    let v = selection_paras();
    let plain = v.iter().map(|p| String::from_utf16_lossy(&p.text)).collect::<Vec<_>>().join("\r\n");
    let rich = serialize(&v);
    unsafe {
        if OpenClipboard(None).is_ok() {
            let _ = EmptyClipboard();
            clip_put(13 /* CF_UNICODETEXT */, &plain);
            clip_put(clip_format(), &rich);
            let _ = CloseClipboard();
        }
    }
    if cut {
        checkpoint(3);
        delete_sel();
        changed();
    }
}
/// issue #369: colar uma imagem (captura de tela, "Copiar imagem" do navegador) ou arquivos copiados no Finder ou no
/// Explorador vira anexo, como no Mac. Antes só o texto colava e a imagem não fazia nada. Com o clipboard aberto.
unsafe fn clip_anexos() -> Vec<String> {
    use comum::windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    let mut out = Vec::new();
    if let Ok(h) = GetClipboardData(15 /* CF_HDROP */) {
        let d = HDROP(h.0);
        for i in 0..DragQueryFileW(d, u32::MAX, None) {
            let len = DragQueryFileW(d, i, None) as usize;
            let mut b = vec![0u16; len + 1];
            DragQueryFileW(d, i, Some(&mut b));
            let p = String::from_utf16_lossy(&b[..len]);
            if std::path::Path::new(&p).is_file() {
                let dst = add_attachment(&p);
                if !dst.is_empty() {
                    out.push(dst);
                }
            }
        }
        return out;
    }
    // com texto junto (página da web copiada), o texto vence, como antes
    if IsClipboardFormatAvailable(13).is_ok() {
        return out;
    }
    if let Ok(h) = GetClipboardData(2 /* CF_BITMAP */) {
        let Ok(wic) = CoCreateInstance::<_, IWICImagingFactory>(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) else { return out };
        if let Ok(bmp) = wic.CreateBitmapFromHBITMAP(comum::windows::Win32::Graphics::Gdi::HBITMAP(h.0), None, WICBitmapIgnoreAlpha) {
            let dst = format!("{}\\{:x}-{}.png", attach_dir(), now(), tr("Imagem"));
            if comum::app2d::salvar_png(&bmp, &dst).is_ok() {
                out.push(dst);
            }
        }
    }
    out
}
pub fn paste() {
    if !has_note() || unsafe { OpenClipboard(None) }.is_err() {
        return;
    }
    let mut v = Vec::new();
    let mut anexos = Vec::new();
    if let Some(r) = clip_get(clip_format()) {
        v = deserialize(&r);
    } else {
        anexos = unsafe { clip_anexos() };
        if anexos.is_empty() {
            if let Some(s) = clip_get(13) {
                let at = attr_at_caret() & !0x70; // texto colado sem realce
                for line in s.split('\n') {
                    let line = line.strip_suffix('\r').unwrap_or(line);
                    let t: WStr = line.encode_utf16().collect();
                    v.push(Para { at: vec![at; t.len()], text: t, ..Para::body() });
                }
                if v.len() == 1 {
                    v[0].style = pp(e().caret.p).style;
                }
            }
        }
    }
    unsafe {
        let _ = CloseClipboard();
    }
    for a in &anexos {
        insert_attachment(a);
    }
    if v.is_empty() {
        return;
    }
    checkpoint(3);
    insert_paras(v);
    e().typing_set = false;
    changed();
}
fn undo_redo(undo: bool) {
    if !has_note() {
        return;
    }
    let (c, a) = (e().caret, e().anchor);
    let n = nn();
    let Some(s) = (if undo { n.undo.pop() } else { n.redo.pop() }) else { return };
    let cur = Snap { paras: std::mem::take(&mut n.paras), cp: c.p, co: c.o, ap: a.p, ao: a.o };
    if undo {
        n.redo.push(cur);
    } else {
        n.undo.push(cur);
    }
    n.paras = s.paras;
    e().caret = pos(s.cp, s.co);
    e().anchor = pos(s.ap, s.ao);
    n.last_edit_kind = 0;
    clamp_pos();
    changed();
}
pub fn undo() {
    undo_redo(true);
}
pub fn redo() {
    undo_redo(false);
}
pub fn in_table() -> bool {
    has_note() && is_row(e().caret.p)
}
fn empty_row(cols: i32) -> Para {
    let t: WStr = vec![TAB; (cols.max(1) - 1) as usize];
    Para { at: vec![0; t.len()], text: t, kind: K_ROW, ..Para::body() }
}
pub fn insert_table(rows: i32, cols: i32) {
    if !has_note() {
        return;
    }
    checkpoint(3);
    delete_sel();
    let row = empty_row(cols);
    let c = e().caret;
    let mut i = c.p;
    let first;
    if pp(i).kind == K_TEXT && pp(i).text.is_empty() {
        *pp(i) = row.clone();
        first = i;
    } else {
        if pp(i).kind == K_TEXT && c.o > 0 && c.o < pp(i).text.len() as i32 {
            split_para();
            i = e().caret.p - 1;
        } else if pp(i).kind == K_TEXT && c.o == 0 && !pp(i).text.is_empty() {
            i -= 1; // no começo do parágrafo: a tabela vem antes
        }
        nn().paras.insert((i + 1) as usize, row.clone());
        first = i + 1;
    }
    for k in 1..rows {
        nn().paras.insert((first + k) as usize, row.clone());
    }
    let last = first + rows - 1;
    if last + 1 >= count() || pp(last + 1).kind != K_TEXT {
        nn().paras.insert((last + 1) as usize, Para::body());
    }
    e().caret = pos(first, 0);
    e().anchor = e().caret;
    e().typing_set = false;
    changed();
}
fn cell_start(t: &[u16], c: i32) -> usize {
    let mut k = 0;
    for _ in 0..c {
        match t[k..].iter().position(|&x| x == TAB) {
            Some(x) => k += x + 1,
            None => return t.len(),
        }
    }
    k
}
fn cell_end(t: &[u16], c: i32) -> usize {
    let k = cell_start(t, c);
    if k >= t.len() {
        return t.len();
    }
    t[k..].iter().position(|&x| x == TAB).map(|x| x + k).unwrap_or(t.len())
}
/// linha/coluna a mais ou a menos e "Converter em Texto" (com o cursor numa tabela)
pub fn table(op: i32) {
    if !has_note() || !is_row(e().caret.p) {
        return;
    }
    checkpoint(3);
    e().anchor = e().caret;
    let c = e().caret;
    let (mut a, mut b) = (c.p, c.p);
    while is_row(a - 1) {
        a -= 1;
    }
    while is_row(b + 1) {
        b += 1;
    }
    let col_ = tabs(&pp(c.p).text[..c.o as usize]);
    let cols = table_cols(c.p);
    match op {
        T_ADD_ROW => {
            nn().paras.insert(c.p as usize + 1, empty_row(cols));
            e().caret = pos(c.p + 1, 0);
        }
        T_ADD_COL => {
            for i in a..=b {
                let p = pp(i);
                while tabs(&p.text) < cols - 1 {
                    p.text.push(TAB); // linhas curtas completam
                    p.at.push(0);
                }
                let en = cell_end(&p.text, col_);
                p.text.insert(en, TAB);
                p.at.insert(en, 0);
            }
            e().caret = pos(c.p, cell_end(&pp(c.p).text, col_) as i32 + 1);
        }
        T_DEL_ROW => {
            if a == b {
                let p = pp(a);
                p.kind = K_TEXT;
                p.text.clear();
                p.at.clear();
                e().caret = pos(a, 0);
            } else {
                nn().paras.remove(c.p as usize);
                e().caret = pos(c.p.min(b - 1), 0);
            }
        }
        T_DEL_COL => {
            if cols > 1 {
                for i in a..=b {
                    let p = pp(i);
                    let (mut s, mut en) = (cell_start(&p.text, col_), cell_end(&p.text, col_));
                    if s > p.text.len() {
                        continue;
                    }
                    // leva junto um TAB: o do fim (ou o de antes, na última coluna)
                    if en < p.text.len() {
                        en += 1;
                    } else if s > 0 {
                        s -= 1;
                    }
                    p.text.drain(s..en);
                    p.at.drain(s..en);
                }
                e().caret = pos(c.p, 0);
            }
        }
        _ => {
            for i in a..=b {
                pp(i).kind = K_TEXT;
            }
        }
    }
    e().anchor = e().caret;
    clamp_pos();
    changed();
}
pub fn insert_attachment(path: &str) {
    if !has_note() || path.is_empty() {
        return;
    }
    checkpoint(3);
    delete_sel();
    let f = Para { kind: K_FILE, src: path.into(), ..Para::body() };
    let c = e().caret;
    let mut i = c.p;
    let at;
    if pp(i).kind == K_TEXT && pp(i).text.is_empty() && pp(i).list == L_NONE {
        *pp(i) = f;
        at = i;
    } else {
        if pp(i).kind == K_TEXT && c.o > 0 && c.o < pp(i).text.len() as i32 {
            split_para();
            i = e().caret.p - 1;
        } else if pp(i).kind == K_TEXT && c.o == 0 && !pp(i).text.is_empty() {
            i -= 1;
        }
        nn().paras.insert((i + 1) as usize, f);
        at = i + 1;
    }
    if at + 1 >= count() || pp(at + 1).kind != K_TEXT {
        nn().paras.insert((at + 1) as usize, Para::body());
    }
    e().caret = pos(at + 1, 0);
    e().anchor = e().caret;
    e().typing_set = false;
    changed();
}
fn ch(c: u16) -> char {
    char::from_u32(c as u32).unwrap_or('\0')
}
fn upper(c: u16) -> u16 {
    let s: Vec<u16> = ch(c).to_uppercase().collect::<String>().encode_utf16().collect();
    if s.len() == 1 {
        s[0]
    } else {
        c
    }
}
fn lower(c: u16) -> u16 {
    let s: Vec<u16> = ch(c).to_lowercase().collect::<String>().encode_utf16().collect();
    if s.len() == 1 {
        s[0]
    } else {
        c
    }
}
/// Revisar (sem IA): espaços repetidos, espaço antes de pontuação, espaço depois de , ; ! ? (e de . antes de maiúscula),
/// maiúscula no começo do parágrafo e depois de . ! ?, "i" sozinho vira "I" em inglês. Os atributos andam junto.
fn proof(p: &mut Para) -> bool {
    let s = p.text.clone();
    let (mut t, mut at): (WStr, Vec<u8>) = (Vec::new(), Vec::new());
    let row = p.kind == K_ROW;
    let punct = |c: char| matches!(c, ',' | '.' | ';' | ':' | '!' | '?' | ')');
    let mut cap_next = !row;
    let sp = b' ' as u16;
    for i in 0..s.len() {
        let mut c = s[i];
        let a = p.at.get(i).copied().unwrap_or(0);
        let nx = s.get(i + 1).copied().map(ch).unwrap_or('\0');
        if c == sp {
            let last = t.last().copied();
            if last.is_none() || last == Some(sp) || last == Some(TAB) || nx == '\0' || nx == '\t' || (punct(nx) && nx != ')') {
                continue;
            }
            t.push(c);
            at.push(a);
            continue;
        }
        if c == TAB {
            while t.last() == Some(&sp) {
                t.pop();
                at.pop();
            }
            t.push(c);
            at.push(a);
            continue;
        }
        let cc = ch(c);
        if cc.is_alphabetic() {
            if cap_next {
                c = upper(c);
            }
            cap_next = false;
            if idioma::en() && c == b'i' as u16 && (t.is_empty() || t.last() == Some(&sp)) && matches!(nx, '\0' | ' ' | '\'' | '\u{2019}') | punct(nx) {
                c = b'I' as u16;
            }
        } else if cc.is_ascii_digit() {
            cap_next = false;
        }
        t.push(c);
        at.push(a);
        let cc = ch(c);
        if matches!(cc, '.' | '!' | '?') {
            let sentence = cc != '.' || nx == ' ' || nx == '\0';
            if !row && sentence {
                cap_next = true;
            }
        }
        if matches!(cc, ',' | ';' | '!' | '?') && nx.is_alphabetic() {
            t.push(sp);
            at.push(a);
        } else if cc == '.' && nx.is_uppercase() && !(i > 0 && ch(s[i - 1]).is_uppercase()) {
            t.push(sp);
            at.push(a);
            if !row {
                cap_next = true;
            }
        }
    }
    while t.last() == Some(&sp) {
        t.pop();
        at.pop();
    }
    if t == s {
        return false;
    }
    p.text = t;
    p.at = at;
    true
}
pub fn transform(kind: i32) -> bool {
    if !has_note() {
        return false;
    }
    checkpoint(3);
    let undo_n = nn().undo.len();
    let sel = has_sel();
    let (ss, se) = (sel_start(), sel_end());
    let (a, b) = if kind == W_LIST || kind == W_TABLE || sel { sel_paras() } else { (0, count() - 1) };
    let mut ch_ = false;
    for i in a..=b {
        let p = pp(i);
        if p.kind == K_FILE {
            continue;
        }
        let (mut from, mut to) = (0, p.text.len() as i32);
        if sel && matches!(kind, W_UPPER | W_LOWER | W_TITLE) {
            if i == ss.p {
                from = ss.o;
            }
            if i == se.p {
                to = se.o;
            }
        }
        match kind {
            W_UPPER | W_LOWER | W_TITLE => {
                let mut start = true;
                for k in from..to {
                    let c = p.text[k as usize];
                    let n = match kind {
                        W_UPPER => upper(c),
                        W_LOWER => lower(c),
                        _ => {
                            if start {
                                upper(c)
                            } else {
                                lower(c)
                            }
                        }
                    };
                    start = !ch(c).is_alphanumeric() && ch(c) != '\'' && ch(c) != '\u{2019}';
                    if n != c {
                        p.text[k as usize] = n;
                        ch_ = true;
                    }
                }
            }
            W_LIST => {
                if p.kind == K_TEXT && !p.text.is_empty() && p.list != L_BULLET {
                    p.list = L_BULLET;
                    if p.style <= S_SUBHEADING {
                        p.style = S_BODY;
                    }
                    ch_ = true;
                }
            }
            W_TABLE => {
                if p.kind != K_TEXT || p.text.is_empty() {
                    continue;
                }
                // separador: TAB, senão ";", "|" ou ","; os espaços em volta somem
                let sep = [TAB, b';' as u16, b'|' as u16, b',' as u16].into_iter().find(|c| p.text.contains(c)).unwrap_or(0);
                let (mut t, mut at) = (Vec::new(), Vec::new());
                for k in 0..p.text.len() {
                    let c = if p.text[k] == sep { TAB } else { p.text[k] };
                    if c == b' ' as u16 && (t.is_empty() || t.last() == Some(&TAB) || p.text.get(k + 1) == Some(&sep)) {
                        continue;
                    }
                    t.push(c);
                    at.push(p.at.get(k).copied().unwrap_or(0));
                }
                (p.text, p.at, p.kind, p.list, p.style, p.collapsed) = (t, at, K_ROW, L_NONE, S_BODY, false);
                ch_ = true;
            }
            _ => {
                if proof(p) {
                    ch_ = true;
                }
            }
        }
    }
    if !ch_ {
        if nn().undo.len() == undo_n {
            nn().undo.pop();
        }
        return false;
    }
    if kind == W_TABLE && (b + 1 >= count() || pp(b + 1).kind != K_TEXT) {
        nn().paras.insert((b + 1) as usize, Para::body());
    }
    clamp_pos();
    changed();
    true
}

// ---- Ferramentas de Escrita com IA: Markdown simples nos dois sentidos
pub struct AiRange {
    pub n: *mut Note,
    pub a: i32,
    pub b: i32,
    pub antes: String,
    pub all: bool,
}
fn para_md(p: &Para, numero: i32) -> String {
    let t = String::from_utf16_lossy(&p.text);
    match p.kind {
        K_FILE => return String::new(),
        K_ROW => return format!("| {} |", t.replace('\t', " | ")),
        _ => {}
    }
    let mut pre = " ".repeat(p.indent as usize * 2);
    pre += match p.style {
        S_TITLE => "# ",
        S_HEADING => "## ",
        S_SUBHEADING => "### ",
        _ => "",
    };
    match p.list {
        L_BULLET | L_DASH => pre += "- ",
        L_NUMBER => pre += &format!("{numero}. "),
        L_CHECK => pre += if p.checked { "- [x] " } else { "- [ ] " },
        _ => {}
    }
    pre + &t
}
fn md_of(a: i32, b: i32) -> String {
    let mut num = 0;
    let mut s = String::new();
    for i in a..=b {
        let p = pp(i);
        num = if p.list == L_NUMBER { num + 1 } else { 0 };
        if p.kind != K_FILE {
            s += &para_md(p, num);
            s.push('\n');
        }
    }
    s.trim_end_matches('\n').to_string()
}
pub fn ai_take() -> AiRange {
    let mut r = AiRange { n: e().n, a: 0, b: -1, antes: String::new(), all: false };
    if !has_note() {
        return r;
    }
    r.all = !has_sel();
    (r.a, r.b) = if r.all { (0, count() - 1) } else { sel_paras() };
    r.antes = md_of(r.a, r.b);
    r
}
/// **negrito**, __x__ e `código` viram texto puro
fn sem_marcas(t: &str) -> String {
    t.replace("**", "").replace("__", "").replace('`', "")
}
/// false: a nota mudou enquanto a IA escrevia (o texto novo iria para o lugar errado)
pub fn ai_replace(r: &AiRange, md: &str) -> bool {
    if !has_note() || e().n != r.n || r.b >= count() || md_of(r.a, r.b) != r.antes {
        return false;
    }
    let mut s = md.to_string();
    // o modelo às vezes embrulha tudo num bloco ```
    if s.starts_with("```") {
        s = s.split_once('\n').map(|x| x.1.to_string()).unwrap_or_default();
    }
    if s.ends_with("```") {
        s.truncate(s.len() - 3);
    }
    let mut novos: Vec<Para> = Vec::new();
    let mut branco = false;
    for l in s.split('\n') {
        let l = l.strip_suffix('\r').unwrap_or(l);
        let ind = l.len() - l.trim_start_matches([' ', '\t']).len();
        let mut t = l[ind..].to_string();
        if t.is_empty() {
            branco = true;
            continue;
        }
        let mut p = Para { indent: (ind / 2).min(4) as u8, ..Para::body() };
        if t.starts_with('|') {
            // tabela; a linha de traços (|---|) some
            if t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                continue;
            }
            let c = t[1..].strip_suffix('|').unwrap_or(&t[1..]);
            let o = c.split('|').map(|x| x.trim()).collect::<Vec<_>>().join("\t");
            p.kind = K_ROW;
            p.text = sem_marcas(&o).encode_utf16().collect();
            p.indent = 0;
        } else {
            for (pre, st) in [("### ", S_SUBHEADING), ("## ", S_HEADING), ("# ", S_TITLE)] {
                if let Some(x) = t.strip_prefix(pre) {
                    p.style = st;
                    t = x.to_string();
                    break;
                }
            }
            if let Some(x) = t.strip_prefix("- [ ] ").or_else(|| t.strip_prefix("* [ ] ")) {
                p.list = L_CHECK;
                t = x.to_string();
            } else if let Some(x) = t.strip_prefix("- [x] ").or_else(|| t.strip_prefix("- [X] ")) {
                p.list = L_CHECK;
                p.checked = true;
                t = x.to_string();
            } else if let Some(x) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("• ")) {
                p.list = L_BULLET;
                t = x.to_string();
            } else {
                let d = t.chars().take_while(|c| c.is_ascii_digit()).count();
                let rest: Vec<char> = t.chars().skip(d).take(2).collect();
                if d > 0 && d < 4 && rest.len() == 2 && (rest[0] == '.' || rest[0] == ')') && rest[1] == ' ' {
                    p.list = L_NUMBER;
                    t = t.chars().skip(d + 2).collect();
                }
            }
            p.text = sem_marcas(&t).encode_utf16().collect();
            if p.list != L_NONE {
                p.style = S_BODY;
            }
        }
        // um parágrafo em branco entre blocos de texto comum: fica um vazio na nota também
        if branco && novos.last().map(|q| q.list == L_NONE && q.kind == K_TEXT).unwrap_or(false) && p.list == L_NONE && p.kind == K_TEXT {
            novos.push(Para::body());
        }
        branco = false;
        p.at = vec![0; p.text.len()];
        novos.push(p);
    }
    if novos.is_empty() {
        return false;
    }
    // a nota inteira: o primeiro parágrafo continua título (o nome da nota na lista)
    if r.all && r.a == 0 && pp(0).style == S_TITLE && novos[0].kind == K_TEXT && novos[0].list == L_NONE {
        novos[0].style = S_TITLE;
    }
    // anexos dentro do trecho ficam (no fim do texto novo)
    for k in r.a..=r.b {
        if pp(k).kind == K_FILE {
            novos.push(pp(k).clone());
        }
    }
    checkpoint(3);
    let n_novos = novos.len() as i32;
    nn().paras.splice(r.a as usize..=r.b as usize, novos);
    if nn().paras.is_empty() {
        nn().paras.push(Para::body());
    }
    // a seleção cobre o texto novo (como no Mac: dá para ver o que mudou e desfazer com Ctrl+Z)
    let fim = (r.a + n_novos - 1).min(count() - 1);
    e().anchor = pos(r.a, 0);
    e().caret = pos(fim, pp(fim).text.len() as i32);
    clamp_pos();
    changed();
    true
}
pub fn current_style() -> i32 {
    if has_note() {
        pp(e().caret.p).style as i32
    } else {
        S_BODY as i32
    }
}
pub fn current_list() -> i32 {
    if has_note() {
        pp(e().caret.p).list as i32
    } else {
        0
    }
}
pub fn current_attrs() -> u8 {
    if !has_note() {
        return 0;
    }
    if has_sel() {
        let s = sel_start();
        return pp(s.p).at.get(s.o as usize).copied().unwrap_or(0);
    }
    attr_at_caret()
}
pub fn apply_style(style: i32) {
    if !has_note() {
        return;
    }
    checkpoint(3);
    let (a, b) = sel_paras();
    for i in a..=b {
        pp(i).style = style as u8;
        if style > S_SUBHEADING as i32 {
            pp(i).collapsed = false;
        }
    }
    changed();
}
fn for_sel_chars(mut f: impl FnMut(&mut u8)) {
    let (s, en) = (sel_start(), sel_end());
    for i in s.p..=en.p {
        let from = if i == s.p { s.o } else { 0 } as usize;
        let to = if i == en.p { en.o as usize } else { pp(i).text.len() };
        for k in from..to {
            f(&mut pp(i).at[k]);
        }
    }
}
pub fn toggle_attr(flag: u8) {
    if !has_note() {
        return;
    }
    if !has_sel() {
        e().typing = attr_at_caret() ^ flag;
        e().typing_set = true;
        return;
    }
    checkpoint(3);
    let mut all = true;
    for_sel_chars(|a| all &= *a & flag != 0);
    for_sel_chars(|a| *a = if all { *a & !flag } else { *a | flag });
    changed();
}
pub fn set_highlight(h: i32) {
    if !has_note() {
        return;
    }
    if !has_sel() {
        e().typing = with_hi(attr_at_caret(), h);
        e().typing_set = true;
        return;
    }
    checkpoint(3);
    for_sel_chars(|a| *a = with_hi(*a, h));
    changed();
}
pub fn toggle_list(kind: u8) {
    if !has_note() {
        return;
    }
    checkpoint(3);
    let (a, b) = sel_paras();
    let all = (a..=b).all(|i| pp(i).list == kind);
    for i in a..=b {
        let p = pp(i);
        if p.kind != K_TEXT {
            continue;
        }
        p.list = if all { L_NONE } else { kind };
        if !all && p.style != S_MONO && p.style <= S_SUBHEADING && p.text.is_empty() {
            p.style = S_BODY;
        }
        p.checked = false;
    }
    changed();
}
pub fn indent(d: i32) {
    if !has_note() {
        return;
    }
    checkpoint(3);
    let (a, b) = sel_paras();
    for i in a..=b {
        pp(i).indent = (pp(i).indent as i32 + d).clamp(0, 8) as u8;
    }
    changed();
}
pub fn toggle_checked() {
    if !has_note() {
        return;
    }
    checkpoint(3);
    let (a, b) = sel_paras();
    for i in a..=b {
        if pp(i).list == L_CHECK {
            pp(i).checked = !pp(i).checked;
        }
    }
    changed();
}
pub fn on_char(c: u16) {
    if !has_note() || !e().focused {
        return;
    }
    let enter = c == 13 || c == 10;
    let cp = e().caret.p;
    if enter && !has_sel() && (is_file(cp) || is_row(cp)) {
        checkpoint(3);
        let i = cp;
        if is_file(i) {
            nn().paras.insert(i as usize + 1, Para::body());
            e().caret = pos(i + 1, 0);
        } else {
            let vazia = pp(i).text.iter().all(|&x| x == TAB);
            if vazia && !is_row(i + 1) && is_row(i - 1) {
                // sai da tabela
                let r = pp(i);
                r.kind = K_TEXT;
                r.text.clear();
                r.at.clear();
                e().caret = pos(i, 0);
            } else {
                nn().paras.insert(i as usize + 1, empty_row(table_cols(i)));
                e().caret = pos(i + 1, 0);
            }
        }
        e().anchor = e().caret;
        e().typing_set = false;
        changed();
        return;
    }
    if enter {
        checkpoint(3);
        delete_sel();
        let c_ = e().caret;
        let p = pp(c_.p);
        if p.list != L_NONE && p.text.is_empty() {
            // Enter na linha vazia da lista: sai da lista (ou volta um nível)
            if p.indent > 0 {
                p.indent -= 1;
            } else {
                p.list = L_NONE;
            }
        } else if c_.o == 0 && !p.text.is_empty() {
            // no começo: abre uma linha em cima com a mesma formatação
            let np = Para { text: Vec::new(), at: Vec::new(), checked: false, collapsed: false, ..p.clone() };
            nn().paras.insert(c_.p as usize, np);
            e().caret = pos(c_.p + 1, 0);
            e().anchor = e().caret;
        } else {
            split_para();
        }
        e().typing_set = false;
        changed();
        return;
    }
    if c == 9 || c < 32 || c == 127 {
        return; // Tab: tratado em on_key
    }
    checkpoint(1);
    if !has_sel() && is_file(e().caret.p) {
        // digitou com o cursor no anexo: o texto vai num parágrafo novo depois dele
        checkpoint(3);
        nn().paras.insert(e().caret.p as usize + 1, Para::body());
        e().caret = pos(e().caret.p + 1, 0);
        e().anchor = e().caret;
    }
    let at = attr_at_caret();
    delete_sel();
    let c_ = e().caret;
    let p = pp(c_.p);
    // atalhos de digitação: "* " / "- " / "1. " / "[] " viram listas, como no Mac
    if c == b' ' as u16 && p.list == L_NONE && c_.o == p.text.len() as i32 && p.style != S_MONO && p.kind == K_TEXT {
        let t = String::from_utf16_lossy(&p.text);
        let kind = match t.as_str() {
            "*" | "•" => Some(L_BULLET),
            "-" | "–" => Some(L_DASH),
            "1." | "1)" => Some(L_NUMBER),
            "[]" | "[ ]" => Some(L_CHECK),
            _ => None,
        };
        if let Some(k) = kind {
            checkpoint(3);
            p.text.clear();
            p.at.clear();
            p.list = k;
            if p.style <= S_SUBHEADING {
                p.style = S_BODY;
            }
            e().caret.o = 0;
            e().anchor = e().caret;
            changed();
            return;
        }
    }
    insert_plain(&[c], at);
    e().typing = at; // continua com o mesmo atributo
    changed();
}
pub fn on_key(vk: u16) -> bool {
    if !has_note() || !e().focused {
        return false;
    }
    let kd = comum::app2d::key_down;
    let (ctrl, shift) = (kd(VK_CONTROL.0), kd(VK_SHIFT.0));
    e().blink_on = true;
    let mv = |q: Pos, keep_x: bool| {
        let ed = e();
        ed.caret = q;
        if !shift {
            ed.anchor = q;
        }
        if !keep_x {
            ed.desired_x = -1.0;
        }
        ed.typing_set = false;
        if (q.p as usize) < ed.pl.len() && ed.pl[q.p as usize].hidden {
            uncollapse_around(q.p);
        }
        e().want_reveal = true;
    };
    // atalhos de formatação (Ctrl no lugar do Cmd)
    if ctrl && shift {
        let r = match vk as u8 {
            b'T' => apply_style(S_TITLE as i32),
            b'H' => apply_style(S_HEADING as i32),
            b'J' => apply_style(S_SUBHEADING as i32),
            b'B' => apply_style(S_BODY as i32),
            b'M' => apply_style(S_MONO as i32),
            b'7' => toggle_list(L_BULLET),
            b'8' => toggle_list(L_DASH),
            b'9' => toggle_list(L_NUMBER),
            b'L' => toggle_list(L_CHECK),
            b'U' => toggle_checked(),
            b'X' => toggle_attr(A_STRIKE),
            b'Z' => redo(),
            _ => return on_key_rest(vk, ctrl, shift, &mv),
        };
        let _ = r;
        return true;
    }
    if ctrl && !shift {
        match vk {
            0x42 => toggle_attr(A_BOLD),
            0x49 => toggle_attr(A_ITALIC),
            0x55 => toggle_attr(A_UNDER),
            0x41 => select_all(),
            0x43 => copy(false),
            0x58 => copy(true),
            0x56 => paste(),
            0x5A => undo(),
            0x59 => redo(),
            _ if vk == VK_OEM_6.0 => indent(1),  // Ctrl+]
            _ if vk == VK_OEM_4.0 => indent(-1), // Ctrl+[
            _ => return on_key_rest(vk, ctrl, shift, &mv),
        }
        return true;
    }
    on_key_rest(vk, ctrl, shift, &mv)
}
fn on_key_rest(vk: u16, ctrl: bool, shift: bool, mv: &dyn Fn(Pos, bool)) -> bool {
    let c = e().caret;
    let jump = |q: Pos| {
        let ed = e();
        (ed.caret, ed.anchor, ed.desired_x, ed.typing_set, ed.want_reveal) = (q, q, -1.0, false, true);
    };
    let erase_file = |i: i32| {
        // apaga o anexo inteiro (fica pelo menos um parágrafo)
        checkpoint(3);
        if count() == 1 {
            *pp(0) = Para::body();
            e().caret = pos(0, 0);
        } else {
            nn().paras.remove(i as usize);
            let k = i.min(count() - 1);
            e().caret = pos(k, if k < i { pp(k).text.len() as i32 } else { 0 });
        }
        e().anchor = e().caret;
        changed();
    };
    let v = VIRTUAL_KEY(vk);
    let tlen = pp(c.p).text.len() as i32;
    if !has_sel() && !ctrl {
        // tabela: Tab/Shift+Tab de célula em célula (Tab na última célula abre uma linha nova)
        if v == VK_TAB && is_row(c.p) {
            let t = pp(c.p).text.clone();
            if !shift {
                if let Some(k) = t[c.o as usize..].iter().position(|&x| x == TAB) {
                    jump(pos(c.p, c.o + k as i32 + 1));
                } else if is_row(c.p + 1) {
                    jump(pos(c.p + 1, 0));
                } else {
                    checkpoint(3);
                    nn().paras.insert(c.p as usize + 1, empty_row(table_cols(c.p)));
                    jump(pos(c.p + 1, 0));
                    changed();
                }
            } else {
                let s0 = if c.o == 0 { 0 } else { t[..c.o as usize].iter().rposition(|&x| x == TAB).map(|x| x + 1).unwrap_or(0) };
                if s0 > 0 {
                    let k = if s0 >= 2 { t[..s0 - 1].iter().rposition(|&x| x == TAB) } else { None };
                    jump(pos(c.p, k.map(|k| k as i32 + 1).unwrap_or(0)));
                } else if is_row(c.p - 1) {
                    let u = &pp(c.p - 1).text;
                    jump(pos(c.p - 1, u.iter().rposition(|&x| x == TAB).map(|k| k as i32 + 1).unwrap_or(0)));
                }
            }
            return true;
        }
        if v == VK_BACK || v == VK_DELETE {
            if is_file(c.p) {
                erase_file(c.p);
                return true;
            }
            if is_row(c.p) {
                let t = pp(c.p).text.clone();
                if v == VK_BACK && c.o > 0 && t[c.o as usize - 1] == TAB {
                    jump(pos(c.p, c.o - 1)); // não junta células
                    return true;
                }
                if v == VK_DELETE && (c.o >= t.len() as i32 || t[c.o as usize] == TAB) {
                    return true;
                }
                if v == VK_BACK && c.o == 0 {
                    if t.iter().all(|&x| x == TAB) {
                        // linha vazia: some (a última vira texto)
                        checkpoint(3);
                        if is_row(c.p - 1) || is_row(c.p + 1) {
                            nn().paras.remove(c.p as usize);
                            let k = (c.p - 1).max(0);
                            e().caret = pos(k, pp(k).text.len() as i32);
                            e().anchor = e().caret;
                        } else {
                            let p = pp(c.p);
                            p.kind = K_TEXT;
                            p.text.clear();
                            p.at.clear();
                        }
                        changed();
                    }
                    return true;
                }
            }
            if v == VK_BACK && c.o == 0 && c.p > 0 {
                let k = prev_visible(c.p);
                if is_file(k) {
                    erase_file(k);
                    return true;
                }
                if is_row(k) {
                    jump(pos(k, pp(k).text.len() as i32));
                    return true;
                }
            }
            if v == VK_DELETE && c.o == tlen {
                let k = next_visible(c.p);
                if is_file(k) {
                    let keep = c.p;
                    erase_file(k);
                    e().caret = pos(keep, pp(keep).text.len() as i32);
                    e().anchor = e().caret;
                    return true;
                }
                if is_row(k) {
                    return true;
                }
            }
        }
    }
    let t = pp(c.p).text.clone();
    let fim_nota = || pos(count() - 1, pp(count() - 1).text.len() as i32);
    match v {
        VK_LEFT => {
            if !shift && has_sel() {
                mv(sel_start(), false);
            } else if c.o > 0 {
                mv(pos(c.p, if ctrl { prev_word(&t, c.o) } else { c.o - 1 }), false);
            } else {
                let k = prev_visible(c.p);
                if k >= 0 {
                    mv(pos(k, pp(k).text.len() as i32), false);
                }
            }
        }
        VK_RIGHT => {
            if !shift && has_sel() {
                mv(sel_end(), false);
            } else if c.o < tlen {
                mv(pos(c.p, if ctrl { next_word(&t, c.o) } else { c.o + 1 }), false);
            } else {
                let k = next_visible(c.p);
                if k >= 0 {
                    mv(pos(k, 0), false);
                }
            }
        }
        VK_UP | VK_DOWN => {
            if e().pl.len() as i32 != count() {
                return true;
            }
            let up = v == VK_UP;
            if ctrl {
                mv(if up { pos(0, 0) } else { fim_nota() }, false);
                return true;
            }
            let cr = caret_rect_at(c);
            if e().desired_x < 0.0 {
                e().desired_x = cr.left;
            }
            let y = if up { cr.top - 2.0 } else { cr.bottom + 2.0 };
            if up && c.p == 0 && cr.top <= e().pl[0].y + 1.0 {
                mv(pos(0, 0), true);
                return true;
            }
            if !up && y >= e().content_h - 40.0 {
                mv(fim_nota(), true);
                return true;
            }
            // pula o espaço entre parágrafos
            let dx = e().desired_x;
            let mut q = hit_content(dx, y);
            if q == c {
                q = hit_content(dx, if up { y - 6.0 } else { y + 6.0 });
            }
            mv(q, true);
        }
        VK_HOME | VK_END => {
            if ctrl {
                mv(if v == VK_HOME { pos(0, 0) } else { fim_nota() }, false);
                return true;
            }
            let Some(l) = e().pl.get(c.p as usize).cloned() else { return true };
            let Some(tl) = &l.tl else { return true };
            let cr = caret_rect_at(c);
            let (mut tr_, mut inside) = (FALSE, FALSE);
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            unsafe {
                let _ = tl.HitTestPoint(if v == VK_HOME { -1000.0 } else { 100000.0 }, (cr.top + cr.bottom) / 2.0 - l.y, &mut tr_, &mut inside, &mut m);
            }
            let mut o = ((m.textPosition + if tr_.as_bool() { m.length } else { 0 }) as i32).min(tlen);
            if v == VK_END && o > 0 && o < tlen && t[o as usize - 1] == b' ' as u16 {
                o -= 1; // fim da linha quebrada
            }
            mv(pos(c.p, o), false);
        }
        VK_PRIOR | VK_NEXT => {
            let h = e().area.bottom - e().area.top;
            let cr = caret_rect_at(c);
            let d = if v == VK_PRIOR { -h } else { h };
            e().scroll_y += d;
            mv(hit_content(cr.left, (cr.top + cr.bottom) / 2.0 + d), false);
        }
        VK_BACK => {
            if has_sel() {
                checkpoint(2);
                delete_sel();
                changed();
                return true;
            }
            if c.o == 0 {
                checkpoint(3);
                let p = pp(c.p);
                if p.list != L_NONE {
                    p.list = L_NONE;
                } else if p.indent > 0 {
                    p.indent -= 1;
                } else if c.p > 0 {
                    let mut k = prev_visible(c.p);
                    if k < 0 {
                        k = c.p - 1;
                    }
                    if pp(k).text.is_empty() && !pp(c.p).text.is_empty() {
                        // linha vazia em cima: some ela, este fica como está
                        nn().paras.remove(k as usize);
                        e().caret = pos(k, 0);
                        e().anchor = e().caret;
                    } else {
                        for z in k..c.p {
                            pp(z).collapsed = false;
                        }
                        delete_range(pos(k, pp(k).text.len() as i32), pos(c.p, 0));
                    }
                } else if p.style != S_BODY && p.text.is_empty() && count() > 1 {
                    p.style = S_BODY;
                }
                changed();
                return true;
            }
            checkpoint(2);
            delete_range(pos(c.p, if ctrl { prev_word(&t, c.o) } else { c.o - 1 }), c);
            changed();
        }
        VK_DELETE => {
            checkpoint(2);
            if has_sel() {
                delete_sel();
            } else if c.o < tlen {
                delete_range(c, pos(c.p, if ctrl { next_word(&t, c.o) } else { c.o + 1 }));
            } else if c.p + 1 < count() {
                pp(c.p).collapsed = false;
                delete_range(c, pos(c.p + 1, 0));
            }
            changed();
        }
        VK_TAB => {
            let (a, b) = sel_paras();
            if pp(c.p).list != L_NONE || a != b {
                indent(if shift { -1 } else { 1 });
                return true;
            }
            if !shift {
                checkpoint(1);
                let at = attr_at_caret();
                delete_sel();
                insert_plain(&[TAB], at);
                changed();
            }
        }
        VK_ESCAPE => {
            if has_sel() {
                e().anchor = e().caret;
                return true;
            }
            return false;
        }
        _ => return false,
    }
    true
}
