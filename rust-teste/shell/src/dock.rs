//! dock.cpp: o Dock no estilo do macOS. Duas janelas: o fundo (vidro arredondado) e, por cima, a dos ícones (podem
//! crescer para fora do fundo na ampliação). Embaixo, à esquerda ou à direita; Sequoia, Tahoe, Golden Gate e Leopard
//! (a prateleira de vidro em perspectiva). Minimizadas com a miniatura do DWM, Pilha de Downloads, badges, arrastar
//! para reordenar e o "puf", soltar arquivos, ocultação (comum e inteligente).
#![allow(dead_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use comum::ctxmenu::{self, Item as MItem};
use comum::windows::core::*;
use comum::windows::Foundation::Numerics::Matrix3x2;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Ole::*;
use comum::windows::Win32::System::SystemInformation::{GetSystemTimeAsFileTime, GetTickCount};
use comum::windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::apps::{self, App};
use crate::missioncontrol;
use crate::alertas;
use crate::genio;
use crate::pilhas;
use crate::atalhos;
use crate::revelar;
use crate::mesa;
use crate::launchpad;
use crate::{anim, backdrop, liquid, log, menubar, notificacoes, shell, ui};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    App,
    Sep,
    Downloads,
    Trash,
    Launchpad,
    MinWin,
    Ghost,
    /// pasta do usuário (issue #108)
    Folder,
    /// o botão Mostrar Mesa, antes da Lixeira (pedido de vanerd no Discord; ajuste dock_mostrar_mesa, desligado)
    Mesa,
}
#[derive(Clone, Copy)]
struct It {
    kind: Kind,
    app: i32,
    cx: f32,
    size: f32,
    /// janela minimizada (MinWin)
    win: HWND,
    /// saindo do Dock
    leaving: bool,
    /// app saindo (índice em ghosts)
    ghost: i32,
    /// índice em FOLDERS (Folder)
    folder: i32,
    /// índice em DIVISORIAS (Sep de usuário); -1 nas demais
    sep: i32,
}
impl It {
    fn new(kind: Kind, app: i32) -> It {
        It { kind, app, cx: 0.0, size: 0.0, win: HWND::default(), leaving: false, ghost: -1, folder: -1, sep: -1 }
    }
}

// ---- pastas do usuário no lado direito do Dock (issue #108): uma por linha em %APPDATA%\Shell\dock-pastas.txt
// (variáveis de ambiente valem; linhas vazias ou com # no começo são ignoradas, assim como caminhos que não são
// pasta). Entre o Downloads e as janelas minimizadas, como no Mac. Botão direito > "Remover do Dock" tira a pasta;
// arrastar arquivos para cima do ícone os move para ela.
static FOLDERS: Global<Vec<String>> = Global::new(Vec::new());
fn folders() -> &'static mut Vec<String> {
    FOLDERS.get()
}
fn folder_at(it: &It) -> Option<String> {
    if it.kind != Kind::Folder || it.folder < 0 {
        return None;
    }
    folders().get(it.folder as usize).cloned()
}
fn folders_file() -> String {
    let d = format!("{}\\Shell", menubar::known_folder(&FOLDERID_RoamingAppData));
    let _ = std::fs::create_dir_all(&d);
    format!("{d}\\dock-pastas.txt")
}
fn load_folders() {
    let f = folders();
    f.clear();
    let Ok(t) = std::fs::read_to_string(folders_file()) else { return };
    for line in t.trim_start_matches('\u{feff}').lines() {
        let s = line.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        let mut exp = [0u16; 520];
        let n = unsafe { comum::windows::Win32::System::Environment::ExpandEnvironmentStringsW(pc(&wz(s)), Some(&mut exp)) } as usize;
        let s = if n > 0 && n <= exp.len() { from_w(&exp[..n - 1]) } else { s.to_string() };
        if std::path::Path::new(&s).is_dir() {
            f.push(s);
        }
    }
}
fn save_folders() {
    if shell::foto() {
        return;
    }
    let s: String = folders().iter().map(|p| format!("{p}\n")).collect();
    let arq = folders_file();
    let tmp = format!("{arq}.tmp");
    if std::fs::write(&tmp, format!("\u{feff}{s}")).is_ok() && std::fs::rename(&tmp, &arq).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}
// ---- divisórias extras (pedido do usuário): uma por linha em %APPDATA%\Shell\dock-divisorias.txt. Cada linha é o id
// do app fixo que a divisória segue ("*" = antes do primeiro app fixo). Botão direito num espaço vazio do Dock >
// "Adicionar divisória" a põe onde está o ponteiro; sem app fixo, ela vai depois dos apps abertos. Se o app fixo é
// desafixado, a divisória some do Dock mas continua na linha, e volta quando o app é fixado de novo.
static DIVISORIAS: Global<Vec<String>> = Global::new(Vec::new());
fn divisorias() -> &'static mut Vec<String> {
    DIVISORIAS.get()
}
fn divisorias_file() -> String {
    let d = format!("{}\\Shell", menubar::known_folder(&FOLDERID_RoamingAppData));
    let _ = std::fs::create_dir_all(&d);
    format!("{d}\\dock-divisorias.txt")
}
fn load_divisorias() {
    let v = divisorias();
    v.clear();
    let Ok(t) = std::fs::read_to_string(divisorias_file()) else { return };
    for line in t.trim_start_matches('\u{feff}').lines() {
        let s = line.trim();
        if !s.is_empty() {
            v.push(s.to_string());
        }
    }
}
fn save_divisorias() {
    if shell::foto() {
        return;
    }
    let s: String = divisorias().iter().map(|p| format!("{p}\n")).collect();
    let arq = divisorias_file();
    let tmp = format!("{arq}.tmp");
    if std::fs::write(&tmp, format!("\u{feff}{s}")).is_ok() && std::fs::rename(&tmp, &arq).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}
/// as divisórias que seguem o app `ancora` (ou o início do Dock, com "*")
fn push_divisorias(items: &mut Vec<It>, ancora: &str) {
    for (k, a) in divisorias().iter().enumerate() {
        if a == ancora {
            let mut s = It::new(Kind::Sep, -1);
            s.sep = k as i32;
            items.push(s);
        }
    }
}
/// Fixa pastas no lado direito do Dock (issue #469: arrastar uma pasta para o Dock, ou "Adicionar ao Dock" no Finder
/// e na mesa). As que já estão ficam onde estão. Devolve quantas entraram.
pub fn fixar_pastas(paths: &[String]) -> usize {
    let n = comum::novoarq::fixar_no_dock(paths); // grava o dock-pastas.txt (e avisa este mesmo Shell, que relê)
    if n > 0 {
        load_folders();
        each(|| {
            build_items();
            paint();
        });
        log!("dock: {n} pasta(s) fixada(s)");
    }
    n
}
/// prévia das janelas (issue #467): o app sob o ponteiro, ou nenhum
fn atualiza_previa(hv: i32) {
    let st = d();
    if hv < 0 || st.dragging || st.press >= 0 || ctxmenu::is_open() || !crate::previa::ligado() {
        if ctxmenu::is_open() {
            crate::previa::esconde_ja();
        } else {
            crate::previa::solta();
        }
        return;
    }
    let Some(&it) = st.items.get(hv as usize) else {
        crate::previa::solta();
        return;
    };
    if it.kind != Kind::App {
        crate::previa::solta();
        return;
    }
    let wins: Vec<(HWND, String)> = apps::list().get(it.app as usize).map(|a| a.wins.iter().map(|w| (w.hwnd, w.title.clone())).collect()).unwrap_or_default();
    // centrada no ícone como está agora (ampliado e deslocado pela ampliação), logo acima dele
    let topo = st.bg.top + pad_top() + st.tile - it.size.max(st.tile);
    crate::previa::quer(wins, to_screen(it.cx, topo - 4.0), pos(), sc());
}
fn folder_name(p: &str) -> String {
    let n = p.rsplit(['\\', '/']).next().unwrap_or("");
    if n.is_empty() {
        p.to_string()
    } else {
        n.to_string()
    }
}
/// GitHub #6: o nome do ícone próprio de uma pasta fixada (o PNG na pasta dos ícones próprios, como o do Downloads):
/// o nome da pasta e um resumo do caminho, para duas pastas de mesmo nome (ou um app chamado igual) não dividirem o ícone
fn pasta_icone_nome(path: &str) -> String {
    let p = path.trim_end_matches('\\');
    let h = p.to_lowercase().bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let nome = p.rsplit('\\').next().unwrap_or("");
    format!("Pasta {nome} {h:08x}")
}
/// o desenho do pacote para a pasta: as conhecidas têm glifo próprio (como no Mac); as demais, a pasta azul comum
pub(crate) fn folder_icon(path: &str) -> &'static str {
    let a = path.trim_end_matches('\\').to_lowercase();
    let eq = |id: &GUID| {
        let k = menubar::known_folder(id);
        let k = k.trim_end_matches('\\');
        !k.is_empty() && k.to_lowercase() == a
    };
    if eq(&FOLDERID_Desktop) {
        "folder desktop"
    } else if eq(&FOLDERID_Documents) {
        "folder docs"
    } else if eq(&FOLDERID_Downloads) {
        "folder downloads"
    } else if eq(&FOLDERID_Music) {
        "folder music"
    } else if eq(&FOLDERID_Pictures) {
        "folder pictures"
    } else if eq(&FOLDERID_Videos) {
        "folder videos"
    } else {
        "folder default"
    }
}
#[derive(Clone, Default)]
struct Ghost {
    id: String,
    mac: bool,
    t0: f64,
    pos: usize,
}
#[derive(Clone, Copy, Default)]
struct Poof {
    x: f32,
    y: f32,
    t0: f64,
}
const ACR_DARK: u32 = 0x401E_1C1C;
const ACR_LIGHT: u32 = 0x40F6_F6F6;
const SLOT_MS_BASE: f64 = 300.0;
/// a duração da entrada/saída de um ícone, na velocidade das animações
fn slot_ms() -> f64 {
    SLOT_MS_BASE / anim::rapidez() as f64
}
const POOF_MS_BASE: f64 = 420.0;
fn poof_ms() -> f64 {
    POOF_MS_BASE / anim::rapidez() as f64
}
const WM_DOCKFRAME: u32 = WM_APP + 40;
const WM_DOCKSTACK: u32 = WM_APP + 43;
const TIMER_HIDECHECK: usize = 7101;
/// confere se o ponteiro ainda está no Dock enquanto ele acha que está (a ampliação não fica presa)
const TIMER_SAIDA: usize = 7103;
/// o monte de neve voltando a crescer (neve=1)
const TIMER_NEVE: usize = 7104;
/// dock_pulo_mac: acorda o relógio de quadros quando começa a próxima leva de pulos (entre elas ele fica parado)
const TIMER_ATENCAO: usize = 7105;
/// o ponto (local) está na faixa onde o Dock reage ao ponteiro
fn faixa_do_dock(x: f32, y: f32) -> bool {
    let st = d();
    let head = if st.magnify { st.large - st.tile } else { 0.0 };
    y >= st.bg.top - head && y <= st.bg.bottom + st.tile && x >= st.bg.left - st.tile && x <= st.bg.right + st.tile
}

struct D {
    tile: f32,
    tile_want: f32,
    espaco: f32,
    folga_pt: f32,
    margem_pt: f32,
    raio_pct: f32,
    vidro_opac: f32,
    vidro_cor: i32,
    mostra_sep: bool,
    separa_abertos: bool,
    mostra_launchpad: bool,
    mostra_finder: bool,
    indicador: i32,
    indicador_grande: bool,
    min_no_icone: bool,
    rotulos: bool,
    sep_hover: bool,
    resizing: bool,
    resize_y: i32,
    resize_tile: f32,
    large: f32,
    magnify: bool,
    /// dock_curva_mac (opcional): curva da ampliação medida no Dock do macOS 27 (meia senoide, alcance de 3 ícones)
    curva_mac: bool,
    /// dock_pulo_mac (opcional): app pedindo atenção pula como no Mac (60 s, depois 3 s a cada minuto, até ir para a frente)
    pulo_mac: bool,
    autohide: bool,
    /// onde o fundo de vidro fica com o Dock à mostra (backdrop::rg::manter_area enquanto ele está oculto)
    area_vidro: Option<RECT>,
    /// ocultar=desligado (PR #187, issue #179): o Dock nunca aparece e não reserva espaço
    desligado: bool,
    smart: bool,
    /// barrinha na borda com o Dock oculto (dock_barra_oculto)
    barra_oculto: bool,
    covered: bool,
    cover_at: u32,
    back: HWND,
    icons: HWND,
    owner: HWND,
    thumb_wnd: HWND,
    min_order: Vec<HWND>,
    thumbs: HashMap<isize, isize>,
    appear: HashMap<isize, f64>,
    leave: HashMap<isize, (f64, i32)>,
    ghosts: Vec<Ghost>,
    app_in: HashMap<String, f64>,
    prev_apps: Vec<(String, bool)>,
    built_once: bool,
    poof: Poof,
    nudge: HashMap<String, f64>,
    bounce_tail: HashMap<String, (f64, f64, f32)>,
    last_badge: HashMap<String, i32>,
    sb: ui::Surface,
    gi: ui::GpuSurface,
    drag_wnd: HWND,
    drag_gi: ui::GpuSurface,
    drag_bm: Option<ID2D1Bitmap>,
    win: RECT,
    last_bg: RectF,
    /// ícones de vidro com o vidro pela GPU: a lente de cada um (px da janela de fundo, raio) para o backdrop
    lentes: Vec<(RectF, f32)>,
    items: Vec<It>,
    bmps: HashMap<String, Option<ID2D1Bitmap>>,
    bmp_rt: usize,
    tf_label: Option<IDWriteTextFormat>,
    mouse_x: f32,
    last_mouse_x: f32,
    mag_amt: f32,
    mag_spring: anim::Spring,
    last_frame: f64,
    hover: i32,
    press: i32,
    dragging: bool,
    drag_out: bool,
    drag_to: i32,
    /// app arrastado do Launchpad por cima do Dock: onde está o ponteiro ao longo do Dock (pt; -1 = nenhum)
    ext_x: f32,
    /// depois que ele sai (ou é solto): até quando os ícones ainda deslizam de volta
    ext_ate: f64,
    /// onde ele ficaria fixo: antes do app deste índice em apps::list() (-1 = no fim dos fixos)
    ext_at: i32,
    press_pt: POINT,
    /// "Animações líquidas": o toque do rust-glass no vidro do Dock (ButtonGroup: a barra incha em volta do ícone
    /// apertado e acende onde o dedo tocou)
    liq_toque: comum::liquido::Toque,
    liq_rel: comum::liquido::Relogio,
    liq_idx: i32,
    liq_desceu: bool,
    liq_mov: bool,
    fosco_todos: bool,
    /// "Animações líquidas": o x do ponteiro que a ampliação segue (mola, sem tremer), o centro de cada ícone abrindo
    /// espaço no arrasto (molas) e o relógio delas
    liq_mx: comum::liquido::Spring,
    liq_cx: Vec<comum::liquido::Spring>,
    liq_rel_layout: comum::liquido::Relogio,
    liq_layout_mov: bool,
    /// a margem (px) em volta do vidro para a sombra do material (o vidro de trás fica maior)
    liq_margem: i32,
    /// where the bar starts inside the glass window (px): the window is fixed, the bar moves inside it
    liq_desl: (f32, f32),
    glass: bool,
    /// issue #214: a última tentativa de pôr o vidro da Composição (GetTickCount), quando a 1ª falhou
    vidro_tentado: u32,
    fullscreen: bool,
    hidden: bool,
    reveal: f32,
    reveal_spring: anim::Spring,
    bg: RectF,
    trash_full: bool,
    drop_hit: i32,
    pos: i32,
    custom_icon: HashMap<String, bool>,
    seen: HashMap<String, i64>,
    shell_start: i64,
    stack: Vec<(String, ui::Img, Option<ID2D1Bitmap>)>,
    stack_paths: Vec<String>,
    stack_at: u32,
    stack_rt: usize,
    stack_style: String,
    /// modo foto: a tela inteira (px) e a escala
    foto: Option<(RECT, f32)>,
    /// PR #355: o monitor deste Dock (0 = o do ajuste dock_monitor, o principal)
    mon: isize,
}
static ST: Global<Option<D>> = Global::new(None);
// PR #355: o Dock em todos os monitores (Ajustes > Mesa e Dock > Monitor do Dock = Todos os monitores). Cada monitor
// além do principal tem o seu estado (EXTRA); d() devolve o do Dock em que se está mexendo agora (CUR, 0 = o
// principal). As janelas de cada Dock escolhem o estado delas ao receber uma mensagem; as funções públicas passam
// por todos.
static EXTRA: Global<Vec<Box<D>>> = Global::new(Vec::new());
static CUR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static FUNDO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); // > 0: dentro de um Dock só
fn primary() -> &'static mut D {
    ST.get().get_or_insert_with(new_d)
}
fn d() -> &'static mut D {
    let c = CUR.load(Ordering::Relaxed);
    if c != 0 {
        unsafe { &mut *(c as *mut D) }
    } else {
        primary()
    }
}
/// troca o Dock atual enquanto vive (volta ao anterior no fim)
struct UseView(usize);
impl UseView {
    fn new(v: usize) -> UseView {
        FUNDO.fetch_add(1, Ordering::Relaxed);
        UseView(CUR.swap(v, Ordering::Relaxed))
    }
}
impl Drop for UseView {
    fn drop(&mut self) {
        CUR.store(self.0, Ordering::Relaxed);
        FUNDO.fetch_sub(1, Ordering::Relaxed);
    }
}
/// cada Dock (o principal e os dos outros monitores)
fn views() -> Vec<usize> {
    let mut v = vec![0usize];
    v.extend(EXTRA.get().iter_mut().map(|b| &mut **b as *mut D as usize));
    v
}
/// chamada de fora (outro módulo): passa por todos os Docks; de dentro de um Dock, só por ele
fn each(f: impl Fn()) {
    if FUNDO.load(Ordering::Relaxed) > 0 {
        f();
        return;
    }
    for v in views() {
        let _g = UseView::new(v);
        f();
    }
}
fn view_of_hwnd(h: HWND) -> usize {
    for b in EXTRA.get().iter_mut() {
        if b.icons == h || b.back == h || b.thumb_wnd == h {
            return &mut **b as *mut D as usize;
        }
    }
    0
}
fn view_of_monitor(hm: HMONITOR) -> Option<usize> {
    if hm == { let _g = UseView::new(0); dock_mon() } {
        return Some(0);
    }
    EXTRA.get().iter_mut().find(|b| b.mon == hm.0 as isize).map(|b| &mut **b as *mut D as usize)
}
fn new_d() -> D {
    D {
        tile: 48.0,
        tile_want: 48.0,
        espaco: 0.0,
        folga_pt: 0.0,
        margem_pt: -1.0,
        raio_pct: -1.0,
        vidro_opac: -1.0,
        vidro_cor: 0,
        mostra_sep: true,
        separa_abertos: true,
        mostra_launchpad: true,
        mostra_finder: true,
        indicador: 0,
        indicador_grande: false,
        min_no_icone: false,
        rotulos: true,
        sep_hover: false,
        resizing: false,
        resize_y: 0,
        resize_tile: 0.0,
        large: 128.0,
        magnify: false,
        curva_mac: false,
        pulo_mac: false,
        autohide: false,
        area_vidro: None,
    desligado: false,
        smart: false,
        barra_oculto: true,
        covered: false,
        cover_at: 0,
        back: HWND::default(),
        icons: HWND::default(),
        owner: HWND::default(),
        thumb_wnd: HWND::default(),
        min_order: Vec::new(),
        thumbs: HashMap::new(),
        appear: HashMap::new(),
        leave: HashMap::new(),
        ghosts: Vec::new(),
        app_in: HashMap::new(),
        prev_apps: Vec::new(),
        built_once: false,
        poof: Poof::default(),
        nudge: HashMap::new(),
        bounce_tail: HashMap::new(),
        last_badge: HashMap::new(),
        sb: ui::Surface::default(),
        vidro_tentado: 0,
        gi: ui::GpuSurface::default(),
        drag_wnd: HWND::default(),
        drag_gi: ui::GpuSurface::default(),
        drag_bm: None,
        win: RECT::default(),
        last_bg: rf(0.0, 0.0, 0.0, 0.0),
        lentes: Vec::new(),
        items: Vec::new(),
        bmps: HashMap::new(),
        bmp_rt: 0,
        tf_label: None,
        mouse_x: -1.0,
        last_mouse_x: -1.0,
        mag_amt: 0.0,
        mag_spring: anim::Spring::at(0.0, 28.0),
        last_frame: 0.0,
        hover: -1,
        press: -1,
        dragging: false,
        drag_out: false,
        drag_to: -1,
        ext_x: -1.0,
        ext_ate: 0.0,
        ext_at: -1,
        press_pt: POINT::default(),
        liq_toque: Default::default(),
        liq_rel: Default::default(),
        liq_idx: -1,
        liq_desceu: false,
        liq_mov: false,
        fosco_todos: false,
        liq_mx: Default::default(),
        liq_cx: Vec::new(),
        liq_rel_layout: Default::default(),
        liq_layout_mov: false,
        liq_margem: 0,
        liq_desl: (0.0, 0.0),
        glass: false,
        fullscreen: false,
        hidden: false,
        reveal: 1.0,
        reveal_spring: anim::Spring::at(1.0, 19.0),
        bg: rf(0.0, 0.0, 0.0, 0.0),
        trash_full: false,
        drop_hit: -1,
        pos: 0,
        custom_icon: HashMap::new(),
        seen: HashMap::new(),
        shell_start: 0,
        stack: Vec::new(),
        stack_paths: Vec::new(),
        stack_at: 0,
        stack_rt: 0,
        stack_style: String::new(),
        foto: None,
        mon: 0,
    }
}
// ---- medidas (vídeo e capturas do Sequoia; Tahoe pelo guia macOS26-Theme-Reference; Leopard pelas fotos do 10.5)
fn tahoe() -> bool {
    liquid::on()
}
fn leo() -> bool {
    liquid::leopard()
}
/// System 1: faixa branca chapada com borda preta e sombra seca de 1 pixel, sem vidro atrás e sem cantos
fn s1() -> bool {
    liquid::system1()
}
/// opt-in (dock_fisica=1): smoothstep magnification with exact-integral spacing and bounces that land on the ground
fn physics_on() -> bool {
    shell::setting("dock_fisica", "0") == "1"
}
fn pad_top() -> f32 {
    d().tile * if tahoe() { 0.156 } else if leo() { 0.06 } else { 0.099 }
}
fn pad_bottom() -> f32 {
    d().tile * if tahoe() { 0.148 } else if leo() { 0.36 } else { 0.196 }
}
fn pad_x() -> f32 {
    d().tile * if tahoe() { 0.125 } else if leo() { 0.55 } else { 0.041 }
}
fn margin() -> f32 {
    if d().margem_pt >= 0.0 {
        d().margem_pt
    } else {
        d().tile * if leo() { 0.0 } else { 0.10 }
    }
}
fn sep_w() -> f32 {
    d().tile * if tahoe() { 0.484 } else if leo() { 0.80 } else { 0.40 }
}
fn slot() -> f32 {
    d().tile * if tahoe() { 1.0625 } else if leo() { 1.17 } else { 1.076 } + d().espaco
}
fn dock_radius() -> f32 {
    if s1() {
        0.0
    } else if d().raio_pct >= 0.0 {
        (d().tile + pad_top() + pad_bottom()) * 0.5 * d().raio_pct
    } else {
        d().tile * if tahoe() { 0.40 } else { 0.28 }
    }
}
fn art_pack() -> f32 {
    if leo() {
        1.25
    } else {
        1.0
    }
}
fn art_win() -> f32 {
    if leo() {
        1.0
    } else {
        0.80
    }
}
fn slot_factor(it: &It) -> f32 {
    let now = anim::now();
    let k = it.win.0 as isize;
    if it.leaving {
        return d().leave.get(&k).map(|f| 1.0 - anim::ease(((now - f.0) / slot_ms()).min(1.0) as f32)).unwrap_or(0.0);
    }
    d().appear.get(&k).map(|f| anim::ease(((now - f) / slot_ms()).min(1.0) as f32)).unwrap_or(1.0)
}
fn app_factor(it: &It) -> f32 {
    let now = anim::now();
    if it.kind == Kind::Ghost {
        return d().ghosts.get(it.ghost as usize).map(|g| 1.0 - anim::ease(((now - g.t0) / slot_ms()).min(1.0) as f32)).unwrap_or(0.0);
    }
    if it.kind != Kind::App {
        return 1.0;
    }
    let Some(a) = apps::list().get(it.app as usize) else { return 1.0 };
    d().app_in.get(&a.id).map(|f| anim::ease(((now - f) / slot_ms()).min(1.0) as f32)).unwrap_or(1.0)
}
fn slot_settled(it: &It) -> bool {
    !it.leaving && slot_factor(it) >= 0.999 && !genio::busy(it.win)
}
/// A Lixeira mudou fora do Dock (menu do item na mesa, Delete, o Finder): relê cheia/vazia para o ícone
pub(crate) fn atualizar_lixeira() {
    pedir_lixeira();
}

// ---- Lixeira cheia ou vazia, numa thread (o SHQueryRecycleBin chegou a segurar a interface 10 s; issue #32)
static LIX_RODANDO: AtomicBool = AtomicBool::new(false);
static LIX_DE_NOVO: AtomicBool = AtomicBool::new(false);
fn pedir_lixeira() {
    if shell::foto() {
        let mut q = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        d().trash_full = unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut q).is_ok() } && q.i64NumItems > 0;
        return;
    }
    if LIX_RODANDO.swap(true, Ordering::Relaxed) {
        LIX_DE_NOVO.store(true, Ordering::Relaxed);
        return;
    }
    std::thread::spawn(|| unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut cheia;
        loop {
            LIX_DE_NOVO.store(false, Ordering::Relaxed);
            let t0 = GetTickCount();
            let mut q = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
            cheia = SHQueryRecycleBinW(PCWSTR::null(), &mut q).is_ok() && q.i64NumItems > 0;
            let ms = GetTickCount() - t0;
            if ms > 500 {
                log!("dock: a Lixeira levou {ms} ms para responder (fora da interface)");
            }
            if !LIX_DE_NOVO.load(Ordering::Relaxed) {
                break;
            }
        }
        if ci.is_ok() {
            CoUninitialize();
        }
        shell::na_interface(Box::new(move || {
            LIX_RODANDO.store(false, Ordering::Relaxed);
            if LIX_DE_NOVO.swap(false, Ordering::Relaxed) {
                pedir_lixeira();
            }
            // issue #315: o resultado vale para todos os Docks (um por monitor), não só para o que está em uso agora
            // (o d() daqui é sempre o principal: os outros ficavam com a Lixeira vazia para sempre)
            for v in views() {
                let _g = UseView::new(v);
                if cheia != d().trash_full {
                    d().trash_full = cheia;
                    paint();
                }
            }
        }));
    });
}
fn sc() -> f32 {
    if let Some((_, s)) = d().foto {
        return s;
    }
    ui::scale(d().icons)
}
/// 0 embaixo, 1 esquerda, 2 direita (o Leopard fica sempre embaixo)
fn pos() -> i32 {
    if leo() {
        0
    } else {
        d().pos
    }
}
fn vert() -> bool {
    pos() != 0
}
/// espaço para ampliar e para a etiqueta (dos lados a etiqueta fica ao lado do ícone)
fn win_h() -> f32 {
    d().large + pad_top() + pad_bottom() + margin() + if vert() { 280.0 } else { 52.0 }
}
/// o monitor do Dock (dock_monitor = \\.\DISPLAY2; vazio = o principal), guardado por 2 s
fn dock_mon() -> HMONITOR {
    if d().mon != 0 {
        return HMONITOR(d().mon as *mut c_void);
    }
    static C: Global<(String, isize, u32)> = Global::new((String::new(), 0, 0));
    let c = C.get();
    // GitHub #14: com a barra do Windows nos outros monitores, o Dock fica no principal
    let want = if crate::principal::barra_secundaria() { String::new() } else { shell::setting("dock_monitor", "") };
    let now = unsafe { GetTickCount() };
    if c.1 != 0 && want == c.0 && now.wrapping_sub(c.2) < 2000 {
        return HMONITOR(c.1 as *mut c_void);
    }
    c.0 = want.clone();
    c.2 = now;
    let mut found = HMONITOR::default();
    unsafe {
        if !want.is_empty() {
            struct F<'a>(&'a str, HMONITOR);
            unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> BOOL {
                let f = &mut *(p.0 as *mut F);
                let mut mi = MONITORINFOEXW::default();
                mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
                if GetMonitorInfoW(hm, &mut mi as *mut _ as *mut MONITORINFO).as_bool() && from_w(&mi.szDevice).eq_ignore_ascii_case(f.0) {
                    f.1 = hm;
                    return FALSE;
                }
                TRUE
            }
            let mut f = F(&want, HMONITOR::default());
            let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut f as *mut _ as isize));
            found = f.1;
        }
        let hm = if found.0.is_null() { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) } else { found };
        if hm.0 as isize != c.1 && c.1 != 0 {
            log!("Dock: monitor {}", if want.is_empty() || found.0.is_null() { "principal" } else { &want });
        }
        c.1 = hm.0 as isize;
        hm
    }
}
fn monitor() -> RECT {
    if let Some((r, _)) = d().foto {
        return r;
    }
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(dock_mon(), &mut mi);
    }
    mi.rcMonitor
}
/// a janela dos ícones na tela (px): embaixo, a faixa de baixo do monitor; dos lados, a coluna da borda abaixo da barra
fn strip() -> RECT {
    let m = monitor();
    let h = (win_h() * sc()).round() as i32;
    let top = m.top + if d().foto.is_some() { (menubar::bar_pt() * sc()).round() as i32 } else { menubar::reserved_on(dock_mon()) };
    match pos() {
        1 => RECT { left: m.left, top, right: m.left + h, bottom: m.bottom },
        2 => RECT { left: m.right - h, top, right: m.right, bottom: m.bottom },
        _ => RECT { left: m.left, top: m.bottom - h, right: m.right, bottom: m.bottom },
    }
}
/// comprimento disponível ao longo do Dock (pt)
fn axis_len() -> f32 {
    let s = strip();
    (if vert() { s.bottom - s.top } else { s.right - s.left }) as f32 / sc()
}
fn to_win(x: f32, y: f32) -> Ponto {
    match pos() {
        1 => pt(win_h() - y, x),
        2 => pt(y, x),
        _ => pt(x, y),
    }
}
fn to_local(x: f32, y: f32) -> Ponto {
    match pos() {
        1 => pt(y, win_h() - x),
        2 => pt(y, x),
        _ => pt(x, y),
    }
}
fn dock_matrix() -> Matrix3x2 {
    match pos() {
        1 => Matrix3x2 { M11: 0.0, M12: 1.0, M21: -1.0, M22: 0.0, M31: win_h(), M32: 0.0 },
        2 => Matrix3x2 { M11: 0.0, M12: 1.0, M21: 1.0, M22: 0.0, M31: 0.0, M32: 0.0 },
        _ => mat::ident(),
    }
}
fn rect_to_win(r: RectF) -> RectF {
    let (a, b) = (to_win(r.left, r.top), to_win(r.right, r.bottom));
    rf(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y))
}
/// um quadrado do sistema do Dock em pé na janela (ícones não giram)
fn up(r: RectF) -> RectF {
    let c = to_win((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (w, h) = ((r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0);
    rf(c.x - w, c.y - h, c.x + w, c.y + h)
}
fn to_screen(x: f32, y: f32) -> POINT {
    let (s, k) = (strip(), sc());
    let p = to_win(x, y);
    POINT { x: s.left + (p.x * k).round() as i32, y: s.top + (p.y * k).round() as i32 }
}
/// ícone sendo arrastado: uma janela própria, em camadas, que segue o ponteiro (issue #208). Antes ele era
/// pintado dentro da faixa do Dock e sumia assim que o ponteiro saía da faixa
unsafe fn arrasta_paint() {
    let st = d();
    if st.press < 0 || (st.press as usize) >= st.items.len() || st.items[st.press as usize].kind != Kind::App {
        return;
    }
    let ai = st.items[st.press as usize].app as usize;
    let k = sc();
    let art = st.tile * if st.custom_icon.get(&apps::list()[ai].id) == Some(&true) || apps::list()[ai].mac { art_pack() } else { art_win() };
    let label = st.drag_out && !apps::list()[ai].finder;
    let lh = if label { 34.0 } else { 0.0 };
    let (ww, wh) = (((art * k).ceil() as i32).max(1), (((art + lh) * k).ceil() as i32).max(1));
    if st.drag_wnd.0.is_null() {
        let hi = HINSTANCE(comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map(|m| m.0).unwrap_or_default());
        st.drag_wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellDockArrasto"), w!(""), WS_POPUP, 0, 0, ww, wh, None, None, hi, None).unwrap_or_default();
        if st.drag_wnd.0.is_null() {
            return; // sem a janela, o desenho de sempre dentro da faixa continua
        }
        st.drag_gi.hwnd = st.drag_wnd;
    }
    let mut c = POINT::default();
    let _ = GetCursorPos(&mut c);
    let _ = SetWindowPos(st.drag_wnd, HWND_TOPMOST, c.x - ww / 2, c.y - ((lh + art / 2.0) * k) as i32, ww, wh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let Some(dc) = ui::gpu_begin(&mut st.drag_gi, ww, wh, k) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    if st.drag_bm.is_none() {
        let a = &mut apps::list()[ai];
        apps::ensure_icon(a, (art * k) as i32);
        st.drag_bm = ui::bitmap(&rt, a.iw, a.ih, &a.icon);
    }
    if let Some(b) = &st.drag_bm {
        rt.DrawBitmap(b, Some(&rf(0.0, lh, art, lh + art)), if st.drag_out { 0.5 } else { 1.0 }, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    }
    if label {
        if let (Some(tfl), Ok(br)) = (st.tf_label.clone(), rt.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 0.92), None)) {
            let t = tr("Remover");
            let tw = ui::text_width(&tfl, &t) + 22.0;
            let cx = ww as f32 / k / 2.0;
            let r = rf(cx - tw / 2.0, 2.0, cx + tw / 2.0, 26.0);
            br.SetColor(&col(0.17, 0.17, 0.18, 0.92));
            rt.FillRoundedRectangle(&comum::rr(r, 6.0, 6.0), &br);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.92));
            rt.DrawText(&w_(&t), &tfl, &r, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
    ui::gpu_end(&mut st.drag_gi);
}
/// fim do arrasto: esconde a janela do ícone e solta o bitmap (recriado no arrasto seguinte)
fn arrasta_fim() {
    let st = d();
    st.drag_bm = None;
    if !st.drag_wnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(st.drag_wnd, SW_HIDE);
        }
    }
}
fn to_screen_rect(local: RectF) -> RECT {
    let (s, k) = (strip(), sc());
    let r = rect_to_win(local);
    RECT { left: s.left + (r.left * k).round() as i32, top: s.top + (r.top * k).round() as i32, right: s.left + (r.right * k).round() as i32, bottom: s.top + (r.bottom * k).round() as i32 }
}
fn screen_to_local(p: POINT) -> Ponto {
    let (s, k) = (strip(), sc());
    to_local((p.x - s.left) as f32 / k, (p.y - s.top) as f32 / k)
}
/// coordenada de tela que cresce para dentro da tela (arrastar o separador muda o tamanho)
fn inward(c: POINT) -> i32 {
    match pos() {
        1 => c.x,
        2 => -c.x,
        _ => -c.y,
    }
}
/// muitos apps abertos: o Dock encolhe para caber na tela (como no Mac)
fn fit_tile() {
    d().tile = d().tile_want;
    let w = axis_len() - 16.0;
    let mut units = 0.0;
    for it in &d().items {
        units += if it.kind == Kind::Sep { sep_w() / d().tile } else { slot() / d().tile };
    }
    units += 2.0 * pad_x() / d().tile;
    if units > 0.0 && d().tile * units > w {
        d().tile = (w / units).max(16.0);
    }
}
fn build_items() {
    let st = d();
    st.items.clear();
    let l = apps::list();
    // as divisórias do usuário: depois do app fixo que seguem ("*": antes do primeiro app fixo)
    let mut tem_star = false;
    for (i, a) in l.iter().enumerate() {
        let fixo = a.pinned && !a.finder;
        if fixo && !tem_star {
            push_divisorias(&mut st.items, "*");
            tem_star = true;
        }
        if !(a.finder && !st.mostra_finder && a.wins.is_empty()) {
            st.items.push(It::new(Kind::App, i as i32));
        }
        if a.finder && !leo() && st.mostra_launchpad {
            st.items.push(It::new(Kind::Launchpad, -1));
        }
        if fixo {
            push_divisorias(&mut st.items, &a.id);
        }
    }
    if !tem_star {
        push_divisorias(&mut st.items, "*");
    }
    // quem entrou e quem saiu desde a última vez
    let now0 = anim::now();
    let cur: Vec<(String, bool)> = l.iter().map(|a| (a.id.clone(), a.mac || st.custom_icon.get(&a.id) == Some(&true))).collect();
    if st.built_once && !st.dragging {
        for (id, _) in &cur {
            if !st.prev_apps.iter().any(|p| &p.0 == id) {
                st.app_in.insert(id.clone(), now0);
            }
        }
        for (k, p) in st.prev_apps.iter().enumerate() {
            if !cur.iter().any(|c| c.0 == p.0) && !st.ghosts.iter().any(|g| g.id == p.0) {
                st.ghosts.push(Ghost { id: p.0.clone(), mac: p.1, t0: now0, pos: k });
            }
        }
    }
    st.built_once = true;
    st.prev_apps = cur;
    st.app_in.retain(|_, t| now0 - *t <= slot_ms() + 30.0);
    st.ghosts.retain(|g| now0 - g.t0 <= slot_ms() + 30.0);
    for gi in 0..st.ghosts.len() {
        let mut seen = 0;
        let mut at = st.items.len();
        for (k, it) in st.items.iter().enumerate() {
            if it.kind != Kind::App {
                continue;
            }
            if seen >= st.ghosts[gi].pos {
                at = k;
                break;
            }
            seen += 1;
        }
        let mut g = It::new(Kind::Ghost, -1);
        g.ghost = gi as i32;
        st.items.insert(at, g);
    }
    // issue #49: os abertos que não estão no Dock ficam depois de uma divisória
    if st.separa_abertos && !leo() {
        let mut tem_fixo = false;
        for k in 0..st.items.len() {
            if st.items[k].kind != Kind::App {
                continue;
            }
            let a = &l[st.items[k].app as usize];
            if a.pinned || a.finder {
                tem_fixo = true;
                continue;
            }
            if tem_fixo {
                st.items.insert(k, It::new(Kind::Sep, -1));
            }
            break;
        }
    }
    if st.mostra_sep || leo() {
        st.items.push(It::new(Kind::Sep, -1));
    }
    if leo() {
        st.items.push(It::new(Kind::Launchpad, -1)); // Leopard: a pasta Aplicativos à direita, como as Pilhas do 10.5
    }
    if shell::setting("dock_downloads", "1") != "0" {
        st.items.push(It::new(Kind::Downloads, -1));
    }
    // as pastas do usuário (dock-pastas.txt), entre o Downloads e as minimizadas (issue #108)
    for k in 0..folders().len() {
        let mut fi = It::new(Kind::Folder, -1);
        fi.folder = k as i32;
        st.items.push(fi);
    }
    // minimizadas: as que continuam ficam na ordem; as novas entram no fim
    let mut mins: Vec<(HWND, i32)> = Vec::new();
    for (i, a) in l.iter().enumerate() {
        for w in &a.wins {
            if w.minimized && !revelar::owns(w.hwnd) && genio::phase(w.hwnd) != 2 && !apps::is_hidden(w.hwnd) {
                mins.push((w.hwnd, i as i32));
            }
        }
    }
    let now = anim::now();
    for (i, a) in l.iter().enumerate() {
        for w in &a.wins {
            if genio::phase(w.hwnd) == 2 && !st.leave.contains_key(&(w.hwnd.0 as isize)) {
                st.leave.insert(w.hwnd.0 as isize, (now, i as i32));
            }
        }
    }
    st.leave.retain(|_, v| now - v.0 <= slot_ms() + 30.0);
    for (mh, _) in &mins {
        st.appear.entry(mh.0 as isize).or_insert(now);
    }
    st.appear.retain(|k, _| mins.iter().any(|m| m.0 .0 as isize == *k));
    let in_mins = |h: HWND| mins.iter().find(|m| m.0 == h).map(|m| m.1).unwrap_or(-1);
    let mut keep: Vec<HWND> = st.min_order.iter().copied().filter(|h| in_mins(*h) >= 0 || st.leave.contains_key(&(h.0 as isize))).collect();
    for (mh, _) in &mins {
        if !keep.contains(mh) {
            keep.push(*mh);
        }
    }
    st.min_order = keep;
    if st.min_no_icone {
        st.min_order.clear();
    }
    for h in st.min_order.clone() {
        let ai = in_mins(h);
        let mut it = It::new(Kind::MinWin, if ai >= 0 { ai } else { st.leave.get(&(h.0 as isize)).map(|v| v.1).unwrap_or(-1) });
        it.win = h;
        it.leaving = ai < 0;
        if it.app >= 0 && (it.app as usize) < l.len() {
            st.items.push(it);
        }
    }
    let order = st.min_order.clone();
    st.thumbs.retain(|k, th| {
        let keep = order.iter().any(|h| h.0 as isize == *k);
        if !keep {
            unsafe {
                let _ = DwmUnregisterThumbnail(*th);
            }
        }
        keep
    });
    if shell::setting("dock_mostrar_mesa", "0") == "1" {
        st.items.push(It::new(Kind::Mesa, -1));
    }
    st.items.push(It::new(Kind::Trash, -1));
    // a lista pode ter encolhido (uma janela minimizada que saiu do Dock): o ícone sob o ponteiro e o apertado não podem
    // apontar para além do fim, senão a prévia e o arrastar liam fora da lista e o Shell caía
    if st.hover >= st.items.len() as i32 {
        st.hover = -1;
    }
    if st.press >= st.items.len() as i32 {
        st.press = -1;
    }
    pedir_lixeira();
    fit_tile();
}
/// a lista de apps mudou desde o último build_items (um apps::refresh() sem dock::update(), como o do HSHELL_FLASH ou
/// o do Win+W): os índices `it.app` apontam para a lista antiga. Um app que saiu do fim da lista derrubava o Shell com
/// "index out of bounds" no próximo quadro da animação
fn itens_velhos() -> bool {
    let l = apps::list();
    let p = &d().prev_apps;
    l.len() != p.len() || l.iter().zip(p).any(|(a, q)| a.id != q.0)
}
/// posições e tamanhos (com ampliação), centralizado na tela
fn layout() {
    if itens_velhos() {
        build_items();
    }
    let st = d();
    let w = axis_len();
    let slot = slot();
    let mut base = pad_x();
    let mut c0 = Vec::new();
    for it in &st.items {
        let wd = if it.kind == Kind::Sep { sep_w() } else { slot };
        c0.push(base + wd / 2.0);
        base += wd;
    }
    base += pad_x();
    let left0 = (w - base) / 2.0;
    // Continuous-integral elastic magnification (smoothstep falloff + exact antiderivative shift)
    // dock_curva_mac: no Dock do macOS 27 o alcance é 3 × o ícone (fSize 3.0) e a borda de cada ícone anda
    // sin(pi*d/2F), então o tamanho cai como cos(pi*d/2F) (cos, não cos²)
    let mac = st.curva_mac;
    let (m, r) = (st.large / st.tile, if mac { 3.0 * st.tile / slot } else if tahoe() { 3.5 } else { 2.6 });
    let mut wv = Vec::new();
    let mut total = pad_x() * 2.0;
    // issue #532: a largura com a ampliação inteira (o fundo é outra janela e chega um quadro depois dos ícones: na
    // entrada da ampliação ele já nasce do tamanho final e os ícones crescem por dentro dele, sem sair pela borda)
    let mut total_cheio = pad_x() * 2.0;
    let mx = if st.mouse_x >= 0.0 { st.mouse_x } else { st.last_mouse_x };
    // "Animações líquidas": a ampliação segue o ponteiro numa mola rápida sem quique (rust-glass), sem tremer
    let liq = comum::liquido::em_tudo() && !anim::reduce_motion();
    let dt_liq = if liq { st.liq_rel_layout.dt() } else { 0.0 };
    st.liq_layout_mov = false;
    let mx = if liq && mx >= 0.0 {
        let mexe = st.liq_mx.step(mx, comum::liquido::Tuning::new(0.10, 1.0), dt_liq);
        st.liq_layout_mov |= mexe && st.mouse_x >= 0.0;
        st.liq_mx.value
    } else {
        st.liq_mx = Default::default();
        mx
    };
    let mag_on = st.magnify && mx >= 0.0 && st.mag_amt > 0.001 && !st.dragging;
    for i in 0..st.items.len() {
        let mut s = 1.0;
        let mut s_cheio = 1.0;
        let kind = st.items[i].kind;
        if mag_on && kind != Kind::Sep {
            let dd = (mx - (left0 + c0[i])).abs() / slot;
            if dd < r {
                let f = if mac { mag_falloff_curve(dd, r, true) } else { mag_curve(dd / r) };
                s = 1.0 + (m - 1.0) * f * st.mag_amt;
                s_cheio = 1.0 + (m - 1.0) * f;
            }
        }
        let mut sep_s = 1.0;
        let mut sep_cheio = 1.0;
        if tahoe() && mag_on && kind == Kind::Sep {
            let dd = (mx - (left0 + c0[i])).abs() / slot;
            if dd < r {
                let f = if mac { mag_falloff_curve(dd, r, true) } else { mag_curve(dd / r) };
                sep_s = 1.0 + (40.0 / 31.0 - 1.0) * f * st.mag_amt;
                sep_cheio = 1.0 + (40.0 / 31.0 - 1.0) * f;
            }
        }
        st.items[i].size = if kind == Kind::Sep { 0.0 } else { st.tile * s };
        let it = st.items[i];
        let fator = if kind == Kind::MinWin { slot_factor(&it) } else { app_factor(&it) };
        wv.push(if kind == Kind::Sep { sep_w() * sep_s } else { slot * s * fator });
        total += *wv.last().unwrap();
        total_cheio += if kind == Kind::Sep { sep_w() * sep_cheio } else { slot * s_cheio * fator };
    }
    // arrastando um app fixo: os outros abrem espaço ao vivo onde ele cairia
    let mut order: Vec<usize> = (0..st.items.len()).collect();
    let l = apps::list();
    // App aberto ou recente (depois da divisória) também: levado para cima dos fixos, abre o espaço e, solto ali, fica
    // fixo nesse lugar (como no Mac). Longe dos fixos ele fica onde está.
    let drag = if st.dragging && st.press >= 0 && (st.press as usize) < st.items.len() && st.items[st.press as usize].kind == Kind::App && !l[st.items[st.press as usize].app as usize].finder { st.press } else { -1 };
    let drag_fixo = drag >= 0 && l[st.items[drag as usize].app as usize].pinned;
    st.drag_to = -1;
    if drag >= 0 {
        let du = drag as usize;
        order.retain(|&x| x != du);
        total -= wv[du];
        let mut longe = false; // não fixo e o ponteiro fora da área dos fixos: sem espaço aberto
        if !drag_fixo && !st.drag_out {
            let mut xx = (w - total - wv[du]) / 2.0 + pad_x();
            let mut fim_fixos = -1.0f32;
            for &oi in &order {
                let it = &st.items[oi];
                xx += wv[oi];
                if it.kind == Kind::App && l.get(it.app as usize).is_some_and(|a| a.pinned || a.finder) {
                    fim_fixos = xx;
                }
            }
            longe = fim_fixos < 0.0 || st.mouse_x > fim_fixos + wv[du] * 0.5;
        }
        if longe || (st.drag_out && !drag_fixo) {
            order.insert(du.min(order.len()), du);
            total += wv[du];
        } else if !st.drag_out {
            let mut xx = (w - total - wv[du]) / 2.0 + pad_x();
            let (mut p, mut first_pinned, mut last_pinned) = (-1i32, -1i32, -1i32);
            for (k, &oi) in order.iter().enumerate() {
                let it = &st.items[oi];
                let pinned = it.kind == Kind::App && l.get(it.app as usize).is_some_and(|a| a.pinned && !a.finder);
                if pinned {
                    if first_pinned < 0 {
                        first_pinned = k as i32;
                    }
                    last_pinned = k as i32;
                }
                let c = xx + wv[oi] / 2.0;
                if p < 0 && pinned && st.mouse_x < c {
                    p = k as i32;
                }
                xx += wv[oi];
            }
            if first_pinned < 0 {
                first_pinned = order.len() as i32 - 1;
                last_pinned = first_pinned;
            }
            if p < 0 {
                p = last_pinned + 1;
            }
            p = p.clamp(first_pinned, last_pinned + 1);
            order.insert(p as usize, du);
            total += wv[du];
            let from = st.items[du].app;
            let pu = p as usize;
            st.drag_to = if p > first_pinned {
                let prev = st.items[order[pu - 1]].app;
                prev + (prev < from) as i32
            } else if pu + 1 < order.len() && st.items[order[pu + 1]].kind == Kind::App {
                let nx = st.items[order[pu + 1]].app;
                nx - (nx > from) as i32
            } else {
                from
            };
        }
    }
    // app arrastado do Launchpad por cima do Dock: os fixos abrem um espaço onde ele ficaria (como no Mac)
    st.ext_at = -1;
    let mut vao = usize::MAX;
    if drag < 0 && st.ext_x >= 0.0 {
        let mut xx = (w - total - slot) / 2.0 + pad_x();
        let (mut p, mut first_pinned, mut last_pinned, mut depois_finder) = (-1i32, -1i32, -1i32, 0i32);
        for (k, &oi) in order.iter().enumerate() {
            let it = &st.items[oi];
            let app = it.kind == Kind::App && it.app >= 0 && (it.app as usize) < l.len();
            let pinned = app && l[it.app as usize].pinned && !l[it.app as usize].finder;
            if pinned {
                if first_pinned < 0 {
                    first_pinned = k as i32;
                }
                last_pinned = k as i32;
            }
            // sem fixos, o lugar é logo depois do Finder (e do Launchpad ao lado dele)
            if (app && l[it.app as usize].finder) || (it.kind == Kind::Launchpad && k as i32 == depois_finder) {
                depois_finder = k as i32 + 1;
            }
            if p < 0 && pinned && st.ext_x < xx + wv[oi] / 2.0 {
                p = k as i32;
            }
            xx += wv[oi];
        }
        if first_pinned < 0 {
            first_pinned = depois_finder;
            last_pinned = depois_finder - 1;
        }
        if p < 0 {
            p = last_pinned + 1;
        }
        p = p.clamp(first_pinned, last_pinned + 1);
        vao = p as usize;
        total += slot;
        if vao < order.len() && vao as i32 <= last_pinned {
            st.ext_at = order[vao..=last_pinned as usize].iter().map(|&oi| st.items[oi]).find(|it| it.kind == Kind::App).map(|it| it.app).unwrap_or(-1);
        }
    }
    let has_anim_slot = st.items.iter().any(|it| {
        let f = if it.kind == Kind::MinWin { slot_factor(it) } else { app_factor(it) };
        f < 0.999
    });
    if mag_on && drag < 0 && !has_anim_slot && physics_on() && vao == usize::MAX {
        let range = (r * slot).max(1.0);
        let strength = (m - 1.0) * st.mag_amt;
        let cur_rel = mx - left0 - pad_x();
        let rest_w = (base - pad_x() * 2.0).max(0.0);
        let shift_of = |rx: f32| strength * range * mag_integral((rx - cur_rel) / range);
        let (sl, sr) = (shift_of(0.0), shift_of(rest_w));
        let centering = -(sl + sr) * 0.5;
        let elastic_total = rest_w + (sr - sl) + pad_x() * 2.0;
        total = elastic_total;
        for &i in &order {
            let rx = c0[i] - pad_x();
            st.items[i].cx = left0 + pad_x() + rx + shift_of(rx) + centering;
        }
    } else {
        let desliza = st.dragging || st.ext_x >= 0.0 || anim::now() < st.ext_ate;
        let mut x = (w - total) / 2.0 + pad_x();
        for (k, &i) in order.iter().enumerate() {
            if k == vao {
                x += slot;
            }
            let target = x + wv[i] / 2.0;
            if liq {
                // os ícones abrem espaço numa mola do rust-glass (SMOOTH), interrompível no meio
                if st.liq_cx.len() != st.items.len() {
                    st.liq_cx = st.items.iter().map(|it| comum::liquido::Spring::new(it.cx)).collect();
                }
                let sp = &mut st.liq_cx[i];
                if desliza && st.items[i].cx > 0.0 {
                    st.liq_layout_mov |= sp.step(target, comum::liquido::Tuning::SMOOTH, dt_liq);
                } else {
                    sp.set(target);
                }
                st.items[i].cx = sp.value;
                x += wv[i];
                continue;
            }
            let it = &mut st.items[i];
            it.cx = if desliza && it.cx > 0.0 { it.cx + (target - it.cx) * 0.35 } else { target };
            x += wv[i];
        }
    }
    if drag >= 0 && st.drag_out {
        st.items[drag as usize].cx = -1000.0;
    }
    let h = win_h();
    let hide = (1.0 - anim::ease_in_out(st.reveal)) * (st.tile + pad_top() + pad_bottom() + margin() + 2.0);
    let bottom = h - margin() + hide;
    // entrando na ampliação: o fundo (outra janela, um quadro atrás) vai um quadro À FRENTE dos ícones, não direto ao
    // tamanho final. Com o tamanho final as bordas corriam na frente e o Dock parecia fora de sincronia com os ícones
    // (Discord, 15/12/2026). ~30% do que falta = um quadro de 60 Hz da curva de 50 ms da ampliação (issue #532 continua
    // resolvida: nenhum ícone passa da borda)
    let largura = if st.magnify && st.mouse_x >= 0.0 && st.mag_amt < 0.999 && !st.dragging && total_cheio > total {
        total + (total_cheio - total) * 0.3
    } else {
        total
    };
    st.bg = rf((w - largura) / 2.0, bottom - (st.tile + pad_top() + pad_bottom()), (w + largura) / 2.0, bottom);
    // Dock na lateral (issue #567): ampliado, o Dock passava do topo da janela (logo abaixo da barra de menus) e os ícones
    // de cima saíam cortados. Como no Mac, ícones e fundo deslizam para dentro (até onde cabem)
    if vert() {
        // o começo (x = 0) é o topo, colado na barra de menus: ele tem prioridade; o fim é o pé da tela
        let desl = if st.bg.left < 0.0 { -st.bg.left } else if st.bg.right > w { (w - st.bg.right).max(-st.bg.left) } else { 0.0 };
        if desl != 0.0 {
            st.bg.left += desl;
            st.bg.right += desl;
            for it in st.items.iter_mut() {
                if it.cx > -999.0 {
                    it.cx += desl;
                }
            }
        }
    }
}
fn reset_bmps(rt: &ID2D1RenderTarget) {
    let k = ui::chave_alvo(rt);
    if d().bmp_rt != k {
        d().bmps.clear();
        d().bmp_rt = k;
    }
}
/// ícone do pacote por nome (Downloads, Lixeira, Launchpad), em cache por render target
fn pack_bitmap(rt: &ID2D1RenderTarget, name: &str) -> Option<ID2D1Bitmap> {
    reset_bmps(rt);
    // as pastas e a Lixeira não seguem o estilo dos ícones (como no macOS 26); no Transparente escuro ficam cinza
    let keep = name.starts_with("folder") || name.starts_with("trash");
    let gray = keep && ui::icon_style() == "transparente" && ui::dark();
    let st = if keep { "padrao".to_string() } else { ui::icon_style() };
    let key = format!("pack:{}:{name}", if keep { st.clone() + if gray { "/cinza" } else { "" } } else { ui::icon_style_key() });
    if let Some(b) = d().bmps.get(&key) {
        return b.clone();
    }
    let path = ui::pack_icon(name);
    let mut b = None;
    if let Some(mut img) = if path.is_empty() { None } else { ui::load_png(&path) } {
        ui::style_icon(img.w, img.h, &mut img.px, &st);
        if gray {
            for p in img.px.chunks_exact_mut(4) {
                let l = ((0.2126 * p[2] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[0] as f64) * 0.92).min(255.0).round() as u8;
                let v = l.min(p[3]);
                p[0] = v;
                p[1] = v;
                p[2] = v;
            }
        }
        b = ui::bitmap(rt, img.w, img.h, &img.px);
    }
    d().bmps.insert(key, b.clone());
    b
}
// ---- Downloads "como Pilha": os arquivos mais novos empilhados em vez da pasta (imagens lidas numa thread)
type StackPreview = (Vec<String>, Vec<(String, ui::Img)>);
static STACK_NEW: Mutex<Option<StackPreview>> = Mutex::new(None);
static STACK_BUSY: AtomicBool = AtomicBool::new(false);
fn stack_mode() -> bool {
    // foto --exemplo: a pasta Downloads, não a pilha com os arquivos baixados da pessoa
    !crate::foto::exemplo() && shell::setting("pilha_exibir", "pilha") == "pilha"
}
fn refresh_stack(px: i32) {
    let now = unsafe { GetTickCount() };
    if STACK_BUSY.load(Ordering::Relaxed) || (d().stack_at != 0 && now.wrapping_sub(d().stack_at) < 4000) {
        return;
    }
    d().stack_at = now.max(1);
    let anteriores = d().stack_paths.clone();
    let ordem = shell::setting("pilha_ordem", "adicao");
    let carrega = move |pasta: &str| {
        let paths = pilhas::listar_downloads(3, &ordem, pasta);
        if paths == anteriores {
            return false;
        }
        let imgs = paths.iter().filter_map(|p| ui::mac_folder_image(p, px).or_else(|| ui::file_image(p, px)).map(|i| (p.clone(), i))).collect();
        *STACK_NEW.lock().unwrap() = Some((paths, imgs));
        true
    };
    if shell::foto() {
        carrega(&shell::setting("pilha_pasta_teste", ""));
        return;
    }
    STACK_BUSY.store(true, Ordering::Relaxed);
    let w = d().icons.0 as isize;
    std::thread::spawn(move || unsafe {
        let co = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mudou = carrega("");
        if co.is_ok() {
            CoUninitialize();
        }
        STACK_BUSY.store(false, Ordering::Relaxed);
        if mudou && w != 0 {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_DOCKSTACK, WPARAM(0), LPARAM(0));
        }
    });
}
/// a pilha no lugar do ícone (de trás para a frente: o mais novo por cima, um pouco girado cada um)
unsafe fn draw_stack(rt: &ID2D1RenderTarget, ir: RectF) -> bool {
    let st = ui::icon_style();
    let k = ui::chave_alvo(rt);
    if d().stack_rt != k || st != d().stack_style {
        for s in d().stack.iter_mut() {
            s.2 = None;
        }
        d().stack_rt = k;
        d().stack_style = st;
    }
    if let Some((paths, v)) = STACK_NEW.lock().unwrap().take() {
        d().stack_paths = paths;
        d().stack = v.into_iter().map(|(p, i)| (p, i, None)).collect();
    }
    if d().stack.is_empty() {
        return false;
    }
    let (cx, cy, side) = ((ir.left + ir.right) / 2.0, (ir.top + ir.bottom) / 2.0, (ir.right - ir.left) * 0.86);
    const ROT: [f32; 3] = [0.0, -7.0, 6.0];
    let mut old = Matrix3x2::default();
    rt.GetTransform(&mut old);
    for i in (0..d().stack.len()).rev() {
        let s = &mut d().stack[i];
        if s.2.is_none() && !s.1.px.is_empty() {
            s.2 = ui::bitmap(rt, s.1.w, s.1.h, &s.1.px);
        }
        let Some(b) = &s.2 else { continue };
        let sz = b.GetSize();
        let kk = (side / sz.width).min(side / sz.height);
        let (w, h) = (sz.width * kk, sz.height * kk);
        let dy = i as f32 * side * 0.04;
        rt.SetTransform(&mat::mul(&mat::rot(ROT[i % 3], cx, cy), &old));
        rt.DrawBitmap(b, Some(&rf(cx - w / 2.0, cy - h / 2.0 - dy, cx + w / 2.0, cy + h / 2.0 - dy)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    }
    rt.SetTransform(&old);
    true
}
/// o ícone já é um quadrado arredondado cheio (formato dos ícones do Mac)?
pub fn is_tile_shaped(w: u32, h: u32, px: &[u8]) -> bool {
    if w == 0 || h == 0 || px.len() < (w * h * 4) as usize {
        return true;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w as i32, h as i32, -1i32, -1i32);
    for y in 0..h {
        for x in 0..w {
            if px[((y * w + x) * 4 + 3) as usize] > 40 {
                x0 = x0.min(x as i32);
                x1 = x1.max(x as i32);
                y0 = y0.min(y as i32);
                y1 = y1.max(y as i32);
            }
        }
    }
    if x1 < 0 {
        return true;
    }
    let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
    if bw / bh < 0.9 || bw / bh > 1.1 {
        return false;
    }
    let a = |fx: f32, fy: f32| {
        let (x, y) = (x0 + (fx * (bw - 1.0)) as i32, y0 + (fy * (bh - 1.0)) as i32);
        px[((y as u32 * w + x as u32) * 4 + 3) as usize]
    };
    [(0.5, 0.06), (0.06, 0.5), (0.94, 0.5), (0.5, 0.94), (0.5, 0.5)].iter().all(|q| a(q.0, q.1) >= 200)
}
/// Tahoe (issue #45): o ícone fora do formato vai para dentro do quadrado arredondado cinza (dock_icones_cinza)
/// ícone quadrado cheio de cantos vivos (Buzz, Affinity, capas de jogos): passava como "já no formato" e aparecia como
/// um quadrado reto no meio dos ícones arredondados (PR #262). Os cantos opacos da caixa do desenho denunciam; aí recorta
/// pelo mesmo quadrado arredondado do jail (raio 22,5%), com a borda suavizada.
pub fn arredonda_cantos(w: u32, h: u32, px: &mut [u8]) {
    let (w, h) = (w as i32, h as i32);
    let a = |px: &[u8], x: i32, y: i32| px[((y * w + x) * 4 + 3) as usize];
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, -1, -1);
    for y in 0..h {
        for x in 0..w {
            if a(px, x, y) > 40 {
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
            }
        }
    }
    if x1 < 0 {
        return;
    }
    let (bw, bh) = ((x1 - x0 + 1) as f32, (y1 - y0 + 1) as f32);
    let r = bw.min(bh) * 0.225;
    let d = 1.max((bw.min(bh) * 0.02) as i32); // um pouco para dentro do canto (borda serrilhada do ícone)
    let vivos = [(x0 + d, y0 + d), (x1 - d, y0 + d), (x0 + d, y1 - d), (x1 - d, y1 - d)].iter().filter(|&&(x, y)| a(px, x, y) > 200).count();
    if vivos < 3 {
        return; // já arredondado (ou de formato próprio)
    }
    let (cx, cy) = (x0 as f32 + bw / 2.0, y0 as f32 + bh / 2.0);
    for y in 0..h {
        for x in 0..w {
            let qx = ((x as f32 + 0.5 - cx).abs() - (bw / 2.0 - r)).max(0.0);
            let qy = ((y as f32 + 0.5 - cy).abs() - (bh / 2.0 - r)).max(0.0);
            let cov = (0.5 - ((qx * qx + qy * qy).sqrt() - r)).clamp(0.0, 1.0);
            if cov >= 1.0 {
                continue;
            }
            let o = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                px[o + c] = (px[o + c] as f32 * cov).round() as u8; // pré-multiplicado: tudo junto
            }
        }
    }
}
pub fn cela(w: u32, h: u32, px: &mut Vec<u8>) {
    if !tahoe() || shell::setting("dock_icones_cinza", "1") != "1" {
        return;
    }
    if is_tile_shaped(w, h, px) {
        arredonda_cantos(w, h, px);
        return;
    }
    *px = jail(w, h, px, ui::icon_style() == "escuro");
}
/// o quadrado cinza com n px de lado e o ícone no meio, levado ao tamanho certo uma vez só e colado em pixel inteiro
pub fn cela_em(n: u32, img: ui::Img, dark: bool) -> ui::Img {
    let mut d = (n as f32 * 0.70).round() as u32;
    d -= (n - d) % 2; // margens iguais dos dois lados
    let i = if img.w.max(img.h) == d { img } else { ui::reduz(img, d) };
    let mut px = fundo_da_cela(n, n, dark);
    let (ox, oy) = ((n - i.w.min(n)) / 2, (n - i.h.min(n)) / 2);
    for y in 0..i.h.min(n) {
        for x in 0..i.w.min(n) {
            let (p, o) = (((y * i.w + x) * 4) as usize, (((y + oy) * n + x + ox) * 4) as usize);
            let resto = 255 - i.px[p + 3] as u32;
            for c in 0..4 {
                px[o + c] = (i.px[p + c] as u32 + (px[o + c] as u32 * resto + 127) / 255).min(255) as u8;
            }
        }
    }
    ui::Img { w: n, h: n, px }
}
fn fundo_da_cela(w: u32, h: u32, dark: bool) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    let (ww, hh) = (w as f32, h as f32);
    let r = ww * 0.225;
    for y in 0..h {
        for x in 0..w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let qx = ((px - ww / 2.0).abs() - (ww / 2.0 - r)).max(0.0);
            let qy = ((py - hh / 2.0).abs() - (hh / 2.0 - r)).max(0.0);
            let dd = (qx * qx + qy * qy).sqrt() - r;
            let cov = (0.5 - dd).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let t = py / hh;
            let c = if dark { 0.30 - 0.08 * t } else { 0.96 - 0.10 * t };
            let o = ((y * w + x) * 4) as usize;
            let v = (c * 255.0 * cov).round() as u8;
            out[o] = v;
            out[o + 1] = v;
            out[o + 2] = v;
            out[o + 3] = (255.0 * cov).round() as u8;
        }
    }
    out
}
fn jail(w: u32, h: u32, src: &[u8], dark: bool) -> Vec<u8> {
    let mut out = fundo_da_cela(w, h, dark);
    let (ww, hh) = (w as f32, h as f32);
    let s = 0.70f32;
    let (ox, oy) = (ww * (1.0 - s) / 2.0, hh * (1.0 - s) / 2.0);
    for y in 0..h {
        for x in 0..w {
            let sx = (x as f32 + 0.5 - ox) / s - 0.5;
            let sy = (y as f32 + 0.5 - oy) / s - 0.5;
            if sx < -1.0 || sy < -1.0 || sx > ww || sy > hh {
                continue;
            }
            let (ix, iy) = (sx.floor() as i32, sy.floor() as i32);
            let (fx, fy) = (sx - ix as f32, sy - iy as f32);
            let mut acc = [0f32; 4];
            for k in 0..4 {
                let (xx, yy) = (ix + (k & 1), iy + (k >> 1));
                if xx < 0 || yy < 0 || xx >= w as i32 || yy >= h as i32 {
                    continue;
                }
                let wgt = (if k & 1 != 0 { fx } else { 1.0 - fx }) * (if k >> 1 != 0 { fy } else { 1.0 - fy });
                let p = ((yy as u32 * w + xx as u32) * 4) as usize;
                for c in 0..4 {
                    acc[c] += src[p + c] as f32 * wgt;
                }
            }
            let sa = acc[3] / 255.0;
            if sa <= 0.0 {
                continue;
            }
            let o = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                out[o + c] = (acc[c] + out[o + c] as f32 * (1.0 - sa)).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}
/// menus abertos ficam por cima do Dock, como no Mac (depois de subir o Dock, os menus do Shell sobem de novo)
fn menus_por_cima() {
    unsafe {
        let mut menus = Vec::new();
        let mut w = GetTopWindow(None).unwrap_or_default();
        while !w.0.is_null() {
            if GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 {
                break;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(w, Some(&mut pid));
            if pid == comum::windows::Win32::System::Threading::GetCurrentProcessId() && IsWindowVisible(w).as_bool() {
                let c = shell::class_name(w);
                if c == "MenuTahoePopup" || c == "MenuTestePopup" || c == "ShellMenuMac" || c == "WacOSDockPrevia" {
                    menus.push(w);
                }
            }
            w = GetWindow(w, GW_HWNDNEXT).unwrap_or_default();
        }
        for m in menus.iter().rev() {
            let _ = SetWindowPos(*m, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}
fn icon_name(a: &App) -> String {
    if a.finder {
        "Finder".into()
    } else {
        a.name.clone()
    }
}
fn icon_exe(a: &App) -> String {
    if a.finder {
        String::new()
    } else if a.exe.is_empty() {
        a.id.clone()
    } else {
        a.exe.clone()
    }
}
fn custom_icon_path(a: &App) -> String {
    apps::custom_icon(&icon_name(a), &icon_exe(a))
}
/// o ícone próprio do Launchpad no Dock (Launchpad.png na pasta dos ícones próprios)
fn launchpad_proprio(rt: &ID2D1RenderTarget) -> Option<ID2D1Bitmap> {
    fixo_proprio(rt, "Launchpad")
}
/// ícone próprio de um item fixo do Dock (Launchpad, Downloads: pedido no Discord), escolhido em Opções > Alterar
/// Ícone…; o PNG fica na pasta dos ícones próprios com o nome do item, como o dos apps
fn fixo_proprio(rt: &ID2D1RenderTarget, nome: &str) -> Option<ID2D1Bitmap> {
    reset_bmps(rt);
    let low = nome.to_lowercase();
    let bk = format!("proprio:{low}");
    if let Some(b) = d().bmps.get(&bk) {
        return b.clone();
    }
    let ck = format!("{low}:");
    if d().custom_icon.get(&ck) == Some(&false) {
        return None;
    }
    let f = apps::custom_icon(nome, "");
    let img = if f.is_empty() { None } else { apps::load_custom_icon(&f) };
    d().custom_icon.insert(ck, img.is_some());
    let mut img = img?;
    let st = ui::icon_style();
    if st != "padrao" {
        ui::style_icon(img.w, img.h, &mut img.px, &st);
    }
    let b = ui::bitmap(rt, img.w, img.h, &img.px);
    d().bmps.insert(bk, b.clone());
    b
}
/// uma tentativa por app e tamanho: o app que só tem ícone de 48 px não é relido a cada quadro, mas é limpo quando o
/// ícone é invalidado ou recarregado
static ICON_TENTOU: std::sync::Mutex<Vec<(String, i32)>> = std::sync::Mutex::new(Vec::new());

fn icon_bitmap(rt: &ID2D1RenderTarget, a: &mut App) -> Option<ID2D1Bitmap> {
    reset_bmps(rt);
    let pk = format!("proprio:{}", a.id);
    if let Some(b) = d().bmps.get(&pk) {
        return b.clone();
    }
    if d().custom_icon.get(&a.id) != Some(&false) {
        let f = custom_icon_path(a);
        let img = if f.is_empty() { None } else { apps::load_custom_icon(&f) };
        d().custom_icon.insert(a.id.clone(), img.is_some());
        if let Some(mut img) = img {
            let st = ui::icon_style();
            if st != "padrao" {
                ui::style_icon(img.w, img.h, &mut img.px, &st);
            }
            let b = ui::bitmap(rt, img.w, img.h, &img.px);
            d().bmps.insert(pk, b.clone());
            if b.is_some() {
                a.mac = true;
                return b;
            }
        }
    }
    // o App pode ser novo (fechou e abriu de novo): ensure_icon antes acerta o a.mac (issue #8). Também quando o ícone
    // guardado é menor que o Dock precisa: outra parte (notificações, Alt+Tab, Palco) pode ter lido o ícone em 64 px e o
    // Dock ampliava esse
    let precisa = (d().large * sc()).min(256.0).round() as i32;
    let pequeno = !a.icon.is_empty() && !a.mac && (a.iw.max(a.ih) as i32) < precisa && {
        let mut t = ICON_TENTOU.lock().unwrap_or_else(|e| e.into_inner());
        let novo = !t.iter().any(|(id, px)| id == &a.id && *px == precisa);
        if novo {
            t.push((a.id.clone(), precisa));
        }
        novo
    };
    if a.icon.is_empty() || pequeno {
        let antes = a.iw;
        apps::ensure_icon(a, precisa);
        if a.iw != antes {
            d().bmps.retain(|k, _| !k.ends_with(&format!(":{}", a.id))); // o bitmap do ícone pequeno sai do cache
        }
    }
    let jail_on = tahoe() && !a.mac && !a.finder && shell::setting("dock_icones_cinza", "1") == "1";
    let st = ui::icon_style();
    let key = format!("{}{}{}", ui::icon_style_key(), if jail_on { "|j:" } else { ":" }, a.id);
    if let Some(b) = d().bmps.get(&key) {
        return b.clone();
    }
    let mut base = a.icon.clone();
    if jail_on && !is_tile_shaped(a.iw, a.ih, &base) {
        base = jail(a.iw, a.ih, &base, st == "escuro");
    }
    if st != "padrao" {
        ui::style_icon(a.iw, a.ih, &mut base, &st);
    }
    if base.is_empty() {
        return None;
    }
    let b = ui::bitmap(rt, a.iw, a.ih, &base);
    if b.is_some() {
        d().bmps.insert(key, b.clone());
    }
    b
}
/// magnification weight for distance d (in units of the reach): smoothstep when physics=true, else classic cos²
fn mag_curve_with(d: f32, physics: bool) -> f32 {
    if physics {
        mag_falloff(d)
    } else {
        let k = (d.abs().min(1.0) * std::f32::consts::PI / 2.0).cos();
        k * k
    }
}
fn mag_curve(d: f32) -> f32 {
    mag_curve_with(d, physics_on())
}
/// Inverted smoothstep magnification falloff: 1 at cursor, 0 at d >= 1.
fn mag_falloff(d: f32) -> f32 {
    let d = d.abs().min(1.0);
    1.0 - 3.0 * d * d + 2.0 * d * d * d
}
/// Exact antiderivative of `mag_falloff` from 0 to u (clamped at +/-0.5).
fn mag_integral(u: f32) -> f32 {
    let d = u.abs().min(1.0);
    (d - d * d * d + 0.5 * d * d * d * d).copysign(u)
}
const HOP_MS_BASE: f64 = 620.0;
/// um pulo do ícone, na velocidade das animações (Ajustes > "Velocidade das animações")
fn hop_ms() -> f64 {
    HOP_MS_BASE / anim::rapidez() as f64
}
#[derive(Clone, Copy, Debug)]
enum BounceCurve {
    Classic,
    Liquid,
}

fn bounce_hop(ms: f64, period: f64, curve: BounceCurve) -> f32 {
    if !ms.is_finite() || ms <= 0.0 || period <= 0.0 {
        return 0.0;
    }
    if matches!(curve, BounceCurve::Liquid) {
        // "Animações líquidas": cada pulo é o impulso de uma mola do rust-glass (BOUNCY, amortecimento 0,68): sobe
        // rápido, desacelera e pousa no fim do pulo (o primeiro zero do seno amortecido cai no fim do período)
        let u = (ms / period).rem_euclid(1.0) as f32;
        let z = comum::liquido::Tuning::BOUNCY.damping;
        let wd = std::f32::consts::PI; // em unidades do período
        let w = wd / (1.0 - z * z).sqrt();
        let h = |u: f32| (-z * w * u).exp() * (wd * u).sin();
        let pico = (wd.atan2(z * w) / wd).clamp(0.0, 1.0); // onde o impulso é máximo
        return (h(u) / h(pico).max(1e-3)).max(0.0);
    }
    let u = (ms / period).rem_euclid(1.0) as f32;
    4.0 * u * (1.0 - u)
}
fn bounce_end_of_hop(origin_ms: f64, now_ms: f64, period_ms: f64) -> f64 {
    let hops = ((now_ms - origin_ms).max(0.0) / period_ms).floor() + 1.0;
    origin_ms + hops * period_ms
}
/// dock_curva_mac: queda da ampliação (cos com mac=true, cos² no modo clássico)
fn mag_falloff_curve(dd: f32, r: f32, mac: bool) -> f32 {
    if dd >= r || r <= 0.0 {
        return 0.0;
    }
    let k = (dd / r * std::f32::consts::FRAC_PI_2).cos();
    if mac { k } else { k * k }
}
/// dock_pulo_mac, com `e` ms desde o pedido de atenção: os ms desde o começo da leva de pulos em curso, ou None
/// parado. Dock do macOS 27 (bounce-duration 60, bounce-secondary-interval 60, bounce-secondary-duration 3, em
/// segundos): pula 60 s, espera 60 s, depois 3 s a cada 60 s até o app ir para a frente. As levas fecham em saltos
/// inteiros de 620 ms (97 e 5) para o ícone não parar no ar
fn pulo_mac_fase(e: f64) -> Option<f64> {
    const PRIMEIRA: f64 = 97.0 * 620.0;
    const CURTA: f64 = 5.0 * 620.0;
    const CICLO: f64 = 60000.0;
    if e < 0.0 {
        return None;
    }
    if e < PRIMEIRA {
        return Some(e);
    }
    if e < 2.0 * CICLO {
        return None;
    }
    let f = (e - 2.0 * CICLO) % CICLO;
    if f < CURTA { Some(f) } else { None }
}
fn attention_phase(elapsed: f64, pulo_mac: bool) -> Option<f64> {
    if pulo_mac {
        pulo_mac_fase(elapsed)
    } else {
        (0.0..(3.0 * hop_ms())).contains(&elapsed).then_some(elapsed)
    }
}
#[derive(Clone, Copy)]
struct BounceOptions {
    launch_anim: bool,
    pulo_mac: bool,
    curve: BounceCurve,
}

fn bounce_offset_with(
    a: &App,
    now: f64,
    tile: f32,
    options: BounceOptions,
    bounce_tail: &mut HashMap<String, (f64, f64, f32)>,
    nudge: &mut HashMap<String, f64>,
) -> f32 {
    let BounceOptions { launch_anim, pulo_mac, curve } = options;
    if a.launched_at > 0.0 && launch_anim {
        let dt = now - a.launched_at;
        if dt < (13.0 * hop_ms()) {
            let end = bounce_end_of_hop(a.launched_at, now, hop_ms()).min(a.launched_at + (13.0 * hop_ms()));
            bounce_tail.insert(a.id.clone(), (a.launched_at, end, 0.5));
            return -bounce_hop(dt, hop_ms(), curve) * tile * 0.5;
        }
    }
    if a.attention_at > 0.0 {
        let elapsed = now - a.attention_at;
        if let Some(phase) = attention_phase(elapsed, pulo_mac) {
            let origin = now - phase;
            let end = bounce_end_of_hop(origin, now, hop_ms());
            let end = if pulo_mac { end } else { end.min(a.attention_at + (3.0 * hop_ms())) };
            bounce_tail.insert(a.id.clone(), (origin, end, 0.65));
            return -bounce_hop(phase, hop_ms(), curve) * tile * 0.65;
        }
    }
    if let Some(&(orig, end, amp)) = bounce_tail.get(&a.id) {
        if now < end {
            return -bounce_hop(now - orig, hop_ms(), curve) * tile * amp;
        }
        bounce_tail.remove(&a.id);
    }
    if let Some(&n) = nudge.get(&a.id) {
        let dt = now - n;
        if dt < hop_ms() {
            return -bounce_hop(dt, hop_ms(), curve) * tile * 0.45;
        }
        nudge.remove(&a.id);
    }
    0.0
}
fn bounce_offset(a: &App) -> f32 {
    let now = anim::now();
    let tile = d().tile;
    let launch_anim = shell::setting("animar_abertura", "1") == "1";
    let st = d();
    let curve = if comum::liquido::em_tudo() && !anim::reduce_motion() {
        BounceCurve::Liquid
    } else {
        BounceCurve::Classic
    };
    let options = BounceOptions { launch_anim, pulo_mac: st.pulo_mac, curve };
    bounce_offset_with(a, now, tile, options, &mut st.bounce_tail, &mut st.nudge)
}
fn bounce_animating_at(
    apps: &[App],
    now: f64,
    launch_anim: bool,
    pulo_mac: bool,
    bounce_tail: &HashMap<String, (f64, f64, f32)>,
    nudge: &HashMap<String, f64>,
) -> bool {
    for a in apps {
        if (launch_anim && a.launched_at > 0.0 && now - a.launched_at < (13.0 * hop_ms()))
            || (a.attention_at > 0.0 && attention_phase(now - a.attention_at, pulo_mac).is_some())
        {
            return true;
        }
    }
    if nudge.values().any(|&t| now - t < hop_ms()) {
        return true;
    }
    bounce_tail.values().any(|&(_, end, _)| now < end)
}
/// ocultação inteligente: a janela do app em foco (ou um diálogo dela) cobre a área do Dock à mostra? (issue #38, #64)
fn window_over_dock() -> bool {
    let bg = d().bg;
    let dk = to_screen_rect(rf(bg.left, win_h() - (d().tile + pad_top() + pad_bottom() + margin()), bg.right, win_h()));
    if dk.right <= dk.left {
        return false;
    }
    unsafe {
        // só conta o monitor do Dock: um clique no outro monitor deixava a janela de lá por cima de todas e, como ela
        // não cobre o Dock, o Dock oculto aparecia por cima da janela maximizada deste monitor
        let hm = MonitorFromRect(&dk, MONITOR_DEFAULTTONEAREST);
        let fg = GetForegroundWindow();
        let mut fg_root = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOTOWNER) };
        let mesa_na_frente = !fg_root.0.is_null() && mesa::is_desk_class(&shell::class_name(fg_root)) && MonitorFromWindow(fg_root, MONITOR_DEFAULTTONEAREST) == hm;
        let mut top = HWND::default();
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            let mut cl = 0u32;
            let ok = IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && !apps::is_shell_window(h) && !shell::nossa(h) && apps::is_app_window(h) && MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) == hm;
            if ok {
                let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cl as *mut _ as *mut c_void, 4);
                if cl == 0 && GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 {
                    top = h;
                    break;
                }
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
        if !top.0.is_null() && mesa_na_frente {
            let recente = apps::of_window(top).is_some_and(|a| a.aberto_em != 0 && GetTickCount().wrapping_sub(a.aberto_em) <= 15000);
            if !recente {
                top = HWND::default();
            }
        }
        if !top.0.is_null() {
            fg_root = GetAncestor(top, GA_ROOTOWNER);
        } else if mesa_na_frente {
            return false;
        }
        if fg_root.0.is_null() || apps::is_shell_window(fg_root) || shell::nossa(fg_root) {
            return false;
        }
        struct C {
            dk: RECT,
            hit: bool,
            raiz: HWND,
        }
        unsafe extern "system" fn cb(h: HWND, p: LPARAM) -> BOOL {
            let c = &mut *(p.0 as *mut C);
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || apps::is_shell_window(h) || shell::nossa(h) || GetAncestor(h, GA_ROOTOWNER) != c.raiz {
                return TRUE;
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            let app = apps::is_app_window(h);
            if !app && (GetWindow(h, GW_OWNER).unwrap_or_default().0.is_null() || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0) != 0) {
                return TRUE;
            }
            if !app {
                let mut cl = 0u32;
                let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cl as *mut _ as *mut c_void, 4);
                if cl != 0 {
                    return TRUE;
                }
            }
            let mut r = RECT::default();
            if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut c_void, std::mem::size_of::<RECT>() as u32).is_err() {
                let _ = GetWindowRect(h, &mut r);
            }
            let mut x = RECT::default();
            if IntersectRect(&mut x, &r, &c.dk).as_bool() {
                c.hit = true;
                return FALSE;
            }
            TRUE
        }
        let mut c = C { dk, hit: false, raiz: fg_root };
        let _ = EnumWindows(Some(cb), LPARAM(&mut c as *mut _ as isize));
        c.hit
    }
}
/// há outro monitor encostado na borda do Dock, na altura do ponteiro?
fn monitor_depois_da_borda(c: POINT, mon: &RECT) -> bool {
    let fora = match pos() {
        1 => POINT { x: mon.left - 1, y: c.y },
        2 => POINT { x: mon.right, y: c.y },
        _ => POINT { x: c.x, y: mon.bottom },
    };
    unsafe { !MonitorFromPoint(fora, MONITOR_DEFAULTTONULL).is_invalid() }
}
/// esconder agora? sempre (ocultação comum) ou só com janela por cima (inteligente); o mouse na borda mostra
fn want_hidden() -> bool {
    let mut c = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut c);
    }
    let mon = monitor();
    let k = sc();
    let along = if vert() { c.y >= mon.top && c.y < mon.bottom } else { c.x >= mon.left && c.x < mon.right };
    let dist = match pos() {
        1 => c.x - mon.left,
        2 => mon.right - 1 - c.x,
        _ => mon.bottom - 1 - c.y,
    };
    let bg = d().bg;
    // com outro monitor logo depois da borda o ponteiro não para nela, passa direto: ali a área que chama o Dock vai até
    // a barrinha (10 pt); o monitor só é procurado com o ponteiro já nessa faixa
    let na_faixa = along && (0..(10.0 * k).round() as i32).contains(&dist);
    let chama = dist <= 1 || (na_faixa && monitor_depois_da_borda(c, &mon));
    let near_edge = along && dist >= 0 && (chama || (d().reveal > 0.5 && dist < ((bg.bottom - bg.top + 30.0) * k) as i32));
    let now = unsafe { GetTickCount() };
    if d().smart && now.wrapping_sub(d().cover_at) >= 100 {
        d().cover_at = now;
        d().covered = window_over_dock();
    }
    // a prévia das janelas aberta com o ponteiro em cima: o Dock fica (no vídeo de 21/12 ele se escondia com a janela
    // que o cobria e a prévia ficava sozinha no meio da tela)
    (!d().smart || d().covered) && !near_edge && d().press < 0 && d().ext_x < 0.0 && !crate::previa::sob_ponteiro()
}
fn bounce_animating(nw: f64) -> bool {
    let launch_anim = shell::setting("animar_abertura", "1") == "1";
    bounce_animating_at(apps::list(), nw, launch_anim, d().pulo_mac, &d().bounce_tail, &d().nudge)
}
fn non_bounce_animating(nw: f64) -> bool {
    if d().ghosts.iter().any(|g| nw - g.t0 < slot_ms() + 20.0) || d().app_in.values().any(|t| nw - t < slot_ms() + 20.0) {
        return true;
    }
    if crate::neve::dock_caindo() {
        return true;
    }
    if d().poof.t0 > 0.0 && nw - d().poof.t0 < poof_ms() {
        return true;
    }
    if d().magnify && ((anim::springs_on() && !d().mag_spring.is_settled()) || (d().mouse_x >= 0.0 && d().mag_amt < 0.999) || (d().mouse_x < 0.0 && d().mag_amt > 0.001)) {
        return true;
    }
    if d().items.iter().any(|it| it.kind == Kind::MinWin && (it.leaving || slot_factor(it) < 0.999 || genio::busy(it.win))) {
        return true;
    }
    if d().ext_x >= 0.0 || nw < d().ext_ate {
        return true; // app do Launchpad por cima: o espaço abre e fecha deslizando
    }
    d().dragging || (d().autohide && ((anim::springs_on() && !d().reveal_spring.is_settled()) || (d().hidden && d().reveal > 0.0) || (!d().hidden && d().reveal < 1.0)))
}
fn animating() -> bool {
    let nw = anim::now();
    bounce_animating(nw) || non_bounce_animating(nw) || d().liq_mov || d().liq_layout_mov
}
/// o vidro do Dock pelo shader do rust-glass, com o toque do ButtonGroup (só na horizontal, com o vidro real e sem
/// os ícones de vidro). false = o vidro de sempre
/// a margem (px) em volta do Dock para a sombra do material REGULAR do rust-glass (2 × 16 + 6 + 3 pt); 0 = o vidro
/// de sempre (sem as animações líquidas, sem o vidro real ou com o shader recusado)
/// quantas vezes a janela do vidro do Dock mudou de lugar ou tamanho (o resumo de 10 s do vidro real)
pub static VIDRO_TROCAS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// issue #1093: a janela do vidro da Composição é maior que o Dock (dock_liq_margem: 41 DIP de cada lado, para a
/// sombra) e essa margem invisível engolia os cliques das janelas de baixo. Os cliques do Dock são da janela dos ícones
/// (a região dela cobre a barra); a do vidro não trata nenhum, então deixa todos passarem. Para outro processo só os dois
/// estilos juntos funcionam (WS_EX_TRANSPARENT sozinho ou HTTRANSPARENT não). Medido 23/12: a Composição continua
/// desenhando numa janela WS_EX_NOREDIRECTIONBITMAP com WS_EX_LAYERED sem SetLayeredWindowAttributes, e WindowFromPoint
/// passa a dar a de baixo. Só nas janelas da Composição: o acrílico antigo (GDI) com WS_EX_LAYERED sumiria
const VIDRO_SEM_CLIQUE: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0);
/// The glass window along the Dock's edge: the whole strip, whatever the size of the bar. It used to follow the bar on
/// every frame of the magnification. The window moves at once and the glass drawn in it arrives with the compositor's
/// next commit, so the glass jumped sideways and back under the icons. Now only the drawing changes
fn janela_do_vidro(barra: RECT, faixa: RECT, m: i32, em_pe: bool) -> RECT {
    let r = RECT { left: barra.left - m, top: barra.top - m, right: barra.right + m, bottom: barra.bottom + m };
    if em_pe {
        RECT { top: r.top.min(faixa.top), bottom: r.bottom.max(faixa.bottom), ..r }
    } else {
        RECT { left: r.left.min(faixa.left), right: r.right.max(faixa.right), ..r }
    }
}
/// where the bar starts along the edge, in px of the glass window: at rest on a whole pixel (a sharp border), and
/// between pixels while it grows, like the icons
fn inicio_da_barra(exato: f32, inteiro: i32, janela: i32, ampliando: bool) -> f32 {
    (if ampliando { exato } else { inteiro as f32 }) - janela as f32
}
fn dock_liq_margem(k: f32) -> i32 {
    if d().fosco_todos || !comum::liquido::ligado() || !backdrop::real() || comum::liquido_gpu::falhou() {
        return 0;
    }
    (41.0 * k).round() as i32
}
/// a parte do ícone apertado que o vidro acompanha: só a que fica dentro da barra. O ícone ampliado passa muito do alto
/// dela, e o vidro esticava até lá: a barra ficava alta de repente e era cortada na margem da janela
fn area_do_toque(bg: RectF, pad: f32, tile: f32, cx: f32, size: f32) -> RectF {
    rf(cx - size / 2.0, bg.top + pad, cx + size / 2.0, bg.top + pad + tile)
}
unsafe fn dock_liq(w: i32, h: i32, rad: f32, k: f32) -> bool {
    use comum::liquido::{Corner, Material, Vidro, V2};
    let st = d();
    let mpx = dock_liq_margem(k);
    st.liq_margem = mpx;
    if mpx == 0 {
        st.liq_mov = false;
        return false;
    }
    // (`w` x `h` is the glass window, already placed by the caller, and the bar starts at `liq_desl` inside it)
    let (dx, dy) = (st.liq_desl.0 / k, st.liq_desl.1 / k);
    // tudo em DIPs da janela do vidro: o retângulo local do Dock (deitado ou em pé) passado para a janela
    let bgw = rect_to_win(st.bg);
    let jan = |r: RectF| {
        let q = rect_to_win(r);
        rf(q.left - bgw.left + dx, q.top - bgw.top + dy, q.right - bgw.left + dx, q.bottom - bgw.top + dy)
    };
    let pjan = |p: Ponto| {
        let q = to_win(p.x, p.y);
        V2 { x: q.x - bgw.left + dx, y: q.y - bgw.top + dy }
    };
    let bg = st.bg;
    let dt = st.liq_rel.dt();
    let held = st.press >= 0 && !st.dragging && GetKeyState(VK_LBUTTON.0 as i32) < 0;
    if held {
        st.liq_idx = st.press;
    }
    // O vidro do Dock do macOS: liso, sem luz. Sem o toque do ButtonGroup (a barra que incha para o ícone, o clarão e o
    // brilho do aperto) e sem a luz que atravessa o corpo e acende a borda de baixo (o "brilho embaixo do Dock", que
    // não parece nada macOS, 18/12): o aro fica igual em volta toda e a sombra fica neutra (sem a cor de baixo)
    let mut bar = jan(bg);
    st.liq_mov = false;
    if comum::liquido::em_tudo() && st.liq_idx >= 0 && (st.liq_idx as usize) < st.items.len() {
        // "Onde usar: Em tudo": o vidro incha e estica para o ícone apertado (ButtonGroup do rust-glass), sem luz
        let it = st.items[st.liq_idx as usize];
        let topo = bg.top + pad_top() + st.tile - it.size.max(st.tile);
        let r = jan(rf(it.cx - it.size / 2.0, topo, it.cx + it.size / 2.0, topo + it.size));
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let p = pjan(screen_to_local(c));
        let o = pjan(screen_to_local(st.press_pt));
        let dentro = p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
        let r = jan(area_do_toque(bg, pad_top(), st.tile, it.cx, it.size));
        let e = comum::liquido::Entrada { rect: r, held, hovered: dentro, pressed: std::mem::take(&mut st.liq_desceu), pointer: Some(p), press_origin: o };
        let a = st.liq_toque.update(&e, 1.0, dt);
        st.liq_mov = a.movendo;
        if a.amount.abs() > 0.001 {
            bar = comum::liquido::uniao(bar, rf(a.rect.left, a.rect.top + 1.0, a.rect.right, a.rect.bottom - 1.0));
        }
        if !a.movendo && !held {
            st.liq_idx = -1;
            st.liq_rel.parar();
        }
    } else {
        let _ = (dt, held, pjan);
        st.liq_idx = -1;
        st.liq_rel.parar();
    }
    let mut m = Material::REGULAR;
    m.inner_glow = 0.0; // a luz que sai pelo lado de baixo
    m.light_spill = 0.0; // o fundo de fora puxado para dentro da borda
    m.rim_base = 1.0; // o aro sem o lado aceso: uniforme
    m.shadow_tint = 0.0; // a sombra sem a cor da luz que passou
    // Discord (build-73): "Opacidade do vidro" e "Cor do vidro" (Personalizar o Dock > Fundo) não mudavam nada com as
    // animações líquidas: este vidro sai do shader do rust-glass, que só usa a tinta do material, e a do Dock
    // (glass_tint, passada abaixo) ficava só para o desenho de sempre. Só quando a pessoa mexeu num dos dois
    if st.vidro_opac >= 0.0 || st.vidro_cor != 0 {
        let t = glass_tint();
        m.tint = Some(comum::liquido::cor4(t.r, t.g, t.b, t.a));
    }
    let v = Vidro::new(bar, Corner::Radius(rad), m).darkness(ui::dark() as u32 as f32);
    let pcs = [backdrop::Piece { r: rf(0.0, 0.0, w as f32, h as f32), radius: rad * k, camadas: vec![backdrop::Camada::Vidro(v, 0)], ..Default::default() }];
    // only the bar and its shadow need what is behind them, not the whole window
    let px = |v: f32| v * k;
    let usada = RECT { left: px(bar.left).floor() as i32 - mpx, top: px(bar.top).floor() as i32 - mpx, right: px(bar.right).ceil() as i32 + mpx, bottom: px(bar.bottom).ceil() as i32 + mpx };
    backdrop::set_usada(st.back, Some(usada));
    backdrop::set_pieces(st.back, w as f32, h as f32, &pcs, glass_tint(), 0.0);
    true
}
fn label(it: &It) -> String {
    let l = apps::list();
    let app_label = || {
        usize::try_from(it.app)
            .ok()
            .and_then(|idx| l.get(idx))
            .map(|a| apps::nome_visivel(&icon_name(a), &icon_exe(a)))
            .unwrap_or_default()
    };
    match it.kind {
        Kind::App => app_label(),
        Kind::MinWin => {
            let t = shell::window_text(it.win);
            if t.is_empty() {
                app_label()
            } else {
                t
            }
        }
        Kind::Downloads => "Downloads".into(),
        Kind::Folder => folder_at(&it).map(|p| folder_name(&p)).unwrap_or_default(),
        Kind::Launchpad => {
            if leo() {
                tr("Aplicativos")
            } else {
                "Launchpad".into()
            }
        }
        Kind::Trash => tr("Lixeira"),
        Kind::Mesa => tr("Mostrar Mesa"),
        _ => String::new(),
    }
}
/// a tinta do vidro do Dock (Composição e foto)
fn glass_tint() -> Cor {
    let dark = ui::dark();
    let mut tint = if dark { col(0.13, 0.14, 0.15, 0.50) } else { col(0.98, 0.98, 0.99, 0.38) };
    // Tahoe: medido no guia (seções 52 e 60): 39 % de um cinza 0,28 (escuro) / 0,56 (claro) por cima do desfoque
    if tahoe() {
        tint = if dark { col(0.28, 0.28, 0.29, 0.39) } else { col(0.56, 0.56, 0.57, 0.39) };
    }
    match d().vidro_cor {
        1 => tint = col(0.97, 0.97, 0.98, tint.a),
        2 => tint = col(0.10, 0.10, 0.11, tint.a),
        3 => {
            let ac = ui::accent();
            tint = col(ac.r, ac.g, ac.b, tint.a);
        }
        _ => {}
    }
    if d().vidro_opac >= 0.0 {
        tint.a = d().vidro_opac;
    }
    tint
}
/// Issue #214 (também #381/#251/#216): no boot o compositor ainda não está pronto, o backdrop::attach falha uma vez e
/// o Dock ficava para sempre no acrílico antigo (preto nos outros monitores, sem Liquid Glass). Tenta de novo a cada
/// 2 s e, quando der, troca a janela do fundo por uma com o vidro.
unsafe fn tenta_vidro(st: &mut D) {
    if st.glass || st.icons.0.is_null() || ui::em_foto() {
        return;
    }
    let agora = GetTickCount();
    if st.vidro_tentado != 0 && agora.wrapping_sub(st.vidro_tentado) < 2000 {
        return;
    }
    st.vidro_tentado = agora.max(1);
    let hi = HINSTANCE(GetWindowLongPtrW(st.icons, GWLP_HINSTANCE) as *mut _);
    let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
    let Ok(nb) = CreateWindowExW(ex | VIDRO_SEM_CLIQUE, w!("ShellDockFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None) else { return };
    if !backdrop::attach(nb) {
        let _ = DestroyWindow(nb);
        return;
    }
    let velho = st.back;
    apps::ours().retain(|w| *w != velho);
    apps::ours().push(nb);
    st.back = nb;
    // a superfície do acrílico antigo (DIB + DC de memória) não serve mais
    st.sb.rt = None;
    if !st.sb.dib.0.is_null() {
        let _ = DeleteObject(st.sb.dib);
    }
    if !st.sb.mem.0.is_null() {
        let _ = DeleteDC(st.sb.mem);
    }
    st.sb = ui::Surface::default();
    st.sb.hwnd = nb;
    st.glass = true;
    st.last_bg = rf(0.0, 0.0, 0.0, 0.0);
    let corner: u32 = 1;
    let _ = DwmSetWindowAttribute(nb, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
    let no_border: u32 = 0xFFFF_FFFE;
    let _ = DwmSetWindowAttribute(nb, DWMWINDOWATTRIBUTE(34), &no_border as *const _ as *const c_void, 4);
    if !velho.0.is_null() {
        let _ = DestroyWindow(velho);
    }
    log!("dock: vidro da Composição recuperado (a 1ª tentativa falhou)");
}
fn paint_back() {
    let st = d();
    unsafe { tenta_vidro(st) };
    let k = sc();
    let bgs = to_screen_rect(st.bg);
    let (mut x, mut y, mut w, mut h) = (bgs.left, bgs.top, bgs.right - bgs.left, bgs.bottom - bgs.top);
    unsafe {
        if st.reveal <= 0.01 || leo() || s1() {
            if IsWindowVisible(st.back).as_bool() {
                log!("dock: vidro escondido (revelação {:.2}{})", st.reveal, if leo() { ", Leopard" } else if s1() { ", System 1" } else { "" });
            }
            let _ = ShowWindow(st.back, SW_HIDE);
            st.last_bg = rf(0.0, 0.0, 0.0, 0.0);
            // escondido pela ocultação: o vidro real segue capturando o que fica atrás de onde ele surge
            crate::backdrop::rg::manter_area(st.back.0 as isize, if st.autohide && st.glass && !st.fosco_todos && !leo() && !s1() { st.area_vidro } else { None });
            return;
        }
        if st.reveal >= 0.99 {
            st.area_vidro = Some(bgs);
        }
        let was_visible = IsWindowVisible(st.back).as_bool();
        let same = st.bg.left == st.last_bg.left && st.bg.top == st.last_bg.top && st.bg.right == st.last_bg.right && st.bg.bottom == st.last_bg.bottom;
        // o vidro real ligou ou desligou com o Dock parado: a margem da sombra mudou e a janela só crescia no clique seguinte
        let margem_igual = !st.glass || st.liq_margem == dock_liq_margem(k);
        if same && was_visible && margem_igual && !st.liq_mov && st.liq_idx < 0 {
            return;
        }
        // Ao reaparecer (ex.: ocultar automático sobre app maximizado/tela cheia), garante que o Dock volte ao topo
        // (o Windows pode rebaixar janelas TOPMOST atrás de apps DirectComposition/Mica em primeiro plano).
        if !was_visible {
            let _ = SetWindowPos(st.icons, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            menus_por_cima();
        }
        // Só posiciona o vidro atrás de thumb_wnd quando thumb_wnd está realmente visível; quando escondida,
        // thumb_wnd fica no fundo da ordem Z e puxava o vidro do Dock para trás das janelas dos outros apps.
        let after = if !st.thumb_wnd.0.is_null() && IsWindowVisible(st.thumb_wnd).as_bool() {
            let _ = SetWindowPos(st.thumb_wnd, st.icons, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            st.thumb_wnd
        } else {
            st.icons
        };
        st.last_bg = st.bg;
        let rad = dock_radius();
        if st.glass {
            backdrop::dock_frost(st.back, st.fosco_todos);
            let m = dock_liq_margem(k);
            let faixa = strip();
            let alvo = if m == 0 { bgs } else { janela_do_vidro(bgs, faixa, m, vert()) };
            let (jw, jh) = (alvo.right - alvo.left, alvo.bottom - alvo.top);
            let bgw = rect_to_win(st.bg);
            let ampliando = st.mag_amt > 0.0;
            st.liq_desl = if vert() {
                ((x - alvo.left) as f32, inicio_da_barra(faixa.top as f32 + bgw.top * k, y, alvo.top, ampliando))
            } else {
                (inicio_da_barra(faixa.left as f32 + bgw.left * k, x, alvo.left, ampliando), (y - alvo.top) as f32)
            };
            let mut agora = RECT::default();
            let _ = GetWindowRect(st.back, &mut agora);
            if !was_visible {
                log!("dock: vidro mostrado em {jw}x{jh} (barra {w}x{h}, margem {m})");
            } else if agora != alvo {
                VIDRO_TROCAS.fetch_add(1, Ordering::Relaxed);
            }
            let _ = SetWindowPos(st.back, after, alvo.left, alvo.top, jw, jh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            if dock_liq(jw, jh, rad, k) {
                return;
            }
            backdrop::set_usada(st.back, None);
            backdrop::set(st.back, w as f32, h as f32, rad * k, glass_tint());
            return;
        }
        // sem a Composição: acrílico com o canto de 8 do DWM, encolhido para caber dentro da curva
        let inn = if rad > 8.0 { ((rad - 8.0) * k * 0.293).ceil() as i32 + 1 } else { 0 };
        x += inn;
        y += inn;
        w -= 2 * inn;
        h -= 2 * inn;
        let _ = SetWindowPos(st.back, after, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let Some(rt) = ui::begin(&mut st.sb, w, h, k) else { return };
        let dark = ui::dark();
        let mut fill = if dark { col(0.11, 0.11, 0.12, 0.30) } else { col(1.0, 1.0, 1.0, 0.20) };
        match st.vidro_cor {
            1 => fill = col(1.0, 1.0, 1.0, fill.a),
            2 => fill = col(0.10, 0.10, 0.11, fill.a),
            3 => {
                let ac = ui::accent();
                fill = col(ac.r, ac.g, ac.b, fill.a);
            }
            _ => {}
        }
        if st.vidro_opac >= 0.0 {
            fill.a = st.vidro_opac;
        }
        if let Ok(br) = rt.CreateSolidColorBrush(&fill, None) {
            rt.FillRectangle(&rf(0.0, 0.0, w as f32 / k, h as f32 / k), &br);
        }
        ui::end(&mut st.sb, false, POINT::default());
    }
}
/// onde fica a miniatura de uma janela minimizada (pt, na janela dos ícones, em pé)
/// a borda de redimensionar invisível de uma janela do Windows 10/11 (esquerda, topo, direita, baixo, em px da
/// janela): faz parte da janela, mas é transparente, e a miniatura do DWM a mostra como um vão em volta
fn borda_invisivel(h: HWND) -> (i32, i32, i32, i32) {
    unsafe {
        let st = GetWindowLongW(h, GWL_STYLE) as u32;
        if st & WS_THICKFRAME.0 == 0 || st & WS_CAPTION.0 != WS_CAPTION.0 {
            return (0, 0, 0, 0);
        }
        let dpi = comum::windows::Win32::UI::HiDpi::GetDpiForWindow(h).max(96);
        let f = comum::windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + comum::windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) - 1;
        let f = f.max(0);
        (f, 0, f, f)
    }
}
fn min_thumb_rect(it: &It, baseline: f32) -> RectF {
    let bx = it.size * 0.92;
    let (mut ww, mut wh) = (16.0f32, 10.0f32);
    unsafe {
        let mut got = false;
        if let Some(&th) = d().thumbs.get(&(it.win.0 as isize)) {
            if let Ok(sz) = DwmQueryThumbnailSourceSize(th) {
                if sz.cx > 0 && sz.cy > 0 {
                    ww = sz.cx as f32;
                    wh = sz.cy as f32;
                    got = true;
                }
            }
        }
        if !got {
            let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if GetWindowPlacement(it.win, &mut wp).is_ok() {
                let r = wp.rcNormalPosition;
                if r.right > r.left {
                    ww = (r.right - r.left) as f32;
                    wh = (r.bottom - r.top) as f32;
                }
            }
        }
    }
    // sem a borda invisível da janela (transparente): por ela aparecia o que está atrás, como a borda do Dock
    let (ml, mt, mr, mb) = borda_invisivel(it.win);
    let (ww, wh) = ((ww - (ml + mr) as f32).max(8.0), (wh - (mt + mb) as f32).max(8.0));
    let k = (bx / ww).min(bx / wh);
    let (w, h) = (ww * k, wh * k);
    let c = to_win(it.cx, baseline - it.size / 2.0);
    rf(c.x - w / 2.0, c.y - h / 2.0, c.x + w / 2.0, c.y + h / 2.0)
}
/// miniaturas do DWM das minimizadas, na janela própria entre o fundo e a dos ícones
fn update_thumbs(baseline: f32) {
    let st = d();
    if st.thumb_wnd.0.is_null() {
        return;
    }
    let (k, strip) = (sc(), strip());
    let mut rects: Vec<(HWND, RECT)> = Vec::new();
    let show = !st.fullscreen && st.reveal > 0.5;
    unsafe {
        for it in st.items.clone().iter().filter(|it| it.kind == Kind::MinWin) {
            if !slot_settled(it) {
                if let Some(&th) = st.thumbs.get(&(it.win.0 as isize)) {
                    let tp = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE, fVisible: FALSE, ..Default::default() };
                    let _ = DwmUpdateThumbnailProperties(th, &tp);
                }
                continue;
            }
            if !st.thumbs.contains_key(&(it.win.0 as isize)) {
                if let Ok(th) = DwmRegisterThumbnail(st.thumb_wnd, it.win) {
                    st.thumbs.insert(it.win.0 as isize, th);
                }
            }
            let r = min_thumb_rect(it, baseline);
            let px = RECT { left: strip.left + (r.left * k).round() as i32, top: strip.top + (r.top * k).round() as i32, right: strip.left + (r.right * k).round() as i32, bottom: strip.top + (r.bottom * k).round() as i32 };
            rects.push((it.win, px));
        }
        if rects.is_empty() || !show {
            let _ = ShowWindow(st.thumb_wnd, SW_HIDE);
            return;
        }
        // PR #175: a janela fica sempre com a faixa inteira, como a dos ícones (cuja imagem nunca é recriada, então nada
        // pisca). Antes ela era redimensionada para a caixa das miniaturas a cada quadro da ampliação e as miniaturas do DWM
        // piscavam (o resize da janela hospedeira faz o DWM redesenhar em branco por um quadro). O clique continua passando
        // (WM_NCHITTEST = HTTRANSPARENT), por isso cobrir a faixa toda não atrapalha.
        let mut cur = RECT::default();
        let _ = GetWindowRect(st.thumb_wnd, &mut cur);
        if !IsWindowVisible(st.thumb_wnd).as_bool() || cur.left != strip.left || cur.top != strip.top || cur.right != strip.right || cur.bottom != strip.bottom {
            let _ = SetWindowPos(st.thumb_wnd, st.icons, strip.left, strip.top, strip.right - strip.left, strip.bottom - strip.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        // O HTTRANSPARENT só passa o clique para janelas da mesma thread: cobrindo a faixa inteira, a janela engolia os
        // cliques dos outros programas logo acima do Dock (teste ao vivo, 27/11/2026). A região da janela fica só nas
        // miniaturas (o tamanho da janela não muda, então nada pisca); fora delas o clique vai para quem está embaixo.
        {
            static ULTIMA: Global<Vec<RECT>> = Global::new(Vec::new());
            let agora: Vec<RECT> = rects.iter().map(|(_, px)| RECT { left: px.left - strip.left, top: px.top - strip.top, right: px.right - strip.left, bottom: px.bottom - strip.top }).collect();
            let ult = ULTIMA.get();
            let igual = ult.len() == agora.len() && ult.iter().zip(&agora).all(|(a, b)| a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom);
            if !igual {
                let rgn = CreateRectRgn(0, 0, 0, 0);
                for r in &agora {
                    let p = CreateRectRgn(r.left, r.top, r.right, r.bottom);
                    let _ = CombineRgn(rgn, rgn, p, RGN_OR);
                    let _ = DeleteObject(p);
                }
                let _ = SetWindowRgn(st.thumb_wnd, rgn, true); // a janela fica dona da região
                *ult = agora;
            }
        }
        for (w, px) in rects {
            let Some(&th) = st.thumbs.get(&(w.0 as isize)) else { continue };
            // a fonte sem a borda invisível (min_thumb_rect já mede sem ela)
            let (ml, mt, mr, mb) = borda_invisivel(w);
            let fonte = DwmQueryThumbnailSourceSize(th).map(|sz| RECT { left: ml, top: mt, right: sz.cx - mr, bottom: sz.cy - mb }).unwrap_or_default();
            let tem_fonte = fonte.right > fonte.left && fonte.bottom > fonte.top && (ml | mt | mr | mb) != 0;
            let tp = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY | if tem_fonte { DWM_TNP_RECTSOURCE } else { 0 },
                rcDestination: RECT { left: px.left - strip.left, top: px.top - strip.top, right: px.right - strip.left, bottom: px.bottom - strip.top },
                rcSource: fonte,
                fVisible: TRUE,
                opacity: 255,
                fSourceClientAreaOnly: FALSE,
                ..Default::default()
            };
            let _ = DwmUpdateThumbnailProperties(th, &tp);
        }
    }
}
// ---- badge vermelho (número de avisos): notificações do app depois da última vez que ele esteve na frente, ou "(3)"
fn now_ft() -> i64 {
    unsafe {
        let f = GetSystemTimeAsFileTime();
        (f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64
    }
}
struct ToastEntry {
    app_low: String,
    aumid_low: String,
    aumid_id: String,
    time: i64,
}
fn title_badge(title: &str) -> i32 {
    let b = title.as_bytes();
    if b.len() < 3 || b[0] != b'(' {
        return 0;
    }
    let Some(e) = b.iter().position(|&c| c == b')') else {
        return 0;
    };
    if e <= 1 || e >= 6 || !b[1..e].iter().all(|c| c.is_ascii_digit()) {
        return 0;
    }
    title[1..e].parse().unwrap_or(0)
}
fn cached_toasts() -> &'static [ToastEntry] {
    static CACHE: Global<(Vec<ToastEntry>, u64)> = Global::new((Vec::new(), 0));
    let c = CACHE.get();
    let rev = notificacoes::revision();
    if c.1 != rev {
        c.0 = notificacoes::recentes()
            .into_iter()
            .map(|n| {
                let app_low = n.app.to_lowercase();
                let aumid_low = n.aumid.to_lowercase();
                let aumid_id = format!("aumid:{aumid_low}");
                ToastEntry { app_low, aumid_low, aumid_id, time: n.time }
            })
            .collect();
        c.1 = rev;
    }
    &c.0
}
fn badge_count(a: &App) -> i32 {
    if a.finder {
        return 0;
    }
    let mut title = 0;
    for w in &a.wins {
        title = title.max(title_badge(&w.title));
    }
    let toasts_list = cached_toasts();
    if toasts_list.is_empty() {
        return title;
    }
    let since = d().shell_start.max(d().seen.get(&a.id).copied().unwrap_or(0));
    let name = a.name.to_lowercase();
    let raw_stem = a.exe.rsplit('\\').next().unwrap_or("");
    let stem = if raw_stem.len() > 4 { &raw_stem[..raw_stem.len() - 4] } else { raw_stem };
    let stem_low = if stem.len() >= 4 { stem.to_lowercase() } else { String::new() };
    let toasts = toasts_list
        .iter()
        .filter(|n| n.time > since)
        .filter(|n| {
            (!name.is_empty() && n.app_low == name)
                || a.id == n.aumid_id
                || (!stem_low.is_empty() && (n.app_low == stem_low || n.aumid_low.contains(&stem_low)))
        })
        .count() as i32;
    title.max(toasts)
}
// Issue #357: o ícone do Calendário mostra o dia de hoje, como no Mac (o PNG do pacote traz uma data fixa). Por cima
// do corpo do ícone (80% do desenho do pacote): o fundo branco, o dia da semana em vermelho e o número grande.
fn is_calendar_app(a: &App) -> bool {
    if d().custom_icon.get(&a.id).copied().unwrap_or(false) {
        return false; // ícone escolhido pela pessoa fica como está
    }
    a.exe.to_lowercase().ends_with(&comum::nomes::EXE_CALENDAR.to_lowercase())
}
unsafe fn draw_calendar_date(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, iw: RectF, vidro_gpu: bool) {
    thread_local! {
        static TF: (IDWriteTextFormat, IDWriteTextFormat) = (
            ui::format(58.0, DWRITE_FONT_WEIGHT_LIGHT, false, DWRITE_TEXT_ALIGNMENT_CENTER),
            ui::format(17.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, DWRITE_TEXT_ALIGNMENT_CENTER),
        );
    }
    use comum::windows::Win32::Globalization::GetDateFormatEx;
    use comum::windows::Win32::System::SystemInformation::GetLocalTime;
    let st = GetLocalTime();
    let mut buf = [0u16; 32];
    let fmt = wz("ddd");
    let n = GetDateFormatEx(PCWSTR::null(), Default::default(), Some(&st), pc(&fmt), Some(&mut buf), PCWSTR::null());
    let mut sem = String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize]).to_uppercase();
    if let Some(i) = sem.find('.') {
        sem.truncate(i); // "TER." -> "TER"
    }
    let dia = st.wDay.to_string();
    let w_ = iw.right - iw.left;
    let m = w_ * 0.10;
    let b = w_ - 2.0 * m;
    let body = rf(iw.left + m, iw.top + m, iw.right - m, iw.bottom - m);
    // pedido de 02/12/2026: com os ícones Escuros (ou Transparentes) do macOS 26/27 o calendário branco destoava no
    // Dock. Escuro: corpo grafite e número claro, como o Calendário escuro do Mac; Transparente/Tingido: vidro claro
    let estilo = ui::icon_style();
    let (corpo, semana, numero) = match estilo.as_str() {
        "escuro" => (col(0.11, 0.11, 0.12, 1.0), col(1.0, 0.27, 0.25, 1.0), col(0.96, 0.96, 0.97, 1.0)),
        // opaco: o ícone de vidro do pacote traz a data fixa gravada e ela aparecia por baixo (foto de 02/12/2026).
        // O cinza é o do corpo dos outros ícones de vidro: mais escuro no Tahoe, mais claro no Golden Gate
        "transparente" | "tingido" => {
            // o vidro dos vizinhos: quase preto no modo escuro, cinza médio no claro (fotos de 02/12/2026)
            let g = match (ui::dark(), crate::liquid::golden()) {
                (true, false) => 0.09,
                (true, true) => 0.11,
                (false, false) => 0.36,
                (false, true) => 0.40,
            };
            if vidro_gpu {
                // com a lente do shader atrás (o Dock não desenha o ícone do pacote): só um véu, como os vizinhos
                (col(1.0, 1.0, 1.0, if ui::dark() { 0.05 } else { 0.07 }), col(1.0, 1.0, 1.0, 0.75), col(1.0, 1.0, 1.0, 0.88))
            } else {
                (col(g, g, g + 0.02, 1.0), col(1.0, 1.0, 1.0, 0.80), col(1.0, 1.0, 1.0, 0.96))
            }
        }
        _ => (col(1.0, 1.0, 1.0, 1.0), col(0.96, 0.23, 0.21, 1.0), col(0.16, 0.16, 0.17, 1.0)),
    };
    br.SetColor(&corpo);
    let rrb = comum::rr(body, b * 0.225, b * 0.225);
    rt.FillRoundedRectangle(&rrb, br);
    if estilo == "transparente" || estilo == "tingido" {
        // a peça de vidro dos outros ícones Transparentes: brilho de cima para baixo e a borda clara (mais forte em cima)
        let (top, bot) = (pt(body.left, body.top), pt(body.left, body.bottom));
        if let Some(g) = gradient(rt, top, bot, &[(0.0, col(1.0, 1.0, 1.0, 0.16)), (0.45, col(1.0, 1.0, 1.0, 0.04)), (1.0, col(1.0, 1.0, 1.0, 0.0))]) {
            rt.FillRoundedRectangle(&rrb, &g);
        }
        let k = if ui::dark() { 0.45 } else { 1.0 }; // no escuro a borda dos vizinhos é bem discreta
        if let Some(g) = gradient(rt, top, bot, &[(0.0, col(1.0, 1.0, 1.0, 0.55 * k)), (0.5, col(1.0, 1.0, 1.0, 0.14 * k)), (1.0, col(1.0, 1.0, 1.0, 0.30 * k))]) {
            let rim = comum::rr(rf(body.left + 0.5, body.top + 0.5, body.right - 0.5, body.bottom - 0.5), b * 0.225 - 0.5, b * 0.225 - 0.5);
            rt.DrawRoundedRectangle(&rim, &g, (b * 0.012).max(1.0), None);
        }
    }
    let mut antes = Default::default();
    rt.GetTransform(&mut antes);
    let k = b / 100.0;
    let t = comum::windows::Foundation::Numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: body.left, M32: body.top };
    rt.SetTransform(&(t * antes));
    TF.with(|(tf_dia, tf_sem)| {
        br.SetColor(&semana);
        rt.DrawText(&w_str(&sem), tf_sem, &rf(0.0, 8.0, 100.0, 30.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        br.SetColor(&numero);
        rt.DrawText(&w_str(&dia), tf_dia, &rf(0.0, 22.0, 100.0, 96.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    });
    rt.SetTransform(&antes);
}
fn w_str(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
unsafe fn draw_badge(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, ib: RectF, n: i32) {
    const BASE_FONT: f32 = 24.0;
    struct BadgeCache {
        leo: bool,
        tf: IDWriteTextFormat,
        widths: HashMap<String, f32>,
    }
    thread_local! {
        static CACHE: std::cell::RefCell<Option<BadgeCache>> = const { std::cell::RefCell::new(None) };
    }
    let body = ib.right - ib.left;
    let (cx, cy) = ((ib.left + ib.right) / 2.0, (ib.top + ib.bottom) / 2.0);
    let dd = body * 0.44;
    let font_sz = (dd * 0.60).max(1.0);
    let sf = font_sz / BASE_FONT;
    let t = if n > 99 { "99+".to_string() } else { n.to_string() };
    let is_leo = leo();
    let (tf, tw_base) = CACHE.with(|cell| {
        let mut guard = cell.borrow_mut();
        if guard.as_ref().is_none_or(|c| c.leo != is_leo) {
            let tf = ui::format(BASE_FONT, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            *guard = Some(BadgeCache { leo: is_leo, tf, widths: HashMap::new() });
        }
        let cache = guard.as_mut().unwrap();
        let tw = if let Some(&w) = cache.widths.get(&t) {
            w
        } else {
            let w = ui::text_width(&cache.tf, &t);
            if cache.widths.len() < 128 {
                cache.widths.insert(t.clone(), w);
            }
            w
        };
        (cache.tf.clone(), tw)
    });
    let tw = tw_base * sf;
    let w = dd.max(tw + dd * 0.55);
    let (bx, by) = (cx + body / 2.0 + body * 0.13 - w / 2.0, cy - body / 2.0 - body * 0.10 + dd / 2.0);
    let r = rf(bx - w / 2.0, by - dd / 2.0, bx + w / 2.0, by + dd / 2.0);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
    rt.FillRoundedRectangle(&comum::rr(rf(r.left, r.top + dd * 0.04, r.right, r.bottom + dd * 0.06), dd / 2.0, dd / 2.0), br);
    br.SetColor(&col(1.0, 0.231, 0.188, 1.0));
    rt.FillRoundedRectangle(&comum::rr(r, dd / 2.0, dd / 2.0), br);
    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
    let tw_ = w_(&t);
    let mut prev = Matrix3x2::default();
    rt.GetTransform(&mut prev);
    let m = Matrix3x2 { M11: sf, M12: 0.0, M21: 0.0, M22: sf, M31: bx, M32: by - dd * 0.04 };
    rt.SetTransform(&(m * prev));
    let (hw, hh) = (w / (2.0 * sf), dd / (2.0 * sf));
    rt.DrawText(&tw_, &tf, &rf(-hw, -hh, hw, hh), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    rt.SetTransform(&prev);
}
fn w_(s: &str) -> Vec<u16> {
    comum::w(s)
}
unsafe extern "system" fn fg_event(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    each(|| fg_event_v(h, obj));
}
unsafe fn fg_event_v(h: HWND, obj: i32) {
    if obj != OBJID_WINDOW.0 || h.0.is_null() {
        return;
    }
    if let Some(a) = apps::of_window(h) {
        // dock_pulo_mac: o pedido de atenção vale até o app ir para a frente
        if d().pulo_mac && a.attention_at != 0.0 {
            a.attention_at = 0.0;
            paint();
        }
        let had = badge_count(a) > 0;
        d().seen.insert(a.id.clone(), now_ft());
        if had {
            paint();
        }
    }
}
/// a etiqueta com o nome (sempre em pé): embaixo acima do ícone com a setinha; dos lados, ao lado dele
struct LabelBox {
    r: RectF,
    tri: [Ponto; 3],
    inn: Ponto,
    t: String,
}
fn label_geom(lab: i32) -> Option<LabelBox> {
    let st = d();
    if !st.rotulos || lab < 0 || lab as usize >= st.items.len() || st.items[lab as usize].kind == Kind::Sep || st.reveal <= 0.9 {
        return None;
    }
    let it = st.items[lab as usize];
    let tf = st.tf_label.clone()?;
    let mut t = label(&it);
    if t.is_empty() {
        return None; // sem nome (ex.: índice de uma lista de apps antiga): sem balão vazio
    }
    let mut tw = ui::text_width(&tf, &t) + 22.0;
    let th = 26.0;
    let baseline = st.bg.top + pad_top() + st.tile;
    if !vert() {
        let top = baseline - it.size - 14.0 - th;
        let r = rf(it.cx - tw / 2.0, top, it.cx + tw / 2.0, top + th);
        let (cx, ab) = (it.cx, r.bottom - 0.5);
        return Some(LabelBox { r, tri: [pt(cx - 7.0, ab), pt(cx, ab + 7.0), pt(cx + 7.0, ab)], inn: pt(0.0, 1.0), t });
    }
    const MAXW: f32 = 250.0;
    if tw > MAXW {
        while t.chars().count() > 1 && ui::text_width(&tf, &(t.clone() + "…")) + 22.0 > MAXW {
            t.pop();
        }
        t.push('…');
        tw = ui::text_width(&tf, &t) + 22.0;
    }
    let tip = to_win(it.cx, baseline - it.size - 7.5);
    let s = if pos() == 1 { 1.0 } else { -1.0 };
    let ab = tip.x + s * 7.0;
    let r = if s > 0.0 { rf(ab - 0.5, tip.y - th / 2.0, ab - 0.5 + tw, tip.y + th / 2.0) } else { rf(ab + 0.5 - tw, tip.y - th / 2.0, ab + 0.5, tip.y + th / 2.0) };
    Some(LabelBox { r, tri: [pt(ab, tip.y - 7.0), tip, pt(ab, tip.y + 7.0)], inn: pt(-s, 0.0), t })
}
unsafe fn gradient(rt: &ID2D1RenderTarget, a: Ponto, b: Ponto, stops: &[(f32, Cor)]) -> Option<ID2D1LinearGradientBrush> {
    let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
    let sc_ = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
    rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: a, endPoint: b }, None, &sc_).ok()
}
unsafe fn path(pts: &[Ponto], filled: bool) -> Option<ID2D1PathGeometry> {
    let g = ui::d2d().CreatePathGeometry().ok()?;
    let sk = g.Open().ok()?;
    sk.BeginFigure(pts[0], if filled { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
    sk.AddLines(&pts[1..]);
    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
    sk.Close().ok()?;
    Some(g)
}
fn should_position_icons(first_layout: bool, region_moved: bool, geometry_changed: bool, visible: bool) -> bool {
    first_layout || (region_moved && geometry_changed) || !visible
}

#[test]
fn hidden_dock_icons_return_even_when_the_clip_region_has_not_moved() {
    assert!(should_position_icons(false, false, false, false));
    assert!(!should_position_icons(false, false, false, true));
    assert!(should_position_icons(true, true, false, true));
    assert!(should_position_icons(false, true, true, true));
}

pub fn paint() {
    each(paint_v); // PR #355: em todos os Docks
}
fn paint_v() {
    let st = d();
    if st.dragging {
        unsafe { arrasta_paint() };
    }
    if !st.icons.0.is_null() && st.desligado && st.foto.is_none() {
        // Dock desligado (issue #179): tudo escondido, sem reserva na área de trabalho
        unsafe {
            for w in [st.icons, st.back, st.thumb_wnd] {
                if !w.0.is_null() {
                    let _ = ShowWindow(w, SW_HIDE);
                }
            }
        }
        return;
    }
    if (st.icons.0.is_null() && st.foto.is_none()) || st.fullscreen {
        if !st.thumb_wnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(st.thumb_wnd, SW_HIDE);
            }
        }
        return;
    }
    layout();
    let k = sc();
    let strip = strip();
    let (w, h) = (strip.right - strip.left, strip.bottom - strip.top);
    let nw = anim::now();
    let other_anim = non_bounce_animating(nw);
    let bouncing = bounce_animating(nw);
    let active = st.mouse_x >= 0.0 || st.dragging || st.resizing || st.press >= 0 || st.drop_hit >= 0 || other_anim || bouncing;
    let lbox = label_geom(if st.dragging { -1 } else { st.hover });
    let bgw = rect_to_win(st.bg);
    let mut want = RECT { left: (bgw.left * k).floor() as i32 - 2, top: (bgw.top * k).floor() as i32 - 2, right: (bgw.right * k).ceil() as i32 + 2, bottom: (bgw.bottom * k).ceil() as i32 + 2 };
    if pos() == 0 && !leo() {
        // a neve em cima do Dock (barrancos de até 4 vezes a altura): justa no Dock, a janela cortava os barrancos e o
        // monte parecia voltar a ficar liso quando o ponteiro saía
        let alto = crate::neve::dock_altura(st.bg, dock_radius());
        if alto > 0.0 {
            want.top = want.top.min(((bgw.top - alto) * k).floor() as i32);
        }
    }
    unsafe {
        if !st.icons.0.is_null() {
            let u16_ = |v: i32| v.clamp(0, 0xFFFF) as usize;
            let pk = u16_(want.left) | u16_(want.top) << 16 | u16_(want.right) << 32 | u16_(want.bottom) << 48;
            let _ = SetPropW(st.icons, w!("WacOSDockVidro"), HANDLE(pk as *mut c_void));
        }
    }
    let poofing = st.poof.t0 > 0.0 && nw - st.poof.t0 < poof_ms();
    let only_bouncing = bouncing && st.mouse_x < 0.0 && !st.dragging && !st.resizing && st.press < 0 && st.drop_hit < 0 && !other_anim;
    if only_bouncing {
        let head = st.tile * 0.75 + 20.0;
        let a = rect_to_win(rf(st.bg.left - 12.0, st.bg.top - head, st.bg.right + 12.0, st.bg.bottom + 2.0));
        want = RECT { left: (a.left * k).floor() as i32, top: (a.top * k).floor() as i32, right: (a.right * k).ceil() as i32, bottom: (a.bottom * k).ceil() as i32 };
    } else if active && (!vert() || st.dragging || st.resizing || poofing) {
        want = RECT { left: 0, top: 0, right: w, bottom: h };
    } else if active {
        let head = (if st.magnify { st.large - st.tile } else { 0.0 }).max(st.tile * 0.7) + 8.0;
        let mut a = rect_to_win(rf(0.0, st.bg.top - head, axis_len(), win_h()));
        if let Some(l) = &lbox {
            a.left = a.left.min(l.r.left - 2.0);
            a.right = a.right.max(l.r.right + 2.0);
        }
        want = RECT { left: (a.left * k).floor() as i32, top: (a.top * k).floor() as i32, right: (a.right * k).ceil() as i32, bottom: (a.bottom * k).ceil() as i32 };
    }
    if let Some(p) = barra_rect() {
        // a barrinha também é desenhada (e recebe o mouse, que já mostra o Dock)
        let pw_ = rect_to_win(p);
        want.left = want.left.min((pw_.left * k).floor() as i32 - 1);
        want.top = want.top.min((pw_.top * k).floor() as i32 - 1);
        want.right = want.right.max((pw_.right * k).ceil() as i32 + 1);
        want.bottom = want.bottom.max((pw_.bottom * k).ceil() as i32 + 1);
    }
    want.left = want.left.max(0);
    want.right = want.right.min(w);
    want.top = want.top.max(0);
    want.bottom = want.bottom.min(h);
    if want.bottom <= want.top {
        want.bottom = want.top + 1;
    }
    if want.right <= want.left {
        want.right = want.left + 1;
    }
    // na foto: o vidro do fundo primeiro (no PC é a janela de baixo, desenhada pela Composição)
    if st.foto.is_some() && !leo() && !s1() && st.reveal > 0.01 {
        if let Some(f) = ui::foto() {
            let r = to_screen_rect(st.bg);
            unsafe {
                f.dc.SetTransform(&mat::ident());
                backdrop::foto_vidro(&f.dc, rf(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32), dock_radius() * k, glass_tint());
            }
        }
    }
    st.gi.foto_pos = (strip.left as f32, strip.top as f32);
    let Some(dc) = ui::gpu_begin(&mut st.gi, w, h, k) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    unsafe {
        paint_on(&rt, k, lbox);
    }
    ui::gpu_end(&mut st.gi);
    if st.foto.is_some() {
        return;
    }
    unsafe {
        let moved = want != st.win;
        let first = st.win.right <= st.win.left || st.win.bottom <= st.win.top;
        let mut cur = RECT::default();
        if moved {
            // a janela fica sempre com a faixa inteira; só a região (onde ela recebe o mouse) muda
            st.win = want;
            SetWindowRgn(st.icons, CreateRectRgn(want.left, want.top, want.right, want.bottom), false);
            let _ = GetWindowRect(st.icons, &mut cur);
        }
        if should_position_icons(first, moved, cur != strip, IsWindowVisible(st.icons).as_bool()) {
            ui::gpu_offset(&st.gi, 0.0, 0.0);
            let _ = SetWindowPos(st.icons, HWND_TOPMOST, strip.left, strip.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            menus_por_cima();
        }
    }
    paint_back();
    if !st.back.0.is_null() {
        if st.liq_margem != 0 {
            // o vidro de trás está maior (a sombra do rust-glass): as lentes andam junto
            let (x, y) = st.liq_desl;
            let l: Vec<(RectF, f32)> = st.lentes.iter().map(|(r, rr)| (rf(r.left + x, r.top + y, r.right + x, r.bottom + y), *rr)).collect();
            backdrop::set_lentes(st.back, &l);
        } else {
            backdrop::set_lentes(st.back, &st.lentes);
        }
    }
    update_thumbs(st.bg.top + pad_top() + st.tile);
}
/// a barrinha da borda com o Dock oculto (ocultar automático ou inteligente): 1/3 da tela, centrada, a 4 pt da borda,
/// cinza clara translúcida; some enquanto o Dock aparece. Em coordenadas do Dock (de lado, vira vertical sozinha)
fn barra_rect() -> Option<RectF> {
    let st = d();
    if !st.autohide || !st.barra_oculto || st.desligado || st.reveal > 0.98 {
        return None;
    }
    let (ax, h) = (axis_len(), win_h());
    let (bw, bh) = ((ax / 3.0).max(80.0), 5.0);
    Some(rf((ax - bw) / 2.0, h - 4.0 - bh, (ax + bw) / 2.0, h - 4.0))
}
#[allow(unused_assignments)]
unsafe fn paint_on(rt: &ID2D1RenderTarget, k: f32, lbox: Option<LabelBox>) {
    let st = d();
    let mut base = Matrix3x2::default();
    rt.GetTransform(&mut base);
    let dock_t = mat::mul(&dock_matrix(), &base);
    rt.SetTransform(&dock_t);
    if let Some(p) = barra_rect() {
        // a barrinha some conforme o Dock aparece
        let a = (1.0 - st.reveal).clamp(0.0, 1.0);
        if let Ok(b) = rt.CreateSolidColorBrush(&col(0.86, 0.86, 0.88, 0.55 * a), None) {
            rt.FillRoundedRectangle(&comum::rr(p, 2.5, 2.5), &b);
            b.SetColor(&col(0.0, 0.0, 0.0, 0.12 * a));
            rt.DrawRoundedRectangle(&comum::rr(p, 2.5, 2.5), &b, 0.5, None);
        }
    }
    let dark = ui::dark();
    let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.004), None) else { return };
    let rad = dock_radius();
    let bg = st.bg;
    let tile = st.tile;
    // quase transparente: só para o fundo do Dock receber o clique
    rt.FillRoundedRectangle(&comum::rr(bg, rad, rad), &br);
    let px = 1.0 / k;
    let s1 = s1();
    if s1 {
        // System 1: a faixa branca com a borda preta de 1 pixel e a sombra seca à direita e embaixo
        br.SetColor(&col(0.0, 0.0, 0.0, 1.0));
        rt.FillRectangle(&rf(bg.left + px, bg.top + px, bg.right + px, bg.bottom + px), &br);
        br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        rt.FillRectangle(&bg, &br);
        br.SetColor(&col(0.0, 0.0, 0.0, 1.0));
        rt.DrawRectangle(&rf(bg.left + px / 2.0, bg.top + px / 2.0, bg.right - px / 2.0, bg.bottom - px / 2.0), &br, px, None);
    }
    let leo = leo();
    let (mut leo_back, mut leo_front, mut leo_in) = (0.0, 0.0, 0.0);
    let mut shelf: Option<ID2D1PathGeometry> = None;
    if leo {
        // Leopard: a prateleira de vidro em perspectiva (tampo translúcido, frente clara, fios de luz)
        let basey = bg.top + pad_top() + tile;
        leo_back = basey - tile * 0.52;
        leo_front = bg.bottom - (tile * 0.04).max(2.0);
        leo_in = (leo_front - leo_back) * 0.95;
        shelf = path(&[pt(bg.left + leo_in, leo_back), pt(bg.right - leo_in, leo_back), pt(bg.right, leo_front), pt(bg.left, leo_front)], true);
        if let (Some(sh), Some(lb)) = (&shelf, gradient(rt, pt(0.0, leo_back), pt(0.0, leo_front), &[(0.0, col(1.0, 1.0, 1.0, 0.36)), (0.08, col(0.96, 0.96, 0.98, 0.24)), (0.45, col(0.92, 0.92, 0.95, 0.20)), (1.0, col(0.95, 0.95, 0.97, 0.30))])) {
            rt.FillGeometry(sh, &lb, None);
        }
        br.SetColor(&col(1.0, 1.0, 1.0, 0.92));
        rt.FillRectangle(&rf(bg.left, leo_front, bg.right, leo_front + px), &br);
        if let Some(lb) = gradient(rt, pt(0.0, leo_front + px), pt(0.0, bg.bottom), &[(0.0, col(0.86, 0.86, 0.88, 0.80)), (1.0, col(0.62, 0.62, 0.65, 0.80))]) {
            rt.FillRectangle(&rf(bg.left, leo_front + px, bg.right, bg.bottom), &lb);
        }
        br.SetColor(&col(1.0, 1.0, 1.0, 0.70));
        rt.DrawLine(pt(bg.left + leo_in, leo_back), pt(bg.right - leo_in, leo_back), &br, px, None);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.35));
        rt.DrawLine(pt(bg.left + leo_in, leo_back), pt(bg.left, leo_front), &br, px, None);
        rt.DrawLine(pt(bg.right - leo_in, leo_back), pt(bg.right, leo_front), &br, px, None);
    }
    // reflexo no tampo (Leopard): o desenho espelhado no pé, recortado pelo tampo e sumindo para a frente
    let reflect = |base_y: f32, draw: &dyn Fn()| {
        let Some(sh) = &shelf else { return };
        let Some(lb) = gradient(rt, pt(0.0, base_y), pt(0.0, base_y + tile * 0.42), &[(0.0, col(1.0, 1.0, 1.0, 0.30)), (1.0, col(1.0, 1.0, 1.0, 0.0))]) else { return };
        let lp = D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(sh.cast().unwrap())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(Some(lb.cast().unwrap())), layerOptions: D2D1_LAYER_OPTIONS_NONE };
        rt.PushLayer(&lp, None);
        drop(std::mem::ManuallyDrop::into_inner(lp.geometricMask)); // o D2D guarda a própria referência
        drop(std::mem::ManuallyDrop::into_inner(lp.opacityBrush));
        let mut old = Matrix3x2::default();
        rt.GetTransform(&mut old);
        rt.SetTransform(&mat::mul(&mat::scale(1.0, -1.0, 0.0, base_y), &old));
        draw();
        rt.SetTransform(&old);
        rt.PopLayer();
    };
    // as miniaturas das janelas minimizadas ficam numa janela do DWM atrás desta: a borda do Dock e a neve, desenhadas
    // aqui, passavam por cima delas e as deixavam com cara de transparentes. Elas ficam fora do que vem a seguir
    let buracos: Vec<RectF> = st.items.iter().filter(|it| it.kind == Kind::MinWin && slot_settled(it)).map(|it| min_thumb_rect(it, bg.top + pad_top() + tile)).collect();
    let mascara = if buracos.is_empty() {
        None
    } else {
        let fab = rt.GetFactory().ok();
        let mut gs: Vec<Option<ID2D1Geometry>> = Vec::new();
        if let Some(f) = &fab {
            if let Ok(g) = f.CreateRectangleGeometry(&rf(-1e5, -1e5, 1e5, 1e5)) {
                gs.push(g.cast().ok());
            }
            for b in &buracos {
                if let Ok(g) = f.CreateRectangleGeometry(b) {
                    gs.push(g.cast().ok());
                }
            }
        }
        fab.and_then(|f| f.CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE, &gs).ok())
    };
    if let Some(m) = &mascara {
        let lp = D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(m.cast().ok()), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
        rt.PushLayer(&lp, None);
        drop(std::mem::ManuallyDrop::into_inner(lp.geometricMask));
    }
    if !leo && !s1 && !(st.glass && backdrop::liquid()) {
        // bordas do vidro (como no Sequoia): 1 px escuro por fora, 1 px claro logo por dentro
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.40) } else { col(0.0, 0.0, 0.0, 0.10) });
        rt.DrawRoundedRectangle(&comum::rr(rf(bg.left + px / 2.0, bg.top + px / 2.0, bg.right - px / 2.0, bg.bottom - px / 2.0), rad - px / 2.0, rad - px / 2.0), &br, px, None);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(1.0, 1.0, 1.0, 0.55) });
        rt.DrawRoundedRectangle(&comum::rr(rf(bg.left + px * 1.5, bg.top + px * 1.5, bg.right - px * 1.5, bg.bottom - px * 1.5), rad - px * 1.5, rad - px * 1.5), &br, px, None);
    }
    if !leo && !s1 && pos() == 0 {
        // a neve na borda de cima (neve=1), antes dos ícones: o ícone ampliado passa por cima dela
        crate::neve::dock_desenha(rt, bg, rad, !dark, bg.bottom + 8.0, anim::ease_in_out(st.reveal));
    }
    if mascara.is_some() {
        rt.PopLayer();
    }
    let baseline = bg.top + pad_top() + tile;
    let l = apps::list();
    // ícones de vidro (Transparente) com o vidro pela GPU: cada ícone ganha uma lente do shader atrás, na
    // janela de fundo do Dock (o corpo do ícone é 80 % do quadro, cantos de 22,5 %, como a grade do macOS).
    // No modo Tingido o próprio ícone já pinta o corpo colorido (ui.rs: `lente = tema.gpu && !tinted`).
    let com_lentes = !leo && st.glass && !st.fosco_todos && st.foto.is_none() && backdrop::real() && backdrop::vidro_gpu() && ui::icon_style() == "transparente";
    let bgw = rect_to_win(bg);
    st.lentes.clear();
    for i in 0..st.items.len() {
        let it = st.items[i];
        // um app saiu da lista e o Dock pintou antes de refazer os ícones: o índice velho derrubava o Shell
        if matches!(it.kind, Kind::App | Kind::MinWin) && it.app as usize >= l.len() {
            continue;
        }
        if it.kind == Kind::Sep && leo {
            // Leopard: a "faixa de pedestres" do 10.5 em perspectiva
            let w = bg.right - bg.left;
            let t = if w > 0.0 { (it.cx - bg.left) / w } else { 0.5 };
            let bx = it.cx + (bg.left + leo_in + t * (w - 2.0 * leo_in) - it.cx) * 0.35;
            const N: i32 = 7;
            for dd in 0..N {
                let (a, b2) = ((dd as f32 + 0.15) / N as f32, (dd as f32 + 0.62) / N as f32);
                let (ya, yb) = (leo_back + (leo_front - leo_back) * a, leo_back + (leo_front - leo_back) * b2);
                let (xa, xb) = (bx + (it.cx - bx) * a, bx + (it.cx - bx) * b2);
                let (ha, hb) = (tile * (0.10 + 0.09 * a), tile * (0.10 + 0.09 * b2));
                if let Some(g2) = path(&[pt(xa - ha, ya), pt(xa + ha, ya), pt(xb + hb, yb), pt(xb - hb, yb)], true) {
                    br.SetColor(&col(0.86, 0.86, 0.88, 0.28 + 0.22 * a));
                    rt.FillGeometry(&g2, &br, None);
                }
            }
            continue;
        }
        if it.kind == Kind::Sep {
            br.SetColor(&if s1 { col(0.0, 0.0, 0.0, 1.0) } else if dark { col(1.0, 1.0, 1.0, 0.22) } else { col(0.0, 0.0, 0.0, 0.18) });
            let (h, cy) = (tile * 0.93, (bg.top + bg.bottom) / 2.0);
            // sem suavização: o centro de cada divisória cai numa fração de pixel diferente, e com a suavização uma
            // saía nítida e a outra borrada em dois pixels mais claros (pareciam linhas diferentes)
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            rt.DrawLine(pt(it.cx, cy - h / 2.0), pt(it.cx, cy + h / 2.0), &br, 1.0, None);
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            continue;
        }
        if st.dragging && i as i32 == st.press && it.kind == Kind::App {
            continue; // está na mão do usuário
        }
        if it.kind == Kind::MinWin {
            if !slot_settled(&it) {
                continue;
            }
            let tr_ = min_thumb_rect(&it, baseline);
            let Some(a) = usize::try_from(it.app).ok().and_then(|idx| l.get_mut(idx)) else { continue };
            let bs = it.size * 0.40;
            let br2 = rf(tr_.right - bs * 0.78, tr_.bottom - bs * 0.78, tr_.right + bs * 0.22, tr_.bottom + bs * 0.22);
            rt.SetTransform(&base);
            if a.finder {
                ui::draw_folder(rt, br2, 0xE8B7);
            } else if let Some(b) = icon_bitmap(rt, a) {
                let mac = a.mac || st.custom_icon.get(&a.id) == Some(&true);
                let art2 = (br2.right - br2.left) * if mac { art_pack() } else { art_win() };
                let (cx2, cy2) = ((br2.left + br2.right) / 2.0, (br2.top + br2.bottom) / 2.0);
                rt.DrawBitmap(&b, Some(&rf(cx2 - art2 / 2.0, cy2 - art2 / 2.0, cx2 + art2 / 2.0, cy2 + art2 / 2.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            rt.SetTransform(&dock_t);
            continue;
        }
        let s = it.size * app_factor(&it);
        if it.kind == Kind::Ghost {
            let Some(gh) = st.ghosts.get(it.ghost as usize) else { continue };
            if s < 1.0 {
                continue;
            }
            let art = s * if gh.mac { art_pack() } else { art_win() };
            let ir = rf(it.cx - art / 2.0, baseline - (s + art) / 2.0, it.cx + art / 2.0, baseline - (s - art) / 2.0);
            rt.SetTransform(&base);
            if let Some(Some(b)) = st.bmps.get(&gh.id) {
                rt.DrawBitmap(b, Some(&up(ir)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            rt.SetTransform(&dock_t);
            continue;
        }
        if it.kind == Kind::App && (it.app < 0 || (it.app as usize) >= l.len()) {
            continue;
        }
        let dy = if it.kind == Kind::App { bounce_offset(&l[it.app as usize]) } else { 0.0 };
        let mut b: Option<ID2D1Bitmap> = None;
        let mut mac = false;
        if it.kind == Kind::App {
            let a = &mut l[it.app as usize];
            b = icon_bitmap(rt, a);
            mac = a.mac || st.custom_icon.get(&a.id) == Some(&true);
        } else if it.kind == Kind::Downloads && stack_mode() {
            // Downloads como Pilha: os arquivos mais novos empilhados
            refresh_stack((st.large * k).min(256.0).round() as i32);
            let art = s * art_win();
            let sr = rf(it.cx - art / 2.0, baseline - (s + art) / 2.0, it.cx + art / 2.0, baseline - (s - art) / 2.0);
            reflect(sr.bottom, &|| {
                draw_stack(rt, sr);
            });
            rt.SetTransform(&base);
            let drew = draw_stack(rt, up(sr));
            rt.SetTransform(&dock_t);
            if drew {
                continue;
            }
            b = fixo_proprio(rt, "Downloads").or_else(|| pack_bitmap(rt, "folder downloads"));
            mac = b.is_some();
        } else if it.kind == Kind::Launchpad && !leo && {
            b = launchpad_proprio(rt);
            b.is_some()
        } {
            mac = true;
        } else if it.kind == Kind::Downloads && !leo && {
            // Downloads como Pasta com o ícone escolhido pelo usuário
            b = fixo_proprio(rt, "Downloads");
            b.is_some()
        } {
            mac = true;
        } else if it.kind == Kind::Folder && !leo && {
            // GitHub #6: a pasta fixada com o ícone escolhido pelo usuário
            b = folder_at(&it).and_then(|p| fixo_proprio(rt, &pasta_icone_nome(&p)));
            b.is_some()
        } {
            mac = true;
        } else {
            let n = match it.kind {
                Kind::Launchpad => "Launchpad",
                Kind::Downloads => "folder downloads",
                Kind::Folder if folder_at(&it).is_some() => folder_icon(&folder_at(&it).unwrap_or_default()),
                Kind::Mesa => "Desktop", // as janelas sobre a mesa do pacote; sem ele, a pasta Mesa
                _ if st.trash_full => "trashfull@2x",
                _ => "trashempty@2x",
            };
            b = pack_bitmap(rt, n);
            if b.is_none() && it.kind == Kind::Mesa {
                b = pack_bitmap(rt, "folder desktop");
            }
            mac = b.is_some();
        }
        // ícones do pacote já têm a margem do Mac; os do Windows (recortados) ficam com o mesmo corpo visual
        let art = s * if mac { art_pack() } else { art_win() };
        let ir = rf(it.cx - art / 2.0, baseline - (s + art) / 2.0 + dy, it.cx + art / 2.0, baseline - (s - art) / 2.0 + dy);
        if com_lentes && mac && b.is_some() && matches!(it.kind, Kind::App | Kind::Launchpad) && !(st.dragging && i as i32 == st.press) {
            let iw = up(ir);
            let (cx, cy, c) = ((iw.left + iw.right) / 2.0, (iw.top + iw.bottom) / 2.0, s * 0.80 / 2.0);
            let lr = rf((cx - c - bgw.left) * k, (cy - c - bgw.top) * k, (cx + c - bgw.left) * k, (cy + c - bgw.top) * k);
            st.lentes.push((lr, 2.0 * c * 0.225 * k));
        }
        if let Some(bb) = &b {
            reflect(baseline + dy, &|| rt.DrawBitmap(bb, Some(&ir), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None));
        }
        {
            let iw = up(ir);
            rt.SetTransform(&base);
            // Calendário de vidro com a lente do shader: o ícone do pacote traz uma data fixa gravada e por isso o
            // corpo era opaco; aqui o desenho todo é o do draw_calendar_date (corpo translúcido sobre a lente)
            let cal_vidro = com_lentes && b.is_some() && mac && it.kind == Kind::App && is_calendar_app(&l[it.app as usize]);
            if cal_vidro {
            } else if let Some(bb) = &b {
                if let Ok(dc) = rt.cast::<ID2D1DeviceContext>() {
                    dc.DrawBitmap(bb, Some(&iw), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
                } else {
                    rt.DrawBitmap(bb, Some(&iw), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                }
            } else if it.kind == Kind::App {
                if l[it.app as usize].finder {
                    ui::draw_folder(rt, iw, 0xE8B7);
                }
            } else if it.kind == Kind::Downloads {
                ui::draw_folder(rt, iw, 0xE896);
            } else if it.kind == Kind::Folder {
                ui::draw_folder(rt, iw, 0xE8B7);
            } else if it.kind == Kind::Mesa {
                ui::draw_folder(rt, iw, 0xE7F4); // o glifo da tela
            } else if it.kind == Kind::Trash {
                ui::draw_trash(rt, iw, st.trash_full);
            }
            if b.is_some() && mac && !leo && it.kind == Kind::App && is_calendar_app(&l[it.app as usize]) {
                draw_calendar_date(rt, &br, iw, cal_vidro); // issue #357
            }
            if it.kind == Kind::App {
                let n = badge_count(&l[it.app as usize]);
                if n > 0 {
                    let m = if mac { (iw.right - iw.left) * 0.10 } else { 0.0 };
                    draw_badge(rt, &br, rf(iw.left + m, iw.top + m, iw.right - m, iw.bottom - m), n);
                }
            }
            if (i as i32 == st.press && !st.dragging && GetKeyState(VK_LBUTTON.0 as i32) < 0) || i as i32 == st.drop_hit {
                br.SetColor(&col(0.0, 0.0, 0.0, if i as i32 == st.drop_hit { 0.25 } else { 0.35 }));
                if let Some(bb) = &b {
                    // como no Mac, só o desenho do ícone escurece: o quadrado arredondado por cima aparecia como uma sombra
                    // em volta dos ícones que não enchem a caixa (redondos, recortados)
                    let modo = rt.GetAntialiasMode();
                    rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                    rt.FillOpacityMask(bb, &br, D2D1_OPACITY_MASK_CONTENT_GRAPHICS, Some(&iw), None);
                    rt.SetAntialiasMode(modo);
                } else {
                    rt.FillRoundedRectangle(&comum::rr(iw, art * 0.22, art * 0.22), &br);
                }
            }
            rt.SetTransform(&dock_t);
        }
        // ponto de app aberto; o Finder, como no Mac, está sempre aberto
        // só os apps têm índice na lista: Lixeira, pastas e Downloads não (it.app = -1)
        let app_item = if it.kind == Kind::App { l.get(it.app as usize) } else { None };
        if app_item.is_some_and(|a| apps::deve_mostrar_ponto_dock(!a.wins.is_empty(), a.finder, a.na_bandeja)) && shell::setting("indicadores", "1") == "1" {
            if leo {
                // Leopard: a luz azul do app aberto, acesa no tampo junto da borda da frente
                let lc = pt(it.cx, bg.bottom - tile * 0.13);
                let (rx, ry) = ((tile * 0.14).max(3.0), (tile * 0.06).max(1.5));
                let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: col(1.0, 1.0, 1.0, 1.0) }, D2D1_GRADIENT_STOP { position: 0.32, color: col(0.72, 0.87, 1.0, 0.95) }, D2D1_GRADIENT_STOP { position: 1.0, color: col(0.40, 0.58, 0.92, 0.0) }];
                if let Ok(gs) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                    if let Ok(rb) = rt.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: lc, gradientOriginOffset: pt(0.0, 0.0), radiusX: rx, radiusY: ry }, None, &gs) {
                        rt.FillEllipse(&ell(lc, rx, ry), &rb);
                    }
                }
            } else {
                let th = tahoe();
                br.SetColor(&if s1 {
                    col(0.0, 0.0, 0.0, 1.0) // System 1: o ponto preto chapado
                } else if th {
                    if dark {
                        col(1.0, 1.0, 1.0, 0.85)
                    } else {
                        col(0.05, 0.07, 0.20, 0.85)
                    }
                } else if dark {
                    col(1.0, 1.0, 1.0, 0.70) // Sequoia: cinza claro no escuro, como no Mac
                } else {
                    col(0.0, 0.0, 0.0, 0.55)
                });
                // issue #444: "Grande" (dock_indicador_tamanho) para quem não enxerga o ponto do Mac
                let grande = if st.indicador_grande { 1.7 } else { 1.0 };
                // como no Mac: o ponto um pouco maior e um pouco mais alto, longe da borda de baixo do Dock (48 pt: ~4 pt de diâmetro)
                let dr = (tile * if th { 0.038 } else { 0.042 }).max(1.5) * grande;
                let dyy = bg.bottom - tile * if th { 0.12 } else { 0.10 };
                if st.indicador == 1 {
                    let hw = tile * 0.16;
                    rt.FillRoundedRectangle(&comum::rr(rf(it.cx - hw, dyy - dr * 0.8, it.cx + hw, dyy + dr * 0.8), dr * 0.8, dr * 0.8), &br);
                } else {
                    rt.FillEllipse(&ell(pt(it.cx, dyy), dr, dr), &br);
                }
            }
        }
    }
    if st.poof.t0 > 0.0 && anim::now() - st.poof.t0 < poof_ms() {
        // o "puf": bolinhas de fumaça que se abrem e somem
        let u = ((anim::now() - st.poof.t0) / poof_ms()) as f32;
        let e = 1.0 - (1.0 - u) * (1.0 - u);
        let (r_, alpha) = (tile * (0.30 + 0.55 * e), (1.0 - u) * (1.0 - u));
        for kk in 0..7 {
            let ang = kk as f32 * 6.2832 / 7.0 + 0.4;
            let r = tile * (0.10 + 0.42 * e);
            let (px2, py2) = (st.poof.x + ang.cos() * r, st.poof.y + ang.sin() * r * 0.8);
            let pr = r_ * (0.42 + 0.10 * ((kk * 37) % 5) as f32 / 4.0);
            br.SetColor(&if dark { col(0.86, 0.86, 0.88, 0.85 * alpha) } else { col(0.97, 0.97, 0.98, 0.95 * alpha) });
            rt.FillEllipse(&ell(pt(px2, py2), pr, pr), &br);
            br.SetColor(&col(0.0, 0.0, 0.0, 0.10 * alpha));
            rt.DrawEllipse(&ell(pt(px2, py2), pr, pr), &br, 0.8, None);
        }
        br.SetColor(&if dark { col(0.93, 0.93, 0.95, 0.9 * alpha) } else { col(1.0, 1.0, 1.0, alpha) });
        rt.FillEllipse(&ell(pt(st.poof.x, st.poof.y), r_ * 0.55, r_ * 0.5), &br);
    }
    // etiqueta com o nome, em pé
    rt.SetTransform(&base);
    let tfl = st.tf_label.clone();
    if let (Some(lb), Some(tfl)) = (lbox, &tfl) {
        let th = 26.0;
        let r = lb.r;
        let t = w_(&lb.t);
        if s1 {
            // System 1: a etiqueta numa caixinha branca de borda preta, com a sombra seca, sem cantos
            let q = rf(r.left, r.top + 2.0, r.right, r.bottom - 2.0);
            br.SetColor(&col(0.0, 0.0, 0.0, 1.0));
            rt.FillRectangle(&rf(q.left + 1.0, q.top + 1.0, q.right + 1.0, q.bottom + 1.0), &br);
            br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            rt.FillRectangle(&q, &br);
            br.SetColor(&col(0.0, 0.0, 0.0, 1.0));
            rt.DrawRectangle(&rf(q.left + 0.5, q.top + 0.5, q.right - 0.5, q.bottom - 0.5), &br, 1.0, None);
            rt.DrawText(&t, tfl, &r, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        } else if leo {
            let rr2 = th / 2.0 - 2.0;
            let q = rf(r.left, r.top + 2.0, r.right, r.bottom - 2.0);
            br.SetColor(&col(0.0, 0.0, 0.0, 0.62));
            rt.FillRoundedRectangle(&comum::rr(q, rr2, rr2), &br);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.20));
            rt.DrawRoundedRectangle(&comum::rr(q, rr2, rr2), &br, 0.8, None);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.97));
            rt.DrawText(&t, tfl, &r, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        } else {
            // PR #345: a caixa e a setinha numa forma só, para o contorno seguir por fora sem emenda na junção
            let tp = lb.tri;
            let bolha: Option<ID2D1PathGeometry> = (|| {
                let f = ui::d2d();
                let caixa = f.CreateRoundedRectangleGeometry(&comum::rr(r, 6.0, 6.0)).ok()?;
                let seta = path(&tp, true)?;
                let g = f.CreatePathGeometry().ok()?;
                let sk = g.Open().ok()?;
                caixa.CombineWithGeometry(&seta, D2D1_COMBINE_MODE_UNION, None, 0.25, &sk).ok()?;
                sk.Close().ok()?;
                Some(g)
            })();
            br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.92) } else { col(0.94, 0.94, 0.95, 0.95) });
            match &bolha {
                Some(g) => rt.FillGeometry(g, &br, None),
                None => rt.FillRoundedRectangle(&comum::rr(r, 6.0, 6.0), &br),
            }
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.10) });
            match &bolha {
                Some(g) => rt.DrawGeometry(g, &br, 0.8, None),
                None => rt.DrawRoundedRectangle(&comum::rr(r, 6.0, 6.0), &br, 0.8, None),
            }
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.92) } else { col(0.0, 0.0, 0.0, 0.85) });
            rt.DrawText(&t, tfl, &r, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
    // ícone sendo arrastado
    if st.drag_wnd.0.is_null() && st.dragging && st.press >= 0 && (st.press as usize) < st.items.len() && st.items[st.press as usize].kind == Kind::App {
        if let Some(a) = usize::try_from(st.items[st.press as usize].app).ok().and_then(|idx| l.get_mut(idx)) {
            let strip = strip();
            let mut c = POINT::default();
            let _ = GetCursorPos(&mut c);
            let (mx, my) = ((c.x - strip.left) as f32 / k, (c.y - strip.top) as f32 / k);
            let mac = a.mac || st.custom_icon.get(&a.id) == Some(&true);
            let art = tile * if mac { art_pack() } else { art_win() };
            let ir = rf(mx - art / 2.0, my - art / 2.0, mx + art / 2.0, my + art / 2.0);
            if a.finder {
                ui::draw_folder(rt, ir, 0xE8B7);
            } else if let Some(b) = icon_bitmap(rt, a) {
                rt.DrawBitmap(&b, Some(&ir), if st.drag_out { 0.5 } else { 1.0 }, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
            if st.drag_out && !a.finder {
                if let Some(tfl) = &tfl {
                    let t = tr("Remover");
                    let tw = ui::text_width(tfl, &t) + 22.0;
                    let r = rf(mx - tw / 2.0, ir.top - 34.0, mx + tw / 2.0, ir.top - 10.0);
                    br.SetColor(&col(0.17, 0.17, 0.18, 0.92));
                    rt.FillRoundedRectangle(&comum::rr(r, 6.0, 6.0), &br);
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.92));
                    rt.DrawText(&w_(&t), tfl, &r, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                }
            }
        }
    }
}
fn hit_sep(x: f32, y: f32) -> bool {
    let st = d();
    if y < st.bg.top || y > st.bg.bottom {
        return false;
    }
    st.items.iter().any(|it| it.kind == Kind::Sep && it.sep < 0 && (x - it.cx).abs() < sep_w() / 2.0)
}
fn hit_test(x: f32, y: f32) -> i32 {
    if itens_velhos() {
        layout(); // refaz os itens e as posições antes de dizer qual está sob o mouse
    }
    let st = d();
    if y < st.bg.top - if st.magnify { st.large - st.tile } else { 0.0 } || y > st.bg.bottom + margin() {
        return -1;
    }
    for (i, it) in st.items.iter().enumerate() {
        let half = if it.kind == Kind::Sep { sep_w() } else { it.size.max(st.tile) } / 2.0;
        if x >= it.cx - half && x < it.cx + half && it.kind != Kind::Sep && it.kind != Kind::Ghost {
            return i as i32;
        }
    }
    -1
}
// ---- menus de botão direito
/// issue #313: o Finder lê o pedido com CommandLineToArgvW; uma pasta com espaço no nome, sem aspas, virava vários
/// argumentos e ele abria outra pasta (Documentos). A barra no fim é dobrada para não escapar a aspa ("C:\\").
fn entre_aspas(p: &str) -> String {
    if p.ends_with('\\') {
        format!("\"{p}\\\"")
    } else {
        format!("\"{p}\"")
    }
}
fn open_finder(args: &str) {
    // duplo clique no ícone (ou na pasta, Lixeira, Downloads): o 2º clique chegava antes de a janela nova entrar na
    // lista do app e abria outro Finder. O mesmo pedido em menos de 1 s vale uma vez (o Finder também junta repetidos)
    static ULTIMO: Mutex<(String, u32)> = Mutex::new((String::new(), 0));
    let agora = unsafe { GetTickCount() };
    if let Ok(mut u) = ULTIMO.lock() {
        if u.1 != 0 && u.0 == args && agora.wrapping_sub(u.1) < 1000 {
            log!("dock: Finder já pedido há {} ms; clique repetido ignorado", agora.wrapping_sub(u.1));
            return;
        }
        *u = (args.to_string(), agora.max(1));
    }
    if let Some(a) = apps::list().iter().find(|a| a.finder) {
        shell::abrir(Some("open"), &a.launch, args, "", SW_SHOWNORMAL);
    }
}
fn mi(l: &str, id: i32) -> MItem {
    MItem::new(l, id)
}
fn show_menu(idx: usize, items: &[MItem]) -> i32 {
    ctxmenu::plain_next(); // o menu do Dock no Mac não tem ícones
    let k = sc();
    let mut p = to_screen(d().items[idx].cx, d().bg.top - 8.0);
    if !vert() {
        ctxmenu::above_next();
    } else {
        p.y -= ((items.len() as f32 * 22.0 * k + 12.0 * k) / 2.0).round() as i32;
    }
    unsafe {
        let _ = ShowWindow(d().owner, SW_SHOWNA); // escondida fora do menu: visível, recebia o foco ao minimizar a janela da frente (#199)
        let _ = SetForegroundWindow(d().owner);
    }
    let id = ctxmenu::show_items(d().owner, p, items);
    unsafe {
        let _ = ShowWindow(d().owner, SW_HIDE);
    }
    id
}
pub fn latest_downloads(n: usize) -> Vec<String> {
    let dir = menubar::known_folder(&FOLDERID_Downloads);
    let mut v: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    use std::os::windows::fs::MetadataExt;
                    !n.starts_with('.') && e.metadata().map(|m| m.file_attributes() & 0x6 == 0).unwrap_or(false)
                })
                .map(|e| (e.metadata().and_then(|m| m.created()).unwrap_or(std::time::UNIX_EPOCH), e.path().to_string_lossy().into_owned()))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(n).map(|x| x.1).collect()
}
/// o .exe e a identidade (AUMID) de um app do Dock, para achar as listas de atalhos dele
fn jump_ids(a: &App) -> (String, String) {
    let mut exe = [&a.exe, &a.launch].iter().find(|c| c.to_lowercase().ends_with(".exe") && !c.starts_with("aumid:")).map(|c| c.to_string()).unwrap_or_default();
    if exe.is_empty() && !a.wins.is_empty() {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(a.wins[0].hwnd, Some(&mut pid)) };
        exe = apps::exe_of_pid(pid);
    }
    let aumid = if let Some(x) = a.id.strip_prefix("aumid:") {
        x.to_string()
    } else if let Some(x) = a.launch.strip_prefix("shell:AppsFolder\\") {
        x.to_string()
    } else if !a.wins.is_empty() {
        atalhos::aumid_of(a.wins[0].hwnd)
    } else {
        String::new()
    };
    (exe, aumid)
}
/// adianta a leitura dos recentes e das tarefas (a primeira leva segundos): na primeira passada do mouse pelo Dock, de
/// todos os apps; depois, do ícone sob o mouse se ele ainda não foi lido
fn prepara_menus(hv: i32) {
    static TODOS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let lista = apps::list();
    let prepara = |i: usize| {
        let Some(it) = d().items.get(i) else { return };
        if it.kind != Kind::App {
            return;
        }
        let Some(a) = lista.get(it.app as usize) else { return };
        if !a.finder {
            let (exe, aumid) = jump_ids(a);
            atalhos::preparar(&aumid, &exe);
        }
    };
    if hv >= 0 {
        prepara(hv as usize);
    }
    if !TODOS.swap(true, std::sync::atomic::Ordering::Relaxed) {
        for i in 0..d().items.len() {
            prepara(i);
        }
    }
}
fn context_menu(i: usize) {
    let it = d().items[i];
    match it.kind {
        Kind::Downloads => {
            // o Alterar Ícone… da pasta mora no menu da pilha (pilhas::menu devolve o pedido)
            match pilhas::menu(to_screen(it.cx, d().bg.top - 4.0)) {
                1 => apps::choose_icon("Downloads", ""),
                2 => apps::restore_icon("Downloads", ""),
                _ => {}
            }
            d().stack_at = 0;
            d().stack_paths.clear();
            paint();
            return;
        }
        Kind::Launchpad => {
            if leo() {
                return;
            }
            let proprio = !apps::custom_icon("Launchpad", "").is_empty();
            let mut opts = mi(&tr("Opções"), 0);
            opts.sub.push(mi(&tr("Alterar Ícone…"), 2));
            if proprio {
                opts.sub.push(mi(&tr("Restaurar Ícone Original"), 3));
            }
            opts.sub.push(MItem::sep());
            opts.sub.push(mi(&tr("Remover do Dock"), 4));
            match show_menu(i, &[opts, MItem::sep(), mi(&tr("Abrir"), 1)]) {
                1 => launchpad::toggle(),
                2 => apps::choose_icon("Launchpad", ""),
                3 => apps::restore_icon("Launchpad", ""),
                4 => {
                    shell::set_setting("dock_launchpad", "0");
                    reload_settings();
                }
                _ => {}
            }
            return;
        }
        Kind::Folder => {
            // pasta do usuário: abrir, tirar do Dock (issue #108); Opções > Alterar Ícone… (GitHub #6, como o Downloads)
            let Some(p) = folder_at(&it) else { return };
            let nome_ic = pasta_icone_nome(&p);
            let mut menu = vec![mi(&tr("Abrir no Finder"), 1), MItem::sep()];
            if !leo() {
                let mut opts = mi(&tr("Opções"), 0);
                opts.sub.push(mi(&tr("Alterar Ícone…"), 3));
                if !apps::custom_icon(&nome_ic, "").is_empty() {
                    opts.sub.push(mi(&tr("Restaurar Ícone Original"), 4));
                }
                menu.push(opts);
                menu.push(MItem::sep());
            }
            menu.push(mi(&tr("Remover do Dock"), 2));
            match show_menu(i, &menu) {
                1 => open_finder(&entre_aspas(&p)),
                3 => apps::choose_icon(&nome_ic, ""),
                4 => apps::restore_icon(&nome_ic, ""),
                2 => {
                    folders().remove(it.folder as usize);
                    save_folders();
                    build_items();
                    paint();
                }
                _ => {}
            }
            return;
        }
        Kind::Mesa => {
            match show_menu(i, &[mi(&tr("Mostrar Mesa"), 1), MItem::sep(), mi(&tr("Remover do Dock"), 2)]) {
                1 => mesa::win_key('D' as u16),
                2 => {
                    shell::set_setting("dock_mostrar_mesa", "0");
                    reload_settings();
                }
                _ => {}
            }
            return;
        }
        Kind::Trash => {
            ctxmenu::sem_piscar_next();
            let id = show_menu(i, &[mi(&tr("Abrir"), 1), MItem::sep(), mi(&tr("Esvaziar Lixeira…"), 2).disabled(!d().trash_full)]);
            if id == 1 {
                open_finder("shell:RecycleBinFolder");
            }
            if id == 2 {
                // aberto aqui, dentro do fechamento do menu, o alerta aparecia, sumia e aparecia de novo
                crate::principal::esvaziar_lixeira_depois();
            }
            return;
        }
        _ => {}
    }
    if it.kind != Kind::App {
        return;
    }
    // índice velho (a lista de apps encolheu antes do build_items): nada a fazer em vez de pânico (GitHub #89)
    let Some(a) = apps::list().get(it.app as usize).cloned() else { return };
    let mut m: Vec<MItem> = a.wins.iter().take(15).enumerate().map(|(k, w)| mi(&w.title, 3000 + k as i32)).collect();
    if !m.is_empty() {
        m.push(MItem::sep());
    }
    // do próprio app, como no Mac: recentes, tarefas e o que está tocando
    let mut jl: Vec<atalhos::Item> = Vec::new();
    let (mut m_exe, mut m_aumid) = (String::new(), String::new());
    if !a.finder {
        let (exe, aumid) = jump_ids(&a);
        let rec = atalhos::recent(&aumid, &exe, 8);
        let tasks = atalhos::tasks(&exe);
        let media = atalhos::media_of(&exe, &aumid);
        m_exe = exe;
        m_aumid = aumid;
        if media.has {
            let mut now = media.title.clone();
            if !media.artist.is_empty() {
                now += &format!(" \u{2014} {}", media.artist);
            }
            if !now.is_empty() {
                m.push(mi(&now, 0).disabled(true));
            }
            m.push(mi(&tr(if media.playing { "Pausar" } else { "Reproduzir" }), 7000));
            if media.can_next {
                m.push(mi(&tr("Próxima"), 7001));
            }
            if media.can_prev {
                m.push(mi(&tr("Anterior"), 7002));
            }
            m.push(MItem::sep());
        }
        if !rec.is_empty() {
            m.push(mi(&tr("Recentes"), 0).disabled(true));
            for r in rec {
                m.push(mi(&r.title, 6000 + jl.len() as i32));
                jl.push(r);
            }
            m.push(MItem::sep());
        }
        if !tasks.is_empty() {
            for t in tasks {
                m.push(mi(&t.title, 6000 + jl.len() as i32));
                jl.push(t);
            }
            m.push(MItem::sep());
        }
    }
    if a.finder {
        m.push(mi(&tr("Nova Janela do Finder"), 20));
        m.push(mi(&tr("Buscar…"), 21));
        m.push(MItem::sep());
    }
    let mut opts = mi(&tr("Opções"), 0);
    if !a.finder {
        if a.pinned || (a.recent && a.wins.is_empty()) {
            opts.sub.push(mi(&tr("Remover do Dock"), 17));
        }
        if !a.pinned || !a.wins.is_empty() {
            opts.sub.push(mi(&tr("Manter no Dock"), 10).checked(a.pinned));
        }
    } else {
        opts.sub.push(mi(&tr("Manter no Dock"), 23).checked(d().mostra_finder));
    }
    opts.sub.push(mi(&tr("Abrir ao Iniciar Sessão"), 11).checked(apps::open_at_login(&a)));
    opts.sub.push(mi(&tr("Mostrar no Finder"), 12));
    opts.sub.push(MItem::sep());
    opts.sub.push(mi(&tr("Alterar Ícone…"), 18));
    if !custom_icon_path(&a).is_empty() {
        opts.sub.push(mi(&tr("Restaurar Ícone Original"), 19));
    }
    // o ícone do próprio app no lugar do ícone do tema (só aparece em quem ganhou um ícone do tema, ou já está ligado)
    let usa_icone_do_app = !a.finder && apps::uses_app_icon(&icon_name(&a), &icon_exe(&a));
    if !a.finder && (a.mac || usa_icone_do_app) {
        opts.sub.push(mi(&tr("Usar Ícone do App"), 24).checked(usa_icone_do_app));
    }
    if !a.finder {
        opts.sub.push(mi(&tr("Renomear…"), 22));
    }
    m.push(opts);
    m.push(MItem::sep());
    if !a.wins.is_empty() {
        m.push(mi(&tr("Mostrar Todas as Janelas"), 13));
        m.push(mi(&tr("Ocultar"), 14));
        if !a.finder {
            // com o Alt (o Option do Mac) segurado, o item vira o Forçar Encerrar
            let forcar = unsafe { comum::windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x12) } < 0;
            m.push(if forcar { mi(&tr("Forçar Encerrar"), 25) } else { mi(&tr("Encerrar"), 15) });
        }
    } else {
        m.push(mi(&tr("Abrir"), 16));
    }
    let id = show_menu(i, &m);
    let Some(ap) = apps::find_by_id(&a.id) else { return };
    match id {
        10 => {
            let (i2, p) = (ap.id.clone(), !ap.pinned);
            apps::set_pinned(&i2, p);
            update();
            return;
        }
        17 => {
            let i2 = ap.id.clone();
            if ap.pinned {
                apps::set_pinned(&i2, false);
            } else {
                apps::forget_recent(&i2);
            }
            update();
            return;
        }
        11 => apps::set_open_at_login(ap, !apps::open_at_login(ap)),
        12 => apps::show_in_finder(ap),
        18 => apps::choose_icon(&icon_name(ap), &icon_exe(ap)),
        22 => apps::renomear(&icon_name(ap), &icon_exe(ap)),
        23 => {
            shell::set_setting("dock_finder", if d().mostra_finder { "0" } else { "1" });
            reload_settings();
        }
        19 => apps::restore_icon(&icon_name(ap), &icon_exe(ap)),
        24 => apps::set_uses_app_icon(&icon_name(ap), &icon_exe(ap), !apps::uses_app_icon(&icon_name(ap), &icon_exe(ap))),
        13 => missioncontrol::toggle_app(&apps::expose_id_of(&ap.id, &ap.exe), &ap.name), // como no Mac: o Exposé do app
        14 => apps::hide(ap),
        15 => apps::quit(ap),
        25 => apps::force_quit(ap),
        16 => {
            apps::launch(ap, "");
            update();
        }
        20 => open_finder(""),
        21 => open_finder("--spotlight"),
        _ => {}
    }
    if id >= 6000 && ((id - 6000) as usize) < jl.len() {
        atalhos::run(&jl[(id - 6000) as usize]);
        return;
    }
    if (7000..=7002).contains(&id) {
        atalhos::media_command(&m_exe, &m_aumid, id - 7000);
        return;
    }
    if id >= 3000 && ((id - 3000) as usize) < ap.wins.len() {
        let w = ap.wins[(id - 3000) as usize].hwnd;
        unsafe {
            if IsIconic(w).as_bool() {
                if !genio::restore_auto(w) {
                    shell::restaurar(w);
                    let _ = SetForegroundWindow(w);
                }
            } else {
                let _ = SetForegroundWindow(w);
            }
        }
    }
}
/// o app fixo mais à esquerda do ponteiro (x em pt, ao longo do Dock): a divisória nova segue ele; "*" se nenhum
fn anchor_at(x: f32) -> String {
    let mut a = "*".to_string();
    for it in &d().items {
        if it.kind == Kind::App && it.cx < x {
            let Some(ap) = apps::list().get(it.app as usize) else { continue };
            if ap.pinned && !ap.finder {
                a = ap.id.clone();
            }
        }
    }
    a
}
fn background_menu(x: f32) {
    let mut c = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut c);
        let _ = ShowWindow(d().owner, SW_SHOWNA); // escondida fora do menu: visível, recebia o foco ao minimizar a janela da frente (#199)
        let _ = SetForegroundWindow(d().owner);
    }
    if !vert() {
        c.y = to_screen(0.0, d().bg.top - 8.0).y;
        ctxmenu::above_next();
    }
    let tema = shell::setting("tema", "auto");
    let st = d();
    // "Remover" só com o ponteiro sobre uma divisória do usuário
    let sob = st.items.iter().find(|it| it.kind == Kind::Sep && it.sep >= 0 && (x - it.cx).abs() < sep_w() / 2.0).map(|it| it.sep);
    let mut items = vec![mi(&tr("Adicionar Divisória"), 8)];
    if sob.is_some() {
        items.push(mi(&tr("Remover Divisória"), 9));
    }
    items.push(MItem::sep());
    items.extend([
        mi(&tr("Ativar Ocultação"), 1).checked(st.autohide && !st.smart),
        mi(&tr("Ocultação Inteligente"), 7).checked(st.smart),
        mi(&tr("Ativar Ampliação"), 2).checked(st.magnify),
        // o mesmo ajuste "Travar os ícones do Dock" dos Ajustes
        mi(&tr("Travar Ícones"), 10).checked(shell::setting("dock_travar_icones", "0") == "1"),
        MItem::sep(),
        mi(&tr("Aparência Automática"), 4).checked(tema != "claro" && tema != "escuro"),
        mi(&tr("Aparência Clara"), 5).checked(tema == "claro"),
        mi(&tr("Aparência Escura"), 6).checked(tema == "escuro"),
        MItem::sep(),
        mi(&tr("Ajustes do Dock…"), 3),
    ]);
    let id = ctxmenu::show_items(st.owner, c, &items);
    unsafe {
        let _ = ShowWindow(st.owner, SW_HIDE);
    }
    if (4..=6).contains(&id) {
        shell::set_setting("tema", ["auto", "claro", "escuro"][(id - 4) as usize]);
        apply_theme();
        menubar::apply_theme();
        return;
    }
    if id == 8 || id == 9 {
        if id == 8 {
            let a = anchor_at(x);
            divisorias().push(a);
        } else if let Some(k) = sob {
            divisorias().remove(k as usize);
        }
        save_divisorias();
        build_items();
    }
    if id == 1 || id == 7 {
        let smart = if id == 7 { !st.smart } else { false };
        let on = if id == 7 { smart } else { !(st.autohide && !st.smart) };
        shell::set_setting("ocultar", if !on { "0" } else if smart { "inteligente" } else { "1" });
        st.autohide = on;
        st.smart = smart;
        st.covered = false;
        st.cover_at = 0;
        st.hidden = false;
        crate::apply_work_area();
        ui::frame_clock(st.icons, WM_DOCKFRAME, true);
    }
    if id == 2 {
        st.magnify = !st.magnify;
        // como os outros itens deste menu: a escolha fica gravada, senão a próxima recarga dos ajustes a desfazia
        shell::set_setting("ampliacao", if st.magnify { "1" } else { "0" });
    }
    if id == 10 {
        let on = shell::setting("dock_travar_icones", "0") == "1";
        shell::set_setting("dock_travar_icones", if on { "0" } else { "1" });
    }
    if id == 3 {
        shell::open_settings("dock");
    }
    paint();
}
/// o quadrado do ícone de um item na tela (sem ampliação: a posição de descanso)
fn icon_slot_rect(it: &It) -> RECT {
    let (s, top) = (d().tile, d().bg.top + pad_top());
    to_screen_rect(rf(it.cx - s / 2.0, top, it.cx + s / 2.0, top + s))
}
fn refresh_all() {
    if !apps::refresh() {
        build_items();
        paint();
    }
}
fn left_click(i: usize) {
    let it = d().items[i];
    if it.kind == Kind::Folder {
        // a pasta no Finder
        if let Some(p) = folder_at(&it) {
            open_finder(&entre_aspas(&p));
        }
        return;
    }
    unsafe {
        match it.kind {
            Kind::MinWin => {
                // volta para a tela pelo funil (gênio ao contrário) e sai do Dock
                let h = it.win;
                let (s, top) = (it.size, d().bg.top + pad_top() + d().tile - it.size);
                let from = to_screen_rect(rf(it.cx - s / 2.0, top, it.cx + s / 2.0, top + s));
                if !genio::restore(h, from) {
                    shell::restaurar(h);
                    shell::traz_pra_frente(h);
                    let _ = SetForegroundWindow(h);
                }
                refresh_all();
            }
            Kind::App => {
                let Some(a) = apps::list().get_mut(it.app as usize) else { return };
                // PR #290: o ícone do Finder também agrupa o Explorador, mas ele não substitui uma janela do Finder
                if a.finder && !a.wins.iter().any(|w| shell::class_name(w.hwnd) == "ArquivosJanela") {
                    open_finder("");
                    ui::frame_clock(d().icons, WM_DOCKFRAME, true);
                    return;
                }
                // o app já está na frente: o clique oculta (as janelas somem e voltam no próximo clique)
                let fg = GetForegroundWindow();
                let fg_dono = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOTOWNER) };
                let mut front = a.wins.iter().any(|w| (w.hwnd == fg || w.hwnd == fg_dono) && !IsIconic(w.hwnd).as_bool());
                if !front && !fg.0.is_null() && !IsIconic(fg).as_bool() && !apps::is_shell_window(fg) && !a.wins.is_empty() {
                    let id = a.id.clone();
                    front = apps::of_window(if fg_dono.0.is_null() { fg } else { fg_dono }).is_some_and(|x| x.id == id);
                }
                if !front && !a.wins.is_empty() && !(!fg.0.is_null() && IsIconic(fg).as_bool()) {
                    let c1 = if fg.0.is_null() { "-".into() } else { shell::class_name(fg) };
                    let c2 = if !fg_dono.0.is_null() && fg_dono != fg { shell::class_name(fg_dono) } else { "-".into() };
                    log!("dock: clique em {} ativa (frente: {c1}, dona {c2}; {} janelas do app)", a.name, a.wins.len());
                }
                if front && shell::setting("dock_clique_oculta", "1") == "1" {
                    apps::hide(a);
                    refresh_all();
                    return;
                }
                if d().min_no_icone && !a.wins.is_empty() {
                    let any_shown = a.wins.iter().any(|w| !w.minimized && !apps::is_hidden(w.hwnd));
                    if let Some(m) = a.wins.iter().find(|w| w.minimized && !apps::is_hidden(w.hwnd)).map(|w| w.hwnd) {
                        if !any_shown && genio::restore(m, icon_slot_rect(&it)) {
                            refresh_all();
                            return;
                        }
                    }
                }
                // issue #472: todas as janelas do app minimizadas (na direita do Dock): o clique no ícone do app traz a
                // janela pelo gênio, saindo da miniatura dela, como o clique na própria miniatura (antes ela "pulava" na tela)
                if !d().min_no_icone && !a.wins.is_empty() && !a.wins.iter().any(|w| !w.minimized && !apps::is_hidden(w.hwnd)) {
                    let mins: Vec<HWND> = a.wins.iter().filter(|w| w.minimized).map(|w| w.hwnd).collect();
                    if let Some(mw) = d().items.iter().rev().find(|x| x.kind == Kind::MinWin && mins.contains(&x.win)).copied() {
                        let (sz, top) = (mw.size, d().bg.top + pad_top() + d().tile - mw.size);
                        let from = to_screen_rect(rf(mw.cx - sz / 2.0, top, mw.cx + sz / 2.0, top + sz));
                        if genio::restore(mw.win, from) {
                            log!("dock: {} volta pelo gênio da miniatura", a.name);
                            refresh_all();
                            return;
                        }
                    }
                }
                apps::activate(a);
                ui::frame_clock(d().icons, WM_DOCKFRAME, true);
            }
            Kind::Trash => open_finder("shell:RecycleBinFolder"),
            // minimiza tudo e mostra a mesa; de novo, devolve as janelas (o Win+D do Shell)
            Kind::Mesa => mesa::win_key('D' as u16),
            Kind::Launchpad if leo() => open_apps_stack(),
            Kind::Launchpad => launchpad::toggle(),
            Kind::Downloads if shell::setting("pilhas", "1") == "1" => pilhas::show(to_screen(it.cx, d().bg.top - 4.0)),
            Kind::Downloads => {
                let files = latest_downloads(12);
                let mut m: Vec<MItem> = files.iter().enumerate().map(|(k, f)| mi(f.rsplit('\\').next().unwrap_or(""), 5000 + k as i32)).collect();
                if m.is_empty() {
                    m.push(mi(&tr("Nenhum item"), 0).disabled(true));
                }
                m.push(MItem::sep());
                m.push(mi(&tr("Abrir no Finder"), 30));
                let id = show_menu(i, &m);
                if id == 30 {
                    open_finder("shell:Downloads");
                } else if id >= 5000 && ((id - 5000) as usize) < files.len() {
                    shell::abrir(Some("open"), &files[(id - 5000) as usize], "", "", SW_SHOWNORMAL);
                }
            }
            _ => {}
        }
    }
}
// ---- soltar arquivos no Dock: na Lixeira apaga (com desfazer), num app abre com ele; programas ficam fixos
#[implement(IDropTarget)]
struct DockDrop {
    programs: std::cell::Cell<bool>,
    /// só pastas sendo arrastadas: soltas num lugar vazio do Dock (ou na divisória/Downloads), ficam fixadas (#469)
    pastas: std::cell::Cell<bool>,
    /// PR #355: o Dock desta janela (0 = o principal)
    view: usize,
    /// dock_mola: o app embaixo do arquivo arrastado e desde quando (0 = já veio para a frente)
    mola: std::cell::Cell<(i32, u32)>,
}
/// segurar o arquivo em cima de um app por este tempo traz as janelas dele (issue #659)
const MOLA_MS: u32 = 700;
/// o app em que o arquivo parado há MOLA_MS deve abrir, e o estado novo. `app` -1 = fora dos apps
fn mola_passo(antes: (i32, u32), app: i32, agora: u32) -> (bool, (i32, u32)) {
    if app < 0 {
        return (false, (-1, 0));
    }
    if antes.0 != app {
        return (false, (app, agora.max(1)));
    }
    if antes.1 != 0 && agora.wrapping_sub(antes.1) >= MOLA_MS {
        return (true, (app, 0)); // uma vez só, até sair e voltar
    }
    (false, antes)
}
/// GitHub #199: a operação de arquivo do Dock numa thread própria; no fim, o ícone da Lixeira (cheia/vazia) é relido
fn operacao_de_arquivo(func: u32, from: Vec<u16>, to: Vec<u16>, flags: u16) {
    let dono = d().icons.0 as isize;
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let mut op = SHFILEOPSTRUCTW { hwnd: HWND(dono as *mut c_void), wFunc: func, pFrom: PCWSTR(from.as_ptr()), pTo: PCWSTR(to.as_ptr()), fFlags: flags, ..Default::default() };
        let r = SHFileOperationW(&mut op);
        if r != 0 {
            log!("dock: operação de arquivo {func} terminou com {r:#x}");
        } else if func == FO_DELETE && !op.fAnyOperationsAborted.as_bool() {
            shell::na_interface(Box::new(|| shell::sound("move_to_trash")));
        }
        if ci.is_ok() {
            CoUninitialize();
        }
        shell::na_interface(Box::new(|| {
            pedir_lixeira();
        }));
    });
}
/// os nomes de destino que a origem pede (formato "FileNameMapW": um por arquivo do CF_HDROP, na mesma ordem). A
/// Lixeira manda os nomes originais por ele, já que no CF_HDROP vão os arquivos $Rxxxx de dentro dela.
pub(crate) fn nomes_mapeados(dobj: Option<&IDataObject>) -> Option<Vec<String>> {
    let dobj = dobj?;
    unsafe {
        let cf = comum::windows::Win32::System::DataExchange::RegisterClipboardFormatW(w!("FileNameMapW"));
        if cf == 0 {
            return None;
        }
        let fe = FORMATETC { cfFormat: cf as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut sm = dobj.GetData(&fe).ok()?;
        let tam = comum::windows::Win32::System::Memory::GlobalSize(sm.u.hGlobal) / 2;
        let p = comum::windows::Win32::System::Memory::GlobalLock(sm.u.hGlobal) as *const u16;
        let mut nomes = Vec::new();
        if !p.is_null() {
            let v = std::slice::from_raw_parts(p, tam);
            for nome in v.split(|&c| c == 0) {
                if nome.is_empty() {
                    break; // fim da lista (dois nulos)
                }
                nomes.push(String::from_utf16_lossy(nome));
            }
            let _ = comum::windows::Win32::System::Memory::GlobalUnlock(sm.u.hGlobal);
        }
        ReleaseStgMedium(&mut sm);
        (!nomes.is_empty()).then_some(nomes)
    }
}
pub(crate) fn files_of(dobj: Option<&IDataObject>) -> Vec<String> {
    let mut files = Vec::new();
    let Some(dobj) = dobj else { return files };
    unsafe {
        let fe = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        if let Ok(mut sm) = dobj.GetData(&fe) {
            let locked = comum::windows::Win32::System::Memory::GlobalLock(sm.u.hGlobal);
            if !locked.is_null() {
                let hd = HDROP(locked);
                let n = DragQueryFileW(hd, 0xFFFF_FFFF, None);
                for kk in 0..n {
                    let len = DragQueryFileW(hd, kk, None) as usize;
                    if len > 0 {
                        let mut f = vec![0u16; len + 1];
                        DragQueryFileW(hd, kk, Some(&mut f));
                        files.push(from_w(&f));
                    }
                }
                let _ = comum::windows::Win32::System::Memory::GlobalUnlock(sm.u.hGlobal);
            }
            ReleaseStgMedium(&mut sm);
        }
    }
    files
}
impl DockDrop {
    fn at(&self, p: &POINTL) -> i32 {
        let q = screen_to_local(POINT { x: p.x, y: p.y });
        hit_test(q.x, q.y)
    }
    fn pin_spot(&self, i: i32) -> bool {
        self.programs.get() && (i < 0 || matches!(d().items[i as usize].kind, Kind::App | Kind::Sep | Kind::Launchpad))
    }
    fn folder_spot(&self, i: i32) -> bool {
        self.pastas.get() && (i < 0 || matches!(d().items[i as usize].kind, Kind::Sep | Kind::Downloads | Kind::MinWin))
    }
    fn effect(&self, i: i32) -> DROPEFFECT {
        if self.pin_spot(i) || self.folder_spot(i) {
            return DROPEFFECT_LINK;
        }
        if i < 0 {
            return DROPEFFECT_NONE;
        }
        match d().items[i as usize].kind {
            Kind::Trash | Kind::Folder => DROPEFFECT_MOVE, // pasta: move para dentro (issue #108)
            Kind::App => DROPEFFECT_COPY,
            _ => DROPEFFECT_NONE,
        }
    }
}
impl IDropTarget_Impl for DockDrop_Impl {
    fn DragEnter(&self, d_: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let _g = UseView::new(self.view);
        let files = files_of(d_);
        self.programs.set(!files.is_empty() && files.iter().all(|f| apps::is_program_file(f)));
        self.pastas.set(!files.is_empty() && files.iter().all(|f| std::path::Path::new(f).is_dir()));
        self.DragOver(MODIFIERKEYS_FLAGS(0), p, e)
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let _g = UseView::new(self.view);
        let i = self.at(p);
        let ef = self.effect(i);
        unsafe { *e = ef };
        // o OLE chama o DragOver também com o mouse parado: não precisa de timer
        let app = if i >= 0 && !self.programs.get() && d().items[i as usize].kind == Kind::App { d().items[i as usize].app } else { -1 };
        let (abrir, novo) = mola_passo(self.mola.get(), app, unsafe { GetTickCount() });
        self.mola.set(novo);
        if abrir && shell::setting("dock_mola", "0") == "1" {
            let id = apps::list().get(app as usize).filter(|a| !a.wins.is_empty()).map(|a| a.id.clone());
            // fora da chamada do OLE: trazer janelas aqui dentro seguraria o arrastar do outro programa
            if let Some(id) = id {
                shell::na_interface(Box::new(move || {
                    if let Some(a) = apps::list().iter_mut().find(|a| a.id == id && !a.wins.is_empty()) {
                        log!("dock: {} veio para a frente com um arquivo em cima", a.name);
                        apps::activate(a);
                    }
                }));
            }
        }
        let hl = if ef.0 != 0 && !self.pin_spot(i) && !self.folder_spot(i) { i } else { -1 };
        if hl != d().drop_hit {
            d().drop_hit = hl;
            paint();
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        let _g = UseView::new(self.view);
        self.mola.set((-1, 0));
        d().drop_hit = -1;
        paint();
        Ok(())
    }
    fn Drop(&self, d_: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        let _g = UseView::new(self.view);
        let i = self.at(p);
        let ef = self.effect(i);
        unsafe { *e = ef };
        self.mola.set((-1, 0));
        d().drop_hit = -1;
        if ef.0 != 0 && self.folder_spot(i) {
            // pasta solta num lugar vazio do Dock: fica fixada, como no Mac (issue #469)
            self.pastas.set(false);
            fixar_pastas(&files_of(d_));
            return Ok(());
        }
        if ef.0 != 0 && self.pin_spot(i) {
            let mut at = if i >= 0 && d().items[i as usize].kind == Kind::App { d().items[i as usize].app } else { -1 };
            let mut any = false;
            for f in files_of(d_) {
                if apps::pin_path(&f, at) {
                    any = true;
                    if at > 0 {
                        at += 1;
                    }
                }
            }
            self.programs.set(false);
            if any {
                apps::refresh();
                build_items();
            }
            paint();
            return Ok(());
        }
        self.programs.set(false);
        let files = if ef.0 != 0 { files_of(d_) } else { Vec::new() };
        if !files.is_empty() && i >= 0 && d().items[i as usize].kind == Kind::Folder {
            // pasta do usuário no Dock (issue #108, PR #110): move para ela
            if let Some(dest) = folder_at(&d().items[i as usize]) {
                // itens arrastados da Lixeira chegam com o nome do arquivo nela ($Rxxxx.ext); o nome de verdade vem no
                // FileNameMapW (o mesmo que o Explorador usa): sem ele o arquivo "devolvido" ficava com o nome $R
                let mapa = nomes_mapeados(d_).filter(|m| m.len() == files.len());
                let mut from: Vec<u16> = Vec::new();
                let mut to: Vec<u16> = Vec::new();
                let mut n = 0;
                for (k, f) in files.iter().enumerate() {
                    // issue #100: pasta especial ou raiz de disco não é movida (nem por engano)
                    if shell::pasta_protegida(f) {
                        log!("dock: '{f}' é uma pasta do sistema: não é movida");
                        continue;
                    }
                    from.extend(f.encode_utf16());
                    from.push(0);
                    if let Some(m) = &mapa {
                        to.extend(format!("{}\\{}", dest.trim_end_matches('\\'), m[k]).encode_utf16());
                        to.push(0);
                    }
                    n += 1;
                }
                from.push(0);
                let multi = mapa.is_some();
                if !multi {
                    to.extend(dest.encode_utf16());
                    to.push(0);
                }
                to.push(0);
                if n > 0 {
                    // com desfazer, como na Lixeira; numa thread (GitHub #199: o SHFileOperation segurava o Dock e a mesa)
                    let flags = FOF_ALLOWUNDO.0 as u16 | if multi { FOF_MULTIDESTFILES.0 as u16 } else { 0 };
                    operacao_de_arquivo(FO_MOVE, from, to, flags);
                    unsafe { *e = DROPEFFECT_NONE }; // feito por nós: a origem não apaga nada depois
                }
            }
        } else if !files.is_empty() && i >= 0 && d().items[i as usize].kind == Kind::Trash {
            // issue #100: pastas especiais (Downloads, Documentos, Mesa...) e raízes de disco nunca vão para a Lixeira por
            // aqui; o resto vai e fica no shell.log
            let mut from: Vec<u16> = Vec::new();
            let mut n = 0;
            for f in &files {
                if shell::pasta_protegida(f) {
                    log!("dock: '{f}' é uma pasta do sistema: não vai para a Lixeira");
                    continue;
                }
                if f.to_ascii_lowercase().contains("\\$recycle.bin\\") {
                    continue; // já está na Lixeira (arrastado da Lixeira do Finder): apagar daqui seria apagar de vez
                }
                log!("dock: para a Lixeira (soltado na Lixeira do Dock): {f}");
                from.extend(f.encode_utf16());
                from.push(0);
                n += 1;
            }
            from.push(0);
            if n > 0 {
                // GitHub #199: numa thread. Aqui dentro do arrastar da mesa (a mesma thread), o SHFileOperation travava a
                // mesa, o Dock e a barra até o fim, e o progresso do Windows aparecia sem o visual do Mac. Pergunta antes
                // de apagar de vez o que não cabe na Lixeira (FOF_WANTNUKEWARNING); o desfazer continua (FOF_ALLOWUNDO).
                operacao_de_arquivo(FO_DELETE, from, vec![0, 0], (FOF_ALLOWUNDO.0 | FOF_WANTNUKEWARNING.0) as u16);
                unsafe { *e = DROPEFFECT_NONE }; // feito por nós: a origem não apaga nada depois
            }
            build_items();
        } else if !files.is_empty() && i >= 0 && d().items[i as usize].kind == Kind::App {
            let args: String = files.iter().map(|f| format!("\"{f}\" ")).collect();
            apps::launch(&mut apps::list()[d().items[i as usize].app as usize], &args);
        }
        paint();
        Ok(())
    }
}
fn local_of(l: LPARAM) -> Ponto {
    let k = sc();
    to_local(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k)
}
unsafe extern "system" fn icons_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let _g = UseView::new(view_of_hwnd(h));
    icons_proc_v(h, m, w, l)
}
unsafe fn icons_proc_v(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let k = sc();
    let st = d();
    // teste (clicar no ícone sem mexer no mouse do PC): wParam = uma janela; devolve o meio do ícone do app dela
    static TESTE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let teste = *TESTE.get_or_init(|| RegisterWindowMessageW(w!("ShellDockTesteIcone")));
    if m == teste && teste != 0 {
        for it in st.items.iter().filter(|it| it.kind == Kind::App && it.app >= 0) {
            if apps::list().get(it.app as usize).is_some_and(|a| a.wins.iter().any(|x| x.hwnd.0 as usize == w.0)) {
                let p = to_win(it.cx, st.bg.top + pad_top() + st.tile / 2.0);
                return LRESULT(((p.x * k).round() as i32 & 0xFFFF | ((p.y * k).round() as i32) << 16) as isize);
            }
        }
        return LRESULT(-1);
    }
    match m {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            if st.sep_hover || st.resizing {
                SetCursor(LoadCursorW(None, if vert() { IDC_SIZEWE } else { IDC_SIZENS }).unwrap_or_default());
                return LRESULT(1);
            }
        }
        WM_MOUSEMOVE => {
            let lp = local_of(l);
            let (x, y) = (lp.x, lp.y);
            if st.resizing {
                // arrastando o separador: para cima aumenta, para baixo diminui
                let mut c = POINT::default();
                let _ = GetCursorPos(&mut c);
                st.tile = (st.resize_tile + (inward(c) - st.resize_y) as f32 / k).clamp(16.0, 128.0);
                st.tile_want = st.tile;
                st.large = st.large.max(st.tile);
                paint();
                return LRESULT(0);
            }
            st.sep_hover = hit_sep(x, y);
            // o ponteiro empurra a neve do Dock; o trecho limpo volta a nevar num relógio que se desliga sozinho
            // só com o Dock inteiro à mostra: escondido (ou escondendo), a borda dele fica rente à borda da tela e o
            // ponteiro passando ali para chamar o Dock varria o monte inteiro
            if pos() == 0 && st.reveal >= 0.99 && crate::neve::dock_varre(x, y, st.bg, dock_radius()) {
                SetTimer(h, TIMER_NEVE, crate::neve::CRESCE_MS, None);
                ui::frame_clock(st.icons, WM_DOCKFRAME, true);
            }
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            if st.press >= 0 && !st.dragging && w.0 & 1 != 0 {
                let mut c = POINT::default();
                let _ = GetCursorPos(&mut c);
                let it = st.items[st.press as usize];
                if ((c.x - st.press_pt.x).abs() + (c.y - st.press_pt.y).abs()) as f32 > 6.0 * k && it.kind == Kind::App && apps::list().get(it.app as usize).is_some_and(|a| !a.finder) && shell::setting("dock_travar_icones", "0") != "1" {
                    st.dragging = true;
                    st.drag_bm = None;
                    ui::frame_clock(st.icons, WM_DOCKFRAME, true);
                }
            }
            if st.dragging {
                st.drag_out = y < st.bg.top - st.tile * 1.2;
                st.mouse_x = x;
                ui::frame_clock(st.icons, WM_DOCKFRAME, true); // arrastando, o relógio está ligado: pinta no quadro
                return LRESULT(0);
            }
            // acima dos ícones (fora da ampliação) já é fora do Dock: solta a faixa na hora
            // Dock oculto também é fora: o mouse perto da barrinha ampliava os ícones, que apareciam na borda e sumiam
            // sem parar (o TIMER_SAIDA desfazia e o próximo movimento ampliava de novo)
            let head = if st.magnify { st.large - st.tile } else { 0.0 };
            if (st.hidden && st.reveal < 0.5) || y < st.bg.top - head || x < st.bg.left - st.tile || x > st.bg.right + st.tile {
                if st.mouse_x >= 0.0 || st.hover >= 0 {
                    st.mouse_x = -1.0;
                    st.hover = -1;
                    crate::previa::solta();
                    if animating() {
                        ui::frame_clock(st.icons, WM_DOCKFRAME, true);
                    }
                    paint();
                }
                return LRESULT(0);
            }
            // o ponteiro acabou de entrar com a ampliação ligada: o Dock sobe para o topo antes de os ícones crescerem.
            // Uma janela "sempre por cima" que veio para a frente depois do Dock (vídeo ou jogo em tela inteira, por
            // exemplo) ficava por cima dele e os ícones ampliados apareciam cortados, embaixo dela
            if st.magnify && st.mouse_x < 0.0 {
                sobe_para_ampliar();
            }
            let entering = st.mouse_x < 0.0;
            st.mouse_x = x;
            st.last_mouse_x = x;
            // o ponteiro pode sair sem WM_MOUSELEAVE (depois do clique com captura, ou o Dock descendo por baixo dele
            // quando um app abre e ele se esconde): a ampliação ficava enorme. Uma olhada a cada 150 ms resolve
            if entering {
                SetTimer(h, TIMER_SAIDA, 150, None);
                keep_magnification_visible(st);
            }
            if animating() {
                ui::frame_clock(st.icons, WM_DOCKFRAME, true);
            }
            let hv = hit_test(x, y);
            if hv != st.hover {
                atualiza_previa(hv);
                prepara_menus(hv);
            } else if hv >= 0 && st.items.get(hv as usize).is_some_and(|it| it.kind == Kind::App) && crate::previa::fechando() {
                atualiza_previa(hv);
            }
            if hv != st.hover || st.magnify {
                // no próximo quadro da tela, não a cada movimento: um mouse de 1000 Hz pintava o Dock várias vezes por
                // quadro (e o relógio pintava de novo). O quadro pinta e desliga o relógio se nada mais anima
                st.hover = hv;
                ui::frame_clock(st.icons, WM_DOCKFRAME, true);
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            crate::previa::solta(); // fica aberta se o ponteiro foi para ela
            crate::neve::dock_solta();
            let mut c = POINT::default();
            let _ = GetCursorPos(&mut c);
            let q = screen_to_local(c);
            if !st.dragging && st.mouse_x >= 0.0 && faixa_do_dock(q.x, q.y) {
                // o ponteiro continua na faixa (uma janela apareceu embaixo): quem decide é a olhada do TIMER_SAIDA
                SetTimer(h, TIMER_SAIDA, 150, None);
                return LRESULT(0);
            }
            if !st.dragging {
                st.mouse_x = -1.0;
                st.hover = -1;
                if animating() {
                    ui::frame_clock(st.icons, WM_DOCKFRAME, true);
                }
                paint();
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            crate::previa::esconde();
            let lp = local_of(l);
            if hit_sep(lp.x, lp.y) {
                let mut c = POINT::default();
                let _ = GetCursorPos(&mut c);
                st.resizing = true;
                st.resize_y = inward(c);
                st.resize_tile = st.tile;
                SetCapture(h);
                return LRESULT(0);
            }
            st.press = hit_test(lp.x, lp.y);
            st.liq_desceu = true;
            let _ = GetCursorPos(&mut st.press_pt);
            SetCapture(h);
            paint();
            return LRESULT(0);
        }
        WM_CAPTURECHANGED if st.dragging || st.resizing || st.press >= 0 => {
            // Outro aplicativo tomou a captura: não haverá botão solto para encerrar o arrasto.
            st.resizing = false;
            st.press = -1;
            st.dragging = false;
            st.drag_out = false;
            st.drag_to = -1;
            st.mouse_x = -1.0;
            st.hover = -1;
            arrasta_fim();
            ui::frame_clock(st.icons, WM_DOCKFRAME, true);
            paint();
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if st.resizing {
                st.resizing = false;
                let _ = ReleaseCapture();
                shell::set_setting("tamanho", &(st.tile.round() as i32).to_string());
                crate::apply_work_area();
                paint();
                return LRESULT(0);
            }
            // ReleaseCapture também manda WM_CAPTURECHANGED; já consome o estado deste botão solto.
            let p = std::mem::replace(&mut st.press, -1);
            let dragging = std::mem::take(&mut st.dragging);
            let _ = ReleaseCapture();
            if dragging {
                arrasta_fim();
                if p >= 0 && st.items[p as usize].kind == Kind::App {
                    let ai = st.items[p as usize].app;
                    let a = &apps::list()[ai as usize];
                    if st.drag_out {
                        if a.pinned {
                            // o "puf" do Mac
                            let mut c = POINT::default();
                            let _ = GetCursorPos(&mut c);
                            let q = screen_to_local(c);
                            st.poof = Poof { x: q.x, y: q.y, t0: anim::now() };
                            let id = a.id.clone();
                            apps::set_pinned(&id, false);
                            shell::sound("poof_item_off_dock");
                            ui::frame_clock(st.icons, WM_DOCKFRAME, true);
                        }
                    } else if a.pinned && st.drag_to >= 0 && st.drag_to != ai {
                        apps::move_app(ai as usize, st.drag_to.clamp(1, apps::list().len() as i32 - 1) as usize);
                    } else if !a.pinned && st.drag_to >= 0 {
                        // app aberto/recente solto entre os fixos: fica fixo ali
                        let id = a.id.clone();
                        let to = st.drag_to;
                        apps::set_pinned(&id, true); // vai para o fim dos fixos
                        let idx = apps::list().iter().position(|x| x.id == id).map(|k| k as i32).unwrap_or(-1);
                        if idx > 0 && to != idx {
                            apps::move_app(idx as usize, to.clamp(1, idx) as usize);
                        }
                        log!("dock: {id} fixado no Dock pelo arraste (lugar {to})");
                    }
                }
                st.drag_out = false;
                build_items();
                paint();
                return LRESULT(0);
            }
            let lp = local_of(l);
            let i = hit_test(lp.x, lp.y);
            paint();
            if i >= 0 && i == p {
                left_click(i as usize);
            }
            return LRESULT(0);
        }
        WM_MBUTTONUP => {
            // botão do meio: uma janela nova do app (como na barra do Windows)
            let lp = local_of(l);
            let i = hit_test(lp.x, lp.y);
            if i < 0 {
                return LRESULT(0);
            }
            let it = st.items[i as usize];
            // veio de um programa sem administrador (ver mouse_atalhos): só fecha, nunca abre nada
            let repassado = w.0 == crate::mouse_atalhos::MEIO_REPASSADO;
            match it.kind {
                Kind::App => {
                    // opção do Dock (desligada por padrão): o botão do meio fecha o app
                    if shell::setting("dock_meio_fecha", "0") == "1" {
                        let Some(id) = apps::list().get(it.app as usize).map(|a| a.id.clone()) else { return LRESULT(0) };
                        if let Some(ap) = apps::find_by_id(&id) {
                            if !ap.wins.is_empty() {
                                apps::quit(ap);
                                update();
                                paint();
                                return LRESULT(0);
                            }
                        }
                    }
                    if repassado {
                        return LRESULT(0);
                    }
                    let Some(a) = apps::list().get_mut(it.app as usize) else { return LRESULT(0) };
                    let exe = a.exe.rsplit('\\').next().unwrap_or("").to_lowercase();
                    let chromium = ["chrome.exe", "msedge.exe", "brave.exe", "vivaldi.exe", "opera.exe", "thorium.exe"].contains(&exe.as_str());
                    if a.finder {
                        open_finder("");
                    } else {
                        apps::launch(a, if chromium { "--new-window" } else { "" });
                    }
                    log!("dock: nova janela de {} (botão do meio)", a.name);
                    ui::frame_clock(st.icons, WM_DOCKFRAME, true);
                }
                _ if repassado => {}
                Kind::Trash => open_finder("shell:RecycleBinFolder"),
                Kind::Downloads => open_finder("shell:Downloads"),
                _ => {}
            }
            paint();
            return LRESULT(0);
        }
        WM_RBUTTONDOWN => {
            crate::previa::esconde_ja();
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            crate::previa::esconde_ja();
            let lp = local_of(l);
            let i = hit_test(lp.x, lp.y);
            st.hover = -1;
            if i >= 0 {
                context_menu(i as usize);
            } else if lp.y >= st.bg.top {
                background_menu(lp.x);
            }
            paint();
            return LRESULT(0);
        }
        WM_DOCKSTACK => {
            paint();
            return LRESULT(0);
        }
        WM_TIMER if w.0 == TIMER_DISPLAYS => {
            if CUR.load(Ordering::Relaxed) == 0 {

                sync_displays();
            }
            return LRESULT(0);
        }
        // A timer or frame posted before the fullscreen transition can still be queued.
        WM_TIMER if st.fullscreen && matches!(w.0, TIMER_SAIDA | TIMER_NEVE | TIMER_HIDECHECK) => {
            let _ = KillTimer(h, w.0);
            return LRESULT(0);
        }
        WM_TIMER if w.0 == TIMER_SAIDA => {
            if st.mouse_x < 0.0 {
                let _ = KillTimer(h, TIMER_SAIDA);
                return LRESULT(0);
            }
            if st.dragging || st.press >= 0 {
                return LRESULT(0);
            }
            keep_magnification_visible(st);
            let mut c = POINT::default();
            let _ = GetCursorPos(&mut c);
            let sob = WindowFromPoint(c);
            // uma janela que abre embaixo (ou uma camada de animação nossa) tomava o lugar sob o ponteiro e o Dock
            // desampliava e ampliava de novo: só é "fora" se o ponteiro saiu da faixa do Dock, ou se outra janela de cima
            // de outro programa o cobre
            let q = screen_to_local(c);
            let na_faixa = faixa_do_dock(q.x, q.y);
            let outra = sob != h && GetAncestor(sob, GA_ROOT) != h && {
                let raiz = GetAncestor(sob, GA_ROOT);
                let mut pid = 0u32;
                GetWindowThreadProcessId(raiz, Some(&mut pid));
                pid != comum::windows::Win32::System::Threading::GetCurrentProcessId() && GetWindowLongW(raiz, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
            };
            if !na_faixa || outra || st.reveal < 0.5 {
                log!("dock: o ponteiro saiu sem aviso; a ampliação volta");
                let _ = KillTimer(h, TIMER_SAIDA);
                crate::previa::solta();
                st.mouse_x = -1.0;
                st.hover = -1;
                ui::frame_clock(st.icons, WM_DOCKFRAME, true);
                paint();
            }
            return LRESULT(0);
        }
        WM_TIMER if w.0 == TIMER_NEVE => {
            if crate::neve::dock_passo(0.0, st.bg.bottom + 8.0) {
                paint();
            }
            if !crate::neve::dock_crescendo() {
                let _ = KillTimer(h, TIMER_NEVE);
            }
            return LRESULT(0);
        }
        WM_TIMER if w.0 == TIMER_ATENCAO => {
            // o app foi para a frente sem o aviso chegar (a janela ainda não estava na lista)
            for id in apps::list().iter().filter(|a| a.attention_at != 0.0).map(|a| a.id.clone()).collect::<Vec<_>>() {
                if apps::em_uso(&id) {
                    if let Some(a) = apps::find_by_id(&id) {
                        a.attention_at = 0.0;
                    }
                }
            }
            if !st.pulo_mac || !apps::list().iter().any(|a| a.attention_at != 0.0) {
                let _ = KillTimer(h, TIMER_ATENCAO);
                paint();
            } else if animating() {
                ui::frame_clock(st.icons, WM_DOCKFRAME, true);
            }
            return LRESULT(0);
        }
        WM_TIMER if w.0 == TIMER_HIDECHECK => {
            if !st.autohide {
                let _ = KillTimer(h, TIMER_HIDECHECK);
                return LRESULT(0);
            }
            if want_hidden() != st.hidden {
                let _ = KillTimer(h, TIMER_HIDECHECK);
                ui::frame_clock(st.icons, WM_DOCKFRAME, true);
            }
            return LRESULT(0);
        }
        WM_DOCKFRAME => {
            genio::vigia(); // um gênio sem fim deixaria o Dock animando para sempre (GitHub PR #67)
            if st.fullscreen {
                // Keep the existing watchdog only until the in-flight window animation ends.
                ui::frame_clock(h, WM_DOCKFRAME, genio::compositor_running());
                ui::frame_ack(h, WM_DOCKFRAME);
                return LRESULT(0);
            }
            let now = anim::now();
            let dt = if st.last_frame != 0.0 { ((now - st.last_frame) / 1000.0).clamp(0.0, 0.05) as f32 } else { 0.016 };
            st.last_frame = now;
            // Stateful critically damped spring for interruptible magnification & autohide reveal
            let target = if st.mouse_x >= 0.0 && !st.dragging { 1.0 } else { 0.0 };
            let springs = anim::springs_on();
            if springs {
                st.mag_spring.target = target;
                st.mag_amt = st.mag_spring.step(dt).clamp(0.0, 1.0);
            } else {
                // ampliação: chega ao alvo em ~0,15 s (exponencial por tempo, igual em 60 ou 144 Hz)
                st.mag_amt += (target - st.mag_amt) * (1.0 - (-dt * anim::rapidez() / 0.05).exp());
                if (target - st.mag_amt).abs() < 0.002 {
                    st.mag_amt = target;
                }
                st.mag_spring.snap(st.mag_amt);
            }
            if st.autohide {
                st.hidden = want_hidden();
                if st.hidden && crate::previa::aberta() {
                    crate::previa::esconde(); // o Dock se escondendo leva a prévia junto
                }
                if anim::reduce_motion() {
                    st.reveal = if st.hidden { 0.0 } else { 1.0 }; // Reduzir movimento: aparece e some sem deslizar
                    st.reveal_spring.snap(st.reveal);
                } else if springs {
                    st.reveal_spring.target = if st.hidden { 0.0 } else { 1.0 };
                    st.reveal = st.reveal_spring.step(dt).clamp(0.0, 1.0);
                } else {
                    st.reveal = (st.reveal + if st.hidden { -dt } else { dt } / 0.32).clamp(0.0, 1.0);
                    st.reveal_spring.snap(st.reveal);
                }
            } else {
                st.reveal = 1.0;
                st.reveal_spring.snap(1.0);
            }
            if st.items.iter().any(|it| it.kind == Kind::MinWin && it.leaving && slot_factor(it) <= 0.001) {
                build_items();
            }
            if st.hover >= 0 && !st.dragging && st.press < 0 && !ctxmenu::is_open() && crate::previa::ligado() {
                atualiza_previa(st.hover); // a prévia acompanha o ícone enquanto a ampliação o move
            }
            crate::neve::dock_passo(dt, st.bg.bottom + 8.0); // os flocos que caem da ponta do Dock
            let an = animating();
            paint_v();
            if !an && !st.autohide {
                ui::frame_clock(st.icons, WM_DOCKFRAME, false);
            } else if !an && st.autohide && st.reveal == if st.hidden { 0.0 } else { 1.0 } {
                // ocultação parada: sem quadro a cada atualização, só uma olhada a cada 100 ms
                ui::frame_clock(st.icons, WM_DOCKFRAME, false);
                SetTimer(st.icons, TIMER_HIDECHECK, 100, None);
            }
            ui::frame_ack(h, WM_DOCKFRAME);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let _g = UseView::new(view_of_hwnd(h));
    back_proc_v(h, m, w, l)
}
unsafe fn back_proc_v(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}
unsafe extern "system" fn thumb_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let _g = UseView::new(view_of_hwnd(h));
    thumb_proc_v(h, m, w, l)
}
unsafe fn thumb_proc_v(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(h, m, w, l),
    }
}
unsafe extern "system" fn def_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}
// ---- interface pública
pub fn hwnd() -> HWND {
    d().icons
}
/// a janela pertence a algum Dock (principal ou dos outros monitores)
pub fn eh_dock(h: HWND) -> bool {
    if h.0.is_null() {
        return false;
    }
    let p = primary();
    if p.icons == h || p.back == h || p.thumb_wnd == h {
        return true;
    }
    EXTRA.get().iter().any(|b| b.icons == h || b.back == h || b.thumb_wnd == h)
}
pub fn fundo() -> HWND {
    d().back
}
/// o vidro do Dock na tela (o que o último desenho guardou em "WacOSDockVidro"); None = fora da tela/oculto
pub fn vidro() -> Option<RECT> {
    let ic = d().icons;
    unsafe {
        if ic.0.is_null() || !IsWindowVisible(ic).as_bool() {
            return None;
        }
        let pk = GetPropW(ic, w!("WacOSDockVidro")).0 as usize;
        let mut wr = RECT::default();
        if pk == 0 || GetWindowRect(ic, &mut wr).is_err() {
            return None;
        }
        let out = RECT { left: wr.left + (pk & 0xFFFF) as i32, top: wr.top + ((pk >> 16) & 0xFFFF) as i32, right: wr.left + ((pk >> 32) & 0xFFFF) as i32, bottom: wr.top + ((pk >> 48) & 0xFFFF) as i32 };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut x = RECT::default();
        if GetMonitorInfoW(MonitorFromRect(&out, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() && IntersectRect(&mut x, &out, &mi.rcMonitor).as_bool() && x == out {
            Some(out)
        } else {
            None
        }
    }
}
pub fn monitor_handle() -> HMONITOR {
    dock_mon()
}
pub fn posicao() -> i32 {
    pos()
}
/// a espessura do Dock na borda dele (+ a folga, dock_folga); com ocultação, nada
pub fn reserved_height() -> i32 {
    if d().icons.0.is_null() || d().autohide || d().desligado {
        return 0;
    }
    ((d().tile + pad_top() + pad_bottom() + margin() + d().folga_pt) * sc()).round() as i32
}
fn read_settings() {
    load_folders(); // o dock-pastas.txt pode ter mudado (issue #108)
    load_divisorias();
    let st = d();
    let num = |k: &str, def: f32| {
        let v = shell::setting(k, "");
        if v.is_empty() {
            def
        } else {
            v.parse().unwrap_or(def)
        }
    };
    st.tile = num("tamanho", 48.0);
    st.large = num("ampliacao_tamanho", 128.0);
    st.magnify = shell::setting("ampliacao", "0") == "1";
    st.curva_mac = shell::setting("dock_curva_mac", "0") == "1";
    st.pulo_mac = shell::setting("dock_pulo_mac", "0") == "1";
    let oc = shell::setting("ocultar", "0");
    st.autohide = oc == "1" || oc == "inteligente";
    // System 1: o Mac de 1984 não tinha Dock (os discos ficam na mesa e o Finder abre por eles); system1_dock=1 devolve
    st.desligado = oc == "desligado" || (liquid::system1_ajuste() && shell::setting("system1_dock", "0") != "1");
    st.smart = oc == "inteligente";
    st.barra_oculto = shell::setting("dock_barra_oculto", "1") == "1";
    st.tile = st.tile.clamp(16.0, 128.0);
    st.tile_want = st.tile;
    st.large = st.large.clamp(st.tile, 256.0);
    st.espaco = num("dock_espaco", 0.0).clamp(0.0, 48.0);
    st.folga_pt = num("dock_folga", 0.0).clamp(0.0, 24.0);
    st.margem_pt = num("dock_margem", -1.0);
    if st.margem_pt >= 0.0 {
        st.margem_pt = st.margem_pt.min(80.0);
    }
    st.raio_pct = num("dock_raio", -1.0);
    if st.raio_pct >= 0.0 {
        st.raio_pct = (st.raio_pct / 100.0).min(1.0);
    }
    st.vidro_opac = num("dock_opacidade", -1.0);
    if st.vidro_opac >= 0.0 {
        st.vidro_opac = (st.vidro_opac / 100.0).min(1.0);
    }
    st.vidro_cor = match shell::setting("dock_cor", "auto").as_str() {
        "clara" => 1,
        "escura" => 2,
        "destaque" => 3,
        _ => 0,
    };
    st.mostra_sep = shell::setting("dock_separador", "1") != "0";
    st.separa_abertos = shell::setting("dock_separar_abertos", "1") != "0";
    st.mostra_launchpad = shell::setting("dock_launchpad", "1") != "0";
    st.mostra_finder = shell::setting("dock_finder", "1") != "0";
    st.indicador = (shell::setting("dock_indicador", "ponto") == "traco") as i32;
    st.indicador_grande = shell::setting("dock_indicador_tamanho", "normal") == "grande";
    st.min_no_icone = shell::setting("dock_minimizar_no_icone", "0") == "1";
    st.rotulos = shell::setting("dock_rotulos", "1") != "0";
    st.pos = match shell::setting("dock_posicao", "baixo").as_str() {
        "esquerda" => 1,
        "direita" => 2,
        _ => 0,
    };
    st.custom_icon.clear();
    fit_tile();
}
pub fn start_bounce() {
    each(start_bounce_v);
}
fn start_bounce_v() {
    if !d().fullscreen && !d().icons.0.is_null() && animating() {
        ui::frame_clock(d().icons, WM_DOCKFRAME, true);
    }
}
pub fn badges_changed() {
    each(badges_changed_v);
}
fn badges_changed_v() {
    let mut any_bounce = false;
    let mut any_change = false;
    let now = anim::now();
    let bounce_on = shell::setting("pulo_notificacao", "1") == "1";
    for a in apps::list().iter() {
        let n = badge_count(a);
        match d().last_badge.get(&a.id).copied() {
            Some(f) => {
                if n != f {
                    any_change = true;
                }
                if n > f && bounce_on {
                    d().nudge.insert(a.id.clone(), now);
                    any_bounce = true;
                }
            }
            None => {
                if n > 0 {
                    any_change = true;
                }
            }
        }
        d().last_badge.insert(a.id.clone(), n);
    }
    if d().fullscreen {
        return;
    }
    if any_bounce {
        ui::frame_clock(d().icons, WM_DOCKFRAME, true);
    } else if any_change && !d().icons.0.is_null() {
        paint_v();
    }
}
pub fn icons_changed() {
    each(icons_changed_v);
}
fn icons_changed_v() {
    clear_icons_v();
    if itens_velhos() {
        build_items();
    }
    if !d().icons.0.is_null() {
        paint_v();
    }
}
/// o ícone do app `id` chegou da thread (apps::ensure_icon): tira o bitmap velho dele e redesenha
pub fn icone_chegou(id: &str) {
    let ids = vec![id.to_string()];
    each(|| {
        evict_icons_v(&ids);
        if !d().icons.0.is_null() {
            paint_v();
        }
    });
}
fn evict_icons_v(ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    d().bmps.retain(|k, _| !ids.iter().any(|id| k.ends_with(&format!(":{id}"))));
    ICON_TENTOU.lock().unwrap_or_else(|e| e.into_inner()).retain(|(id, _)| !ids.contains(id));
    for id in ids {
        d().custom_icon.remove(id);
    }
}
fn clear_icons_v() {
    d().bmps.clear();
    d().custom_icon.clear();
    ICON_TENTOU.lock().unwrap_or_else(|e| e.into_inner()).clear();
}
pub fn reload_settings() {
    each(reload_settings_v); // PR #355: em todos os Docks
}
fn reload_settings_v() {
    let (hide, smart, pos0, reserva) = (d().autohide, d().smart, d().pos, reserved_height());
    read_settings();
    if d().icons.0.is_null() {
        return;
    }
    let st = d();
    if pos0 != st.pos {
        log!("Dock: posição {}", ["embaixo", "esquerda", "direita"][st.pos as usize]);
        st.mouse_x = -1.0;
        st.last_mouse_x = -1.0;
        st.hover = -1;
        st.mag_amt = 0.0;
        st.mag_spring.snap(0.0);
        if st.resizing || st.dragging || st.press >= 0 {
            st.resizing = false;
            st.dragging = false;
            arrasta_fim();
            st.drag_out = false;
            st.press = -1;
            unsafe {
                let _ = ReleaseCapture();
            }
        }
        for it in st.items.iter_mut() {
            it.cx = 0.0;
        }
    }
    if hide != st.autohide || smart != st.smart {
        st.hidden = false;
        st.covered = false;
        st.cover_at = 0;
        ui::frame_clock(st.icons, WM_DOCKFRAME, true);
    }
    st.win = RECT::default();
    st.last_bg = rf(0.0, 0.0, 0.0, 0.0);
    st.bmps.clear();
    build_items();
    paint();
    if pos0 != d().pos || reserva != reserved_height() {
        crate::apply_work_area();
    }
}
/// as janelas do Dock atual (o principal na criação; os outros monitores em sync_displays)
unsafe fn create_windows(hi: HINSTANCE) -> bool {
    let st = d();
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        st.icons = CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP, w!("ShellDock"), w!("Dock"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        // fundo: vidro da Composição (curva suave de qualquer raio); se não der, o acrílico antigo
        st.back = CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP | VIDRO_SEM_CLIQUE, w!("ShellDockFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.glass = !st.back.0.is_null() && backdrop::attach(st.back);
        if !st.glass {
            if !st.back.0.is_null() {
                let _ = DestroyWindow(st.back);
            }
            st.back = CreateWindowExW(ex, w!("ShellDockFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        }
        st.owner = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_LAYERED, w!("ShellDockDono"), w!(""), WS_POPUP, -32000, -32000, 1, 1, None, None, hi, None).unwrap_or_default();
        st.thumb_wnd = CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP, w!("ShellDockMinimizadas"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
        let _ = SetLayeredWindowAttributes(st.owner, COLORREF(0), 0, LWA_ALPHA);
        if st.icons.0.is_null() || st.back.0.is_null() {
            return false;
        }
        for w in [st.icons, st.back, st.owner, st.thumb_wnd] {
            if !w.0.is_null() {
                apps::ours().push(w);
            }
        }
        st.gi.hwnd = st.icons;
        st.sb.hwnd = st.back;
        let corner: u32 = if st.glass { 1 } else { 2 };
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        let no_border: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &no_border as *const _ as *const c_void, 4);
        if !st.glass {
            ui::acrylic(st.back, if ui::dark() { ACR_DARK } else { ACR_LIGHT });
        }
        st.tf_label = Some(ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER));
        let dt: IDropTarget = DockDrop { programs: std::cell::Cell::new(false), pastas: std::cell::Cell::new(false), mola: std::cell::Cell::new((-1, 0)), view: CUR.load(Ordering::Relaxed) }.into();
        let _ = RegisterDragDrop(st.icons, &dt);
        std::mem::forget(dt);
        build_items();
        let _ = ShowWindow(st.icons, SW_SHOWNOACTIVATE);
    true
}
const TIMER_DISPLAYS: usize = 7102;
/// PR #355: com "Todos os monitores", um Dock em cada monitor além do principal; sem, só o principal
fn sync_displays() {
    if primary().icons.0.is_null() || ctxmenu::is_open() || shell::foto() {
        return;
    }
    // GitHub #14: com a barra do Windows nos outros monitores, nenhum Dock extra
    let todos = shell::setting("dock_monitor", "") == "todos" && !crate::principal::barra_secundaria();
    let mut mons: Vec<isize> = Vec::new();
    if todos {
        unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(hm, &mut mi).as_bool() && mi.dwFlags & MONITORINFOF_PRIMARY == 0 {
                (*(l.0 as *mut Vec<isize>)).push(hm.0 as isize);
            }
            TRUE
        }
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut mons as *mut _ as isize));
        }
        let principal = { let _g = UseView::new(0); dock_mon().0 as isize };
        mons.retain(|&m| m != principal && shell::mirror_on(HMONITOR(m as _), "dock_omit"));
    }
    let mut mudou = false;
    // os que saíram (monitor desligado ou a opção desligada)
    let ex = EXTRA.get();
    let mut i = 0;
    while i < ex.len() {
        if mons.contains(&ex[i].mon) {
            i += 1;
            continue;
        }
        let v = ex.remove(i);
        unsafe {
            let _ = RevokeDragDrop(v.icons);
            for w in [v.icons, v.back, v.thumb_wnd, v.owner] {
                if !w.0.is_null() {
                    let _ = DestroyWindow(w);
                }
            }
        }
        log!("Dock: saiu do monitor {:x}", v.mon);
        mudou = true;
    }
    // os novos
    for m in mons {
        if EXTRA.get().iter().any(|b| b.mon == m) {
            continue;
        }
        let mut v = Box::new(new_d());
        v.mon = m;
        v.shell_start = primary().shell_start;
        let ptr = &mut *v as *mut D as usize;
        EXTRA.get().push(v);
        let _g = UseView::new(ptr);
        read_settings();
        let hi = unsafe { HINSTANCE(comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map(|x| x.0).unwrap_or_default()) };
        if unsafe { create_windows(hi) } {
            log!("Dock: também no monitor {m:x}");
            paint_v();
        }
        mudou = true;
    }
    // A montagem do vidro real só cobre uma tela. O ajuste vale enquanto
    // há um Dock extra, inclusive ao ligar ou desligar um monitor.
    let fosco = fosco_espelhado(&shell::setting("dock_fosco_todos", "0"), EXTRA.get().len());
    if mudou || primary().fosco_todos != fosco {
        for view in views() {
            let _g = UseView::new(view);
            let st = d();
            if st.fosco_todos != fosco {
                st.fosco_todos = fosco;
                st.last_bg = rf(0.0, 0.0, 0.0, 0.0);
                paint_v();
            }
        }
    }
    if mudou {
        crate::apply_work_area();
    }
}
fn fosco_espelhado(ajuste: &str, extras: usize) -> bool {
    extras > 0 && ajuste == "1"
}
#[cfg(test)]
#[test]
fn dock_frost_only_when_mirrored() {
    assert!(!fosco_espelhado("0", 1));
    assert!(!fosco_espelhado("1", 0));
    assert!(fosco_espelhado("1", 1));
    assert!(fosco_espelhado("1", 2));
}
/// PR #355: o Dock deste monitor existe (o principal ou o de "Todos os monitores")
pub fn on_monitor(hm: HMONITOR) -> bool {
    view_of_monitor(hm).is_some()
}
/// o espaço que o Dock deste monitor reserva na borda (px)
pub fn reserved_on(hm: HMONITOR) -> i32 {
    match view_of_monitor(hm) {
        Some(v) => {
            let _g = UseView::new(v);
            reserved_height()
        }
        None => 0,
    }
}
pub fn create(hi: HINSTANCE) -> bool {
    read_settings();
    let st = d();
    st.shell_start = now_ft();
    unsafe {
        let _ = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(fg_event), 0, 0, WINEVENT_OUTOFCONTEXT);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellDockFundo"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(icons_proc), hInstance: hi, lpszClassName: w!("ShellDock"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(def_proc), hInstance: hi, lpszClassName: w!("ShellDockDono"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(def_proc), hInstance: hi, lpszClassName: w!("ShellDockArrasto"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(thumb_proc), hInstance: hi, lpszClassName: w!("ShellDockMinimizadas"), ..Default::default() });
        if !create_windows(hi) {
            return false;
        }
        // PR #355: confere os monitores a cada meio segundo (Dock em todos: um Dock por monitor)
        SetTimer(st.icons, TIMER_DISPLAYS, 500, None);
    }
    paint();
    if d().autohide {
        ui::frame_clock(d().icons, WM_DOCKFRAME, true);
    }
    true
}
/// tela: de onde a janela minimizada `h` sai ao voltar pelo gênio (miniatura no Dock, ou ícone do app, ou alvo padrão)
pub fn restore_origin(h: HWND) -> RECT {
    if FUNDO.load(Ordering::Relaxed) == 0 && !EXTRA.get().is_empty() && !h.0.is_null() {
        if let Some(v) = view_of_monitor(unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }) {
            let _g = UseView::new(v);
            return restore_origin(h);
        }
    }
    if let Some(mw) = d().items.iter().find(|x| x.kind == Kind::MinWin && x.win == h).copied() {
        let (sz, top) = (mw.size, d().bg.top + pad_top() + d().tile - mw.size);
        return to_screen_rect(rf(mw.cx - sz / 2.0, top, mw.cx + sz / 2.0, top + sz));
    }
    let ic = app_icon_target(h);
    if ic.right > ic.left {
        return ic;
    }
    minimize_target(h)
}
/// the Dock hidden by a full-screen app does not paint, so `build_items` leaves every icon at 0 until it comes back. When
/// Windows asks for the place before that, the genie ran into the corner of the screen: work the places out here, at rest
/// (the magnification is frozen as it was when the Dock went away)
fn place_hidden_icons() {
    if !d().fullscreen {
        return;
    }
    let mag = std::mem::replace(&mut d().mag_amt, 0.0);
    layout();
    d().mag_amt = mag;
}
/// tela: onde a janela minimizada vai parar (no ícone do app com dock_minimizar_no_icone)
pub fn minimize_target(h: HWND) -> RECT {
    // PR #355: com um Dock em cada monitor, o do monitor da janela
    if FUNDO.load(Ordering::Relaxed) == 0 && !EXTRA.get().is_empty() && !h.0.is_null() {
        if let Some(v) = view_of_monitor(unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }) {
            let _g = UseView::new(v);
            return minimize_target(h);
        }
    }
    place_hidden_icons();
    if d().min_no_icone && !h.0.is_null() {
        let r = app_icon_target(h);
        if r.right > r.left {
            return r;
        }
    }
    if let Some(it) = d().items.iter().find(|it| it.kind == Kind::Trash) {
        let (cx, s, top) = (it.cx - slot() / 2.0, d().tile, d().bg.top + pad_top());
        return to_screen_rect(rf(cx - s / 2.0, top, cx + s / 2.0, top + s));
    }
    RECT::default()
}
/// tela: o ícone do app dono da janela (vazio se não está no Dock)
pub fn app_icon_target(h: HWND) -> RECT {
    // PR #355: com um Dock em cada monitor, o do monitor da janela
    if FUNDO.load(Ordering::Relaxed) == 0 && !EXTRA.get().is_empty() && !h.0.is_null() {
        if let Some(v) = view_of_monitor(unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }) {
            let _g = UseView::new(v);
            return app_icon_target(h);
        }
    }
    if h.0.is_null() {
        return RECT::default();
    }
    let Some(id) = apps::of_window(h).map(|a| a.id.clone()) else { return RECT::default() };
    place_hidden_icons();
    for it in d().items.clone().iter() {
        if it.kind == Kind::App && apps::list().get(it.app as usize).is_some_and(|a| a.id == id) {
            return icon_slot_rect(it);
        }
    }
    RECT::default()
}
/// apps mudaram
pub fn update() {
    each(update_v); // PR #355: em todos os Docks
}

pub fn apps_changed(dirty_icons: &[String]) {
    let views = views();
    for &view in &views {
        let _view = UseView::new(view);
        evict_icons_v(dirty_icons);
        if d().built_once {
            build_items();
        }
    }
    for view in views {
        let _view = UseView::new(view);
        if d().built_once && !d().icons.0.is_null() {
            redraw_updated_v();
        }
    }
}

/// os testes do Dock mexem nas listas globais (apps::list, EXTRA) e o cargo roda os testes em paralelo
#[cfg(test)]
static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
#[test]
fn refresh_rebuilds_all_docks_after_an_app_disappears() {
    let _trava = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let id = "wacos-test:closed-profile-picker";
    apps::list().push(App { id: id.into(), ..Default::default() });
    EXTRA.get().push(Box::new(new_d()));
    each(build_items);
    assert!(d().prev_apps.iter().any(|(app_id, _)| app_id == id));

    let secondary = views()[1];
    {
        let _view = UseView::new(secondary);
        apps::refresh();
    }

    let expected: Vec<_> = apps::list().iter().map(|app| app.id.as_str()).collect();
    assert!(!expected.contains(&id));
    each(|| {
        let actual: Vec<_> = d().prev_apps.iter().map(|(app_id, _)| app_id.as_str()).collect();
        assert_eq!(actual, expected);
    });
}

fn update_v() {
    build_items();
    if d().pulo_mac && !d().icons.0.is_null() && apps::list().iter().any(|a| a.attention_at != 0.0) {
        unsafe { SetTimer(d().icons, TIMER_ATENCAO, 250, None) };
    }
    redraw_updated_v();
}
fn redraw_updated_v() {
    if d().fullscreen {
        if genio::compositor_running() {
            ui::frame_clock(d().icons, WM_DOCKFRAME, true);
        }
        return;
    }
    if anim::now() - d().last_frame >= 100.0 {
        d().last_frame = 0.0;
    }
    if animating() {
        ui::frame_clock(d().icons, WM_DOCKFRAME, true);
    }
    paint_v();
}
/// app em tela cheia na frente: some (as miniaturas das minimizadas também)
/// PR #355: tela cheia no monitor `fm` (ou tela travada): some o Dock daquele monitor
pub fn set_fullscreen_mon(locked: bool, cheios: &[HMONITOR]) {
    each(|| set_fullscreen_v(locked || cheios.contains(&dock_mon())));
}
pub fn set_fullscreen(on: bool) {
    each(|| set_fullscreen_v(on));
}
/// Esvaziar Lixeira (menu da Lixeira no Dock e o do Finder): o alerta do Mac, e só depois a Lixeira é esvaziada, sem a
/// confirmação do Windows
pub fn esvaziar_lixeira() {
    if comum::lixeira::em_andamento() {
        return;
    }
    alertas::confirm(&tr("Tem certeza de que deseja apagar permanentemente os itens da Lixeira?"), &tr("Você não pode desfazer esta ação."), &tr("Esvaziar Lixeira"), Box::new(|| {
        if comum::lixeira::esvaziar(
            || Some(SHERB_NOCONFIRMATION | SHERB_NOSOUND),
            |resultado| shell::na_interface(Box::new(move || fim_lixeira(resultado))),
        ).is_err() {
            fim_lixeira(comum::lixeira::Resultado::Falha);
        }
    }), "");
}
fn fim_lixeira(resultado: comum::lixeira::Resultado) {
    use comum::lixeira::Resultado;
    pedir_lixeira();
    match resultado {
        Resultado::Esvaziada => shell::sound("empty_trash"),
        Resultado::Falha => alertas::informar(&tr("Esvaziar Lixeira"), &tr("Não foi possível concluir a operação."), ""),
        Resultado::SemAcao => (),
    }
}
fn set_fullscreen_v(on: bool) {
    let st = d();
    if st.icons.0.is_null() || on == st.fullscreen {
        return;
    }
    st.fullscreen = on;
    st.last_frame = 0.0;
    unsafe {
        if on {
            // Stop only this monitor's clock. Display discovery must keep running.
            ui::frame_clock(st.icons, WM_DOCKFRAME, genio::compositor_running());
            for timer in [TIMER_HIDECHECK, TIMER_SAIDA, TIMER_NEVE] {
                let _ = KillTimer(st.icons, timer);
            }
            if st.mouse_x >= 0.0 && !st.dragging {
                st.mouse_x = -1.0;
                st.hover = -1;
                crate::neve::dock_solta();
                crate::previa::solta();
            }
            crate::previa::esconde(); // o Dock some na tela cheia: a prévia não fica sozinha (mesmo com o ponteiro nela)
            let _ = ShowWindow(st.icons, SW_HIDE);
            let _ = ShowWindow(st.back, SW_HIDE);
            if !st.thumb_wnd.0.is_null() {
                let _ = ShowWindow(st.thumb_wnd, SW_HIDE);
            }
            return;
        }
        if crate::neve::dock_crescendo() {
            SetTimer(st.icons, TIMER_NEVE, crate::neve::CRESCE_MS, None);
        }
    }
    // Recheck the edge and settle any interrupted animation at the monitor's normal cadence.
    st.cover_at = 0;
    st.win = RECT::default();
    st.last_bg = rf(0.0, 0.0, 0.0, 0.0);
    paint_v();
    ui::frame_clock(st.icons, WM_DOCKFRAME, true);
}
pub fn apply_theme() {
    each(apply_theme_v); // PR #355: em todos os Docks
}
fn apply_theme_v() {
    if d().icons.0.is_null() {
        return;
    }
    if !d().glass {
        ui::acrylic(d().back, if ui::dark() { ACR_DARK } else { ACR_LIGHT });
    }
    d().last_bg = rf(0.0, 0.0, 0.0, 0.0);
    paint();
}
/// Leopard: a pasta Aplicativos (o item do Launchpad, à direita) como Pilha em Grade
pub fn open_apps_stack() {
    if let Some(it) = d().items.iter().find(|it| it.kind == Kind::Launchpad) {
        pilhas::show_apps(to_screen(it.cx, d().bg.top - 4.0));
    }
}
pub fn open_downloads_stack() {
    if let Some(it) = d().items.iter().find(|it| it.kind == Kind::Downloads) {
        pilhas::show(to_screen(it.cx, d().bg.top - 4.0));
    }
}
/// o ponto (tela, px) está no Dock principal ou logo acima dele (com folga para soltar um app arrastado)
fn sobre_dock(p: POINT) -> bool {
    let st = d();
    if st.icons.0.is_null() || st.desligado || st.fullscreen || st.foto.is_some() {
        return false;
    }
    let s = strip();
    if p.x < s.left || p.x >= s.right || p.y < s.top || p.y >= s.bottom {
        return false;
    }
    let q = screen_to_local(p);
    q.y >= st.bg.top - st.tile * 0.5 && q.x >= st.bg.left - slot() && q.x <= st.bg.right + slot()
}
/// um app arrastado do Launchpad (ponto de tela, px; None = saiu ou acabou): por cima do Dock principal, os fixos abrem
/// um espaço onde ele ficaria. Devolve se o ponto está no Dock.
pub fn external_drag(p: Option<POINT>) -> bool {
    let _g = UseView::new(0);
    let st = d();
    let x = match p {
        Some(sp) if sobre_dock(sp) => screen_to_local(sp).x.max(0.0),
        _ => -1.0,
    };
    if x == st.ext_x {
        return x >= 0.0;
    }
    if x < 0.0 {
        st.ext_ate = anim::now() + slot_ms(); // o espaço fecha deslizando
    }
    st.ext_x = x;
    st.last_frame = 0.0;
    ui::frame_clock(st.icons, WM_DOCKFRAME, true);
    paint();
    x >= 0.0
}
/// o app arrastado do Launchpad foi solto em `p` (tela, px): no Dock, devolve onde ele fica fixo (antes do app deste
/// índice em apps::list(); -1 = no fim dos fixos). O espaço aberto fecha de qualquer jeito.
pub fn external_drop(p: POINT) -> Option<i32> {
    let _g = UseView::new(0);
    let st = d();
    let r = if sobre_dock(p) {
        st.ext_x = screen_to_local(p).x.max(0.0);
        layout();
        Some(st.ext_at)
    } else {
        None
    };
    if st.ext_x >= 0.0 {
        st.ext_x = -1.0;
        st.ext_ate = anim::now() + slot_ms();
        st.last_frame = 0.0;
        ui::frame_clock(st.icons, WM_DOCKFRAME, true);
        paint();
    }
    r
}
/// a ampliação começou: o Dock (vidro, ícones e miniaturas) e os menus do Shell vão para o topo da faixa "sempre por
/// cima" só se alguma janela de outro programa estiver acima do Dock e cobrir a faixa dele. Diferente do raise(), as
/// alheias não voltam por cima: enquanto o ponteiro está no Dock, os ícones ampliados precisam ficar visíveis
fn sobe_para_ampliar() {
    let st = d();
    if st.icons.0.is_null() {
        return;
    }
    unsafe {
        let mut faixa = RECT::default();
        let _ = GetWindowRect(st.icons, &mut faixa);
        let eu = comum::windows::Win32::System::Threading::GetCurrentProcessId();
        let mut cobre = false;
        let mut w = GetTopWindow(None).unwrap_or_default();
        while !w.0.is_null() && w != st.icons {
            if IsWindowVisible(w).as_bool() {
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                let mut r = RECT::default();
                let mut x = RECT::default();
                if pid != eu && GetWindowRect(w, &mut r).is_ok() && IntersectRect(&mut x, &r, &faixa).as_bool() && !["tooltips_class32", "#32768"].contains(&shell::class_name(w).as_str()) {
                    cobre = true;
                    break;
                }
            }
            w = GetWindow(w, GW_HWNDNEXT).unwrap_or_default();
        }
        if !cobre {
            return;
        }
        let _ = SetWindowPos(st.back, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = SetWindowPos(st.icons, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        if !st.thumb_wnd.0.is_null() {
            let _ = SetWindowPos(st.thumb_wnd, st.icons, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
    menus_por_cima();
}
fn covers_magnification(area: RECT, window: RECT, class: &str) -> bool {
    !matches!(class, "#32768" | "tooltips_class32" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
        && window.left.max(area.left) < window.right.min(area.right)
        && window.top.max(area.top) < window.bottom.min(area.bottom)
}

fn keep_magnification_visible(st: &D) {
    if !st.magnify || st.mouse_x < 0.0 || st.reveal < 0.5 || st.fullscreen || st.desligado || st.icons.0.is_null() {
        return;
    }
    let area = to_screen_rect(rf(st.bg.left, 0.0, st.bg.right, st.bg.bottom));
    unsafe {
        let mut above = st.icons;
        for _ in 0..256 {
            let Ok(w) = GetWindow(above, GW_HWNDPREV) else { break };
            if w.0.is_null() || w == st.icons {
                break;
            }
            above = w;
            if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || shell::nossa(w) {
                continue;
            }
            let mut r = RECT::default();
            if GetWindowRect(w, &mut r).is_err() || !covers_magnification(area, r, &shell::class_name(w)) {
                continue;
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, 4);
            if cloaked == 0 {
                raise_layers(st);
                break;
            }
        }
    }
}

/// por cima de janelas de tela inteira nossas (Launchpad)
pub fn raise() {
    each(raise_v); // PR #355: em todos os Docks
}
fn raise_v() {
    let st = d();
    if st.icons.0.is_null() {
        return;
    }
    let alheias = shell::alheias_no_topo();
    raise_layers(st);
    shell::devolve_alheias(&alheias);
}
fn raise_layers(st: &D) {
    unsafe {
        let _ = SetWindowPos(st.icons, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let after = if !st.thumb_wnd.0.is_null() && IsWindowVisible(st.thumb_wnd).as_bool() {
            let _ = SetWindowPos(st.thumb_wnd, st.icons, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); // miniaturas acima do vidro
            st.thumb_wnd
        } else {
            st.icons
        };
        let _ = SetWindowPos(st.back, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    menus_por_cima();
}
/// modo foto: o Dock desenhado na tela da foto (tela: px; escala), com o mouse opcional sobre um app (etiqueta e
/// ampliação)
pub fn foto(tela: RECT, escala: f32, mouse_no_app: Option<usize>) {
    d().foto = Some((tela, escala));
    read_settings();
    if d().desligado {
        return; // Dock desligado (ou o System 1 sem Dock): a foto fica sem ele, como a tela
    }
    if d().autohide && mouse_no_app.is_none() {
        d().reveal = 0.0; // ocultar ligado: a foto mostra o Dock escondido (e a barrinha da borda)
    }
    d().tf_label = Some(ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER));
    build_items();
    layout();
    if let Some(n) = mouse_no_app {
        if let Some(i) = d().items.iter().position(|it| it.kind == Kind::App && it.app as usize == n) {
            d().hover = i as i32;
            d().mouse_x = d().items[i].cx;
            d().last_mouse_x = d().mouse_x;
            d().mag_amt = 1.0;
            d().mag_spring.snap(1.0);
            layout();
        }
    }
    paint();
}

#[cfg(test)]
#[test]
fn label_of_an_app_index_outside_the_list_is_empty() {
    let _trava = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let fora = apps::list().len() as i32 + 5;
    assert_eq!(label(&It::new(Kind::App, fora)), "");
    assert_eq!(label(&It::new(Kind::App, -1)), "");
    assert_eq!(label(&It::new(Kind::MinWin, fora)), "");
}

#[cfg(test)]
mod dock_physics_tests {
    use super::*;

    #[test]
    fn hidden_dock_still_knows_where_its_icons_are() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut view = new_d();
        let _view = UseView::new(&mut view as *mut D as usize);
        view.min_no_icone = false;
        build_items();
        layout();
        let place = |r: RECT| (r.left, r.top, r.right, r.bottom);
        let shown = place(minimize_target(HWND::default()));
        // a full-screen app hides the Dock while the pointer magnifies it, and then the list of apps changes
        view.fullscreen = true;
        view.magnify = true;
        view.mag_amt = 1.0;
        view.last_mouse_x = view.items[0].cx;
        update_v();
        assert!(view.items.iter().all(|it| it.cx == 0.0));
        assert_eq!(place(minimize_target(HWND::default())), shown);
        assert_eq!(view.mag_amt, 1.0);
    }

    #[test]
    fn fullscreen_dock_ignores_a_frame_already_in_the_queue() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut view = new_d();
        let _view = UseView::new(&mut view as *mut D as usize);
        view.fullscreen = true;
        view.autohide = true;
        view.mag_amt = 0.5;
        let before = view.reveal;
        unsafe {
            icons_proc_v(HWND::default(), WM_DOCKFRAME, WPARAM(0), LPARAM(0));
        }
        assert_eq!(view.last_frame, 0.0);
        assert_eq!(view.reveal, before);
        assert_eq!(view.mag_amt, 0.5);
    }

    #[test]
    fn magnification_detects_overlap_above_the_glass() {
        let area = RECT { left: 315, top: 873, right: 1605, bottom: 1074 };
        let app = RECT { left: 0, top: 30, right: 1920, bottom: 985 };
        assert!(covers_magnification(area, app, "Chrome_WidgetWin_1"));
        assert!(!covers_magnification(area, RECT { bottom: area.top, ..app }, "App"));
        assert!(!covers_magnification(area, RECT { left: area.right, ..app }, "App"));
        for class in ["#32768", "tooltips_class32", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
            assert!(!covers_magnification(area, app, class));
        }
    }

    #[test]
    fn magnification_handles_side_docks_on_negative_monitors() {
        let area = RECT { left: -240, top: 220, right: 0, bottom: 880 };
        let app = RECT { left: -1920, top: 0, right: -92, bottom: 1080 };
        assert!(covers_magnification(area, app, "App"));
        assert!(!covers_magnification(area, RECT { top: 881, ..app }, "App"));
    }

    #[test]
    fn end_of_hop_lands_cleanly_at_ground() {
        let orig = 1000.0;
        let period = 620.0;
        assert!((bounce_end_of_hop(orig, 1000.0, period) - 1620.0).abs() < 1e-6);
        assert!((bounce_end_of_hop(orig, 1310.0, period) - 1620.0).abs() < 1e-6);
        assert!((bounce_end_of_hop(orig, 1625.0, period) - 2240.0).abs() < 1e-6);
    }

    #[test]
    fn mag_falloff_boundaries_and_symmetry() {
        assert!((mag_falloff(0.0) - 1.0).abs() < 1e-6);
        assert!(mag_falloff(1.0).abs() < 1e-6);
        assert!(mag_falloff(1.5).abs() < 1e-6);
        assert!((mag_falloff(-0.4) - mag_falloff(0.4)).abs() < 1e-6);
    }

    #[test]
    fn mag_integral_matches_numerical_antiderivative() {
        let h = 1e-4f32;
        for i in -12..=12 {
            let u = i as f32 * 0.1;
            let deriv = (mag_integral(u + h) - mag_integral(u - h)) / (2.0 * h);
            let expected = mag_falloff(u);
            assert!((deriv - expected).abs() < 1e-3, "u={u}: {deriv} vs {expected}");
        }
    }

    #[test]
    fn classic_mag_curve_matches_cos_squared_when_physics_off() {
        assert!((mag_curve_with(0.0, false) - 1.0).abs() < 1e-6);
        assert!((mag_curve_with(0.5, false) - 0.5).abs() < 1e-6);
        assert!(mag_curve_with(1.0, false).abs() < 1e-6);
        assert!(mag_curve_with(1.5, false).abs() < 1e-6);
        assert!((mag_curve_with(-0.3, false) - mag_curve_with(0.3, false)).abs() < 1e-6);
        assert!((mag_curve_with(0.25, true) - mag_falloff(0.25)).abs() < 1e-6);
    }

    const BOUNCE_CURVES: [BounceCurve; 2] = [BounceCurve::Classic, BounceCurve::Liquid];

    #[test]
    fn bounce_hop_never_wraps_negative_elapsed_time() {
        for curve in BOUNCE_CURVES {
            assert_eq!(bounce_hop(-15.0, hop_ms(), curve), 0.0);
            assert_eq!(bounce_hop(0.0, hop_ms(), curve), 0.0);
            assert_eq!(bounce_hop(hop_ms(), hop_ms(), curve), 0.0);
        }
        let midpoint = hop_ms() * 0.5;
        assert!((bounce_hop(midpoint, hop_ms(), BounceCurve::Classic) - 1.0).abs() < 1e-6);
        let early = bounce_hop(hop_ms() * 0.25, hop_ms(), BounceCurve::Liquid);
        let mid = bounce_hop(midpoint, hop_ms(), BounceCurve::Liquid);
        assert!(0.0 < mid && mid < early && early <= 1.0);
    }

    #[test]
    fn attention_bounce_stays_active_until_final_landing_and_lands_at_zero() {
        for curve in BOUNCE_CURVES {
            let options = BounceOptions { launch_anim: true, pulo_mac: false, curve };
            let app = App { id: "app:chat".into(), attention_at: 1000.0, ..Default::default() };
            let mut tail = HashMap::new();
            let mut nudge = HashMap::new();

            let landed = app.attention_at + (3.0 * hop_ms());
            let falling = landed - 60.0;
            let near_landing = landed - 5.0;
            let mut previous = f32::NEG_INFINITY;
            for now in [falling, near_landing] {
                assert!(bounce_animating_at(std::slice::from_ref(&app), now, true, false, &tail, &nudge), "{curve:?}");
                let offset = bounce_offset_with(&app, now, 54.0, options, &mut tail, &mut nudge);
                assert!(previous < offset && offset < 0.0, "{curve:?}: offset {offset} at {now}");
                previous = offset;
            }

            assert!(!bounce_animating_at(std::slice::from_ref(&app), landed, true, false, &tail, &nudge), "{curve:?}");
            assert_eq!(bounce_offset_with(&app, landed, 54.0, options, &mut tail, &mut nudge), 0.0, "{curve:?}");
            assert!(tail.is_empty(), "{curve:?}");
        }
    }

    #[test]
    fn launch_bounce_cleared_mid_hop_finishes_smoothly_to_ground() {
        for curve in BOUNCE_CURVES {
            let options = BounceOptions { launch_anim: true, pulo_mac: false, curve };
            let started = 500.0;
            let mut app = App { id: "app:launch".into(), launched_at: started, ..Default::default() };
            let mut tail = HashMap::new();
            let mut nudge = HashMap::new();

            let midpoint = started + hop_ms() * 0.5;
            let before = bounce_offset_with(&app, midpoint, 54.0, options, &mut tail, &mut nudge);
            match curve {
                BounceCurve::Classic => assert!((before + 27.0).abs() < 1e-4, "classic offset {before}"),
                BounceCurve::Liquid => assert!((-27.0..0.0).contains(&before), "liquid offset {before}"),
            }

            app.launched_at = 0.0;
            assert_eq!(bounce_offset_with(&app, midpoint, 54.0, options, &mut tail, &mut nudge), before, "{curve:?}");
            let falling = started + hop_ms() * 0.75;
            assert!(bounce_animating_at(std::slice::from_ref(&app), falling, true, false, &tail, &nudge), "{curve:?}");
            let offset = bounce_offset_with(&app, falling, 54.0, options, &mut tail, &mut nudge);
            assert!(before < offset && offset < 0.0, "{curve:?}: offset {offset}");

            let landed = started + hop_ms();
            assert!(!bounce_animating_at(std::slice::from_ref(&app), landed, true, false, &tail, &nudge), "{curve:?}");
            assert_eq!(bounce_offset_with(&app, landed, 54.0, options, &mut tail, &mut nudge), 0.0, "{curve:?}");
            assert!(tail.is_empty(), "{curve:?}");
        }
    }

    #[test]
    fn title_badge_parses_parenthesized_counts_without_allocating() {
        assert_eq!(title_badge("(3) Discord"), 3);
        assert_eq!(title_badge("(42) Inbox"), 42);
        assert_eq!(title_badge("() Empty"), 0);
        assert_eq!(title_badge("(abc) Text"), 0);
        assert_eq!(title_badge("(12345) TooLong"), 0);
        assert_eq!(title_badge("Normal Window"), 0);
    }

    #[test]
    fn evict_icons_only_removes_targeted_app_entries() {
        let _trava = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let st = d();
        st.bmps.insert("padrao:app:keep".into(), None);
        st.bmps.insert("proprio:app:keep".into(), None);
        st.bmps.insert("padrao:app:changed".into(), None);
        st.bmps.insert("proprio:app:changed".into(), None);
        st.custom_icon.insert("app:keep".into(), false);
        st.custom_icon.insert("app:changed".into(), false);

        evict_icons_v(&["app:changed".into()]);

        assert!(st.bmps.contains_key("padrao:app:keep"));
        assert!(st.bmps.contains_key("proprio:app:keep"));
        assert!(!st.bmps.contains_key("padrao:app:changed"));
        assert!(!st.bmps.contains_key("proprio:app:changed"));
        assert!(st.custom_icon.contains_key("app:keep"));
        assert!(!st.custom_icon.contains_key("app:changed"));
    }

    #[test]
    fn eh_dock_recognizes_primary_and_secondary_dock_windows() {
        let _trava = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let prev_primary = primary().icons;
        let prev_extra = EXTRA.get().len();
        let h_prim = HWND(0x1111 as *mut c_void);
        let h_sec = HWND(0x2222 as *mut c_void);
        let h_sec_back = HWND(0x2223 as *mut c_void);
        let h_other = HWND(0x3333 as *mut c_void);
        primary().icons = h_prim;
        let mut sec = new_d();
        sec.icons = h_sec;
        sec.back = h_sec_back;
        EXTRA.get().push(Box::new(sec));

        assert!(eh_dock(h_prim));
        assert!(eh_dock(h_sec));
        assert!(eh_dock(h_sec_back));
        assert!(!eh_dock(h_other));
        assert!(!eh_dock(HWND::default()));

        EXTRA.get().truncate(prev_extra);
        primary().icons = prev_primary;
    }
}

#[cfg(test)]
mod mola_tests {
    use super::*;
    #[test]
    fn opens_once_after_holding_still() {
        let (a, s) = mola_passo((-1, 0), 3, 1000);
        assert!(!a);
        let (a, s) = mola_passo(s, 3, 1000 + MOLA_MS - 1);
        assert!(!a);
        let (a, s) = mola_passo(s, 3, 1000 + MOLA_MS);
        assert!(a);
        let (a, s) = mola_passo(s, 3, 9000);
        assert!(!a, "once per hover");
        // outro app recomeça a contagem; sair também
        let (a, s) = mola_passo(s, 4, 9100);
        assert!(!a);
        assert!(mola_passo(s, 4, 9100 + MOLA_MS).0);
        assert_eq!(mola_passo(s, -1, 9200), (false, (-1, 0)));
    }
    #[test]
    fn survives_tick_count_wrap() {
        let (_, s) = mola_passo((-1, 0), 1, u32::MAX - 100);
        assert!(!mola_passo(s, 1, 50).0);
        assert!(mola_passo(s, 1, MOLA_MS).0);
    }
}

#[cfg(test)]
mod dock_apple_curves_tests {
    use super::*;

    /// the glass window stays put while the bar grows inside it (it used to move on every frame of the magnification)
    #[test]
    fn glass_window_does_not_move_while_the_bar_grows() {
        let faixa = RECT { left: 0, top: 800, right: 1920, bottom: 1080 };
        let parado = janela_do_vidro(RECT { left: 560, top: 1000, right: 1360, bottom: 1070 }, faixa, 41, false);
        for d in 0..300 {
            let barra = RECT { left: 560 - d, top: 1000, right: 1360 + d, bottom: 1070 };
            let j = janela_do_vidro(barra, faixa, 41, false);
            assert_eq!(j, parado);
            // the bar drawn in the window lands where the bar is on the screen
            let exato = barra.left as f32 + 0.4;
            assert!((j.left as f32 + inicio_da_barra(exato, barra.left, j.left, true) - exato).abs() < 0.001);
            assert_eq!(j.left as f32 + inicio_da_barra(exato, barra.left, j.left, false), barra.left as f32);
        }
        // on the side of the screen it is the height that stays; sliding away still moves the window
        let lado = RECT { left: 1700, top: 30, right: 1920, bottom: 1080 };
        let a = janela_do_vidro(RECT { left: 1840, top: 300, right: 1910, bottom: 800 }, lado, 41, true);
        let b = janela_do_vidro(RECT { left: 1840, top: 200, right: 1910, bottom: 900 }, lado, 41, true);
        assert_eq!(a, b);
        assert_eq!((a.top, a.bottom, a.left), (30, 1080, 1799));
    }

    /// apertar um ícone ampliado (52 -> 128) não estica a barra até o alto dele
    #[test]
    fn pressing_a_magnified_icon_keeps_the_bar_inside_its_margin() {
        use comum::liquido::{uniao, Entrada, Toque, V2};
        let (tile, size, pad) = (52.0, 128.0, 52.0 * 0.156);
        let bg = rf(0.0, 200.0, 700.0, 200.0 + tile * 1.304);
        let rect = area_do_toque(bg, pad, tile, 300.0, size);
        let p = V2 { x: 300.0, y: 180.0 };
        let mut t = Toque::default();
        let mut alto = bg.top;
        for i in 0..120 {
            let e = Entrada { rect, held: i < 60, hovered: true, pressed: i == 0, pointer: Some(p), press_origin: p };
            alto = alto.min(uniao(bg, t.update(&e, 1.0, 1.0 / 120.0).rect).top);
        }
        assert!(bg.top - alto < 10.0, "a barra subiu {} pt", bg.top - alto);
    }

    #[test]
    fn mag_falloff_curve_matches_classic_and_mac_shapes() {
        assert!((mag_falloff_curve(0.0, 3.0, false) - 1.0).abs() < 1e-6);
        assert!((mag_falloff_curve(0.0, 3.0, true) - 1.0).abs() < 1e-6);
        assert_eq!(mag_falloff_curve(3.0, 3.0, false), 0.0);
        assert_eq!(mag_falloff_curve(4.0, 3.0, true), 0.0);

        let mid_classic = mag_falloff_curve(1.5, 3.0, false);
        let mid_mac = mag_falloff_curve(1.5, 3.0, true);
        assert!((mid_classic - 0.5).abs() < 1e-6);
        assert!((mid_mac - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
    }

    #[test]
    fn pulo_mac_fase_schedules_initial_burst_pause_and_minute_repeats() {
        assert_eq!(pulo_mac_fase(-1.0), None);
        assert_eq!(pulo_mac_fase(0.0), Some(0.0));
        assert_eq!(pulo_mac_fase(59_000.0), Some(59_000.0));
        assert_eq!(pulo_mac_fase(61_000.0), None);
        assert_eq!(pulo_mac_fase(119_999.0), None);
        assert_eq!(pulo_mac_fase(120_000.0), Some(0.0));
        assert_eq!(pulo_mac_fase(122_000.0), Some(2_000.0));
        assert_eq!(pulo_mac_fase(124_000.0), None);
        assert_eq!(pulo_mac_fase(180_500.0), Some(500.0));
    }

    #[test]
    fn icon_tentou_clears_per_id_and_globally() {
        let id = "__dock_tentou_test__".to_string();
        let other = "__dock_tentou_other__".to_string();
        {
            let mut t = ICON_TENTOU.lock().unwrap_or_else(|e| e.into_inner());
            t.push((id.clone(), 128));
            t.push((other.clone(), 128));
        }
        ICON_TENTOU.lock().unwrap_or_else(|e| e.into_inner()).retain(|(x, _)| x != &id);
        {
            let t = ICON_TENTOU.lock().unwrap_or_else(|e| e.into_inner());
            assert!(!t.iter().any(|(x, _)| x == &id));
            assert!(t.iter().any(|(x, _)| x == &other));
        }
        ICON_TENTOU.lock().unwrap_or_else(|e| e.into_inner()).retain(|(x, _)| x != &other);
    }
}
