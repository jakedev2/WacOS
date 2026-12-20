//! Lembretes (src\lembretes\main.cpp): listas inteligentes (Hoje, Agendados, Todos, Sinalizados, Concluídos), as
//! listas do usuário, subtarefas, repetição. Dados em %APPDATA%\Shell\lembretes.txt (o Shell avisa na hora).
#![windows_subsystem = "windows"]

mod repeat;

use std::ffi::c_void;

use comum::app2d::{self, *};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::SystemInformation::GetTickCount64;
use comum::windows::Win32::UI::Controls::*;
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const ROW: f32 = 40.0;
const ROW2: f32 = 54.0;
const PADX: f32 = 22.0;
const WM_FIELDLOST: u32 = WM_APP + 77;
const S_TODAY: i32 = -1;
const S_SCHED: i32 = -2;
const S_ALL: i32 = -3;
const S_DONE: i32 = -4;
const S_FLAG: i32 = -5;
const COLOR_NAMES: [&str; 10] = ["Azul", "Vermelho", "Laranja", "Amarelo", "Verde", "Ciano", "Roxo", "Rosa", "Marrom", "Cinza"];
const RN: [&str; 6] = ["", "Diariamente", "Dias de Semana", "Semanalmente", "Mensalmente", "Anualmente"];

#[derive(Clone)]
struct List {
    id: i32,
    name: String,
    color: i32,
}
#[derive(Clone, Default)]
struct Rem {
    id: i32,
    list: i32,
    done: bool,
    due: i64,
    title: String,
    notes: String,
    flag: bool,
    done_at: u64,
    repeat: i32,
    parent: i32,
    /// dia do mês escolhido para a repetição mensal/anual (0 = ainda não guardado: usa o dia do vencimento)
    dia: u16,
}
#[derive(Clone, Copy)]
struct Hit {
    kind: i32,
    arg: i32,
    r: RectF,
}
#[derive(Clone, Copy)]
struct RowPos {
    id: i32,
    top: f32,
    bottom: f32,
    circle: RectF,
    title: RectF,
}

#[derive(Default)]
struct App {
    sb: f32,
    head: f32,
    hide_side: bool,
    filter: String,
    lists: Vec<List>,
    rems: Vec<Rem>,
    next_id: i32,
    sel: i32,
    show_done: bool,
    scroll: f32,
    editing: i32,
    file: std::path::PathBuf,
    hits: Vec<Hit>,
    rows: Vec<RowPos>,
    tf: std::collections::HashMap<&'static str, IDWriteTextFormat>,
    last_write: Option<std::time::SystemTime>,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
fn tf(n: &str) -> &'static IDWriteTextFormat {
    &a().tf[n]
}
fn hit(kind: i32, arg: i32, r: RectF) {
    a().hits.push(Hit { kind, arg, r });
}

fn list_color(i: i32) -> Cor {
    let c = [
        rgb(10, 132, 255, 1.0),
        rgb(255, 69, 58, 1.0),
        rgb(255, 159, 10, 1.0),
        rgb(255, 214, 10, 1.0),
        rgb(48, 209, 88, 1.0),
        rgb(100, 210, 255, 1.0),
        rgb(191, 90, 242, 1.0),
        rgb(255, 55, 95, 1.0),
        rgb(172, 142, 104, 1.0),
        rgb(142, 142, 147, 1.0),
    ];
    c[i.rem_euclid(10) as usize]
}

thread_local! {
    static SAVE_FAILED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn save() {
    let a = a();
    let mut out = vec!["# Lembretes do WacOS (L = lista, R = lembrete)".to_string()];
    for l in &a.lists {
        out.push(format!("L\t{}\t{}\t{}", l.id, esc(&l.name), l.color));
    }
    for r in &a.rems {
        out.push(format!("R\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", r.id, r.list, if r.done { 1 } else { 0 }, r.due, esc(&r.title), esc(&r.notes), if r.flag { 1 } else { 0 }, r.repeat, r.parent, r.dia));
    }
    // Lists and reminders are both referenced by id (list, parent), so none are renumbered.
    let written = write_store(&a.file, &out, &[]);
    let failed = written == StoreWrite::Failed;
    if written == StoreWrite::Merged {
        post(wnd(), WM_STORE_RELOAD, 0, 0);
    }
    if !failed {
        a.last_write = std::fs::metadata(&a.file).and_then(|m| m.modified()).ok();
    }
    SAVE_FAILED.with(|flag| flag.set(failed));
    if failed {
        message_box(&tr("Não foi possível salvar o documento."), &tr("Lembretes"), MB_OK | MB_ICONERROR);
    }
}
fn valid_record(line: &str) -> bool {
    if line.trim().is_empty() || line.starts_with('#') {
        return true;
    }
    let mut fields = line.split('\t');
    let kind = fields.next().unwrap_or_default();
    let required = match kind {
        "L" => 4, "R" => 8,
        _ => return false,
    };
    let Some(key) = fields.next() else { return false };
    key.parse::<i32>().is_ok_and(|id| id < i32::MAX) && fields.count() >= required - 2
}

#[test]
fn truncated_record_cannot_replace_live_data() {
    assert!(valid_record("# metadata"));
    assert!(!valid_record("L\t1"));
    assert!(!valid_record("L\t2147483647\t\t\t\t\t\t\t\t\t\t"));
}

fn load(initial: bool) -> bool {
    let a = a();
    let Ok(lines) = read_store(&a.file, initial) else { return false };
    // Reject a truncated row before replacing any live records.
    if !lines.iter().all(|line| valid_record(line)) {
        return false;
    }
    store_loaded(&a.file, &lines);
    a.lists.clear();
    a.rems.clear();
    for line in lines {
        let f = split(&line);
        let ni = |i: usize| f[i].parse::<i32>().unwrap_or(0);
        if f.len() >= 4 && f[0] == "L" {
            a.lists.push(List { id: ni(1), name: unesc(&f[2]), color: ni(3) });
        } else if f.len() >= 8 && f[0] == "R" {
            let mut r = Rem { id: ni(1), list: ni(2), done: f[3] == "1", due: f[4].parse().unwrap_or(0), title: unesc(&f[5]), notes: unesc(&f[6]), flag: f[7] == "1", ..Default::default() };
            if f.len() >= 10 {
                r.repeat = ni(8);
                r.parent = ni(9);
            }
            if f.len() >= 11 {
                r.dia = f[10].parse().unwrap_or(0);
            }
            a.rems.push(r);
        }
    }
    if a.lists.is_empty() {
        a.lists.push(List { id: 1, name: tr("Lembretes"), color: 0 });
    }
    for l in &a.lists {
        a.next_id = a.next_id.max(l.id + 1);
    }
    for r in &a.rems {
        a.next_id = a.next_id.max(r.id + 1);
    }
    if a.sel >= 0 && !a.lists.iter().any(|l| l.id == a.sel) {
        a.sel = a.lists[0].id;
    }
    true
}
fn find_list(id: i32) -> Option<&'static mut List> {
    a().lists.iter_mut().find(|l| l.id == id)
}
fn find_rem(id: i32) -> Option<&'static mut Rem> {
    a().rems.iter_mut().find(|r| r.id == id)
}
fn min_now() -> u64 {
    unsafe { GetTickCount64() / 60000 }
}
fn is_today(r: &Rem) -> bool {
    r.due != 0 && day_start(r.due) <= day_start(now_min())
}
fn visible(r: &Rem, sel: i32) -> bool {
    let fresh = r.done && r.done_at != 0 && min_now() - r.done_at < 1;
    let open = !r.done || fresh || (a().show_done && sel >= 0);
    match sel {
        S_TODAY => open && is_today(r),
        S_SCHED => open && r.due != 0,
        S_ALL => open,
        S_DONE => r.done,
        S_FLAG => open && r.flag,
        _ => open && r.list == sel,
    }
}
fn count(sel: i32) -> usize {
    a().rems.iter().filter(|r| (if sel == S_DONE { r.done } else { !r.done }) && visible(r, sel)).count()
}
fn shown() -> Vec<Rem> {
    let lf = a().filter.to_lowercase();
    let sel = a().sel;
    let mut v: Vec<Rem> = a().rems.iter().filter(|r| visible(r, sel) && (lf.is_empty() || format!("{} {}", r.title, r.notes).to_lowercase().contains(&lf))).cloned().collect();
    if sel == S_SCHED || sel == S_TODAY {
        v.sort_by_key(|r| r.due);
        return v;
    }
    let ids: Vec<i32> = v.iter().map(|r| r.id).collect();
    let mut o = Vec::new();
    for r in &v {
        if r.parent != 0 && ids.contains(&r.parent) {
            continue;
        }
        o.push(r.clone());
        for c in v.iter().filter(|c| c.parent == r.id) {
            o.push(c.clone());
        }
    }
    o
}
fn sel_name() -> String {
    match a().sel {
        S_TODAY => tr("Hoje"),
        S_SCHED => tr("Agendados"),
        S_ALL => tr_pick("Todos", "All"),
        S_DONE => tr("Concluídos"),
        S_FLAG => tr("Sinalizados"),
        s => find_list(s).map(|l| l.name.clone()).unwrap_or_default(),
    }
}
fn sel_color() -> Cor {
    match a().sel {
        S_TODAY => rgb(10, 132, 255, 1.0),
        S_SCHED => rgb(255, 69, 58, 1.0),
        S_ALL => {
            if dark() {
                rgb(230, 230, 230, 1.0)
            } else {
                rgb(60, 60, 67, 1.0)
            }
        }
        S_DONE => rgb(142, 142, 147, 1.0),
        S_FLAG => rgb(255, 159, 10, 1.0),
        s => find_list(s).map(|l| list_color(l.color)).unwrap_or(rgb(10, 132, 255, 1.0)),
    }
}

fn sub_text(r: &Rem) -> String {
    let sel = a().sel;
    let mut s = String::new();
    if r.due != 0 {
        s = due_text(r.due, true);
    }
    if r.repeat != 0 {
        s += &format!("  ↻ {}", tr(RN[r.repeat.clamp(0, 5) as usize]));
    }
    if sel < 0 && sel != S_DONE {
        if let Some(l) = find_list(r.list) {
            s = if s.is_empty() { l.name.clone() } else { format!("{s}  ·  {}", l.name) };
        }
    }
    if !r.notes.is_empty() {
        s = if s.is_empty() { r.notes.clone() } else { format!("{}  ·  {s}", r.notes) };
    }
    s
}

/// as linhas dos lembretes (iguais nos dois temas, mudam as medidas)
fn rows(x: f32, w_: f32, golden: bool, dark: bool, text_c: Cor, gray: Cor, sc_: Cor) {
    let mut ry = a().head + if golden { 2.0 } else { 0.0 } - a().scroll;
    for r in shown() {
        let sub = !r.notes.is_empty() || r.due != 0 || r.repeat != 0 || (a().sel < 0 && a().sel != S_DONE);
        let h = if golden {
            if sub {
                49.5
            } else {
                32.0
            }
        } else if sub {
            ROW2
        } else {
            ROW
        };
        let lc = if a().sel >= 0 { sc_ } else { find_list(r.list).map(|l| list_color(l.color)).unwrap_or(sc_) };
        let ind = if r.parent != 0 && find_rem(r.parent).is_some() { 30.0 } else { 0.0 };
        let cc = if golden { pt(x + 9.5 + ind, ry + 16.0) } else { pt(x + 10.0 + ind, ry + 20.0) };
        let (rad, dot, stroke) = if golden { (8.5, 5.5, 1.3) } else { (9.5, 6.5, 1.5) };
        if r.done {
            circle(cc, rad, lc, false, stroke);
            circle(cc, dot, lc, true, 1.5);
        } else {
            let c0 = if golden {
                if dark {
                    rgb(110, 110, 114, 1.0)
                } else {
                    rgb(190, 190, 195, 1.0)
                }
            } else if dark {
                rgb(99, 99, 102, 1.0)
            } else {
                rgb(199, 199, 204, 1.0)
            };
            circle(cc, rad, c0, false, stroke);
        }
        let title = if golden { rf(x + 30.0 + ind, ry + 4.0, w_ - 30.0, ry + 28.0) } else { rf(x + 30.0 + ind, ry + 8.0, w_ - 40.0, ry + 32.0) };
        if r.id != a().editing {
            text(if r.title.is_empty() { " " } else { &r.title }, tf(if golden { "rowg" } else { "row" }), title, if r.done { gray } else { text_c });
        }
        if r.flag {
            let fr = if golden { rf(w_ - 24.0, ry + 4.0, w_, ry + 28.0) } else { rf(w_ - 34.0, ry + 8.0, w_ - 10.0, ry + 32.0) };
            text("\u{E7C1}", tf("small"), fr, rgb(255, 159, 10, 1.0));
        }
        if sub {
            let late = r.due != 0 && r.due < now_min() && !r.done;
            let sr = if golden { rf(x + 30.0 + ind, ry + 26.0, w_ - 30.0, ry + 44.0) } else { rf(x + 30.0 + ind, ry + 30.0, w_ - 40.0, ry + 48.0) };
            text(&sub_text(&r), tf(if golden { "subg" } else { "sub" }), sr, if late { rgb(255, 69, 58, 1.0) } else { gray });
        }
        if !golden {
            fill(rf(x + 30.0, ry + h - 0.5, w_, ry + h), if dark { rgb(255, 255, 255, 0.08) } else { rgb(0, 0, 0, 0.08) }, 0.0);
        }
        a().rows.push(RowPos { id: r.id, top: ry, bottom: ry + h, circle: rf(cc.x - 12.0, cc.y - 12.0, cc.x + 12.0, cc.y + 12.0), title });
        ry += h;
    }
}

struct Tile {
    sel: i32,
    name: &'static str,
    glyph: &'static str,
}
const TILES: [Tile; 5] = [
    Tile { sel: S_TODAY, name: "Hoje", glyph: "\u{E787}" },
    Tile { sel: S_SCHED, name: "Agendados", glyph: "\u{E787}" },
    Tile { sel: S_ALL, name: "Todos", glyph: "\u{E8FD}" },
    Tile { sel: S_FLAG, name: "Sinalizados", glyph: "\u{E7C1}" },
    Tile { sel: S_DONE, name: "Concluídos", glyph: "\u{E73E}" },
];
fn tile_name(t: &Tile) -> String {
    if t.sel == S_ALL {
        tr_pick("Todos", "All")
    } else {
        tr(t.name)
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
    let dark = dark();
    let sz = size();
    let text_c = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let gray = if dark { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) };
    clear(if dark { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) });
    let sb = a().sb;
    let s0 = if a().hide_side { 0.0 } else { sb };
    if !a().hide_side {
        fill(rf(0.0, 0.0, sb, sz.height), if dark { rgb(43, 41, 40, 1.0) } else { rgb(237, 237, 236, 1.0) }, 0.0);
        fill(rf(sb - 0.5, 0.0, sb, sz.height), if dark { rgb(0, 0, 0, 0.5) } else { rgb(0, 0, 0, 0.08) }, 0.0);
        let nl = rf(271.0, 8.0, 307.0, 44.0);
        let tg = rf(315.0, 8.0, 351.0, 44.0);
        glass_button(nl, dark, false);
        glass_button(tg, dark, false);
        unsafe {
            let (cx, cy) = (289.0, 26.0);
            let r = app2d::rt();
            br().SetColor(&text_c);
            r.DrawRoundedRectangle(&rr(rf(cx - 8.0, cy - 7.0, cx + 7.0, cy + 7.0), 2.5, 2.5), br(), 1.4, None);
            r.DrawEllipse(&ell(pt(cx - 4.0, cy - 2.5), 1.2, 1.2), br(), 1.1, None);
            r.DrawLine(pt(cx - 1.5, cy - 2.5), pt(cx + 4.0, cy - 2.5), br(), 1.3, None);
            r.DrawEllipse(&ell(pt(cx - 4.0, cy + 2.5), 1.2, 1.2), br(), 1.1, None);
            r.DrawLine(pt(cx - 1.5, cy + 2.5), pt(cx + 2.0, cy + 2.5), br(), 1.3, None);
            circle(pt(cx + 6.0, cy + 5.5), 4.6, text_c, true, 1.5);
            br().SetColor(&if dark { rgb(60, 58, 57, 1.0) } else { rgb(245, 245, 245, 1.0) });
            r.DrawLine(pt(cx + 3.6, cy + 5.5), pt(cx + 8.4, cy + 5.5), br(), 1.3, None);
            r.DrawLine(pt(cx + 6.0, cy + 3.1), pt(cx + 6.0, cy + 7.9), br(), 1.3, None);
        }
        icon_sidebar(pt(333.0, 26.0), text_c);
        hit(3, 0, nl);
        hit(9, 0, tg);
        bar_button(nl);
        bar_button(tg);
        let cores: [(u32, u32); 5] = [(0x6EB6EB, 0x4A96DE), (0xEE8C8C, 0xE1696E), (0x737373, 0x505050), (0xF3BE8C, 0xE8A064), (0xA5AAAF, 0x82878E)];
        let cc = |c: u32| rgb(((c >> 16) & 255) as i32, ((c >> 8) & 255) as i32, (c & 255) as i32, 1.0);
        for (i, t) in TILES.iter().enumerate() {
            let x = if i % 2 == 1 { 186.5 } else { 17.5 };
            let y = 53.5 + (i / 2) as f32 * 66.0;
            let r = rf(x, y, x + 162.5, y + 59.0);
            unsafe {
                if let Some(lb) = linear(app2d::rt(), &[(0.0, cc(cores[i].0)), (1.0, cc(cores[i].1))], pt(r.left, r.top), pt(r.right, r.bottom)) {
                    app2d::rt().FillRoundedRectangle(&rr(r, 10.0, 10.0), &lb);
                }
            }
            if a().sel == t.sel {
                stroke_rect(rf(r.left + 1.0, r.top + 1.0, r.right - 1.0, r.bottom - 1.0), rgb(255, 255, 255, 0.85), 9.0, 2.0);
            }
            let w = rgb(255, 255, 255, 1.0);
            text(t.glyph, tf("icon"), rf(x + 8.0, y + 6.0, x + 32.0, y + 30.0), w);
            text(&count(t.sel).to_string(), tf("cardnumg"), rf(x, y + 6.0, x + 162.5 - 12.0, y + 32.0), w);
            text(&tile_name(t), tf("cardg"), rf(x + 10.0, y + 28.0, x + 158.0, y + 52.0), w);
            hit(1, t.sel, r);
        }
        let mut y = 53.5 + 3.0 * 66.0 + 12.0;
        text(&tr("Minhas Listas"), tf("headg"), rf(25.0, y, sb - 10.0, y + 22.0), gray);
        y += 26.0;
        for l in a().lists.clone() {
            let r = rf(13.0, y, sb - 6.0, y + 36.0);
            let on = a().sel == l.id;
            if on {
                fill(r, if dark { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.075) }, 10.0);
            }
            circle(pt(38.0, y + 18.0), 12.0, list_color(l.color), true, 1.5);
            for k in -1..=1 {
                let yy = y + 18.0 + k as f32 * 4.0;
                circle(pt(33.5, yy), 1.2, rgb(255, 255, 255, 1.0), true, 1.0);
                line(pt(36.0, yy), pt(43.5, yy), rgb(255, 255, 255, 1.0), 1.4);
            }
            text(&l.name, tf(if on { "listboldg" } else { "listg" }), rf(63.0, r.top, r.right - 40.0, r.bottom), text_c);
            text(&count(l.id).to_string(), tf("inforg"), rf(r.right - 60.0, r.top, r.right - 14.0, r.bottom), gray);
            hit(2, l.id, r);
            y += 36.0;
        }
        let add = rf(17.5, sz.height - 40.0, sb - 10.0, sz.height - 10.0);
        text(&format!("+  {}", tr("Adicionar Lista")), tf("infog"), add, gray);
        hit(3, 0, add);
    }
    let w_ = sz.width;
    if a().hide_side {
        // a faixa dos três botões (79 pt) só existe com eles à esquerda: com semaforos_direita=1 o botão volta à margem
        let lx = comum::semaforo::faixa_esq() + 5.0;
        let tg = rf(lx, 8.0, lx + 36.0, 44.0);
        glass_button(tg, dark, false);
        icon_sidebar(pt(lx + 18.0, 26.0), text_c);
        hit(9, 0, tg);
        bar_button(tg);
    }
    let d = recuo_dir();
    let srch = rf(w_ - CAMPO_BARRA_DIR - d - 224.5, 8.0, w_ - CAMPO_BARRA_DIR - d, 44.0);
    let grp = rf(srch.left - 7.0 - 110.0, 8.0, srch.left - 7.0, 44.0);
    glass_button(grp, dark, false);
    glass_field(srch, dark); // campo, não botão: não incha no toque
    bar_button(grp);
    bar_button(srch);
    {
        let (cx, cy) = (grp.left + 20.0, 27.0);
        for (p, q) in [
            ((-2.5, -3.0), (-6.0, -3.0)),
            ((-6.0, -3.0), (-6.0, 8.0)),
            ((-6.0, 8.0), (6.0, 8.0)),
            ((6.0, 8.0), (6.0, -3.0)),
            ((6.0, -3.0), (2.5, -3.0)),
            ((0.0, 3.0), (0.0, -9.0)),
            ((-3.5, -5.5), (0.0, -9.0)),
            ((0.0, -9.0), (3.5, -5.5)),
        ] {
            line(pt(cx + p.0, cy + p.1), pt(cx + q.0, cy + q.1), text_c, 1.4);
        }
        hit(10, 0, rf(grp.left + 2.0, 10.0, grp.left + 38.0, 42.0));
    }
    {
        let (cx, cy) = (grp.left + 55.0, 26.0);
        for k in 0..3 {
            let kf = k as f32;
            line(pt(cx - 7.0 + kf, cy - 4.0 + kf * 4.0), pt(cx + if k == 0 { 3.0 } else { 7.0 }, cy - 4.0 + kf * 4.0), text_c, 1.4);
        }
        circle(pt(cx + 6.5, cy - 5.0), 4.0, if a().show_done { sel_color() } else { text_c }, true, 1.5);
        hit(7, 0, rf(grp.left + 38.0, 10.0, grp.left + 72.0, 42.0));
    }
    {
        icon_plus(pt(grp.right - 20.0, 26.0), text_c, 7.0);
        if a().sel != S_DONE {
            hit(6, 0, rf(grp.right - 38.0, 10.0, grp.right - 2.0, 42.0));
        }
    }
    icon_search(pt(srch.left + 18.0, 26.0), gray, 1.0);
    let flt = a().filter.clone();
    text(&if flt.is_empty() { tr("Buscar") } else { flt.clone() }, tf("infog"), rf(srch.left + 32.0, 8.0, srch.right - 12.0, 44.0), if flt.is_empty() { gray } else { text_c });
    hit(11, 0, srch);
    let x = s0 + 17.0;
    let r_ = w_ - 15.5;
    let sc_ = sel_color();
    let n = shown().iter().filter(|r| !r.done || a().sel == S_DONE).count();
    text(&sel_name(), tf("titleg"), rf(x, 58.0, r_ - 90.0, 99.0), sc_);
    text(&n.to_string(), tf("titlerg"), rf(r_ - 90.0, 58.0, r_, 99.0), sc_);
    if a().sel >= 0 {
        let sel = a().sel;
        let done = a().rems.iter().filter(|r| r.list == sel && r.done).count();
        let s = cf!(tr("%d Concluídos"), done);
        let w1 = text_w(tf("infog"), &s);
        text(&s, tf("infog"), rf(x, 115.0, x + w1 + 4.0, 136.0), gray);
        if done > 0 {
            text("•", tf("infog"), rf(x + w1 + 8.0, 115.0, x + w1 + 20.0, 136.0), gray);
            let limpar = tr("Limpar");
            let clr = rf(x + w1 + 22.0, 115.0, x + w1 + 22.0 + text_w(tf("infog"), &limpar) + 4.0, 136.0);
            text(&limpar, tf("infog"), clr, rgb(10, 132, 255, 1.0));
            hit(12, 0, clr);
        }
        let sh = if a().show_done { tr("Ocultar") } else { tr("Mostrar") };
        let shr = rf(r_ - text_w(tf("infog"), &sh) - 4.0, 115.0, r_, 136.0);
        text(&sh, tf("inforg"), shr, rgb(10, 132, 255, 1.0));
        hit(7, 0, shr);
    }
    fill(rf(x, 141.5, r_ + 3.0, 142.0), if dark { rgb(255, 255, 255, 0.12) } else { rgb(0, 0, 0, 0.12) }, 0.0);
    push_clip(rf(s0, a().head, sz.width, sz.height));
    rows(x, r_, true, dark, text_c, gray, sc_);
    if a().rows.is_empty() && a().editing < 0 {
        let t = if a().sel == S_DONE { tr("Nenhum Lembrete Concluído") } else { tr("Nenhum Lembrete") };
        text(&t, tf("center17"), rf(s0, a().head, sz.width, sz.height * 0.7), gray);
    }
    pop_clip();
}

fn paint() {
    // wm_paint ainda valida a região com BeginPaint/EndPaint. Desenhar no
    // alvo minimizado fazia a memória crescer a cada atualização de 20 s.
    if unsafe { IsIconic(wnd()).as_bool() } || !begin_paint() {
        return;
    }
    a().hits.clear();
    a().rows.clear();
    if bar() > 0.0 {
        paint_golden();
        end_paint();
        return;
    }
    let dark = dark();
    let sz = size();
    let text_c = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let gray = if dark { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) };
    clear(if dark { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) });
    let sb = a().sb;
    fill(rf(0.0, 0.0, sb, sz.height), sidebar_color(), 0.0);
    fill(rf(sb - 1.0, 0.0, sb, sz.height), if dark { rgb(0, 0, 0, 0.5) } else { rgb(0, 0, 0, 0.08) }, 0.0);
    let tcol = [rgb(10, 132, 255, 1.0), rgb(255, 69, 58, 1.0), if dark { rgb(99, 99, 102, 1.0) } else { rgb(60, 60, 67, 1.0) }, rgb(255, 159, 10, 1.0), rgb(142, 142, 147, 1.0)];
    let tw = (sb - 30.0) / 2.0;
    let th = 62.0;
    let w = rgb(255, 255, 255, 1.0);
    for (i, t) in TILES.iter().enumerate() {
        let x = 10.0 + (i % 2) as f32 * (tw + 10.0);
        let y = 14.0 + (i / 2) as f32 * (th + 10.0);
        let r = rf(x, y, x + tw, y + th);
        let on = a().sel == t.sel;
        if comum::tema::vidro() {
            let mut c = tcol[i];
            if on {
                c.r *= 0.85;
                c.g *= 0.85;
                c.b *= 0.85;
            }
            fill(r, c, 12.0);
            text(t.glyph, tf("icon"), rf(x + 6.0, y + 6.0, x + 30.0, y + 30.0), w);
            text(&count(t.sel).to_string(), tf("tilenum"), rf(x, y + 4.0, x + tw - 10.0, y + 32.0), w);
            text(&tile_name(t), tf("tile"), rf(x + 10.0, y + 36.0, x + tw - 6.0, y + th - 4.0), w);
            hit(1, t.sel, r);
            continue;
        }
        fill(r, if on { tcol[i] } else if dark { rgb(58, 58, 60, 1.0) } else { w }, 10.0);
        circle(pt(x + 18.0, y + 18.0), 12.0, if on { w } else { tcol[i] }, true, 1.5);
        text(t.glyph, tf("icon"), rf(x + 6.0, y + 6.0, x + 30.0, y + 30.0), if on { tcol[i] } else { w });
        text(&count(t.sel).to_string(), tf("tilenum"), rf(x, y + 4.0, x + tw - 10.0, y + 32.0), if on { w } else { text_c });
        text(&tile_name(t), tf("tile"), rf(x + 10.0, y + 36.0, x + tw - 6.0, y + th - 4.0), if on { w } else { gray });
        hit(1, t.sel, r);
    }
    let mut y = 14.0 + 3.0 * (th + 10.0) + 6.0;
    text(&tr("Minhas Listas"), tf("head"), rf(16.0, y, sb - 10.0, y + 22.0), gray);
    y += 26.0;
    for l in a().lists.clone() {
        let r = rf(8.0, y, sb - 8.0, y + 34.0);
        if a().sel == l.id {
            fill(r, if dark { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.07) }, 7.0);
        }
        circle(pt(r.left + 20.0, (r.top + r.bottom) / 2.0), 12.0, list_color(l.color), true, 1.5);
        text("\u{E8FD}", tf("small"), rf(r.left + 8.0, r.top, r.left + 32.0, r.bottom), w);
        text(&l.name, tf("side"), rf(r.left + 40.0, r.top, r.right - 36.0, r.bottom), text_c);
        text(&count(l.id).to_string(), tf("side"), rf(r.right - 34.0, r.top, r.right - 10.0, r.bottom), gray);
        hit(2, l.id, r);
        y += 36.0;
    }
    let add = rf(10.0, sz.height - 40.0, sb - 10.0, sz.height - 10.0);
    text(&format!("⊕  {}", tr("Adicionar Lista")), tf("side"), add, gray);
    hit(3, 0, add);
    let x = sb + PADX;
    let w_ = sz.width - PADX;
    let sc_ = sel_color();
    text(&sel_name(), tf("big"), rf(x, 18.0, w_ - 120.0, 58.0), sc_);
    let n = shown().iter().filter(|r| !r.done || a().sel == S_DONE).count();
    text(&n.to_string(), tf("bigr"), rf(w_ - 110.0, 18.0, w_ - 6.0, 58.0), sc_);
    let plus = rf(w_ - 150.0, 14.0, w_ - 122.0, 42.0);
    let eye = rf(w_ - 186.0, 14.0, w_ - 158.0, 42.0);
    if a().sel != S_DONE {
        text("\u{E710}", tf("icon"), plus, gray);
        hit(6, 0, plus);
    }
    if a().sel >= 0 {
        text(if a().show_done { "\u{E7B3}" } else { "\u{ED1A}" }, tf("icon"), eye, if a().show_done { sc_ } else { gray });
        hit(7, 0, eye);
    }
    push_clip(rf(sb, a().head, sz.width, sz.height));
    rows(x, w_, false, dark, text_c, gray, sc_);
    if a().rows.is_empty() && a().editing < 0 {
        let t = if a().sel == S_DONE { tr("Nenhum Lembrete Concluído") } else { tr("Nenhum Lembrete") };
        text(&t, tf("row"), rf(sb, a().head, sz.width, sz.height * 0.7), gray);
    }
    pop_clip();
    end_paint();
}

// ---- edição
fn edit(id: i32) {
    let Some(rp) = a().rows.iter().find(|r| r.id == id).copied() else { return };
    a().editing = id;
    let t0 = find_rem(id).map(|r| r.title.clone()).unwrap_or_default();
    field_open(rp.title, &t0, 14.0, false, move |t, key| {
        a().editing = -1;
        if find_rem(id).is_none() {
            return;
        }
        let s = t.trim_end_matches(' ').to_string();
        if s.is_empty() {
            a().rems.retain(|x| x.id != id);
            save();
            return;
        }
        find_rem(id).unwrap().title = s;
        if key == VK_TAB.0 as i32 && find_rem(id).unwrap().parent == 0 {
            let mut prev = 0;
            for rp in a().rows.clone() {
                if rp.id == id {
                    break;
                }
                if let Some(x) = find_rem(rp.id) {
                    if x.parent == 0 {
                        prev = x.id;
                    }
                }
            }
            let has_kids = a().rems.iter().any(|x| x.parent == id);
            if prev != 0 && !has_kids {
                let pl = find_rem(prev).map(|p| p.list);
                let r = find_rem(id).unwrap();
                r.parent = prev;
                if let Some(pl) = pl {
                    r.list = pl;
                }
            }
        }
        save();
        if key == VK_RETURN.0 as i32 {
            post(wnd(), WM_APP + 10, find_rem(id).unwrap().parent as usize, 0);
        }
    });
    invalidate();
}
fn new_reminder(parent: i32) {
    if a().sel == S_DONE {
        return;
    }
    let sel = a().sel;
    let mut r = Rem { id: a().next_id, list: if sel >= 0 { sel } else { a().lists[0].id }, flag: sel == S_FLAG, ..Default::default() };
    a().next_id += 1;
    if parent != 0 {
        if let Some(p) = find_rem(parent) {
            r.parent = parent;
            r.list = p.list;
        }
    }
    if sel == S_TODAY || sel == S_SCHED {
        let mut st = local_now();
        st.wHour = 9;
        st.wMinute = 0;
        let mut m = to_min(&st);
        if m < now_min() {
            m = now_min() + 60;
        }
        r.due = m;
    }
    let id = r.id;
    a().rems.push(r);
    paint();
    let sz = size();
    if let Some(last) = a().rows.last().copied() {
        if last.bottom > sz.height {
            a().scroll += last.bottom - sz.height + 10.0;
            paint();
        }
    }
    edit(id);
}
fn set_due(id: i32, opt: i32) {
    let mut st = local_now();
    st.wSecond = 0;
    let now = now_min();
    let today = day_start(now);
    let r = find_rem(id).unwrap();
    match opt {
        1 => r.due = now + 60,
        2 => {
            st.wHour = 18;
            st.wMinute = 0;
            r.due = to_min(&st);
            if r.due < now {
                r.due = now + 60;
            }
        }
        3 => r.due = to_min(&SYSTEMTIME { wHour: 9, ..local_days(today, 1) }),
        4 | 5 => {
            let alvo = if opt == 4 { 6 } else { 1 };
            let mut add = (alvo - st.wDayOfWeek as i64 + 7) % 7;
            if add == 0 {
                add = 7;
            }
            r.due = to_min(&SYSTEMTIME { wHour: 9, ..local_days(today, add) });
        }
        _ => r.due = 0,
    }
    atualizar_dia_repeticao(r);
    save();
}
fn atualizar_dia_repeticao(r: &mut Rem) {
    r.dia = if matches!(r.repeat, 4 | 5) && r.due != 0 { from_min(r.due).wDay } else { 0 };
}
fn repeat_days(due: i64, days: i64) -> i64 {
    let next = to_min(&local_days(due, days));
    if next > due { next } else { due + days * 1440 }
}
fn advance(r: &mut Rem) {
    let now = now_min();
    loop {
        match r.repeat {
            1 => r.due = repeat_days(r.due, 1),
            2 => loop {
                r.due = repeat_days(r.due, 1);
                let d = from_min(r.due).wDayOfWeek;
                if d != 0 && d != 6 {
                    break;
                }
            },
            3 => r.due = repeat_days(r.due, 7),
            4 | 5 => {
                let mut s = from_min(r.due);
                // ancora no dia escolhido: sem ele, 31/jan -> 28/fev -> 28/mar
                if !(1..=31).contains(&r.dia) {
                    r.dia = s.wDay;
                }
                if !(1..=31).contains(&r.dia) {
                    return;
                }
                (s.wYear, s.wMonth, s.wDay) = repeat::add_months(s.wYear, s.wMonth, r.dia, if r.repeat == 4 { 1 } else { 12 });
                let next = to_min(&s);
                if next <= r.due {
                    return;
                }
                r.due = next;
            }
            _ => return,
        }
        if r.due >= now {
            break;
        }
    }
}
#[cfg(test)]
mod repeat_tests {
    use super::*;

    #[test]
    fn advance_month_end() {
        let year = local_now().wYear + 1;
        let start = SYSTEMTIME { wYear: year, wMonth: 1, wDay: 31, wHour: 12, wMinute: 30, ..Default::default() };
        let mut r = Rem { due: to_min(&start), repeat: 4, ..Default::default() };
        advance(&mut r);
        let next = from_min(r.due);
        let expected = repeat::add_months(year, 1, 31, 1);
        assert_eq!((next.wYear, next.wMonth, next.wDay), expected);
        assert_eq!((next.wHour, next.wMinute), (12, 30));
    }

    #[test]
    fn advance_monthly_keeps_the_original_day() {
        let start = SYSTEMTIME { wYear: local_now().wYear + 1, wMonth: 1, wDay: 31, wHour: 12, ..Default::default() };
        let mut r = Rem { due: to_min(&start), repeat: 4, ..Default::default() };
        advance(&mut r); // 28/fev (fevereiro não tem 31)
        advance(&mut r); // com o dia guardado volta para 31, não fica no 28
        let s = from_min(r.due);
        assert_eq!((s.wMonth, s.wDay), (3, 31));
    }

    #[test]
    fn advance_leap_day() {
        let mut year = local_now().wYear + 1;
        while repeat::add_months(year, 1, 31, 1).2 != 29 {
            year += 1;
        }
        let start = SYSTEMTIME { wYear: year, wMonth: 2, wDay: 29, wHour: 12, wMinute: 30, ..Default::default() };
        let mut r = Rem { due: to_min(&start), repeat: 5, ..Default::default() };
        advance(&mut r);
        let next = from_min(r.due);
        assert_eq!((next.wYear, next.wMonth, next.wDay), (year + 1, 2, 28));
        assert_eq!((next.wHour, next.wMinute), (12, 30));
    }
}

fn complete(id: i32) {
    let r = find_rem(id).unwrap();
    if !r.done && r.repeat != 0 && r.due != 0 {
        advance(r);
        save();
        return;
    }
    r.done = !r.done;
    r.done_at = if r.done { min_now() } else { 0 };
    save();
}

// "Escolher Data e Hora…": dois seletores do Windows numa janelinha
static PICK: Global<i32> = Global::new(0);
extern "system" fn pick_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_COMMAND && (loword(w_.0) == IDOK.0 as u32 || loword(w_.0) == IDCANCEL.0 as u32) {
            *PICK.get() = loword(w_.0) as i32;
            let _ = DestroyWindow(h);
            return LRESULT(0);
        }
        if m == WM_CLOSE {
            *PICK.get() = IDCANCEL.0;
            let _ = DestroyWindow(h);
            return LRESULT(0);
        }
        DefWindowProcW(h, m, w_, l)
    }
}
fn pick_date_time(io: &mut i64) -> bool {
    unsafe {
        let ic = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_DATE_CLASSES };
        let _ = InitCommonControlsEx(&ic);
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        static REG: Global<bool> = Global::new(false);
        if !*REG.get() {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(pick_proc),
                hInstance: hi,
                lpszClassName: w!("LembretesData"),
                hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut c_void),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&wc);
            *REG.get() = true;
        }
        let s_ = sc();
        let sz = |v: i32| (v as f32 * s_).round() as i32;
        let mut wr = RECT::default();
        let _ = GetWindowRect(wnd(), &mut wr);
        let mut want = RECT { left: 0, top: 0, right: sz(300), bottom: sz(156) };
        let _ = AdjustWindowRectExForDpi(&mut want, WS_CAPTION | WS_SYSMENU, false, WINDOW_EX_STYLE(0), GetDpiForWindow(wnd()));
        let (ww, hh) = (want.right - want.left, want.bottom - want.top);
        let tit = wz(&tr("Data e Hora"));
        let Ok(d) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("LembretesData"), pc(&tit), WS_CAPTION | WS_SYSMENU | WS_POPUP | WS_VISIBLE, (wr.left + wr.right - ww) / 2, (wr.top + wr.bottom - hh) / 2, ww, hh, wnd(), None, hi, None) else {
            return false;
        };
        let mut nm = NONCLIENTMETRICSW { cbSize: std::mem::size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
        let _ = SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS.0, nm.cbSize, Some(&mut nm as *mut _ as *mut c_void), 0, GetDpiForWindow(wnd()));
        let font = CreateFontIndirectW(&nm.lfMessageFont);
        let st_ = |s: u32| WINDOW_STYLE(s);
        let date = CreateWindowExW(WINDOW_EX_STYLE(0), DATETIMEPICK_CLASSW, w!(""), WS_CHILD | WS_VISIBLE | WS_TABSTOP | st_(DTS_LONGDATEFORMAT), sz(16), sz(16), sz(268), sz(28), d, None, hi, None).unwrap_or_default();
        let tim = CreateWindowExW(WINDOW_EX_STYLE(0), DATETIMEPICK_CLASSW, w!(""), WS_CHILD | WS_VISIBLE | WS_TABSTOP | st_(DTS_TIMEFORMAT | DTS_UPDOWN), sz(16), sz(54), sz(268), sz(28), d, None, hi, None).unwrap_or_default();
        let ok = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), w!("OK"), WS_CHILD | WS_VISIBLE | WS_TABSTOP | st_(BS_DEFPUSHBUTTON as u32), sz(196), sz(104), sz(88), sz(32), d, HMENU(IDOK.0 as isize as *mut c_void), hi, None).unwrap_or_default();
        let ct = wz(&tr("Cancelar"));
        let cancel = CreateWindowExW(WINDOW_EX_STYLE(0), w!("BUTTON"), pc(&ct), WS_CHILD | WS_VISIBLE | WS_TABSTOP, sz(100), sz(104), sz(88), sz(32), d, HMENU(IDCANCEL.0 as isize as *mut c_void), hi, None).unwrap_or_default();
        for c in [date, tim, ok, cancel] {
            SendMessageW(c, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
        }
        let fmt_ = wz("HH':'mm");
        SendMessageW(tim, DTM_SETFORMATW, WPARAM(0), LPARAM(fmt_.as_ptr() as isize));
        let st = if *io != 0 { from_min(*io) } else { from_min(day_start(now_min()) + 24 * 60 + 9 * 60) };
        SendMessageW(date, DTM_SETSYSTEMTIME, WPARAM(GDT_VALID.0 as usize), LPARAM(&st as *const _ as isize));
        SendMessageW(tim, DTM_SETSYSTEMTIME, WPARAM(GDT_VALID.0 as usize), LPARAM(&st as *const _ as isize));
        let _ = EnableWindow(wnd(), false);
        *PICK.get() = 0;
        let mut msg = MSG::default();
        let (mut a_, mut b_) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        let ler = |a_: &mut SYSTEMTIME, b_: &mut SYSTEMTIME| {
            SendMessageW(date, DTM_GETSYSTEMTIME, WPARAM(0), LPARAM(a_ as *mut _ as isize));
            SendMessageW(tim, DTM_GETSYSTEMTIME, WPARAM(0), LPARAM(b_ as *mut _ as isize));
        };
        while IsWindow(d).as_bool() && GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.message == WM_KEYDOWN && msg.wParam.0 == VK_RETURN.0 as usize && IsChild(d, msg.hwnd).as_bool() {
                *PICK.get() = IDOK.0;
                ler(&mut a_, &mut b_);
                let _ = DestroyWindow(d);
                break;
            }
            if msg.message == WM_KEYDOWN && msg.wParam.0 == VK_ESCAPE.0 as usize {
                *PICK.get() = IDCANCEL.0;
                let _ = DestroyWindow(d);
                break;
            }
            if *PICK.get() == 0 && IsWindow(d).as_bool() {
                ler(&mut a_, &mut b_);
            }
            if !IsDialogMessageW(d, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = EnableWindow(wnd(), true);
        let _ = SetForegroundWindow(wnd());
        let _ = DeleteObject(font);
        if *PICK.get() != IDOK.0 {
            return false;
        }
        a_.wHour = b_.wHour;
        a_.wMinute = b_.wMinute;
        *io = to_min(&a_);
        true
    }
}

fn row_menu(id: i32, scr: POINT) {
    let Some(r) = find_rem(id).cloned() else { return };
    unsafe {
        let (Ok(m), Ok(due), Ok(mv), Ok(rep)) = (CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu(), CreatePopupMenu()) else { return };
        let ck = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        append_menu(due, MF_STRING, 101, &tr("Daqui a 1 Hora"));
        append_menu(due, MF_STRING, 102, &tr("Hoje à Noite (18:00)"));
        append_menu(due, MF_STRING, 103, &tr("Amanhã (9:00)"));
        append_menu(due, MF_STRING, 104, &tr("Este Fim de Semana"));
        append_menu(due, MF_STRING, 105, &tr("Próxima Semana"));
        let _ = AppendMenuW(due, MF_SEPARATOR, 0, PCWSTR::null());
        append_menu(due, MF_STRING, 106, &tr("Escolher Data e Hora…"));
        append_menu(due, MF_STRING | if r.due != 0 { MF_ENABLED } else { MF_GRAYED }, 100, &tr("Remover Data"));
        let rn = ["Nunca", "Diariamente", "Dias de Semana", "Semanalmente", "Mensalmente", "Anualmente"];
        for (i, t) in rn.iter().enumerate() {
            append_menu(rep, MF_STRING | ck(r.repeat == i as i32), 400 + i, &tr(t));
        }
        for l in &a().lists {
            append_menu(mv, MF_STRING | ck(l.id == r.list), 300 + l.id as usize, &l.name);
        }
        append_menu(m, MF_POPUP, due.0 as usize, &tr("Data"));
        append_menu(m, MF_POPUP, rep.0 as usize, &tr("Repetir"));
        append_menu(m, MF_STRING, 201, &if r.flag { tr("Remover Sinalizador") } else { tr("Sinalizar") });
        append_menu(m, MF_STRING, 204, &tr("Editar Notas…"));
        append_menu(m, MF_POPUP, mv.0 as usize, &tr("Mover para"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        if r.parent == 0 {
            append_menu(m, MF_STRING, 205, &tr("Adicionar Subtarefa"));
        } else {
            append_menu(m, MF_STRING, 207, &tr("Deixar de Ser Subtarefa"));
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        append_menu(m, MF_STRING, 202, &if r.done { tr("Marcar como Não Concluído") } else { tr("Marcar como Concluído") });
        append_menu(m, MF_STRING, 203, &tr("Apagar"));
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(m);
        match c {
            100..=105 => set_due(id, c - 100),
            106 => {
                let mut d = r.due;
                if pick_date_time(&mut d) {
                    let rem = find_rem(id).unwrap();
                    if rem.due != d {
                        rem.due = d;
                        atualizar_dia_repeticao(rem);
                    }
                    save();
                }
            }
            400..=405 => {
                let r = find_rem(id).unwrap();
                if r.repeat != c - 400 {
                    r.repeat = c - 400;
                    atualizar_dia_repeticao(r);
                }
                if c > 400 && r.due == 0 {
                    set_due(id, 3);
                }
                save();
            }
            205 => {
                invalidate();
                new_reminder(id);
                return;
            }
            207 => {
                find_rem(id).unwrap().parent = 0;
                save();
            }
            201 => {
                find_rem(id).unwrap().flag = !r.flag;
                save();
            }
            202 => {
                complete(id);
                find_rem(id).unwrap().done_at = 0;
            }
            203 => {
                a().rems.retain(|x| x.id != id && x.parent != id);
                save();
            }
            204 => {
                if let Some(rp) = a().rows.iter().find(|x| x.id == id).copied() {
                    a().editing = -2;
                    field_open(rf(rp.title.left, rp.title.top + 22.0, rp.title.right, rp.title.bottom + 22.0), &r.notes, 12.0, false, move |t, _| {
                        a().editing = -1;
                        if let Some(x) = find_rem(id) {
                            x.notes = t;
                            save();
                        }
                    });
                }
            }
            x if x >= 300 => {
                find_rem(id).unwrap().list = x - 300;
                save();
            }
            _ => {}
        }
        invalidate();
    }
}
fn rename_list_field(id: i32, nome: &str) {
    if let Some(h) = a().hits.iter().find(|h| h.kind == 2 && h.arg == id).copied() {
        field_open(rf(h.r.left + 40.0, h.r.top, h.r.right - 36.0, h.r.bottom), nome, 13.0, false, move |t, _| {
            if let Some(x) = find_list(id) {
                if !t.is_empty() {
                    x.name = t;
                }
                save();
            }
        });
    }
}
fn new_list() {
    let l = List { id: a().next_id, name: tr("Nova Lista"), color: (a().lists.len() % 10) as i32 };
    a().next_id += 1;
    a().sel = l.id;
    a().lists.push(l.clone());
    save();
    paint();
    rename_list_field(l.id, &l.name);
}
fn list_menu(id: i32, scr: POINT) {
    let Some(l) = find_list(id).cloned() else { return };
    unsafe {
        let (Ok(m), Ok(colm)) = (CreatePopupMenu(), CreatePopupMenu()) else { return };
        for i in 0..10 {
            append_menu(colm, MF_STRING | if l.color == i as i32 { MF_CHECKED } else { MF_UNCHECKED }, 100 + i, &tr(COLOR_NAMES[i]));
        }
        append_menu(m, MF_STRING, 1, &tr("Renomear"));
        append_menu(m, MF_POPUP, colm.0 as usize, &tr("Cor"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        append_menu(m, MF_STRING | if a().lists.len() > 1 { MF_ENABLED } else { MF_GRAYED }, 2, &tr("Apagar Lista"));
        let c = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(m);
        if c >= 100 {
            find_list(id).unwrap().color = c - 100;
            save();
        } else if c == 2 {
            let n = a().rems.iter().filter(|r| r.list == id).count();
            if message_box(&cf!(tr("Apagar a lista “%ls” e os %d lembretes dela?"), l.name.as_str(), n), &tr("Lembretes"), MB_OKCANCEL | MB_ICONWARNING) == IDOK {
                a().rems.retain(|x| x.list != id);
                a().lists.retain(|x| x.id != id);
                a().sel = a().lists[0].id;
                save();
            }
        } else if c == 1 {
            rename_list_field(id, &l.name);
        }
        invalidate();
    }
}

extern "system" fn limpa_done(hw: HWND, _: u32, id: usize, _: u32) {
    unsafe {
        let _ = KillTimer(hw, id);
    }
    for x in a().rems.iter_mut() {
        x.done_at = 0;
    }
    invalidate();
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                if w_.0 != SIZE_MINIMIZED as usize {
                    on_size(l);
                }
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
            WM_CTLCOLOREDIT => return field_colors(HDC(w_.0 as *mut _), if dark() { colorref(30, 30, 30) } else { colorref(255, 255, 255) }),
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
            x if x == WM_APP + 10 => {
                new_reminder(w_.0 as i32);
                return LRESULT(0);
            }
            WM_TIMER => {
                if w_.0 == 1 {
                    let mt = std::fs::metadata(&a().file).and_then(|m| m.modified()).ok();
                    if app2d::s().field.h.0.is_null() && !SAVE_FAILED.with(|flag| flag.get())
                        && mt.is_some() && mt != a().last_write && load(false)
                    {
                        a().last_write = mt;
                    }
                    // Continue lendo o arquivo mesmo minimizado. Ao restaurar,
                    // on_size invalida a janela com as dimensões atuais.
                    if !IsIconic(h).as_bool() {
                        invalidate();
                    }
                }
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let max_s = a().rows.last().map(|r| (r.bottom + a().scroll - size().height + 20.0).max(0.0)).unwrap_or(0.0);
                // rolagem com mola e elástico (Animações líquidas); desligado, na hora como antes
                comum::liquido::rolar_campo(&mut a().scroll, -wheel_delta(w_) / 120.0 * 60.0, max_s, h);
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                invalidate();
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_RBUTTONUP => {
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                let right = m == WM_RBUTTONUP;
                let scr = to_screen(h, get_x_lparam(l), get_y_lparam(l));
                for ht in a().hits.clone() {
                    if !in_rect(&ht.r, x, y) {
                        continue;
                    }
                    match ht.kind {
                        1 => {
                            a().sel = ht.arg;
                            a().scroll = 0.0;
                        }
                        2 => {
                            if right {
                                list_menu(ht.arg, scr);
                                return LRESULT(0);
                            }
                            a().sel = ht.arg;
                            a().scroll = 0.0;
                        }
                        3 => {
                            new_list();
                            return LRESULT(0);
                        }
                        6 => {
                            new_reminder(0);
                            return LRESULT(0);
                        }
                        7 => a().show_done = !a().show_done,
                        9 => a().hide_side = !a().hide_side,
                        12 => {
                            let list = a().sel;
                            a().rems.retain(|r| !(r.list == list && r.done));
                            save();
                        }
                        10 => {
                            let mut s = sel_name() + "\r\n";
                            for r in shown() {
                                s += &format!("{}{}\r\n", if r.done { "☑ " } else { "☐ " }, r.title);
                            }
                            clipboard_set_text(h, &s);
                        }
                        11 => {
                            let f0 = a().filter.clone();
                            field_open(rf(ht.r.left + 32.0, ht.r.top + 8.0, ht.r.right - 12.0, ht.r.bottom - 8.0), &f0, 13.0, false, |q, key| {
                                a().filter = if key == VK_ESCAPE.0 as i32 { String::new() } else { q };
                                a().scroll = 0.0;
                                invalidate();
                            });
                            return LRESULT(0);
                        }
                        _ => {}
                    }
                    invalidate();
                    return LRESULT(0);
                }
                let limite = if bar() > 0.0 && a().hide_side { 0.0 } else { a().sb };
                for rp in a().rows.clone() {
                    if !(x > limite && y >= rp.top && y < rp.bottom && y >= a().head) {
                        continue;
                    }
                    if find_rem(rp.id).is_none() {
                        return LRESULT(0);
                    }
                    if right {
                        row_menu(rp.id, scr);
                        return LRESULT(0);
                    }
                    if in_rect(&rp.circle, x, y) {
                        complete(rp.id);
                        SetTimer(h, 2, 1600, Some(limpa_done));
                    } else {
                        edit(rp.id);
                    }
                    invalidate();
                    return LRESULT(0);
                }
                if !right && x > limite && y > a().head {
                    new_reminder(0);
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let ctrl = key_down(VK_CONTROL.0);
                if ctrl && w_.0 == 'N' as usize {
                    if key_down(VK_SHIFT.0) {
                        new_list();
                    } else {
                        new_reminder(0);
                    }
                } else if ctrl && w_.0 == 'W' as usize {
                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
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
    *A.get() = Some(App { sb: 250.0, head: 76.0, next_id: 1, editing: -1, file: data_path("lembretes.txt"), ..Default::default() });
    if let Some(p) = arg_valor("--dados") {
        a().file = p.into();
    }
    if !load(true) {
        message_box(&tr("Não foi possível abrir o arquivo."), &tr("Lembretes"), MB_OK | MB_ICONERROR);
        return;
    }
    a().sel = a().lists[0].id;
    if a().rems.iter().any(|r| !r.done && is_today(r)) {
        a().sel = S_TODAY;
    }
    if let Some(s) = arg_valor("--lista") {
        a().sel = s.parse().unwrap_or(a().sel);
    }
    let ic = icon_family();
    use DWRITE_TEXT_ALIGNMENT_CENTER as C;
    use DWRITE_TEXT_ALIGNMENT_LEADING as L;
    use DWRITE_TEXT_ALIGNMENT_TRAILING as T;
    let f = |s: f32, w_: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, fam: Option<&str>| fmt_full(s, w_, al, false, fam);
    let n = DWRITE_FONT_WEIGHT_NORMAL;
    let b = DWRITE_FONT_WEIGHT_BOLD;
    let sb_ = DWRITE_FONT_WEIGHT_SEMI_BOLD;
    let t = &mut a().tf;
    for (k, v) in [
        ("big", f(28.0, b, L, None)),
        ("bigr", f(28.0, b, T, None)),
        ("row", f(14.0, n, L, None)),
        ("sub", f(12.0, n, L, None)),
        ("side", f(13.0, n, L, None)),
        ("head", f(12.0, sb_, L, None)),
        ("tile", f(13.0, sb_, L, None)),
        ("tilenum", f(22.0, b, T, None)),
        ("icon", f(14.0, n, C, Some(&ic))),
        ("small", f(11.0, n, C, Some(&ic))),
        ("cardg", f(15.0, b, L, None)),
        ("cardnumg", f(18.0, b, T, None)),
        ("titleg", f(31.0, b, L, None)),
        ("titlerg", f(31.0, n, T, None)),
        ("rowg", f(15.0, n, L, None)),
        ("subg", f(13.0, n, L, None)),
        ("listg", f(15.0, n, L, None)),
        ("listboldg", f(15.0, b, L, None)),
        ("headg", f(13.0, sb_, L, None)),
        ("infog", f(15.0, n, L, None)),
        ("inforg", f(15.0, n, T, None)),
        ("center17", f(17.0, n, C, None)),
    ] {
        t.insert(k, v);
    }
    set_bar_wanted(52.0);
    let aq = comum::tema::vidro(); // Tahoe e Golden Gate: o desenho novo (barra unificada)
    if aq {
        a().sb = 358.0;
        a().head = 143.0;
    }
    let Some(h) = create_main("LembretesJanela", &tr("Lembretes"), proc_, 900, if aq { 708 } else { 620 }) else { std::process::exit(1) };
    unsafe {
        SetTimer(h, 1, 20000, None);
    }
    show(h, SW_SHOWNORMAL);
    std::process::exit(run());
}
