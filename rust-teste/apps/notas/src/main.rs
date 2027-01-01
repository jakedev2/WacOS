//! Notas (src\notas\main.cpp): o app Notas do macOS. Três painéis: barra lateral com as pastas do iCloud e No Meu Mac,
//! lista de notas agrupada por data (ou galeria) e o editor de texto rico (editor.rs). Notas Matemáticas, fixar,
//! Apagadas Recentemente, arrastar notas para pastas, busca, painel Aa, tabelas, anexos, folha de desenho e as
//! Ferramentas de Escrita (locais e com a IA da Siri). Dados em %APPDATA%\Shell\Notas (dados.rs).
//! Desenha como no C++: Direct2D sobre DirectComposition (comum::tahoe), o acrílico do DWM atrás da barra lateral e a
//! sombra própria; na foto (--captura) numa superfície fora da tela, com a lateral na cor do acrílico.
//!   WacOSNotes.exe [--dados=<pasta>] [--captura=<arquivo.png> --escuro|--claro --tamanho=LxA --pasta=<id> --nota=<n>
//!                   --galeria --aa --foco-lista --acoes=a;b --larguras=L,M --sem-lateral --busca=x] [--nota-rapida]
#![windows_subsystem = "windows"]

mod dados;
mod editor;

use std::ffi::c_void;
use std::rc::Rc;

use comum::app2d::{self, d2d, dw};
use comum::campo::TextField;
use comum::ctxmenu::{self, Item};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::SystemInformation::GetTickCount64;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::System::Time::*;
use comum::windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::Ime::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use dados::*;

const TOOLBAR_H: f32 = 52.0;
const TOOL_CY: f32 = 26.0;
const SIDE_ROW_H: f32 = 28.0;
const SIDE_HDR_H: f32 = 30.0;
const SIDE_MIN: f32 = 160.0;
const SIDE_MAX: f32 = 340.0;
const LIST_MIN: f32 = 200.0;
const LIST_MAX: f32 = 480.0;
const EDITOR_MIN: f32 = 300.0;
const T_BLINK: usize = 1;
const T_SAVE: usize = 2;
const T_FRONT: usize = 3;
const T_IA: usize = 4;
const T_RELER: usize = 5;
const WM_APP_IA: u32 = WM_APP + 8;
const WM_APP_TRAZER: u32 = WM_APP + 7;
const CARD_W: f32 = 168.0;
const CARD_H: f32 = 126.0;
const CARD_GAP: f32 = 22.0;
const CARD_TEXT: f32 = 46.0;
const SK_PEN: f32 = 3.0;

#[derive(Clone, Copy, PartialEq)]
enum Focus {
    Side,
    List,
    Editor,
    Search,
    Rename,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum B {
    Sidebar,
    List,
    Gallery,
    Trash,
    Back,
    Compose,
    Format,
    Check,
    Table,
    Audio,
    Media,
    Collab,
    Lock,
    Share,
    Search,
    Folder,
    More,
    Attach,
    Markup,
    Writing,
    EdMore,
}
const B_ALL: [B; 21] = [B::Sidebar, B::List, B::Gallery, B::Trash, B::Back, B::Compose, B::Format, B::Check, B::Table, B::Audio, B::Media, B::Collab, B::Lock, B::Share, B::Search, B::Folder, B::More, B::Attach, B::Markup, B::Writing, B::EdMore];
#[derive(Clone, Default)]
struct BtnInfo {
    r: RectF,
    shown: bool,
    enabled: bool,
    glyph: &'static str,
    chevron: bool,
    gw: f32,
    gh: f32,
}
#[derive(Clone, Copy)]
struct Pal {
    side: Cor,
    list: Cor,
    editor: Cor,
    text: Cor,
    text2: Cor,
    text3: Cor,
    line: Cor,
    sel: Cor,
    sel_focus: Cor,
    icon: Cor,
    icon_off: Cor,
    hover: Cor,
}
#[derive(Clone)]
struct SideItem {
    header: bool,
    id: String,
    name: String,
    glyph: &'static str,
    count: i32,
    y: f32,
}
#[derive(Clone)]
struct Row {
    header: bool,
    label: String,
    pin: bool,
    n: *mut Note,
    y: f32,
    h: f32,
}
struct Card {
    n: *mut Note,
    thumb: RectF,
}
#[derive(Default, Clone)]
struct Sheet {
    on: bool,
    title: String,
    msg: String,
    ok: String,
    act: Option<Rc<dyn Fn()>>,
    campo: bool,
    aviso: bool,
}
#[derive(Clone, Default)]
struct Stroke {
    pts: Vec<Ponto>,
    color: usize,
}
#[derive(Default)]
struct Sketch {
    on: bool,
    drawing: bool,
    strokes: Vec<Stroke>,
    color: usize,
    panel: RectF,
    canvas: RectF,
    b_undo: RectF,
    b_clear: RectF,
    b_cancel: RectF,
    b_insert: RectF,
    sw: [RectF; 5],
}
const SK_COLORS: [Cor; 5] = [Cor { r: 0.11, g: 0.11, b: 0.12, a: 1.0 }, Cor { r: 0.0, g: 0.48, b: 1.0, a: 1.0 }, Cor { r: 1.0, g: 0.23, b: 0.19, a: 1.0 }, Cor { r: 0.2, g: 0.78, b: 0.35, a: 1.0 }, Cor { r: 1.0, g: 0.75, b: 0.0, a: 1.0 }];
struct FmtItem {
    r: RectF,
    kind: i32,
    v: i32,
}
struct Fonts {
    f14b: IDWriteTextFormat,
    f13b: IDWriteTextFormat,
    f13: IDWriteTextFormat,
    f12: IDWriteTextFormat,
    f11: IDWriteTextFormat,
    f11b: IDWriteTextFormat,
    count: IDWriteTextFormat,
    card_t: IDWriteTextFormat,
    card_d: IDWriteTextFormat,
    thumb_t: IDWriteTextFormat,
    thumb: IDWriteTextFormat,
    f13c: IDWriteTextFormat,
    fmt: Vec<IDWriteTextFormat>,
}
struct IaFeito {
    g: siri::Gerado,
}
struct App {
    hwnd: HWND,
    rt: Option<ID2D1RenderTarget>,
    hrt: Option<ID2D1HwndRenderTarget>,
    scale: f32,
    dark: bool,
    active: bool,
    hover_lights: bool,
    #[allow(dead_code)]
    family: String,
    #[allow(dead_code)]
    mono: String,
    cap_size: (f32, f32),
    capture: bool,
    cap_list_focus: bool,
    cap_actions: String,
    side_w: f32,
    list_w: f32,
    side_hidden: bool,
    quick: bool,
    gallery: bool,
    gallery_open: bool,
    folder: String,
    sel: *mut Note,
    focus: Focus,
    list_scroll: f32,
    side_scroll: f32,
    search: TextField,
    rename: TextField,
    search_open: bool,
    rename_id: String,
    fmt_open: bool,
    hover_btn: i32,
    press_btn: i32,
    drag_note: *mut Note,
    dragging: bool,
    drag_from: POINT,
    drag_at: Ponto,
    drop_folder: String,
    div_drag: i32,
    sheet: Sheet,
    sheet_ok: RectF,
    sheet_cancel: RectF,
    ia_campo: TextField,
    ia_on: bool,
    ia_t0: u64,
    ia_rotulo: String,
    ia_range: Option<(editor::AiRange, bool)>,
    sk: Sketch,
    f: Fonts,
    side: Vec<SideItem>,
    rows: Vec<Row>,
    visible: Vec<*mut Note>,
    rows_h: f32,
    cards: Vec<Card>,
    card_headers: Vec<(String, f32)>,
    gallery_h: f32,
    btn: Vec<BtnInfo>,
    search_rect: RectF,
    fmt_items: Vec<FmtItem>,
    fmt_rect: RectF,
    state_path: String,
    clicks: i32,
    last_click: u32,
    last_click_pt: POINT,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
fn note(n: *mut Note) -> Option<&'static mut Note> {
    unsafe { n.as_mut() }
}
fn btn(b: B) -> &'static mut BtnInfo {
    &mut a().btn[b as usize]
}

fn client_dip() -> (f32, f32) {
    if a().capture {
        return a().cap_size;
    }
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(a().hwnd, &mut r);
    }
    (r.right as f32 / a().scale, r.bottom as f32 / a().scale)
}
fn inr(r: &RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn invalidate() {
    if !a().hwnd.0.is_null() {
        unsafe {
            let _ = InvalidateRect(a().hwnd, None, FALSE);
        }
    }
}
/// macOS 26 Tahoe e 27 Golden Gate (liquid_glass=1): as 3 colunas das fotos, botões em cápsulas de vidro
fn mac26() -> bool {
    semaforo::liquid()
}
fn side_w() -> f32 {
    if a().side_hidden {
        0.0
    } else {
        a().side_w
    }
}
fn list_l() -> f32 {
    side_w()
}
fn list_w() -> f32 {
    if a().side_hidden && mac26() {
        a().list_w.max(260.0)
    } else {
        a().list_w
    }
}
fn list_r() -> f32 {
    if a().gallery {
        client_dip().0
    } else {
        side_w() + list_w()
    }
}
fn ed_l() -> f32 {
    if a().gallery {
        side_w()
    } else {
        list_r()
    }
}
fn editor_shown() -> bool {
    !a().gallery || a().gallery_open
}
fn tool_start() -> f32 {
    if a().side_hidden {
        // sem a faixa dos três botões à esquerda (79 pt, semaforos_direita=1), a barra começa logo depois do botão
        semaforo::faixa_esq() + 49.0
    } else {
        side_w()
    }
}

// ---- cores
fn colors_normal() -> Pal {
    let c = col;
    if semaforo::leopard() {
        return Pal { side: leopard::sidebar(true, false), list: c(1.0, 1.0, 1.0, 1.0), editor: c(1.0, 0.98, 0.76, 1.0), text: c(0.0, 0.0, 0.0, 0.9), text2: c(0.0, 0.0, 0.0, 0.55), text3: c(0.0, 0.0, 0.0, 0.3), line: c(0.0, 0.0, 0.0, 0.12), sel: c(0.83, 0.83, 0.83, 1.0), sel_focus: rgb(56, 117, 215, 1.0), icon: c(0.0, 0.0, 0.0, 0.6), icon_off: c(0.0, 0.0, 0.0, 0.22), hover: c(0.0, 0.0, 0.0, 0.06) };
    }
    let m = mac26();
    if a().dark {
        return Pal {
            side: c(0.0, 0.0, 0.0, 0.22),
            list: if m { c(0.133, 0.141, 0.153, 1.0) } else { c(0.157, 0.157, 0.165, 1.0) },
            editor: if m { c(0.118, 0.118, 0.118, 1.0) } else { c(0.118, 0.118, 0.122, 1.0) },
            text: c(1.0, 1.0, 1.0, 0.88),
            text2: c(1.0, 1.0, 1.0, 0.5),
            text3: c(1.0, 1.0, 1.0, 0.3),
            line: c(1.0, 1.0, 1.0, 0.09),
            sel: c(1.0, 1.0, 1.0, 0.13),
            sel_focus: c(0.6, 0.47, 0.07, 1.0),
            icon: c(1.0, 1.0, 1.0, 0.58),
            icon_off: c(1.0, 1.0, 1.0, 0.22),
            hover: c(1.0, 1.0, 1.0, 0.08),
        };
    }
    Pal { side: c(0.0, 0.0, 0.0, 0.0), list: c(1.0, 1.0, 1.0, 1.0), editor: c(1.0, 1.0, 1.0, 1.0), text: c(0.11, 0.11, 0.12, 1.0), text2: c(0.0, 0.0, 0.0, 0.5), text3: c(0.0, 0.0, 0.0, 0.28), line: c(0.0, 0.0, 0.0, 0.08), sel: c(0.0, 0.0, 0.0, 0.085), sel_focus: c(1.0, 0.85, 0.36, 1.0), icon: c(0.0, 0.0, 0.0, 0.55), icon_off: c(0.0, 0.0, 0.0, 0.2), hover: c(0.0, 0.0, 0.0, 0.055) }
}
fn colors() -> Pal {
    let mut p = colors_normal();
    if mac26() && !semaforo::leopard() {
        // um véu na cor medida na foto (claro 236,236,240; escuro 32,34,38) a 72 % sobre o acrílico
        p.side = if a().dark { rgb(32, 34, 38, 0.72) } else { rgb(236, 236, 240, 0.72) };
    }
    p
}
/// a cor do acrílico do DWM que o C++ deixa aparecer atrás da lateral (aqui chapada)
fn acrilico() -> Cor {
    if a().dark {
        col(0.16, 0.16, 0.17, 1.0)
    } else {
        col(0.93, 0.93, 0.94, 1.0)
    }
}
pub fn accent() -> Cor {
    if a().dark {
        col(1.0, 0.8, 0.04, 1.0)
    } else {
        col(0.98, 0.74, 0.0, 1.0)
    }
}
pub fn accent_text() -> Cor {
    if a().dark {
        col(1.0, 0.79, 0.16, 1.0)
    } else {
        col(0.86, 0.6, 0.0, 1.0)
    }
}
pub fn request_paint() {
    invalidate();
}
pub fn note_edited(_n: *mut Note) {
    build_side();
    build_rows();
    if a().gallery {
        build_cards();
    }
    save_soon();
    invalidate();
}

// ---- datas
fn local(ft: u64) -> SYSTEMTIME {
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut l, mut s) = (FILETIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = FileTimeToLocalFileTime(&f, &mut l);
        let _ = FileTimeToSystemTime(&l, &mut s);
    }
    s
}
fn day_of(ft: u64) -> i64 {
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let mut l = FILETIME::default();
    unsafe {
        let _ = FileTimeToLocalFileTime(&f, &mut l);
    }
    ((((l.dwHighDateTime as u64) << 32) | l.dwLowDateTime as u64) / 864000000000) as i64
}
const MONTHS: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
const WEEKDAYS: [&str; 7] = ["domingo", "segunda-feira", "terça-feira", "quarta-feira", "quinta-feira", "sexta-feira", "sábado"];
fn cap(s: String) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}
/// na lista: hora (hoje), Ontem, dia da semana, data
fn short_date(ft: u64) -> String {
    let s = local(ft);
    let (d, t) = (day_of(ft), day_of(now()));
    if d == t {
        comum::ajustes::hora_curta(s.wHour, s.wMinute) // issue #369: segue o formato de 12/24 h dos Ajustes
    } else if d == t - 1 {
        tr("Ontem")
    } else if t - d < 7 && t > d {
        cap(tr(WEEKDAYS[s.wDayOfWeek as usize]))
    } else {
        format!("{:02}/{:02}/{:02}", s.wDay, s.wMonth, s.wYear % 100)
    }
}
/// "7 de novembro de 2025 às 21:40"
pub fn long_date(ft: u64) -> String {
    let s = local(ft);
    if idioma::pt() {
        format!("{} de {} de {} às {}", s.wDay, MONTHS[(s.wMonth as usize).clamp(1, 12) - 1], s.wYear, comum::ajustes::hora_curta(s.wHour, s.wMinute))
    } else {
        idioma::date_time(&s, 0)
    }
}

// ---- barra lateral
fn count_in(id: &str) -> i32 {
    store().notes.iter().filter(|x| if id == "todas" { x.folder != "apagadas" && x.folder != "mac" } else { x.folder == id }).count() as i32
}
fn side_row_h() -> f32 {
    if mac26() {
        32.0
    } else {
        SIDE_ROW_H
    }
}
fn build_side() {
    let m26 = mac26();
    let mut v: Vec<SideItem> = Vec::new();
    let mut y = if m26 { 42.0 } else { TOOLBAR_H + 2.0 };
    let folder = a().folder.clone();
    let item = |v: &mut Vec<SideItem>, y: &mut f32, id: &str, name: String, glyph: &'static str| {
        v.push(SideItem { header: false, id: id.into(), name, glyph, count: count_in(id), y: *y });
        *y += side_row_h();
    };
    let header = |v: &mut Vec<SideItem>, y: &mut f32, name: String| {
        v.push(SideItem { header: true, id: String::new(), name, glyph: "", count: 0, y: *y });
        *y += SIDE_HDR_H;
    };
    let shown = |id: &str| !m26 || count_in(id) > 0 || folder == id;
    if shown("math") {
        item(&mut v, &mut y, "math", folder_name("math"), "x.squareroot");
    }
    if count_in("rapidas") > 0 || folder == "rapidas" {
        item(&mut v, &mut y, "rapidas", folder_name("rapidas"), "note.text");
    }
    let mut user: Vec<NFolder> = store().folders.iter().filter(|f| !["notas", "mac", "math", "rapidas"].contains(&f.id.as_str())).cloned().collect();
    user.sort_by_key(|f| f.name.to_lowercase());
    header(&mut v, &mut y, tr("iCloud"));
    if !m26 || !user.is_empty() || folder == "todas" {
        item(&mut v, &mut y, "todas", tr("Todo o iCloud"), "folder");
    }
    item(&mut v, &mut y, "notas", folder_name("notas"), "folder");
    for f in &user {
        item(&mut v, &mut y, &f.id, f.name.clone(), "folder");
    }
    if count_in("apagadas") > 0 {
        item(&mut v, &mut y, "apagadas", tr("Apagadas Recentemente"), "trash");
    }
    if shown("mac") {
        header(&mut v, &mut y, tr("No Meu Mac"));
        item(&mut v, &mut y, "mac", folder_name("mac"), "folder");
    }
    a().side = v;
}
fn side_row_rect(s: &SideItem) -> RectF {
    let inn = if mac26() { 0.5 } else { 1.0 };
    let y = s.y - a().side_scroll;
    rf(10.0, y + inn, side_w() - 10.0, y + side_row_h() - inn)
}
fn new_folder_rect() -> RectF {
    let (_, h) = client_dip();
    rf(10.0, h - 34.0, side_w() - 10.0, h - 8.0)
}
fn hit_side(p: Ponto) -> i32 {
    if a().side_hidden || p.x >= side_w() || p.y < TOOLBAR_H || p.y >= client_dip().1 - 40.0 {
        return -1;
    }
    a().side.iter().position(|s| !s.header && inr(&side_row_rect(s), p)).map(|i| i as i32).unwrap_or(-1)
}

// ---- lista de notas
fn searching() -> bool {
    a().search_open && !a().search.is_empty()
}
fn show_folder_line() -> bool {
    searching() || a().folder == "todas"
}
fn row_h() -> f32 {
    if show_folder_line() {
        68.0
    } else if mac26() {
        57.0
    } else {
        52.0
    }
}
fn cur_folder() -> Option<&'static mut NFolder> {
    find_folder(if a().folder == "todas" { "notas" } else { &a().folder })
}
fn build_rows() {
    let q = a().search.string().to_lowercase();
    let folder = a().folder.clone();
    let srch = searching();
    let mut v: Vec<*mut Note> = store()
        .notes
        .iter_mut()
        .filter(|n| {
            if srch {
                n.folder != "apagadas" && n.paras.iter().any(|p| String::from_utf16_lossy(&p.text).to_lowercase().contains(&q))
            } else if folder == "todas" {
                n.folder != "apagadas" && n.folder != "mac"
            } else {
                n.folder == folder
            }
        })
        .map(|n| &mut **n as *mut Note)
        .collect();
    let (sort, group) = match cur_folder() {
        Some(f) if !srch => (f.sort, f.group && f.sort != 2),
        _ => (0, true),
    };
    let key = |n: *mut Note| {
        let n = note(n).unwrap();
        if sort == 1 {
            n.created
        } else {
            n.modified
        }
    };
    if sort == 2 {
        v.sort_by_key(|&n| note(n).unwrap().title().to_lowercase());
    } else {
        v.sort_by_key(|&n| std::cmp::Reverse(key(n)));
    }
    let m26 = mac26();
    let mut y = if m26 { TOOLBAR_H + 2.0 } else { TOOLBAR_H + 4.0 };
    let mut rows: Vec<Row> = Vec::new();
    let mut visible = Vec::new();
    let header = |rows: &mut Vec<Row>, y: &mut f32, label: String, pin: bool| {
        let h = if pin {
            26.0
        } else if m26 {
            48.0
        } else {
            30.0
        };
        rows.push(Row { header: true, label, pin, n: std::ptr::null_mut(), y: *y, h });
        *y += h;
    };
    let deleted = folder == "apagadas" && !srch;
    let (pinned, rest): (Vec<_>, Vec<_>) = v.into_iter().partition(|&n| note(n).unwrap().pinned && !deleted);
    let rh = row_h();
    let add = |rows: &mut Vec<Row>, visible: &mut Vec<*mut Note>, y: &mut f32, n: *mut Note| {
        rows.push(Row { header: false, label: String::new(), pin: false, n, y: *y, h: rh });
        *y += rh;
        visible.push(n);
    };
    if !pinned.is_empty() {
        header(&mut rows, &mut y, tr("Fixadas"), true);
        for &n in &pinned {
            add(&mut rows, &mut visible, &mut y, n);
        }
    }
    let t = day_of(now());
    let agora = local(now());
    let mut last = "\u{1}".to_string();
    for n in rest {
        if group {
            let d = day_of(key(n));
            let s = local(key(n));
            let g = if d >= t {
                tr("Hoje")
            } else if d == t - 1 {
                tr("Ontem")
            } else if t - d <= 7 {
                tr("7 Dias Anteriores")
            } else if t - d <= 30 {
                tr("30 Dias Anteriores")
            } else if s.wYear == agora.wYear {
                cap(tr(MONTHS[(s.wMonth as usize).clamp(1, 12) - 1]))
            } else {
                s.wYear.to_string()
            };
            if g != last {
                header(&mut rows, &mut y, g.clone(), false);
                last = g;
            }
        } else if !pinned.is_empty() && last == "\u{1}" {
            last = tr("Notas");
            header(&mut rows, &mut y, last.clone(), false);
        }
        add(&mut rows, &mut visible, &mut y, n);
    }
    a().rows = rows;
    a().visible = visible;
    a().rows_h = y + 10.0;
}
fn hit_row(p: Ponto) -> i32 {
    if a().gallery || p.x < list_l() || p.x >= list_r() || p.y < TOOLBAR_H {
        return -1;
    }
    let y = p.y + a().list_scroll;
    a().rows.iter().position(|r| !r.header && y >= r.y && y < r.y + r.h).map(|i| i as i32).unwrap_or(-1)
}
fn build_cards() {
    let x0 = side_w() + 24.0;
    let w = client_dip().0 - x0 - 12.0;
    let cols = 1.max(((w + CARD_GAP) / (CARD_W + CARD_GAP)) as i32);
    let mut y = TOOLBAR_H + 8.0;
    let mut c = 0;
    let (mut cards, mut headers) = (Vec::new(), Vec::new());
    for r in &a().rows {
        if r.header {
            if c > 0 {
                y += CARD_H + CARD_TEXT + 12.0;
                c = 0;
            }
            headers.push((r.label.clone(), y));
            y += 30.0;
            continue;
        }
        let x = x0 + c as f32 * (CARD_W + CARD_GAP);
        cards.push(Card { n: r.n, thumb: rf(x, y, x + CARD_W, y + CARD_H) });
        c += 1;
        if c >= cols {
            c = 0;
            y += CARD_H + CARD_TEXT + 12.0;
        }
    }
    if c > 0 {
        y += CARD_H + CARD_TEXT + 12.0;
    }
    a().cards = cards;
    a().card_headers = headers;
    a().gallery_h = y;
}
fn hit_card(p: Ponto) -> i32 {
    if !a().gallery || a().gallery_open {
        return -1;
    }
    let q = pt(p.x, p.y + a().list_scroll);
    a().cards.iter().position(|c| inr(&rf(c.thumb.left, c.thumb.top, c.thumb.right, c.thumb.bottom + CARD_TEXT), q)).map(|i| i as i32).unwrap_or(-1)
}

// ---- botões das barras de ferramentas
fn layout_buttons() {
    layout_buttons0();
    sem_sobrepor();
}
/// Discord (cà lem, 16/12): com a janela estreita, os botões da barra ficavam uns por cima dos outros (o escrever nota
/// embaixo dos da direita, o campo de busca por cima deles). Na ordem de importância, cada botão só fica se não encostar
/// num que já ficou
fn sem_sobrepor() {
    let ordem = [B::Sidebar, B::Folder, B::List, B::Gallery, B::Back, B::More, B::Trash, B::Compose, B::Search, B::Share, B::EdMore, B::Format, B::Check, B::Lock, B::Table, B::Collab, B::Audio, B::Attach, B::Media, B::Markup, B::Writing];
    let mut ficam: Vec<RectF> = Vec::new();
    if a().search_open {
        ficam.push(a().search_rect);
    }
    let toca = |x: &RectF, y: &RectF| x.left < y.right - 1.0 && y.left < x.right - 1.0; // encostados (os do grupo ficam a 0,5 pt) não contam
    for b in ordem {
        if !btn(b).shown {
            continue;
        }
        let r = btn(b).r;
        if ficam.iter().any(|f| toca(&r, f)) {
            btn(b).shown = false;
        } else {
            ficam.push(r);
        }
    }
}
fn layout_buttons0() {
    let (cw, _) = client_dip();
    // semaforos_direita=1: os três botões vão para o canto direito e a barra deixa essa faixa livre (o conteúdo
    // ancorado na direita sai de baixo deles)
    let dir = if semaforo::direita() { semaforo::faixa_botoes(23.0, 23.0, 7.0) } else { 0.0 };
    a().btn = vec![BtnInfo { enabled: true, ..Default::default() }; B_ALL.len()];
    let put = |b: B, cx: f32, glyph: &'static str, w: f32, gw: f32, gh: f32, chev: bool| {
        *btn(b) = BtnInfo { r: rf(cx - w / 2.0, TOOL_CY - 14.0, cx + w / 2.0, TOOL_CY + 14.0), shown: true, enabled: true, glyph, chevron: chev, gw, gh };
    };
    let round = |b: B, cx: f32, glyph: &'static str, w: f32, gw: f32, gh: f32| {
        put(b, cx, glyph, w, gw, gh, false);
        btn(b).r.top = TOOL_CY - 18.0;
        btn(b).r.bottom = TOOL_CY + 18.0;
    };
    let ed_cur = note(editor::current());
    if a().quick {
        // Nota Rápida: bolinhas, Aa e lista de verificação; compartilhar à direita
        let f = semaforo::faixa_esq();
        put(B::Format, f + 33.0, "textformat", 34.0, 20.0, 13.0, false);
        put(B::Check, f + 73.0, "checklist", 32.0, 17.0, 15.0, false);
        put(B::Share, cw - 26.0 - dir, "square.and.arrow.up", 32.0, 14.0, 17.0, false);
        let ed = ed_cur.is_some();
        for b in [B::Format, B::Check, B::Share] {
            btn(b).enabled = ed;
        }
        return;
    }
    let sh = a().side_hidden;
    put(B::Sidebar, if sh { semaforo::faixa_esq() + 25.0 } else { 108f32.min(side_w() - 22.0) }, "sidebar.left", 32.0, 18.0, 14.0, false);
    let gg = mac26();
    if gg {
        if !sh {
            round(B::Sidebar, side_w() - 26.0, "sidebar.left", 36.0, 18.0, 14.0);
            round(B::Folder, side_w() - 70.0, "folder.badge.plus", 36.0, 19.0, 14.0);
        } else {
            round(B::Sidebar, semaforo::faixa_esq() + 25.0, "sidebar.left", 36.0, 18.0, 14.0);
        }
    }
    let l0 = tool_start();
    put(B::List, l0 + 30.0, "list.bullet", 36.0, 15.0, 12.0, false);
    put(B::Gallery, l0 + 69.0, "square.grid.2x2", 36.0, 14.0, 14.0, false);
    if gg {
        btn(B::List).shown = false;
        btn(B::Gallery).shown = false;
    }
    let (gal, gopen) = (a().gallery, a().gallery_open);
    let e0;
    if gal && gg {
        let col_r = l0 + list_w().max(250.0);
        round(B::More, col_r - 28.0, "", 36.0, 16.0, 4.0);
        if gopen {
            round(B::Back, col_r + 26.0, "chevron.left", 36.0, 8.0, 14.0);
            e0 = col_r + 44.0;
        } else {
            e0 = col_r;
        }
    } else if gal {
        put(B::Trash, l0 + 110.0, "trash", 32.0, 14.0, 16.0, false);
        if gopen {
            put(B::Back, l0 + 148.0, "chevron.left", 30.0, 8.0, 14.0, false);
        }
        e0 = l0 + if gopen { 166.0 } else { 130.0 };
    } else {
        put(B::Trash, list_r() - 26.0, "trash", 32.0, 14.0, 16.0, false);
        e0 = list_r();
        if gg {
            btn(B::Trash).shown = false;
            round(B::More, list_r() - 28.0, "", 36.0, 16.0, 4.0);
        }
    }
    let e1 = cw - dir;
    let ed = editor_shown() && ed_cur.as_ref().map(|n| n.folder != "apagadas").unwrap_or(false);
    let tem = ed_cur.is_some();
    let composeok = a().folder != "apagadas" || searching();
    if gg {
        round(B::Compose, e0 + 27.0, "square.and.pencil", 36.0, 16.0, 16.0);
        let grp = [(B::Format, "textformat", 20.0, 13.0), (B::Check, "checklist", 17.0, 15.0), (B::Table, "tablecells", 17.0, 14.0), (B::Attach, "paperclip", 16.0, 17.0), (B::Markup, "pencil.tip.crop.circle", 17.0, 17.0), (B::Writing, "apple.intelligence", 17.0, 17.0)];
        for (k, (b, g, gw, gh)) in grp.iter().enumerate() {
            round(*b, e0 + 106.0 + k as f32 * 37.5, g, 37.0, *gw, *gh);
        }
        let cap_r = if a().search_open {
            let w = ((e1 - e0) * 0.32).clamp(150.0, 230.0);
            a().search_rect = rf(e1 - 8.0 - w, TOOL_CY - 18.0, e1 - 8.0, TOOL_CY + 18.0);
            a().search_rect.left - 7.5
        } else {
            round(B::Search, e1 - 26.0, "magnifyingglass", 36.0, 15.0, 15.0);
            e1 - 44.0 - 7.5
        };
        round(B::EdMore, cap_r - 19.5, "", 37.0, 16.0, 4.0);
        round(B::Share, cap_r - 63.0, "square.and.arrow.up", 37.0, 14.0, 17.0);
        // sem espaço: os do grupo somem da direita para a esquerda
        let lim = cap_r - 82.0 - 8.0;
        for (b, ..) in grp.iter().rev() {
            if btn(*b).r.right + 2.0 > lim {
                btn(*b).shown = false;
            }
        }
        for (b, ..) in grp {
            btn(b).enabled = ed;
        }
        btn(B::Share).enabled = tem;
        btn(B::EdMore).enabled = tem;
        btn(B::Compose).enabled = composeok;
        return;
    }
    put(B::Compose, e0 + 29.0, "square.and.pencil", 32.0, 16.0, 16.0, false);
    put(B::Format, e0 + 92.0, "textformat", 34.0, 20.0, 13.0, false);
    put(B::Check, e0 + 133.0, "checklist", 32.0, 17.0, 15.0, false);
    put(B::Table, e0 + 176.0, "tablecells", 32.0, 17.0, 14.0, false);
    put(B::Audio, e0 + 216.0, "waveform", 32.0, 17.0, 15.0, false);
    put(B::Media, e0 + 262.0, "photo.on.rectangle", 44.0, 18.0, 14.0, true);
    // direita: busca (vira campo), compartilhar, cadeado, colaborar
    let mut right = e1 - 12.0;
    if a().search_open {
        let w = ((e1 - e0) * 0.32).clamp(150.0, 230.0);
        a().search_rect = rf(right - w, TOOL_CY - 13.0, right, TOOL_CY + 13.0);
        right = a().search_rect.left - 6.0;
    } else {
        put(B::Search, e1 - 28.0, "magnifyingglass", 32.0, 15.0, 15.0, false);
        right = e1 - 44.0;
    }
    put(B::Share, right - 22.0, "square.and.arrow.up", 32.0, 14.0, 17.0, false);
    put(B::Lock, right - 66.0, "lock", 40.0, 12.0, 16.0, true);
    put(B::Collab, right - 114.0, "person.crop.circle.badge.plus", 34.0, 18.0, 16.0, false);
    // sem espaço: os do meio somem antes de encostar nos da direita
    let lim = btn(B::Collab).r.left - 6.0;
    for b in [B::Media, B::Audio, B::Table, B::Check, B::Format] {
        if btn(b).r.right > lim {
            btn(b).shown = false;
        }
    }
    for b in [B::Format, B::Check, B::Table, B::Audio, B::Media, B::Lock, B::Collab] {
        btn(b).enabled = ed;
    }
    btn(B::Share).enabled = tem;
    btn(B::Trash).enabled = !a().sel.is_null();
    btn(B::Compose).enabled = composeok;
}
fn hit_btn(p: Ponto) -> i32 {
    a().btn.iter().position(|b| b.shown && inr(&b.r, p)).map(|i| i as i32).unwrap_or(-1)
}
fn light_center(k: i32) -> Ponto {
    // semaforos_direita=1: espelhados a partir da borda direita, na ordem do Windows (o fechar na ponta)
    pt(semaforo::luz_x(k, client_dip().0, 23.0, 23.0), TOOL_CY)
}
fn over_lights(p: Ponto) -> bool {
    let (l, r) = if semaforo::direita() {
        let cw = client_dip().0;
        (cw - 82.0, cw - 10.0)
    } else {
        (10.0, 82.0)
    };
    p.x >= l && p.x < r && (p.y - TOOL_CY).abs() <= 10.0
}

// ---- desenho
fn ln(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, x1: f32, y1: f32, x2: f32, y2: f32, w: f32) {
    unsafe { rt.DrawLine(pt(x1, y1), pt(x2, y2), br, w, round_stroke().as_ref()) }
}
fn round_stroke() -> Option<ID2D1StrokeStyle> {
    static R: Global<Option<ID2D1StrokeStyle>> = Global::new(None);
    if R.get().is_none() {
        let sp = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() };
        *R.get() = unsafe { d2d().CreateStrokeStyle(&sp, None).ok() };
    }
    R.get().clone()
}
fn text(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, s: &str, tf: &IDWriteTextFormat, r: RectF, c: Cor) {
    if s.is_empty() {
        return;
    }
    unsafe {
        br.SetColor(&c);
        rt.DrawText(&w(s), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
    }
}
fn text_w(tf: &IDWriteTextFormat, s: &str) -> f32 {
    unsafe {
        let Ok(l) = dw().CreateTextLayout(&w(s), tf, 4000.0, 100.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.widthIncludingTrailingWhitespace
    }
}
fn glyph(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, name: &str, cx: f32, cy: f32, w_: f32, h: f32, c: Cor) {
    unsafe {
        br.SetColor(&c);
        simbolo::draw(rt, name, rf(cx - w_ / 2.0, cy - h / 2.0, cx + w_ / 2.0, cy + h / 2.0), &br.cast().unwrap());
    }
}
fn chevron(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, cx: f32, cy: f32, s: f32, c: Cor) {
    unsafe { br.SetColor(&c) };
    ln(rt, br, cx - s, cy - s / 2.0, cx, cy + s / 2.0, 1.4);
    ln(rt, br, cx, cy + s / 2.0, cx + s, cy - s / 2.0, 1.4);
}
fn fill_rr(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: RectF, rad: f32, c: Cor) {
    unsafe {
        br.SetColor(&c);
        rt.FillRoundedRectangle(&rr(r, rad, rad), br);
    }
}
fn stroke_rr(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: RectF, rad: f32, c: Cor, w_: f32) {
    unsafe {
        br.SetColor(&c);
        rt.DrawRoundedRectangle(&rr(r, rad, rad), br, w_, None);
    }
}
unsafe fn draw_lights(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush) {
    let fill = semaforo::pick([col(1.0, 0.373, 0.345, 1.0), col(0.996, 0.737, 0.180, 1.0), col(0.157, 0.784, 0.251, 1.0)], semaforo::Kind::Fill);
    let ring = semaforo::pick([col(0.886, 0.275, 0.247, 1.0), col(0.882, 0.631, 0.086, 1.0), col(0.071, 0.675, 0.157, 1.0)], semaforo::Kind::Ring);
    let gl = semaforo::pick([col(0.302, 0.0, 0.0, 1.0), col(0.6, 0.341, 0.0, 1.0), col(0.0, 0.396, 0.0, 1.0)], semaforo::Kind::Glyph);
    let lit = a().active || a().hover_lights;
    let dark = a().dark;
    for k in 0..3 {
        let c = light_center(k);
        // "Apple Liquid Glass" (experimental): the button stretches when pulled
        let _puxa = comum::elastico::puxar(rt, a().hwnd, k, c, 7.0);
        br.SetColor(&if lit {
            fill[k as usize]
        } else if dark {
            col(0.24, 0.24, 0.25, 1.0)
        } else {
            col(0.839, 0.839, 0.839, 1.0)
        });
        rt.FillEllipse(&ell(c, 7.0, 7.0), br);
        semaforo::gloss(rt, c, 7.0, br);
        br.SetColor(&if lit {
            ring[k as usize]
        } else if dark {
            col(0.0, 0.0, 0.0, 0.3)
        } else {
            col(0.729, 0.729, 0.737, 1.0)
        });
        rt.DrawEllipse(&ell(c, 6.75, 6.75), br, 0.5, None);
        if !a().hover_lights {
            continue;
        }
        br.SetColor(&gl[k as usize]);
        match k {
            0 => {
                ln(rt, br, c.x - 2.5, c.y - 2.5, c.x + 2.5, c.y + 2.5, 1.1);
                ln(rt, br, c.x - 2.5, c.y + 2.5, c.x + 2.5, c.y - 2.5, 1.1);
            }
            1 => ln(rt, br, c.x - 3.3, c.y, c.x + 3.3, c.y, 1.2),
            _ => {
                // tela cheia: dois triângulos
                for s in [-1.0f32, 1.0] {
                    if let Ok(g) = d2d().CreatePathGeometry() {
                        if let Ok(sk) = g.Open() {
                            let p = pt(c.x + s * 3.1, c.y + s * 3.1);
                            sk.BeginFigure(p, D2D1_FIGURE_BEGIN_FILLED);
                            sk.AddLine(pt(p.x - s * 4.6, p.y));
                            sk.AddLine(pt(p.x, p.y - s * 4.6));
                            sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                            let _ = sk.Close();
                            rt.FillGeometry(&g, br, None);
                        }
                    }
                }
            }
        }
    }
}
fn text_field(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, campo: &mut TextField, tf: &IDWriteTextFormat, r: RectF, cor_texto: Cor, mostra: bool, center: bool) {
    unsafe {
        let ac = accent();
        let (Ok(tb), Ok(sb), Ok(cb)) = (rt.CreateSolidColorBrush(&cor_texto, None), rt.CreateSolidColorBrush(&col(ac.r, ac.g, ac.b, 0.4), None), rt.CreateSolidColorBrush(&ac, None)) else { return };
        let _ = br;
        campo.draw(rt, dw(), tf, r, &tb.cast().unwrap(), &sb.cast().unwrap(), &cb.cast().unwrap(), mostra, center);
    }
}
unsafe fn draw_sidebar(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    if a().side_hidden {
        return;
    }
    let (_, ch) = client_dip();
    let (dark, m26) = (a().dark, mac26());
    rt.PushAxisAlignedClip(&rf(0.0, TOOLBAR_H, side_w(), ch - 40.0), D2D1_ANTIALIAS_MODE_ALIASED);
    let folder_c = if dark { col(1.0, 0.8, 0.04, 1.0) } else { col(0.95, 0.7, 0.0, 1.0) };
    for s in a().side.clone() {
        let y = s.y - a().side_scroll;
        if s.header {
            text(rt, br, &s.name, &a().f.f11b, rf(if m26 { 16.0 } else { 18.0 }, y + 10.0, side_w() - 12.0, y + SIDE_HDR_H - 2.0), pal.text3);
            continue;
        }
        let r = side_row_rect(&s);
        let sel = s.id == a().folder && !searching();
        if sel {
            let f = a().focus == Focus::Side;
            fill_rr(rt, br, r, if m26 { 10.0 } else { 6.0 }, if dark { col(1.0, 1.0, 1.0, if f { 0.16 } else { 0.11 }) } else { col(0.0, 0.0, 0.0, if f { 0.12 } else { 0.085 }) });
        }
        if a().dragging && s.id == a().drop_folder {
            let ac = accent();
            fill_rr(rt, br, r, 6.0, col(ac.r, ac.g, ac.b, 0.3));
            stroke_rr(rt, br, inflate(r, -1.0), 5.0, ac, 2.0);
        }
        let cy = (r.top + r.bottom) / 2.0;
        // macOS 26: a pasta é um contorno azul-ardósia, e o texto vem 4 pt mais perto
        let (gx, nx) = if m26 { (25.0, 40.0) } else { (29.0, 44.0) };
        let gc = if m26 {
            if dark {
                rgb(139, 168, 199, 1.0)
            } else {
                rgb(59, 92, 117, 1.0)
            }
        } else {
            folder_c
        };
        let gs = if m26 { 1.15 } else { 1.0 };
        glyph(rt, br, s.glyph, gx, cy, if s.glyph == "x.squareroot" { 15.0 } else { 16.0 } * gs, if s.glyph == "trash" { 15.0 } else { 13.0 } * gs, gc);
        if a().focus == Focus::Rename && s.id == a().rename_id {
            let fr = rf(nx, r.top + 2.0, r.right - 6.0, r.bottom - 2.0);
            fill_rr(rt, br, fr, 4.0, if dark { col(0.12, 0.12, 0.13, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
            let ac = accent();
            stroke_rr(rt, br, fr, 4.0, col(ac.r, ac.g, ac.b, 0.8), 2.0);
            let tf = a().f.f13.clone();
            let mut campo = std::mem::take(&mut a().rename);
            text_field(rt, br, &mut campo, &tf, rf(fr.left + 3.0, fr.top, fr.right - 3.0, fr.bottom), pal.text, true, false);
            a().rename = campo;
            continue;
        }
        let cnt = if s.count > 0 { text_w(&a().f.count, &s.count.to_string()) } else { 0.0 };
        text(rt, br, &s.name, if sel && m26 { &a().f.f13b } else { &a().f.f13 }, rf(nx, r.top, r.right - cnt - 14.0, r.bottom), pal.text);
        if s.count > 0 {
            text(rt, br, &s.count.to_string(), &a().f.count, rf(r.right - 60.0, r.top, r.right - 8.0, r.bottom), pal.text2);
        }
    }
    rt.PopAxisAlignedClip();
    if m26 {
        return; // + Nova Pasta: no botão de vidro da lateral
    }
    let nr = new_folder_rect();
    let cy = (nr.top + nr.bottom) / 2.0;
    glyph(rt, br, "plus.circle", 27.0, cy, 15.0, 15.0, pal.text2);
    text(rt, br, &tr("Nova Pasta"), &a().f.f13, rf(42.0, nr.top, nr.right, nr.bottom), pal.text2);
}
unsafe fn draw_toolbar_buttons(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    let dark = a().dark;
    if mac26() {
        // as cápsulas de vidro sobre os botões visíveis de cada grupo
        let cap_ids = |ids: &[B], pad: f32| {
            let (mut l, mut r) = (1e9f32, -1e9f32);
            for b in ids {
                let i = btn(*b);
                if i.shown {
                    let cx = (i.r.left + i.r.right) / 2.0;
                    l = l.min(cx - pad);
                    r = r.max(cx + pad);
                }
            }
            if l > r {
                return;
            }
            let q = rf(l, TOOL_CY - 18.0, r, TOOL_CY + 18.0);
            fill_rr(rt, br, rf(q.left, q.top + 1.0, q.right, q.bottom + 1.5), 18.0, col(0.0, 0.0, 0.0, if dark { 0.22 } else { 0.045 }));
            fill_rr(rt, br, q, 18.0, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.962, 0.965, 0.972, 0.94) });
            stroke_rr(rt, br, inflate(q, -0.5), 17.5, if dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.06) }, 1.0);
        };
        cap_ids(&[B::Compose], 18.0);
        cap_ids(&[B::Format, B::Check, B::Table, B::Attach, B::Markup, B::Writing], 20.0);
        cap_ids(&[B::Share, B::EdMore], 18.5);
        cap_ids(&[B::Search], 18.0);
        cap_ids(&[B::More], 18.0);
        cap_ids(&[B::Back], 18.0);
        // na barra lateral, vidro discreto (um véu claro com o fio da borda)
        for b in [B::Sidebar, B::Folder] {
            if !btn(b).shown {
                continue;
            }
            let cx = (btn(b).r.left + btn(b).r.right) / 2.0;
            if a().side_hidden || cx >= side_w() {
                cap_ids(&[b], 18.0);
                continue;
            }
            let q = rf(cx - 18.0, TOOL_CY - 18.0, cx + 18.0, TOOL_CY + 18.0);
            fill_rr(rt, br, q, 18.0, if dark { col(1.0, 1.0, 1.0, 0.1) } else { col(1.0, 1.0, 1.0, 0.38) });
            stroke_rr(rt, br, inflate(q, -0.5), 17.5, if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(1.0, 1.0, 1.0, 0.65) }, 1.0);
            stroke_rr(rt, br, inflate(q, 0.5), 18.5, if dark { col(0.0, 0.0, 0.0, 0.2) } else { col(0.0, 0.0, 0.0, 0.05) }, 1.0);
        }
        // nome da pasta e quantas notas, à esquerda da coluna das notas
        if !a().quick {
            let l = tool_start() + 18.0;
            let r = if btn(B::More).shown { btn(B::More).r.left - 6.0 } else { list_r() - 10.0 };
            let n = a().rows.iter().filter(|r| !r.header).count() as i32;
            let name = if searching() { tr("Resultados") } else { folder_name(&a().folder) };
            text(rt, br, &name, &a().f.f13b, rf(l, TOOL_CY - 16.0, r, TOOL_CY + 1.0), pal.text);
            text(rt, br, &cf!(tr(if n == 1 { "%d nota" } else { "%d notas" }), n), &a().f.f11, rf(l, TOOL_CY + 1.0, r, TOOL_CY + 15.0), pal.text2);
        }
    }
    // seletor lista/galeria: o escolhido num quadrado cinza arredondado
    let seg = btn(if a().gallery { B::Gallery } else { B::List }).clone();
    if seg.shown {
        fill_rr(rt, br, seg.r, 7.0, if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.075) });
    }
    let focus_ed = a().focus == Focus::Editor;
    for (i, b) in B_ALL.iter().enumerate() {
        let info = btn(*b).clone();
        if !info.shown {
            continue;
        }
        let fmt_on = *b == B::Format && a().fmt_open;
        if info.enabled && (a().hover_btn == i as i32 || a().press_btn == i as i32 || fmt_on) && !matches!(b, B::List | B::Gallery) {
            let c = if a().press_btn == i as i32 || fmt_on {
                if dark {
                    col(1.0, 1.0, 1.0, 0.14)
                } else {
                    col(0.0, 0.0, 0.0, 0.09)
                }
            } else {
                pal.hover
            };
            if mac26() && matches!(b, B::Compose | B::Sidebar | B::Folder | B::More | B::Search | B::Back) {
                br.SetColor(&c);
                rt.FillEllipse(&ell(pt((info.r.left + info.r.right) / 2.0, (info.r.top + info.r.bottom) / 2.0), 16.0, 16.0), br);
            } else {
                fill_rr(rt, br, info.r, if mac26() { (info.r.bottom - info.r.top) / 2.0 } else { 7.0 }, c);
            }
        }
        let mut c = if info.enabled { pal.icon } else { pal.icon_off };
        if mac26() && *b == B::Format && !focus_ed && !a().fmt_open {
            c = pal.icon_off; // macOS 26: Aa fica apagado enquanto o texto não tem o foco
        }
        if (*b == B::List && !a().gallery) || (*b == B::Gallery && a().gallery) {
            c = if dark { col(1.0, 1.0, 1.0, 0.85) } else { col(0.0, 0.0, 0.0, 0.75) };
        }
        let cx = (info.r.left + info.r.right) / 2.0 - if info.chevron { 6.0 } else { 0.0 };
        if matches!(b, B::More | B::EdMore) {
            br.SetColor(&c);
            for k in -1..=1 {
                rt.FillEllipse(&ell(pt(cx + k as f32 * 5.5, TOOL_CY), 1.6, 1.6), br);
            }
            continue;
        }
        if *b == B::Writing {
            // a flor do Apple Intelligence com um lápis atravessando
            glyph(rt, br, "apple.intelligence", cx - 1.0, TOOL_CY + 0.5, 16.0, 16.0, c);
            br.SetColor(&if dark { col(0.25, 0.25, 0.26, 1.0) } else { col(0.965, 0.967, 0.973, 1.0) });
            ln(rt, br, cx - 1.5, TOOL_CY + 1.5, cx + 7.5, TOOL_CY - 7.5, 4.2);
            br.SetColor(&c);
            ln(rt, br, cx - 1.5, TOOL_CY + 1.5, cx + 6.5, TOOL_CY - 6.5, 1.5);
            rt.FillEllipse(&ell(pt(cx + 7.6, TOOL_CY - 7.6), 0.9, 0.9), br);
            continue;
        }
        glyph(rt, br, info.glyph, cx, TOOL_CY, info.gw, info.gh, c);
        if info.chevron {
            chevron(rt, br, info.r.right - 9.0, TOOL_CY + 0.5, 2.6, c);
        }
    }
    if a().search_open {
        let r = a().search_rect;
        let sr = if mac26() { 18.0 } else { 7.0 };
        if mac26() {
            fill_rr(rt, br, rf(r.left, r.top + 1.0, r.right, r.bottom + 1.5), sr, col(0.0, 0.0, 0.0, if dark { 0.22 } else { 0.045 }));
            fill_rr(rt, br, r, sr, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.962, 0.965, 0.972, 0.94) });
        } else {
            fill_rr(rt, br, r, sr, if dark { col(1.0, 1.0, 1.0, 0.09) } else { col(0.0, 0.0, 0.0, 0.055) });
        }
        if a().focus == Focus::Search {
            let ac = accent();
            stroke_rr(rt, br, inflate(r, 1.5), sr + 1.5, col(ac.r, ac.g, ac.b, 0.55), 3.0);
        }
        let sx = if mac26() { 8.0 } else { 0.0 };
        glyph(rt, br, "magnifyingglass", r.left + 14.0 + sx, TOOL_CY, 12.0, 12.0, pal.text2);
        let trr = rf(r.left + 26.0 + sx, r.top, r.right - 22.0 - sx, r.bottom);
        if a().search.is_empty() {
            text(rt, br, &tr("Buscar"), &a().f.f13, trr, pal.text3);
        }
        let tf = a().f.f13.clone();
        let mostra = a().focus == Focus::Search && !editor::focused();
        let mut campo = std::mem::take(&mut a().search);
        text_field(rt, br, &mut campo, &tf, trr, pal.text, mostra, false);
        a().search = campo;
        if !a().search.is_empty() {
            // x para limpar
            let xr = r.right - 12.0 - sx;
            br.SetColor(&pal.text3);
            rt.FillEllipse(&ell(pt(xr, TOOL_CY), 6.5, 6.5), br);
            br.SetColor(&if dark { col(0.2, 0.2, 0.2, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
            ln(rt, br, xr - 2.3, TOOL_CY - 2.3, xr + 2.3, TOOL_CY + 2.3, 1.3);
            ln(rt, br, xr - 2.3, TOOL_CY + 2.3, xr + 2.3, TOOL_CY - 2.3, 1.3);
        }
    }
}
unsafe fn draw_list(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    let (_, ch) = client_dip();
    let (l, r) = (list_l(), list_r());
    rt.PushAxisAlignedClip(&rf(l, TOOLBAR_H, r, ch), D2D1_ANTIALIAS_MODE_ALIASED);
    if a().rows.is_empty() {
        text(rt, br, &tr(if searching() { "Nenhum Resultado" } else { "Nenhuma Nota" }), &a().f.f13c, rf(l, ch / 2.0 - 20.0, r, ch / 2.0), pal.text3);
    }
    let list_focus = a().focus == Focus::List;
    let (m26, dark) = (mac26(), a().dark);
    let tx = if m26 { l + 35.0 } else { l + 30.0 };
    let rows = a().rows.clone();
    for (i, row) in rows.iter().enumerate() {
        let y = row.y - a().list_scroll;
        if y > ch || y + row.h < TOOLBAR_H {
            continue;
        }
        if row.header {
            if row.pin {
                glyph(rt, br, "pin.fill", l + 23.0, y + row.h - 10.0, 8.0, 11.0, pal.text2);
                text(rt, br, &row.label, &a().f.f11b, rf(l + 31.0, y + 4.0, r - 10.0, y + row.h - 2.0), pal.text2);
            } else if m26 {
                text(rt, br, &row.label, &a().f.f14b, rf(l + 16.0, y + 6.0, r - 10.0, y + 31.0), pal.text);
                let v = if dark { 1.0 } else { 0.0 };
                br.SetColor(&col(v, v, v, if dark { 0.06 } else { 0.045 }));
                rt.FillRectangle(&rf(l, y + 38.5, r, y + 39.3), br);
            } else {
                text(rt, br, &row.label, &a().f.f13b, rf(l + 20.0, y + 6.0, r - 10.0, y + row.h - 1.0), pal.text);
            }
            continue;
        }
        let Some(n) = note(row.n) else { continue };
        let sel = row.n == a().sel;
        let q = rf(l + 10.0, y + 1.0, r - if m26 { 11.0 } else { 10.0 }, y + row.h - 1.0);
        let yel = if dark { rgb(159, 131, 46, 1.0) } else { rgb(255, 227, 143, 1.0) };
        if sel {
            fill_rr(rt, br, q, if m26 { 11.0 } else { 8.0 }, if list_focus { if m26 { yel } else { pal.sel_focus } } else { pal.sel });
        } else {
            // divisória fina entre as notas (não encosta na selecionada)
            let next_sel = rows.get(i + 1).map(|x| x.n == a().sel && !a().sel.is_null()).unwrap_or(false);
            let next_hdr = rows.get(i + 1).map(|x| x.header).unwrap_or(true);
            if !next_sel && !next_hdr {
                br.SetColor(&pal.line);
                rt.FillRectangle(&rf(tx, y + row.h - 0.5, r - 18.0, y + row.h + 0.5), br);
            }
        }
        let (mut t1, mut t2) = if sel && list_focus && !dark { (col(0.0, 0.0, 0.0, 0.88), col(0.0, 0.0, 0.0, 0.55)) } else { (pal.text, pal.text2) };
        let mut tdate = t1;
        if m26 && sel && list_focus {
            t1 = if dark { col(1.0, 1.0, 1.0, 0.98) } else { col(0.0, 0.0, 0.0, 0.86) };
            tdate = if dark { col(1.0, 1.0, 1.0, 0.94) } else { col(0.0, 0.0, 0.0, 0.8) };
            t2 = if dark { col(1.0, 1.0, 1.0, 0.6) } else { col(0.0, 0.0, 0.0, 0.46) };
        }
        let (o1, o2) = if m26 { (3.0, 2.0) } else { (0.0, 0.0) };
        text(rt, br, &n.title(), &a().f.f13b, rf(tx, y + 8.0 + o1, r - 22.0, y + 26.0 + o1), t1);
        let d = short_date(n.modified);
        let dwid = text_w(&a().f.f12, &d);
        text(rt, br, &d, &a().f.f12, rf(tx, y + 26.0 + o2, tx + dwid + 2.0, y + 43.0 + o2), tdate);
        text(rt, br, &n.preview(), &a().f.f12, rf(tx + dwid + 7.0, y + 26.0 + o2, r - 22.0, y + 43.0 + o2), t2);
        if show_folder_line() {
            glyph(rt, br, if n.folder == "apagadas" { "trash" } else { "folder" }, tx + 6.0, y + 51.0, 12.0, 10.0, t2);
            text(rt, br, &folder_name(&n.folder), &a().f.f12, rf(tx + 17.0, y + 43.0, r - 22.0, y + 60.0), t2);
        }
    }
    rt.PopAxisAlignedClip();
}
unsafe fn draw_thumb(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal, n: &Note, r: RectF) {
    let dark = a().dark;
    fill_rr(rt, br, r, 8.0, if dark { col(0.17, 0.17, 0.18, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
    stroke_rr(rt, br, inflate(r, -0.5), 7.5, if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.12) }, 1.0);
    rt.PushAxisAlignedClip(&rf(r.left + 10.0, r.top + 8.0, r.right - 10.0, r.bottom - 6.0), D2D1_ANTIALIAS_MODE_ALIASED);
    let mut y = r.top + 10.0;
    for p in &n.paras {
        if y > r.bottom {
            break;
        }
        let tf = if p.style <= S_SUBHEADING { &a().f.thumb_t } else { &a().f.thumb };
        let lh = if p.style == S_TITLE {
            13.0
        } else if p.style <= S_SUBHEADING {
            11.0
        } else {
            9.5
        };
        let t = String::from_utf16_lossy(&p.text);
        let s = match p.list {
            L_BULLET => format!("• {t}"),
            L_DASH => format!("– {t}"),
            L_CHECK => format!("{}{t}", if p.checked { "◉ " } else { "○ " }),
            _ => t,
        };
        text(rt, br, &s, tf, rf(r.left + 10.0, y, r.right - 10.0, y + lh + 2.0), pal.text);
        y += lh;
    }
    rt.PopAxisAlignedClip();
}
unsafe fn draw_gallery(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    let (cw, ch) = client_dip();
    rt.PushAxisAlignedClip(&rf(side_w(), TOOLBAR_H, cw, ch), D2D1_ANTIALIAS_MODE_ALIASED);
    if a().cards.is_empty() {
        text(rt, br, &tr(if searching() { "Nenhum Resultado" } else { "Nenhuma Nota" }), &a().f.f13c, rf(side_w(), ch / 2.0 - 20.0, cw, ch / 2.0), pal.text3);
    }
    let sc = a().list_scroll;
    for (h, y) in a().card_headers.clone() {
        let y = y - sc;
        text(rt, br, &h, &a().f.f13b, rf(side_w() + 24.0, y + 6.0, cw - 10.0, y + 28.0), pal.text);
    }
    for i in 0..a().cards.len() {
        let (n, t) = (a().cards[i].n, a().cards[i].thumb);
        let r = rf(t.left, t.top - sc, t.right, t.bottom - sc);
        if r.top > ch || r.bottom + CARD_TEXT < TOOLBAR_H {
            continue;
        }
        let Some(nt) = note(n) else { continue };
        draw_thumb(rt, br, pal, nt, r);
        if n == a().sel {
            stroke_rr(rt, br, inflate(r, 2.5), 10.0, accent(), 3.0);
        }
        if nt.pinned {
            glyph(rt, br, "pin.fill", r.right - 12.0, r.top + 12.0, 7.0, 10.0, accent());
        }
        text(rt, br, &nt.title(), &a().f.card_t, rf(r.left - 6.0, r.bottom + 6.0, r.right + 6.0, r.bottom + 24.0), pal.text);
        text(rt, br, &short_date(nt.modified), &a().f.card_d, rf(r.left - 6.0, r.bottom + 23.0, r.right + 6.0, r.bottom + 40.0), pal.text2);
    }
    rt.PopAxisAlignedClip();
}
unsafe fn draw_format_panel(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    a().fmt_items.clear();
    if !a().fmt_open {
        return;
    }
    let dark = a().dark;
    let b = btn(B::Format).r;
    let wd = 236.0;
    let x = (ed_l() + 8.0).max((b.left + b.right) / 2.0 - wd / 2.0);
    let y = b.bottom + 8.0;
    let styles = [("Título", S_TITLE, 34.0), ("Cabeçalho", S_HEADING, 28.0), ("Subcabeçalho", S_SUBHEADING, 24.0), ("Corpo", S_BODY, 24.0), ("Monoespaçado", S_MONO, 24.0)];
    let h = 8.0 + 34.0 + 28.0 + 24.0 * 3.0 + 9.0 + 34.0 + 9.0 + 24.0 * 4.0 + 9.0 + 34.0 + 8.0;
    a().fmt_rect = rf(x, y, x + wd, y + h);
    // sombra + fundo
    for k in (1..=4).rev() {
        let k = k as f32;
        fill_rr(rt, br, rf(x - k, y - k + 3.0, x + wd + k, y + h + k + 4.0), 12.0 + k, col(0.0, 0.0, 0.0, 0.035));
    }
    fill_rr(rt, br, a().fmt_rect, 11.0, if dark { col(0.17, 0.17, 0.18, 1.0) } else { col(0.975, 0.975, 0.975, 1.0) });
    stroke_rr(rt, br, inflate(a().fmt_rect, -0.5), 10.5, if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.12) }, 1.0);
    let mut cy = y + 8.0;
    let (cur, cur_list, at) = (editor::current_style(), editor::current_list(), editor::current_attrs());
    let check = |yy: f32, hh: f32| glyph(rt, br, "checkmark", x + 20.0, yy + hh / 2.0, 10.0, 10.0, pal.text);
    for (name, st, sh) in styles {
        let r = rf(x + 6.0, cy, x + wd - 6.0, cy + sh);
        a().fmt_items.push(FmtItem { r, kind: 0, v: st as i32 });
        let e = st as i32 == cur;
        if e {
            let ac = accent();
            fill_rr(rt, br, r, 6.0, col(ac.r, ac.g, ac.b, if dark { 0.85 } else { 0.95 }));
            check(cy, sh);
        }
        text(rt, br, &tr(name), &a().f.fmt[st as usize], rf(x + 34.0, cy, x + wd - 10.0, cy + sh), if e && !dark { col(0.0, 0.0, 0.0, 0.9) } else { pal.text });
        cy += sh;
    }
    let sep = |cy: &mut f32| {
        br.SetColor(&pal.line);
        rt.FillRectangle(&rf(x + 12.0, *cy + 4.0, x + wd - 12.0, *cy + 5.0), br);
        *cy += 9.0;
    };
    sep(&mut cy);
    // B I U S
    let gl = [("bold", A_BOLD), ("italic", A_ITALIC), ("underline", A_UNDER), ("strikethrough", A_STRIKE)];
    let bw = (wd - 24.0) / 4.0;
    fill_rr(rt, br, rf(x + 12.0, cy + 3.0, x + wd - 12.0, cy + 31.0), 7.0, if dark { col(1.0, 1.0, 1.0, 0.07) } else { col(0.0, 0.0, 0.0, 0.05) });
    for (k, (g, f)) in gl.iter().enumerate() {
        let r = rf(x + 12.0 + k as f32 * bw, cy + 3.0, x + 12.0 + (k + 1) as f32 * bw, cy + 31.0);
        a().fmt_items.push(FmtItem { r, kind: 1, v: *f as i32 });
        if at & f != 0 {
            fill_rr(rt, br, inflate(r, -2.0), 5.0, if dark { col(1.0, 1.0, 1.0, 0.18) } else { col(0.0, 0.0, 0.0, 0.12) });
        }
        glyph(rt, br, g, (r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, 12.0, 13.0, pal.text);
    }
    cy += 34.0;
    sep(&mut cy);
    for (name, kind, mark) in [("Lista com Marcadores", L_BULLET, "•"), ("Lista com Traços", L_DASH, "–"), ("Lista Numerada", L_NUMBER, "1."), ("Lista de Verificação", L_CHECK, "○")] {
        let r = rf(x + 6.0, cy, x + wd - 6.0, cy + 24.0);
        a().fmt_items.push(FmtItem { r, kind: 2, v: kind as i32 });
        if cur_list == kind as i32 {
            check(cy, 24.0);
        }
        text(rt, br, mark, &a().f.f13, rf(x + 34.0, cy, x + 54.0, cy + 24.0), pal.text);
        text(rt, br, &tr(name), &a().f.f13, rf(x + 54.0, cy, x + wd - 10.0, cy + 24.0), pal.text);
        cy += 24.0;
    }
    sep(&mut cy);
    // realces: sem, roxo, rosa, laranja, menta, azul
    let hc = [(0.69, 0.42, 0.98), (1.0, 0.3, 0.55), (1.0, 0.58, 0.15), (0.2, 0.82, 0.72), (0.25, 0.6, 1.0)];
    let dx = (wd - 24.0) / 6.0;
    let cur_hi = hi_of(at);
    for k in 0..=HI_COUNT {
        let c = pt(x + 12.0 + dx * (k as f32 + 0.5), cy + 17.0);
        a().fmt_items.push(FmtItem { r: rf(c.x - dx / 2.0, cy + 2.0, c.x + dx / 2.0, cy + 32.0), kind: 3, v: k });
        if k == 0 {
            br.SetColor(&pal.text2);
            rt.DrawEllipse(&ell(c, 9.0, 9.0), br, 1.2, None);
            ln(rt, br, c.x - 6.0, c.y + 6.0, c.x + 6.0, c.y - 6.0, 1.2);
        } else {
            let h = hc[(k - 1) as usize];
            br.SetColor(&col(h.0, h.1, h.2, 1.0));
            rt.FillEllipse(&ell(c, 9.0, 9.0), br);
        }
        if k == cur_hi {
            br.SetColor(&pal.text);
            rt.DrawEllipse(&ell(c, 12.0, 12.0), br, 1.5, None);
        }
    }
}
unsafe fn draw_sheet(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    if !a().sheet.on {
        return;
    }
    let (cw, ch) = client_dip();
    let dark = a().dark;
    br.SetColor(&col(0.0, 0.0, 0.0, if dark { 0.3 } else { 0.12 }));
    rt.FillRectangle(&rf(0.0, 0.0, cw, ch), br);
    let sh = a().sheet.clone();
    let mut wd = 280.0;
    let mut x = (cw - wd) / 2.0;
    let y = TOOLBAR_H + 10.0;
    let ml = dw().CreateTextLayout(&w(&sh.msg), &a().f.f11, wd - 40.0, 400.0).ok();
    let mut mh = 0.0;
    if let Some(ml) = &ml {
        let _ = comum::cjk::alinhar(ml, DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = comum::cjk::quebrar(ml, DWRITE_WORD_WRAPPING_WRAP);
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = ml.GetMetrics(&mut m);
        mh = m.height;
    }
    if sh.campo {
        wd = 360.0;
        x = (cw - wd) / 2.0;
    }
    let campo_h = if sh.campo { 38.0 } else { 0.0 };
    let h = 20.0 + 20.0 + 8.0 + mh + 20.0 + campo_h + 28.0 + 16.0;
    let r = rf(x, y, x + wd, y + h);
    for k in (1..=6).rev() {
        let k = k as f32;
        fill_rr(rt, br, rf(x - k, y - k + 4.0, x + wd + k, y + h + k + 6.0), 14.0 + k, col(0.0, 0.0, 0.0, 0.04));
    }
    fill_rr(rt, br, r, 13.0, if dark { col(0.2, 0.2, 0.21, 1.0) } else { col(0.96, 0.96, 0.96, 1.0) });
    text(rt, br, &sh.title, &a().f.f13c, rf(x + 16.0, y + 20.0, x + wd - 16.0, y + 40.0), pal.text);
    if let Some(ml) = &ml {
        br.SetColor(&pal.text);
        rt.DrawTextLayout(pt(x + 20.0, y + 46.0), ml, br, D2D1_DRAW_TEXT_OPTIONS_NONE);
    }
    if sh.campo {
        // o campo do pedido
        let fr = rf(x + 16.0, y + 46.0 + mh + 14.0, x + wd - 16.0, y + 46.0 + mh + 42.0);
        fill_rr(rt, br, fr, 7.0, if dark { col(0.0, 0.0, 0.0, 0.25) } else { col(1.0, 1.0, 1.0, 1.0) });
        let ac = accent();
        stroke_rr(rt, br, inflate(fr, 1.0), 8.0, col(ac.r, ac.g, ac.b, 0.6), 2.0);
        let trr = rf(fr.left + 9.0, fr.top, fr.right - 9.0, fr.bottom);
        if a().ia_campo.is_empty() {
            text(rt, br, &tr("Ex.: organize em tópicos, traduza para o inglês…"), &a().f.f13, trr, pal.text3);
        }
        let tf = a().f.f13.clone();
        let mut campo = std::mem::take(&mut a().ia_campo);
        text_field(rt, br, &mut campo, &tf, trr, pal.text, true, false);
        a().ia_campo = campo;
    }
    let by = y + h - 16.0 - 28.0;
    let bw = (wd - 44.0) / 2.0;
    a().sheet_cancel = if sh.aviso { rf(0.0, 0.0, 0.0, 0.0) } else { rf(x + 16.0, by, x + 16.0 + bw, by + 28.0) };
    a().sheet_ok = if sh.aviso { rf(x + (wd - bw) / 2.0, by, x + (wd + bw) / 2.0, by + 28.0) } else { rf(x + wd - 16.0 - bw, by, x + wd - 16.0, by + 28.0) };
    if !sh.aviso {
        fill_rr(rt, br, a().sheet_cancel, 7.0, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.07) });
        text(rt, br, &tr("Cancelar"), &a().f.f13c, a().sheet_cancel, pal.text);
    }
    // apagar: vermelho; os outros (pedir à IA, avisos): a cor de destaque do sistema
    fill_rr(rt, br, a().sheet_ok, 7.0, if sh.campo || sh.aviso { col(0.0, 0.48, 1.0, 1.0) } else { col(1.0, 0.27, 0.23, 1.0) });
    text(rt, br, &sh.ok, &a().f.f13c, a().sheet_ok, col(1.0, 1.0, 1.0, 1.0));
}
unsafe fn draw_drag_ghost(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    if !a().dragging {
        return;
    }
    let Some(n) = note(a().drag_note) else { return };
    let t = n.title();
    let wd = (text_w(&a().f.f13b, &t) + 24.0).min(220.0);
    let at = a().drag_at;
    let r = rf(at.x + 8.0, at.y - 12.0, at.x + 8.0 + wd, at.y + 14.0);
    fill_rr(rt, br, r, 7.0, if a().dark { col(0.25, 0.25, 0.26, 0.95) } else { col(1.0, 1.0, 1.0, 0.95) });
    stroke_rr(rt, br, r, 7.0, pal.line, 1.0);
    text(rt, br, &t, &a().f.f13b, rf(r.left + 12.0, r.top, r.right - 8.0, r.bottom), pal.text);
}
unsafe fn draw_ia(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    if !a().ia_on || editor::current().is_null() {
        return;
    }
    let (cw, ch) = client_dip();
    let t = (GetTickCount64() - a().ia_t0) as f64;
    let txt = a().ia_rotulo.clone();
    let tw = text_w(&a().f.f13, &txt) + 56.0;
    let x0 = ed_l() + (cw - ed_l() - tw) / 2.0;
    let y0 = ch - 54.0;
    let r = rf(x0, y0, x0 + tw, y0 + 34.0);
    // o brilho colorido em volta da cápsula (as cores do Apple Intelligence, girando)
    let an = (t / 900.0) as f32;
    let mid = pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let stops = [(0.0, col(1.0, 0.62, 0.1, 1.0)), (0.3, col(1.0, 0.24, 0.42, 1.0)), (0.55, col(0.74, 0.33, 0.95, 1.0)), (0.8, col(0.4, 0.45, 1.0, 1.0)), (1.0, col(0.15, 0.55, 1.0, 1.0))];
    let lg = linear(rt, &stops, pt(mid.x + an.cos() * tw / 2.0, mid.y + an.sin() * 17.0), pt(mid.x - an.cos() * tw / 2.0, mid.y - an.sin() * 17.0));
    let dark = a().dark;
    for k in (1..=5).rev() {
        let k = k as f32;
        fill_rr(rt, br, rf(r.left - k, r.top - k + 3.0, r.right + k, r.bottom + k + 3.0), 17.0 + k, col(0.0, 0.0, 0.0, if dark { 0.1 } else { 0.035 }));
    }
    fill_rr(rt, br, r, 17.0, if dark { col(0.17, 0.17, 0.18, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
    if let Some(lg) = lg {
        lg.SetOpacity(0.75 + 0.25 * (t / 320.0).sin() as f32);
        rt.DrawRoundedRectangle(&rr(inflate(r, -0.75), 16.25, 16.25), &lg, 1.5, None);
        lg.SetOpacity(1.0);
        let lb: ID2D1Brush = lg.cast().unwrap();
        if !simbolo::draw(rt, "apple.intelligence", rf(r.left + 12.0, mid.y - 8.0, r.left + 28.0, mid.y + 8.0), &lb) {
            rt.FillEllipse(&ell(pt(r.left + 20.0, mid.y), 6.0, 6.0), &lb);
        }
    }
    text(rt, br, &txt, &a().f.f13, rf(r.left + 36.0, r.top, r.right - 10.0, r.bottom), pal.text2);
}
// ---- folha de desenho
fn sketch_layout() {
    let (cw, ch) = client_dip();
    let (wd, h) = ((cw - 40.0).min(640.0), (ch - 40.0).min(480.0));
    let (x, y) = ((cw - wd) / 2.0, TOOLBAR_H.max((ch - h) / 2.0));
    let f13 = a().f.f13.clone();
    let sk = &mut a().sk;
    sk.panel = rf(x, y, x + wd, y + h);
    sk.canvas = rf(x + 16.0, y + 44.0, x + wd - 16.0, y + h - 58.0);
    let by = y + h - 44.0;
    for k in 0..5 {
        sk.sw[k] = rf(x + 18.0 + k as f32 * 30.0, by + 2.0, x + 42.0 + k as f32 * 30.0, by + 26.0);
    }
    let bt = |from: &mut f32, t: &str, right: bool| {
        let w_ = text_w(&f13, &tr(t)) + 26.0;
        if right {
            let r = rf(*from - w_, by, *from, by + 28.0);
            *from -= w_ + 8.0;
            r
        } else {
            let r = rf(*from, by, *from + w_, by + 28.0);
            *from += w_ + 8.0;
            r
        }
    };
    let mut bx = x + 18.0 + 150.0 + 10.0;
    sk.b_undo = bt(&mut bx, "Desfazer", false);
    sk.b_clear = bt(&mut bx, "Limpar", false);
    let mut rx = x + wd - 16.0;
    sk.b_insert = bt(&mut rx, "Inserir", true);
    sk.b_cancel = bt(&mut rx, "Cancelar", true);
}
unsafe fn sketch_strokes(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, o: Ponto, k: f32) {
    let rs = round_stroke();
    for s in &a().sk.strokes {
        br.SetColor(&SK_COLORS[s.color]);
        let p = |i: usize| pt(o.x + s.pts[i].x * k, o.y + s.pts[i].y * k);
        if s.pts.len() == 1 {
            rt.FillEllipse(&ell(p(0), SK_PEN * k / 2.0, SK_PEN * k / 2.0), br);
            continue;
        }
        let Ok(g) = d2d().CreatePathGeometry() else { continue };
        let Ok(sk) = g.Open() else { continue };
        sk.BeginFigure(p(0), D2D1_FIGURE_BEGIN_HOLLOW);
        for i in 1..s.pts.len() - 1 {
            // curva suave pelos pontos médios
            let (a_, b) = (p(i), p(i + 1));
            sk.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: a_, point2: pt((a_.x + b.x) / 2.0, (a_.y + b.y) / 2.0) });
        }
        sk.AddLine(p(s.pts.len() - 1));
        sk.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sk.Close();
        rt.DrawGeometry(&g, br, SK_PEN * k, rs.as_ref());
    }
}
unsafe fn draw_sketch(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) {
    if !a().sk.on {
        return;
    }
    sketch_layout();
    let (cw, ch) = client_dip();
    let dark = a().dark;
    br.SetColor(&col(0.0, 0.0, 0.0, if dark { 0.35 } else { 0.15 }));
    rt.FillRectangle(&rf(0.0, 0.0, cw, ch), br);
    let p = a().sk.panel;
    for k in (1..=6).rev() {
        let k = k as f32;
        fill_rr(rt, br, rf(p.left - k, p.top - k + 4.0, p.right + k, p.bottom + k + 6.0), 16.0 + k, col(0.0, 0.0, 0.0, 0.04));
    }
    fill_rr(rt, br, p, 16.0, if dark { col(0.17, 0.17, 0.18, 1.0) } else { col(0.965, 0.965, 0.97, 1.0) });
    text(rt, br, &tr("Desenho"), &a().f.f13c, rf(p.left, p.top + 12.0, p.right, p.top + 34.0), pal.text);
    let cv = a().sk.canvas;
    fill_rr(rt, br, cv, 8.0, col(1.0, 1.0, 1.0, 1.0));
    stroke_rr(rt, br, cv, 8.0, col(0.0, 0.0, 0.0, 0.12), 1.0);
    rt.PushAxisAlignedClip(&cv, D2D1_ANTIALIAS_MODE_ALIASED);
    sketch_strokes(rt, br, pt(cv.left, cv.top), 1.0);
    rt.PopAxisAlignedClip();
    if a().sk.strokes.is_empty() {
        text(rt, br, &tr("Desenhe aqui com o mouse ou a caneta"), &a().f.f13c, cv, col(0.0, 0.0, 0.0, 0.3));
    }
    for k in 0..5 {
        let s = a().sk.sw[k];
        let m = pt((s.left + s.right) / 2.0, (s.top + s.bottom) / 2.0);
        br.SetColor(&SK_COLORS[k]);
        rt.FillEllipse(&ell(m, 9.0, 9.0), br);
        if k == a().sk.color {
            br.SetColor(&pal.text);
            rt.DrawEllipse(&ell(m, 12.0, 12.0), br, 1.5, None);
        }
    }
    let any = !a().sk.strokes.is_empty();
    let button = |r: RectF, t: &str, primary: bool, en: bool| {
        fill_rr(rt, br, r, 8.0, if primary {
            accent()
        } else if dark {
            col(1.0, 1.0, 1.0, 0.14)
        } else {
            col(0.0, 0.0, 0.0, 0.07)
        });
        text(rt, br, &tr(t), &a().f.f13c, r, if primary { col(0.0, 0.0, 0.0, if en { 0.85 } else { 0.35 }) } else if en { pal.text } else { pal.text3 });
    };
    let sk = &a().sk;
    button(sk.b_undo, "Desfazer", false, any);
    button(sk.b_clear, "Limpar", false, any);
    button(sk.b_cancel, "Cancelar", false, true);
    button(sk.b_insert, "Inserir", true, any);
}
/// grava o desenho (recortado em volta do que foi desenhado, com folga) como PNG em 2x e anexa na nota
fn sketch_insert() {
    if a().sk.strokes.is_empty() {
        a().sk = Sketch::default();
        focus_editor();
        return;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (1e9f32, 1e9f32, -1e9f32, -1e9f32);
    for p in a().sk.strokes.iter().flat_map(|s| s.pts.iter()) {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    let cv = a().sk.canvas;
    let m = 16.0;
    let (x0, y0, x1, y1) = ((x0 - m).max(0.0), (y0 - m).max(0.0), (x1 + m).min(cv.right - cv.left), (y1 + m).min(cv.bottom - cv.top));
    let (wd, h, sc) = ((x1 - x0).max(40.0), (y1 - y0).max(30.0), 2.0f32);
    let path = format!("{}\\desenho-{:x}.png", attach_dir(), now());
    let ok = (|| -> Result<()> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bmp = wic.CreateBitmap((wd * sc) as u32, (h * sc) as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, ..Default::default() };
            let rt = d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
            let br = rt.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None)?;
            rt.BeginDraw();
            rt.Clear(Some(&col(1.0, 1.0, 1.0, 1.0))); // papel branco: o desenho aparece igual no claro e no escuro
            sketch_strokes(&rt, &br, pt(-x0 * sc, -y0 * sc), sc);
            rt.EndDraw(None, None)?;
            app2d::salvar_png(&bmp, &path)
        }
    })()
    .is_ok();
    a().sk = Sketch::default();
    if ok {
        editor::insert_attachment(&path);
    }
    focus_editor();
    invalidate();
}
fn sketch_mouse(m: u32, p: Ponto) -> bool {
    if !a().sk.on {
        return false;
    }
    sketch_layout();
    let cv = a().sk.canvas;
    let mut q = pt(p.x - cv.left, p.y - cv.top);
    let sk = &mut a().sk;
    match m {
        WM_LBUTTONDOWN => {
            if inr(&cv, p) {
                sk.strokes.push(Stroke { pts: vec![q], color: sk.color });
                sk.drawing = true;
                unsafe {
                    SetCapture(a().hwnd);
                }
            } else if inr(&sk.b_undo, p) {
                sk.strokes.pop();
            } else if inr(&sk.b_clear, p) {
                sk.strokes.clear();
            } else if inr(&sk.b_cancel, p) {
                *sk = Sketch::default();
                focus_editor();
            } else if inr(&sk.b_insert, p) {
                sketch_insert();
            } else if let Some(k) = sk.sw.iter().position(|r| inr(r, p)) {
                sk.color = k;
            }
        }
        WM_MOUSEMOVE if sk.drawing => {
            q = pt(q.x.clamp(0.0, cv.right - cv.left), q.y.clamp(0.0, cv.bottom - cv.top));
            if let Some(s) = sk.strokes.last_mut() {
                let l = *s.pts.last().unwrap();
                if (q.x - l.x).hypot(q.y - l.y) >= 0.8 {
                    s.pts.push(q);
                }
            }
        }
        WM_LBUTTONUP => {
            sk.drawing = false;
            unsafe {
                if GetCapture() == a().hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
        _ => {}
    }
    invalidate();
    true
}

/// o quadro inteiro (janela ou --captura)
unsafe fn render(rt: &ID2D1RenderTarget) {
    let pal = colors();
    let (cw, ch) = client_dip();
    let Ok(br) = rt.CreateSolidColorBrush(&pal.text, None) else { return };
    layout_buttons();
    // a lateral: o acrílico do DWM (com a Composição; sem ela, chapado) com o véu por cima; lista e editor sólidos
    // (Windows 10: sem o quadro do DWM não há acrílico atrás da lateral, que ficava preta; chapado também)
    if GFX.get().is_none() || cantos_win10() {
        br.SetColor(&acrilico());
        rt.FillRectangle(&rf(0.0, 0.0, side_w(), ch), &br);
    }
    br.SetColor(&pal.side);
    rt.FillRectangle(&rf(0.0, 0.0, side_w(), ch), &br);
    let gal = a().gallery;
    if gal {
        br.SetColor(&pal.editor);
        rt.FillRectangle(&rf(side_w(), 0.0, cw, ch), &br);
    } else {
        br.SetColor(&pal.list);
        rt.FillRectangle(&rf(list_l(), 0.0, list_r(), ch), &br);
        br.SetColor(&pal.editor);
        rt.FillRectangle(&rf(list_r(), 0.0, cw, ch), &br);
    }
    // conteúdo
    let ed_area = rf(ed_l(), TOOLBAR_H, cw, ch);
    if gal && !a().gallery_open {
        draw_gallery(rt, &br, &pal);
    } else {
        if !gal {
            draw_list(rt, &br, &pal);
        }
        if !editor::current().is_null() {
            editor::draw(rt, ed_area);
        }
    }
    // barras de cima (por cima do conteúdo rolado)
    if gal {
        br.SetColor(&pal.editor);
        rt.FillRectangle(&rf(side_w(), 0.0, cw, TOOLBAR_H), &br);
    } else {
        br.SetColor(&pal.list);
        rt.FillRectangle(&rf(list_l(), 0.0, list_r(), TOOLBAR_H), &br);
        br.SetColor(&pal.editor);
        rt.FillRectangle(&rf(list_r(), 0.0, cw, TOOLBAR_H), &br);
    }
    // divisórias (macOS 26: quase somem)
    let dark = a().dark;
    br.SetColor(&if mac26() {
        if dark {
            col(1.0, 1.0, 1.0, 0.07)
        } else {
            col(0.0, 0.0, 0.0, 0.055)
        }
    } else if dark {
        col(0.0, 0.0, 0.0, 0.6)
    } else {
        col(0.0, 0.0, 0.0, 0.1)
    });
    if !a().side_hidden {
        rt.FillRectangle(&rf(side_w() - 0.5, 0.0, side_w() + 0.5, ch), &br);
    }
    if !gal {
        rt.FillRectangle(&rf(list_r() - 0.5, 0.0, list_r() + 0.5, ch), &br);
    }
    if a().list_scroll > 0.0 && !gal {
        br.SetColor(&pal.line);
        rt.FillRectangle(&rf(list_l(), TOOLBAR_H - 0.5, list_r(), TOOLBAR_H + 0.5), &br);
    }
    if semaforo::leopard() {
        leopard::metal(rt, rf(0.0, 0.0, cw, TOOLBAR_H), a().active, false, true, 0.0);
    }
    draw_sidebar(rt, &br, &pal);
    draw_lights(rt, &br);
    draw_toolbar_buttons(rt, &br, &pal);
    draw_format_panel(rt, &br, &pal);
    draw_drag_ghost(rt, &br, &pal);
    draw_ia(rt, &br, &pal);
    draw_sheet(rt, &br, &pal);
    draw_sketch(rt, &br, &pal);
}
/// a janela desenhada pela Composição (finder/gfx.cpp): a barra lateral mostra o acrílico do DWM, como no C++
static GFX: Global<Option<comum::tahoe::Gfx>> = Global::new(None);
static SOMBRA: Global<Option<comum::tahoe::Shadow>> = Global::new(None);
fn sombra_update() {
    if let Some(sh) = SOMBRA.get().as_mut() {
        sh.update();
    }
}
unsafe fn paint_gfx(g: &comum::tahoe::Gfx) {
    let h = a().hwnd;
    let Some(dc) = g.begin(GetDpiForWindow(h) as f32) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    a().rt = Some(rt.clone());
    rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
    // os cantos redondos da janela (16 no Tahoe e no Golden Gate, 12 no Sequoia): sem isso o conteúdo ia até o canto
    // reto e sobrava um pedaço branco fora do arco da borda
    let (cw, ch) = client_dip();
    let r_ = if IsZoomed(h).as_bool() {
        0.0
    } else if semaforo::liquid() {
        16.0
    } else {
        12.0
    };
    let mut pushed = false;
    if r_ > 0.0 {
        if let Ok(f) = rt.GetFactory() {
            if let Ok(g) = f.CreateRoundedRectangleGeometry(&rr(rf(0.0, 0.0, cw, ch), r_, r_)) {
                let lp = D2D1_LAYER_PARAMETERS {
                    contentBounds: rf(-1e9, -1e9, 1e9, 1e9),
                    geometricMask: std::mem::ManuallyDrop::new(Some(g.cast().unwrap())),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: comum::mat::ident(),
                    opacity: 1.0,
                    opacityBrush: std::mem::ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS_NONE,
                };
                rt.PushLayer(&lp, None);
                std::mem::ManuallyDrop::into_inner(lp.geometricMask);
                pushed = true;
            }
        }
    }
    render(&rt);
    if pushed {
        rt.PopLayer();
        if cantos_win10() {
            // o contorno do Mac (no Windows 11 é a borda fina do DWM): Sequoia, um fio escuro por fora e, no escuro, um
            // claro por dentro (o mesmo de tahoe::sequoia_rim, no retângulo arredondado do recorte acima)
            let dark = a().dark;
            if semaforo::liquid() {
                br_rim(&rt, rf(0.5, 0.5, cw - 0.5, ch - 0.5), r_ - 0.5, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.16) });
            } else {
                br_rim(&rt, rf(0.5, 0.5, cw - 0.5, ch - 0.5), r_ - 0.5, if dark { col(0.0, 0.0, 0.0, 0.85) } else { col(0.0, 0.0, 0.0, 0.22) });
                if dark {
                    br_rim(&rt, rf(1.5, 1.5, cw - 1.5, ch - 1.5), r_ - 1.5, col(1.0, 1.0, 1.0, 0.13));
                }
            }
        }
    }
    let _ = g.end();
}
unsafe fn br_rim(rt: &ID2D1RenderTarget, r: RectF, raio: f32, c: Cor) {
    if let Ok(b) = rt.CreateSolidColorBrush(&c, None) {
        rt.DrawRoundedRectangle(&rr(r, raio, raio), &b, 1.0, None);
    }
}
/// Windows 10: o DWM não arredonda (DWMWCP_ROUND só existe no 11) e pintava o retângulo inteiro, preto, por trás dos
/// cantos já recortados acima e da lateral transparente. Aqui a janela fica sem o quadro do DWM (quadro_win10) e desenha
/// o próprio contorno. No Windows 11 nada muda.
fn cantos_win10() -> bool {
    !comum::squircle::win11() && GFX.get().is_some() && !semaforo::leopard()
}
// A lateral deixa o acrílico do DWM à mostra. Como no Finder, a cor de destaque
// da barra nativa não deve aparecer por trás dos botões da janela (#1159).
fn frame_colors(h: HWND, dark: bool) {
    let dm = BOOL::from(dark);
    let border = if dark { app2d::colorref(88, 88, 92) } else { app2d::colorref(196, 196, 200) };
    let caption = DWMWA_COLOR_NONE;
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dm as *const _ as *const c_void, 4);
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &border as *const _ as *const c_void, 4);
        if DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, &caption as *const _ as *const c_void, 4).is_err() {
            let side = if dark { app2d::colorref(32, 34, 38) } else { app2d::colorref(236, 236, 240) };
            let _ = DwmSetWindowAttribute(h, DWMWA_CAPTION_COLOR, &side as *const _ as *const c_void, 4);
        }
    }
}
fn quadro_win10(h: HWND) {
    if comum::squircle::win11() {
        return;
    }
    let w10 = cantos_win10();
    let p = if w10 { DWMNCRP_DISABLED } else { DWMNCRP_USEWINDOWSTYLE };
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY, &p as *const _ as *const c_void, 4);
    }
    if let Some(sh) = SOMBRA.get().as_mut() {
        sh.set_radius(if !w10 {
            0.0
        } else if semaforo::liquid() {
            16.0
        } else {
            12.0
        });
    }
}
fn paint() {
    unsafe {
        if let Some(g) = GFX.get().as_ref() {
            paint_gfx(g);
            return;
        }
        let h = a().hwnd;
        if a().rt.is_none() {
            let mut rc = RECT::default();
            let _ = GetClientRect(h, &mut rc);
            let dpi = GetDpiForWindow(h) as f32;
            let props = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: dpi, dpiY: dpi, ..Default::default() };
            let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: h, pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
            let Ok(r) = d2d().CreateHwndRenderTarget(&props, &hp) else { return };
            r.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            a().rt = r.cast().ok();
            a().hrt = Some(r);
        }
        let Some(rt) = a().rt.clone() else { return };
        rt.BeginDraw();
        render(&rt);
        if let Err(e) = rt.EndDraw(None, None) {
            if e.code() == D2DERR_RECREATE_TARGET {
                a().rt = None;
                a().hrt = None;
            }
        }
    }
}

// ---- ações
fn save_state() {
    if a().capture || a().state_path.is_empty() {
        return;
    }
    unsafe {
        let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let _ = GetWindowPlacement(a().hwnd, &mut wp);
        let r = wp.rcNormalPosition;
        let sel = note(a().sel).map(|n| n.id.clone()).unwrap_or_default();
        let l = vec![
            format!("janela={} {} {} {} {}", r.left, r.top, r.right, r.bottom, (wp.showCmd == SW_SHOWMAXIMIZED.0 as u32) as i32),
            format!("lateral={} {}", a().side_w, a().side_hidden as i32),
            format!("lista={}", a().list_w),
            format!("galeria={}", a().gallery as i32),
            format!("pasta={}", a().folder),
            format!("nota={sel}"),
        ];
        app2d::write_lines(std::path::Path::new(&a().state_path), &l);
    }
}
fn save_soon() {
    if !a().hwnd.0.is_null() {
        unsafe {
            SetTimer(a().hwnd, T_SAVE, 600, None);
        }
    }
}
fn refresh() {
    build_side();
    build_rows();
    if a().gallery {
        build_cards();
    }
    invalidate();
}
fn reveal_sel() {
    let h = client_dip().1;
    let sel = a().sel;
    if a().gallery {
        if let Some(c) = a().cards.iter().find(|c| c.n == sel) {
            let t = c.thumb;
            if t.top - 40.0 < a().list_scroll + TOOLBAR_H {
                a().list_scroll = (t.top - TOOLBAR_H - 40.0).max(0.0);
            }
            if t.bottom + CARD_TEXT > a().list_scroll + h {
                a().list_scroll = t.bottom + CARD_TEXT - h + 8.0;
            }
        }
        return;
    }
    if let Some(r) = a().rows.iter().find(|r| !r.header && r.n == sel).cloned() {
        if r.y - a().list_scroll < TOOLBAR_H + 4.0 {
            a().list_scroll = (r.y - TOOLBAR_H - 34.0).max(0.0);
        }
        if r.y + r.h - a().list_scroll > h {
            a().list_scroll = r.y + r.h - h + 4.0;
        }
    }
}
fn alive(n: *mut Note) -> bool {
    store().notes.iter().any(|x| &**x as *const Note == n)
}
fn reler_aberta() -> bool {
    let mudou = note(editor::current()).is_some_and(recarrega);
    if mudou {
        editor::recarregada();
    }
    mudou
}
/// o que as outras janelas do Notas gravaram, também na nota aberta
fn reler() {
    let aberta = reler_aberta();
    if !a().quick && (sync(editor::current()) || aberta) {
        build_rows();
        if !a().sel.is_null() && !a().visible.contains(&a().sel) && !alive(a().sel) {
            a().sel = std::ptr::null_mut();
            editor::set_note(std::ptr::null_mut());
        }
        editor::invalidate();
        refresh();
    }
    if aberta {
        invalidate();
    }
}
/// notas vazias somem quando você sai delas (como no Mac)
fn drop_if_empty(n: *mut Note) {
    if n.is_null() || n == a().sel || !alive(n) {
        return;
    }
    recarrega(note(n).unwrap()); // vazia aqui, mas talvez escrita na outra janela
    if !note(n).unwrap().empty() {
        return;
    }
    if editor::current() == n {
        editor::set_note(std::ptr::null_mut());
    }
    remove_note(n);
}
fn select_note(n: *mut Note, keep_scroll: bool) {
    let old = a().sel;
    a().sel = n;
    editor::set_note(n);
    editor::set_search(&if searching() { a().search.string() } else { String::new() });
    if old != n {
        drop_if_empty(old);
    }
    refresh();
    if !keep_scroll {
        reveal_sel();
    }
    save_soon();
}
fn select_folder(id: &str) {
    a().folder = id.into();
    a().list_scroll = 0.0;
    if a().search_open {
        a().search_open = false;
        a().search.set_text("", false);
    }
    a().gallery_open = false;
    let old = a().sel;
    a().sel = std::ptr::null_mut();
    build_rows();
    let mut first = a().visible.first().copied().unwrap_or(std::ptr::null_mut());
    if !old.is_null() && a().visible.contains(&old) && !note(old).unwrap().empty() {
        first = old;
    }
    a().sel = first;
    editor::set_note(first);
    editor::set_search("");
    drop_if_empty(old);
    refresh();
    save_soon();
}
fn target_folder_for_new() -> String {
    if matches!(a().folder.as_str(), "todas" | "apagadas") || searching() {
        "notas".into()
    } else {
        a().folder.clone()
    }
}
fn new_note_cmd() {
    if a().search_open {
        a().search_open = false;
        a().search.set_text("", false);
    }
    if a().folder == "apagadas" {
        a().folder = "notas".into();
    }
    // já está numa nota vazia: só põe o cursor nela
    if let Some(s) = note(a().sel) {
        if s.empty() && s.folder == target_folder_for_new() {
            a().focus = Focus::Editor;
            editor::focus(true);
            invalidate();
            return;
        }
    }
    let n = new_note(&target_folder_for_new());
    if note(n).unwrap().folder == "math" {
        note(n).unwrap().paras.push(Para::body());
    }
    if a().gallery {
        a().gallery_open = true;
    }
    select_note(n, false);
    a().focus = Focus::Editor;
    editor::focus(true);
    editor::place_caret_at_end();
    invalidate();
}
fn move_note(n: *mut Note, folder: &str) {
    let Some(nt) = note(n) else { return };
    if nt.folder == folder {
        return;
    }
    if folder == "apagadas" {
        nt.prev_folder = nt.folder.clone();
        nt.deleted = now();
        nt.pinned = false;
    } else {
        nt.deleted = 0;
    }
    nt.folder = folder.into();
    nt.dirty = true;
    save_note(nt);
}
fn pick_next(idx: usize) {
    build_rows();
    let next = if a().visible.is_empty() { std::ptr::null_mut() } else { a().visible[idx.min(a().visible.len() - 1)] };
    a().sel = std::ptr::null_mut();
    select_note(next, false);
}
fn delete_note_cmd(n: *mut Note) {
    let Some(nt) = note(n) else { return };
    let idx = a().visible.iter().position(|&x| x == n).unwrap_or(0);
    if nt.folder == "apagadas" {
        a().sheet = Sheet {
            on: true,
            title: tr("Apagar esta nota definitivamente?"),
            msg: tr("Esta ação não pode ser desfeita."),
            ok: tr("Apagar"),
            act: Some(Rc::new(move || {
                if editor::current() == n {
                    editor::set_note(std::ptr::null_mut());
                }
                if a().sel == n {
                    a().sel = std::ptr::null_mut();
                }
                remove_note(n);
                pick_next(idx);
            })),
            ..Default::default()
        };
        invalidate();
        return;
    }
    if nt.empty() {
        if editor::current() == n {
            editor::set_note(std::ptr::null_mut());
        }
        a().sel = std::ptr::null_mut();
        remove_note(n);
    } else {
        move_note(n, "apagadas");
    }
    pick_next(idx);
}
fn recover_note(n: *mut Note) {
    let Some(nt) = note(n) else { return };
    let to = if nt.prev_folder.is_empty() || find_folder(&nt.prev_folder).is_none() { "notas".to_string() } else { nt.prev_folder.clone() };
    move_note(n, &to);
    build_rows();
    select_note(a().visible.first().copied().unwrap_or(std::ptr::null_mut()), false);
}
fn start_rename(id: &str) {
    if id == "todas" || id == "apagadas" {
        return;
    }
    a().rename_id = id.into();
    let nm = folder_name(id);
    a().rename.set_text(&nm, true);
    a().focus = Focus::Rename;
    editor::focus(false);
    invalidate();
}
fn commit_rename() {
    if a().focus != Focus::Rename {
        return;
    }
    let t = a().rename.string().trim_end().to_string();
    if let Some(f) = find_folder(&a().rename_id.clone()) {
        if !t.is_empty() {
            f.name = t;
            save_folders();
        }
    }
    a().focus = Focus::Side;
    refresh();
}
fn new_folder_cmd() {
    a().side_hidden = false;
    let base = tr("Nova Pasta");
    let mut name = base.clone();
    let mut k = 2;
    while store().folders.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) {
        name = format!("{base} {k}");
        k += 1;
    }
    let id = format!("p{:x}", now());
    store().folders.push(NFolder { id: id.clone(), name, sort: 0, group: true });
    save_folders();
    select_folder(&id);
    start_rename(&id);
}
fn delete_folder_cmd(id: &str) {
    let Some(f) = find_folder(id) else { return };
    if ["notas", "mac", "math", "rapidas"].contains(&id) {
        return;
    }
    let id = id.to_string();
    a().sheet = Sheet {
        on: true,
        title: format!("{}{}{}?", tr("Apagar a pasta “"), f.name, tr("”")),
        msg: tr("As notas desta pasta vão para Apagadas Recentemente."),
        ok: tr("Apagar"),
        act: Some(Rc::new(move || {
            let ns: Vec<*mut Note> = store().notes.iter_mut().filter(|n| n.folder == id).map(|n| &mut **n as *mut Note).collect();
            for n in ns {
                move_note(n, "apagadas");
            }
            store().folders.retain(|f| f.id != id);
            save_folders();
            select_folder("notas");
        })),
        ..Default::default()
    };
    invalidate();
}
fn screen_pt(x: f32, y: f32) -> POINT {
    app2d::to_screen(a().hwnd, (x * a().scale) as i32, (y * a().scale) as i32)
}
fn copy_text(s: &str) {
    clipboard_set_text(a().hwnd, s);
}
fn note_menu(n: *mut Note, sp: POINT) {
    let Some(nt) = note(n) else { return };
    let mut ids: Vec<String> = Vec::new();
    let items = if nt.folder == "apagadas" {
        vec![Item::new(tr("Recuperar"), 10), Item::new(tr("Apagar Definitivamente"), 11), Item::sep(), Item::new(tr("Copiar Texto"), 12)]
    } else {
        let mut sub = Vec::new();
        let mut add = |id: &str, label: String| {
            ids.push(id.into());
            sub.push(Item::new(label, 100 + ids.len() as i32 - 1).checked(id == nt.folder));
        };
        add("notas", folder_name("notas"));
        add("math", folder_name("math"));
        for f in store().folders.clone() {
            if !["notas", "mac", "math"].contains(&f.id.as_str()) {
                add(&f.id, folder_name(&f.id));
            }
        }
        add("mac", tr("Notas (No Meu Mac)"));
        vec![
            Item::new(tr(if nt.pinned { "Desafixar Nota" } else { "Fixar Nota" }), 1),
            Item::sep(),
            Item::new(tr("Apagar"), 2).shortcut("Delete"),
            Item::new(tr("Duplicar"), 3),
            Item::new(tr("Mover para"), 0).sub(sub),
            Item::sep(),
            Item::new(tr("Copiar Texto"), 12),
        ]
    };
    let id = ctxmenu::show_items(a().hwnd, sp, &items);
    match id {
        1 => {
            nt.pinned = !nt.pinned;
            nt.dirty = true;
            save_note(nt);
            refresh();
        }
        2 | 11 => delete_note_cmd(n),
        3 => {
            let d = new_note(&nt.folder);
            let dn = note(d).unwrap();
            dn.paras = nt.paras.clone();
            if let Some(p0) = dn.paras.first_mut() {
                let a0 = p0.at.last().copied().unwrap_or(0);
                p0.text.extend(tr(" (cópia)").encode_utf16());
                p0.at.resize(p0.text.len(), a0);
            }
            dn.dirty = true;
            save_note(dn);
            select_note(d, false);
        }
        10 => recover_note(n),
        12 => copy_text(&nt.plain_text()),
        x if x >= 100 && ((x - 100) as usize) < ids.len() => {
            move_note(n, &ids[(x - 100) as usize]);
            build_rows();
            if a().sel == n && !a().visible.contains(&n) {
                select_note(a().visible.first().copied().unwrap_or(std::ptr::null_mut()), false);
            } else {
                refresh();
            }
        }
        _ => {}
    }
    invalidate();
}
fn folder_menu(fid: &str, sp: POINT) {
    let f = find_folder(if fid == "todas" { "notas" } else { fid });
    let user = !["notas", "mac", "math", "rapidas", "todas", "apagadas"].contains(&fid);
    let mut items = vec![Item::new(tr("Nova Pasta"), 1).shortcut("Ctrl+Shift+N")];
    if user {
        items.push(Item::new(tr("Renomear Pasta"), 2));
        items.push(Item::new(tr("Apagar Pasta"), 3));
    }
    if fid == "apagadas" {
        items.push(Item::new(tr("Apagar Tudo"), 7));
    }
    if let Some(f) = &f {
        if fid != "apagadas" {
            items.push(Item::sep());
            items.push(Item::new(tr("Ordenar Pasta Por"), 0).sub(vec![Item::new(tr("Data de Edição"), 4).checked(f.sort == 0), Item::new(tr("Data de Criação"), 5).checked(f.sort == 1), Item::new(tr("Título"), 6).checked(f.sort == 2)]));
            items.push(Item::new(tr("Agrupar por Data"), 8).disabled(f.sort == 2).checked(f.group && f.sort != 2));
        }
    }
    let id = ctxmenu::show_items(a().hwnd, sp, &items);
    match id {
        1 => new_folder_cmd(),
        2 => start_rename(fid),
        3 => delete_folder_cmd(fid),
        4..=6 => {
            if let Some(f) = f {
                f.sort = id - 4;
                save_folders();
                refresh();
            }
        }
        8 => {
            if let Some(f) = f {
                f.group = !f.group;
                save_folders();
                refresh();
            }
        }
        7 => {
            a().sheet = Sheet {
                on: true,
                title: tr("Apagar todas as notas de Apagadas Recentemente?"),
                msg: tr("Esta ação não pode ser desfeita."),
                ok: tr("Apagar"),
                act: Some(Rc::new(|| {
                    let del: Vec<*mut Note> = store().notes.iter_mut().filter(|n| n.folder == "apagadas").map(|n| &mut **n as *mut Note).collect();
                    for n in del {
                        if editor::current() == n {
                            editor::set_note(std::ptr::null_mut());
                        }
                        if a().sel == n {
                            a().sel = std::ptr::null_mut();
                        }
                        remove_note(n);
                    }
                    select_folder("notas");
                })),
                ..Default::default()
            };
        }
        _ => {}
    }
    invalidate();
}
fn open_search() {
    a().search_open = true;
    a().focus = Focus::Search;
    editor::focus(false);
    let n = a().search.text.len() as i32;
    a().search.select(0, n);
    unsafe {
        SetTimer(a().hwnd, T_BLINK, 530, None);
    }
    invalidate();
}
fn close_search() {
    a().search_open = false;
    a().search.set_text("", false);
    editor::set_search("");
    if a().focus == Focus::Search {
        a().focus = Focus::List;
    }
    refresh();
}
fn search_changed() {
    let q = a().search.string();
    editor::set_search(&q);
    editor::invalidate();
    a().list_scroll = 0.0;
    build_rows();
    if searching() && !a().visible.is_empty() && !a().visible.contains(&a().sel) {
        a().sel = a().visible[0];
        editor::set_note(a().sel);
        editor::set_search(&q);
    }
    refresh();
}
fn unavailable_menu(b: B) {
    let r = btn(b).r;
    let items = match b {
        B::Share => vec![Item::new(tr("Copiar Nota"), 1), Item::new(tr("Copiar Título"), 2)],
        B::Lock => vec![Item::new(tr("Bloquear Nota"), 1).disabled(true)],
        B::Collab => vec![Item::new(tr("Colaborar requer iCloud"), 1).disabled(true)],
        B::Audio => vec![Item::new(tr("Gravar Áudio indisponível"), 1).disabled(true)],
        _ => vec![Item::new(tr("Fotos e arquivos indisponíveis"), 1).disabled(true)],
    };
    let id = ctxmenu::show_items(a().hwnd, screen_pt(r.left, r.bottom + 4.0), &items);
    if b == B::Share {
        if let Some(n) = note(editor::current()) {
            match id {
                1 => copy_text(&n.plain_text()),
                2 => copy_text(&n.title()),
                _ => {}
            }
        }
    }
}
fn toggle_sidebar() {
    a().side_hidden = !a().side_hidden;
    if a().gallery {
        build_cards();
    }
    save_soon();
    invalidate();
}
fn set_gallery(on: bool) {
    a().gallery = on;
    a().gallery_open = false;
    a().list_scroll = 0.0;
    if on {
        build_cards();
        a().focus = Focus::List;
        editor::focus(false);
    }
    save_soon();
    invalidate();
}
/// tabela: fora de uma tabela insere uma de 2 × 2; dentro dela, o menu de linhas e colunas
fn table_cmd() {
    if editor::current().is_null() {
        return;
    }
    if editor::in_table() {
        let r = btn(B::Table).r;
        let items = [Item::new(tr("Adicionar Linha"), 1), Item::new(tr("Adicionar Coluna"), 2), Item::sep(), Item::new(tr("Apagar Linha"), 3), Item::new(tr("Apagar Coluna"), 4), Item::sep(), Item::new(tr("Converter em Texto"), 5)];
        let id = ctxmenu::show_items(a().hwnd, screen_pt(r.left, r.bottom + 4.0), &items);
        let ops = [editor::T_ADD_ROW, editor::T_ADD_COL, editor::T_DEL_ROW, editor::T_DEL_COL, editor::T_TO_TEXT];
        if (1..=5).contains(&id) {
            editor::table(ops[(id - 1) as usize]);
        }
    } else {
        editor::insert_table(2, 2);
    }
    focus_editor();
}
/// anexo: Abrir do Windows; vários arquivos de uma vez
fn attach_cmd() {
    if editor::current().is_null() {
        return;
    }
    unsafe {
        if let Ok(d) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) {
            let o = d.GetOptions().unwrap_or_default();
            let _ = d.SetOptions(o | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM);
            let t = wz(&tr("Anexar Arquivo"));
            let _ = d.SetTitle(pc(&t));
            if d.Show(a().hwnd).is_ok() {
                if let Ok(arr) = d.GetResults() {
                    for k in 0..arr.GetCount().unwrap_or(0) {
                        let Ok(it) = arr.GetItemAt(k) else { continue };
                        let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) else { continue };
                        let dst = add_attachment(&from_w(p.as_wide()));
                        CoTaskMemFree(Some(p.0 as *const c_void));
                        if !dst.is_empty() {
                            editor::insert_attachment(&dst);
                        }
                    }
                }
            }
        }
    }
    focus_editor();
}
// ---- Ferramentas de Escrita com IA: o pedido vai para o serviço escolhido para a Siri, numa thread
fn ajuste_da_siri(k: &str, padrao: &str) -> String {
    app2d::read_lines(&data_path("ajustes.txt")).iter().rev().find_map(|l| l.strip_prefix(&format!("{k}=")).map(|v| v.to_string())).unwrap_or(padrao.to_string())
}
fn servico_da_ia() -> usize {
    let p: usize = ajuste_da_siri("siri_provedor", "0").trim().parse().unwrap_or(0);
    if p < siri::PROVEDORES.len() {
        p
    } else {
        0
    }
}
fn aviso(titulo: &str, msg: &str) {
    a().sheet = Sheet { on: true, title: titulo.into(), msg: msg.into(), ok: "OK".into(), aviso: true, ..Default::default() };
    invalidate();
}
fn pede_ia(rotulo: &str, tarefa: &str, juntar: bool) {
    if a().ia_on || editor::current().is_null() {
        return;
    }
    let p = servico_da_ia();
    if p == 0 {
        return;
    }
    let r = editor::ai_take();
    if r.antes.trim().is_empty() {
        aviso(&tr("Ferramentas de Escrita"), &tr("Escreva algo na nota (ou selecione um trecho) antes de usar as Ferramentas de Escrita."));
        return;
    }
    let modelo = ajuste_da_siri("siri_modelo", "");
    let pedido = format!("{tarefa}\n\nText:\n{}", r.antes);
    a().ia_on = true;
    a().ia_t0 = unsafe { GetTickCount64() };
    a().ia_rotulo = rotulo.into();
    a().ia_range = Some((r, juntar));
    unsafe {
        SetTimer(a().hwnd, T_IA, 33, None);
    }
    invalidate();
    let h = a().hwnd.0 as isize;
    std::thread::spawn(move || {
        let sistema = "You are the Writing Tools of a notes app. You receive part of a note written in simple Markdown (# title, ## heading, ### subheading, - bullet list, 1. numbered list, - [ ] checklist, | table | rows). Do what is asked and reply ONLY with the resulting text, in the same simple Markdown and in the same language as the note unless the request says otherwise. No explanations, no preamble, no code fences, no bold or italics.";
        let f = Box::new(IaFeito { g: siri::gera(p, modelo, sistema, &pedido) });
        let raw = Box::into_raw(f);
        unsafe {
            if PostMessageW(HWND(h as *mut c_void), WM_APP_IA, WPARAM(0), LPARAM(raw as isize)).is_err() {
                drop(Box::from_raw(raw));
            }
        }
    });
}
fn ia_pronta(f: Box<IaFeito>) {
    unsafe {
        let _ = KillTimer(a().hwnd, T_IA);
    }
    a().ia_on = false;
    let Some((r, juntar)) = a().ia_range.take() else { return };
    let g = f.g;
    let mut erro = match g.erro {
        0 => String::new(),
        1 => tr("Escolha um serviço de IA em Ajustes do Sistema > Apple Intelligence e Siri."),
        2 => tr("Falta a chave da API. Cole a chave em Ajustes do Sistema > Apple Intelligence e Siri."),
        3 => tr("Não deu para falar com o serviço. Confira a internet."),
        5 => format!("{} ({})", tr("O app não respondeu. Ele está instalado e com a conta entrada?"), g.msg),
        _ => format!("{} {}", tr("O serviço recusou o pedido:"), g.msg),
    };
    let t = g.texto.trim().to_string();
    if erro.is_empty() && t.is_empty() {
        erro = tr("O serviço respondeu sem texto.");
    }
    if erro.is_empty() {
        let md = if juntar { format!("{}\n\n{t}", r.antes) } else { t };
        if !editor::ai_replace(&r, &md) {
            erro = tr("A nota mudou enquanto a IA escrevia. Tente de novo.");
        } else {
            focus_editor();
        }
    }
    if !erro.is_empty() {
        aviso(&tr("Ferramentas de Escrita"), &erro);
    }
    invalidate();
}
fn pedir_ia_livre() {
    a().ia_campo.set_text("", false);
    a().sheet = Sheet {
        on: true,
        title: tr("Pedir à IA"),
        msg: tr("Descreva o que fazer com o texto selecionado (ou com a nota inteira)."),
        ok: tr("Enviar"),
        act: Some(Rc::new(|| {
            let q = a().ia_campo.string();
            if !q.trim().is_empty() {
                pede_ia(&tr("Escrevendo…"), &format!("Request from the user: {q}"), false);
            }
        })),
        campo: true,
        aviso: false,
    };
    invalidate();
}
/// os itens das Ferramentas de Escrita (botão e clique direito): 101-110 IA, 201-206 no computador, 220 abrir os Ajustes
fn itens_escrita() -> Vec<Item> {
    let local = vec![Item::new(tr("Revisar"), 201), Item::sep(), Item::new(tr("Converter em Lista"), 202), Item::new(tr("Converter em Tabela"), 203), Item::sep(), Item::new(tr("MAIÚSCULAS"), 204), Item::new(tr("minúsculas"), 205), Item::new(tr("Iniciais Maiúsculas"), 206)];
    let p = servico_da_ia();
    if p > 0 {
        let on = a().ia_on;
        let mut items = vec![Item::new(format!("{} ({})", tr("Ferramentas de Escrita"), siri::PROVEDORES[p].nome), 0).disabled(true), Item::sep()];
        for (id, l, sep) in [(101, "Revisar", false), (102, "Reescrever", true), (103, "Amigável", false), (104, "Profissional", false), (105, "Conciso", true), (106, "Resumo", false), (107, "Pontos-chave", false), (108, "Lista", false), (109, "Tabela", true), (110, "Pedir à IA…", true)] {
            items.push(Item::new(tr(l), id).disabled(on));
            if sep {
                items.push(Item::sep());
            }
        }
        items.push(Item::new(tr("No computador, sem IA"), 0).sub(local));
        return items;
    }
    let mut items = vec![Item::new(tr("Ferramentas de Escrita (no computador, sem IA)"), 0).disabled(true), Item::sep()];
    items.extend(local);
    items.push(Item::sep());
    items.push(Item::new(tr("Usar IA: escolha um serviço em Ajustes do Sistema > Apple Intelligence e Siri"), 220));
    items
}
/// o item escolhido; false: não era das Ferramentas de Escrita
fn age_escrita(id: i32) -> bool {
    if (201..=206).contains(&id) {
        let kinds = [editor::W_PROOF, editor::W_LIST, editor::W_TABLE, editor::W_UPPER, editor::W_LOWER, editor::W_TITLE];
        editor::transform(kinds[(id - 201) as usize]);
        focus_editor();
        return true;
    }
    if id == 220 {
        shell_open(&exe_dir().join("WacOSSettings.exe").to_string_lossy(), Some("--pagina=inteligencia"));
        return true;
    }
    let t: [(i32, &str, &str, bool); 9] = [
        (101, "Revisando…", "Proofread it: fix spelling, grammar and punctuation. Keep the wording, meaning and formatting.", false),
        (102, "Reescrevendo…", "Rewrite it so it reads better, keeping the meaning and the formatting.", false),
        (103, "Reescrevendo…", "Rewrite it in a friendlier, warmer tone, keeping the meaning and the formatting.", false),
        (104, "Reescrevendo…", "Rewrite it in a more professional tone, keeping the meaning and the formatting.", false),
        (105, "Reescrevendo…", "Make it more concise, keeping the important information and the formatting.", false),
        (106, "Resumindo…", "Write a short summary of it as one paragraph, starting with a '## Summary' heading translated to the note's language.", true),
        (107, "Resumindo…", "List its key points as a short bulleted list, starting with a '## Key Points' heading translated to the note's language.", true),
        (108, "Organizando…", "Organize it as a clear bulleted list (use nested items where it helps).", false),
        (109, "Organizando…", "Organize the information into a table (Markdown table with a header row).", false),
    ];
    if let Some(x) = t.iter().find(|x| x.0 == id) {
        pede_ia(&tr(x.1), x.2, x.3);
        return true;
    }
    if id == 110 {
        pedir_ia_livre();
        return true;
    }
    false
}
fn writing_menu() {
    if editor::current().is_null() {
        return;
    }
    let r = btn(B::Writing).r;
    let id = ctxmenu::show_items(a().hwnd, screen_pt(r.left, r.bottom + 4.0), &itens_escrita());
    if !age_escrita(id) {
        focus_editor();
    }
}
fn click_button(b: B) {
    match b {
        B::Sidebar => toggle_sidebar(),
        B::List => set_gallery(false),
        B::Gallery => set_gallery(true),
        B::Trash => {
            if !a().sel.is_null() {
                delete_note_cmd(a().sel);
            }
        }
        B::Back => {
            a().gallery_open = false;
            editor::focus(false);
            a().focus = Focus::List;
            build_cards();
            reveal_sel();
        }
        B::Compose => new_note_cmd(),
        B::Format => {
            a().fmt_open = !a().fmt_open;
            if a().fmt_open {
                a().focus = Focus::Editor;
                editor::focus(true);
            }
        }
        B::Check => {
            editor::toggle_list(L_CHECK);
            a().focus = Focus::Editor;
            editor::focus(true);
        }
        B::Table => table_cmd(),
        B::Attach | B::Media => attach_cmd(),
        B::Markup => {
            if !editor::current().is_null() {
                a().sk = Sketch { on: true, ..Default::default() };
                editor::focus(false);
            }
        }
        B::Writing => writing_menu(),
        B::Search => open_search(),
        B::Folder => new_folder_cmd(),
        B::EdMore => {
            // macOS 26: o "⋯" do editor junta o que não coube na barra
            let Some(n) = note(editor::current()) else { return };
            let r = btn(B::EdMore).r;
            let items = [Item::new(tr(if n.pinned { "Desafixar Nota" } else { "Fixar Nota" }), 1).disabled(n.folder == "apagadas"), Item::sep(), Item::new(tr("Bloquear Nota"), 2).disabled(true), Item::new(tr("Colaborar requer iCloud"), 3).disabled(true), Item::new(tr("Gravar Áudio indisponível"), 4).disabled(true)];
            if ctxmenu::show_items(a().hwnd, screen_pt(r.left, r.bottom + 4.0), &items) == 1 {
                n.pinned = !n.pinned;
                n.dirty = true;
                save_note(n);
                refresh();
            }
        }
        B::More => {
            // macOS 27: Lista / Galeria e apagar a nota
            let r = btn(B::More).r;
            let items = [Item::new(tr("Ver como Lista"), 1).checked(!a().gallery), Item::new(tr("Ver como Galeria"), 2).checked(a().gallery), Item::sep(), Item::new(tr("Apagar Nota"), 3).disabled(a().sel.is_null())];
            match ctxmenu::show_items(a().hwnd, screen_pt(r.left, r.bottom + 4.0), &items) {
                1 => set_gallery(false),
                2 => set_gallery(true),
                3 if !a().sel.is_null() => delete_note_cmd(a().sel),
                _ => {}
            }
        }
        _ => unavailable_menu(b),
    }
    invalidate();
}
fn format_click(p: Ponto) {
    let Some(it) = a().fmt_items.iter().find(|it| inr(&it.r, p)).map(|it| (it.kind, it.v)) else { return };
    match it.0 {
        0 => editor::apply_style(it.1),
        1 => editor::toggle_attr(it.1 as u8),
        2 => editor::toggle_list(it.1 as u8),
        _ => editor::set_highlight(it.1),
    }
    editor::focus(true);
    a().focus = Focus::Editor;
    a().fmt_open = false; // escolheu, o painel fecha (issue #8)
    invalidate();
}
fn focus_editor() {
    a().focus = Focus::Editor;
    editor::focus(true);
    if !a().hwnd.0.is_null() {
        unsafe {
            SetTimer(a().hwnd, T_BLINK, 530, None);
        }
    }
}
fn update_ime() {
    if !editor::focused() {
        return;
    }
    let r = editor::caret_screen_rect();
    unsafe {
        let imc = ImmGetContext(a().hwnd);
        if imc.is_invalid() {
            return;
        }
        let cf = COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: POINT { x: (r.left * a().scale) as i32, y: (r.top * a().scale) as i32 }, ..Default::default() };
        let _ = ImmSetCompositionWindow(imc, &cf);
        let _ = ImmReleaseContext(a().hwnd, imc);
    }
}
/// traz a janela para a frente (ligando a fila de entrada à da janela da frente por um instante)
fn bring() {
    unsafe {
        let h = a().hwnd;
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        if fg == h {
            return;
        }
        let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let att = ft != 0 && ft != me && AttachThreadInput(me, ft, TRUE).as_bool();
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
        let _ = SetActiveWindow(h);
        if att {
            let _ = AttachThreadInput(me, ft, FALSE);
        }
    }
}
fn hit_test_nc(h: HWND, l: LPARAM) -> LRESULT {
    let p_ = app2d::screen_to_client(h, l);
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut rc);
        let s = a().scale;
        if !IsZoomed(h).as_bool() {
            let b = (6.0 * s) as i32;
            let (l_, r_, t_, b_) = (p_.x < b, p_.x >= rc.right - b, p_.y < b, p_.y >= rc.bottom - b);
            let ht = match (t_, b_, l_, r_) {
                (true, _, true, _) => HTTOPLEFT,
                (true, _, _, true) => HTTOPRIGHT,
                (_, true, true, _) => HTBOTTOMLEFT,
                (_, true, _, true) => HTBOTTOMRIGHT,
                (_, _, true, _) => HTLEFT,
                (_, _, _, true) => HTRIGHT,
                (true, _, _, _) => HTTOP,
                (_, true, _, _) => HTBOTTOM,
                _ => 0,
            };
            if ht != 0 {
                return LRESULT(ht as isize);
            }
        }
        let p = pt(p_.x as f32 / s, p_.y as f32 / s);
        if a().sheet.on || a().fmt_open {
            return LRESULT(HTCLIENT as isize);
        }
        if p.y < TOOLBAR_H && !over_lights(p) && hit_btn(p) < 0 && !(a().search_open && inr(&a().search_rect, p)) {
            return LRESULT(HTCAPTION as isize);
        }
    }
    LRESULT(HTCLIENT as isize)
}
fn run_sheet_ok() {
    let act = a().sheet.act.clone();
    a().sheet = Sheet::default();
    if let Some(f) = act {
        f();
    }
}

extern "system" fn wnd_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if A.get().is_none() || a().hwnd.0.is_null() {
            return DefWindowProcW(h, m, w_, l);
        }
        let s = a().scale;
        let pcli = || pt(get_x_lparam(l) as f32 / s, get_y_lparam(l) as f32 / s);
        let kd = app2d::key_down;
        match m {
            WM_NCCALCSIZE if w_.0 != 0 => {
                if IsZoomed(h).as_bool() {
                    let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                    let dpi = GetDpiForWindow(h);
                    let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    p.rgrc[0].left += fx;
                    p.rgrc[0].right -= fx;
                    p.rgrc[0].top += fy;
                    p.rgrc[0].bottom -= fy;
                }
                return LRESULT(0);
            }
            WM_NCHITTEST => return hit_test_nc(h, l),
            WM_NCLBUTTONDBLCLK if w_.0 == HTCAPTION as usize => ampliacao::alternar(h),
            WM_GETMINMAXINFO => {
                let mm = &mut *(l.0 as *mut MINMAXINFO);
                mm.ptMinTrackSize = if a().quick { POINT { x: (300.0 * s) as i32, y: (220.0 * s) as i32 } } else { POINT { x: (640.0 * s) as i32, y: (400.0 * s) as i32 } };
            }
            WM_SIZE => {
                if let Some(g) = GFX.get().as_mut() {
                    g.resize(loword(l.0 as usize), hiword(l.0 as usize));
                }
                if let Some(r) = &a().hrt {
                    let _ = r.Resize(&D2D_SIZE_U { width: loword(l.0 as usize), height: hiword(l.0 as usize) });
                }
                if a().gallery {
                    build_cards();
                }
                invalidate();
            }
            WM_DPICHANGED => {
                a().scale = hiword(w_.0) as f32 / 96.0;
                a().rt = None;
                a().hrt = None;
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                paint();
                let _ = EndPaint(h, &ps);
            }
            WM_WINDOWPOSCHANGED => {
                sombra_update();
                return DefWindowProcW(h, m, w_, l); // WM_SIZE e WM_MOVE (sem isso, maximizada, o desenho ficava do tamanho antigo no canto)
            }
            WM_ACTIVATE => {
                a().active = loword(w_.0) != WA_INACTIVE;
                if let Some(sh) = SOMBRA.get().as_mut() {
                    sh.set_active(a().active);
                    sh.update();
                }
                if !a().active {
                    a().fmt_open = false;
                    save_all_dirty();
                } else {
                    reler();
                    // a janela que acabou de sair da frente grava ao mesmo tempo: confere de novo logo depois
                    SetTimer(h, T_RELER, 400, None);
                }
                invalidate();
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                a().dark = app2d::dark() && !semaforo::leopard();
                frame_colors(h, a().dark);
                editor::set_dark(a().dark);
                invalidate();
            }
            WM_APP_TRAZER => bring(),
            WM_APP_IA => ia_pronta(Box::from_raw(l.0 as *mut IaFeito)),
            WM_TIMER => match w_.0 {
                T_FRONT => {
                    let _ = KillTimer(h, T_FRONT);
                    if GetForegroundWindow() != h {
                        bring();
                    }
                }
                T_IA => invalidate(),
                T_RELER => {
                    let _ = KillTimer(h, T_RELER);
                    reler();
                }
                T_BLINK => {
                    if editor::focused() {
                        editor::toggle_blink();
                    }
                    invalidate();
                }
                T_SAVE => {
                    let _ = KillTimer(h, T_SAVE);
                    save_all_dirty();
                    save_state();
                }
                _ => {}
            },
            WM_MOUSEWHEEL => {
                let pc_ = app2d::screen_to_client(h, l);
                let p = pt(pc_.x as f32 / s, pc_.y as f32 / s);
                let dy = app2d::wheel_delta(w_) / 120.0 * 48.0;
                if a().sheet.on {
                    return LRESULT(0);
                }
                if editor_shown() && p.x >= ed_l() {
                    editor::on_wheel(dy);
                } else if p.x < side_w() {
                    comum::liquido::rolar_campo(&mut a().side_scroll, -dy, f32::MAX / 4.0, h); // mola (Animações líquidas)
                } else {
                    let mx = ((if a().gallery { a().gallery_h } else { a().rows_h }) - client_dip().1).max(0.0);
                    comum::liquido::rolar_campo(&mut a().list_scroll, -dy, mx, h); // mola e elástico (Animações líquidas)
                }
                invalidate();
            }
            WM_MOUSEMOVE => {
                let p = pcli();
                if sketch_mouse(m, p) {
                    return LRESULT(0);
                }
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                if a().div_drag > 0 {
                    if a().div_drag == 1 {
                        a().side_w = p.x.clamp(SIDE_MIN, SIDE_MAX).round();
                    } else {
                        a().list_w = (p.x - side_w()).clamp(LIST_MIN, LIST_MAX.min(client_dip().0 - side_w() - EDITOR_MIN).max(LIST_MIN)).round();
                    }
                    if a().gallery {
                        build_cards();
                    }
                    invalidate();
                    return LRESULT(0);
                }
                let lbtn = w_.0 & 1 != 0;
                if !a().drag_note.is_null() && lbtn {
                    let now_ = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                    if !a().dragging && ((now_.x - a().drag_from.x).abs() > 5 || (now_.y - a().drag_from.y).abs() > 5) {
                        a().dragging = true;
                    }
                    if a().dragging {
                        a().drag_at = p;
                        let si = hit_side(p);
                        let df = note(a().drag_note).map(|n| n.folder.clone()).unwrap_or_default();
                        a().drop_folder = if si >= 0 && a().side[si as usize].id != "todas" && a().side[si as usize].id != df { a().side[si as usize].id.clone() } else { String::new() };
                        invalidate();
                    }
                    return LRESULT(0);
                }
                if GetCapture() == h && editor::focused() && lbtn {
                    editor::on_mouse_move(p, true);
                    return LRESULT(0);
                }
                let hb = if p.y < TOOLBAR_H { hit_btn(p) } else { -1 };
                let hl = over_lights(p);
                ampliacao::verde(h, hl && (p.x - light_center(2).x).abs() <= 12.0);
                if hb != a().hover_btn || hl != a().hover_lights {
                    a().hover_btn = hb;
                    a().hover_lights = hl;
                    invalidate();
                }
                if editor_shown() && p.x >= ed_l() {
                    editor::on_mouse_move(p, false);
                }
                // cursor: texto no editor, setas nas divisórias
                let on_div = (p.y >= TOOLBAR_H && !a().side_hidden && (p.x - side_w()).abs() <= 4.0) || ((p.y >= TOOLBAR_H || hb < 0) && !a().gallery && (p.x - list_r()).abs() <= 4.0);
                let c = if on_div {
                    IDC_SIZEWE
                } else if editor_shown() && !editor::current().is_null() && p.x >= ed_l() + 4.0 && p.y >= TOOLBAR_H && !a().sheet.on && !(a().fmt_open && inr(&a().fmt_rect, p)) && !editor::over_chevron_area(p) {
                    IDC_IBEAM
                } else {
                    IDC_ARROW
                };
                SetCursor(LoadCursorW(None, c).unwrap_or_default());
            }
            WM_SETCURSOR if loword(l.0 as usize) == HTCLIENT => return LRESULT(1),
            WM_MOUSELEAVE => {
                ampliacao::verde(h, false);
                if a().hover_btn >= 0 || a().hover_lights {
                    a().hover_btn = -1;
                    a().hover_lights = false;
                    invalidate();
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let p = pcli();
                if sketch_mouse(WM_LBUTTONDOWN, p) {
                    return LRESULT(0);
                }
                let raw = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                let t = comum::windows::Win32::System::SystemInformation::GetTickCount();
                if t.wrapping_sub(a().last_click) <= GetDoubleClickTime() && (raw.x - a().last_click_pt.x).abs() < 5 && (raw.y - a().last_click_pt.y).abs() < 5 {
                    a().clicks += 1;
                } else {
                    a().clicks = 1;
                }
                a().last_click = t;
                a().last_click_pt = raw;
                let shift = kd(VK_SHIFT.0);
                if a().sheet.on {
                    if inr(&a().sheet_ok, p) {
                        run_sheet_ok();
                    } else if inr(&a().sheet_cancel, p) {
                        a().sheet = Sheet::default();
                    } else if a().sheet.campo && inr(&a().ia_campo.last_rect, p) {
                        let tf = a().f.f13.clone();
                        a().ia_campo.click(dw(), &tf, p, shift);
                    }
                    invalidate();
                    return LRESULT(0);
                }
                if a().fmt_open {
                    if inr(&a().fmt_rect, p) {
                        format_click(p);
                        return LRESULT(0);
                    }
                    a().fmt_open = false;
                    invalidate();
                    if hit_btn(p) == B::Format as i32 {
                        return LRESULT(0);
                    }
                }
                let hs = hit_side(p);
                if a().focus == Focus::Rename && !(p.x < side_w() && hs >= 0 && a().side[hs as usize].id == a().rename_id) {
                    commit_rename();
                }
                for k in 0..3 {
                    let c = light_center(k);
                    if (p.x - c.x).abs() <= 8.0 && (p.y - c.y).abs() <= 8.0 {
                        if !comum::elastico::segurar(h, k) {
                            return LRESULT(0);
                        }
                        match k {
                            0 => {
                                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                            }
                            1 => {
                                let _ = ShowWindow(h, SW_MINIMIZE);
                            }
                            _ => ampliacao::alternar(h),
                        }
                        return LRESULT(0);
                    }
                }
                if a().search_open && inr(&a().search_rect, p) {
                    if !a().search.is_empty() && p.x >= a().search_rect.right - 20.0 {
                        a().search.set_text("", false);
                        search_changed();
                    } else {
                        let tf = a().f.f13.clone();
                        a().search.click(dw(), &tf, p, shift);
                    }
                    a().focus = Focus::Search;
                    editor::focus(false);
                    SetTimer(h, T_BLINK, 530, None);
                    invalidate();
                    return LRESULT(0);
                }
                if p.y < TOOLBAR_H {
                    let b = hit_btn(p);
                    if b >= 0 && a().btn[b as usize].enabled {
                        a().press_btn = b;
                        SetCapture(h);
                        invalidate();
                    } else if b < 0 && !a().gallery && (p.x - list_r()).abs() <= 4.0 {
                        a().div_drag = 2;
                        SetCapture(h);
                    }
                    return LRESULT(0);
                }
                // divisórias
                if !a().side_hidden && (p.x - side_w()).abs() <= 4.0 {
                    a().div_drag = 1;
                    SetCapture(h);
                    return LRESULT(0);
                }
                if !a().gallery && (p.x - list_r()).abs() <= 4.0 {
                    a().div_drag = 2;
                    SetCapture(h);
                    return LRESULT(0);
                }
                // barra lateral
                if p.x < side_w() {
                    if !mac26() && inr(&new_folder_rect(), p) {
                        new_folder_cmd();
                        return LRESULT(0);
                    }
                    if hs >= 0 {
                        let id = a().side[hs as usize].id.clone();
                        if a().focus == Focus::Rename && id == a().rename_id {
                            let tf = a().f.f13.clone();
                            a().rename.click(dw(), &tf, p, false);
                            invalidate();
                            return LRESULT(0);
                        }
                        if id != a().folder || searching() {
                            select_folder(&id);
                        }
                        a().focus = Focus::Side;
                        editor::focus(false);
                        if a().clicks >= 2 {
                            start_rename(&id);
                        }
                    }
                    invalidate();
                    return LRESULT(0);
                }
                // galeria
                if a().gallery && !a().gallery_open {
                    let c = hit_card(p);
                    a().focus = Focus::List;
                    editor::focus(false);
                    if c >= 0 {
                        let n = a().cards[c as usize].n;
                        select_note(n, true);
                        if a().clicks >= 2 {
                            a().gallery_open = true;
                            focus_editor();
                            editor::place_caret_at_end();
                        } else {
                            a().drag_note = n;
                            a().drag_from = raw;
                            a().dragging = false;
                            SetCapture(h);
                        }
                    }
                    invalidate();
                    return LRESULT(0);
                }
                // lista
                if !a().gallery && p.x < list_r() {
                    let r = hit_row(p);
                    a().focus = Focus::List;
                    editor::focus(false);
                    if r >= 0 {
                        let n = a().rows[r as usize].n;
                        if n != a().sel {
                            select_note(n, true);
                        }
                        a().drag_note = n;
                        a().drag_from = raw;
                        a().dragging = false;
                        SetCapture(h);
                        if a().clicks >= 2 {
                            focus_editor();
                            editor::place_caret_at_end();
                        }
                    }
                    invalidate();
                    return LRESULT(0);
                }
                // editor
                if editor_shown() {
                    if let Some(n) = note(editor::current()) {
                        if n.folder == "apagadas" {
                            // apagadas: só leitura, como no Mac (oferece recuperar)
                            let np = editor::current();
                            a().sheet = Sheet { on: true, title: tr("Notas apagadas não podem ser editadas."), msg: tr("Para editar esta nota, recupere-a primeiro."), ok: tr("Recuperar"), act: Some(Rc::new(move || recover_note(np))), ..Default::default() };
                            invalidate();
                            return LRESULT(0);
                        }
                        focus_editor();
                        editor::on_mouse_down(p, shift, a().clicks);
                        SetCapture(h);
                        update_ime();
                        invalidate();
                    }
                }
            }
            WM_LBUTTONUP => {
                let p = pcli();
                if sketch_mouse(m, p) {
                    return LRESULT(0);
                }
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                if a().div_drag > 0 {
                    a().div_drag = 0;
                    save_soon();
                    return LRESULT(0);
                }
                if a().press_btn >= 0 {
                    let b = std::mem::replace(&mut a().press_btn, -1);
                    if hit_btn(p) == b {
                        click_button(B_ALL[b as usize]);
                    }
                    invalidate();
                    return LRESULT(0);
                }
                if !a().drag_note.is_null() {
                    if a().dragging && !a().drop_folder.is_empty() {
                        let (n, df) = (a().drag_note, a().drop_folder.clone());
                        if df == "apagadas" {
                            delete_note_cmd(n);
                        } else {
                            move_note(n, &df);
                            build_rows();
                            if !a().visible.contains(&n) {
                                a().sel = std::ptr::null_mut();
                                select_note(a().visible.first().copied().unwrap_or(std::ptr::null_mut()), false);
                            }
                        }
                    }
                    a().drag_note = std::ptr::null_mut();
                    a().dragging = false;
                    a().drop_folder.clear();
                    refresh();
                }
            }
            WM_RBUTTONUP => {
                let p = pcli();
                let sp = app2d::to_screen(h, get_x_lparam(l), get_y_lparam(l));
                if a().sheet.on {
                    return LRESULT(0);
                }
                a().fmt_open = false;
                if p.x < side_w() && p.y >= TOOLBAR_H {
                    let si = hit_side(p);
                    if si >= 0 {
                        let id = a().side[si as usize].id.clone();
                        folder_menu(&id, sp);
                    } else if ctxmenu::show_items(h, sp, &[Item::new(tr("Nova Pasta"), 1).shortcut("Ctrl+Shift+N")]) == 1 {
                        new_folder_cmd();
                    }
                    return LRESULT(0);
                }
                if a().gallery && !a().gallery_open {
                    let c = hit_card(p);
                    if c >= 0 {
                        let n = a().cards[c as usize].n;
                        select_note(n, true);
                        note_menu(n, sp);
                    }
                    return LRESULT(0);
                }
                if !a().gallery && p.x < list_r() && p.y >= TOOLBAR_H {
                    let r = hit_row(p);
                    if r >= 0 {
                        let n = a().rows[r as usize].n;
                        select_note(n, true);
                        note_menu(n, sp);
                    }
                    return LRESULT(0);
                }
                if editor_shown() && p.x >= ed_l() && !editor::current().is_null() {
                    let s_ = editor::has_selection();
                    // as Ferramentas de Escrita também no clique direito, como no Mac
                    let items = [
                        Item::new(tr("Recortar"), 1).disabled(!s_).shortcut("Ctrl+X"),
                        Item::new(tr("Copiar"), 2).disabled(!s_).shortcut("Ctrl+C"),
                        Item::new(tr("Colar"), 3).shortcut("Ctrl+V"),
                        Item::sep(),
                        Item::new(tr("Negrito"), 4).shortcut("Ctrl+B"),
                        Item::new(tr("Itálico"), 5).shortcut("Ctrl+I"),
                        Item::new(tr("Sublinhado"), 6).shortcut("Ctrl+U"),
                        Item::sep(),
                        Item::new(tr("Selecionar Tudo"), 7).shortcut("Ctrl+A"),
                        Item::sep(),
                        Item::new(tr("Ferramentas de Escrita"), 0).sub(itens_escrita()),
                    ];
                    let id = ctxmenu::show_items(h, sp, &items);
                    focus_editor();
                    if !age_escrita(id) {
                        match id {
                            1 => editor::copy(true),
                            2 => editor::copy(false),
                            3 => editor::paste(),
                            4 => editor::toggle_attr(A_BOLD),
                            5 => editor::toggle_attr(A_ITALIC),
                            6 => editor::toggle_attr(A_UNDER),
                            7 => editor::select_all(),
                            _ => {}
                        }
                    }
                    invalidate();
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let k = w_.0 as u16;
                let (ctrl, shift, alt) = (kd(VK_CONTROL.0), kd(VK_SHIFT.0), kd(VK_MENU.0));
                if a().sk.on {
                    // folha de desenho: Esc cancela, Enter insere, Ctrl+Z desfaz o último traço
                    if k == VK_ESCAPE.0 {
                        a().sk = Sketch::default();
                        focus_editor();
                    } else if k == VK_RETURN.0 {
                        sketch_insert();
                    } else if ctrl && k == 0x5A {
                        a().sk.strokes.pop();
                    }
                    invalidate();
                    return LRESULT(0);
                }
                if a().sheet.on {
                    if k == VK_ESCAPE.0 {
                        a().sheet = Sheet::default();
                    } else if k == VK_RETURN.0 {
                        run_sheet_ok();
                    } else if a().sheet.campo {
                        a().ia_campo.on_key(k, shift, ctrl);
                    }
                    invalidate();
                    return LRESULT(0);
                }
                if m == WM_SYSKEYDOWN && !(alt && ctrl) {
                    return DefWindowProcW(h, m, w_, l);
                }
                // atalhos do app
                match (ctrl, shift, k) {
                    (true, false, 0x4E) => new_note_cmd(),
                    (true, true, 0x4E) => new_folder_cmd(),
                    (true, _, 0x46) => open_search(),
                    (true, _, 0x57) => {
                        let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                    (true, _, 0x31 | 0x32 | 0x53) if a().quick => {}
                    (true, _, 0x53) if alt => toggle_sidebar(),
                    (true, false, 0x31) => set_gallery(false),
                    (true, false, 0x32) => set_gallery(true),
                    (true, true, 0x50) if !a().sel.is_null() => {
                        let n = note(a().sel).unwrap();
                        n.pinned = !n.pinned;
                        n.dirty = true;
                        save_note(n);
                        refresh();
                    }
                    _ => return LRESULT(on_key_foco(h, k, shift, ctrl)),
                }
            }
            WM_CHAR => {
                let c = w_.0 as u16;
                if a().sheet.on && a().sheet.campo && c >= 32 && c != 127 {
                    a().ia_campo.on_char(c);
                    invalidate();
                    return LRESULT(0);
                }
                if a().sheet.on || a().sk.on {
                    return LRESULT(0);
                }
                match a().focus {
                    Focus::Rename => {
                        if c >= 32 {
                            a().rename.on_char(c);
                        }
                        invalidate();
                    }
                    Focus::Search => {
                        if c >= 32 && c != 127 {
                            a().search.on_char(c);
                            search_changed();
                        }
                        invalidate();
                    }
                    Focus::Editor => {
                        if kd(VK_CONTROL.0) && c < 32 {
                            return LRESULT(0);
                        }
                        editor::on_char(c);
                        update_ime();
                        invalidate();
                    }
                    Focus::List if c >= 32 && note(a().sel).map(|n| n.folder != "apagadas").unwrap_or(false) && !kd(VK_CONTROL.0) => {
                        // digitar na lista vai para a nota
                        if a().gallery {
                            a().gallery_open = true;
                        }
                        focus_editor();
                        editor::place_caret_at_end();
                        editor::on_char(c);
                        invalidate();
                    }
                    _ => {}
                }
            }
            // sair da conta ou desligar: grava o que o temporizador ainda não gravou
            WM_QUERYENDSESSION => {
                if a().focus == Focus::Rename {
                    commit_rename();
                }
                reler_aberta();
                save_all_dirty();
                save_state();
                return LRESULT(1);
            }
            WM_CLOSE => {
                if a().focus == Focus::Rename {
                    commit_rename();
                }
                reler_aberta();
                if let Some(n) = note(a().sel) {
                    if n.empty() {
                        let p = a().sel;
                        a().sel = std::ptr::null_mut();
                        editor::set_note(std::ptr::null_mut());
                        remove_note(p);
                    }
                }
                save_all_dirty();
                // a 1ª tentativa avisa e deixa a janela aberta; a 2ª fecha mesmo assim (um disco que nunca volta não prende o app)
                static AVISOU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if store().notes.iter().any(|n| n.dirty) && !AVISOU.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    app2d::message_box(&tr("Não foi possível salvar o documento."), &tr("Notas"), MB_OK | MB_ICONERROR);
                    return LRESULT(0);
                }
                save_state();
                let _ = DestroyWindow(h);
            }
            WM_DESTROY => {
                if let Some(sh) = SOMBRA.get().as_mut() {
                    sh.destroy();
                }
                PostQuitMessage(0)
            }
        // tema trocado nos Ajustes (comum::tema::avisar)
            _ if comum::tema::mudou(m) => {
                a().dark = app2d::dark() && !semaforo::leopard();
                editor::set_dark(a().dark);
                invalidate();
            }
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}
/// teclas por foco (renomear, busca, editor, lateral, lista)
fn on_key_foco(h: HWND, k: u16, shift: bool, ctrl: bool) -> isize {
    let v = VIRTUAL_KEY(k);
    if a().fmt_open && v == VK_ESCAPE {
        a().fmt_open = false;
        invalidate();
        return 0;
    }
    match a().focus {
        Focus::Rename => {
            if v == VK_RETURN {
                commit_rename();
            } else if v == VK_ESCAPE {
                a().focus = Focus::Side;
            } else {
                a().rename.on_key(k, shift, ctrl);
            }
            invalidate();
        }
        Focus::Search => {
            if v == VK_ESCAPE {
                close_search();
                return 0;
            }
            if v == VK_RETURN || v == VK_DOWN {
                a().focus = Focus::List;
                invalidate();
                return 0;
            }
            let antes = a().search.text.clone();
            a().search.on_key(k, shift, ctrl);
            if antes != a().search.text {
                search_changed();
            }
            invalidate();
        }
        Focus::Editor => {
            if v == VK_ESCAPE && !editor::has_selection() {
                if a().quick {
                    return 0;
                }
                if a().gallery && a().gallery_open {
                    click_button(B::Back);
                    return 0;
                }
                a().focus = Focus::List;
                editor::focus(false);
                invalidate();
                return 0;
            }
            if editor::on_key(k) {
                update_ime();
                invalidate();
            }
        }
        Focus::Side => {
            if v == VK_UP || v == VK_DOWN {
                let side = a().side.clone();
                let cur = side.iter().position(|s| !s.header && s.id == a().folder).map(|x| x as i32).unwrap_or(-1);
                let d = if v == VK_DOWN { 1 } else { -1 };
                let mut i = cur + d;
                while i >= 0 && (i as usize) < side.len() {
                    if !side[i as usize].header {
                        select_folder(&side[i as usize].id);
                        a().focus = Focus::Side;
                        break;
                    }
                    i += d;
                }
            } else if v == VK_RIGHT || v == VK_TAB {
                a().focus = Focus::List;
                invalidate();
            }
        }
        Focus::List => {
            let vis = a().visible.clone();
            let n = vis.len() as i32;
            let cur = vis.iter().position(|&x| x == a().sel).map(|x| x as i32).unwrap_or(n);
            let mut step = 1;
            if a().gallery && !a().gallery_open && (v == VK_UP || v == VK_DOWN) {
                let wd = client_dip().0 - side_w() - 24.0 - 12.0;
                step = 1.max(((wd + CARD_GAP) / (CARD_W + CARD_GAP)) as i32);
            }
            let horiz = a().gallery && (v == VK_LEFT || v == VK_RIGHT);
            if (v == VK_DOWN || v == VK_UP || horiz) && n > 0 {
                let d = if v == VK_DOWN || v == VK_RIGHT { if horiz { 1 } else { step } } else if horiz { -1 } else { -step };
                let k = if cur >= n { 0 } else { (cur + d).clamp(0, n - 1) };
                select_note(vis[k as usize], false);
                return 0;
            }
            if v == VK_LEFT && !a().gallery {
                a().focus = Focus::Side;
                invalidate();
                return 0;
            }
            if (v == VK_RETURN || v == VK_TAB || v == VK_RIGHT) && !a().sel.is_null() {
                if a().gallery {
                    a().gallery_open = true;
                }
                if note(a().sel).unwrap().folder != "apagadas" {
                    focus_editor();
                    if v != VK_TAB {
                        editor::place_caret_at_end();
                    }
                }
                invalidate();
                return 0;
            }
            if (v == VK_DELETE || v == VK_BACK) && !a().sel.is_null() {
                delete_note_cmd(a().sel);
            }
        }
    }
    let _ = h;
    0
}

fn mk_fmt(fam: &str, size: f32, wt: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT) -> IDWriteTextFormat {
    let f = cjk::format(dw(), fam, wt, DWRITE_FONT_STYLE_NORMAL, size, "pt-br").expect("fonte");
    unsafe {
        let _ = comum::cjk::alinhar(&f, al);
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_NO_WRAP);
        if let Ok(e) = dw().CreateEllipsisTrimmingSign(&f) {
            let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = f.SetTrimming(&t, &e);
        }
    }
    f
}
fn create_formats(fam: &str, mono: &str) -> Fonts {
    let (n, b, l, c) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER);
    let near = |f: IDWriteTextFormat| {
        unsafe {
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        }
        f
    };
    // o Leopard: a letra manuscrita das notas (Marker Felt no Mac)
    editor::set_formats(if semaforo::leopard() { "Segoe Print" } else { fam }, mono);
    Fonts {
        f14b: mk_fmt(fam, 14.0, b, l),
        f13b: mk_fmt(fam, 13.0, b, l),
        f13: mk_fmt(fam, 13.0, n, l),
        f12: mk_fmt(fam, 12.0, n, l),
        f11: mk_fmt(fam, 11.0, n, l),
        f11b: mk_fmt(fam, 11.0, b, l),
        count: mk_fmt(fam, 12.0, n, DWRITE_TEXT_ALIGNMENT_TRAILING),
        card_t: mk_fmt(fam, 12.0, b, c),
        card_d: mk_fmt(fam, 11.0, n, c),
        thumb_t: near(mk_fmt(fam, 9.0, b, l)),
        thumb: near(mk_fmt(fam, 7.5, n, l)),
        f13c: mk_fmt(fam, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, c),
        fmt: vec![mk_fmt(fam, 19.0, b, l), mk_fmt(fam, 15.5, b, l), mk_fmt(fam, 13.0, b, l), mk_fmt(fam, 13.0, n, l), mk_fmt(mono, 12.0, n, l)],
    }
}
fn load_state() -> (RECT, bool) {
    let (mut r, mut maxed) = (RECT::default(), false);
    let mut note_id = String::new();
    for ln_ in app2d::read_lines(std::path::Path::new(&a().state_path)) {
        let Some((k, v)) = ln_.split_once('=') else { continue };
        let nums: Vec<f32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        match k {
            "janela" if nums.len() >= 4 => {
                r = RECT { left: nums[0] as i32, top: nums[1] as i32, right: nums[2] as i32, bottom: nums[3] as i32 };
                maxed = nums.get(4).map(|x| *x != 0.0).unwrap_or(false);
            }
            "lateral" if !nums.is_empty() => {
                a().side_w = nums[0].clamp(SIDE_MIN, SIDE_MAX);
                a().side_hidden = nums.get(1).map(|x| *x != 0.0).unwrap_or(false);
            }
            "lista" if !nums.is_empty() => a().list_w = nums[0].clamp(LIST_MIN, LIST_MAX),
            "galeria" => a().gallery = v == "1",
            "pasta" => a().folder = v.into(),
            "nota" => note_id = v.into(),
            _ => {}
        }
    }
    if a().folder != "todas" && a().folder != "apagadas" && find_folder(&a().folder.clone()).is_none() {
        a().folder = "notas".into();
    }
    if let Some(n) = store().notes.iter_mut().find(|n| n.id == note_id) {
        a().sel = &mut **n;
    }
    (r, maxed)
}
/// modo captura: desenha um quadro num PNG (para comparar com as referências sem mexer na tela)
fn capture(out: &str, note_idx: i32, aa: bool) -> Result<()> {
    let (w_, h) = a().cap_size;
    build_side();
    build_rows();
    if note_idx >= 0 && (note_idx as usize) < a().visible.len() {
        a().sel = a().visible[note_idx as usize];
    }
    if a().sel.is_null() {
        a().sel = a().visible.first().copied().unwrap_or(std::ptr::null_mut());
    }
    editor::set_note(a().sel);
    if a().gallery {
        build_cards();
    }
    if aa {
        a().fmt_open = true;
        a().focus = Focus::Editor;
    } else {
        a().focus = if a().cap_list_focus { Focus::List } else { Focus::Editor };
    }
    editor::focus(a().focus == Focus::Editor);
    if !a().sel.is_null() && a().focus == Focus::Editor {
        editor::place_caret_at_end();
    }
    // --acoes=a;b;c: tabela, linha, coluna, apaga-linha, apaga-coluna, texto, revisar, lista, em-tabela, maiusc, minusc,
    // iniciais, tudo, gravar, inicio, anexo:<arquivo>, digitar:<texto> (\t Tab, \n Enter, \b Backspace), folha:<n>, desenho:<n>
    for c in a().cap_actions.clone().split(';').filter(|c| !c.is_empty()) {
        match c {
            "tabela" => editor::insert_table(2, 2),
            "linha" => editor::table(editor::T_ADD_ROW),
            "coluna" => editor::table(editor::T_ADD_COL),
            "apaga-linha" => editor::table(editor::T_DEL_ROW),
            "apaga-coluna" => editor::table(editor::T_DEL_COL),
            "texto" => editor::table(editor::T_TO_TEXT),
            "revisar" => drop(editor::transform(editor::W_PROOF)),
            "lista" => drop(editor::transform(editor::W_LIST)),
            "em-tabela" => drop(editor::transform(editor::W_TABLE)),
            "maiusc" => drop(editor::transform(editor::W_UPPER)),
            "minusc" => drop(editor::transform(editor::W_LOWER)),
            "iniciais" => drop(editor::transform(editor::W_TITLE)),
            "tudo" => editor::select_all(),
            "gravar" => save_all_dirty(),
            "inicio" => drop(editor::on_key(VK_HOME.0)),
            _ if c.starts_with("anexo:") => editor::insert_attachment(&add_attachment(&c[6..])),
            _ if c.starts_with("folha:") || c.starts_with("desenho:") => {
                let folha = c.starts_with("folha:");
                let n: i32 = c.split(':').nth(1).and_then(|x| x.parse().ok()).unwrap_or(1);
                a().sk = Sketch { on: true, ..Default::default() };
                sketch_layout();
                for k in 0..n {
                    let pts = (0..=if folha { 50 } else { 40 }).map(|t| if folha { pt(30.0 + t as f32 * 10.0, 50.0 + k as f32 * 40.0 + 30.0 * (t as f32 / 5.0).sin()) } else { pt(40.0 + t as f32 * 9.0, 60.0 + k as f32 * 30.0 + 25.0 * (t as f32 / 4.0).sin()) }).collect();
                    a().sk.strokes.push(Stroke { pts, color: (k % 5) as usize });
                }
                if !folha {
                    sketch_insert();
                }
            }
            _ if c.starts_with("digitar:") => {
                let t: Vec<char> = c[8..].chars().collect();
                let mut k = 0;
                while k < t.len() {
                    if t[k] == '\\' && k + 1 < t.len() {
                        k += 1;
                        match t[k] {
                            't' => drop(editor::on_key(VK_TAB.0)),
                            'n' => editor::on_char(13),
                            'b' => drop(editor::on_key(VK_BACK.0)),
                            _ => {}
                        }
                    } else {
                        let mut b = [0u16; 2];
                        for u in t[k].encode_utf16(&mut b) {
                            editor::on_char(*u);
                        }
                    }
                    k += 1;
                }
            }
            _ => {}
        }
    }
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bmp = wic.CreateBitmap((w_ * 2.0) as u32, (h * 2.0) as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 192.0, dpiY: 192.0, ..Default::default() };
        let rt: ID2D1RenderTarget = d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        rt.BeginDraw();
        render(&rt);
        rt.EndDraw(None, None)?;
        app2d::salvar_png(&bmp, out)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let val = |k: &str| args.iter().find_map(|x| x.strip_prefix(k).map(|v| v.to_string()));
    let tem = |k: &str| args.iter().any(|x| x == k);
    let cap_out = val("--captura=");
    let quick = tem("--nota-rapida");
    let is_cap = cap_out.is_some();
    unsafe {
        if !is_cap {
            let _ = CreateMutexW(None, true, if quick { w!("NotasRapidaUmaJanela") } else { w!("NotasMacUmaJanela") });
            if GetLastError() == ERROR_ALREADY_EXISTS {
                if let Some(wd) = find_window(if quick { "NotasRapidaJanela" } else { "NotasJanela" }) {
                    // esta cópia recebeu do Launchpad/Spotlight o direito de ir para a frente: passa para a janela aberta
                    let mut pid = 0;
                    GetWindowThreadProcessId(wd, Some(&mut pid));
                    let _ = AllowSetForegroundWindow(pid);
                    if IsIconic(wd).as_bool() {
                        let _ = ShowWindow(wd, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(wd);
                    let _ = PostMessageW(wd, WM_APP_TRAZER, WPARAM(0), LPARAM(0));
                }
                return;
            }
        }
    }
    if !app2d::init() {
        std::process::exit(1);
    }
    if let Some(d) = val("--dados=") {
        store().dir_override = d;
    }
    let force_dark = if tem("--escuro") {
        Some(true)
    } else if tem("--claro") {
        Some(false)
    } else {
        None
    };
    let dark = !semaforo::leopard() && force_dark.unwrap_or_else(app2d::dark); // o 10.5 não tinha modo escuro
    editor::set_dark(dark);
    load();
    let pick = |nomes: &[&str], d: &str| nomes.iter().find(|n| app2d::has_font(n)).map(|n| n.to_string()).unwrap_or(d.to_string());
    let family = pick(&["SF Pro Text", "SF Pro", "Inter", "Segoe UI Variable Text"], "Segoe UI");
    let mono = pick(&["SF Mono", "Menlo", "Cascadia Mono", "Consolas"], "Consolas");
    let fonts = create_formats(&family, &mono);
    let cap_size = val("--tamanho=").and_then(|v| v.split_once('x').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))).unwrap_or((1100.0, 680.0));
    let (side_w0, list_w0) = val("--larguras=").and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))).unwrap_or((214.0, 300.0));
    let mut search = TextField::default();
    let busca = val("--busca=");
    if let Some(b) = &busca {
        search.set_text(b, false);
    }
    *A.get() = Some(App {
        hwnd: HWND::default(),
        rt: None,
        hrt: None,
        scale: 1.0,
        dark,
        active: true,
        hover_lights: false,
        family,
        mono,
        cap_size,
        capture: is_cap,
        cap_list_focus: tem("--foco-lista"),
        cap_actions: val("--acoes=").unwrap_or_default(),
        side_w: side_w0,
        list_w: list_w0,
        side_hidden: tem("--sem-lateral"),
        quick,
        gallery: tem("--galeria"),
        gallery_open: false,
        folder: val("--pasta=").unwrap_or("notas".into()),
        sel: std::ptr::null_mut(),
        focus: Focus::List,
        list_scroll: 0.0,
        side_scroll: 0.0,
        search,
        rename: TextField::default(),
        search_open: busca.is_some(),
        rename_id: String::new(),
        fmt_open: false,
        hover_btn: -1,
        press_btn: -1,
        drag_note: std::ptr::null_mut(),
        dragging: false,
        drag_from: POINT::default(),
        drag_at: pt(0.0, 0.0),
        drop_folder: String::new(),
        div_drag: 0,
        sheet: Sheet::default(),
        sheet_ok: rf(0.0, 0.0, 0.0, 0.0),
        sheet_cancel: rf(0.0, 0.0, 0.0, 0.0),
        ia_campo: TextField::default(),
        ia_on: false,
        ia_t0: 0,
        ia_rotulo: String::new(),
        ia_range: None,
        sk: Sketch::default(),
        f: fonts,
        side: Vec::new(),
        rows: Vec::new(),
        visible: Vec::new(),
        rows_h: 0.0,
        cards: Vec::new(),
        card_headers: Vec::new(),
        gallery_h: 0.0,
        btn: Vec::new(),
        search_rect: rf(0.0, 0.0, 0.0, 0.0),
        fmt_items: Vec::new(),
        fmt_rect: rf(0.0, 0.0, 0.0, 0.0),
        state_path: String::new(),
        clicks: 0,
        last_click: 0,
        last_click_pt: POINT::default(),
    });
    if let Some(b) = &busca {
        editor::set_search(b);
    }
    if let Some(out) = cap_out {
        let r = capture(&out, val("--nota=").and_then(|v| v.parse().ok()).unwrap_or(-1), tem("--aa"));
        println!("captura: {out} {r:?}");
        return;
    }
    if !quick {
        a().state_path = format!("{}\\estado.txt", data_dir());
    }
    let (wr, maxed) = if quick {
        let a_ = a();
        (a_.gallery, a_.gallery_open, a_.side_hidden) = (true, true, true);
        a_.folder = "rapidas".into();
        (RECT::default(), false)
    } else {
        load_state()
    };
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let cls = if quick { w!("NotasRapidaJanela") } else { w!("NotasJanela") };
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS, lpfnWndProc: Some(wnd_proc), hInstance: hi, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), lpszClassName: cls, ..Default::default() };
        RegisterClassExW(&wc);
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let sc = dx as f32 / 96.0;
        let wk = mi.rcWork;
        let (mut ww, mut hh) = ((1100.0 * sc) as i32, (680.0 * sc) as i32);
        let (mut x, mut y) = ((wk.left + wk.right - ww) / 2, (wk.top + wk.bottom - hh) / 2);
        if quick {
            // Nota Rápida: janelinha no canto de baixo à direita
            ww = (400.0 * sc) as i32;
            hh = (360.0 * sc) as i32;
            x = wk.right - ww - (24.0 * sc) as i32;
            y = wk.bottom - hh - (24.0 * sc) as i32;
        } else if wr.right > wr.left + 200 && wr.bottom > wr.top + 200 && !MonitorFromRect(&wr, MONITOR_DEFAULTTONULL).0.is_null() {
            (x, y, ww, hh) = (wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top);
        }
        let titulo = wz(&if quick { tr_pick("Nota Rápida", "Quick Note") } else { tr_pick("Notas", "Notes") });
        // sem bitmap de redirecionamento: o desenho vai pela Composição (como no C++)
        let Ok(h) = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | if quick { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) }, cls, pc(&titulo), WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 & !WS_SYSMENU.0), x, y, ww, hh, None, None, hi, None) else { std::process::exit(1) };
        a().hwnd = h;
        app2d::s().wnd = h;
        ampliacao::janela(h); // abrir e fechar animados (o Shell anima)
        a().scale = GetDpiForWindow(h) as f32 / 96.0;
        let mg = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(h, &mg);
        frame_colors(h, dark);
        let backdrop = 3i32; // DWMSBT_TRANSIENTWINDOW: acrílico (a barra lateral é transparente)
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(38), &backdrop as *const _ as *const c_void, 4);
        match comum::tahoe::Gfx::init(h) {
            Some(g) => *GFX.get() = Some(g),
            None => {
                MessageBoxW(None, &HSTRING::from(tr("Não foi possível iniciar o Direct2D. Veja notas.log.")), &HSTRING::from(tr("Notas")), MB_ICONERROR);
                std::process::exit(1);
            }
        }
        *SOMBRA.get() = Some(comum::tahoe::Shadow::create(h));
        quadro_win10(h);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        // primeira nota da pasta (ou a última aberta)
        build_side();
        build_rows();
        if a().sel.is_null() || !a().visible.contains(&a().sel) {
            a().sel = a().visible.first().copied().unwrap_or(std::ptr::null_mut());
        }
        editor::set_note(a().sel);
        if a().gallery {
            build_cards();
        }
        reveal_sel();
        a().focus = Focus::List;
        if quick {
            // nota nova em Notas Rápidas, já com o cursor
            a().sel = new_note("rapidas");
            editor::set_note(a().sel);
            a().focus = Focus::Editor;
            editor::focus(true);
            editor::place_caret_at_end();
        }
        let _ = ShowWindow(h, if maxed { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
        bring();
        SetTimer(h, T_FRONT, 450, None);
        SetTimer(h, T_BLINK, 530, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        save_all_dirty();
    }
}
