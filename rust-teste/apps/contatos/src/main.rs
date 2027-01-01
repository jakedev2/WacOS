//! Contatos (src\contatos\main.cpp): lista alfabética com busca à esquerda e o cartão à direita.
//! Dados em %APPDATA%\Shell\contatos.txt (o mesmo arquivo do C++).
#![windows_subsystem = "windows"]

use comum::app2d::{self, *};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::{ScreenToClient, HDC};
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const SB: f32 = 260.0;
const SEARCH: f32 = 46.0;
const ROW: f32 = 30.0;
const WM_FIELDLOST: u32 = WM_APP + 77;
const F_NAME: usize = 0;
const F_COMPANY: usize = 1;
const F_PHONE: usize = 2;
const F_EMAIL: usize = 3;
const F_ADDRESS: usize = 4;
const F_BIRTHDAY: usize = 5;
const F_NOTES: usize = 6;
const F_COUNT: usize = 7;
const FIELD_LABELS: [&str; F_COUNT] = ["nome", "empresa", "celular", "e-mail", "endereço", "aniversário", "notas"];
const G_SB: f32 = 424.0;
const G_ROW: f32 = 51.0;
const G_LIST: f32 = 100.0;
const G_CARD_W: f32 = 339.0;

#[derive(Clone, Default)]
struct Contact {
    id: i32,
    f: [String; F_COUNT],
}

#[derive(Clone, Copy)]
struct Hit {
    kind: i32,
    arg: i32,
    r: RectF,
}

#[derive(Default)]
struct Tf {
    center: Option<IDWriteTextFormat>,
    name: Option<IDWriteTextFormat>,
    row: Option<IDWriteTextFormat>,
    letter: Option<IDWriteTextFormat>,
    label: Option<IDWriteTextFormat>,
    value: Option<IDWriteTextFormat>,
    init: Option<IDWriteTextFormat>,
    icon: Option<IDWriteTextFormat>,
    small: Option<IDWriteTextFormat>,
    init_big: Option<IDWriteTextFormat>,
    name_g: Option<IDWriteTextFormat>,
    small_l: Option<IDWriteTextFormat>,
    wrap: Option<IDWriteTextFormat>,
    row_b: Option<IDWriteTextFormat>,
    sub: Option<IDWriteTextFormat>,
    init_small: Option<IDWriteTextFormat>,
    search: Option<IDWriteTextFormat>,
}

#[derive(Default)]
struct App {
    c: Vec<Contact>,
    next_id: i32,
    sel: i32,
    query: String,
    file: std::path::PathBuf,
    scroll: f32,
    dscroll: f32,
    detail_h: f32,
    sb_hidden: bool,
    edit_bg: COLORREF,
    hits: Vec<Hit>,
    tf: Tf,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
macro_rules! tf {
    ($n:ident) => {
        a().tf.$n.as_ref().unwrap()
    };
}

thread_local! {
    static SAVE_FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn save() {
    let a = a();
    let mut out = vec!["# Contatos do WacOS: P id nome empresa celular e-mail endereço aniversário notas".to_string()];
    for c in &a.c {
        let mut l = format!("P\t{}", c.id);
        for x in &c.f {
            l.push('\t');
            l.push_str(&esc(x));
        }
        out.push(l);
    }
    let written = write_store(&a.file, &out, &["P"]);
    let failed = written == StoreWrite::Failed;
    if written == StoreWrite::Merged {
        post(wnd(), WM_STORE_RELOAD, 0, 0);
    }
    SAVE_FAILED.with(|flag| flag.set(failed));
    if failed {
        message_box(&tr("Não foi possível salvar o documento."), &tr("Contatos"), MB_OK | MB_ICONERROR);
    }
}
fn valid_record(line: &str) -> bool {
    if line.trim().is_empty() || line.starts_with('#') {
        return true;
    }
    let mut fields = line.split('\t');
    let kind = fields.next().unwrap_or_default();
    let required = match kind {
        "P" => 2 + F_COUNT,
        _ => return false,
    };
    let Some(key) = fields.next() else { return false };
    key.parse::<i32>().is_ok_and(|id| id < i32::MAX) && fields.count() >= required - 2
}

#[test]
fn truncated_record_cannot_replace_live_data() {
    assert!(valid_record("# metadata"));
    assert!(!valid_record("P\t1"));
    assert!(!valid_record("P\t2147483647\t\t\t\t\t\t\t\t\t\t"));
}

fn load(initial: bool) -> bool {
    let a = a();
    let Ok(lines) = read_store(&a.file, initial) else { return false };
    // Reject a truncated row before replacing any live records.
    if !lines.iter().all(|line| valid_record(line)) {
        return false;
    }
    store_loaded(&a.file, &lines);
    a.c.clear();
    for l in lines {
        let f = split(&l);
        if f.len() >= 2 + F_COUNT && f[0] == "P" {
            let mut c = Contact { id: f[1].parse().unwrap_or(0), ..Default::default() };
            for i in 0..F_COUNT {
                c.f[i] = unesc(&f[2 + i]);
            }
            a.c.push(c);
        }
    }
    for c in &a.c {
        a.next_id = a.next_id.max(c.id + 1);
    }
    true
}
fn find(id: i32) -> Option<&'static mut Contact> {
    a().c.iter_mut().find(|c| c.id == id)
}
fn fold(s: &str) -> String {
    const A_: &str = "áàâãäéèêëíìîïóòôõöúùûüç";
    const B_: &str = "aaaaaeeeeiiiiooooouuuuc";
    s.to_lowercase()
        .chars()
        .map(|c| A_.chars().position(|x| x == c).map(|i| B_.chars().nth(i).unwrap()).unwrap_or(c))
        .collect()
}
fn shown() -> Vec<i32> {
    let q = fold(&a().query);
    let mut v: Vec<&Contact> = a().c.iter().filter(|c| q.is_empty() || c.f.iter().any(|x| fold(x).contains(&q))).collect();
    v.sort_by_key(|c| fold(&c.f[F_NAME]));
    v.iter().map(|c| c.id).collect()
}
fn initials(n: &str) -> String {
    let mut r = String::new();
    let mut start = true;
    for c in n.chars() {
        if c == ' ' {
            start = true;
        } else if start {
            r.extend(c.to_uppercase());
            start = false;
            if r.chars().count() == 2 {
                break;
            }
        }
    }
    if r.is_empty() {
        "?".into()
    } else {
        r
    }
}
fn avatar_color(n: &str) -> Cor {
    let c = [rgb(255, 149, 0, 1.0), rgb(255, 45, 85, 1.0), rgb(175, 82, 222, 1.0), rgb(0, 122, 255, 1.0), rgb(52, 199, 89, 1.0), rgb(90, 200, 250, 1.0), rgb(142, 142, 147, 1.0)];
    let mut h: u32 = 0;
    for x in n.encode_utf16() {
        h = h.wrapping_mul(31).wrapping_add(x as u32);
    }
    c[(h % 7) as usize]
}
fn hit(kind: i32, arg: i32, r: RectF) {
    a().hits.push(Hit { kind, arg, r });
}
fn gside() -> f32 {
    if a().sb_hidden {
        0.0
    } else {
        G_SB
    }
}
fn sem_nome(s: &str) -> String {
    if s.is_empty() {
        tr("Sem Nome")
    } else {
        s.to_string()
    }
}

/// com os botões da janela à direita (semaforos_direita), a faixa da direita da barra unificada fica livre para eles
fn recuo_dir() -> f32 {
    if bar() > 0.0 && comum::semaforo::direita() {
        84.0
    } else {
        0.0
    }
}

fn paint_golden() {
    a().hits.clear();
    let dark = dark();
    let sz = size();
    let text_c = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let gray = if dark { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) };
    let sbw = gside();
    let c = find(a().sel).cloned();
    let base = c.as_ref().map(|c| avatar_color(&c.f[F_NAME])).unwrap_or(rgb(140, 140, 140, 1.0));
    let mix = |a: Cor, b: Cor, k: f32| col(a.r + (b.r - a.r) * k, a.g + (b.g - a.g) * k, a.b + (b.b - a.b) * k, 1.0);
    let neutral = if dark { rgb(52, 49, 46, 1.0) } else { rgb(126, 118, 106, 1.0) };
    let top = mix(base, neutral, 0.78);
    let bottom = mix(base, if dark { rgb(40, 38, 36, 1.0) } else { rgb(150, 143, 132, 1.0) }, 0.85);
    unsafe {
        if let Some(lb) = linear(app2d::rt(), &[(0.0, top), (1.0, bottom)], pt(0.0, 0.0), pt(0.0, sz.height)) {
            app2d::rt().FillRectangle(&rf(sbw, 0.0, sz.width, sz.height), &lb);
        }
    }
    let white = rgb(255, 255, 255, 1.0);
    let white2 = rgb(255, 255, 255, 0.72);
    let card = rgb(255, 255, 255, if dark { 0.10 } else { 0.16 });
    {
        let e = mix(top, rgb(255, 255, 255, 1.0), if dark { 0.10 } else { 0.16 });
        a().edit_bg = colorref((e.r * 255.0) as u8, (e.g * 255.0) as u8, (e.b * 255.0) as u8);
    }
    let x0 = sbw;
    let cw = sz.width - sbw;
    let cx = x0 + cw / 2.0;
    {
        let ed = tr("Editar");
        let w_ = 58f32.max(text_w(tf!(row), &ed) + 26.0);
        let d = recuo_dir();
        let r = rf(sz.width - 10.0 - d - w_, 8.0, sz.width - 10.0 - d, 44.0);
        if c.is_some() {
            glass_button(r, true, false);
            text(&ed, tf!(center), r, white);
            hit(5, 0, r);
            bar_button(r);
        }
    }
    match &c {
        None => text(&tr("Nenhum Cartão Selecionado"), tf!(center), rf(x0, 0.0, sz.width, sz.height), white2),
        Some(c) => {
            push_clip(rf(x0, bar(), sz.width, sz.height));
            let y0 = -a().dscroll;
            let av = pt(cx, y0 + 144.0);
            circle(av, 81.0, rgb(255, 255, 255, 0.85), true, 1.5);
            circle(av, 78.0, avatar_color(&c.f[F_NAME]), true, 1.5);
            text(&initials(&c.f[F_NAME]), tf!(init_big), rf(av.x - 78.0, av.y - 78.0, av.x + 78.0, av.y + 78.0), white);
            let nr = rf(x0 + 20.0, y0 + 238.0, sz.width - 20.0, y0 + 266.0);
            text(&sem_nome(&c.f[F_NAME]), tf!(name_g), nr, white);
            hit(2, F_NAME as i32, nr);
            let (l, r) = (cx - G_CARD_W / 2.0, cx + G_CARD_W / 2.0);
            let mut y = y0 + 281.0;
            let mut group = |fl: &[usize]| {
                let h = 46.0 * fl.len() as f32;
                fill(rf(l, y, r, y + h), card, 10.0);
                for (k, &f) in fl.iter().enumerate() {
                    let ry = y + k as f32 * 46.0;
                    if k > 0 {
                        fill(rf(l + 12.0, ry, r, ry + 0.5), rgb(255, 255, 255, 0.18), 0.0);
                    }
                    text(&tr(FIELD_LABELS[f]), tf!(small_l), rf(l + 12.0, ry + 6.0, r - 12.0, ry + 20.0), white2);
                    let vr = rf(l + 12.0, ry + 20.0, r - 12.0, ry + 42.0);
                    let empty = c.f[f].is_empty();
                    text(&if empty { tr("adicionar") } else { c.f[f].clone() }, tf!(row), vr, if empty { rgb(255, 255, 255, 0.45) } else { white });
                    hit(2, f as i32, vr);
                }
                y += h + 7.0;
            };
            group(&[F_PHONE, F_EMAIL]);
            group(&[F_COMPANY, F_ADDRESS, F_BIRTHDAY]);
            {
                let h = 92.0;
                fill(rf(l, y, r, y + h), card, 10.0);
                text(&tr("Notas"), tf!(small_l), rf(l + 12.0, y + 8.0, r - 12.0, y + 22.0), white2);
                let vr = rf(l + 12.0, y + 24.0, r - 12.0, y + h - 6.0);
                let empty = c.f[F_NOTES].is_empty();
                let nt = if empty { tr("adicionar") } else { c.f[F_NOTES].clone() };
                text_opt(&nt, tf!(wrap), vr, if empty { rgb(255, 255, 255, 0.45) } else { white }, D2D1_DRAW_TEXT_OPTIONS_CLIP);
                hit(2, F_NOTES as i32, rf(vr.left, vr.top, vr.right, vr.top + 22.0));
                y += h + 7.0;
            }
            for k in 0..2 {
                let rr_ = rf(l, y, r, y + 36.0);
                fill(rr_, card, 10.0);
                text(&if k == 1 { tr("Apagar Contato") } else { tr("Compartilhar Contato") }, tf!(row), rf(l + 12.0, y, r - 12.0, y + 36.0), if k == 1 { rgb(255, 120, 110, 1.0) } else { white });
                hit(6 + k, 0, rr_);
                y += 42.0;
            }
            a().detail_h = y + a().dscroll + 20.0;
            pop_clip();
        }
    }
    if sbw > 0.0 {
        fill(rf(0.0, 0.0, sbw, sz.height), if dark { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) }, 0.0);
        fill(rf(sbw - 0.5, 0.0, sbw, sz.height), if dark { rgb(0, 0, 0, 0.5) } else { rgb(0, 0, 0, 0.12) }, 0.0);
        let sb = rf(114.0 - 18.5, 26.0 - 18.5, 114.0 + 18.5, 26.0 + 18.5);
        glass_button(sb, dark, false);
        icon_sidebar(pt(114.0, 26.0), text_c);
        hit(8, 0, sb);
        bar_button(sb);
        let add = rf(397.0 - 18.5, 26.0 - 18.5, 397.0 + 18.5, 26.0 + 18.5);
        glass_button(add, dark, false);
        icon_plus(pt(397.0, 26.0), text_c, 7.0);
        hit(3, 0, add);
        bar_button(add);
        let sr = rf(8.0, 53.0, 415.0, 89.0);
        glass_field(sr, dark);
        icon_search(pt(30.0, 71.0), gray, 1.0);
        let q = a().query.clone();
        text(&if q.is_empty() { tr("Buscar") } else { q.clone() }, tf!(search), rf(sr.left + 38.0, sr.top, sr.right - 12.0, sr.bottom), if q.is_empty() { gray } else { text_c });
        hit(4, 0, sr);
        push_clip(rf(0.0, 92.0, sbw, sz.height));
        let mut y = G_LIST - a().scroll;
        for id in shown() {
            let p = find(id).unwrap().clone();
            let n = sem_nome(&p.f[F_NAME]);
            let sub = if !p.f[F_COMPANY].is_empty() {
                p.f[F_COMPANY].clone()
            } else if !p.f[F_PHONE].is_empty() {
                p.f[F_PHONE].clone()
            } else {
                p.f[F_EMAIL].clone()
            };
            let r = rf(10.0, y, 413.0, y + G_ROW);
            let on = p.id == a().sel;
            if on {
                fill(r, if semaforo::aqua() { rgb(0, 136, 255, 1.0) } else { rgb(10, 132, 255, 1.0) }, 10.0);
            }
            let av = pt(34.0, y + G_ROW / 2.0);
            circle(av, 18.0, avatar_color(&p.f[F_NAME]), true, 1.5);
            text(&initials(&p.f[F_NAME]), tf!(init_small), rf(av.x - 18.0, av.y - 18.0, av.x + 18.0, av.y + 18.0), white);
            let two = !sub.is_empty();
            text(&n, tf!(row_b), rf(60.0, if two { y + 7.0 } else { y }, r.right - 8.0, if two { y + 26.0 } else { y + G_ROW }), if on { white } else { text_c });
            if two {
                text(&sub, tf!(sub), rf(60.0, y + 26.0, r.right - 8.0, y + 44.0), if on { rgb(255, 255, 255, 0.78) } else { gray });
            }
            hit(1, p.id, r);
            y += G_ROW;
        }
        pop_clip();
        if a().c.is_empty() {
            text(&tr("Nenhum Contato"), tf!(center), rf(0.0, G_LIST, sbw, sz.height * 0.6), gray);
        }
    } else {
        // sem a barra lateral, o botão abre o canto: com os três botões à esquerda (faixa de 79 pt) ficava a 114; com
        // semaforos_direita=1 a faixa não existe e ele volta para a margem de sempre
        let sx = comum::semaforo::faixa_esq() + 35.0;
        let sb = rf(sx - 18.5, 26.0 - 18.5, sx + 18.5, 26.0 + 18.5);
        glass_button(sb, true, false);
        icon_sidebar(pt(sx, 26.0), white);
        hit(8, 0, sb);
        bar_button(sb);
    }
}

fn paint() {
    if !begin_paint() {
        return;
    }
    if bar() > 0.0 {
        paint_golden();
        end_paint();
        return;
    }
    a().hits.clear();
    let dark = dark();
    let sz = size();
    let text_c = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let gray = if dark { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) };
    let line = if dark { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.10) };
    clear(if dark { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) });
    fill(rf(0.0, 0.0, SB, sz.height), sidebar_color(), 0.0);
    let sr = rf(10.0, 10.0, SB - 44.0, 36.0);
    fill(sr, if dark { rgb(58, 58, 60, 1.0) } else { rgb(228, 228, 233, 1.0) }, 8.0);
    text("\u{E721}", tf!(small), rf(sr.left + 4.0, sr.top, sr.left + 26.0, sr.bottom), gray);
    let q = a().query.clone();
    text(&if q.is_empty() { tr("Buscar") } else { q.clone() }, tf!(row), rf(sr.left + 28.0, sr.top, sr.right - 6.0, sr.bottom), if q.is_empty() { gray } else { text_c });
    hit(4, 0, sr);
    let add = rf(SB - 38.0, 8.0, SB - 8.0, 38.0);
    text("\u{E710}", tf!(icon), add, text_c);
    hit(3, 0, add);
    push_clip(rf(0.0, SEARCH, SB, sz.height));
    let mut y = SEARCH - a().scroll;
    let mut last = '\0';
    for id in shown() {
        let c = find(id).unwrap().clone();
        let n = sem_nome(&c.f[F_NAME]);
        let l0 = fold(&n).chars().next().map(|c| c.to_uppercase().next().unwrap()).unwrap_or(' ');
        if l0 != last {
            last = l0;
            text(&l0.to_string(), tf!(letter), rf(16.0, y + 4.0, SB - 10.0, y + 24.0), gray);
            y += 26.0;
        }
        let r = rf(8.0, y, SB - 8.0, y + ROW);
        if c.id == a().sel {
            fill(r, rgb(10, 132, 255, 1.0), 6.0);
        }
        text(&n, tf!(row), rf(r.left + 10.0, r.top, r.right - 6.0, r.bottom), if c.id == a().sel { rgb(255, 255, 255, 1.0) } else { text_c });
        hit(1, c.id, r);
        y += ROW;
    }
    pop_clip();
    if a().c.is_empty() {
        text(&tr("Nenhum Contato"), tf!(center), rf(0.0, SEARCH, SB, sz.height * 0.6), gray);
    }
    let Some(c) = find(a().sel).cloned() else {
        text(&tr("Nenhum Cartão Selecionado"), tf!(value), rf(SB, 0.0, sz.width, sz.height), gray);
        end_paint();
        return;
    };
    let (x, w_) = (SB + 40.0, sz.width - 40.0);
    let av = pt(x + 44.0, 70.0);
    circle(av, 44.0, avatar_color(&c.f[F_NAME]), true, 1.5);
    text(&initials(&c.f[F_NAME]), tf!(init), rf(av.x - 44.0, av.y - 44.0, av.x + 44.0, av.y + 44.0), rgb(255, 255, 255, 1.0));
    let nr = rf(x + 108.0, 40.0, w_, 78.0);
    text(&sem_nome(&c.f[F_NAME]), tf!(name), nr, text_c);
    hit(2, F_NAME as i32, nr);
    let cr = rf(x + 108.0, 78.0, w_, 100.0);
    let ce = c.f[F_COMPANY].is_empty();
    text(&if ce { tr("empresa") } else { c.f[F_COMPANY].clone() }, tf!(value), cr, if ce { rgb(150, 150, 150, 0.6) } else { gray });
    hit(2, F_COMPANY as i32, cr);
    let mut yy = 140.0;
    for i in F_PHONE..F_COUNT {
        fill(rf(x, yy - 6.0, w_, yy - 5.0), line, 0.0);
        text(&tr(FIELD_LABELS[i]), tf!(label), rf(x, yy, x + 110.0, yy + 26.0), gray);
        let vr = rf(x + 120.0, yy, w_, yy + 26.0);
        let empty = c.f[i].is_empty();
        let vc = if empty {
            rgb(150, 150, 150, 0.6)
        } else if i == F_PHONE || i == F_EMAIL {
            rgb(10, 132, 255, 1.0)
        } else {
            text_c
        };
        text(&if empty { tr("adicionar") } else { c.f[i].clone() }, tf!(value), vr, vc);
        hit(2, i as i32, vr);
        yy += 44.0;
    }
    end_paint();
}

fn edit_field(fld: usize) {
    let Some(c) = find(a().sel) else { return };
    let id = c.id;
    let valor = c.f[fld].clone();
    let Some(h) = a().hits.iter().find(|h| h.kind == 2 && h.arg == fld as i32).copied() else { return };
    field_open(h.r, &valor, if fld == F_NAME { 24.0 } else { 14.0 }, fld == F_NAME, move |t, key| {
        if key == VK_ESCAPE.0 as i32 {
            return;
        }
        if let Some(x) = find(id) {
            x.f[fld] = t;
            save();
        }
        if key == VK_TAB.0 as i32 && fld + 1 < F_COUNT {
            post(wnd(), WM_APP + 11, fld + 1, 0);
        }
    });
}
fn new_contact() {
    let a = a();
    let c = Contact { id: a.next_id, ..Default::default() };
    a.next_id += 1;
    a.sel = c.id;
    a.c.push(c);
    a.query.clear();
    save();
    paint();
    edit_field(F_NAME);
}

fn vunesc(s: &str) -> String {
    let mut o = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(n) = it.next() {
                o.push(if n == 'n' || n == 'N' { ' ' } else { n });
                continue;
            }
        }
        o.push(c);
    }
    o
}
fn vesc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if c == ',' || c == ';' || c == '\\' {
            o.push('\\');
        }
        if c == '\n' {
            o.push_str("\\n");
            continue;
        }
        o.push(c);
    }
    o
}
// Separe os componentes antes de desfazer os escapes: \; faz parte do texto.
fn vcomponents(s: &str) -> impl Iterator<Item = &str> {
    let mut escaped = false;
    s.split(move |c| {
        if escaped {
            escaped = false;
            return false;
        }
        escaped = c == '\\';
        c == ';'
    })
}
fn vcompany(s: &str) -> String {
    vunesc(vcomponents(s).next().unwrap_or(""))
}

#[test]
fn company_round_trip() {
    assert_eq!(vcompany(&vesc("ACME; Labs")), "ACME; Labs");
    assert_eq!(vcompany(r"ACME\; Labs;Research"), "ACME; Labs");
    assert_eq!(vcompany(r"ACME\\;Research"), "ACME\\");
}

/// vCard 2.1 (Android, old phones) writes accents as =C3=A9: the bytes back to text
fn vquoted(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            if let (Some(h), Some(l)) = (b.get(i + 1).and_then(|c| hex(*c)), b.get(i + 2).and_then(|c| hex(*c))) {
                o.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).replace("\r\n", " ").replace(['\r', '\n'], " ")
}
// O LABEL do vCard 4 pode incluir dois-pontos dentro de aspas.
fn vfield_separator(line: &str) -> Option<usize> {
    let mut quoted = false;
    line.find(|c| {
        if c == '"' {
            quoted = !quoted;
        }
        c == ':' && !quoted
    })
}
fn vquoted_key(line: &str) -> bool {
    line[..vfield_separator(line).unwrap_or(line.len())].to_uppercase().contains("QUOTED-PRINTABLE")
}
/// the contacts of a .vcf file (without ids), whichever program wrote it
fn parse_vcf(lines: Vec<String>) -> Vec<Contact> {
    let mut un: Vec<String> = Vec::new();
    for l in lines {
        if let Some(last) = un.last_mut() {
            if vquoted_key(last) && last.ends_with('=') {
                last.pop(); // quoted-printable: the = at the end only breaks the line
                last.push_str(&l);
                continue;
            }
            if l.starts_with(' ') || l.starts_with('\t') {
                last.push_str(&l[1..]);
                continue;
            }
        }
        un.push(l);
    }
    let mut out = Vec::new();
    let mut cur = Contact::default();
    let mut dentro = false;
    for l in &un {
        let Some(c) = vfield_separator(l) else { continue };
        let key = &l[..c];
        let raw = if vquoted_key(l) { vquoted(&l[c + 1..]) } else { l[c + 1..].to_string() };
        let val = vunesc(&raw);
        // iCloud and Google group a field with its label: "item1.EMAIL;type=INTERNET" is still an EMAIL
        let k = key.split(';').next().unwrap_or("");
        let k = k.rsplit('.').next().unwrap_or(k).to_uppercase();
        if k == "BEGIN" {
            cur = Contact::default();
            dentro = true;
        } else if k == "END" && dentro {
            dentro = false;
            if !cur.f[F_NAME].is_empty() || !cur.f[F_PHONE].is_empty() || !cur.f[F_EMAIL].is_empty() {
                out.push(cur.clone());
            }
        } else if !dentro {
            continue;
        } else if k == "FN" {
            cur.f[F_NAME] = val;
        } else if k == "N" && cur.f[F_NAME].is_empty() {
            let mut parts = vcomponents(&raw).map(vunesc);
            let family = parts.next().unwrap_or_default();
            let given = parts.next().unwrap_or_default();
            cur.f[F_NAME] = format!("{given} {family}").trim().to_string();
        } else if k == "ORG" {
            cur.f[F_COMPANY] = vcompany(&raw);
        } else if k == "TEL" && cur.f[F_PHONE].is_empty() {
            cur.f[F_PHONE] = val.strip_prefix("tel:").unwrap_or(&val).to_string(); // vCard 4: TEL;VALUE=uri:tel:+1...
        } else if k == "EMAIL" && cur.f[F_EMAIL].is_empty() {
            cur.f[F_EMAIL] = val;
        } else if k == "ADR" && cur.f[F_ADDRESS].is_empty() {
            let mut s_ = vcomponents(&raw).map(vunesc).collect::<Vec<_>>().join(" ");
            while s_.contains("  ") {
                s_ = s_.replace("  ", " ");
            }
            cur.f[F_ADDRESS] = s_.trim().to_string();
        } else if k == "BDAY" {
            cur.f[F_BIRTHDAY] = val;
        } else if k == "NOTE" {
            cur.f[F_NOTES] = val;
        }
    }
    out
}
#[cfg(test)]
mod vcf_tests {
    use super::*;

    fn parse(t: &str) -> Vec<Contact> {
        parse_vcf(t.lines().map(str::to_string).collect())
    }

    #[test]
    fn quoted_label_does_not_become_the_contact_address() {
        let data = "BEGIN:VCARD\nVERSION:4.0\nFN:Li\nitem1.ADR;LABEL=\"Home: Beijing; CN\":;;Street 1;Beijing;;;CN\nitem2.TEL;TYPE=cell;VALUE=uri:tel:+1234\nEND:VCARD";
        let cards = parse_vcf(data.lines().map(str::to_string).collect());
        assert_eq!(cards[0].f[F_ADDRESS], "Street 1 Beijing CN");
        assert_eq!(cards[0].f[F_PHONE], "+1234");
    }

    #[test]
    fn grouped_fields_are_kept() {
        // the way iCloud and Google export a field that has a label
        let v = parse("BEGIN:VCARD\nVERSION:3.0\nFN:Ana Lima\nitem1.EMAIL;type=INTERNET;type=pref:ana@example.com\nitem1.X-ABLabel:_$!<Other>!$_\nitem2.TEL:+55 11 5555-0100\nitem3.ADR;type=HOME:;;Rua A\\, 10;Recife;PE;50000;Brasil\nEND:VCARD");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].f[F_EMAIL], "ana@example.com");
        assert_eq!(v[0].f[F_PHONE], "+55 11 5555-0100");
        assert_eq!(v[0].f[F_ADDRESS], "Rua A, 10 Recife PE 50000 Brasil");
    }

    #[test]
    fn quoted_printable_text_is_decoded() {
        // vCard 2.1, as Android writes it, with the value broken over two lines
        let v = parse("BEGIN:VCARD\nVERSION:2.1\nN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Gon=C3=A7alves;Jos=C3=\n=A9;;;\nTEL;CELL:555-0101\nEND:VCARD");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].f[F_NAME], "José Gonçalves");
        assert_eq!(v[0].f[F_PHONE], "555-0101");
        assert_eq!(vquoted("100=, =ZZ =3D"), "100=, =ZZ =");
    }

    #[test]
    fn plain_cards_read_as_before() {
        let v = parse("BEGIN:VCARD\nVERSION:4.0\nN:Doe;John;;;\nORG:ACME\\; Labs;Research\nTEL;VALUE=uri:tel:+1-555-0102\nNOTE:first line\\nsec\n ond\nEND:VCARD\nBEGIN:VCARD\nVERSION:3.0\nNOTE:nobody\nEND:VCARD");
        assert_eq!(v.len(), 1); // the second has no name, phone or e-mail
        assert_eq!(v[0].f[F_NAME], "John Doe");
        assert_eq!(v[0].f[F_COMPANY], "ACME; Labs");
        assert_eq!(v[0].f[F_PHONE], "+1-555-0102");
        assert_eq!(v[0].f[F_NOTES], "first line second");
    }
}

fn import_vcf() {
    let Some(path) = pick_file(false, &[("vCard (.vcf)", "*.vcf")], None, None) else { return };
    let mut n = 0;
    for mut c in parse_vcf(read_lines(std::path::Path::new(&path))) {
        c.id = a().next_id;
        a().next_id += 1;
        a().c.push(c);
        n += 1;
    }
    save();
    message_box(&cf!(tr("%d contatos importados."), n), &tr("Contatos"), MB_OK | MB_ICONINFORMATION);
}
fn export_vcf(only: i32) {
    let Some(path) = pick_file(true, &[("vCard (.vcf)", "*.vcf")], Some("vcf"), Some(&tr("Contatos"))) else { return };
    let mut out = Vec::new();
    for c in &a().c {
        if only >= 0 && c.id != only {
            continue;
        }
        out.push("BEGIN:VCARD".to_string());
        out.push("VERSION:3.0".into());
        out.push(format!("FN:{}", vesc(&c.f[F_NAME])));
        let mut opt = |pfx: &str, v: &str, sfx: &str| {
            if !v.is_empty() {
                out.push(format!("{pfx}{}{sfx}", vesc(v)));
            }
        };
        opt("ORG:", &c.f[F_COMPANY], "");
        opt("TEL;TYPE=CELL:", &c.f[F_PHONE], "");
        opt("EMAIL:", &c.f[F_EMAIL], "");
        opt("ADR:;;", &c.f[F_ADDRESS], ";;;;");
        opt("BDAY:", &c.f[F_BIRTHDAY], "");
        opt("NOTE:", &c.f[F_NOTES], "");
        out.push("END:VCARD".into());
    }
    if !write_lines(std::path::Path::new(&path), &out) {
        message_box(&tr("Não foi possível salvar o documento."), &tr("Contatos"), MB_OK | MB_ICONERROR);
    }
}
fn apagar_sel() {
    let id = a().sel;
    a().c.retain(|c| c.id != id);
    a().sel = -1;
    save();
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                on_size(l);
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                on_dpi(w_, l);
                return LRESULT(0);
            }
            WM_SETTINGCHANGE => {
                invalidate();
                return LRESULT(0);
            }
            WM_CTLCOLOREDIT => {
                let fh = app2d::s().field.h;
                if bar() > 0.0 && !fh.0.is_null() {
                    let mut fr = RECT::default();
                    let _ = GetWindowRect(fh, &mut fr);
                    let mut p = POINT { x: fr.left, y: fr.top };
                    let _ = ScreenToClient(h, &mut p);
                    if p.x as f32 / sc() >= gside() {
                        let r = field_colors(HDC(w_.0 as *mut _), a().edit_bg);
                        comum::windows::Win32::Graphics::Gdi::SetTextColor(HDC(w_.0 as *mut _), COLORREF(0xFFFFFF));
                        return r;
                    }
                }
                return field_colors(HDC(w_.0 as *mut _), if dark() { colorref(30, 30, 30) } else { colorref(255, 255, 255) });
            }
            WM_FIELDLOST => {
                let fh = app2d::s().field.h;
                if !fh.0.is_null() && GetFocus() != fh {
                    field_close();
                }
                return LRESULT(0);
            }
            WM_STORE_RELOAD => {
                // Another program added records that the last save kept: show them.
                if app2d::s().field.h.0.is_null() && !SAVE_FAILED.with(|flag| flag.get()) {
                    load(false);
                }
                invalidate();
                return LRESULT(0);
            }
            x if x == WM_APP + 11 => {
                paint();
                edit_field(w_.0);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let s_ = sc();
                let p = screen_to_client(h, l);
                let d = wheel_delta(w_) / 120.0 * 60.0;
                if bar() > 0.0 && p.x as f32 / s_ >= gside() {
                    let mx = (a().detail_h - size().height).max(0.0);
                    comum::liquido::rolar_campo(&mut a().dscroll, -d, mx, h); // rolagem com mola e elástico (Animações líquidas)
                    invalidate();
                } else if (p.x as f32 / s_) < (if bar() > 0.0 { gside() } else { SB }) {
                    a().scroll = (a().scroll - d).max(0.0);
                    invalidate();
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_RBUTTONUP => {
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                let scr = to_screen(h, get_x_lparam(l), get_y_lparam(l));
                let hits = a().hits.clone();
                for ht in hits {
                    if !in_rect(&ht.r, x, y) {
                        continue;
                    }
                    match ht.kind {
                        1 => {
                            if a().sel != ht.arg {
                                a().dscroll = 0.0;
                            }
                            a().sel = ht.arg;
                            if m == WM_RBUTTONUP {
                                if let Ok(mm) = CreatePopupMenu() {
                                    append_menu(mm, MF_STRING, 1, &tr("Apagar Cartão"));
                                    if TrackPopupMenu(mm, TPM_RETURNCMD | TPM_RIGHTBUTTON, scr.x, scr.y, 0, h, None).0 == 1 {
                                        apagar_sel();
                                    }
                                    let _ = DestroyMenu(mm);
                                }
                            }
                        }
                        2 => {
                            edit_field(ht.arg as usize);
                            return LRESULT(0);
                        }
                        3 => {
                            new_contact();
                            return LRESULT(0);
                        }
                        4 => {
                            let b = bar() > 0.0;
                            let ins = if b { 38.0 } else { 28.0 };
                            let dy = if b { 8.0 } else { 0.0 };
                            let q = a().query.clone();
                            field_open(rf(ht.r.left + ins, ht.r.top + dy, ht.r.right - 12.0, ht.r.bottom - dy), &q, 13.0, false, |t, key| {
                                if key != VK_ESCAPE.0 as i32 {
                                    a().query = t;
                                } else {
                                    a().query.clear();
                                }
                                a().scroll = 0.0;
                            });
                            return LRESULT(0);
                        }
                        5 => {
                            edit_field(F_NAME);
                            return LRESULT(0);
                        }
                        6 => {
                            export_vcf(a().sel);
                            return LRESULT(0);
                        }
                        7 => {
                            if message_box(&tr("Apagar este cartão?"), &tr("Contatos"), MB_OKCANCEL | MB_ICONWARNING) == IDOK {
                                apagar_sel();
                            }
                        }
                        8 => a().sb_hidden = !a().sb_hidden,
                        _ => {}
                    }
                    invalidate();
                    return LRESULT(0);
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let ctrl = key_down(VK_CONTROL.0);
                let k = w_.0 as u32;
                if ctrl && k == 'N' as u32 {
                    new_contact();
                } else if ctrl && k == 'I' as u32 {
                    import_vcf();
                    invalidate();
                } else if ctrl && k == 'E' as u32 {
                    export_vcf(-1);
                } else if ctrl && k == 'F' as u32 {
                    if let Some(ht) = a().hits.iter().find(|h| h.kind == 4) {
                        let s_ = sc();
                        post(h, WM_LBUTTONDOWN, 0, makelparam(((ht.r.left + 30.0) * s_) as i32, ((ht.r.top + 5.0) * s_) as i32).0);
                    }
                } else if ctrl && k == 'W' as u32 {
                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                } else if k == VK_UP.0 as u32 || k == VK_DOWN.0 as u32 {
                    let v = shown();
                    if !v.is_empty() {
                        let i = v.iter().position(|&id| id == a().sel).map(|i| i as i32).unwrap_or(-1);
                        let i = (i + if k == VK_UP.0 as u32 { -1 } else { 1 }).clamp(0, v.len() as i32 - 1);
                        a().sel = v[i as usize];
                        invalidate();
                    }
                } else if k == VK_DELETE.0 as u32 && a().sel >= 0 {
                    if message_box(&tr("Apagar este cartão?"), &tr("Contatos"), MB_OKCANCEL | MB_ICONWARNING) == IDOK {
                        apagar_sel();
                        invalidate();
                    }
                }
                return LRESULT(0);
            }
            WM_CLOSE => {
                if SAVE_FAILED.with(|flag| flag.get()) {
                    save();
                    if SAVE_FAILED.with(|flag| flag.get()) {
                        return LRESULT(0);
                    }
                }
                return DefWindowProcW(h, m, w_, l);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    *A.get() = Some(App { next_id: 1, sel: -1, file: data_path("contatos.txt"), edit_bg: colorref(30, 30, 30), ..Default::default() });
    // --dados <arquivo>: outro contatos.txt (teste sem tocar no do usuário)
    if let Some(p) = arg_valor("--dados") {
        a().file = p.into();
    }
    if !load(true) {
        message_box(&tr("Não foi possível abrir o arquivo."), &tr("Contatos"), MB_OK | MB_ICONERROR);
        return;
    }
    if let Some(&id) = shown().first() {
        a().sel = id;
    }
    let disp = if has_font("SF Pro Display") { "SF Pro Display".to_string() } else { family() };
    let ic = icon_family();
    let f = |s: f32, w_: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, wrap: bool, fam: Option<&str>| Some(fmt_full(s, w_, al, wrap, fam));
    use DWRITE_TEXT_ALIGNMENT_CENTER as C;
    use DWRITE_TEXT_ALIGNMENT_LEADING as L;
    let t = &mut a().tf;
    t.name = f(26.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, L, false, Some(&disp));
    t.row = f(13.0, DWRITE_FONT_WEIGHT_NORMAL, L, false, None);
    t.center = f(13.0, DWRITE_FONT_WEIGHT_NORMAL, C, false, None);
    t.letter = f(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, L, false, None);
    t.label = f(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING, false, None);
    t.value = f(14.0, DWRITE_FONT_WEIGHT_NORMAL, L, false, None);
    t.init = f(32.0, DWRITE_FONT_WEIGHT_MEDIUM, C, false, Some(&disp));
    t.icon = f(16.0, DWRITE_FONT_WEIGHT_NORMAL, C, false, Some(&ic));
    t.small = f(12.0, DWRITE_FONT_WEIGHT_NORMAL, C, false, Some(&ic));
    t.init_big = f(56.0, DWRITE_FONT_WEIGHT_MEDIUM, C, false, Some(&disp));
    t.name_g = f(17.0, DWRITE_FONT_WEIGHT_BOLD, C, false, None);
    t.small_l = f(11.0, DWRITE_FONT_WEIGHT_NORMAL, L, false, None);
    t.wrap = f(13.0, DWRITE_FONT_WEIGHT_NORMAL, L, true, None);
    unsafe {
        let _ = t.wrap.as_ref().unwrap().SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    }
    t.row_b = f(13.0, DWRITE_FONT_WEIGHT_BOLD, L, false, None);
    t.sub = f(12.0, DWRITE_FONT_WEIGHT_NORMAL, L, false, None);
    t.init_small = f(14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, C, false, None);
    t.search = f(15.0, DWRITE_FONT_WEIGHT_NORMAL, L, false, None);
    set_bar_wanted(52.0);
    let aq = comum::tema::vidro(); // Tahoe e Golden Gate: o desenho novo (barra unificada)
    let Some(h) = create_main("ContatosJanela", &tr("Contatos"), proc_, if aq { 848 } else { 860 }, if aq { 640 } else { 600 }) else { std::process::exit(1) };
    show(h, SW_SHOWNORMAL);
    std::process::exit(run());
}

#[test]
fn escaped_contact_components_survive_import() {
    let address = r"Suite 2; East, C:\Office";
    let data = format!("BEGIN:VCARD\nVERSION:3.0\nN:Li\\;Chen;Ming;;;\nADR:;;{};;;;\nEND:VCARD", vesc(address));
    let cards = parse_vcf(data.lines().map(str::to_string).collect());
    assert_eq!(cards[0].f[F_ADDRESS], address);
    assert_eq!(cards[0].f[F_NAME], "Ming Li;Chen");
}
