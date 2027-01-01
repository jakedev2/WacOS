//! central.cpp: a Central de Controle. Sequoia: painel de vidro com Wi-Fi/Bluetooth/AirDrop, Foco, Organizador Visual,
//! Espelhar Tela, Tela, Som e Tocando Agora. Tahoe/Golden Gate: sem painel, cada módulo é uma peça de vidro numa grade
//! de 4 colunas (cc_layout), com "Editar Controles" (o "−", arrastar e a galeria ao lado) e os módulos que se
//! expandem no lugar (Wi-Fi, Bluetooth, Foco, Tela, Som). Leopard: um menu branco do 10.5 com botões em gel.
#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use comum::ctxmenu::{self, Item as MItem};
use comum::liquido::{self, Corner, Material, Vidro, V2};
use comum::windows::core::*;
use comum::windows::Devices::Radios::{Radio, RadioKind, RadioState};
use comum::windows::Foundation::Numerics::{Matrix3x2, Vector2, Vector3};
use comum::windows::Foundation::TypedEventHandler;
use comum::windows::Media::Control::*;
use comum::windows::Win32::Devices::Bluetooth::*;
use comum::windows::Win32::Devices::Display::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::NetworkManagement::WiFi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::SystemInformation::{GetTickCount, GetTickCount64};
use comum::windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use comum::windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;
use comum::windows::Win32::System::Wmi::*;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::UI::Color;
use comum::windows::UI::Composition::Desktop::DesktopWindowTarget;
use comum::windows::UI::Composition::*;
use comum::*;

use crate::missioncontrol;
use crate::bloqueio;
use crate::palco;
use crate::mesa;
use crate::ilha;
use crate::launchpad;
use crate::spotlight;
use crate::{anim, apps, backdrop, liquid, log, menubar, shell, ui, vidro};

const PW: f32 = 320.0;
const M: f32 = 10.0;
const G: f32 = 10.0;
const COL: f32 = (PW - 2.0 * M - G) / 2.0;
const CONN_H: f32 = 140.0;
const BLOCK: f32 = 64.0;
const EDIT: f32 = 40.0;
const RADIUS: f32 = 18.0;
const TILE_R: f32 = 12.0;
const WM_CC_FRAME: u32 = WM_APP + 70;
const WM_CC_UPDATE: u32 = WM_APP + 71;
const WM_VEIL_CLICK: u32 = WM_APP + 72;
const T_POLL: usize = 1;
const T_BT_CHANGE: usize = 2;
const BT_POLL_OPEN_MS: u64 = 3000;
const BT_CHANGE_DEBOUNCE_MS: u32 = 350;
const BT_CHANGE_CONFIRM_MS: u32 = 1500;
const DBT_DEVNODES_CHANGED: usize = 0x0007;
const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
// Tahoe (guia macOS26-Theme-Reference, seção 40): 4 colunas de 64 com 12 entre elas
const T_W: f32 = 308.0;
const T_M: f32 = 8.0;
const T_G: f32 = 12.0;
const T_CAP: f32 = 64.0;
const T_BAR: f32 = 64.0;
const T_EDIT: f32 = 24.0;
/// do fim do Som ao "Editar Controles": 16 pt (macOS 26: Som termina em 486 e o botão começa em 502)
const T_EDIT_GAP: f32 = 16.0;
const T_CELL: f32 = (T_W - 2.0 * T_M - 3.0 * T_G) / 4.0;
const EDIT_ROWS: i32 = 2;
// botão do slider (seção 30): 20 × 16 em repouso; apertado cresce para 25 × 20 e vira vidro
const KN_W: f32 = 20.0;
const KN_H: f32 = 16.0;
const KN_LENS: f32 = 1.25;
const DET_TOP: f32 = 44.0;
const DET_ROW: f32 = 32.0;
const DET_SEP: f32 = 11.0;
const DET_LINK: f32 = 22.0;
const DET_HEAD: f32 = 16.0;
const PUSH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications";
const CDP: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CDP";

#[derive(Clone, Copy, PartialEq, Debug)]
enum HitId {
    WifiBtn,
    Wifi,
    BtBtn,
    Bt,
    Airdrop,
    Focus,
    Mission,
    Stage,
    Mirror,
    Display,
    Bright,
    Sound,
    Volume,
    Output,
    Play,
    Next,
    /// PR #186 (issue #184): o botão Anterior do Tocando Agora só era desenhado
    Prev,
    Edit,
    Dark,
    Shot,
    Remove,
    Extra,
    FocusText,
    DetPanel,
    DetSwitch,
    DetRow,
    DetSet,
    Night,
    /// o controle de brilho de uma tela (arg = índice em MONS), com cc_brilho_por_monitor
    BrightMon,
}
#[derive(Clone, Copy)]
struct Hit {
    id: HitId,
    r: RectF,
    arg: i32,
}
#[derive(Clone, Default)]
struct State {
    /// Wi-Fi, Bluetooth: 1 ligado, 0 desligado, -1 não existe, -2 carregando
    radio: [i32; 2],
    ssid: String,
    volume: f32,
    mute: bool,
    /// -1: o monitor não aceita (DDC/CI)
    bright: f32,
    focus: bool,
    airdrop: i32,
    title: String,
    artist: String,
    playing: bool,
    has_media: bool,
    art: Vec<u8>,
    art_w: u32,
    art_h: u32,
    art_new: bool,
}
static ST_MX: Mutex<Option<State>> = Mutex::new(None);
fn with_st<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = ST_MX.lock().unwrap();
    f(g.get_or_insert_with(|| State { radio: [-2, -2], bright: -1.0, ..Default::default() }))
}
fn snapshot() -> State {
    with_st(|s| {
        // a capa (centenas de KB) só vai junto quando é nova: era copiada a cada quadro da animação
        let art = std::mem::take(&mut s.art);
        let mut c = s.clone();
        if s.art_new {
            c.art = art.clone();
        }
        s.art = art;
        s.art_new = false;
        c
    })
}
// ---- os controles do Tahoe: círculo 1×1, cápsula 2×1, Tocando Agora 2×2, Tela/Som 4×1
struct Ctl {
    id: &'static str,
    name: &'static str,
    cat: &'static str,
    w: i32,
    h: i32,
    sym: &'static str,
    fb: u16,
}
static CTLS: &[Ctl] = &[
    Ctl { id: "wifi", name: "Wi‑Fi", cat: "Conectividade", w: 2, h: 1, sym: "wifi", fb: 0xE701 },
    Ctl { id: "tocando", name: "Tocando Agora", cat: "Tocando Agora", w: 2, h: 2, sym: "play.fill", fb: 0xE768 },
    Ctl { id: "bluetooth", name: "Bluetooth", cat: "Conectividade", w: 2, h: 1, sym: "proprio.bluetooth", fb: 0xE702 },
    Ctl { id: "airdrop", name: "AirDrop", cat: "Conectividade", w: 2, h: 1, sym: "proprio.airdrop", fb: 0xE72D },
    // os mesmos controles no tamanho pequeno (um círculo de 1×1), como o Mac deixa escolher ao editar (pedido do
    // broco no Discord: "bluetooth and airdrop should also be circles"). O padrão continua a cápsula, igual às
    // capturas do macOS 26/27; quem quiser o círculo troca em Editar Controles
    Ctl { id: "wifi_p", name: "Wi‑Fi", cat: "Conectividade", w: 1, h: 1, sym: "wifi", fb: 0xE701 },
    Ctl { id: "bluetooth_p", name: "Bluetooth", cat: "Conectividade", w: 1, h: 1, sym: "proprio.bluetooth", fb: 0xE702 },
    Ctl { id: "airdrop_p", name: "AirDrop", cat: "Conectividade", w: 1, h: 1, sym: "proprio.airdrop", fb: 0xE72D },
    Ctl { id: "foco_p", name: "Foco", cat: "Foco", w: 1, h: 1, sym: "moon.fill", fb: 0xE708 },
    Ctl { id: "mission", name: "Mission Control", cat: "Mesa e Finder", w: 1, h: 1, sym: "rectangle.3.group", fb: 0xE7C4 },
    Ctl { id: "organizador", name: "Organizador Visual", cat: "Mesa e Finder", w: 1, h: 1, sym: "proprio.organizador", fb: 0xE7C4 },
    Ctl { id: "espelhar", name: "Espelhar Tela", cat: "Tela e Brilho", w: 1, h: 1, sym: "rectangle.on.rectangle", fb: 0xEC15 },
    Ctl { id: "escuro", name: "Modo Escuro", cat: "Tela e Brilho", w: 1, h: 1, sym: "proprio.aparencia", fb: 0xE793 },
    Ctl { id: "captura", name: "Captura de Tela", cat: "Captura de Tela", w: 1, h: 1, sym: "proprio.captura", fb: 0xE722 },
    Ctl { id: "foco", name: "Foco", cat: "Foco", w: 2, h: 1, sym: "moon.fill", fb: 0xE708 },
    Ctl { id: "tela", name: "Tela", cat: "Tela e Brilho", w: 4, h: 1, sym: "sun.max", fb: 0xE706 },
    Ctl { id: "som", name: "Som", cat: "Sons", w: 4, h: 1, sym: "speaker.wave.3.fill", fb: 0xE767 },
    Ctl { id: "calculadora", name: "Calculadora", cat: "Utilitários", w: 1, h: 1, sym: "proprio.calculadora", fb: 0xE8EF },
    Ctl { id: "bloquear", name: "Bloquear Tela", cat: "Tela Bloqueada", w: 1, h: 1, sym: "lock.fill", fb: 0xE72E },
    Ctl { id: "mesa", name: "Mostrar Mesa", cat: "Mesa e Finder", w: 1, h: 1, sym: "menubar.dock.rectangle", fb: 0xE7F4 },
    Ctl { id: "launchpad", name: "Apps", cat: "Mesa e Finder", w: 1, h: 1, sym: "square.grid.3x3.fill", fb: 0xF0E2 },
    Ctl { id: "spotlight", name: "Spotlight", cat: "Mesa e Finder", w: 1, h: 1, sym: "magnifyingglass", fb: 0xE721 },
    Ctl { id: "monitor", name: "Monitor de Atividade", cat: "Utilitários", w: 1, h: 1, sym: "waveform.path.ecg", fb: 0xE9D9 },
    Ctl { id: "terminal", name: "Terminal", cat: "Utilitários", w: 1, h: 1, sym: "terminal", fb: 0xE756 },
    Ctl { id: "lupa", name: "Lupa", cat: "Acessibilidade", w: 1, h: 1, sym: "plus.magnifyingglass", fb: 0xE71E },
    Ctl { id: "teclado", name: "Teclado na Tela", cat: "Teclados", w: 1, h: 1, sym: "keyboard", fb: 0xE765 },
    Ctl { id: "teclado_toque", name: "Teclado de Toque", cat: "Teclados", w: 1, h: 1, sym: "keyboard.fill", fb: 0xE765 },
    Ctl { id: "alarme", name: "Alarme", cat: "Relógio", w: 1, h: 1, sym: "alarm", fb: 0xEA8F },
    Ctl { id: "cronometro", name: "Cronômetro", cat: "Relógio", w: 1, h: 1, sym: "stopwatch", fb: 0xE916 },
    Ctl { id: "temporizador", name: "Temporizador", cat: "Relógio", w: 1, h: 1, sym: "timer", fb: 0xE823 },
    Ctl { id: "luznoturna", name: "Night Shift", cat: "Tela e Brilho", w: 1, h: 1, sym: "sun.max", fb: 0xE706 },
    Ctl { id: "hdr", name: "HDR", cat: "Tela e Brilho", w: 1, h: 1, sym: "sparkles", fb: 0xE7F8 },
    Ctl { id: "ajustestela", name: "Ajustes de Tela", cat: "Tela e Brilho", w: 1, h: 1, sym: "display", fb: 0xE7F8 },
    Ctl { id: "bateria", name: "Modo de Baixo Consumo", cat: "Bateria", w: 1, h: 1, sym: "battery.25", fb: 0xE850 },
];
fn find_ctl(id: &str) -> Option<&'static Ctl> {
    CTLS.iter().find(|c| c.id == id)
}
const DEFAULT_LAYOUT: &str = "wifi|tocando|bluetooth|airdrop|organizador|espelhar|escuro|captura|foco|tela|som";
#[derive(Clone, Copy, PartialEq)]
enum Det {
    Wifi = 0,
    Bt = 1,
    Foco = 2,
    Tela = 3,
    Som = 4,
    /// o Espelhamento de Tela (espelhar.rs): em todos os temas, também no Sequoia e no Leopard
    Espelhar = 5,
}
#[derive(Clone)]
pub(crate) struct Out {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) def: bool,
}
#[derive(Clone, Copy)]
struct Slot {
    c: &'static Ctl,
    r: RectF,
    idx: usize,
}
struct C {
    wnd: HWND,
    back: HWND,
    s: ui::GpuSurface,
    open: bool,
    glass: bool,
    menu: bool,
    open_at: f64,
    closed_at: u32,
    closing: bool,
    close_at: f64,
    tf_bold: Option<IDWriteTextFormat>,
    tf_small: Option<IDWriteTextFormat>,
    tf_tile: Option<IDWriteTextFormat>,
    tf_glyph: Option<IDWriteTextFormat>,
    art: Option<ID2D1Bitmap>,
    hits: Vec<Hit>,
    drag: Option<HitId>,
    drag_track: RectF,
    k_press: [f32; 2],
    k_stretch: [f32; 2],
    k_last_x: [f32; 2],
    k_hover: [f32; 2],
    hover: Ponto,
    k_frame: f64,
    preview: Vec<String>,
    drag_id: String,
    drag_pt: Ponto,
    drag_active: bool,
    editing: bool,
    detail: Option<Det>,
    detail_at: f64,
    detail_from: RectF,
    nets: Vec<crate::wifi_barra::WifiNet>,
    bts: Vec<BtDevice>,
    det_outs: Vec<Out>,
    luz: vidro::LuzSegue,
    luz_at: f64,
    press: Ponto,
    press_at: f64,
    release_at: f64,
    pressed_r: RectF,
    press_idx: i32,
    down_pt: Ponto,
    /// modo foto: onde a Central estaria (px de tela)
    foto: Option<(f32, f32)>,
    /// "Animações líquidas" (comum::liquido): o toque, os botões dos sliders e o claro/escuro conforme o fundo
    liq: Liq,
    /// Sequoia/Leopard: o Espelhamento de Tela entrando no lugar da grade (mola do comum::liquido, 0 → 1)
    esp: liquido::Spring,
    esp_rel: liquido::Relogio,
    esp_movendo: bool,
}
/// o estado das interações do rust-glass na Central (Tahoe/Golden Gate com vidro real)
#[derive(Default)]
struct Liq {
    toque: liquido::Toque,
    /// o bloco que o toque segue (em repouso)
    toque_r: RectF,
    rel: liquido::Relogio,
    dt: f32,
    /// o botão desceu e o quadro ainda não viu
    desceu: bool,
    thumbs: [liquido::Thumb; 2],
    pegas: [liquido::Pegada; 2],
    /// o claro/escuro de cada bloco (na ordem em que são desenhados), medido atrás dele
    adapta: [liquido::Adapta; 32],
    /// 0 = vidro claro com texto escuro, 1 = vidro escuro com texto claro (medido atrás dos blocos)
    escuro: f32,
    movendo: bool,
    /// o módulo aberto (Wi-Fi, Som...) crescendo do bloco de origem (popup do rust-glass: SpringRect)
    det: liquido::Surgir,
}
static CS: Global<Option<C>> = Global::new(None);
fn c() -> &'static mut C {
    CS.get().get_or_insert_with(|| C {
        wnd: HWND::default(),
        back: HWND::default(),
        s: ui::GpuSurface::default(),
        open: false,
        glass: false,
        menu: false,
        open_at: 0.0,
        closed_at: 0,
        closing: false,
        close_at: 0.0,
        tf_bold: None,
        tf_small: None,
        tf_tile: None,
        tf_glyph: None,
        art: None,
        hits: Vec::new(),
        drag: None,
        drag_track: rf(0.0, 0.0, 0.0, 0.0),
        k_press: [0.0; 2],
        k_stretch: [0.0; 2],
        k_last_x: [-1.0; 2],
        k_hover: [0.0; 2],
        hover: pt(-1.0, -1.0),
        k_frame: 0.0,
        preview: Vec::new(),
        drag_id: String::new(),
        drag_pt: pt(0.0, 0.0),
        drag_active: false,
        editing: false,
        detail: None,
        detail_at: 0.0,
        detail_from: rf(0.0, 0.0, 0.0, 0.0),
        nets: Vec::new(),
        bts: Vec::new(),
        det_outs: Vec::new(),
        luz: vidro::LuzSegue::default(),
        luz_at: 0.0,
        press: pt(-1.0, -1.0),
        press_at: 0.0,
        release_at: 0.0,
        pressed_r: rf(0.0, 0.0, 0.0, 0.0),
        press_idx: -1,
        down_pt: pt(0.0, 0.0),
        foto: None,
        liq: Liq { escuro: 1.0, ..Default::default() },
        esp: liquido::Spring::new(1.0),
        esp_rel: liquido::Relogio::default(),
        esp_movendo: false,
    })
}
fn tahoe() -> bool {
    liquid::on()
}
/// a Central desenhada pelo shader do rust-glass ("Animações líquidas" com o vidro real). Num monitor sem o vidro real
/// o shader não desenha nada e os controles deslizantes ficavam sem o trilho (issue #1098): lá vale o desenho comum
fn liq_on() -> bool {
    comum::liquido::ligado() && !liquid::leopard() && backdrop::real_em(c().wnd) && c().foto.is_none() && !comum::liquido_gpu::falhou()
}
fn sc() -> f32 {
    if c().foto.is_some() {
        return ui::foto_scale();
    }
    ui::scale(c().wnd)
}
fn inside(r: &RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn step_knobs() -> bool {
    let st = c();
    let now = anim::now();
    let dt = (now - st.k_frame).clamp(1.0, 50.0) as f32;
    st.k_frame = now;
    let mut moving = false;
    for i in 0..2 {
        let id = if i == 0 { HitId::Bright } else { HitId::Volume };
        let em = st.hits.iter().any(|h| h.id == id && st.hover.x >= h.r.left - 6.0 && st.hover.x <= h.r.right + 6.0 && st.hover.y >= h.r.top - 10.0 && st.hover.y <= h.r.bottom + 10.0);
        let hv = if em || st.drag == Some(id) { 1.0 } else { 0.0 };
        st.k_hover[i] += (hv - st.k_hover[i]) * (1.0 - (-dt / if hv > 0.0 { 70.0 } else { 110.0 }).exp());
        if (hv - st.k_hover[i]).abs() < 0.004 {
            st.k_hover[i] = hv;
        }
        moving |= st.k_hover[i] != hv;
        let target = if st.drag == Some(id) { 1.0 } else { 0.0 };
        st.k_press[i] += (target - st.k_press[i]) * (1.0 - (-dt / if target > 0.0 { 55.0 } else { 80.0 }).exp());
        if (target - st.k_press[i]).abs() < 0.004 {
            st.k_press[i] = target;
        }
        st.k_stretch[i] *= (-dt / 90.0).exp();
        if st.k_stretch[i] < 0.003 {
            st.k_stretch[i] = 0.0;
        }
        moving |= st.k_press[i] != target || st.k_stretch[i] > 0.0;
    }
    moving
}
fn saved_ids() -> Vec<String> {
    let s = shell::setting("cc_layout", DEFAULT_LAYOUT);
    let mut v: Vec<String> = Vec::new();
    for id in s.split('|') {
        if find_ctl(id).is_some() && !v.iter().any(|x| x == id) {
            v.push(id.into());
        }
    }
    v
}
fn layout_ids() -> Vec<String> {
    if c().preview.is_empty() {
        saved_ids()
    } else {
        c().preview.clone()
    }
}
fn save_layout(v: &[String]) {
    shell::set_setting("cc_layout", &v.join("|"));
}
/// posições (DIP) de cada controle, em ordem, cada um no primeiro lugar livre (como no Mac); e a altura até o fim
fn layout_cc_for(ids: &[String]) -> (Vec<Slot>, f32) {
    let mut occ: Vec<[bool; 4]> = Vec::new();
    let mut bar_row: Vec<bool> = Vec::new();
    let mut ps: Vec<(&'static Ctl, usize, usize, usize)> = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let Some(ct) = find_ctl(id) else { continue };
        let (w, h) = (ct.w as usize, ct.h as usize);
        let mut row = 0;
        loop {
            let mut placed = false;
            let mut col = 0;
            while col + w <= 4 && !placed {
                let free = (row..row + h).all(|r| (col..col + w).all(|k| r >= occ.len() || !occ[r][k]));
                if free {
                    while occ.len() < row + h {
                        occ.push([false; 4]);
                        bar_row.push(false);
                    }
                    for r in row..row + h {
                        for k in col..col + w {
                            occ[r][k] = true;
                        }
                        if w == 4 {
                            bar_row[r] = true;
                        }
                    }
                    ps.push((ct, row, col, i));
                    placed = true;
                }
                col += 1;
            }
            if placed {
                break;
            }
            row += 1;
        }
    }
    let mut ry = vec![0.0f32; occ.len() + 1];
    let mut y = T_M;
    for r in 0..occ.len() {
        ry[r] = y;
        y += if bar_row[r] { T_BAR } else { T_CAP } + T_G;
    }
    ry[occ.len()] = y;
    let out = ps
        .iter()
        .map(|&(ct, row, col, idx)| {
            let x = T_M + col as f32 * (T_CELL + T_G);
            let w = ct.w as f32 * T_CELL + (ct.w - 1) as f32 * T_G;
            Slot { c: ct, r: rf(x, ry[row], x + w, ry[row + ct.h as usize] - T_G), idx }
        })
        .collect();
    (out, if occ.is_empty() { T_M } else { y - T_G })
}
fn layout_cc() -> (Vec<Slot>, f32) {
    layout_cc_for(&layout_ids())
}
fn panel_w() -> f32 {
    if tahoe() {
        T_W
    } else {
        PW
    }
}
fn panel_h() -> f32 {
    if tahoe() {
        let (_, h) = layout_cc();
        // editando, o Mac não mostra o botão embaixo (o OK fica na galeria; Finder-Control-Center-Edit.png)
        let base = h + if c().editing { EDIT_ROWS as f32 * (T_CAP + T_G) + T_M } else { T_EDIT_GAP + T_EDIT + T_M };
        return if c().detail.is_some() { base.max(T_M + detail_h() + T_M) } else { base };
    }
    if c().detail == Some(Det::Espelhar) {
        return M + detail_h() + M;
    }
    M + CONN_H + G + BLOCK + G + BLOCK + G + BLOCK + G + EDIT + M
}
fn panel_r() -> f32 {
    if liquid::on() {
        26.0
    } else if liquid::leopard() {
        6.0
    } else {
        RADIUS
    }
}
// ---- vidro por módulo (Tahoe): um recorte do fosco por peça, num alvo da Composição por cima do vidro do backdrop
struct Piece {
    c: ContainerVisual,
    geo: CompositionRoundedRectangleGeometry,
    tint: CompositionColorBrush,
}
struct TGlass {
    target: Option<DesktopWindowTarget>,
    root: Option<ContainerVisual>,
    pool: Vec<Piece>,
    used: usize,
}
static TG: Global<TGlass> = Global::new(TGlass { target: None, root: None, pool: Vec::new(), used: 0 });
fn ucol(t: Cor) -> Color {
    let c8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: c8(t.a), R: c8(t.r), G: c8(t.g), B: c8(t.b) }
}
fn tglass_init(h: HWND) -> bool {
    let tg = TG.get();
    if tg.root.is_some() {
        return true;
    }
    let r = (|| -> Result<()> {
        let comp = backdrop::compositor().ok_or(Error::from(E_FAIL))?;
        unsafe {
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(17), &on as *const _ as *const c_void, 4);
        }
        let interop: ICompositorDesktopInterop = comp.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(h, true)? };
        let root = comp.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        target.SetRoot(&root)?;
        tg.target = Some(target);
        tg.root = Some(root);
        Ok(())
    })();
    r.is_ok()
}
fn tglass_begin() {
    TG.get().used = 0;
}
fn tglass_rect(r: RectF, rad: f32, t: Cor) {
    let tg = TG.get();
    let Some(root) = tg.root.clone() else { return };
    let _ = (|| -> Result<()> {
        if tg.used == tg.pool.len() {
            let comp = backdrop::compositor().ok_or(Error::from(E_FAIL))?;
            let cv = comp.CreateContainerVisual()?;
            let b = comp.CreateSpriteVisual()?;
            b.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            if let Some(f) = backdrop::frost() {
                b.SetBrush(&f)?;
            }
            let tv = comp.CreateSpriteVisual()?;
            tv.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            let tint = comp.CreateColorBrush()?;
            tv.SetBrush(&tint)?;
            cv.Children()?.InsertAtTop(&b)?;
            cv.Children()?.InsertAtTop(&tv)?;
            let geo = comp.CreateRoundedRectangleGeometry()?;
            cv.SetClip(&comp.CreateGeometricClipWithGeometry(&geo)?)?;
            root.Children()?.InsertAtTop(&cv)?;
            tg.pool.push(Piece { c: cv, geo, tint });
        }
        let p = &tg.pool[tg.used];
        tg.used += 1;
        p.c.SetIsVisible(true)?;
        p.c.SetOffset(Vector3 { X: r.left, Y: r.top, Z: 0.0 })?;
        let sz = Vector2 { X: r.right - r.left, Y: r.bottom - r.top };
        p.c.SetSize(sz)?;
        p.geo.SetSize(sz)?;
        p.geo.SetCornerRadius(Vector2 { X: rad, Y: rad })?;
        p.tint.SetColor(ucol(t))?;
        Ok(())
    })();
}
fn tglass_end(opacity: f32, visible: bool) {
    let tg = TG.get();
    let Some(root) = &tg.root else { return };
    for p in tg.pool.iter().skip(tg.used) {
        let _ = p.c.SetIsVisible(false);
    }
    let _ = root.SetOpacity(opacity);
    let _ = root.SetIsVisible(visible);
}
// ---- véu suave (central_veu=1, desligado por padrão): em volta da Central embaça levemente, forte no canto de cima à direita
struct Veil {
    w: HWND,
    target: Option<DesktopWindowTarget>,
    root: Option<ContainerVisual>,
    blur_mask: Option<CompositionMaskBrush>,
    tint: Option<CompositionColorBrush>,
}
static VEIL: Global<Veil> = Global::new(Veil {
    w: HWND(std::ptr::null_mut()),
    target: None,
    root: None,
    blur_mask: None,
    tint: None,
});
unsafe extern "system" fn veil_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_LBUTTONDOWN || m == WM_RBUTTONDOWN {
        let _ = PostMessageW(c().wnd, WM_VEIL_CLICK, WPARAM(0), LPARAM(0));
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w, l)
}
fn veil_enabled() -> bool {
    shell::setting("central_veu", "0") == "1" && !liquid::leopard() && !backdrop::current().reduce && !backdrop::sem_transparencia()
}
fn veil_create(hi: HINSTANCE) {
    let v = VEIL.get();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(veil_proc), hInstance: hi, lpszClassName: w!("ShellCentralVeu"), ..Default::default() });
        v.w = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentralVeu"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if v.w.0.is_null() {
            return;
        }
        let corner = 1u32;
        let _ = DwmSetWindowAttribute(v.w, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        let none = 0xFFFF_FFFEu32;
        let _ = DwmSetWindowAttribute(v.w, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const c_void, 4);
    }
    apps::ours().push(v.w);
    let r = (|| -> Result<()> {
        let comp = backdrop::compositor().ok_or(Error::from(E_FAIL))?;
        unsafe {
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(v.w, DWMWINDOWATTRIBUTE(17), &on as *const _ as *const c_void, 4);
        }
        let interop: ICompositorDesktopInterop = comp.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(v.w, false)? };
        let root = comp.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        root.SetOpacity(0.0)?;
        let make_mask = || -> Result<CompositionRadialGradientBrush> {
            let rg = comp.CreateRadialGradientBrush()?;
            rg.SetEllipseCenter(Vector2 { X: 1.0, Y: 0.0 })?;
            rg.SetEllipseRadius(Vector2 { X: 1.0, Y: 1.0 })?;
            for (o, a) in [(0.0, 1.0f32), (0.52, 0.85), (0.80, 0.35), (1.0, 0.0)] {
                rg.ColorStops()?.Append(&comp.CreateColorGradientStopWithOffsetAndColor(o, Color { A: (a * 255.0).round() as u8, R: 255, G: 255, B: 255 })?)?;
            }
            Ok(rg)
        };
        let blur = comp.CreateSpriteVisual()?;
        blur.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let mb = comp.CreateMaskBrush()?;
        if let Some(f) = backdrop::soft_blur(9.0) {
            mb.SetSource(&f)?;
        }
        mb.SetMask(&make_mask()?)?;
        blur.SetBrush(&mb)?;
        root.Children()?.InsertAtTop(&blur)?;

        let tv = comp.CreateSpriteVisual()?;
        tv.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let t_brush = comp.CreateColorBrushWithColor(Color { A: 30, R: 12, G: 12, B: 15 })?;
        let t_mask = comp.CreateMaskBrush()?;
        t_mask.SetSource(&t_brush)?;
        t_mask.SetMask(&make_mask()?)?;
        tv.SetBrush(&t_mask)?;
        root.Children()?.InsertAtTop(&tv)?;

        target.SetRoot(&root)?;
        v.target = Some(target);
        v.root = Some(root);
        v.blur_mask = Some(mb);
        v.tint = Some(t_brush);
        Ok(())
    })();
    if let Err(e) = r {
        log!("central: véu indisponível (0x{:08X})", e.code().0 as u32);
    }
}
fn veil_update_style() {
    let v = VEIL.get();
    if let Some(t) = &v.tint {
        let col_ = if ui::dark() { Color { A: 30, R: 12, G: 12, B: 15 } } else { Color { A: 24, R: 245, G: 245, B: 248 } };
        let _ = t.SetColor(col_);
    }
    if let Some(mb) = &v.blur_mask {
        if let Some(f) = backdrop::soft_blur(9.0) {
            let _ = mb.SetSource(&f);
        }
    }
}
fn veil_show(cc: RECT, below: HWND) {
    let v = VEIL.get();
    if v.root.is_none() || !veil_enabled() {
        veil_hide();
        return;
    }
    veil_update_style();
    unsafe {
        let mon = MonitorFromPoint(POINT { x: cc.right - 1, y: cc.top }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let (ww, hh) = (cc.right - cc.left, cc.bottom - cc.top);
        let barra = if mi.dwFlags & MONITORINFOF_PRIMARY != 0 { menubar::top_inset() } else { menubar::reserved_on(mon) };
        let top = mi.rcMonitor.top + barra;
        let bottom_lim = mi.rcMonitor.bottom - menubar::reserved_bottom(mon);
        let r = RECT {
            left: mi.rcMonitor.left.max(cc.left - ww * 5 / 4),
            top,
            right: mi.rcMonitor.right,
            bottom: bottom_lim.min(cc.bottom + hh / 2).max(top + 100),
        };
        let _ = SetWindowPos(v.w, below, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
fn veil_opacity(o: f32) {
    if let Some(r) = &VEIL.get().root {
        let _ = r.SetOpacity(o);
    }
}
fn veil_hide() {
    let w = VEIL.get().w;
    if !w.0.is_null() {
        unsafe {
            let _ = ShowWindow(w, SW_HIDE);
        }
    }
}
// ================= leituras do Windows
fn reg_dw(key: &str, name: &str, def: u32) -> u32 {
    let (k, n) = (wz(key), wz(name));
    let mut v = def;
    let mut cb = 4u32;
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, pc(&k), pc(&n), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut c_void), Some(&mut cb));
    }
    v
}
/// o LocalSend instalado (Discord: no AirDrop da Central): o .exe (instalador, Scoop, App Paths) ou
/// "shell:AppsFolder\<AUMID>" da versão da Loja; None sem ele
fn localsend() -> Option<String> {
    let env = |n: &str| std::env::var(n).unwrap_or_default();
    let mut lugares = Vec::new();
    for raiz in [env("LOCALAPPDATA") + "\\Programs", env("ProgramFiles"), env("ProgramFiles(x86)"), env("ProgramW6432")] {
        if raiz.len() > 1 && !raiz.starts_with('\\') {
            lugares.push(format!("{raiz}\\LocalSend\\localsend_app.exe"));
        }
    }
    lugares.push(format!("{}\\scoop\\apps\\localsend\\current\\localsend_app.exe", env("USERPROFILE")));
    if let Some(p) = lugares.into_iter().find(|p| std::path::Path::new(p).is_file()) {
        return Some(p);
    }
    // App Paths
    for raiz in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buf = [0u16; 1024];
        let mut cb = (buf.len() * 2) as u32;
        let (k, n) = (wz("Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\localsend_app.exe"), wz(""));
        if unsafe { RegGetValueW(raiz, pc(&k), pc(&n), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut cb)) }.is_ok() {
            let p = from_w(&buf).trim_matches('"').to_string();
            if std::path::Path::new(&p).is_file() {
                return Some(p);
            }
        }
    }
    // pacote da Loja (MSIX): a pasta do pacote pelo repositório do AppModel e o AUMID pelo AppxManifest
    const PACOTES: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages";
    unsafe {
        let mut h = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, pc(&wz(PACOTES)), 0, KEY_READ, &mut h).is_err() {
            return None;
        }
        let mut achou = None;
        for i in 0..4096u32 {
            let mut nome = [0u16; 260];
            let mut n = nome.len() as u32;
            if RegEnumKeyExW(h, i, PWSTR(nome.as_mut_ptr()), &mut n, None, PWSTR::null(), None, None).is_err() {
                break;
            }
            let pacote = String::from_utf16_lossy(&nome[..n as usize]);
            if !pacote.to_lowercase().contains("localsend") {
                continue;
            }
            let mut buf = [0u16; 1024];
            let mut cb = (buf.len() * 2) as u32;
            let (k, v) = (wz(&pacote), wz("PackageRootFolder"));
            if RegGetValueW(h, pc(&k), pc(&v), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut cb)).is_ok() {
                let pasta = from_w(&buf);
                if std::path::Path::new(&pasta).is_dir() {
                    let aumid = apps::packaged_aumid(&format!("{pasta}\\localsend_app.exe"));
                    if !aumid.is_empty() {
                        achou = Some(format!("shell:AppsFolder\\{aumid}"));
                        break;
                    }
                }
            }
        }
        let _ = RegCloseKey(h);
        achou
    }
}
/// liga ou desliga o Foco de verdade: o Assistente de Foco do Windows (o "Não Perturbe" dele: sem toast, sem som de
/// notificação, os apps sabem que é para não incomodar) e o ToastEnabled, que os banners do WacOS e a Central leem.
/// Só o registro não bastava: o Windows não percebe a mudança dele até reiniciar, e o som das notificações continuava
fn aplica_foco(on: bool) {
    // quem liga ou desliga por qualquer caminho cancela o "Por 1 hora" anterior; o menu do Foco grava a hora nova depois
    if !shell::foto() && shell::setting("foco_ate", "0") != "0" {
        shell::set_setting("foco_ate", "0");
    }
    reg_set_dw(PUSH, "ToastEnabled", if on { 0 } else { 1 });
    if !shell::foto() {
        assistente_de_foco(on);
        *FOCO_PEDIDO.get() = Some((on, unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() }));
        menubar::foco_mudou(); // o ícone da barra muda na hora, por qualquer botão
    }
}
/// o Assistente de Foco do Windows pelo estado WNF que o próprio Configurações publica
/// (WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED: 0 desligado, 1 só prioridade, 2 só alarmes); "só alarmes" é o
/// equivalente ao Não Perturbe do Mac. Sem a função no ntdll (não deve acontecer), fica só o registro
fn assistente_de_foco(on: bool) {
    type Atualiza = unsafe extern "system" fn(*const u64, *const c_void, u32, *const c_void, *const c_void, u32, u32) -> i32;
    const QUIETHOURS: u64 = 0x0D83_063E_A3BF_1C75;
    unsafe {
        use comum::windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        let Ok(nt) = GetModuleHandleW(w!("ntdll.dll")) else { return };
        let Some(f) = GetProcAddress(nt, s!("NtUpdateWnfStateData")) else { return };
        let f: Atualiza = std::mem::transmute(f);
        let perfil: u32 = if on { 2 } else { 0 };
        let r = f(&QUIETHOURS, &perfil as *const u32 as *const c_void, 4, std::ptr::null(), std::ptr::null(), 0, 0);
        if r != 0 {
            log!("foco: o Assistente de Foco do Windows recusou (0x{r:08X})");
        }
    }
}
pub(crate) fn toasts_do_windows_ligados() -> bool {
    reg_dw(PUSH, "ToastEnabled", 1) != 0
}
fn reg_set_dw(key: &str, name: &str, v: u32) {
    if shell::foto() {
        return;
    }
    let (k, n) = (wz(key), wz(name));
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, pc(&k), pc(&n), REG_DWORD.0, Some(&v as *const _ as *const c_void), 4);
    }
}
fn ssid() -> String {
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return String::new();
        }
        let mut r = String::new();
        let mut conectado = false;
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            for info in items {
                if !r.is_empty() {
                    break;
                }
                if info.isState != wlan_interface_state_connected {
                    continue;
                }
                conectado = true;
                let (mut sz, mut ca) = (0u32, std::ptr::null_mut::<c_void>());
                if WlanQueryInterface(h, &info.InterfaceGuid, wlan_intf_opcode_current_connection, None, &mut sz, &mut ca, None) == 0 && !ca.is_null() {
                    if sz as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
                        let s = &(*(ca as *const WLAN_CONNECTION_ATTRIBUTES)).wlanAssociationAttributes.dot11Ssid;
                        let len = (s.uSSIDLength as usize).min(s.ucSSID.len());
                        r = String::from_utf8_lossy(&s.ucSSID[..len]).into_owned();
                    }
                    WlanFreeMemory(ca);
                }
            }
            WlanFreeMemory(list as *const c_void);
        }
        WlanCloseHandle(h, None);
        if r.is_empty() && conectado {
            r = tr("Conectado");
        }
        r
    }
}
fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?.Activate(CLSCTX_ALL, None).ok()
    }
}
/// troca a saída de som padrão (a mesma interface que o Windows usa nos ajustes de som)
#[allow(non_snake_case)]
mod policy {
    use super::*;
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
pub unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, a: PCWSTR, b: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, a: PCWSTR, b: i32, c: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, a: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, a: PCWSTR, b: *mut c_void, c: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, a: PCWSTR, b: i32, c: *mut i64, d: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, a: PCWSTR, b: *mut i64) -> HRESULT;
    fn GetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, a: PCWSTR, k: *const PROPERTYKEY, v: *mut c_void) -> HRESULT;
    fn SetPropertyValue(&self, a: PCWSTR, k: *const PROPERTYKEY, v: *mut c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    fn SetEndpointVisibility(&self, id: PCWSTR, v: i32) -> HRESULT;
}
    /// troca a entrada de som (microfone) padrão, em todos os papéis, como nos ajustes de som do Windows
    pub fn set_default_input(id: &str) {
        if shell::foto() {
            return;
        }
        unsafe {
            let Ok(policy) = CoCreateInstance::<_, IPolicyConfig>(&super::CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) else { return };
            let requested = wz(id);
            for role in [eConsole, eMultimedia, eCommunications] {
                if let Err(e) = policy.SetDefaultEndpoint(pc(&requested), role).ok() {
                    crate::log!("som: falha ao trocar a entrada: {e}");
                    return;
                }
            }
        }
    }
    pub fn set_default_output(id: &str) {
        if shell::foto() {
            return;
        }
        // Não registrar sucesso antes de consultar o dispositivo que o Windows escolheu.
        let changed = unsafe { switch_and_check(id) };
        match changed {
            Err(e) => {
                crate::log!("som: falha ao trocar a saída: {e}");
                crate::atualizacao::avisar(&tr("Som"), &comum::tr_pick("Não foi possível mudar a saída de som.", "Could not switch audio output."));
            }
            Ok(false) => crate::log!("som: aguardando confirmação da saída padrão"),
            Ok(true) => crate::log!("som: troca da saída padrão confirmada"),
        }
    }

    unsafe fn switch_and_check(id: &str) -> comum::windows::core::Result<bool> {
        let en = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let policy = CoCreateInstance::<_, IPolicyConfig>(&super::CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        let requested = wz(id);
        check_roles(|role| {
            policy.SetDefaultEndpoint(pc(&requested), role).ok()?;
            let current = en.GetDefaultAudioEndpoint(eRender, role)?.GetId()?;
            let matches = from_w(current.as_wide()).eq_ignore_ascii_case(id);
            CoTaskMemFree(Some(current.0 as *const c_void));
            Ok(matches)
        })
    }

    fn check_roles<E>(mut switch: impl FnMut(ERole) -> std::result::Result<bool, E>) -> std::result::Result<bool, E> {
        let mut confirmed = true;
        for role in [eConsole, eMultimedia, eCommunications] {
            confirmed &= switch(role)?;
        }
        Ok(confirmed)
    }

    #[test]
    fn output_confirmation_requires_all_roles() {
        let mut calls = 0;
        assert_eq!(check_roles(|role| {
            calls += 1;
            Ok::<_, ()>(role != eMultimedia)
        }), Ok(false));
        assert_eq!(calls, 3);
        assert_eq!(check_roles(|_| Ok::<_, ()>(true)), Ok(true));
        assert_eq!(check_roles(|_| Err("refused")), Err("refused"));
    }
    
}
pub(crate) use policy::{set_default_input, set_default_output};
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
pub(crate) fn outputs() -> Vec<Out> {
    let mut r = Vec::new();
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return r };
        let def = en.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|d| d.GetId()).map(|p| {
            let s = from_w(p.as_wide());
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        });
        let def = def.unwrap_or_default();
        let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return r };
        let n = col.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(x) = col.Item(i) else { continue };
            let Ok(idp) = x.GetId() else { continue };
            let id = from_w(idp.as_wide());
            CoTaskMemFree(Some(idp.0 as *const c_void));
            let name = x.OpenPropertyStore(STGM_READ).map(|ps| prop_text(&ps, &comum::windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName)).unwrap_or_default();
            r.push(Out { def: id == def, id, name });
        }
    }
    r
}
fn with_monitor(f: impl FnOnce(HANDLE)) {
    unsafe {
        let mon = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let mut n = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(mon, &mut n).is_err() || n == 0 {
            return;
        }
        let mut pm = vec![PHYSICAL_MONITOR::default(); n as usize];
        if GetPhysicalMonitorsFromHMONITOR(mon, &mut pm).is_err() {
            return;
        }
        f(pm[0].hPhysicalMonitor);
        let _ = DestroyPhysicalMonitors(&pm);
    }
}
/// brilho do monitor pelo DDC/CI (0..1), ou -1
fn ddc_brilho() -> f32 {
    let mut b = -1.0;
    with_monitor(|h| unsafe {
        let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
        if GetMonitorBrightness(h, &mut mn, &mut cur, &mut mx) != 0 && mx > mn {
            b = (cur - mn) as f32 / (mx - mn) as f32;
        }
    });
    b
}
// brilho da tela embutida de notebook (issue #25): pelo WMI (root\WMI, WmiMonitorBrightness/WmiSetBrightness)
fn wmi_abre() -> Option<IWbemServices> {
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let sv = loc.ConnectServer(&BSTR::from("ROOT\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None).ok()?;
        let _ = CoSetProxyBlanket(&sv, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE);
        Some(sv)
    }
}
fn wmi_primeiro(sv: &IWbemServices, q: &str) -> Option<IWbemClassObject> {
    unsafe {
        let en = sv.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
        let mut o = [None];
        let mut n = 0u32;
        if en.Next(3000, &mut o, &mut n).is_err() || n == 0 {
            return None;
        }
        o[0].take()
    }
}
pub(crate) fn wmi_brilho_le(sv: &IWbemServices) -> f32 {
    let Some(o) = wmi_primeiro(sv, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE") else { return -1.0 };
    unsafe {
        let mut v = VARIANT::default();
        if o.Get(w!("CurrentBrightness"), 0, &mut v, None, None).is_ok() {
            if let Ok(x) = i32::try_from(&v) {
                return (x as f32 / 100.0).clamp(0.0, 1.0);
            }
        }
    }
    -1.0
}
fn wmi_brilho_grava(sv: &IWbemServices, f: f32) -> bool {
    let Some(o) = wmi_primeiro(sv, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE") else { return false };
    unsafe {
        (|| -> Result<()> {
            let mut path = VARIANT::default();
            o.Get(w!("__PATH"), 0, &mut path, None, None)?;
            let path = BSTR::try_from(&path)?;
            let mut cls = None;
            sv.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut cls), None)?;
            let cls = cls.ok_or(Error::from(E_FAIL))?;
            let mut def = None;
            cls.GetMethod(w!("WmiSetBrightness"), 0, &mut def, std::ptr::null_mut())?;
            let inn = def.ok_or(Error::from(E_FAIL))?.SpawnInstance(0)?;
            inn.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
            inn.Put(w!("Brightness"), 0, &VARIANT::from((f.clamp(0.0, 1.0) * 100.0).round() as u8), 0)?;
            sv.ExecMethod(&path, &BSTR::from("WmiSetBrightness"), WBEM_GENERIC_FLAG_TYPE(0), None, &inn, None, None)?;
            Ok(())
        })()
        .is_ok()
    }
}
/// brilho (DDC/CI é lento): gravado numa thread que sempre usa o último valor pedido
static BRIGHT_WANT: AtomicU32 = AtomicU32::new(u32::MAX);
static BRIGHT_BUSY: AtomicBool = AtomicBool::new(false);
static BRIGHT_WMI: AtomicBool = AtomicBool::new(false);
static BRILHO_TEM: AtomicI32 = AtomicI32::new(-1);
// PR #27 do GitHub (bernardo140109), a parte do brilho: o controle não volta mais no meio do arrasto, só o valor mais
// novo vai para o monitor, os limites dele são lidos uma vez por arrasto e o último valor nunca se perde
/// quando (GetTickCount64) o usuário mexeu no brilho pela última vez
static BRIGHT_MEXIDO: AtomicU64 = AtomicU64::new(0);
/// o brilho lido em segundo plano. Se o usuário mexeu no controle depois do começo da leitura, ela já é velha: chegava no
/// meio do arrasto e o botão voltava para o lugar antigo
fn brilho_lido(b: f32, inicio: u64) {
    if BRIGHT_MEXIDO.load(Ordering::SeqCst) < inicio || with_st(|s| s.bright < 0.0) {
        with_st(|s| s.bright = b);
    }
}
/// grava os valores pedidos, sempre o mais novo, com `passo` ms no mínimo entre dois; sai depois de 400 ms sem pedido
fn bright_fila(passo: u64, mut grava: impl FnMut(f32)) {
    let mut ultimo = std::time::Instant::now();
    loop {
        let b = BRIGHT_WANT.swap(u32::MAX, Ordering::SeqCst);
        if b == u32::MAX {
            if ultimo.elapsed().as_millis() > 400 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        ultimo = std::time::Instant::now();
        grava(f32::from_bits(b));
        std::thread::sleep(std::time::Duration::from_millis(passo).saturating_sub(ultimo.elapsed()));
        ultimo = std::time::Instant::now();
    }
}
fn bright_pedir(v: f32) {
    if shell::foto() {
        return;
    }
    BRIGHT_MEXIDO.store(unsafe { GetTickCount64() }, Ordering::SeqCst);
    BRIGHT_WANT.store(v.to_bits(), Ordering::SeqCst);
    if BRIGHT_BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        loop {
            if BRIGHT_WMI.load(Ordering::Relaxed) {
                let sv = wmi_abre();
                bright_fila(50, |v| {
                    if let Some(s) = &sv {
                        wmi_brilho_grava(s, v);
                    }
                });
            } else {
                // os limites do monitor são lidos uma vez por arrasto: cada conversa com ele leva ~60 ms, e ler antes de
                // cada gravação dobrava a espera
                let mut lim = None;
                with_monitor(|h| {
                    bright_fila(100, |v| {
                        if lim.is_none() {
                            let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
                            if GetMonitorBrightness(h, &mut mn, &mut cur, &mut mx) != 0 && mx > mn {
                                lim = Some((mn, mx));
                            }
                        }
                        if let Some((mn, mx)) = lim {
                            SetMonitorBrightness(h, mn + (v * (mx - mn) as f32).round() as u32);
                        }
                    });
                });
                if lim.is_none() {
                    BRIGHT_WANT.store(u32::MAX, Ordering::SeqCst); // o monitor não respondeu
                }
            }
            BRIGHT_BUSY.store(false, Ordering::SeqCst);
            // um pedido que chegou bem na saída: sem esta volta, o último valor do arrasto se perdia
            if BRIGHT_WANT.load(Ordering::SeqCst) == u32::MAX || BRIGHT_BUSY.swap(true, Ordering::SeqCst) {
                break;
            }
        }
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
// ---- brilho de cada tela (pedido do alipp no Discord; ajuste cc_brilho_por_monitor, desligado por padrão). Com duas
// ou mais telas que aceitam brilho, o detalhe da Tela mostra um controle por tela, como no Mac (cada tela com o seu
// brilho). Desligado, ou com uma tela só, tudo como antes: o controle único vale para a tela principal (DDC/CI) ou
// para a tela embutida do notebook (WMI).
#[derive(Clone)]
struct MonBri {
    /// nome amigável (o do monitor, ou "Tela Embutida")
    nome: String,
    /// \\.\DISPLAYn da tela (para achar o HMONITOR de novo na hora de gravar)
    dev: String,
    /// tela embutida de notebook: brilho pelo WMI, não pelo DDC/CI
    wmi: bool,
    v: f32,
}
static MONS: Mutex<Vec<MonBri>> = Mutex::new(Vec::new());
static MONS_LENDO: AtomicBool = AtomicBool::new(false);
static DRAG_MON: AtomicI32 = AtomicI32::new(-1);
fn por_monitor() -> bool {
    shell::setting("cc_brilho_por_monitor", "0") == "1"
}
fn mons() -> Vec<MonBri> {
    MONS.lock().unwrap().clone()
}
/// os controles por tela valem quando ligados e com 2 ou mais telas
fn mons_visiveis() -> bool {
    por_monitor() && MONS.lock().unwrap().len() >= 2
}
fn hmonitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn cb(h: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        (*(l.0 as *mut Vec<HMONITOR>)).push(h);
        TRUE
    }
    let mut v: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
fn hmonitor_dev(h: HMONITOR) -> String {
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    unsafe {
        if GetMonitorInfoW(h, &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
            return from_w(&mi.szDevice);
        }
    }
    String::new()
}
/// nome amigável e se é a tela embutida, pelo QueryDisplayConfig (o DeviceString costuma dizer só "Monitor PnP genérico")
fn tela_info(dev: &str) -> (String, bool) {
    use comum::windows::Win32::Devices::Display::*;
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS || np == 0 {
            return (String::new(), false);
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return (String::new(), false);
        }
        paths.truncate(np as usize);
        for p in &paths {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId;
            src.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut src.header) != ERROR_SUCCESS.0 as i32 || !from_w(&src.viewGdiDeviceName).eq_ignore_ascii_case(dev) {
                continue;
            }
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId;
            tgt.header.id = p.targetInfo.id;
            let nome = if DisplayConfigGetDeviceInfo(&mut tgt.header) == ERROR_SUCCESS.0 as i32 { from_w(&tgt.monitorFriendlyDeviceName) } else { String::new() };
            let t = p.targetInfo.outputTechnology;
            let embutida = t == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL || t == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED || t == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED;
            return (nome, embutida);
        }
    }
    (String::new(), false)
}
/// o primeiro monitor físico de uma tela (DDC/CI)
fn com_fisico(h: HMONITOR, f: impl FnOnce(HANDLE)) {
    unsafe {
        let mut n = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(h, &mut n).is_err() || n == 0 {
            return;
        }
        let mut pm = vec![PHYSICAL_MONITOR::default(); n as usize];
        if GetPhysicalMonitorsFromHMONITOR(h, &mut pm).is_err() {
            return;
        }
        f(pm[0].hPhysicalMonitor);
        let _ = DestroyPhysicalMonitors(&pm);
    }
}
/// lê as telas com brilho controlável numa thread (cada leitura DDC/CI leva dezenas de ms) e avisa a Central
fn mons_carregar() {
    if shell::foto() || MONS_LENDO.swap(true, Ordering::Relaxed) {
        return;
    }
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut v: Vec<MonBri> = Vec::new();
        for h in hmonitors() {
            let dev = hmonitor_dev(h);
            let (nome, embutida) = tela_info(&dev);
            let mut b = -1.0f32;
            com_fisico(h, |ph| {
                let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
                if GetMonitorBrightness(ph, &mut mn, &mut cur, &mut mx) != 0 && mx > mn {
                    b = (cur - mn) as f32 / (mx - mn) as f32;
                }
            });
            let mut wmi = false;
            if b < 0.0 && embutida && !v.iter().any(|m| m.wmi) {
                if let Some(sv) = wmi_abre() {
                    b = wmi_brilho_le(&sv);
                    wmi = b >= 0.0;
                }
            }
            if b < 0.0 {
                continue; // não aceita brilho: não aparece
            }
            let nome = if wmi || (embutida && nome.is_empty()) { tr("Tela Embutida") } else if nome.is_empty() { dev.trim_start_matches("\\\\.\\").to_string() } else { nome };
            v.push(MonBri { nome, dev, wmi, v: b });
        }
        log!("central: brilho por tela: {} tela(s) com brilho ({})", v.len(), v.iter().map(|m| m.nome.as_str()).collect::<Vec<_>>().join(", "));
        *MONS.lock().unwrap() = v;
        if ci.is_ok() {
            CoUninitialize();
        }
        MONS_LENDO.store(false, Ordering::Relaxed);
        let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(1), LPARAM(0));
    });
}
/// grava o brilho de uma tela numa thread, sempre com o último valor pedido de cada uma
fn mon_pedir(i: usize, v: f32) {
    static PEDIDOS: Mutex<Vec<(String, bool, f32)>> = Mutex::new(Vec::new());
    static OCUPADO: AtomicBool = AtomicBool::new(false);
    let Some(m) = MONS.lock().unwrap().get_mut(i).map(|m| {
        m.v = v;
        m.clone()
    }) else {
        return;
    };
    {
        let mut p = PEDIDOS.lock().unwrap();
        p.retain(|x| x.0 != m.dev);
        p.push((m.dev.clone(), m.wmi, v));
    }
    // a tela principal também é a do controle único e da Ilha: mantém o estado igual
    if hmonitor_dev(unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) }) == m.dev {
        with_st(|s| s.bright = v);
    }
    if shell::foto() || OCUPADO.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut sv: Option<IWbemServices> = None;
        loop {
            let item = {
                let mut p = PEDIDOS.lock().unwrap();
                match p.pop() {
                    Some(x) => Some(x),
                    None => {
                        // Clear OCUPADO while holding PEDIDOS so a concurrent push cannot be stranded.
                        OCUPADO.store(false, Ordering::SeqCst);
                        None
                    }
                }
            };
            let Some((dev, wmi, v)) = item else { break };
            if wmi {
                if sv.is_none() {
                    sv = wmi_abre();
                }
                if let Some(s) = &sv {
                    wmi_brilho_grava(s, v);
                }
                continue;
            }
            if let Some(h) = hmonitors().into_iter().find(|&h| hmonitor_dev(h) == dev) {
                com_fisico(h, |ph| {
                    let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
                    if GetMonitorBrightness(ph, &mut mn, &mut cur, &mut mx) != 0 && mx >= mn {
                        SetMonitorBrightness(ph, mn + (v * (mx - mn) as f32).round() as u32);
                    }
                });
            }
        }
        drop(sv);
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
fn read_fast_agora() {
    let s = ssid();
    let (mut vol, mut mute) = (0.0, false);
    if let Some(v) = endpoint() {
        unsafe {
            vol = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            mute = v.GetMute().map(|m| m.as_bool()).unwrap_or(false);
        }
    }
    let focus = foco_ligado();
    let air = reg_dw(CDP, "NearShareChannelUserAuthzPolicy", 0) as i32;
    let mut radio_live: [Option<i32>; 2] = [None, None];
    if !shell::foto() {
        let rs = RADIOS.lock().unwrap().clone();
        for (k, r) in rs.into_iter().enumerate() {
            if RADIO_BUSY[k].load(Ordering::Relaxed) {
                continue;
            }
            if let Some(r) = r {
                if let Ok(state) = r.State() {
                    radio_live[k] = Some((state == RadioState::On) as i32);
                }
            }
        }
    }
    let mut bt_turned_on = false;
    with_st(|st| {
        st.ssid = s;
        st.volume = vol;
        st.mute = mute;
        st.focus = focus;
        st.airdrop = air;
        for (k, v) in radio_live.into_iter().enumerate() {
            if let Some(v) = v {
                if k == 1 && st.radio[1] != 1 && v == 1 {
                    bt_turned_on = true;
                }
                st.radio[k] = v;
            }
        }
    });
    if bt_turned_on {
        notify_bluetooth_change();
    }
}
static FAST_PEDIDOS: AtomicI32 = AtomicI32::new(0);
/// leituras rápidas: ao abrir e a cada segundo; fora da interface, uma de cada vez
fn read_fast() {
    if shell::foto() {
        read_fast_agora();
        return;
    }
    if FAST_PEDIDOS.fetch_add(1, Ordering::Relaxed) > 0 {
        return;
    }
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        loop {
            let n = FAST_PEDIDOS.load(Ordering::Relaxed);
            read_fast_agora();
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
            if FAST_PEDIDOS.fetch_sub(n, Ordering::Relaxed) == n {
                break;
            }
        }
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
static RADIOS: Mutex<[Option<Radio>; 2]> = Mutex::new([None, None]);
static RADIO_BUSY: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
static CC_WND: AtomicIsize = AtomicIsize::new(0);
/// Wi-Fi/Bluetooth ligados ou não (Windows.Devices.Radios)
fn load_radios(w: isize) {
    let r = (|| -> Result<()> {
        let _ = Radio::RequestAccessAsync()?.get();
        for r in Radio::GetRadiosAsync()?.get()? {
            let k = match r.Kind()? {
                RadioKind::WiFi => 0,
                RadioKind::Bluetooth => 1,
                _ => continue,
            };
            if RADIOS.lock().unwrap()[k].is_some() {
                continue;
            }
            let on = r.State()? == RadioState::On;
            with_st(|s| s.radio[k] = on as i32);
            let _ = r.StateChanged(&TypedEventHandler::new(move |s: &Option<Radio>, _| {
                if let Some(s) = s {
                    let on = s.State()? == RadioState::On;
                    with_st(|st| st.radio[k] = on as i32);
                    if k == 1 {
                        refresh_bt_after_radio(w, on);
                    }
                }
                unsafe {
                    let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
                }
                Ok(())
            }));
            RADIOS.lock().unwrap()[k] = Some(r);
        }
        Ok(())
    })();
    let _ = r;
    let rs = RADIOS.lock().unwrap();
    with_st(|s| {
        for k in 0..2 {
            if rs[k].is_none() {
                s.radio[k] = -1;
            }
        }
    });
    drop(rs);
    if w != 0 && !shell::foto() && with_st(|s| s.radio[1] == 1) && BT_READ_AT.load(Ordering::Relaxed) == 0 {
        std::thread::spawn(move || refresh_bt_sync(w));
    }
}
fn set_radio(k: usize, on: bool) {
    with_st(|s| s.radio[k] = on as i32);
    if shell::foto() {
        return;
    }
    let w = c().wnd.0 as isize;
    RADIO_BUSY[k].store(true, Ordering::SeqCst);
    if k == 0 {
        menubar::wifi_pedido(on);
    }
    std::thread::spawn(move || {
        let ci = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if RADIOS.lock().unwrap()[k].is_none() {
            load_radios(w);
        }
        let r = RADIOS.lock().unwrap()[k].clone();
        let mut actual = on;
        if let Some(r) = r {
            if let Ok(op) = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }) {
                let _ = op.get();
            }
            if let Ok(state) = r.State() {
                actual = state == RadioState::On;
                with_st(|s| s.radio[k] = actual as i32);
            }
        }
        RADIO_BUSY[k].store(false, Ordering::SeqCst);
        if k == 0 {
            menubar::wifi_pronto(on, actual);
        }
        if ci.is_ok() {
            unsafe { CoUninitialize() };
        }
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
        }
        if k == 1 {
            refresh_bt_after_radio(w, actual);
        }
    });
}
pub(crate) fn wifi_radio_state() -> i32 {
    snapshot().radio[0]
}
pub(crate) fn set_wifi_radio(on: bool) {
    set_radio(0, on);
}
/// a capa do que está tocando (WIC a partir do stream do WinRT), BGRA pré-multiplicado
pub(crate) fn decode_thumb(stream: &comum::windows::Storage::Streams::IRandomAccessStreamWithContentType) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let is: IStream = CreateStreamOverRandomAccessStream(stream).ok()?;
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let dec = f.CreateDecoderFromStream(&is, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = f.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0, 0);
        cv.GetSize(&mut w, &mut h).ok()?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        cv.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
        Some((w, h, px))
    }
}
fn read_media_agora() {
    let r = (|| -> Result<()> {
        let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
        let Ok(s) = mgr.GetCurrentSession() else {
            with_st(|st| {
                st.has_media = false;
                st.title.clear();
                st.artist.clear();
            });
            return Ok(());
        };
        let p = s.TryGetMediaPropertiesAsync()?.get()?;
        let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        let (title, artist) = (p.Title()?.to_string(), p.Artist()?.to_string());
        let changed = with_st(|st| title != st.title || !st.has_media);
        let mut art = None;
        if changed {
            if let Ok(th) = p.Thumbnail() {
                if let Ok(stream) = th.OpenReadAsync().and_then(|o| o.get()) {
                    art = decode_thumb(&stream);
                }
            }
        }
        with_st(|st| {
            st.has_media = true;
            st.playing = playing;
            st.title = title;
            st.artist = artist;
            if changed {
                let (w, h, px) = art.unwrap_or_default();
                st.art = px;
                st.art_w = w;
                st.art_h = h;
                st.art_new = true;
            }
        });
        Ok(())
    })();
    let _ = r;
}
static MEDIA_BUSY: AtomicBool = AtomicBool::new(false);
fn read_media() {
    if shell::foto() {
        read_media_agora();
        return;
    }
    if MEDIA_BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || {
        read_media_agora();
        MEDIA_BUSY.store(false, Ordering::Relaxed);
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
        }
    });
}
/// 0 tocar/pausar, 1 próxima, 2 anterior. PR #186: quando o app recusa (os navegadores devolvem false no TrySkip),
/// a tecla de mídia vai para quem estiver tocando
fn media_command(cmd: i32) {
    std::thread::spawn(move || {
        let aceito = (|| -> Result<bool> {
            let s = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?.GetCurrentSession()?;
            Ok(match cmd {
                1 => s.TrySkipNextAsync()?.get()?,
                2 => s.TrySkipPreviousAsync()?.get()?,
                _ => s.TryTogglePlayPauseAsync()?.get()?,
            })
        })()
        .unwrap_or(false);
        if !aceito && cmd != 0 {
            let vk = if cmd == 1 { VK_MEDIA_NEXT_TRACK.0 } else { VK_MEDIA_PREV_TRACK.0 };
            key(vk, false);
            key(vk, true);
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        shell::na_interface(Box::new(read_media));
    });
}
fn key(vk: u16, up: bool) {
    let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwExtraInfo: shell::KEY_MARK, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } };
    unsafe {
        SendInput(&[i], std::mem::size_of::<INPUT>() as i32);
    }
}
// ================= desenho
#[derive(Clone, Copy)]
struct Pal {
    tint: Cor,
    tile: Cor,
    tile_line: Cor,
    text: Cor,
    text2: Cor,
    off: Cor,
    off_glyph: Cor,
    track: Cor,
    fill: Cor,
    knob_icon: Cor,
}
fn colors() -> Pal {
    if liquid::leopard() {
        return Pal { tint: col(1.0, 1.0, 1.0, 0.96), tile: col(0.0, 0.0, 0.0, 0.045), tile_line: col(0.0, 0.0, 0.0, 0.16), text: col(0.0, 0.0, 0.0, 0.92), text2: col(0.0, 0.0, 0.0, 0.55), off: col(1.0, 1.0, 1.0, 1.0), off_glyph: col(0.25, 0.25, 0.27, 1.0), track: col(0.0, 0.0, 0.0, 0.2), fill: col(0.24, 0.47, 0.87, 1.0), knob_icon: col(0.0, 0.0, 0.0, 0.6) };
    }
    if ui::dark() {
        // Sequoia no escuro, medido numa captura do macOS 15: o módulo é um cinza que clareia o vidro escuro e escurece
        // o claro, com um fio preto em volta; o trilho e os círculos apagados são brancos a 26 % e 23 %
        return Pal { tint: if tahoe() { col(0.11, 0.11, 0.12, 0.42) } else { crate::som::tinta_sequoia(true) }, tile: if tahoe() { col(1.0, 1.0, 1.0, 0.09) } else { col(0.33, 0.33, 0.33, 0.46) }, tile_line: if tahoe() { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.22) }, text: col(1.0, 1.0, 1.0, if tahoe() { 0.94 } else { 0.90 }), text2: col(1.0, 1.0, 1.0, if tahoe() { 0.55 } else { 0.82 }), off: col(1.0, 1.0, 1.0, if tahoe() { 0.16 } else { 0.23 }), off_glyph: col(1.0, 1.0, 1.0, if tahoe() { 0.9 } else { 0.97 }), track: col(1.0, 1.0, 1.0, if tahoe() { 0.14 } else { 0.26 }), fill: col(1.0, 1.0, 1.0, if tahoe() { 0.95 } else { 1.0 }), knob_icon: col(0.0, 0.0, 0.0, 0.55) };
    }
    Pal { tint: if tahoe() { col(0.96, 0.96, 0.97, 0.42) } else { crate::som::tinta_sequoia(false) }, tile: col(1.0, 1.0, 1.0, 0.55), tile_line: col(0.0, 0.0, 0.0, 0.06), text: col(0.0, 0.0, 0.0, 0.88), text2: col(0.0, 0.0, 0.0, 0.50), off: col(0.0, 0.0, 0.0, 0.10), off_glyph: col(0.0, 0.0, 0.0, 0.75), track: col(0.0, 0.0, 0.0, 0.09), fill: col(1.0, 1.0, 1.0, 1.0), knob_icon: col(0.0, 0.0, 0.0, 0.55) }
}
unsafe fn text(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, s: &str, r: RectF, tf: &IDWriteTextFormat, cl: Cor) {
    br.SetColor(&cl);
    dc.DrawText(&w(s), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
pub(crate) unsafe fn sym(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, name: &str, fb: u16, r: RectF, cl: Cor) {
    sym_peso(dc, br, name, fb, r, cl, 0.0);
}
/// o mesmo, com o traço engrossado `peso` px de cada lado: na Central do Sequoia os símbolos são semibold, bem mais
/// cheios que os SVG (peso regular) de icones\simbolos
/// o peso dos SF Symbols da Central: medium, o mais perto das capturas do macOS 26/27 (o traço do Wi-Fi e dos sóis
/// tem ~12 % da altura do símbolo; o regular dos .svg ficava fino e o semibold grosso demais)
/// um SF Symbol da fonte no tamanho de fonte `em` (pt), centrado na caixa `r`, como o macOS desenha os símbolos da
/// Central: cada um no tamanho dele. Sem a fonte (ou nos desenhos próprios), o `sym` encaixado na caixa
pub(crate) unsafe fn sym_em(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, name: &str, fb: u16, r: RectF, em: f32, cl: Cor) {
    if !liquid::leopard() && !liquid::system1() && !name.starts_with("proprio.") && camadas_secundarias(name).is_empty() {
        br.SetColor(&cl);
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        if comum::sf_simbolos::draw_em(&rt, name, ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), em, &br.cast().unwrap(), cc_peso()) {
            return;
        }
    }
    sym(dc, br, name, fb, r, cl);
}
fn cc_peso() -> f32 {
    std::env::var("WACOS_CC_PESO").ok().and_then(|v| v.parse().ok()).unwrap_or(comum::sf_simbolos::MEDIUM)
}
unsafe fn sym_peso(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, name: &str, fb: u16, r: RectF, cl: Cor, peso: f32) {
    br.SetColor(&cl);
    // AirDrop e Organizador Visual: os símbolos da Central do Mac não existem entre os SF Symbols públicos (a pasta
    // icones\simbolos não tem nenhum dos dois), então são desenhados aqui, com o traço do Bluetooth.
    // AirDrop: um ponto no centro e três arcos concêntricos abertos embaixo.
    // Organizador Visual: três quadradinhos cheios em coluna à esquerda e um retângulo arredondado vazado à direita
    if name == "proprio.airdrop" || name == "proprio.organizador" {
        let (cx, cy, hh) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left).min(r.bottom - r.top));
        let wd = hh * if name == "proprio.airdrop" { 0.075 } else { 0.085 } + peso * 2.0;
        if name == "proprio.airdrop" {
            // arcos de 8,6 / 6,0 / 3,4 pt num símbolo de 19 (Finder-Control-Center.png a 2×)
            let raio = hh * 0.475;
            // a abertura embaixo deixa o desenho mais curto embaixo: desce o centro para ficar no meio do quadro
            let cy = cy + raio * 0.146;
            let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() };
            let ss = ui::d2d().CreateStrokeStyle(&props, None).ok();
            for k in [1.0f32, 0.67, 0.35] {
                let rr = raio * k - wd / 2.0;
                let (dx, dy) = (rr * 0.7071, rr * 0.7071);
                if let Ok(g) = ui::d2d().CreatePathGeometry() {
                    if let Ok(sk) = g.Open() {
                        sk.BeginFigure(pt(cx - dx, cy + dy), D2D1_FIGURE_BEGIN_HOLLOW);
                        sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(cx + dx, cy + dy), size: D2D_SIZE_F { width: rr, height: rr }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_LARGE });
                        sk.EndFigure(D2D1_FIGURE_END_OPEN);
                        let _ = sk.Close();
                        dc.DrawGeometry(&g, br, wd, ss.as_ref());
                    }
                }
            }
            dc.FillEllipse(&ell(pt(cx, cy), raio * 0.15, raio * 0.15), br);
        } else {
            let (lw, lh) = (hh * 1.47, hh);
            let (x0, y0) = (cx - lw / 2.0, cy - lh / 2.0);
            let q = lw * 0.15;
            for i in 0..3 {
                let y = y0 + (lh - q) * i as f32 / 2.0;
                dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(x0, y, x0 + q, y + q), radiusX: q * 0.22, radiusY: q * 0.22 }, br);
            }
            // Tahoe: a janela grande é a camada secundária do símbolo. No Sequoia ela é tão branca quanto os quadradinhos
            let caixa = rf(x0 + lw * 0.29 + wd / 2.0, y0 + wd / 2.0, x0 + lw - wd / 2.0, y0 + lh - wd / 2.0);
            let (opaca, raio) = if liquid::on() { (0.55, 0.11) } else { (1.0, 0.08) };
            br.SetColor(&col(cl.r, cl.g, cl.b, cl.a * opaca));
            dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: caixa, radiusX: lw * raio, radiusY: lw * raio }, br, wd, None);
            br.SetColor(&cl);
        }
        return;
    }
    // sun.min.fill (não há no pacote de .svg): o disco cheio com oito pontos em volta, como o "Tela" das capturas
    // (macOS 27 a 2×: disco de 7,5 pt e pontos de 1,5 pt a 6,3 pt do centro, num símbolo de 14)
    if name == "proprio.sol.min" {
        let (cx, cy, hh) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left).min(r.bottom - r.top));
        let k = hh / 14.2;
        dc.FillEllipse(&ell(pt(cx, cy), 3.75 * k, 3.75 * k), br);
        for i in 0..8 {
            let a = i as f32 * std::f32::consts::FRAC_PI_4;
            dc.FillEllipse(&ell(pt(cx + a.cos() * 6.3 * k, cy + a.sin() * 6.3 * k), 0.8 * k, 0.8 * k), br);
        }
        return;
    }
    // Modo Escuro: o símbolo de aparência das capturas (macOS 26 e 27), que não está no pacote: anel grosso, a metade
    // direita cheia e, no meio, um círculo menor com as metades trocadas (22,5 pt; anel de 2,5; miolo de 8,6)
    if name == "proprio.aparencia" {
        let (cx, cy, hh) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left).min(r.bottom - r.top));
        let k = hh / 22.5;
        let (anel, rr, ri) = (2.5 * k, 11.25 * k, 4.3 * k);
        dc.DrawEllipse(&ell(pt(cx, cy), rr - anel / 2.0, rr - anel / 2.0), br, anel, None);
        let rd = rr - anel + 0.3 * k;
        let arco = |sk: &ID2D1GeometrySink, para: Ponto, raio: f32, horario: bool| {
            sk.AddArc(&D2D1_ARC_SEGMENT { point: para, size: D2D_SIZE_F { width: raio, height: raio }, rotationAngle: 0.0, sweepDirection: if horario { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE }, arcSize: D2D1_ARC_SIZE_SMALL });
        };
        if let Ok(g) = ui::d2d().CreatePathGeometry() {
            if let Ok(sk) = g.Open() {
                // a metade direita sem a metade direita do miolo
                sk.BeginFigure(pt(cx, cy - rd), D2D1_FIGURE_BEGIN_FILLED);
                arco(&sk, pt(cx, cy + rd), rd, true);
                sk.AddLine(pt(cx, cy + ri));
                arco(&sk, pt(cx, cy - ri), ri, false);
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                // a metade esquerda do miolo
                sk.BeginFigure(pt(cx, cy - ri), D2D1_FIGURE_BEGIN_FILLED);
                arco(&sk, pt(cx, cy + ri), ri, false);
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sk.Close();
                dc.FillGeometry(&g, br, None);
            }
        }
        return;
    }
    // Captura de Tela no Golden Gate: a janela com a barra de título e a faixa cheia embaixo, como no lugar da Captura
    // em Finder-Control-Center.png (25 × 20 pt, contorno de 1,7 na camada secundária, faixa de 15,7 × 3,5)
    if name == "proprio.captura" && liquid::golden() {
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let k = ((r.right - r.left) / 25.3).min((r.bottom - r.top) / 19.9);
        let (w2, h2, t) = (25.3 * k / 2.0, 19.9 * k / 2.0, 1.7 * k);
        br.SetColor(&col(cl.r, cl.g, cl.b, cl.a * 0.55));
        let fora = rf(cx - w2 + t / 2.0, cy - h2 + t / 2.0, cx + w2 - t / 2.0, cy + h2 - t / 2.0);
        dc.DrawRoundedRectangle(&comum::rr(fora, 3.2 * k, 3.2 * k), br, t, None);
        dc.FillRectangle(&rf(fora.left, cy - h2 + 4.4 * k - t / 2.0, fora.right, cy - h2 + 4.4 * k + t / 2.0), br);
        br.SetColor(&cl);
        let fy = cy - h2 + 12.5 * k;
        dc.FillRoundedRectangle(&comum::rr(rf(cx - 7.85 * k, fy, cx + 7.85 * k, fy + 3.5 * k), 1.1 * k, 1.1 * k), br);
        return;
    }
    // Captura de Tela: o "camera.viewfinder" da Central do macOS 26 (não está entre os SVG de icones\simbolos): a
    // câmera cheia no meio e os quatro cantos de visor em volta, na camada secundária (01_central_de_controle.png)
    if name == "proprio.captura" {
        let (cx, cy, hh) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left).min(r.bottom - r.top));
        let (h, a, wd) = (hh * 0.5, hh * 0.22, hh * 0.085 + peso * 2.0);
        let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() };
        let ss = ui::d2d().CreateStrokeStyle(&props, None).ok();
        br.SetColor(&col(cl.r, cl.g, cl.b, cl.a * 0.55));
        for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let (x0, y0) = (cx + sx * (h - wd / 2.0), cy + sy * (h - wd / 2.0));
            if let Ok(g) = ui::d2d().CreatePathGeometry() {
                if let Ok(sk) = g.Open() {
                    sk.BeginFigure(pt(x0, y0 - sy * a), D2D1_FIGURE_BEGIN_HOLLOW);
                    sk.AddLines(&[pt(x0, y0), pt(x0 - sx * a, y0)]);
                    sk.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sk.Close();
                    dc.DrawGeometry(&g, br, wd, ss.as_ref());
                }
            }
        }
        br.SetColor(&cl);
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        let q = hh * 0.31;
        if !simbolo::draw(&rt, "camera.fill", rf(cx - q, cy - q, cx + q, cy + q), &br.cast().unwrap()) {
            dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(cx - q, cy - q * 0.7, cx + q, cy + q * 0.7), radiusX: q * 0.2, radiusY: q * 0.2 }, br);
        }
        return;
    }
    // Bluetooth desligado: o mesmo símbolo cortado por um risco, com um vão dos dois lados do risco
    if name == "proprio.bluetooth.slash" {
        let (cx, cy, hh) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left).min(r.bottom - r.top));
        let (wd, q) = (hh * 0.095, hh * 0.345);
        let (a, b) = (pt(cx - q, cy - q), pt(cx + q, cy + q));
        // o vão: tudo menos uma faixa ao longo do risco (45 graus)
        let (direita, esquerda, longe) = (wd * 1.25 * std::f32::consts::SQRT_2, wd * 0.95 * std::f32::consts::SQRT_2, hh * 4.0);
        if let Ok(g) = ui::d2d().CreatePathGeometry() {
            if let Ok(sk) = g.Open() {
                for (d, fora) in [(direita, longe), (-esquerda, -longe)] {
                    sk.BeginFigure(pt(cx - longe + d, cy - longe), D2D1_FIGURE_BEGIN_FILLED);
                    sk.AddLines(&[pt(cx + longe + d, cy + longe), pt(cx + longe + fora, cy + longe), pt(cx - longe + fora, cy - longe)]);
                    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                }
                let _ = sk.Close();
                push_geo(dc, &g.cast().unwrap(), 1.0);
                sym_peso(dc, br, "proprio.bluetooth", fb, r, cl, 0.0);
                dc.PopLayer();
            }
        }
        br.SetColor(&cl);
        let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() };
        let ss = ui::d2d().CreateStrokeStyle(&props, None).ok();
        draw_strokes(dc, br, &[(a, b)], wd, ss.as_ref());
        return;
    }
    // Bluetooth e Calculadora: desenhados aqui com a altura e o peso dos símbolos SF (issue #8)
    if name == "proprio.bluetooth" || name == "proprio.calculadora" {
        let (cx, cy, hh) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left).min(r.bottom - r.top));
        let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() };
        let ss = ui::d2d().CreateStrokeStyle(&props, None).ok();
        if name == "proprio.bluetooth" {
            // traço de ~2 pt no símbolo de 18 das capturas (era 1,7)
            let (h, a, wd) = (hh * 0.41, hh * 0.22, hh * 0.105 + peso * 2.0);
            if let Ok(g) = ui::d2d().CreatePathGeometry() {
                if let Ok(sk) = g.Open() {
                    sk.BeginFigure(pt(cx - a, cy - h * 0.5), D2D1_FIGURE_BEGIN_HOLLOW);
                    sk.AddLines(&[pt(cx + a, cy + h * 0.5), pt(cx, cy + h), pt(cx, cy - h), pt(cx + a, cy - h * 0.5), pt(cx - a, cy + h * 0.5)]);
                    sk.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sk.Close();
                    dc.DrawGeometry(&g, br, wd, ss.as_ref());
                }
            }
        } else {
            let (wd, q, arm) = (hh * 0.085 + peso * 2.0, hh * 0.25, hh * 0.15);
            draw_strokes(
                dc,
                br,
                &[
                    (pt(cx - q - arm, cy - q), pt(cx - q + arm, cy - q)),
                    (pt(cx - q, cy - q - arm), pt(cx - q, cy - q + arm)),
                    (pt(cx + q - arm, cy + q), pt(cx + q + arm, cy + q)),
                    (pt(cx + hh * 0.30, cy - hh * 0.40), pt(cx - hh * 0.30, cy + hh * 0.40)),
                ],
                wd,
                ss.as_ref(),
            );
        }
        return;
    }
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    // símbolos em camadas, como o Mac desenha a Central (pedido do broco no Discord: "sections that aren't fully
    // opacity like the timer icon"); o Leopard (10.5) não tinha isso
    let sec = if liquid::leopard() { &[][..] } else { camadas_secundarias(name) };
    // o SF Symbol de verdade, da SF Pro que o usuário baixou da Apple, no peso da Central (sem ela: .svg e Segoe).
    // Leopard e System 1 ficam com os desenhos da época deles
    if peso == 0.0 && sec.is_empty() && !liquid::leopard() && !liquid::system1() && comum::sf_simbolos::draw(&rt, name, r, &br.cast().unwrap(), cc_peso(), 0.0) {
        return;
    }
    // o Wi-Fi fica no traço do SVG: engrossado, os vãos entre os arcos quase somem (no Mac eles aparecem bem)
    if peso > 0.0 && name != "wifi" && sec.is_empty() && simbolo::draw_peso(&rt, name, r, &br.cast().unwrap(), peso) {
        return;
    }
    if simbolo::draw_camadas(&rt, name, r, &br.cast().unwrap(), sec, 0.45) {
        return;
    }
    // sem o SVG: o glifo da Segoe Fluent no tamanho do quadro. Antes era um formato fixo de 14 pt: os controles sem SVG
    // (Alarme, Cronômetro, Terminal...) ficavam miúdos perto dos vizinhos com SVG (issue #99). Um formato por tamanho,
    // em cache (a Central redesenha bastante).
    let s = (r.right - r.left).max(r.bottom - r.top);
    static FMTS: Global<Option<std::collections::HashMap<i32, IDWriteTextFormat>>> = Global::new(None);
    let tf = FMTS.get().get_or_insert_with(Default::default).entry((s * 2.0).round() as i32).or_insert_with(|| {
        // meio ponto de resolução basta
        let tf = ui::format(s, DWRITE_FONT_WEIGHT_NORMAL, true, DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
        tf
    });
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    // nem a fonte nem o desenho próprio pelo nome: o SF Symbol (ou desenho) do glifo da Segoe, e só então a Segoe
    if !simbolo::segoe(&rt, fb, (cx, cy), s, &br.cast().unwrap()) {
        dc.DrawText(&[fb], &*tf, &rf(cx - s / 2.0, cy - s / 2.0, cx + s / 2.0, cy + s / 2.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
}
/// figuras (na ordem dos "M" do .svg de icones\simbolos) que o Mac pinta como camada secundária na Central. Nas
/// capturas de referência (macOS 26 e 27) só os controles de relógio usam isso: o mostrador do Timer sai apagado e o
/// ponteiro cheio; Wi-Fi, AirDrop, Som e Espelhamento continuam de uma cor só, como aqui. Índices conferidos pela
/// caixa de cada figura do .svg (figura 0 do timer = mostrador, 1 = ponteiro).
fn camadas_secundarias(name: &str) -> &'static [usize] {
    match name {
        "timer" => &[0],
        _ => &[],
    }
}
fn rt_of(dc: &ID2D1DeviceContext) -> ID2D1RenderTarget {
    dc.cast().unwrap()
}
unsafe fn leo_grad(dc: &ID2D1DeviceContext, r: RectF, rad: f32, st: &[(f32, Cor)], ellipse: bool) {
    let stops: Vec<D2D1_GRADIENT_STOP> = st.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
    let Ok(gs) = rt_of(dc).CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
    let Ok(lb) = dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(0.0, r.top), endPoint: pt(0.0, r.bottom) }, None, &gs) else { return };
    if ellipse {
        dc.FillEllipse(&ell(pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), (r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0), &lb);
    } else {
        dc.FillRoundedRectangle(&comum::rr(r, rad, rad), &lb);
    }
}
/// gel do Aqua: azul (ligado) ou perolado (desligado), com o brilho forte na metade de cima
unsafe fn leo_gel(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF, rad: f32, blue: bool, ellipse: bool) {
    let st = if blue {
        [(0.0, col(0.66, 0.80, 0.98, 1.0)), (0.5, col(0.38, 0.60, 0.93, 1.0)), (0.5, col(0.22, 0.45, 0.86, 1.0)), (1.0, col(0.56, 0.80, 1.0, 1.0))]
    } else {
        [(0.0, col(1.0, 1.0, 1.0, 1.0)), (0.5, col(0.94, 0.94, 0.94, 1.0)), (0.5, col(0.86, 0.86, 0.86, 1.0)), (1.0, col(0.98, 0.98, 0.98, 1.0))]
    };
    br.SetColor(&col(0.0, 0.0, 0.0, 0.10));
    if ellipse {
        dc.FillEllipse(&ell(pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0 + 1.0), (r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0), br);
    } else {
        dc.FillRoundedRectangle(&comum::rr(rf(r.left, r.top + 1.0, r.right, r.bottom + 1.0), rad, rad), br);
    }
    leo_grad(dc, r, rad, &st, ellipse);
    br.SetColor(&if blue { col(0.12, 0.27, 0.58, 0.9) } else { col(0.0, 0.0, 0.0, 0.40) });
    let e = rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5);
    if ellipse {
        dc.DrawEllipse(&ell(pt((e.left + e.right) / 2.0, (e.top + e.bottom) / 2.0), (e.right - e.left) / 2.0, (e.bottom - e.top) / 2.0), br, 1.0, None);
    } else {
        dc.DrawRoundedRectangle(&comum::rr(e, rad - 0.5, rad - 0.5), br, 1.0, None);
    }
}
fn leo_fmt(size: f32, bold: bool, center: bool) -> IDWriteTextFormat {
    let f = ui::format_face("Lucida Sans Unicode", size, if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL });
    unsafe {
        let _ = comum::cjk::quebrar(&f, if center { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        if center {
            let _ = comum::cjk::alinhar(&f, DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        trimming(&f);
    }
    f
}
unsafe fn trimming(f: &IDWriteTextFormat) {
    let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
    let dots = ui::dw().CreateEllipsisTrimmingSign(f).ok();
    let _ = f.SetTrimming(&t, dots.as_ref());
}
unsafe fn tile(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, r: RectF) {
    let rt = rt_of(dc);
    if liquid::on() {
        let (h, w) = (r.bottom - r.top, r.right - r.left);
        let mut rad = (h / 2.0).min(24.0);
        // macOS 27: cantos maiores nos botões (~27) e no Tocando Agora (~28), menores em Tela e Som (~18)
        if liquid::golden() {
            rad = if w > 200.0 {
                18.0
            } else if h > 100.0 {
                28.0
            } else {
                (h / 2.0).min(27.0)
            };
        }
        liquid::tile(&rt, r, rad, ui::dark(), 1.0);
        return;
    }
    if liquid::leopard() {
        br.SetColor(&p.tile);
        dc.FillRoundedRectangle(&comum::rr(r, 5.0, 5.0), br);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.13));
        dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), 4.5, 4.5), br, 1.0, None);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.07));
        dc.DrawLine(pt(r.left + 5.0, r.top + 1.5), pt(r.right - 5.0, r.top + 1.5), br, 1.0, None);
        return;
    }
    // Sequoia no escuro: uma sombra curta em volta do módulo, só do lado de fora
    if ui::dark() {
        for (d, a) in [(0.5f32, 0.08f32), (1.5, 0.05), (2.5, 0.025)] {
            br.SetColor(&col(0.0, 0.0, 0.0, a));
            dc.DrawRoundedRectangle(&comum::rr(rf(r.left - d, r.top - d, r.right + d, r.bottom + d), TILE_R + d, TILE_R + d), br, 1.0, None);
        }
    }
    br.SetColor(&p.tile);
    dc.FillRoundedRectangle(&comum::rr(r, TILE_R, TILE_R), br);
    br.SetColor(&p.tile_line);
    dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), TILE_R, TILE_R), br, 1.0, None);
}
/// círculo de liga/desliga (azul quando ligado) com o símbolo branco
#[allow(clippy::too_many_arguments)]
unsafe fn circle(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, cc: Ponto, r: f32, on: bool, sy: &str, fb: u16, on_color: Cor) {
    let rt = rt_of(dc);
    if liquid::leopard() {
        leo_gel(dc, br, rf(cc.x - r, cc.y - r, cc.x + r, cc.y + r), r, on, true);
        let s = r * 0.58;
        sym(dc, br, sy, fb, rf(cc.x - s, cc.y - s, cc.x + s, cc.y + s), if on { col(1.0, 1.0, 1.0, 1.0) } else { p.off_glyph });
        return;
    }
    if liquid::on() && !on {
        liquid::tile(&rt, rf(cc.x - r, cc.y - r, cc.x + r, cc.y + r), r, ui::dark(), 1.3);
    } else if liquid::on() {
        br.SetColor(&col(1.0, 1.0, 1.0, 0.97));
        dc.FillEllipse(&ell(cc, r, r), br);
        let s = r * 0.45; // o glifo ocupa ~45% do raio, como no Mac (era 0,62: grande demais, issue #99)
        sym(dc, br, sy, fb, rf(cc.x - s, cc.y - s, cc.x + s, cc.y + s), on_color);
        return;
    } else {
        br.SetColor(&if on { on_color } else { p.off });
        dc.FillEllipse(&ell(cc, r, r), br);
    }
    // Sequoia: o símbolo ocupa ~55% do círculo e é semibold, como nas capturas do Mac (com 45% e o traço regular
    // ficava pequeno e fino); os círculos apagados do Tahoe continuam com 45%
    let sequoia = !liquid::on();
    // (a lua e a saída de áudio um pouco menores, medidas no macOS 15)
    let s = r
        * match sy {
            _ if !sequoia => 0.45,
            "moon.fill" => 0.48,
            "airplay.audio" => 0.52,
            _ => 0.55,
        };
    sym_peso(dc, br, sy, fb, rf(cc.x - s, cc.y - s, cc.x + s, cc.y + s), if on { col(1.0, 1.0, 1.0, 1.0) } else { p.off_glyph }, if sequoia { 0.18 } else { 0.0 });
}
/// controle deslizante grosso do Sequoia: trilho translúcido, parte cheia branca e botão redondo na ponta
unsafe fn slider(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, t: RectF, v: f32, sy: &str, fb: u16) {
    let h = t.bottom - t.top;
    let rad = h / 2.0;
    if liquid::leopard() {
        let (cy, s) = ((t.top + t.bottom) / 2.0, 7.0);
        sym(dc, br, sy, fb, rf(t.left, cy - s, t.left + 2.0 * s, cy + s), p.text2);
        let tr = rf(t.left + 2.0 * s + 10.0, cy - 3.0, t.right - 4.0, cy + 3.0);
        leo_grad(dc, tr, 3.0, &[(0.0, col(0.62, 0.62, 0.64, 1.0)), (1.0, col(0.86, 0.86, 0.87, 1.0))], false);
        let x = tr.left + v.clamp(0.0, 1.0) * (tr.right - tr.left);
        if x > tr.left + 1.0 {
            leo_grad(dc, rf(tr.left, tr.top, x, tr.bottom), 3.0, &[(0.0, col(0.30, 0.52, 0.90, 1.0)), (0.5, col(0.42, 0.66, 0.96, 1.0)), (1.0, col(0.62, 0.82, 1.0, 1.0))], false);
        }
        br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
        dc.DrawRoundedRectangle(&comum::rr(rf(tr.left + 0.5, tr.top + 0.5, tr.right - 0.5, tr.bottom - 0.5), 2.5, 2.5), br, 1.0, None);
        leo_gel(dc, br, rf(x - 8.0, cy - 8.0, x + 8.0, cy + 8.0), 8.0, false, true);
        return;
    }
    if liquid::on() {
        let (cy, s, mid) = ((t.top + t.bottom) / 2.0, 8.0, (t.left + t.right) / 2.0);
        let tw = 219f32.min(t.right - t.left - 2.0 * (2.0 * s + 10.0));
        let tr = rf(mid - tw / 2.0, cy - 2.0, mid + tw / 2.0, cy + 2.0);
        sym(dc, br, sy, fb, rf(tr.left - 10.0 - 2.0 * s, cy - s, tr.left - 10.0, cy + s), p.text);
        sym(dc, br, sy, fb, rf(tr.right + 10.0, cy - s, tr.right + 10.0 + 2.0 * s, cy + s), p.text);
        br.SetColor(&track_color());
        dc.FillRoundedRectangle(&comum::rr(tr, 2.0, 2.0), br);
        let x = tr.left + v.clamp(0.0, 1.0) * (tr.right - tr.left);
        br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        dc.FillRoundedRectangle(&comum::rr(rf(tr.left, tr.top, x.max(tr.left + 4.0), tr.bottom), 2.0, 2.0), br);
        return;
    }
    br.SetColor(&p.track);
    dc.FillRoundedRectangle(&comum::rr(t, rad, rad), br);
    let x = t.left + h + v * (t.right - t.left - h);
    br.SetColor(&p.fill);
    dc.FillRoundedRectangle(&comum::rr(rf(t.left, t.top, x, t.bottom), rad, rad), br);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
    dc.FillEllipse(&ell(pt(x - rad, (t.top + t.bottom) / 2.0 + 0.5), rad + 0.6, rad + 0.6), br);
    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
    dc.FillEllipse(&ell(pt(x - rad, (t.top + t.bottom) / 2.0), rad, rad), br);
    // Sequoia: o símbolo é preto a 36 %. O sol cheio tem 10,6 pt; o alto-falante mostra sempre as três ondas, com as que
    // passam do volume apagadas (medido no macOS 15 com o controle de 22)
    let cinza = col(0.0, 0.0, 0.0, 0.36);
    let cy = (t.top + t.bottom) / 2.0;
    if sy == "sun.max.fill" {
        // desenhado aqui: os raios do Mac são mais curtos e grossos que os do glifo neste tamanho
        let (k, cx) = (h / 22.0, t.left + h * 0.475);
        br.SetColor(&cinza);
        dc.FillEllipse(&ell(pt(cx, cy), 2.7 * k, 2.7 * k), br);
        let raios: Vec<(Ponto, Ponto)> = (0..8)
            .map(|i| {
                let (sen, cos) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                (pt(cx + cos * 4.2 * k, cy + sen * 4.2 * k), pt(cx + cos * 4.8 * k, cy + sen * 4.8 * k))
            })
            .collect();
        let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() };
        draw_strokes(dc, br, &raios, 1.05 * k, ui::d2d().CreateStrokeStyle(&props, None).ok().as_ref());
        return;
    }
    if sy == "speaker.wave.3.fill" {
        let apagadas: &[usize] = if v < 0.005 { &[1, 2, 3] } else if v < 0.34 { &[2, 3] } else if v < 0.67 { &[3] } else { &[] };
        br.SetColor(&cinza);
        if simbolo::draw_camadas(&rt_of(dc), sy, rf(t.left + h * 0.14, cy - h * 0.24, t.left + h * 0.80, cy + h * 0.24), &br.cast().unwrap(), apagadas, 0.3) {
            return;
        }
    }
    let s = h * 0.30;
    sym(dc, br, sy, fb, rf(t.left + h * 0.5 - s, (t.top + t.bottom) / 2.0 - s, t.left + h * 0.5 + s, (t.top + t.bottom) / 2.0 + s), p.knob_icon);
}
/// o mesmo controle de volume do Sequoia da Central de Controle, para o menu Som da barra (as cores e o desenho iguais)
pub(crate) unsafe fn slider_som(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: RectF, v: f32, sy: &str) {
    let p = colors();
    slider(dc, br, &p, t, v.clamp(0.0, 1.0), sy, 0xE767);
}
/// trilho #E8E8E8 (claro) / #232323 (escuro), lido do ControlCenter.car (guia, seção 21)
fn track_color() -> Cor {
    if ui::dark() {
        col(0x23 as f32 / 255.0, 0x23 as f32 / 255.0, 0x23 as f32 / 255.0, 1.0)
    } else {
        col(0xE8 as f32 / 255.0, 0xE8 as f32 / 255.0, 0xE8 as f32 / 255.0, 1.0)
    }
}
/// Acompanhe o tom do bloco, como os símbolos nas pontas do trilho.
/// Branco sobre vidro claro deixava as duas partes indistinguíveis (#1538).
fn tahoe_track(escuro: bool) -> (Cor, Cor) {
    let tom = if escuro { 1.0 } else { 0.04 };
    (col(tom, tom, tom, 0.25), col(tom, tom, tom, 1.0))
}

#[test]
fn contraste_trilho() {
    for (escuro, fundo) in [(true, 0.0), (false, 1.0)] {
        let (vazio, cheio) = tahoe_track(escuro);
        let trilho = vazio.r * vazio.a + fundo * (1.0 - vazio.a);
        assert!((trilho - fundo).abs() > 0.2);
        assert!((cheio.r - trilho).abs() > 0.7);
    }
}
fn motion() -> anim::Panel {
    if c().foto.is_some() {
        return anim::Panel::default();
    }
    let now = anim::now();
    // fechar no meio da abertura sai de onde estava, sem voltar a opaco
    if tahoe() {
        anim::painel_cc(c().open, c().open_at, c().close_at, now)
    } else {
        anim::painel(c().open, c().open_at, c().close_at, now)
    }
}
fn push_opacity(dc: &ID2D1DeviceContext, op: f32, clip: Option<RectF>) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: clip.unwrap_or(rf(-1e7, -1e7, 1e7, 1e7)), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    unsafe { dc.PushLayer(&lp, None) };
}
unsafe fn push_geo(dc: &ID2D1DeviceContext, g: &ID2D1Geometry, op: f32) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(g.clone())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    dc.PushLayer(&lp, None);
    drop(std::mem::ManuallyDrop::into_inner(lp.geometricMask)); // o D2D guarda a própria referência
}
/// a capa em cantos arredondados (preenchendo a caixa)
unsafe fn draw_art(dc: &ID2D1DeviceContext, art: RectF, rad: f32, side: f32) {
    let Some(b) = c().art.clone() else { return };
    let Ok(rg) = ui::d2d().CreateRoundedRectangleGeometry(&comum::rr(art, rad, rad)) else { return };
    push_geo(dc, &rg.cast().unwrap(), 1.0);
    let s = b.GetSize();
    let k = (side / s.width).max(side / s.height);
    let (cx, cy) = ((art.left + art.right) / 2.0, (art.top + art.bottom) / 2.0);
    dc.DrawBitmap(&b, Some(&rf(cx - s.width * k / 2.0, cy - s.height * k / 2.0, cx + s.width * k / 2.0, cy + s.height * k / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
    dc.PopLayer();
}
fn refresh_art(dc: &ID2D1DeviceContext, st: &State) {
    if st.art_new {
        c().art = if st.art.is_empty() { None } else { ui::bitmap(&rt_of(dc), st.art_w, st.art_h, &st.art) };
    }
}
fn paint() {
    let cs = c();
    if !cs.open && !cs.closing && cs.foto.is_none() {
        return;
    }
    // Só as molas desenhadas neste quadro podem pedir o próximo. Antes uma
    // troca de tema ou a saída do Espelhamento deixava o relógio ligado.
    cs.liq.movendo = false;
    cs.esp_movendo = false;
    if tahoe() {
        paint_tahoe();
        return;
    }
    tglass_end(1.0, false);
    let k = sc();
    let (wpx, hpx) = ((PW * k).round() as i32, (panel_h() * k).round() as i32);
    if let Some(fp) = cs.foto {
        cs.s.foto_pos = fp;
    }
    let Some(dc) = ui::gpu_begin(&mut cs.s, wpx, hpx, k) else { return };
    unsafe {
        paint_sequoia(&dc, wpx);
    }
    ui::gpu_end(&mut cs.s);
    if cs.foto.is_some() {
        return;
    }
    let mo = motion();
    let (pvx, pvy) = (wpx as f32 * 0.80, 0.0);
    ui::gpu_scale(&cs.s, mo.scale, pvx, pvy);
    if cs.glass && !liquid::leopard() {
        backdrop::fade(cs.back, mo.fade, mo.scale, pvx, pvy);
    }
    veil_opacity(mo.fade);
}
unsafe fn paint_sequoia(dc: &ID2D1DeviceContext, _wpx: i32) {
    let cs = c();
    let st = snapshot();
    refresh_art(dc, &st);
    let p = colors();
    let mo = motion();
    let Ok(br) = dc.CreateSolidColorBrush(&p.tint, None) else { return };
    let r_ = panel_r();
    let leo = liquid::leopard();
    let ph = panel_h();
    // na foto, o vidro da janela de baixo (o fundo desfocado do backdrop)
    if cs.foto.is_some() && !leo {
        backdrop::foto_vidro(dc, rf(0.0, 0.0, PW, ph), r_, p.tint);
    }
    push_opacity(dc, mo.fade, None);
    // Leopard: as fontes em Lucida (só durante este desenho)
    thread_local! {
        static LEO: (IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat) = {
            let t = leo_fmt(10.0, false, true);
            unsafe {
                let _ = t.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let _ = t.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 12.0, 9.5);
            }
            (leo_fmt(13.0, true, false), leo_fmt(11.0, false, false), t)
        };
    }
    let (tf_bold, tf_small, tf_tile) = if leo { LEO.with(|l| (l.0.clone(), l.1.clone(), l.2.clone())) } else { (cs.tf_bold.clone().unwrap(), cs.tf_small.clone().unwrap(), cs.tf_tile.clone().unwrap()) };
    if leo {
        if !cs.back.0.is_null() && IsWindowVisible(cs.back).as_bool() {
            let _ = ShowWindow(cs.back, SW_HIDE);
        }
        // o menu do 10.5: preso embaixo da barra (topo reto), cantos de baixo arredondados
        if let Ok(pg) = ui::d2d().CreatePathGeometry() {
            if let Ok(sk) = pg.Open() {
                let (w_, h_) = (PW, ph);
                sk.BeginFigure(pt(0.0, 0.0), D2D1_FIGURE_BEGIN_FILLED);
                sk.AddLine(pt(w_, 0.0));
                sk.AddLine(pt(w_, h_ - r_));
                sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(w_ - r_, h_), size: D2D_SIZE_F { width: r_, height: r_ }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
                sk.AddLine(pt(r_, h_));
                sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(0.0, h_ - r_), size: D2D_SIZE_F { width: r_, height: r_ }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sk.Close();
                br.SetColor(&p.tint);
                dc.FillGeometry(&pg, &br, None);
                br.SetColor(&col(0.0, 0.0, 0.0, 0.28));
                dc.DrawGeometry(&pg, &br, 1.0, None);
            }
        }
    } else if !cs.glass && cs.foto.is_none() {
        dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, PW, ph), r_, r_), &br);
    }
    if leo {
    } else if liquid::on() {
        if !backdrop::liquid() {
            liquid::rim0(&rt_of(dc), rf(0.0, 0.0, PW, ph), r_, ui::dark());
        }
    } else {
        br.SetColor(&if ui::dark() { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&comum::rr(rf(0.5, 0.5, PW - 0.5, ph - 0.5), r_, r_), &br, 1.0, None);
        br.SetColor(&if ui::dark() { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&comum::rr(rf(1.5, 1.5, PW - 1.5, ph - 1.5), r_ - 1.0, r_ - 1.0), &br, 1.0, None);
    }
    cs.hits.clear();
    let blue = ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0));
    let hit = |id: HitId, r: RectF| c().hits.push(Hit { id, r, arg: -1 });
    if cs.detail == Some(Det::Espelhar) {
        esp_painel_sequoia(dc, &br, &p, &tf_bold, &tf_small);
        dc.PopLayer();
        return;
    }
    // conectividade
    let conn = rf(M, M, M + COL, M + CONN_H);
    tile(dc, &br, &p, conn);
    let wifi_sub = if st.radio[0] == 0 {
        tr("Desligado")
    } else if !st.ssid.is_empty() {
        st.ssid.clone()
    } else if st.radio[0] == -1 {
        tr("Ethernet")
    } else {
        tr("Não conectado")
    };
    let bt_sub = bt_subtitle(st.radio[1], &cs.bts);
    let air_sub = match st.airdrop {
        2 => tr("Todos"),
        1 => tr("Só Meus Dispositivos"),
        _ => tr("Desativado"),
    };
    let rows = [
        (HitId::WifiBtn, HitId::Wifi, "wifi", 0xE701u16, "Wi‑Fi".to_string(), wifi_sub, st.radio[0] == 1),
        (HitId::BtBtn, HitId::Bt, if st.radio[1] != 1 && !leo && !liquid::on() { "proprio.bluetooth.slash" } else { "proprio.bluetooth" }, 0xE702, "Bluetooth".into(), bt_sub, st.radio[1] == 1),
        (HitId::Airdrop, HitId::Airdrop, "proprio.airdrop", 0xE72D, "AirDrop".into(), air_sub, st.airdrop > 0),
    ];
    for (i, row) in rows.iter().enumerate() {
        let cy = conn.top + 26.0 + i as f32 * 44.0;
        let cc = pt(conn.left + 26.0, cy);
        circle(dc, &br, &p, cc, 15.0, row.6, row.2, row.3, blue);
        text(dc, &br, &row.4, rf(cc.x + 22.0, cy - 15.0, conn.right - 6.0, cy + 1.0), &tf_bold, p.text);
        text(dc, &br, &row.5, rf(cc.x + 22.0, cy + 1.0, conn.right - 6.0, cy + 15.0), &tf_small, p.text2);
        hit(row.0, rf(cc.x - 16.0, cy - 16.0, cc.x + 16.0, cy + 16.0));
        hit(row.1, rf(cc.x + 18.0, cy - 18.0, conn.right, cy + 18.0));
    }
    // Foco
    let x2 = M + COL + G;
    let focus = rf(x2, M, PW - M, M + 65.0);
    tile(dc, &br, &p, focus);
    circle(dc, &br, &p, pt(focus.left + 26.0, (focus.top + focus.bottom) / 2.0), 15.0, st.focus, "moon.fill", 0xE708, col(0.37, 0.36, 0.90, 1.0));
    text(dc, &br, &tr("Foco"), rf(focus.left + 48.0, focus.top, focus.right - 6.0, focus.bottom), &tf_bold, p.text);
    hit(HitId::Focus, focus);
    // Organizador Visual e Espelhar Tela
    let sw = (COL - G) / 2.0;
    let mc = rf(x2, M + 75.0, x2 + sw, M + CONN_H);
    let mir = rf(x2 + sw + G, M + 75.0, PW - M, M + CONN_H);
    for (r, sy, fb, label, id) in [(mc, "proprio.organizador", 0xE7C4u16, tr("Organizador\nVisual"), HitId::Stage), (mir, "rectangle.on.rectangle", 0xEC15, tr("Espelhar\nTela"), HitId::Mirror)] {
        tile(dc, &br, &p, r);
        let aceso = id == HitId::Stage && palco::on();
        if aceso {
            if leo {
                leo_gel(dc, &br, r, 5.0, true, false);
            } else {
                br.SetColor(&col(0.04, 0.47, 1.0, 0.85));
                dc.FillRoundedRectangle(&comum::rr(r, 12.0, 12.0), &br);
            }
        }
        let cx = (r.left + r.right) / 2.0;
        // Sequoia: o símbolo maior e semibold, como no Mac
        let (meio, alto, peso) = if liquid::on() || leo { (10.0, 16.0, 0.0) } else { (10.6, 15.2, 0.18) };
        sym_peso(dc, &br, sy, fb, rf(cx - meio, r.top + 10.5, cx + meio, r.top + 10.5 + alto), if aceso { col(1.0, 1.0, 1.0, 1.0) } else { p.text }, peso);
        text(dc, &br, &label, rf(r.left + 2.0, r.top + 30.0, r.right - 2.0, r.bottom - 4.0), &tf_tile, p.text);
        hit(id, r);
    }
    // Tela (brilho)
    let mut y = M + CONN_H + G;
    let disp = rf(M, y, PW - M, y + BLOCK);
    tile(dc, &br, &p, disp);
    text(dc, &br, &tr("Tela"), rf(disp.left + 12.0, disp.top + 6.0, disp.right - 12.0, disp.top + 26.0), &tf_bold, p.text);
    hit(HitId::Display, rf(disp.left, disp.top, disp.right, disp.top + 28.0));
    let bt = rf(disp.left + 12.0, disp.top + 32.0, disp.right - 12.0, disp.top + 54.0);
    slider(dc, &br, &p, bt, if st.bright >= 0.0 { st.bright } else { 1.0 }, if leo { "sun.max" } else { "sun.max.fill" }, 0xE706);
    if st.bright >= 0.0 {
        hit(HitId::Bright, bt);
    }
    // Som e a saída de áudio
    y += BLOCK + G;
    let snd = rf(M, y, PW - M, y + BLOCK);
    tile(dc, &br, &p, snd);
    text(dc, &br, &tr("Som"), rf(snd.left + 12.0, snd.top + 6.0, snd.right - 12.0, snd.top + 26.0), &tf_bold, p.text);
    hit(HitId::Sound, rf(snd.left, snd.top, snd.right - 50.0, snd.top + 28.0));
    let vt = rf(snd.left + 12.0, snd.top + 32.0, snd.right - 50.0, snd.top + 54.0);
    slider(dc, &br, &p, vt, if st.mute { 0.0 } else { st.volume }, if !leo { "speaker.wave.3.fill" } else if st.mute || st.volume == 0.0 { "speaker.fill" } else { "speaker.wave.2.fill" }, 0xE767);
    hit(HitId::Volume, vt);
    let oc = pt(snd.right - 26.0, (vt.top + vt.bottom) / 2.0);
    circle(dc, &br, &p, oc, 14.0, false, "airplay.audio", 0xE7F5, blue);
    hit(HitId::Output, rf(oc.x - 16.0, oc.y - 16.0, oc.x + 16.0, oc.y + 16.0));
    // Tocando agora
    y += BLOCK + G;
    let med = rf(M, y, PW - M, y + BLOCK);
    tile(dc, &br, &p, med);
    let art = rf(med.left + 10.0, med.top + 10.0, med.left + 54.0, med.top + 54.0);
    if cs.art.is_some() && st.has_media {
        draw_art(dc, art, 7.0, 44.0);
    } else {
        br.SetColor(&p.off);
        let raio = if leo { 7.0 } else { 2.0 };
        dc.FillRoundedRectangle(&comum::rr(art, raio, raio), &br);
        // sem mídia o Sequoia mostra o app Música: o ícone de 17 no meio de um quadrado cinza
        let icone = if leo { None } else { icone_musica(dc) };
        if let Some(b) = &icone {
            let (cx, cy) = ((art.left + art.right) / 2.0, (art.top + art.bottom) / 2.0);
            dc.DrawBitmap(b, Some(&rf(cx - 9.5, cy - 9.5, cx + 9.5, cy + 9.5)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        } else {
            sym(dc, &br, "music.note", 0xEC4F, rf(art.left + 13.0, art.top + 12.0, art.right - 13.0, art.bottom - 12.0), col(1.0, 0.24, 0.33, 1.0));
        }
    }
    let title = if st.has_media && !st.title.is_empty() { st.title.clone() } else if leo { tr("Nada tocando") } else { tr("Música") };
    text(dc, &br, &title, rf(art.right + 10.0, if st.has_media { med.top + 14.0 } else { med.top }, med.right - 70.0, if st.has_media { med.top + 32.0 } else { med.bottom }), &tf_bold, p.text);
    if st.has_media {
        text(dc, &br, &st.artist, rf(art.right + 10.0, med.top + 32.0, med.right - 70.0, med.top + 48.0), &tf_small, p.text2);
    }
    let cy = (med.top + med.bottom) / 2.0;
    let toca = if st.playing { "pause.fill" } else { "play.fill" };
    if leo {
        let ctl = if st.has_media { p.text } else { p.text2 };
        sym(dc, &br, toca, 0xE768, rf(med.right - 58.0, cy - 8.0, med.right - 44.0, cy + 8.0), ctl);
        sym(dc, &br, "forward.fill", 0xE893, rf(med.right - 32.0, cy - 7.0, med.right - 12.0, cy + 7.0), ctl);
    } else {
        // Sequoia: o tocar de 13 de altura, o avançar de 17 de largura; sem mídia só o avançar fica apagado
        sym(dc, &br, toca, 0xE768, rf(med.right - 55.4, cy - 6.6, med.right - 42.2, cy + 6.6), col(p.text.r, p.text.g, p.text.b, if ui::dark() { 0.97 } else { p.text.a }));
        sym(dc, &br, "forward.fill", 0xE893, rf(med.right - 30.8, cy - 6.0, med.right - 14.0, cy + 6.0), col(p.text.r, p.text.g, p.text.b, if st.has_media { 0.97 } else { 0.5 }));
    }
    hit(HitId::Play, rf(med.right - 64.0, med.top, med.right - 38.0, med.bottom));
    hit(HitId::Next, rf(med.right - 38.0, med.top, med.right, med.bottom));
    // Editar controles e Captura de Tela
    y += BLOCK + G;
    let ed = rf(M, y, M + EDIT, y + EDIT);
    tile(dc, &br, &p, ed);
    sym(dc, &br, "slider.horizontal.3", 0xE713, rf(ed.left + 11.0, ed.top + 12.0, ed.right - 11.0, ed.bottom - 12.0), p.text);
    hit(HitId::Edit, ed);
    let shot = rf(M + EDIT + G, y, M + 2.0 * EDIT + G, y + EDIT);
    tile(dc, &br, &p, shot);
    sym(dc, &br, "camera.fill", 0xE722, rf(shot.left + 11.0, shot.top + 11.0, shot.right - 11.0, shot.bottom - 11.0), p.text);
    hit(HitId::Shot, shot);
    dc.PopLayer();
}
/// o ícone do app Música (o do pacote do tema), para o "Tocando agora" sem mídia
fn icone_musica(dc: &ID2D1DeviceContext) -> Option<ID2D1Bitmap> {
    static BMP: Global<Option<(isize, Option<ID2D1Bitmap>)>> = Global::new(None);
    let rt = rt_of(dc);
    let k = ui::chave_alvo(&rt) as isize;
    let g = BMP.get();
    if g.as_ref().map(|x| x.0) != Some(k) {
        let img = Some(ui::pack_icon("Apple Music")).filter(|f| !f.is_empty()).and_then(|f| ui::load_png(&f));
        *g = Some((k, img.and_then(|i| ui::bitmap(&rt, i.w, i.h, &i.px))));
    }
    g.as_ref().and_then(|x| x.1.clone())
}
/// o monitor em que a Central abriu (0: o principal)
static CC_MON: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
fn place() {
    let cs = c();
    if cs.wnd.0.is_null() {
        return;
    }
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // Discord (build-66): aberta pela barra de outro monitor, abre lá (abria sempre no principal)
    let prim = HMONITOR(CC_MON.load(Ordering::Relaxed) as *mut c_void);
    let prim = unsafe {
        let prim = if prim.0.is_null() || !GetMonitorInfoW(prim, &mut mi).as_bool() { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) } else { prim };
        let _ = GetMonitorInfoW(prim, &mut mi);
        prim
    };
    // a escala do monitor onde vai abrir: a da janela ainda pode ser a do outro (abria cortada no de 200 %)
    let k = if cs.foto.is_some() { sc() } else { ui::scale_mon(prim) };
    let (wpx, hpx) = ((panel_w() * k).round() as i32, (panel_h() * k).round() as i32);
    unsafe {
        let barra = if mi.dwFlags & MONITORINFOF_PRIMARY != 0 { menubar::height() } else { menubar::reserved_on(prim) };
        let mut x = mi.rcMonitor.right - wpx - (8.0 * k).round() as i32;
        let mut y = mi.rcMonitor.top + barra + (6.0 * k).round() as i32;
        // Tahoe (seção 40): os módulos começam 12 abaixo da barra e terminam a 14 da borda direita
        if tahoe() {
            x = mi.rcMonitor.right - wpx - ((14.0 - T_M) * k).round() as i32;
            y = mi.rcMonitor.top + barra + ((12.0 - T_M) * k).round() as i32;
        }
        if liquid::leopard() {
            y = mi.rcMonitor.top + barra;
        }
        let baixo = menubar::reserved_bottom(prim);
        if baixo > 0 {
            y = mi.rcMonitor.top.max(mi.rcMonitor.bottom - baixo - hpx - (6.0 * k).round() as i32);
        }
        let _ = SetWindowPos(cs.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(cs.back, cs.wnd, x, y, wpx, hpx, SWP_NOACTIVATE | if liquid::leopard() { SET_WINDOW_POS_FLAGS(0) } else { SWP_SHOWWINDOW });
        if veil_enabled() {
            veil_opacity(motion().fade);
            veil_show(RECT { left: x, top: y, right: x + wpx, bottom: y + hpx }, cs.back);
        } else {
            veil_hide();
        }
    }
    if cs.glass {
        if tahoe() {
            backdrop::set(cs.back, 0.0, 0.0, 0.0, colors().tint);
        } else {
            backdrop::set(cs.back, wpx as f32, hpx as f32, panel_r() * k, colors().tint);
        }
    }
}
// ---- Tahoe: módulo expandido no lugar (guia, seções 47, 53 e 55)
const FOCO_MODOS: [&str; 4] = ["Não Perturbe", "Trabalho", "Sono", "Reduzir Interrupções"];
fn detail_h() -> f32 {
    let cs = c();
    let ssid_vazio = with_st(|s| s.ssid.is_empty());
    let mut h = DET_TOP;
    match cs.detail {
        Some(Det::Wifi) => h += if ssid_vazio { 0.0 } else { DET_HEAD + DET_ROW } + 22.0 + cs.nets.len().clamp(1, 6) as f32 * DET_ROW,
        Some(Det::Bt) => h += DET_HEAD + cs.bts.len().clamp(1, 6) as f32 * DET_ROW,
        Some(Det::Foco) => h += 4.0 * DET_ROW,
        Some(Det::Tela) => h += if mons_visiveis() { mons().len() as f32 * (DET_HEAD + 30.0) } else { 30.0 } + 12.0 + 69.0,
        Some(Det::Som) => h += 30.0 + DET_HEAD + cs.det_outs.len().max(1) as f32 * DET_ROW,
        Some(Det::Espelhar) => h += esp_altura(&crate::espelhar::vista(with_st(|s| s.radio[0]))),
        None => return 0.0,
    }
    h + DET_SEP + DET_LINK + 10.0
}
// ---- Espelhamento de Tela (espelhar.rs): o mesmo conteúdo no módulo do Tahoe e no painel do Sequoia/Leopard
/// os modos do Win+P na ordem do Mac (Espelhar, Estender) e depois os do Windows; o número é o do projetar.rs
const ESP_MODOS: [(usize, &str); 4] = [(1, "Espelhar"), (2, "Estender as Telas"), (0, "Somente Esta Tela"), (3, "Somente a Segunda Tela")];
const ESP_MODO_H: f32 = 24.0;
/// o aviso nunca fica mais baixo que o círculo com folga
const ESP_AVISO_MIN: f32 = 40.0;
/// o aviso de agora (sem Miracast, Wi-Fi desligado): símbolo, frase e explicação
fn esp_aviso(v: &crate::espelhar::Vista) -> Option<(&'static str, u16, String, String)> {
    use crate::espelhar::Estado;
    match v.estado {
        Estado::WifiDesligado => Some(("wifi.slash", 0xEB5E, tr("O Wi‑Fi está desligado"), tr("Ative o Wi‑Fi para procurar telas sem fio."))),
        Estado::SemMiracast => Some(("cable.connector", 0xE839, tr("Este PC não é compatível com o Miracast"), tr("Para espelhar, conecte uma tela ou TV com um cabo."))),
        _ => None,
    }
}
/// os formatos do aviso: quebram linha e começam em cima
fn esp_fmt_aviso() -> (IDWriteTextFormat, IDWriteTextFormat) {
    let quebra = |tamanho: f32, peso: DWRITE_FONT_WEIGHT| {
        let f = ui::fmt(tamanho, peso);
        unsafe {
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_WRAP);
        }
        f
    };
    (quebra(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD), quebra(11.0, DWRITE_FONT_WEIGHT_NORMAL))
}
/// a altura de `s` quebrando linha na largura `larg`
fn esp_alt_texto(tf: &IDWriteTextFormat, s: &str, larg: f32) -> f32 {
    unsafe {
        match ui::dw().CreateTextLayout(&w(s), tf, larg.max(1.0), 1000.0) {
            Ok(tl) => {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = tl.GetMetrics(&mut m);
                m.height.ceil()
            }
            Err(_) => 16.0,
        }
    }
}
/// a largura do texto do aviso (o módulo menos as margens e o círculo)
fn esp_larg_aviso() -> f32 {
    (if tahoe() { T_W - 2.0 * T_M } else { PW - 2.0 * M }) - 28.0 - 34.0
}
/// a altura do aviso, medida: as frases longas (pt, de, ru) quebram em mais linhas
fn esp_aviso_h(t1: &str, t2: &str) -> f32 {
    let (fb, fs) = esp_fmt_aviso();
    let larg = esp_larg_aviso();
    (4.0 + esp_alt_texto(&fb, t1, larg) + 2.0 + esp_alt_texto(&fs, t2, larg) + 8.0).max(ESP_AVISO_MIN)
}
/// a altura do conteúdo, entre o título (DET_TOP) e o "Ajustes de Tela…"
fn esp_altura(v: &crate::espelhar::Vista) -> f32 {
    use crate::espelhar::Estado;
    let mut h = 0.0;
    if v.estado != Estado::WifiDesligado {
        let n = v.telas.len().min(6) as f32;
        if n == 0.0 && v.estado != Estado::SemMiracast {
            h += DET_ROW;
        }
        h += n * DET_ROW;
    }
    if let Some((_, _, t1, t2)) = esp_aviso(v) {
        h += esp_aviso_h(&t1, &t2);
    }
    h + DET_SEP + DET_HEAD + ESP_MODOS.len() as f32 * ESP_MODO_H
}
/// o Espelhamento de Tela aberto e algo girando (procurando ou conectando): o relógio de quadros continua
fn esp_anima() -> bool {
    c().detail == Some(Det::Espelhar) && crate::espelhar::anima(&crate::espelhar::vista(with_st(|s| s.radio[0])))
}
/// as cores do conteúdo em cada tema
struct EspTinta {
    t: Cor,
    t2: Cor,
    off: Cor,
    azul: Cor,
    linha: Cor,
    /// o símbolo no círculo aceso
    branco: Cor,
    /// System 1: círculos com contorno preto (sem cinzas nem cor)
    s1: bool,
}
/// o cata-vento do Mac (NSProgressIndicator): 12 raios, o mais novo cheio e os de trás sumindo, uma volta por segundo
unsafe fn esp_cata_vento(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, c0: Ponto, r: f32, cl: Cor, fase: f64) {
    let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() };
    let ss = ui::d2d().CreateStrokeStyle(&props, None).ok();
    let passo = ((fase * 12.0).floor() as i64).rem_euclid(12);
    for i in 0..12i64 {
        let a = i as f32 * std::f32::consts::TAU / 12.0 - std::f32::consts::FRAC_PI_2;
        let idade = (passo - i).rem_euclid(12) as f32;
        br.SetColor(&col(cl.r, cl.g, cl.b, cl.a * (1.0 - idade / 12.0 * 0.85)));
        let (dx, dy) = (a.cos(), a.sin());
        dc.DrawLine(pt(c0.x + dx * r * 0.42, c0.y + dy * r * 0.42), pt(c0.x + dx * r, c0.y + dy * r), br, r * 0.2, ss.as_ref());
    }
}
/// as telas sem fio (ou o aviso), a organização das telas; devolve o y do fim. `full` é o módulo inteiro (o clique)
#[allow(clippy::too_many_arguments)]
unsafe fn esp_conteudo(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, full: RectF, l_: f32, r_: f32, y0: f32, k: f32, tinta: &EspTinta, tf_row: &IDWriteTextFormat, tf_small: &IDWriteTextFormat) -> f32 {
    use crate::espelhar::Estado;
    let v = crate::espelhar::vista(with_st(|s| s.radio[0]));
    let mut y = y0;
    let hit = |r: RectF, arg: i32| c().hits.push(Hit { id: HitId::DetRow, r, arg });
    let fase = if c().foto.is_some() { 0.0 } else { anim::now() / 1000.0 };
    // o aviso (sem Miracast, Wi-Fi desligado): o círculo com o símbolo, a frase em negrito e a explicação embaixo, as
    // duas quebrando linha na altura medida (em português, alemão e russo a frase ocupa duas linhas)
    let (fb_aviso, fs_aviso) = esp_fmt_aviso();
    let circulo = |cc: Ponto, aceso: bool, a: f32| {
        if tinta.s1 {
            br.SetColor(&col(0.0, 0.0, 0.0, a));
            if aceso {
                dc.FillEllipse(&ell(cc, 13.0, 13.0), br);
            } else {
                dc.DrawEllipse(&ell(cc, 12.5, 12.5), br, 1.0, None);
            }
            return;
        }
        let f = if aceso { tinta.azul } else { tinta.off };
        br.SetColor(&col(f.r, f.g, f.b, f.a * a));
        dc.FillEllipse(&ell(cc, 13.0, 13.0), br);
    };
    let aviso = |sy: &str, fb: u16, t1: &str, t2: &str, y: &mut f32| {
        let cc = pt(l_ + 13.0, *y + 17.0);
        circulo(cc, false, 1.0);
        sym_em(dc, br, sy, fb, rf(cc.x - 7.0, cc.y - 7.0, cc.x + 7.0, cc.y + 7.0), 13.0, tinta.t);
        let larg = esp_larg_aviso();
        let h1 = esp_alt_texto(&fb_aviso, t1, larg);
        let h2 = esp_alt_texto(&fs_aviso, t2, larg);
        let x0 = l_ + 34.0;
        text(dc, br, t1, rf(x0, *y + 4.0, x0 + larg, *y + 4.0 + h1), &fb_aviso, tinta.t);
        text(dc, br, t2, rf(x0, *y + 6.0 + h1, x0 + larg, *y + 6.0 + h1 + h2), &fs_aviso, tinta.t2);
        *y += esp_aviso_h(t1, t2);
    };
    if v.estado != Estado::WifiDesligado {
        let usavel = v.estado != Estado::SemMiracast;
        if v.telas.is_empty() && usavel {
            let cy = y + DET_ROW / 2.0;
            if v.enumerou {
                text(dc, br, &tr("Nenhum dispositivo encontrado"), rf(l_, y, r_, y + DET_ROW), tf_row, tinta.t2);
            } else {
                esp_cata_vento(dc, br, pt(l_ + 13.0, cy), 7.0, tinta.t2, fase);
                text(dc, br, &tr("Procurando…"), rf(l_ + 34.0, y, r_, y + DET_ROW), tf_row, tinta.t2);
            }
            y += DET_ROW;
        }
        for (i, t) in v.telas.iter().take(6).enumerate() {
            let cy = y + DET_ROW / 2.0;
            let cc = pt(l_ + 13.0, cy);
            // sem Miracast a tela aparece (o Windows também lista), mas apagada e sem clique
            let a = if usavel { 1.0 } else { 0.45 };
            circulo(cc, t.conectada, a);
            let sc_ = if t.conectada { tinta.branco } else { tinta.t };
            sym_em(dc, br, crate::espelhar::simbolo(t), 0xE7F4, rf(cc.x - 7.0, cy - 7.0, cc.x + 7.0, cy + 7.0), 13.0, col(sc_.r, sc_.g, sc_.b, sc_.a * a));
            text(dc, br, &t.nome, rf(l_ + 34.0, y, r_ - 24.0, y + DET_ROW), tf_row, col(tinta.t.r, tinta.t.g, tinta.t.b, tinta.t.a * a));
            if v.conectando.as_deref() == Some(t.id.as_str()) {
                esp_cata_vento(dc, br, pt(r_ - 8.0, cy), 7.0, tinta.t2, fase);
            } else if t.conectada {
                sym_em(dc, br, "checkmark", 0xE73E, rf(r_ - 14.0, cy - 6.0, r_ - 2.0, cy + 6.0), 12.0, tinta.t);
            }
            if usavel {
                hit(rf(full.left + 4.0, y, full.right - 4.0, y + DET_ROW), i as i32);
            }
            y += DET_ROW;
        }
    }
    if let Some((sy, fb, t1, t2)) = esp_aviso(&v) {
        aviso(sy, fb, &t1, &t2, &mut y);
    }
    // a organização das telas (os modos do Win+P), com o visto no de agora
    br.SetColor(&tinta.linha);
    dc.FillRectangle(&rf(l_, y + 5.0, r_, y + 5.0 + 1.0 / k), br);
    y += DET_SEP;
    text(dc, br, &tr("Organização"), rf(l_, y, r_, y + DET_HEAD), tf_small, tinta.t2);
    y += DET_HEAD;
    for (m, nome) in ESP_MODOS {
        let ok = v.dois || m == 0;
        let cy = y + ESP_MODO_H / 2.0;
        if v.modo == Some(m) {
            sym_em(dc, br, "checkmark", 0xE73E, rf(l_, cy - 6.0, l_ + 12.0, cy + 6.0), 12.0, if ok { tinta.t } else { tinta.t2 });
        }
        text(dc, br, &tr(nome), rf(l_ + 20.0, y, r_, y + ESP_MODO_H), tf_row, if ok { tinta.t } else { tinta.t2 });
        if ok {
            hit(rf(full.left + 4.0, y, full.right - 4.0, y + ESP_MODO_H), 100 + m as i32);
        }
        y += ESP_MODO_H;
    }
    y
}
/// Sequoia, Leopard (e o System 1 na foto): o Espelhamento de Tela no lugar da grade, num bloco do tamanho do painel
/// que entra numa mola (comum::liquido), como o módulo que se abre no macOS Sonoma
unsafe fn esp_painel_sequoia(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, tf_bold: &IDWriteTextFormat, tf_small: &IDWriteTextFormat) {
    let cs = c();
    let s1 = liquid::system1();
    let leo = liquid::leopard();
    let dt = cs.esp_rel.dt();
    cs.esp_movendo = if s1 || cs.foto.is_some() || anim::reduce_motion() {
        cs.esp.set(1.0);
        false
    } else {
        cs.esp.step(1.0, liquido::tuning(liquido::Tuning::SMOOTH), dt)
    };
    if !cs.esp_movendo {
        cs.esp_rel.parar();
    }
    let e = cs.esp.value.clamp(0.0, 1.1);
    let full = rf(M, M, PW - M, M + detail_h());
    c().hits.push(Hit { id: HitId::DetPanel, r: full, arg: -1 });
    // o bloco cresce um pouco a partir do canto do Espelhar Tela (em cima, à direita) enquanto aparece
    let mut base = Matrix3x2::default();
    dc.GetTransform(&mut base);
    let s_ = 0.94 + 0.06 * e;
    let (ox, oy) = (full.right, full.top);
    let m_ = Matrix3x2 { M11: s_, M12: 0.0, M21: 0.0, M22: s_, M31: ox - ox * s_, M32: oy - oy * s_ };
    dc.SetTransform(&mat::mul(&m_, &base));
    push_opacity(dc, e.min(1.0), None);
    let tinta = if s1 {
        // System 1: preto no branco, sem cinzas
        br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        dc.FillRectangle(&rf(0.0, 0.0, PW, panel_h()), br);
        br.SetColor(&col(0.0, 0.0, 0.0, 1.0));
        dc.DrawRectangle(&rf(0.5, 0.5, PW - 0.5, panel_h() - 0.5), br, 1.0, None);
        EspTinta { t: col(0.0, 0.0, 0.0, 1.0), t2: col(0.0, 0.0, 0.0, 0.7), off: col(1.0, 1.0, 1.0, 1.0), azul: col(0.0, 0.0, 0.0, 1.0), linha: col(0.0, 0.0, 0.0, 1.0), branco: col(1.0, 1.0, 1.0, 1.0), s1: true }
    } else {
        tile(dc, br, p, full);
        let azul = if leo { p.fill } else { ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0)) };
        EspTinta { t: p.text, t2: p.text2, off: p.off, azul, linha: if leo { col(0.0, 0.0, 0.0, 0.16) } else { p.tile_line }, branco: col(1.0, 1.0, 1.0, 1.0), s1: false }
    };
    let (l_, r_) = (full.left + 14.0, full.right - 14.0);
    text(dc, br, &tr("Espelhamento de Tela"), rf(l_, full.top + 10.0, r_, full.top + 34.0), tf_bold, tinta.t);
    let tf_row = if leo { leo_fmt(12.0, false, false) } else { ui::fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL) };
    let mut y = esp_conteudo(dc, br, full, l_, r_, full.top + DET_TOP, sc(), &tinta, &tf_row, tf_small);
    br.SetColor(&tinta.linha);
    dc.FillRectangle(&rf(l_, y + 5.0, r_, y + 5.0 + 1.0 / sc()), br);
    y += DET_SEP;
    text(dc, br, &tr("Ajustes de Tela…"), rf(l_, y, r_, y + DET_LINK), &tf_row, tinta.t);
    c().hits.push(Hit { id: HitId::DetSet, r: rf(full.left + 4.0, y, full.right - 4.0, y + DET_LINK), arg: -1 });
    dc.PopLayer();
    dc.SetTransform(&base);
}
static DET_LOADING: AtomicBool = AtomicBool::new(false);
static DET_LIST: Mutex<(Vec<crate::wifi_barra::WifiNet>, Vec<BtDevice>)> = Mutex::new((Vec::new(), Vec::new()));
/// PR #178: Bluetooth com a bateria (a Central mostra, a barra de menus pode mostrar a dos escolhidos)
#[derive(Clone, Default)]
pub struct BtDevice {
    pub address: u64,
    pub name: String,
    pub connected: bool,
    /// -1: sem leitura
    pub battery: i32,
}
static BT_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static BT_BUSY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static BT_RADIO_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static BT_SCAN_LOCK: Mutex<()> = Mutex::new(());
static BT_REQ: Mutex<BtRefreshQueue> = Mutex::new(BtRefreshQueue::new());
static BT_CHANGE_FOLLOWUP: AtomicBool = AtomicBool::new(false);
fn bt_loading() -> bool {
    BT_ACTIVE.load(Ordering::Relaxed) > 0
}
fn should_poll_bt(detail: Option<Det>, radio_bt: i32, now: u64, last_read: u64) -> bool {
    radio_bt == 1
        && (detail.is_none() || detail == Some(Det::Bt))
        && (last_read == 0 || now.saturating_sub(last_read) >= BT_POLL_OPEN_MS)
}
fn is_bt_device_change_event(wparam: usize) -> bool {
    matches!(wparam, DBT_DEVNODES_CHANGED | DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE)
}
struct BtRefreshQueue {
    running: bool,
    pending: bool,
}
impl BtRefreshQueue {
    const fn new() -> Self {
        Self { running: false, pending: false }
    }
    fn begin_or_queue(&mut self) -> bool {
        if self.running {
            self.pending = true;
            return false;
        }
        self.running = true;
        self.pending = false;
        true
    }
    fn finish_or_continue(&mut self) -> bool {
        if self.pending {
            self.pending = false;
            return true;
        }
        self.running = false;
        false
    }
}
fn schedule_bt_change(h: HWND) {
    if h.0.is_null() || shell::foto() {
        return;
    }
    BT_CHANGE_FOLLOWUP.store(true, Ordering::Relaxed);
    unsafe {
        let _ = SetTimer(h, T_BT_CHANGE, BT_CHANGE_DEBOUNCE_MS, None);
    }
}
pub fn notify_bluetooth_change() {
    if shell::foto() {
        return;
    }
    let w = CC_WND.load(Ordering::Relaxed);
    if w != 0 && with_st(|s| s.radio[1] == 1) {
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(3), LPARAM(0));
        }
    }
}
fn bt_subtitle(radio_state: i32, bts: &[BtDevice]) -> String {
    match radio_state {
        1 => {
            let connected: Vec<&str> = bts.iter().filter(|b| b.connected && !b.name.is_empty()).map(|b| b.name.as_str()).collect();
            match connected.as_slice() {
                [] => tr("Ativado"),
                [one] => (*one).to_string(),
                [first, rest @ ..] => format!("{first} +{}", rest.len()),
            }
        }
        0 => tr("Desativado"),
        -1 => tr("Indisponível"),
        _ => "…".into(),
    }
}
fn refresh_bt_sync(w: isize) {
    BT_ACTIVE.fetch_add(1, Ordering::Relaxed);
    {
        let _lock = BT_SCAN_LOCK.lock().unwrap();
        BT_READ_AT.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
        load_detail_agora(Det::Bt);
    }
    BT_ACTIVE.fetch_sub(1, Ordering::Relaxed);
    if w != 0 {
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(1), LPARAM(0));
        }
    }
}
fn refresh_bt_after_radio(w: isize, on: bool) {
    if w == 0 || shell::foto() {
        return;
    }
    let gen = BT_RADIO_GEN.fetch_add(1, Ordering::Relaxed) + 1;
    std::thread::spawn(move || {
        refresh_bt_sync(w);
        if !on {
            return;
        }
        for delay_ms in [1500u64, 2500u64, 3000u64] {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            if BT_RADIO_GEN.load(Ordering::Relaxed) != gen || with_st(|s| s.radio[1] != 1) {
                return;
            }
            refresh_bt_sync(w);
        }
    });
}
fn toggle_bt_device(dev: BtDevice) {
    if dev.address == 0 {
        open_settings("bluetooth");
        return;
    }
    if shell::foto() {
        return;
    }
    if BT_BUSY.compare_exchange(0, dev.address, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }
    let w = c().wnd.0 as isize;
    paint();
    std::thread::spawn(move || {
        let ci = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut turned_on = false;
        if with_st(|s| s.radio[1] == 0) {
            RADIO_BUSY[1].store(true, Ordering::SeqCst);
            if RADIOS.lock().unwrap()[1].is_none() {
                load_radios(w);
            }
            if let Some(r) = RADIOS.lock().unwrap()[1].clone() {
                if let Ok(op) = r.SetStateAsync(RadioState::On) {
                    let _ = op.get();
                }
                if let Ok(state) = r.State() {
                    turned_on = state == RadioState::On;
                    with_st(|s| s.radio[1] = turned_on as i32);
                }
            }
            RADIO_BUSY[1].store(false, Ordering::SeqCst);
            if turned_on {
                for _ in 0..12 {
                    if comum::btaudio::has_audio_filters(dev.address) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            }
        }
        if !comum::btaudio::has_audio_filters(dev.address) {
            if ci.is_ok() {
                unsafe { CoUninitialize() };
            }
            BT_BUSY.store(0, Ordering::SeqCst);
            unsafe {
                let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(2), LPARAM(0));
            }
            return;
        }
        let currently_connected = comum::btaudio::is_connected(dev.address).unwrap_or(dev.connected);
        let target = if turned_on { true } else { !currently_connected };
        if target != currently_connected {
            let timeout = if target { 8000 } else { 5000 };
            let _ = comum::btaudio::toggle_and_wait(dev.address, target, timeout);
        }
        refresh_bt_sync(w);
        read_fast_agora();
        if ci.is_ok() {
            unsafe { CoUninitialize() };
        }
        BT_BUSY.store(0, Ordering::SeqCst);
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(1), LPARAM(0));
        }
    });
}
/// quando a lista do Bluetooth foi pedida (GetTickCount64)
static BT_READ_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// O Windows publica o nível no nó do dispositivo BLE ou no perfil Hands-Free clássico.
fn read_windows_bt_batteries(devices: &mut Vec<BtDevice>) {
    use comum::windows::Win32::Devices::DeviceAndDriverInstallation::*;
    use comum::windows::Win32::Devices::Properties::*;
    let battery_key = DEVPROPKEY { fmtid: GUID::from_values(0x104ea319, 0x6ee2, 0x4701, [0xbd, 0x47, 0x8d, 0xdb, 0xf4, 0x25, 0xbb, 0xe5]), pid: 2 };
    let address_key = DEVPROPKEY { fmtid: GUID::from_values(0x2bd67d8b, 0x8beb, 0x48d5, [0x87, 0xe0, 0x6c, 0xda, 0x34, 0x28, 0x04, 0x0a]), pid: 1 };
    let name_key = DEVPROPKEY { fmtid: GUID::from_values(0xb725f130, 0x47ef, 0x101a, [0xa5, 0xf1, 0x02, 0x60, 0x8c, 0x9e, 0xeb, 0xac]), pid: 10 };
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    for en in ["BTHENUM", "BTHLE"] {
        let le = en == "BTHLE";
        let enw = HSTRING::from(en);
        unsafe {
            let mut count = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut count, &enw, flags) != CR_SUCCESS || count <= 1 {
                continue;
            }
            let mut ids = vec![0u16; count as usize];
            if CM_Get_Device_ID_ListW(&enw, &mut ids, flags) != CR_SUCCESS {
                continue;
            }
            for id in ids.split(|&c| c == 0).filter(|s| !s.is_empty()) {
                let idz: Vec<u16> = id.iter().copied().chain(std::iter::once(0)).collect();
                let mut node = 0u32;
                if CM_Locate_DevNodeW(&mut node, PCWSTR(idz.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                    continue;
                }
                let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
                if CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) != CR_SUCCESS || (status.0 & DN_STARTED.0) == 0 || (status.0 & DN_DEVICE_DISCONNECTED.0) != 0 {
                    continue;
                }
                let mut ty = DEVPROPTYPE(0);
                let mut level = 0u8;
                let mut size = 1u32;
                if CM_Get_DevNode_PropertyW(node, &battery_key, &mut ty, Some(&mut level as *mut u8), &mut size, 0) != CR_SUCCESS || ty != DEVPROP_TYPE_BYTE || size != 1 || level > 100 {
                    continue;
                }
                let mut text = [0u16; 32];
                size = std::mem::size_of_val(&text) as u32;
                if CM_Get_DevNode_PropertyW(node, &address_key, &mut ty, Some(text.as_mut_ptr() as *mut u8), &mut size, 0) != CR_SUCCESS || ty != DEVPROP_TYPE_STRING {
                    continue;
                }
                let s = from_w(&text);
                if s.len() != 12 {
                    continue;
                }
                let Ok(address) = u64::from_str_radix(&s, 16) else { continue };
                if address == 0 {
                    continue;
                }
                if let Some(found) = devices.iter_mut().find(|d| d.address == address) {
                    if le || found.connected {
                        found.connected = true;
                        found.battery = level as i32;
                    }
                } else if le {
                    let mut name = [0u16; 256];
                    size = std::mem::size_of_val(&name) as u32;
                    if CM_Get_DevNode_PropertyW(node, &name_key, &mut ty, Some(name.as_mut_ptr() as *mut u8), &mut size, 0) == CR_SUCCESS && ty == DEVPROP_TYPE_STRING && name[0] != 0 {
                        devices.push(BtDevice { address, name: from_w(&name), connected: true, battery: level as i32 });
                    }
                }
            }
        }
    }
}
fn read_bt_battery(device: &comum::windows::Devices::Bluetooth::BluetoothLEDevice) -> i32 {
    use comum::windows::Devices::Bluetooth::BluetoothCacheMode;
    use comum::windows::Devices::Bluetooth::GenericAttributeProfile::*;
    use comum::windows::Foundation::AsyncStatus;
    let r = || -> Result<i32> {
        let services = device.GetGattServicesForUuidWithCacheModeAsync(GattServiceUuids::Battery()?, BluetoothCacheMode::Cached)?.get()?;
        if services.Status()? != GattCommunicationStatus::Success {
            return Ok(-1);
        }
        for service in services.Services()? {
            let chars = service.GetCharacteristicsForUuidWithCacheModeAsync(GattCharacteristicUuids::BatteryLevel()?, BluetoothCacheMode::Cached)?.get()?;
            if chars.Status()? != GattCommunicationStatus::Success {
                continue;
            }
            for ch in chars.Characteristics()? {
                let read = ch.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?;
                // até 2 s por leitura (o dispositivo pode estar dormindo)
                let t0 = unsafe { GetTickCount64() };
                while read.Status()? == AsyncStatus::Started && unsafe { GetTickCount64() } - t0 < 2000 {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                if read.Status()? != AsyncStatus::Completed {
                    let _ = read.Cancel();
                    continue;
                }
                let value = read.GetResults()?;
                if value.Status()? != GattCommunicationStatus::Success {
                    continue;
                }
                let buf = value.Value()?;
                if buf.Length()? != 1 {
                    continue;
                }
                let level = comum::windows::Storage::Streams::DataReader::FromBuffer(&buf)?.ReadByte()? as i32;
                if level <= 100 {
                    return Ok(level);
                }
            }
        }
        Ok(-1)
    };
    r().unwrap_or(-1)
}
/// os dispositivos BLE conectados (fones, controles...), com a bateria do Windows ou lida pelo GATT
fn add_bluetooth_devices(devices: &mut Vec<BtDevice>) {
    use comum::windows::Devices::Bluetooth::*;
    use comum::windows::Devices::Enumeration::*;
    use comum::windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    unsafe {
        if RoInitialize(RO_INIT_MULTITHREADED).is_err() {
            return;
        }
    }
    let battery_key = HSTRING::from("System.Devices.BatteryLife");
    let mut r = || -> Result<()> {
        let selector = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected)?;
        let props = comum::windows::Foundation::Collections::IIterable::<HSTRING>::try_from(vec![battery_key.clone()])?;
        let all = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&selector, &props, DeviceInformationKind::AssociationEndpoint)?.get()?;
        for info in all {
            let mut um = || -> Result<()> {
                let device = BluetoothLEDevice::FromIdAsync(&info.Id()?)?.get()?;
                if device.ConnectionStatus()? != BluetoothConnectionStatus::Connected {
                    return Ok(());
                }
                let address = device.BluetoothAddress()?;
                let i = match devices.iter().position(|d| d.address == address) {
                    Some(i) => i,
                    None => {
                        let name = info.Name()?.to_string();
                        if name.is_empty() {
                            return Ok(());
                        }
                        devices.push(BtDevice { address, name, connected: true, battery: -1 });
                        devices.len() - 1
                    }
                };
                devices[i].connected = true;
                if devices[i].battery < 0 {
                    let mut level = 255i32;
                    if let Ok(v) = info.Properties().and_then(|p| p.Lookup(&battery_key)) {
                        if let Ok(pv) = v.cast::<comum::windows::Foundation::IPropertyValue>() {
                            if let Ok(b) = pv.GetUInt8() {
                                level = b as i32;
                            }
                        }
                    }
                    devices[i].battery = if level <= 100 { level } else { read_bt_battery(&device) };
                }
                Ok(())
            };
            let _ = um(); // o dispositivo pode desconectar enquanto a lista está sendo lida
        }
        Ok(())
    };
    let _ = r(); // sem a enumeração BLE: fica a lista do Win32
    unsafe { RoUninitialize() };
}
fn load_detail_agora(kind: Det) {
    unsafe {
        if kind == Det::Wifi {
            let nets = crate::wifi_barra::other_networks();
            DET_LIST.lock().unwrap().0 = nets;
        } else if kind == Det::Bt {
            let mut r: Vec<BtDevice> = Vec::new();
            let sp = BLUETOOTH_DEVICE_SEARCH_PARAMS { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32, fReturnAuthenticated: TRUE, fReturnRemembered: TRUE, fReturnConnected: TRUE, ..Default::default() };
            let mut di = BLUETOOTH_DEVICE_INFO { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
            if let Ok(f) = BluetoothFindFirstDevice(&sp, &mut di) {
                loop {
                    if di.fConnected.as_bool() || di.fRemembered.as_bool() || di.fAuthenticated.as_bool() {
                        r.push(BtDevice { address: di.Address.Anonymous.ullLong, name: from_w(&di.szName), connected: di.fConnected.as_bool(), battery: -1 });
                    }
                    di.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                    if BluetoothFindNextDevice(f, &mut di).is_err() {
                        break;
                    }
                }
                let _ = BluetoothFindDeviceClose(f);
            }
            read_windows_bt_batteries(&mut r);
            if !shell::foto() {
                add_bluetooth_devices(&mut r); // (WinRT: só fora da foto, que roda na thread da interface)
            }
            r.sort_by(|a, b| b.connected.cmp(&a.connected));
            DET_LIST.lock().unwrap().1 = r;
        }
    }
}
fn load_detail(kind: Det) {
    if kind == Det::Bt {
        if shell::foto() {
            BT_ACTIVE.fetch_add(1, Ordering::Relaxed);
            BT_READ_AT.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
            load_detail_agora(Det::Bt);
            BT_ACTIVE.fetch_sub(1, Ordering::Relaxed);
            pega_detail();
            return;
        }
        if !BT_REQ.lock().unwrap().begin_or_queue() {
            return;
        }
        let w = c().wnd.0 as isize;
        std::thread::spawn(move || {
            loop {
                refresh_bt_sync(w);
                if !BT_REQ.lock().unwrap().finish_or_continue() {
                    break;
                }
            }
        });
        return;
    }
    DET_LOADING.store(true, Ordering::Relaxed);
    if shell::foto() {
        load_detail_agora(kind);
        DET_LOADING.store(false, Ordering::Relaxed);
        pega_detail();
        return;
    }
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || {
        load_detail_agora(kind);
        DET_LOADING.store(false, Ordering::Relaxed);
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(1), LPARAM(0));
        }
    });
}
fn pega_detail() {
    let l = DET_LIST.lock().unwrap();
    c().nets = l.0.clone();
    c().bts = l.1.clone();
}
fn open_detail(kind: Det, from: RectF) {
    let cs = c();
    cs.detail = Some(kind);
    cs.detail_at = anim::now();
    cs.detail_from = from;
    if kind == Det::Som {
        cs.det_outs = outputs();
    }
    if kind == Det::Wifi || kind == Det::Bt {
        load_detail(kind);
    }
    if kind == Det::Tela && por_monitor() {
        mons_carregar(); // as telas podem ter mudado desde a última vez
    }
    if kind == Det::Espelhar {
        crate::espelhar::iniciar(cs.wnd, WM_CC_UPDATE);
        cs.esp = liquido::Spring::new(0.0);
        cs.esp_rel.parar();
    }
    place();
    ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
}
fn close_detail() {
    if c().detail.is_none() {
        return;
    }
    if c().detail == Some(Det::Espelhar) {
        crate::espelhar::parar();
    }
    c().detail = None;
    place();
}
/// o modo de Foco ligado (foco_modo) ou -1
fn foco_modo(focus: bool) -> i32 {
    if focus {
        shell::setting("foco_modo", "0").parse::<i32>().unwrap_or(0).clamp(0, 3)
    } else {
        -1
    }
}
/// a medida do fundo da Central (luminância atrás do primeiro bloco), para o claro/escuro adaptável
const LIQ_CHAVE: u64 = 0xCC_0001;
thread_local! {
    /// o claro/escuro do bloco desenhado por último: a cor do texto por cima dele
    static LIQ_TOM: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}
/// um bloco da Central pelo shader do rust-glass: o material REGULAR (THICK nos painéis altos), o toque do
/// PressEffect (cresce, estica para o dedo e acende onde tocou) e o claro/escuro medido
fn liq_piece(r: RectF, rad: f32, k: f32, pieces: &mut Vec<backdrop::Piece>) {
    let cs = c();
    if inside(&r, cs.press) && cs.drag.is_none() {
        cs.pressed_r = r;
    }
    let mat = if r.bottom - r.top > 150.0 { Material::THICK } else { Material::REGULAR };
    let idx = pieces.len().min(31);
    let f = cs.liq.adapta[idx].passo(true, true, cs.liq.dt);
    cs.liq.movendo |= f.movendo;
    cs.liq.escuro = f.darkness;
    LIQ_TOM.with(|t| t.set(f.darkness));
    let mut v = Vidro::new(r, Corner::Radius(rad), mat).darkness(f.darkness);
    let pr = cs.pressed_r;
    if pr.left == r.left && pr.top == r.top && pr.right == r.right && pr.bottom == r.bottom {
        let l = &mut cs.liq;
        let e = liquido::Entrada {
            rect: r,
            held: cs.press.x >= 0.0 && cs.drag.is_none(),
            hovered: inside(&r, cs.hover),
            pressed: std::mem::take(&mut l.desceu),
            pointer: (cs.hover.x >= 0.0).then_some(V2 { x: cs.hover.x, y: cs.hover.y }),
            press_origin: V2 { x: cs.press.x.max(cs.down_pt.x), y: cs.press.y.max(cs.down_pt.y) },
        };
        let a = l.toque.update(&e, 1.0, l.dt);
        l.movendo |= a.movendo;
        // o bloco apertado incha (até 7 pt) e estica para o dedo (até ~18 pt de puxão): nos blocos da borda, o vidro
        // passava da janela da Central (margem de 8 pt) e era cortado reto; fica dentro dela (o bloco em repouso já
        // fora da janela, rolado, fica onde está)
        let lim = rf(r.left.min(1.0), r.top.min(1.0), r.right.max(T_W - 1.0), r.bottom.max(panel_h() - 1.0));
        v.formas[0].rect = liquido::caber_em(a.rect, lim);
        a.aplicar(&mut v);
    }
    let chave = LIQ_CHAVE + idx as u64;
    let b = v.formas[0].rect;
    pieces.push(backdrop::Piece { r: rf(b.left * k, b.top * k, b.right * k, b.bottom * k), radius: rad * k, camadas: vec![backdrop::Camada::Vidro(v, chave)], ..Default::default() });
}
/// o slider da Central (Tela, Som) como o do rust-glass: o trilho e a lente vão para o vidro de trás, onde a lente
/// dobra o trilho de verdade; o botão vira lente ao ser segurado e estica com a aceleração (Thumb)
fn liq_slider(ki: usize, tr_: RectF, v: f32, cy: f32, id: HitId, k_px: f32, pieces: &mut [backdrop::Piece]) {
    let cs = c();
    let held = cs.drag == Some(id);
    let l = &mut cs.liq;
    let k = KN_H / 24.0;
    let rest = V2 { x: 37.0 * k, y: 24.0 * k };
    let lifted = V2 { x: 50.4 * k, y: 34.6 * k };
    let (ox, w) = (tr_.left, tr_.right - tr_.left);
    let (x0, x1) = (rest.x * 0.5, w - rest.x * 0.5);
    let to_x = |v: f32| x0 + (x1 - x0) * v.clamp(0.0, 1.0);
    let d = &mut l.thumbs[ki];
    let mut over = 0.0;
    if held && cs.hover.x >= 0.0 {
        let x = cs.hover.x - ox;
        over = liquido::rubber_band(x - x.clamp(x0, x1), 10.0 * k);
    }
    let target = to_x(v) + over;
    let gap = (d.pos.value - target).abs() / lifted.x;
    let follow = if held { liquido::Tuning::new(0.085 + 0.16 * liquido::smoothstep(0.4, 1.6, gap), 0.92) } else { liquido::Tuning::new(0.30, 0.82) };
    let f = d.step(l.dt, target, follow, held, rest, lifted);
    l.movendo |= f.movendo;
    let px = ox + d.pos.value;
    let th = tr_.bottom - tr_.top;
    let thumb = liquido::thumb_rect(V2 { x: px, y: cy }, &f, k_px);
    let glass = liquido::thumb_glass(thumb, &f, liquido::Cor4::WHITE, k, l.escuro > 0.5);
    // como no macOS 26/27 (e no Slider do rust-glass): parado, o trilho fica sem botão; a lente aparece com o ponteiro
    // em cima ou arrastando (k_hover/k_press, o mesmo fade do caminho sem o vidro) pela presença do vidro. Sem ela à
    // vista o preenchimento vai até o valor real, como no caminho sem o vidro
    let vis = cs.k_hover[ki].max(cs.k_press[ki]).clamp(0.0, 1.0);
    let fx = tr_.left + v.clamp(0.0, 1.0) * (tr_.right - tr_.left);
    let fill = fx + (px - fx) * vis;
    if let Some(p) = pieces.last_mut() {
        let (vazio, cheio) = tahoe_track(l.escuro > 0.5);
        p.camadas.push(backdrop::Camada::Cheio(tr_, th / 2.0, vazio));
        p.camadas.push(backdrop::Camada::Cheio(rf(tr_.left, tr_.top, fill.max(tr_.left + th), tr_.bottom), th / 2.0, cheio));
        if vis > 0.001 {
            let pr = glass.presence;
            p.camadas.push(backdrop::Camada::Lente(glass.presence(pr * vis)));
        }
    }
}
/// 0..1: quanto o bloco apertado cresceu (escala ~1,06, mola ágil)
fn press_grow() -> f32 {
    let cs = c();
    if anim::reduce_motion() {
        return 0.0;
    }
    let now = anim::now();
    if cs.press.x >= 0.0 {
        return anim::spring(((now - cs.press_at) / 1000.0) as f32, 0.5, 0.85);
    }
    let t = ((now - cs.release_at) / 1000.0) as f32;
    if t < 0.6 {
        1.0 - anim::spring(t, 0.5, 0.85)
    } else {
        0.0
    }
}
fn paint_tahoe() {
    let cs = c();
    let k = sc();
    let (w_, h_) = (T_W, panel_h());
    let (wpx, hpx) = ((w_ * k).round() as i32, (h_ * k).round() as i32);
    if let Some(fp) = cs.foto {
        cs.s.foto_pos = fp;
    }
    let Some(dc) = ui::gpu_begin(&mut cs.s, wpx, hpx, k) else { return };
    let mo = motion();
    let mut pieces: Vec<backdrop::Piece> = Vec::new();
    unsafe {
        paint_tahoe_on(&dc, k, w_, mo.fade, &mut pieces);
    }
    ui::gpu_end(&mut cs.s);
    if cs.foto.is_some() {
        return;
    }
    let real = backdrop::real();
    tglass_end(mo.fade, !real);
    veil_opacity(mo.fade);
    let (cx, cy) = (wpx as f32 * 0.80, 0.0);
    ui::gpu_scale(&cs.s, mo.scale, cx, cy);
    if cs.glass {
        if real {
            backdrop::set_pieces(cs.back, wpx as f32, hpx as f32, &pieces, tahoe_tint(), 4.5);
        } else {
            backdrop::set(cs.back, 0.0, 0.0, 0.0, colors().tint);
        }
        backdrop::fade(cs.back, mo.fade, mo.scale, cx, cy);
    }
}
/// vidro "clear" da Central do macOS 26, medido na tela (seções 52 e 60): 31 % de um cinza 0,29 por cima do desfoque
fn tahoe_tint() -> Cor {
    if ui::dark() {
        col(0.29, 0.29, 0.30, 0.31)
    } else {
        col(0.27, 0.27, 0.28, 0.33)
    }
}
/// as fontes da Central do Tahoe e do Golden Gate, medidas nas capturas (CONTROL-CENTER.md, "Tipografia"): títulos
/// em semibold de 12 ("Bluetooth" 57 pt, "Foco" 28, "Not Playing" 67), subtítulos em regular de 11 que quebram em
/// linhas de 14 pt ("Contatos" 47) e "Editar Controles" em regular de 12 (90 pt). Antes: 13 semibold e 11 medium
fn tahoe_fmts() -> (IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat) {
    thread_local!(static F: std::cell::RefCell<Option<(IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat)>> = const { std::cell::RefCell::new(None) });
    F.with(|f| {
        f.borrow_mut()
            .get_or_insert_with(|| {
                let t = ui::fmt(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
                let s = ui::fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL);
                let e = ui::format(12.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
                unsafe {
                    trimming(&t);
                    let _ = s.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                    let _ = comum::cjk::quebrar(&s, DWRITE_WORD_WRAPPING_WRAP);
                    let _ = s.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 14.0, 11.0);
                    trimming(&s);
                    trimming(&e);
                }
                (t, s, e)
            })
            .clone()
    })
}
#[allow(clippy::too_many_lines)]
unsafe fn paint_tahoe_on(dc: &ID2D1DeviceContext, k: f32, w_: f32, fade: f32, pieces: &mut Vec<backdrop::Piece>) {
    let cs = c();
    let st = snapshot();
    refresh_art(dc, &st);
    let dark = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
    // com as animações líquidas e a Central inteira à mostra, sem a camada de opacidade: o desfoque do módulo abrindo
    // lê o que já foi desenhado (o shader não enxerga dentro das camadas do D2D)
    let camada_topo = !(liq_on() && fade >= 0.999);
    if camada_topo {
        push_opacity(dc, fade, None);
    }
    cs.hits.clear();
    tglass_begin();
    // "Animações líquidas": as molas da Central andam pelo relógio do quadro e o vidro escolhe claro/escuro pelo que
    // mede atrás dos blocos (Context::backdrop do rust-glass); o texto segue o vidro
    let liq = liq_on();
    if liq {
        let l = &mut c().liq;
        l.dt = l.rel.dt();
        // cada bloco anda na própria histerese (Context::backdrop, adaptável): passo aqui, medida em liq_piece
        for (i, a) in l.adapta.iter_mut().enumerate() {
            if let Some((m, d)) = comum::liquido_gpu::medida(LIQ_CHAVE + i as u64) {
                a.medida(m, d);
            }
        }
    }
    LIQ_TOM.with(|t| t.set(1.0));
    // o texto segue o vidro do último bloco desenhado (liq_piece muda LIQ_TOM)
    let wt = || {
        let tom = if liq { liquido::lerp(0.04, 1.0, LIQ_TOM.with(|t| t.get())) } else { 1.0 };
        col(tom, tom, tom, 0.96)
    };
    let wt2 = || {
        let tom = if liq { liquido::lerp(0.04, 1.0, LIQ_TOM.with(|t| t.get())) } else { 1.0 };
        col(tom, tom, tom, 0.72)
    };
    let tint = tahoe_tint();
    let blue = ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0));
    let real = backdrop::real();
    let grow = press_grow();
    let em_foto = cs.foto.is_some();
    let (tf_bold, tf_small, tf_tile) = (cs.tf_bold.clone().unwrap(), cs.tf_small.clone().unwrap(), cs.tf_tile.clone().unwrap());
    let (tf_title, tf_sub, tf_edit) = tahoe_fmts();
    let rt = rt_of(dc);
    // uma peça de vidro: vidro (Composição; na foto, o fundo desfocado) e contorno (D2D)
    let piece = |mut r: RectF, mut rad: f32, pieces: &mut Vec<backdrop::Piece>| {
        let cs = c();
        if liq {
            liq_piece(r, rad, k, pieces);
            return;
        }
        let hov = inside(&r, cs.hover);
        let prs = inside(&r, cs.press);
        if prs {
            cs.pressed_r = r;
        }
        if grow > 0.001 && cs.pressed_r.right > cs.pressed_r.left && r.left == cs.pressed_r.left && r.top == cs.pressed_r.top {
            let (gx, gy) = ((r.right - r.left) * 0.03 * grow, (r.bottom - r.top) * 0.03 * grow);
            r = rf(r.left - gx, r.top - gy, r.right + gx, r.bottom + gy);
            rad += gx.min(gy);
        }
        if em_foto {
            backdrop::foto_vidro(dc, r, rad, tint);
        } else {
            let pr = rf(r.left * k, r.top * k, r.right * k, r.bottom * k);
            if real {
                pieces.push(backdrop::Piece { r: pr, radius: rad * k, ..Default::default() });
            } else {
                tglass_rect(pr, rad * k, tint);
            }
        }
        br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.03 } else { 0.06 }));
        dc.FillRoundedRectangle(&comum::rr(r, rad, rad), &br);
        let (lpx, lpy) = if cs.luz.x >= 0.0 { (cs.luz.x, cs.luz.y) } else { (cs.hover.x, cs.hover.y) };
        let (lx, ly) = if hov { (((lpx - r.left) / (r.right - r.left).max(1.0)).clamp(0.0, 1.0), ((lpy - r.top) / (r.bottom - r.top).max(1.0)).clamp(0.0, 1.0)) } else { (-1.0, -1.0) };
        let spec = if hov {
            if prs || grow > 0.5 {
                1.3
            } else {
                1.0
            }
        } else {
            0.0
        };
        liquid::rim(&rt, r, rad, dark, 1.0, spec, lx, ly);
    };
    let circle_btn = |cc: Ponto, r: f32, on: bool, sy: &str, fb: u16, on_color: Cor| {
        if on {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.98));
            dc.FillEllipse(&ell(cc, r, r), &br);
        } else if r <= 24.0 {
            // o círculo da cápsula desligada (o Foco das capturas) não some: 23 % de branco no escuro (macOS 26: 101
            // sobre 55) e 15 % de preto no claro (macOS 27: 155 sobre 182)
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.23) } else { col(0.0, 0.0, 0.0, 0.15) });
            dc.FillEllipse(&ell(cc, r, r), &br);
        }
        // tamanho do símbolo, como um SF Symbol num tamanho de fonte fixo: os redondos têm a mesma altura e os largos
        // ficam mais largos. Medido nas capturas do macOS 26/27: no botão de 64 o Modo Escuro tem 22 pt e o
        // Organizador e o Espelhamento 28 × 20–22 (antes tudo cabia num quadrado de 27); no círculo de 36 das
        // cápsulas o Wi-Fi tem 19 de largura e o Bluetooth 20 de altura (era um quadrado de 18)
        let (sw, sh) = if r > 24.0 { (14.0, 11.0) } else { (10.0, 10.0) };
        // com a SF Pro: 17 pt no círculo das cápsulas (o Wi-Fi sai com 19 de largura, a lua com 17) e 22 pt nos
        // botões 1 × 1 (o Espelhamento com 27 × 22), medidos em Finder-Control-Center.png
        sym_em(dc, &br, sy, fb, rf(cc.x - sw, cc.y - sh, cc.x + sw, cc.y + sh), if r > 24.0 { 22.0 } else { 17.0 }, if on { on_color } else { wt() });
    };
    let hit = |id: HitId, r: RectF, arg: i32| c().hits.push(Hit { id, r, arg });
    let wifi_sub = if st.radio[0] == 0 {
        tr("Desligado")
    } else if !st.ssid.is_empty() {
        st.ssid.clone()
    } else if st.radio[0] == -1 {
        tr("Ethernet")
    } else {
        tr("Não conectado")
    };
    let bt_sub = bt_subtitle(st.radio[1], &cs.bts);
    let air_sub = match st.airdrop {
        2 => tr("Todos"),
        1 => tr("Só Contatos"),
        _ => tr("Desativado"),
    };
    #[allow(clippy::too_many_arguments)]
    let capsule = |r: RectF, btn: HitId, txt: HitId, sy: &str, fb: u16, title: &str, sub: &str, on: bool, on_color: Cor, pieces: &mut Vec<backdrop::Piece>| {
        piece(r, (r.bottom - r.top) / 2.0, pieces);
        let cc = pt(r.left + T_CAP / 2.0, (r.top + r.bottom) / 2.0);
        // círculo de 36 pt dentro da cápsula de 64 (capturas do macOS 26 e 27: 14 pt de folga em cima e embaixo; era 42)
        circle_btn(cc, 18.0, on, sy, fb, on_color);
        // o texto a 56 pt da borda e até 12 pt do fim (CONTROL-CENTER.md: 140 − 56 − 12 = 72 pt). O subtítulo quebra em
        // até duas linhas, como o "Apenas / Contatos" e o "Contacts / Only" das capturas, em vez de cortar em "…"; o
        // bloco título + subtítulo fica no meio da altura (linhas de 16 e 14 pt)
        let (tx, tr_x) = (r.left + 56.0, r.right - 12.0);
        if sub.is_empty() {
            text(dc, &br, title, rf(tx, r.top, tr_x, r.bottom), &tf_title, wt());
        } else {
            let ws = w(sub);
            let lay = ui::dw().CreateTextLayout(&ws, &tf_sub, (tr_x - tx).max(1.0), 1000.0).ok();
            let mut m = DWRITE_TEXT_METRICS::default();
            let linhas = lay.as_ref().map(|l| {
                let _ = l.GetMetrics(&mut m);
                m.lineCount.clamp(1, 2)
            });
            let n = linhas.unwrap_or(1) as f32;
            let top = cc.y - (16.0 + 14.0 * n) / 2.0;
            text(dc, &br, title, rf(tx, top, tr_x, top + 16.0), &tf_title, wt());
            if let Some(l) = &lay {
                let _ = l.SetMaxHeight(14.0 * n);
            }
            // vibrancy (seção 1.2): o texto secundário escuro é "plus-lighter"
            let cor = if dark { col(1.0, 1.0, 1.0, 0.55) } else { wt2() };
            br.SetColor(&cor);
            if dark {
                dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_ADD);
            }
            match &lay {
                Some(l) => dc.DrawTextLayout(pt(tx, top + 16.0), l, &br, D2D1_DRAW_TEXT_OPTIONS_CLIP),
                None => text(dc, &br, sub, rf(tx, top + 16.0, tr_x, top + 30.0), &tf_small, cor),
            }
            if dark {
                dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            }
        }
        let (area_btn, area_txt) = areas_capsula(r, cc, txt != btn);
        hit(btn, area_btn, -1);
        if let Some(a) = area_txt {
            hit(txt, a, -1);
        }
    };
    let circle_c = |r: RectF, id: HitId, sy: &str, fb: u16, on: bool, on_color: Cor, arg: i32, pieces: &mut Vec<backdrop::Piece>| {
        let cr = (r.right - r.left).min(r.bottom - r.top) / 2.0;
        let cc = pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        piece(rf(cc.x - cr, cc.y - cr, cc.x + cr, cc.y + cr), cr, pieces);
        circle_btn(cc, if on { cr - 1.0 } else { cr }, on, sy, fb, on_color);
        hit(id, rf(cc.x - cr, cc.y - cr, cc.x + cr, cc.y + cr), arg);
    };
    let now_playing = |med: RectF, pieces: &mut Vec<backdrop::Piece>| {
        // canto de 31 pt (medido nas duas capturas: o arco do contorno cabe num círculo de 31–31,5) e capa de 40 pt a
        // 14 pt da borda e do alto, canto 9 (AX do macOS 26: "Capas de Álbuns" em x+14; macOS 27: quadro vazio de 40)
        piece(med, 31.0, pieces);
        let art = rf(med.left + 14.0, med.top + 14.0, med.left + 54.0, med.top + 54.0);
        if c().art.is_some() && st.has_media {
            draw_art(dc, art, 9.0, 40.0);
        } else {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.16));
            dc.FillRoundedRectangle(&comum::rr(art, 9.0, 9.0), &br);
        }
        // título e artista num bloco de 31 pt a 64 pt do alto (AX: texto em y+64, 31 de altura, 112 de largura);
        // sem artista o título fica no meio do bloco ("Not Playing" centrado a 79,5 pt no macOS 27)
        let title = if st.has_media && !st.title.is_empty() { st.title.clone() } else { tr("Nada Tocando") };
        let (tl, trr) = (med.left + 14.0, med.right - 14.0);
        if st.has_media && !st.artist.is_empty() {
            text(dc, &br, &title, rf(tl, med.top + 64.0, trr, med.top + 80.0), &tf_title, wt());
            text(dc, &br, &st.artist, rf(tl, med.top + 80.0, trr, med.top + 95.0), &tf_small, wt2());
        } else {
            text(dc, &br, &title, rf(tl, med.top + 71.5, trr, med.top + 87.5), &tf_title, wt());
        }
        // os três botões de 30 pt com o centro a 30, 70 e 110 pt da borda e a 111 do alto (AX do macOS 26; no 27 os
        // mesmos 29/70/111); ◀◀ e ▶▶ de 22 × 12 e o ▶ de 16 × 19 (Finder-Control-Center.png)
        let (my, mcx) = (med.top + 111.0, (med.left + med.right) / 2.0);
        let ctl = if st.has_media { wt() } else { wt2() };
        // o "backward.fill" vem da SF Pro (achado como o espelho do forward.fill); sem a fonte não há .svg dele e a
        // Segoe tinha um |◁ vazado (Discord): o "forward.fill" espelhado, como na Ilha e no widget de música
        let rew = rf(mcx - 51.0, my - 6.0, mcx - 29.0, my + 6.0);
        if comum::sf_simbolos::tem("backward.fill") && !liquid::leopard() {
            sym_em(dc, &br, "backward.fill", 0xE892, rew, 16.5, ctl);
        } else {
            let mut old = Matrix3x2::default();
            dc.GetTransform(&mut old);
            dc.SetTransform(&comum::util::mat::mul(&comum::util::mat::scale(-1.0, 1.0, mcx - 40.0, my), &old));
            sym(dc, &br, "forward.fill", 0xE893, rew, ctl);
            dc.SetTransform(&old);
        }
        if st.playing {
            sym_em(dc, &br, "pause.fill", 0xE768, rf(mcx - 7.0, my - 8.0, mcx + 7.0, my + 8.0), 23.0, ctl);
        } else {
            sym_em(dc, &br, "play.fill", 0xE768, rf(mcx - 8.0, my - 9.5, mcx + 8.0, my + 9.5), 23.0, ctl);
        }
        // ◀◀ ▶▶ em 16,5 pt (22 de largura) e ▶ em 23 pt (19 de altura), como no macOS 27
        sym_em(dc, &br, "forward.fill", 0xE893, rf(mcx + 29.0, my - 6.0, mcx + 51.0, my + 6.0), 16.5, ctl);
        hit(HitId::Prev, rf(mcx - 55.0, my - 15.0, mcx - 25.0, my + 15.0), -1);
        hit(HitId::Play, rf(mcx - 15.0, my - 15.0, mcx + 15.0, my + 15.0), -1);
        hit(HitId::Next, rf(mcx + 25.0, my - 15.0, mcx + 55.0, my + 15.0), -1);
    };
    let draw_track = |tr_: RectF, kx: f32| {
        let rr = (tr_.bottom - tr_.top) / 2.0;
        let (vazio, cheio) = tahoe_track(if liq { LIQ_TOM.with(|t| t.get()) > 0.5 } else { dark });
        br.SetColor(&vazio);
        dc.FillRoundedRectangle(&comum::rr(tr_, rr, rr), &br);
        br.SetColor(&cheio);
        dc.FillRoundedRectangle(&comum::rr(rf(tr_.left, tr_.top, kx.max(tr_.left + 2.0 * rr), tr_.bottom), rr, rr), &br);
    };
    // Tela e Som: blocos largos com trilho fino e ícone nas duas pontas
    #[allow(clippy::too_many_arguments)]
    let bar = |r: RectF, label: &str, head: HitId, track: HitId, v: f32, sl: &str, fl: u16, sr: &str, fr: u16, output: bool, pieces: &mut Vec<backdrop::Piece>| {
        // medidas do AX do macOS 26 (CONTROL-CENTER.md, "Tela e Som"): canto 24 (arco do contorno nas duas
        // capturas; era 26); rótulo a 16 pt e centrado a 18,5 do alto; trilho de 4 pt centrado a 42 do alto.
        // Tela: sol pequeno de 16 com o centro a 23, trilho de 36 até 37 do fim, sol grande de 17 a 23,5 do fim.
        // Som: alto-falante de 10 × 14 em 16–26, trilho de 34 até 77 do fim, alto-falante com ondas de 21 × 16 em
        // 50–71 do fim e o AirPlay de 26 com o centro a 27 do fim
        piece(r, 24.0, pieces);
        text(dc, &br, label, rf(r.left + 16.0, r.top + 10.5, r.right - 16.0, r.top + 26.5), &tf_title, wt());
        hit(head, rf(r.left, r.top, r.right - if output { 50.0 } else { 0.0 }, r.top + 28.0), -1);
        let cy = r.top + 42.0;
        let tr_ = if output {
            // alto-falantes em 15 pt (9 × 13 e 20 × 14 no macOS 27)
            sym_em(dc, &br, sl, fl, rf(r.left + 16.0, cy - 7.0, r.left + 26.0, cy + 7.0), 15.0, wt());
            sym_em(dc, &br, sr, fr, rf(r.right - 71.0, cy - 8.0, r.right - 50.0, cy + 8.0), 15.0, wt());
            rf(r.left + 34.0, cy - 2.0, r.right - 77.0, cy + 2.0)
        } else {
            sym_em(dc, &br, sl, fl, rf(r.left + 15.0, cy - 8.0, r.left + 31.0, cy + 8.0), 16.0, wt());
            sym_em(dc, &br, sr, fr, rf(r.right - 32.0, cy - 8.5, r.right - 15.0, cy + 8.5), 16.0, wt());
            rf(r.left + 36.0, cy - 2.0, r.right - 37.0, cy + 2.0)
        };
        let kx = tr_.left + KN_W / 2.0 + v.clamp(0.0, 1.0) * (tr_.right - tr_.left - KN_W);
        let ki = if track == HitId::Bright { 0 } else { 1 };
        let cs = c();
        if liq {
            liq_slider(ki, tr_, v, cy, track, k, pieces);
        } else {
        // macOS 27 e 26: o botão aparece com o ponteiro em cima (fade) e arrastando vira lente (issue #20). No Tahoe
        // também não há botão parado (01_central_de_controle.png: Tela e Som só com o trilho)
        let k_vis = cs.k_hover[ki].max(cs.k_press[ki]);
        // sem o botão à vista o preenchimento vai até o valor real: em 100% enche o trilho todo,
        // em vez de parar no centro do botão escondido e deixar uma ponta escura (issues #643 #650)
        let fx = tr_.left + v.clamp(0.0, 1.0) * (tr_.right - tr_.left);
        draw_track(tr_, kx + (fx - kx) * (1.0 - k_vis.clamp(0.0, 1.0)));
        if k_vis > 0.001 {
            if k_vis < 0.999 {
                push_opacity(dc, k_vis, None);
            }
            let prs = cs.k_press[ki].clamp(0.0, 1.0);
            let gr = 1.0 + (KN_LENS - 1.0) * prs;
            let (kw, kh) = (KN_W * gr * (1.0 + cs.k_stretch[ki]), KN_H * gr * (1.0 - cs.k_stretch[ki] * 0.35));
            let krad = kh / 2.0;
            let kr = rf(kx - kw / 2.0, cy - kh / 2.0, kx + kw / 2.0, cy + kh / 2.0);
            let krr = comum::rr(kr, krad, krad);
            for sdw in (1..=3).rev() {
                let g = sdw as f32 * 1.1;
                br.SetColor(&col(0.0, 0.0, 0.0, (0.12 + 0.06 * prs) / (sdw + 1) as f32));
                dc.FillRoundedRectangle(&comum::rr(rf(kr.left - g, kr.top - g + 1.5, kr.right + g, kr.bottom + g + 1.5), krad + g, krad + g), &br);
            }
            if prs < 0.999 {
                br.SetColor(&col(1.0, 1.0, 1.0, 1.0 - prs));
                dc.FillRoundedRectangle(&krr, &br);
            }
            if prs > 0.001 {
                if let Ok(geo) = ui::d2d().CreateRoundedRectangleGeometry(&krr) {
                    push_geo(dc, &geo.cast().unwrap(), prs);
                    br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.10 } else { 0.28 }));
                    dc.FillRoundedRectangle(&krr, &br);
                    let mut old = Matrix3x2::default();
                    dc.GetTransform(&mut old);
                    dc.SetTransform(&mat::mul(&mat::scale(1.18, 1.9, kx, cy), &old)); // refração: o trilho ampliado
                    draw_track(tr_, kx);
                    dc.SetTransform(&old);
                    vidro::borda(&rt, kr, krad, 1.0, dark, 1.2, true, 1.0, -1.0, -1.0);
                    dc.PopLayer();
                }
            }
            if k_vis < 0.999 {
                dc.PopLayer();
            }
        }
        }
        hit(track, rf(tr_.left - 2.0, cy - 14.0, tr_.right + 2.0, cy + 14.0), -1);
        if output {
            // círculo de 26 pt com 25 % de branco nos dois modos (macOS 26 escuro e 27 claro); símbolo de 14
            let oc = pt(r.right - 27.0, cy);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.25));
            dc.FillEllipse(&ell(oc, 13.0, 13.0), &br);
            sym_em(dc, &br, "airplay.audio", 0xE7F5, rf(oc.x - 7.0, oc.y - 7.0, oc.x + 7.0, oc.y + 7.0), 13.0, wt());
            hit(HitId::Output, rf(oc.x - 15.0, oc.y - 15.0, oc.x + 15.0, oc.y + 15.0), -1);
        }
    };
    if cs.detail.is_none() {
        c().liq.det = liquido::Surgir::default();
    }
    let mut det_q: Option<liquido::QuadroSurgir> = None;
    let mut det_base = Matrix3x2::default();
    if let Some(det) = cs.detail {
        // o bloco de origem cresce até a largura toda e a altura do conteúdo (mola ~0,25 s, sem quique)
        let e = if anim::reduce_motion() || em_foto { 1.0 } else { anim::spring(((anim::now() - cs.detail_at) / 1000.0) as f32, 0.22, 0.92).min(1.0) };
        let full = rf(T_M, T_M, w_ - T_M, T_M + detail_h());
        let lerp = |a: f32, b: f32| a + (b - a) * e;
        // medido no macOS 26 (guia, "Módulo da Central de Controle expandir"): o bloco ocupa a altura em ~0,05 s e assenta a largura em ~0,25 s. Antes
        // as duas iam juntas na mola lenta e a abertura parecia mole (pedido do broco no Discord: "the animation isn't
        // right"). A altura anda numa mola bem mais curta
        let ev = if anim::reduce_motion() || em_foto { 1.0 } else { anim::spring(((anim::now() - cs.detail_at) / 1000.0) as f32, 0.07, 0.95).min(1.0) };
        let lerp_v = |a: f32, b: f32| a + (b - a) * ev;
        let f0 = cs.detail_from;
        let mut prr = rf(lerp(f0.left, full.left), lerp_v(f0.top, full.top), lerp(f0.right, full.right), lerp_v(f0.bottom, full.bottom));
        let mut ca = ((e - 0.35) / 0.65).clamp(0.0, 1.0);
        if liq {
            // rust-glass popup: centro e tamanho em molas separadas, o conteúdo aparece entre 30 % e 85 % do caminho
            let l = &mut c().liq;
            let q = l.det.passo(true, f0, full, 26.0, l.dt);
            l.movendo |= q.movendo;
            prr = q.shape;
            ca = q.show;
            det_q = Some(q);
        }
        hit(HitId::DetPanel, prr, -1);
        piece(prr, 26.0, pieces);
        // rust-glass popup: o conteúdo no tamanho final, recortado na forma de agora e deslocado 0,6 do caminho do
        // centro; a revelação e o desfoque (10 pt sumindo) entram depois pelo shader
        let foco = det_q.is_some() && !camada_topo;
        if foco {
            let (dx, dy) = (((prr.left + prr.right) - (full.left + full.right)) * 0.3, ((prr.top + prr.bottom) - (full.top + full.bottom)) * 0.3);
            dc.PushAxisAlignedClip(&prr, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            dc.GetTransform(&mut det_base);
            dc.SetTransform(&mat::mul(&mat::trans(dx, dy), &det_base));
        } else {
            push_opacity(dc, ca, Some(prr));
        }
        let (l_, r_) = (full.left + 14.0, full.right - 14.0);
        thread_local!(static TF_T: IDWriteTextFormat = ui::fmt(16.0, DWRITE_FONT_WEIGHT_BOLD));
        let tf_t = TF_T.with(|t| t.clone());
        // as linhas do detalhe (nome, "Ajustes de…", "Nenhuma rede…") à esquerda e no meio da altura, como no Mac:
        // com o formato dos blocos (centrado, em cima) o nome ficava solto no meio (teste ao vivo, 27/11/2026)
        thread_local!(static TF_ROW: IDWriteTextFormat = ui::fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL));
        let tf_row = TF_ROW.with(|t| t.clone());
        let titles = ["Wi‑Fi", "Bluetooth", "Foco", "Tela", "Som", "Espelhamento de Tela"];
        text(dc, &br, &tr(titles[det as usize]), rf(l_, full.top + 10.0, r_ - 60.0, full.top + 34.0), &tf_t, wt());
        let sw = |on: bool| {
            let s = rf(r_ - 54.0, full.top + 10.0, r_, full.top + 34.0);
            br.SetColor(&if on { blue } else { col(1.0, 1.0, 1.0, 0.22) });
            dc.FillRoundedRectangle(&comum::rr(s, 12.0, 12.0), &br);
            let kx = if on { s.right - 20.0 } else { s.left + 20.0 };
            br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            dc.FillRoundedRectangle(&comum::rr(rf(kx - 18.0, s.top + 2.0, kx + 18.0, s.bottom - 2.0), 10.0, 10.0), &br);
            hit(HitId::DetSwitch, s, -1);
        };
        let mut y = full.top + DET_TOP;
        let head = |s: &str, y: &mut f32| {
            text(dc, &br, s, rf(l_, *y, r_, *y + DET_HEAD), &tf_small, wt2());
            *y += DET_HEAD;
        };
        #[allow(clippy::too_many_arguments)]
        let row = |name: &str, sy: &str, fb: u16, on: bool, on_color: Cor, arg: i32, lock: bool, y: &mut f32| {
            let cy = *y + DET_ROW / 2.0;
            let cc = pt(l_ + 13.0, cy);
            br.SetColor(&if on { on_color } else { col(1.0, 1.0, 1.0, 0.18) });
            dc.FillEllipse(&ell(cc, 13.0, 13.0), &br);
            sym_em(dc, &br, sy, fb, rf(cc.x - 7.0, cy - 7.0, cc.x + 7.0, cy + 7.0), 13.0, wt());
            text(dc, &br, name, rf(l_ + 34.0, *y, r_ - if lock { 22.0 } else { 0.0 }, *y + DET_ROW), &tf_row, wt());
            if lock {
                sym_em(dc, &br, "lock.fill", 0xE72E, rf(r_ - 14.0, cy - 6.0, r_ - 2.0, cy + 6.0), 12.0, wt2());
            }
            hit(HitId::DetRow, rf(full.left + 4.0, *y, full.right - 4.0, *y + DET_ROW), arg);
            *y += DET_ROW;
        };
        let tail = |link: &str, y: &mut f32| {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.14));
            dc.FillRectangle(&rf(l_, *y + 5.0, r_, *y + 5.0 + 1.0 / k), &br);
            *y += DET_SEP;
            text(dc, &br, link, rf(l_, *y, r_, *y + DET_LINK), &tf_row, wt());
            hit(HitId::DetSet, rf(full.left + 4.0, *y, full.right - 4.0, *y + DET_LINK), -1);
        };
        let sliderd = |track: HitId, v: f32, sl: &str, fl: u16, sr: &str, fr: u16, y: &mut f32| {
            let cy = *y + 12.0;
            sym_em(dc, &br, sl, fl, rf(l_, cy - 7.0, l_ + 14.0, cy + 7.0), 15.0, wt());
            sym_em(dc, &br, sr, fr, rf(r_ - 16.0, cy - 8.0, r_, cy + 8.0), 15.0, wt());
            let tr_ = rf(l_ + 24.0, cy - 2.5, r_ - 26.0, cy + 2.5);
            let kx = tr_.left + KN_W / 2.0 + v.clamp(0.0, 1.0) * (tr_.right - tr_.left - KN_W);
            draw_track(tr_, kx);
            dc.FillRoundedRectangle(&comum::rr(rf(kx - KN_W / 2.0, cy - KN_H / 2.0, kx + KN_W / 2.0, cy + KN_H / 2.0), KN_H / 2.0, KN_H / 2.0), &br);
            hit(track, rf(tr_.left - 2.0, cy - 14.0, tr_.right + 2.0, cy + 14.0), -1);
            *y += 30.0;
        };
        let (nets, bts) = (cs.nets.clone(), cs.bts.clone());
        let loading = DET_LOADING.load(Ordering::Relaxed);
        match det {
            Det::Wifi => {
                sw(st.radio[0] == 1);
                if !st.ssid.is_empty() {
                    head(&tr("Rede Conhecida"), &mut y);
                    row(&st.ssid, "wifi", 0xE701, true, blue, -1, true, &mut y);
                }
                text(dc, &br, &tr("Outras Redes"), rf(l_, y, r_, y + 22.0), &tf_bold, wt2());
                y += 22.0;
                if nets.is_empty() {
                    text(dc, &br, &tr(if loading { "Procurando…" } else { "Nenhuma rede encontrada" }), rf(l_, y, r_, y + DET_ROW), &tf_row, wt2());
                    y += DET_ROW;
                }
                for (i, n) in nets.iter().take(6).enumerate() {
                    row(&n.ssid, "wifi", 0xE701, false, blue, i as i32, true, &mut y);
                }
                tail(&tr("Ajustes de Wi‑Fi…"), &mut y);
            }
            Det::Bt => {
                sw(st.radio[1] == 1);
                head(&tr("Dispositivos"), &mut y);
                if bts.is_empty() {
                    text(dc, &br, &tr(if bt_loading() { "Procurando…" } else { "Nenhum dispositivo" }), rf(l_, y, r_, y + DET_ROW), &tf_row, wt2());
                    y += DET_ROW;
                }
                let busy = BT_BUSY.load(Ordering::Relaxed);
                for (i, b) in bts.iter().take(6).enumerate() {
                    let ligado = st.radio[1] == 1;
                    let label = if busy != 0 && busy == b.address {
                        format!("…  {}", b.name)
                    } else if ligado && b.connected && b.battery >= 0 {
                        format!("{}%  {}", b.battery, b.name)
                    } else {
                        b.name.clone()
                    };
                    row(&label, "headphones", 0xE702, b.connected && ligado, blue, i as i32, false, &mut y);
                }
                tail(&tr("Ajustes de Bluetooth…"), &mut y);
            }
            Det::Foco => {
                let cur = foco_modo(st.focus);
                let syms = ["moon.fill", "briefcase.fill", "bed.double.fill", "person.crop.circle.fill"];
                for i in 0..4 {
                    row(&tr(FOCO_MODOS[i]), syms[i], 0xE708, cur == i as i32, col(0.37, 0.36, 0.90, 1.0), i as i32, false, &mut y);
                }
                tail(&tr("Ajustes de Foco…"), &mut y);
            }
            Det::Tela => {
                if mons_visiveis() {
                    // um controle por tela, com o nome dela em cima (cc_brilho_por_monitor)
                    for (i, m) in mons().iter().enumerate() {
                        head(&m.nome, &mut y);
                        let cy = y + 12.0;
                        sym(dc, &br, "proprio.sol.min", 0xE706, rf(l_, cy - 7.0, l_ + 14.0, cy + 7.0), wt());
                        sym(dc, &br, "sun.max.fill", 0xE706, rf(r_ - 16.0, cy - 8.0, r_, cy + 8.0), wt());
                        let tr_ = rf(l_ + 24.0, cy - 2.5, r_ - 26.0, cy + 2.5);
                        let kx = tr_.left + KN_W / 2.0 + m.v.clamp(0.0, 1.0) * (tr_.right - tr_.left - KN_W);
                        draw_track(tr_, kx);
                        dc.FillRoundedRectangle(&comum::rr(rf(kx - KN_W / 2.0, cy - KN_H / 2.0, kx + KN_W / 2.0, cy + KN_H / 2.0), KN_H / 2.0, KN_H / 2.0), &br);
                        hit(HitId::BrightMon, rf(tr_.left - 2.0, cy - 14.0, tr_.right + 2.0, cy + 14.0), i as i32);
                        y += 30.0;
                    }
                } else {
                    sliderd(HitId::Bright, if st.bright >= 0.0 { st.bright } else { 1.0 }, "proprio.sol.min", 0xE706, "sun.max.fill", 0xE706, &mut y);
                }
                y += 12.0;
                let cw = (r_ - l_ - 14.0) / 2.0;
                let card = |cr: RectF, sy: &str, fb: u16, name: &str, on: bool, id: HitId| {
                    br.SetColor(&col(1.0, 1.0, 1.0, if on { 0.30 } else { 0.12 }));
                    dc.FillRoundedRectangle(&comum::rr(cr, 14.0, 14.0), &br);
                    sym_em(dc, &br, sy, fb, rf(cr.left + 12.0, cr.top + 10.0, cr.left + 32.0, cr.top + 30.0), 18.0, wt());
                    text(dc, &br, name, rf(cr.left + 12.0, cr.bottom - 28.0, cr.right - 8.0, cr.bottom - 8.0), &tf_tile, wt());
                    hit(id, cr, -1);
                };
                card(rf(l_, y, l_ + cw, y + 69.0), "proprio.aparencia", 0xE793, &tr("Modo Escuro"), dark, HitId::Dark);
                card(rf(r_ - cw, y, r_, y + 69.0), "sun.max", 0xE706, "Night Shift", false, HitId::Night);
                y += 69.0;
                tail(&tr("Ajustes de Tela…"), &mut y);
            }
            Det::Som => {
                sliderd(HitId::Volume, if st.mute { 0.0 } else { st.volume }, "speaker.fill", 0xE74F, "speaker.wave.3.fill", 0xE767, &mut y);
                head(&tr("Saída"), &mut y);
                for (i, o) in cs.det_outs.clone().iter().enumerate() {
                    row(&o.name, "speaker.wave.2.fill", 0xE767, o.def, blue, i as i32, false, &mut y);
                }
                tail(&tr("Ajustes de Som…"), &mut y);
            }
            Det::Espelhar => {
                let tinta = EspTinta { t: wt(), t2: wt2(), off: col(1.0, 1.0, 1.0, 0.18), azul: blue, linha: col(1.0, 1.0, 1.0, 0.14), branco: wt(), s1: false };
                y = esp_conteudo(dc, &br, full, l_, r_, y, k, &tinta, &tf_row, &tf_small);
                tail(&tr("Ajustes de Tela…"), &mut y);
            }
        }
        if foco {
            dc.SetTransform(&det_base);
            dc.PopAxisAlignedClip();
            let q = det_q.unwrap();
            let s_ = prr;
            // sem o shader neste quadro fica o conteúdo nítido (nunca some)
            let _ = comum::liquido_gpu::desfocar_revelando(dc, rf(s_.left + 1.0, s_.top + 1.0, s_.right - 1.0, s_.bottom - 1.0), (q.raio - 1.0).max(0.0), q.blur, q.presence, ca);
        } else {
            dc.PopLayer();
        }
    } else {
        let (mut slots, body_h) = layout_cc();
        if cs.drag_active {
            let did = cs.drag_id.clone();
            slots.sort_by_key(|s| s.c.id == did); // o arrastado por último (por cima)
        }
        for sl in &slots {
            let id = sl.c.id;
            let mut r = sl.r;
            if cs.drag_active && id == cs.drag_id {
                let (hw, hh) = ((r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0);
                r = rf(cs.drag_pt.x - hw, cs.drag_pt.y - hh, cs.drag_pt.x + hw, cs.drag_pt.y + hh);
            }
            match id {
                "wifi" => capsule(r, HitId::WifiBtn, HitId::Wifi, sl.c.sym, sl.c.fb, "Wi‑Fi", &wifi_sub, st.radio[0] == 1, blue, pieces),
                "bluetooth" => capsule(r, HitId::BtBtn, HitId::Bt, sl.c.sym, sl.c.fb, "Bluetooth", &bt_sub, st.radio[1] == 1, blue, pieces),
                "airdrop" => capsule(r, HitId::Airdrop, HitId::Airdrop, sl.c.sym, sl.c.fb, "AirDrop", &air_sub, st.airdrop > 0, blue, pieces),
                "foco" => capsule(r, HitId::Focus, HitId::FocusText, sl.c.sym, sl.c.fb, &tr("Foco"), "", st.focus, col(0.37, 0.36, 0.90, 1.0), pieces),
                // tamanho pequeno: só o círculo, que liga e desliga (como o botão da cápsula)
                "wifi_p" => circle_c(r, HitId::WifiBtn, sl.c.sym, sl.c.fb, st.radio[0] == 1, blue, -1, pieces),
                "bluetooth_p" => circle_c(r, HitId::BtBtn, sl.c.sym, sl.c.fb, st.radio[1] == 1, blue, -1, pieces),
                "airdrop_p" => circle_c(r, HitId::Airdrop, sl.c.sym, sl.c.fb, st.airdrop > 0, blue, -1, pieces),
                "foco_p" => circle_c(r, HitId::Focus, sl.c.sym, sl.c.fb, st.focus, col(0.37, 0.36, 0.90, 1.0), -1, pieces),
                "tocando" => now_playing(r, pieces),
                "tela" => bar(r, &tr("Tela"), HitId::Display, HitId::Bright, if st.bright >= 0.0 { st.bright } else { 1.0 }, "proprio.sol.min", 0xE706, "sun.max.fill", 0xE706, false, pieces),
                "som" => bar(r, &tr("Som"), HitId::Sound, HitId::Volume, if st.mute { 0.0 } else { st.volume }, "speaker.fill", 0xE74F, "speaker.wave.3.fill", 0xE767, true, pieces),
                "mission" => circle_c(r, HitId::Mission, sl.c.sym, sl.c.fb, false, blue, -1, pieces),
                "organizador" => circle_c(r, HitId::Stage, sl.c.sym, sl.c.fb, palco::on(), blue, -1, pieces),
                "espelhar" => circle_c(r, HitId::Mirror, sl.c.sym, sl.c.fb, false, blue, -1, pieces),
                "escuro" => circle_c(r, HitId::Dark, sl.c.sym, sl.c.fb, dark, col(0.1, 0.1, 0.12, 1.0), -1, pieces),
                "captura" => circle_c(r, HitId::Shot, sl.c.sym, sl.c.fb, false, blue, -1, pieces),
                _ => circle_c(r, HitId::Extra, sl.c.sym, sl.c.fb, false, blue, sl.idx as i32, pieces),
            }
        }
        let mut y_end = body_h;
        if cs.editing {
            // lugares vazios onde os controles novos entram: círculos cheios de 64 pt, lisos, sem contorno
            // (Finder-Control-Center-Edit.png: ~20 % de branco por cima do fundo; eram de 60 pt com um fio)
            for rr in 0..EDIT_ROWS {
                for kk in 0..4 {
                    let cx = T_M + kk as f32 * (T_CELL + T_G) + T_CELL / 2.0;
                    let cyy = y_end + T_G + rr as f32 * (T_CAP + T_G) + T_CAP / 2.0;
                    let cr = T_CAP / 2.0;
                    br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.10 } else { 0.20 }));
                    dc.FillEllipse(&ell(pt(cx, cyy), cr, cr), &br);
                }
            }
            y_end += EDIT_ROWS as f32 * (T_CAP + T_G);
            // o "−" de cada controle
            for sl in &slots {
                if cs.drag_active && cs.drag_id == sl.c.id {
                    continue;
                }
                // o "−" de 20 pt com o centro a 8 pt da borda e do alto de qualquer bloco (AX do macOS 26: "Remover"
                // 20 × 20 em x−2, y−2); círculo claro liso com o traço escuro de 8 × 1,5 (Finder-Control-Center-Edit.png)
                let mc = pt(sl.r.left + 8.0, sl.r.top + 8.0);
                br.SetColor(&if dark { col(0.36, 0.36, 0.38, 1.0) } else { col(0.81, 0.79, 0.79, 1.0) });
                dc.FillEllipse(&ell(mc, 10.0, 10.0), &br);
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.92) } else { col(0.12, 0.12, 0.12, 0.92) });
                dc.FillRoundedRectangle(&comum::rr(rf(mc.x - 4.0, mc.y - 0.75, mc.x + 4.0, mc.y + 0.75), 0.75, 0.75), &br);
                hit(HitId::Remove, rf(mc.x - 13.0, mc.y - 13.0, mc.x + 13.0, mc.y + 13.0), sl.idx as i32);
            }
        }
        // Editar Controles: pílula de 24 pt, 16 pt abaixo do último bloco, na largura do texto (regular de 12) mais
        // 11 pt de cada lado: "Editar Controles" 112 pt (macOS 26), "Edit Controls" 94 pt (macOS 27). Editando, o Mac
        // não mostra o botão (o OK fica na galeria)
        if !cs.editing {
            let y7 = y_end + T_EDIT_GAP;
            let ed_label = tr("Editar Controles");
            let ew = (ui::text_width(&tf_edit, &ed_label) + 22.0).ceil().min(w_ - 2.0 * T_M);
            let ed = rf(w_ / 2.0 - ew / 2.0, y7, w_ / 2.0 + ew / 2.0, y7 + T_EDIT);
            piece(ed, T_EDIT / 2.0, pieces);
            text(dc, &br, &ed_label, ed, &tf_edit, wt());
            hit(HitId::Edit, ed, -1);
        }
    }
    if camada_topo {
        dc.PopLayer();
    }
}
// ---- galeria de controles (Editar Controles do macOS 26): janela de vidro ao lado da Central
struct Gal {
    w: HWND,
    back: HWND,
    press_item: i32,
    press_pt: Ponto,
    dragging: bool,
    s: ui::GpuSurface,
    glass: bool,
    open: bool,
    cat: String,
    query: String,
    scroll: f32,
    scroll_m: anim::MomentumScroll,
    content_h: f32,
    hits: Vec<(i32, i32, RectF)>,
    cats: Vec<&'static str>,
    tf: Option<[IDWriteTextFormat; 5]>,
}
static GAL: Global<Option<Gal>> = Global::new(None);
thread_local! {
    /// o relógio da rolagem com inércia da galeria
    static GAL_REL: std::cell::RefCell<comum::liquido::Relogio> = std::cell::RefCell::new(comum::liquido::Relogio::default());
}
fn gal() -> &'static mut Gal {
    GAL.get().get_or_insert_with(|| Gal { w: HWND::default(), back: HWND::default(), press_item: -1, press_pt: pt(0.0, 0.0), dragging: false, s: ui::GpuSurface::default(), glass: false, open: false, cat: String::new(), query: String::new(), scroll: 0.0, scroll_m: anim::MomentumScroll::new(), content_h: 0.0, hits: Vec::new(), cats: Vec::new(), tf: None })
}
const GW: f32 = 600.0;
const GH: f32 = 520.0;
const SW_: f32 = 184.0;
const FOOT: f32 = 48.0;
fn gal_match(ct: &Ctl) -> bool {
    let g = gal();
    if !g.cat.is_empty() && g.cat != ct.cat {
        return false;
    }
    g.query.is_empty() || tr(ct.name).to_lowercase().contains(&g.query.to_lowercase())
}
fn gal_paint() {
    let g = gal();
    if !g.open {
        return;
    }
    let k = ui::scale(g.w);
    let (wpx, hpx) = ((GW * k).round() as i32, (GH * k).round() as i32);
    let Some(dc) = ui::gpu_begin(&mut g.s, wpx, hpx, k) else { return };
    unsafe {
        let dark = ui::dark();
        let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
        let [tf_label, tf_side, tf_head, tf_foot, tf_btn] = g.tf.clone().unwrap();
        let tx = if dark { col(1.0, 1.0, 1.0, 0.94) } else { col(0.0, 0.0, 0.0, 0.86) };
        let tx2 = if dark { col(1.0, 1.0, 1.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.5) };
        // como as folhas do macOS 26: fundo bem mais opaco por cima do desfoque (issue #8)
        br.SetColor(&if !g.glass {
            if dark {
                col(0.16, 0.16, 0.17, 0.96)
            } else {
                col(0.96, 0.96, 0.97, 0.97)
            }
        } else if dark {
            col(0.14, 0.14, 0.16, 0.78)
        } else {
            col(0.97, 0.97, 0.98, 0.80)
        });
        dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, GW, GH), 24.0, 24.0), &br);
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.30) });
        dc.FillRoundedRectangle(&comum::rr(rf(8.0, 8.0, SW_, GH - 8.0), 16.0, 16.0), &br);
        g.hits.clear();
        let sr = rf(18.0, 18.0, SW_ - 10.0, 46.0);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(1.0, 1.0, 1.0, 0.75) });
        dc.FillRoundedRectangle(&comum::rr(sr, 14.0, 14.0), &br);
        sym(&dc, &br, "magnifyingglass", 0xE721, rf(sr.left + 9.0, sr.top + 8.0, sr.left + 21.0, sr.top + 20.0), tx2);
        let q = if g.query.is_empty() { tr("Buscar Controles") } else { g.query.clone() };
        text(&dc, &br, &q, rf(sr.left + 28.0, sr.top, sr.right - 8.0, sr.bottom), &tf_side, if g.query.is_empty() { tx2 } else { tx });
        let mut y = 58.0;
        for i in -1..g.cats.len() as i32 {
            let r = rf(16.0, y, SW_ - 8.0, y + 28.0);
            let sel = if i < 0 { g.cat.is_empty() } else { g.cat == g.cats[i as usize] };
            if sel {
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.08) });
                dc.FillRoundedRectangle(&comum::rr(r, 9.0, 9.0), &br);
            }
            let name = if i < 0 { tr("Todos os Controles") } else { tr(g.cats[i as usize]) };
            text(&dc, &br, &name, rf(r.left + 12.0, r.top, r.right - 6.0, r.bottom), &tf_side, tx);
            g.hits.push((0, i, r));
            y += 29.0;
        }
        let ids = layout_ids();
        let area = rf(SW_ + 8.0, 8.0, GW - 8.0, GH - FOOT);
        dc.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let (x0, cw) = (SW_ + 22.0, (GW - SW_ - 44.0) / 4.0);
        y = 20.0 - g.scroll;
        let top0 = y;
        let rt = rt_of(&dc);
        for cname in g.cats.clone() {
            let list: Vec<usize> = (0..CTLS.len()).filter(|&i| CTLS[i].cat == cname && gal_match(&CTLS[i])).collect();
            if list.is_empty() {
                continue;
            }
            text(&dc, &br, &tr(cname), rf(x0, y, GW - 20.0, y + 22.0), &tf_head, tx);
            y += 28.0;
            for (kk, &li) in list.iter().enumerate() {
                if kk > 0 && kk % 4 == 0 {
                    y += 100.0;
                }
                let ct = &CTLS[li];
                let (cx, cy) = (x0 + (kk % 4) as f32 * cw + cw / 2.0, y + 30.0);
                let inn = ids.iter().any(|x| x == ct.id);
                let shape = if ct.w >= 2 { rf(cx - 46.0, cy - 22.0, cx + 46.0, cy + 22.0) } else { rf(cx - 26.0, cy - 26.0, cx + 26.0, cy + 26.0) };
                liquid::tile(&rt, shape, (shape.bottom - shape.top) / 2.0, dark, 1.3);
                let sb = if ct.w >= 2 { rf(shape.left + 12.0, cy - 9.0, shape.left + 30.0, cy + 9.0) } else { rf(cx - 11.0, cy - 11.0, cx + 11.0, cy + 11.0) };
                sym(&dc, &br, ct.sym, ct.fb, sb, tx);
                if ct.w >= 2 {
                    text(&dc, &br, &tr(ct.name), rf(shape.left + 34.0, shape.top, shape.right - 6.0, shape.bottom), &tf_side, tx);
                }
                text(&dc, &br, &tr(ct.name), rf(cx - cw / 2.0 + 2.0, cy + 30.0, cx + cw / 2.0 - 2.0, cy + 62.0), &tf_label, tx2);
                if inn {
                    let m = pt(shape.right - 4.0, shape.top + 4.0);
                    br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0)));
                    dc.FillEllipse(&ell(m, 8.0, 8.0), &br);
                    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                    draw_polyline(&dc, &br, &[pt(m.x - 3.5, m.y), pt(m.x - 1.0, m.y + 2.5), pt(m.x + 3.5, m.y - 2.5)], 1.6, false, None);
                }
                g.hits.push((1, li as i32, rf(cx - cw / 2.0, y, cx + cw / 2.0, y + 96.0)));
            }
            y += 108.0;
        }
        g.content_h = y + g.scroll - top0;
        dc.PopAxisAlignedClip();
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.08) });
        dc.FillRectangle(&rf(SW_ + 8.0, GH - FOOT, GW - 8.0, GH - FOOT + 1.0), &br);
        text(&dc, &br, &tr("Clique ou arraste um controle para a Central de Controle."), rf(SW_ + 22.0, GH - FOOT, GW - 90.0, GH - 4.0), &tf_foot, tx2);
        let ok = rf(GW - 78.0, GH - FOOT + 10.0, GW - 18.0, GH - 12.0);
        br.SetColor(&ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0)));
        dc.FillRoundedRectangle(&comum::rr(ok, 13.0, 13.0), &br);
        text(&dc, &br, &tr("OK"), ok, &tf_btn, col(1.0, 1.0, 1.0, 1.0));
        g.hits.push((2, 0, ok));
        liquid::rim0(&rt, rf(0.0, 0.0, GW, GH), 24.0, dark);
    }
    ui::gpu_end(&mut g.s);
    if g.glass {
        backdrop::set(g.back, wpx as f32, hpx as f32, 24.0 * k, if ui::dark() { col(0.13, 0.13, 0.15, 0.86) } else { col(0.96, 0.96, 0.98, 0.86) });
    }
}
fn gal_show() {
    let g = gal();
    if g.w.0.is_null() {
        return;
    }
    let mut cats: Vec<&'static str> = Vec::new();
    for ct in CTLS {
        if !cats.contains(&ct.cat) {
            cats.push(ct.cat);
        }
    }
    cats.sort_by_key(|a| tr(a).to_lowercase());
    g.cats = cats;
    g.cat.clear();
    g.query.clear();
    g.scroll = 0.0;
    g.scroll_m.reset(0.0);
    if !g.w.0.is_null() {
        unsafe {
            let _ = KillTimer(g.w, 0x4741);
        }
    }
    g.open = true;
    let k = ui::scale(g.w);
    let (wpx, hpx) = ((GW * k).round() as i32, (GH * k).round() as i32);
    unsafe {
        let mut cr = RECT::default();
        let _ = GetWindowRect(c().wnd, &mut cr);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(c().wnd, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let x = (mi.rcWork.left + 8).max(cr.left - wpx - (18.0 * k).round() as i32);
        let _ = SetWindowPos(g.w, HWND_TOPMOST, x, cr.top, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(g.back, g.w, x, cr.top, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        gal_paint();
        if g.glass {
            backdrop::fade(g.back, 1.0, 1.0, wpx as f32 / 2.0, hpx as f32 / 2.0);
        }
        let _ = ShowWindow(g.w, SW_SHOW);
        let _ = SetForegroundWindow(g.w);
        let _ = SetFocus(g.w);
    }
}
fn gal_hide() {
    let g = gal();
    if !g.open {
        return;
    }
    g.open = false;
    g.scroll_m.reset(0.0);
    unsafe {
        if !g.w.0.is_null() {
            let _ = KillTimer(g.w, 0x4741);
            let _ = ShowWindow(g.w, SW_HIDE);
        }
        if !g.back.0.is_null() {
            let _ = ShowWindow(g.back, SW_HIDE);
        }
    }
}
fn lp_pt(h: HWND, l: LPARAM) -> Ponto {
    let k = ui::scale(h);
    pt(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k)
}
unsafe extern "system" fn gal_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let g = gal();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            gal_paint();
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let p = lp_pt(h, lp);
            for &(kind, v, r) in g.hits.clone().iter() {
                if !inside(&r, p) || (kind == 1 && p.y >= GH - FOOT) {
                    continue;
                }
                match kind {
                    0 => {
                        g.cat = if v < 0 { String::new() } else { g.cats[v as usize].into() };
                        g.scroll = 0.0;
                        g.scroll_m.reset(0.0);
                        let _ = KillTimer(h, 0x4741);
                        gal_paint();
                    }
                    1 => {
                        g.press_item = v;
                        g.press_pt = p;
                        g.dragging = false;
                        SetCapture(h);
                    }
                    _ => end_edit(),
                }
                return LRESULT(0);
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if g.press_item < 0 || wp.0 & 1 == 0 {
                return LRESULT(0);
            }
            let p = lp_pt(h, lp);
            if !g.dragging && (p.x - g.press_pt.x).hypot(p.y - g.press_pt.y) < 6.0 {
                return LRESULT(0);
            }
            g.dragging = true;
            SetCursor(LoadCursorW(None, IDC_HAND).unwrap_or_default());
            let mut sp = POINT { x: get_x_lparam(lp), y: get_y_lparam(lp) };
            let _ = ClientToScreen(h, &mut sp);
            gallery_drag(CTLS[g.press_item as usize].id, sp);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if g.press_item < 0 {
                return LRESULT(0);
            }
            let it = g.press_item;
            g.press_item = -1;
            if GetCapture() == h {
                let _ = ReleaseCapture();
            }
            if g.dragging {
                g.dragging = false;
                let mut sp = POINT { x: get_x_lparam(lp), y: get_y_lparam(lp) };
                let _ = ClientToScreen(h, &mut sp);
                gallery_drop(sp);
            } else {
                toggle_ctl(CTLS[it as usize].id);
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let view = GH - FOOT - 16.0;
            let dz = ((wp.0 >> 16) as u16 as i16) as f32 / 120.0;
            if !anim::springs_on() {
                g.scroll = (g.scroll - dz * 60.0).clamp(0.0, (g.content_h - view).max(0.0));
                g.scroll_m.set_max((g.content_h - view).max(0.0));
                g.scroll_m.reset(g.scroll);
                let _ = KillTimer(h, 0x4741);
                gal_paint();
                return LRESULT(0);
            }
            g.scroll_m.impulse(-dz * 72.0, (g.content_h - view).max(0.0));
            if anim::reduce_motion() {
                g.scroll = g.scroll_m.pos();
                gal_paint();
            } else {
                GAL_REL.with(|r| r.borrow_mut().parar());
                let _ = SetTimer(h, 0x4741, comum::liquido::QUADRO_MS, None);
            }
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == 0x4741 => {
            // o tempo de verdade desde o último tique: com 0,016 fixo a rolagem andava na velocidade dos tiques do timer
            // (15,6 ou 31 ms conforme a resolução do sistema), não do relógio
            let dt = GAL_REL.with(|r| r.borrow_mut().dt());
            let moving = g.scroll_m.step(dt);
            g.scroll = g.scroll_m.pos();
            gal_paint();
            if !moving {
                let _ = KillTimer(h, 0x4741);
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            if wp.0 == 8 {
                g.query.pop();
            } else if wp.0 >= 32 {
                if let Some(ch) = char::from_u32(wp.0 as u32) {
                    g.query.push(ch);
                }
            } else {
                return LRESULT(0);
            }
            g.scroll = 0.0;
            g.scroll_m.reset(0.0);
            let _ = KillTimer(h, 0x4741);
            gal_paint();
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if wp.0 == VK_ESCAPE.0 as usize {
                end_edit();
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == WA_INACTIVE as usize && g.open {
                let to = HWND(lp.0 as *mut c_void);
                if to != c().wnd && to != g.back {
                    log!("galeria: perdeu o foco para {:?}", to.0);
                    end_edit();
                    close();
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_ACTIVATE as isize),
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}
unsafe extern "system" fn noact_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w, l)
}
fn gal_create(hi: HINSTANCE) {
    let g = gal();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(gal_proc), hInstance: hi, lpszClassName: w!("ShellCentralGaleria"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(noact_proc), hInstance: hi, lpszClassName: w!("ShellCentralGaleriaFundo"), ..Default::default() });
        g.w = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentralGaleria"), w!("Controles"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        g.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentralGaleriaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if g.w.0.is_null() || g.back.0.is_null() {
            return;
        }
        g.glass = backdrop::attach(g.back);
        let corner = 1u32;
        let _ = DwmSetWindowAttribute(g.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        let none = 0xFFFF_FFFEu32;
        let _ = DwmSetWindowAttribute(g.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const c_void, 4);
    }
    apps::ours().push(g.w);
    apps::ours().push(g.back);
    g.s.hwnd = g.w;
    gal_formats();
}
fn gal_formats() {
    let tfs = [
        ui::format(10.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER),
        ui::fmt(12.5, DWRITE_FONT_WEIGHT_NORMAL),
        ui::fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
        ui::fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL),
        ui::format(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, DWRITE_TEXT_ALIGNMENT_CENTER),
    ];
    unsafe {
        for tf in &tfs[1..] {
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = comum::cjk::quebrar(tf, DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        let _ = tfs[0].SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    }
    gal().tf = Some(tfs);
}
// ---- arrastar (editando): dentro da Central muda a ordem; da galeria, põe no lugar onde cair
/// prévia com `id` no lugar mais perto de `p` (os outros se rearrumam como no Mac)
fn drag_preview(id: &str, p: Ponto) {
    let h_before = panel_h();
    let mut base = saved_ids();
    base.retain(|x| x != id);
    let mut best = Vec::new();
    let mut bd = f32::MAX;
    for kk in 0..=base.len() {
        let mut v = base.clone();
        v.insert(kk, id.into());
        for sl in layout_cc_for(&v).0 {
            if sl.c.id != id {
                continue;
            }
            let (cx, cy) = ((sl.r.left + sl.r.right) / 2.0, (sl.r.top + sl.r.bottom) / 2.0);
            let dd = (cx - p.x).powi(2) + (cy - p.y).powi(2);
            if dd < bd {
                bd = dd;
                best = v.clone();
            }
        }
    }
    let cs = c();
    cs.preview = best;
    cs.drag_id = id.into();
    cs.drag_pt = p;
    cs.drag_active = true;
    if (panel_h() - h_before).abs() > 0.5 {
        place();
    }
    // o desenho vai no próximo quadro da tela, não a cada movimento do mouse (issue #10)
    if tahoe() {
        ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
    } else {
        paint();
    }
}
fn drag_cancel() {
    let cs = c();
    if !cs.drag_active && cs.preview.is_empty() {
        return;
    }
    cs.drag_active = false;
    cs.preview.clear();
    cs.drag_id.clear();
    place();
    paint();
}
fn drag_commit() {
    let cs = c();
    if !cs.drag_active {
        return;
    }
    let v = std::mem::take(&mut cs.preview);
    cs.drag_active = false;
    cs.drag_id.clear();
    save_layout(&v);
    place();
    paint();
    gal_paint();
}
fn gallery_drag(id: &str, screen: POINT) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(c().wnd, &mut r);
        if !c().open || !PtInRect(&r, screen).as_bool() {
            drag_cancel();
            return;
        }
    }
    let k = sc();
    drag_preview(id, pt((screen.x - r.left) as f32 / k, (screen.y - r.top) as f32 / k));
}
fn gallery_drop(screen: POINT) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(c().wnd, &mut r);
        if c().drag_active && PtInRect(&r, screen).as_bool() {
            drag_commit();
        } else {
            drag_cancel();
        }
    }
}
fn start_edit() {
    if !tahoe() {
        return;
    }
    c().editing = true;
    place();
    paint();
    gal_show();
}
fn end_edit() {
    let cs = c();
    if !cs.editing {
        return;
    }
    log!("central: fim da edição");
    cs.editing = false;
    gal_hide();
    if cs.open {
        place();
        paint();
        unsafe {
            let _ = SetForegroundWindow(cs.wnd);
        }
    }
}
fn toggle_ctl(id: &str) {
    let mut v = layout_ids();
    if let Some(i) = v.iter().position(|x| x == id) {
        v.remove(i);
    } else {
        v.push(id.into());
    }
    save_layout(&v);
    place();
    paint();
    gal_paint();
}
/// issue #154: liga ou desliga o HDR (cor avançada do Windows) nas telas que aceitam, como o atalho do Seelen e do
/// MyDockFinder. Se alguma está com HDR, desliga em todas; senão, liga. Sem tela HDR: false (abre os Ajustes de Tela).
fn alterna_hdr() -> bool {
    use comum::windows::Win32::Devices::Display::*;
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS || np == 0 {
            return false;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return false;
        }
        paths.truncate(np as usize);
        let mut aceitam = Vec::new();
        let mut algum_ligado = false;
        for p in &paths {
            let mut gi = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
            gi.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
            gi.header.size = std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32;
            gi.header.adapterId = p.targetInfo.adapterId;
            gi.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut gi.header) != ERROR_SUCCESS.0 as i32 {
                continue;
            }
            let bits = gi.Anonymous.value;
            if bits & 1 == 0 {
                continue; // advancedColorSupported
            }
            aceitam.push(p.targetInfo);
            if bits & 2 != 0 {
                algum_ligado = true; // advancedColorEnabled
            }
        }
        if aceitam.is_empty() {
            return false;
        }
        for t in &aceitam {
            let mut ss = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE::default();
            ss.header.r#type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
            ss.header.size = std::mem::size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>() as u32;
            ss.header.adapterId = t.adapterId;
            ss.header.id = t.id;
            ss.Anonymous.value = if algum_ligado { 0 } else { 1 }; // enableAdvancedColor
            let r = DisplayConfigSetDeviceInfo(&ss.header);
            log!("central: HDR {} na tela {} ({r})", if algum_ligado { "desligado" } else { "ligado" }, t.id);
        }
        true
    }
}
/// controle da galeria clicado (fora da edição)
fn run_extra(id: &str) {
    close();
    let open = |t: &str| shell::abrir(Some("open"), t, "", "", SW_SHOWNORMAL);
    let dir = shell::dir();
    match id {
        "calculadora" => open(&format!("{dir}\\{}", nomes::EXE_CALCULATOR)),
        "terminal" => open(&format!("{dir}\\{}", nomes::EXE_TERMINAL)),
        "monitor" => shell::open_monitor(),
        "bloquear" => bloqueio::lock(),
        "mesa" => mesa::win_key('D' as u16),
        "launchpad" => launchpad::toggle(),
        "spotlight" => spotlight::toggle(),
        "lupa" => open("magnify.exe"),
        "teclado" => open("osk.exe"),
        "teclado_toque" => {
            comum::touch_keyboard::toggle();
        }
        "alarme" | "cronometro" | "temporizador" => crate::widgets::abrir_relogio(id), // na aba do controle (issue #99)
        "luznoturna" => open("ms-settings:nightlight"),
        "hdr" => {
            if !alterna_hdr() {
                open("ms-settings:display");
            }
        }
        "ajustestela" => open("ms-settings:display"),
        "bateria" => open("ms-settings:batterysaver"),
        _ => {}
    }
}
fn hide_now() {
    let cs = c();
    // Também no fechamento sem animação e quando o botão sobe fora da janela.
    ui::frame_clock(cs.wnd, WM_CC_FRAME, false);
    cs.liq.rel.parar();
    cs.esp_rel.parar();
    cs.press = pt(-1.0, -1.0);
    cs.liq.desceu = false;
    cs.closing = false;
    if cs.detail == Some(Det::Espelhar) {
        crate::espelhar::parar();
    }
    cs.detail = None;
    cs.editing = false;
    unsafe {
        let _ = ShowWindow(cs.wnd, SW_HIDE);
        let _ = ShowWindow(cs.back, SW_HIDE);
    }
    veil_hide();
}
/// antes de abrir os Ajustes (nossos ou do Windows): some na hora, sem animar. O painel podia ficar por cima da janela nova
/// (relato: Wi-Fi > Avançado deixava a Central aberta e nada mais respondia)
fn fechar_ja() {
    close();
    if c().closing {
        hide_now();
    }
}
fn close() {
    let cs = c();
    if !cs.open {
        return;
    }
    if cs.editing {
        gal_hide();
    }
    cs.open = false;
    menubar::sound_changed(false);
    cs.closed_at = unsafe { GetTickCount() };
    cs.drag = None;
    unsafe {
        let _ = KillTimer(cs.wnd, T_POLL);
    }
    if shell::setting("animar_paineis", "1") != "1" {
        hide_now();
        return;
    }
    cs.closing = true;
    cs.close_at = anim::now();
    ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
}
fn set_volume(v: f32) {
    let v = v.clamp(0.0, 1.0);
    if !shell::foto() {
        crate::som::volume_pedir(v); // numa thread, com a marca do Shell (issue #269)
    }
    with_st(|s| {
        s.volume = v;
        s.mute = v <= 0.001;
    });
    menubar::volume_agora(v, v <= 0.001);
}
fn drag_to(x: f32) {
    let cs = c();
    let Some(drag) = cs.drag else { return };
    let h = if tahoe() { KN_W } else { cs.drag_track.bottom - cs.drag_track.top };
    if tahoe() && drag != HitId::BrightMon {
        let ki = if drag == HitId::Bright { 0 } else { 1 };
        if cs.k_last_x[ki] >= 0.0 {
            cs.k_stretch[ki] = 0.32f32.min(cs.k_stretch[ki].max((x - cs.k_last_x[ki]).abs() * 0.018));
        }
        cs.k_last_x[ki] = x;
        ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
    }
    let t = cs.drag_track;
    let v = ((x - t.left - h / 2.0) / (t.right - t.left - h).max(1.0)).clamp(0.0, 1.0);
    if drag == HitId::Volume {
        set_volume(v);
    } else if drag == HitId::BrightMon {
        let i = DRAG_MON.load(Ordering::Relaxed);
        if i >= 0 {
            mon_pedir(i as usize, v);
        }
    } else {
        with_st(|s| s.bright = v);
        bright_pedir(v);
    }
    // issues #329/#269: um mouse de 1000 Hz mandava 1000 WM_MOUSEMOVE por segundo, e cada um redesenhava a Central
    // inteira. Agora o desenho espera o próximo quadro da tela: um por quadro, com o valor mais novo
    ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
}
fn open_settings(page: &str) {
    fechar_ja();
    shell::open_settings(page);
}
fn set_tema_escuro(escuro: bool) {
    if shell::foto() {
        return;
    }
    let light: u32 = if escuro { 0 } else { 1 };
    unsafe {
        let mut kk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), 0, KEY_SET_VALUE, &mut kk).is_ok() {
            let b = light.to_le_bytes();
            let _ = RegSetValueExW(kk, w!("AppsUseLightTheme"), 0, REG_DWORD, Some(&b));
            let _ = RegSetValueExW(kk, w!("SystemUsesLightTheme"), 0, REG_DWORD, Some(&b));
            let _ = RegCloseKey(kk);
        }
    }
    shell::set_setting("tema", "auto");
    std::thread::spawn(|| unsafe {
        let s = w!("ImmersiveColorSet");
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(s.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    });
}
fn click(p: Ponto) {
    let cs = c();
    let Some(hit) = cs.hits.iter().rev().find(|h| inside(&h.r, p)).copied() else {
        if cs.detail.is_some() {
            close_detail();
            paint();
        }
        return;
    };
    if let Some(det) = cs.detail.filter(|d| tahoe() || *d == Det::Espelhar) {
        let st0 = snapshot();
        match hit.id {
            HitId::DetSwitch => {
                if det == Det::Wifi && st0.radio[0] >= 0 {
                    set_radio(0, st0.radio[0] != 1);
                }
                if det == Det::Bt && st0.radio[1] >= 0 {
                    set_radio(1, st0.radio[1] != 1);
                }
                paint();
                return;
            }
            HitId::DetSet => {
                open_settings(["wifi", "bluetooth", "notificacoes", "telas", "som", "telas"][det as usize]);
                return;
            }
            HitId::DetRow => {
                match det {
                    Det::Espelhar => {
                        if hit.arg >= 100 {
                            crate::espelhar::modo(hit.arg as usize - 100);
                            paint();
                        } else if crate::espelhar::escolher(hit.arg as usize, st0.radio[0]) {
                            // o "Transmitir" do Windows abriu (conectar não tem API pública): o cata-vento fica até
                            // conectar, e a Central sai quando ele tomar a frente
                            ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
                            paint();
                        }
                    }
                    Det::Wifi => {
                        if let Some(net) = cs.nets.get(hit.arg as usize).cloned() {
                            let mut anchor = RECT::default();
                            unsafe { let _ = GetWindowRect(cs.wnd, &mut anchor); }
                            anchor.bottom = if menubar::embaixo() { anchor.bottom } else { anchor.top };
                            anchor.top = anchor.bottom;
                            fechar_ja();
                            crate::wifi_barra::join_from_control_center(anchor, net);
                        } else {
                            open_settings("wifi");
                        }
                    }
                    Det::Bt => {
                        if let Some(dev) = cs.bts.get(hit.arg as usize).cloned() {
                            toggle_bt_device(dev);
                        } else {
                            open_settings("bluetooth");
                        }
                    }
                    Det::Foco => {
                        // um modo: liga o Foco (notificações silenciadas) nele; o mesmo de novo desliga
                        let on = foco_modo(st0.focus) != hit.arg;
                        aplica_foco(on);
                        if on {
                            shell::set_setting("foco_modo", &hit.arg.to_string());
                        }
                        with_st(|s| s.focus = on);
                        paint();
                    }
                    Det::Som => {
                        if let Some(o) = cs.det_outs.get(hit.arg as usize).cloned() {
                            set_default_output(&o.id);
                            read_fast();
                            cs.det_outs = outputs();
                            paint();
                        }
                    }
                    _ => {}
                }
                return;
            }
            HitId::Night => {
                fechar_ja();
                shell::abrir(Some("open"), "ms-settings:nightlight", "", "", SW_SHOWNORMAL);
                return;
            }
            HitId::DetPanel => return,
            _ => {}
        }
    }
    if cs.editing {
        // editando: o "−", o Concluído, e pressionar um controle para arrastar
        if hit.id != HitId::Remove && hit.id != HitId::Edit {
            for sl in layout_cc().0 {
                if inside(&sl.r, p) {
                    cs.press_idx = sl.idx as i32;
                    cs.down_pt = p;
                    unsafe {
                        SetCapture(cs.wnd);
                    }
                }
            }
            return;
        }
        if hit.id == HitId::Remove {
            if let Some(id) = layout_ids().get(hit.arg as usize).cloned() {
                toggle_ctl(&id);
            }
        } else {
            end_edit();
        }
        return;
    }
    if hit.id == HitId::Extra {
        if let Some(id) = layout_ids().get(hit.arg as usize).cloned() {
            run_extra(&id);
        }
        return;
    }
    if hit.id == HitId::Edit && tahoe() {
        start_edit();
        return;
    }
    let st = snapshot();
    match hit.id {
        HitId::WifiBtn => {
            if st.radio[0] >= 0 {
                set_radio(0, st.radio[0] != 1);
            }
        }
        HitId::BtBtn => {
            if st.radio[1] >= 0 {
                set_radio(1, st.radio[1] != 1);
            }
        }
        HitId::Wifi | HitId::Bt | HitId::FocusText | HitId::Display | HitId::Sound => {
            let det = match hit.id {
                HitId::Wifi => Det::Wifi,
                HitId::Bt => Det::Bt,
                HitId::FocusText => Det::Foco,
                HitId::Display => Det::Tela,
                _ => Det::Som,
            };
            if tahoe() {
                open_detail(det, hit.r);
                paint();
                return;
            }
            open_settings(["wifi", "bluetooth", "notificacoes", "telas", "som"][det as usize]);
            return;
        }
        HitId::Airdrop => {
            // Discord: com o LocalSend instalado, o AirDrop vira um menu com ele e os ajustes do Compartilhamento por
            // Proximidade; sem ele, abre os ajustes direto, como antes
            if let Some(ls) = localsend() {
                let items = vec![MItem::new("AirDrop".to_string(), 0).disabled(true), MItem::new(tr("Abrir o LocalSend"), 1), MItem::sep(), MItem::new(tr("Ajustes do Compartilhamento por Proximidade…"), 2)];
                let mut wr = RECT::default();
                unsafe {
                    let _ = GetWindowRect(cs.wnd, &mut wr);
                }
                let k = sc();
                let pp = POINT { x: wr.left + (hit.r.left * k) as i32, y: wr.top + (hit.r.bottom * k) as i32 };
                cs.menu = true;
                let id = ctxmenu::show_items(cs.wnd, pp, &items);
                cs.menu = false;
                match id {
                    1 => {
                        close();
                        if ls.starts_with("shell:AppsFolder\\") {
                            apps::activate_packaged(&ls, "");
                        } else {
                            let dir = std::path::Path::new(&ls).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                            shell::abrir(Some("open"), &ls, "", &dir, SW_SHOWNORMAL);
                        }
                        return;
                    }
                    2 => {
                        fechar_ja();
                        shell::abrir(Some("open"), "ms-settings:crossdevice", "", "", SW_SHOWNORMAL);
                        return;
                    }
                    _ => unsafe {
                        let _ = SetForegroundWindow(cs.wnd);
                    },
                }
                return;
            }
            fechar_ja();
            shell::abrir(Some("open"), "ms-settings:crossdevice", "", "", SW_SHOWNORMAL);
            return;
        }
        HitId::Focus => {
            aplica_foco(!st.focus);
            with_st(|s| s.focus = !st.focus);
        }
        HitId::Mission => {
            close();
            missioncontrol::toggle();
            return;
        }
        HitId::Stage => {
            palco::toggle();
            paint();
            return;
        }
        HitId::Mirror => {
            // o Espelhamento de Tela do Mac (espelhar.rs), no lugar do Win+K ("Transmitir" do Windows), em todos os temas
            open_detail(Det::Espelhar, hit.r);
            paint();
            return;
        }
        HitId::Bright | HitId::Volume | HitId::BrightMon => {
            cs.drag = Some(hit.id);
            cs.drag_track = hit.r;
            DRAG_MON.store(hit.arg, Ordering::Relaxed);
            cs.k_last_x = [-1.0, -1.0];
            cs.k_frame = anim::now();
            ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
            unsafe {
                SetCapture(cs.wnd);
            }
            drag_to(p.x);
            return;
        }
        HitId::Output => {
            let outs = outputs();
            let mut items = vec![MItem::new(tr("Saída"), 0).disabled(true)];
            for (i, o) in outs.iter().enumerate() {
                items.push(MItem::new(o.name.clone(), i as i32 + 1).checked(o.def));
            }
            items.push(MItem::sep());
            items.push(MItem::new(tr("Ajustes de Som…"), 1000));
            let mut wr = RECT::default();
            unsafe {
                let _ = GetWindowRect(cs.wnd, &mut wr);
            }
            let k = sc();
            let pp = POINT { x: wr.left + (hit.r.left * k) as i32, y: wr.top + (hit.r.bottom * k) as i32 };
            cs.menu = true;
            let id = ctxmenu::show_items(cs.wnd, pp, &items);
            cs.menu = false;
            if id == 1000 {
                open_settings("som");
                return;
            }
            if id > 0 && (id as usize) <= outs.len() {
                set_default_output(&outs[id as usize - 1].id);
                read_fast();
            }
            unsafe {
                let _ = SetForegroundWindow(cs.wnd);
            }
        }
        HitId::Play => media_command(0),
        HitId::Next => media_command(1),
        HitId::Prev => media_command(2),
        HitId::Edit => {
            open_settings("central");
            return;
        }
        HitId::Dark => set_tema_escuro(!ui::dark()),
        HitId::Shot => {
            // Captura de Tela (a barra do Cmd+Shift+5)
            close();
            unsafe {
                let w_ = FindWindowW(w!("SequoiaCapturaMsg"), PCWSTR::null()).unwrap_or_default();
                if !w_.0.is_null() {
                    let mut pid = 0;
                    GetWindowThreadProcessId(w_, Some(&mut pid));
                    let _ = AllowSetForegroundWindow(pid);
                    let _ = PostMessageW(w_, RegisterWindowMessageW(w!("SequoiaCaptura")), WPARAM(5), LPARAM(0));
                } else {
                    shell::abrir(Some("open"), &format!("{}\\{}", shell::dir(), nomes::EXE_SCREENSHOT), "/5", "", SW_SHOWNORMAL);
                }
            }
            return;
        }
        _ => {}
    }
    paint();
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_TIMER && crate::win_painel::timer(h, w.0) {
        return LRESULT(0);
    }
    let cs = c();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            return LRESULT(0);
        }
        WM_CC_FRAME => {
            // WM_MOUSELEAVE ou um quadro já na fila depois de SW_HIDE.
            if !cs.open && !cs.closing {
                ui::frame_clock(h, WM_CC_FRAME, false);
                ui::frame_ack(h, WM_CC_FRAME);
                return LRESULT(0);
            }
            let mut knobs = step_knobs();
            let now = anim::now();
            knobs |= cs.luz.passo(cs.hover.x, cs.hover.y, ((now - cs.luz_at) / 1000.0) as f32);
            cs.luz_at = now;
            paint();
            if cs.closing && motion().done {
                hide_now();
            } else if cs.open && motion().done && !knobs && !(cs.detail.is_some() && anim::now() - cs.detail_at < 450.0) && cs.press.x < 0.0 && (press_grow() < 0.001 || liq_on()) && !cs.liq.movendo && !cs.esp_movendo && !esp_anima() {
                ui::frame_clock(h, WM_CC_FRAME, false);
                cs.liq.rel.parar();
            }
            ui::frame_ack(h, WM_CC_FRAME);
            return LRESULT(0);
        }
        WM_CC_UPDATE => {
            if w.0 == 1 && cs.open {
                pega_detail();
                if cs.open && cs.detail.is_some() {
                    place();
                }
            } else if w.0 == 2 {
                open_settings("bluetooth");
                return LRESULT(0);
            } else if w.0 == 3 {
                if with_st(|s| s.radio[1] == 1) {
                    schedule_bt_change(h);
                }
                return LRESULT(0);
            } else if w.0 == crate::espelhar::aviso_wparam() {
                // o Espelhamento de Tela mudou (uma tela apareceu, sumiu ou conectou): a altura pode mudar
                if !cs.open || cs.detail != Some(Det::Espelhar) {
                    return LRESULT(0);
                }
                place();
                if esp_anima() {
                    ui::frame_clock(h, WM_CC_FRAME, true);
                }
            }
            paint();
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE => {
            // uma tela entrou ou saiu (também a sem fio): o modo do Win+P e o "conectado" do Espelhamento de Tela
            if cs.open && cs.detail == Some(Det::Espelhar) {
                crate::espelhar::reler_telas();
                paint();
            }
            return DefWindowProcW(h, m, w, l);
        }
        WM_DEVICECHANGE => {
            if is_bt_device_change_event(w.0) && with_st(|s| s.radio[1] == 1) {
                schedule_bt_change(h);
            }
            return LRESULT(0);
        }
        WM_VEIL_CLICK => {
            close();
            return LRESULT(0);
        }
        WM_TIMER => {
            if w.0 == T_BT_CHANGE {
                let _ = KillTimer(h, T_BT_CHANGE);
                if with_st(|s| s.radio[1] == 1) {
                    load_detail(Det::Bt);
                    if BT_CHANGE_FOLLOWUP.swap(false, Ordering::Relaxed) {
                        let _ = SetTimer(h, T_BT_CHANGE, BT_CHANGE_CONFIRM_MS, None);
                    }
                } else {
                    BT_CHANGE_FOLLOWUP.store(false, Ordering::Relaxed);
                }
                return LRESULT(0);
            }
            if w.0 == T_POLL && cs.open && cs.drag.is_none() {
                if should_poll_bt(cs.detail, with_st(|s| s.radio[1]), unsafe { GetTickCount64() }, BT_READ_AT.load(Ordering::Relaxed)) {
                    load_detail(Det::Bt);
                }
                if cs.detail == Some(Det::Som) && crate::som::control_outputs_changed() {
                    cs.det_outs = outputs();
                    place();
                }
                read_fast();
                read_media();
                paint();
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            cs.hover = pt(-1.0, -1.0);
            if cs.open && tahoe() {
                paint();
                ui::frame_clock(h, WM_CC_FRAME, true);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if !cs.open {
                return LRESULT(0);
            }
            if tahoe() && !cs.editing {
                cs.press = lp_pt(h, l);
                cs.press_at = anim::now();
                cs.liq.desceu = true;
                ui::frame_clock(h, WM_CC_FRAME, true);
            }
            // Wi-Fi, Bluetooth, Som e Foco podem ser arrastados para a barra de menus, como no Mac: o clique deles espera o
            // botão subir (sem ter arrastado) para não ligar ou desligar nada só por pegar o módulo
            let p = lp_pt(h, l);
            if !cs.editing && cs.detail.is_none() {
                if let Some(hit) = cs.hits.iter().rev().find(|x| inside(&x.r, p)).copied() {
                    if let Some((chave, sym, fb)) = item_da_barra(hit.id) {
                        *ARRASTO.get() = Some(Arrasto { chave, sym, fb, ini: p, ativo: false, caixa: modulo_caixa(hit.id) });
                        SetCapture(h);
                        return LRESULT(0);
                    }
                }
            }
            click(p);
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let p = lp_pt(h, l);
            if let Some(a) = ARRASTO.get().as_mut() {
                if w.0 & 1 != 0 {
                    let mut c_ = POINT::default();
                    let _ = GetCursorPos(&mut c_);
                    if !a.ativo && (p.x - a.ini.x).hypot(p.y - a.ini.y) >= 6.0 {
                        a.ativo = true;
                    }
                    if a.ativo {
                        fantasma_arrasta(a, c_);
                        crate::menubar::vao(a.chave, Some(c_));
                    }
                }
                return LRESULT(0);
            }
            if tahoe() {
                if cs.hover.x < 0.0 {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                cs.hover = p;
                if cs.drag.is_none() {
                    cs.luz_at = anim::now();
                    ui::frame_clock(h, WM_CC_FRAME, true);
                }
            }
            if cs.drag.is_some() && w.0 & 1 != 0 {
                drag_to(p.x);
            } else if cs.editing && cs.press_idx >= 0 && w.0 & 1 != 0 {
                if !cs.drag_active && (p.x - cs.down_pt.x).hypot(p.y - cs.down_pt.y) < 6.0 {
                    return LRESULT(0);
                }
                if let Some(id) = saved_ids().get(cs.press_idx as usize).cloned() {
                    drag_preview(&id, p);
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if cs.press.x >= 0.0 {
                cs.press = pt(-1.0, -1.0);
                cs.release_at = anim::now();
                ui::frame_clock(h, WM_CC_FRAME, true);
            }
            if let Some(a) = ARRASTO.get().take() {
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                if !a.ativo {
                    click(a.ini); // não arrastou: o clique de sempre
                    return LRESULT(0);
                }
                fantasma_esconde();
                let mut c_ = POINT::default();
                let _ = GetCursorPos(&mut c_);
                let mut rb = RECT::default();
                let _ = GetWindowRect(crate::menubar::hwnd(), &mut rb);
                let em_cima = PtInRect(&rb, c_).as_bool();
                if em_cima {
                    log!("central: {} posto na barra de menus", a.chave);
                    shell::set_setting(a.chave, "1");
                    crate::bolha::toast(&tr("Adicionado à barra de menus"));
                }
                crate::menubar::vao_fim(em_cima); // no lugar do vão aberto
                return LRESULT(0);
            }
            if cs.press_idx >= 0 {
                cs.press_idx = -1;
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                if cs.drag_active {
                    drag_commit();
                }
                return LRESULT(0);
            }
            if let Some(d) = cs.drag {
                if d == HitId::Volume {
                    shell::sound("Pop"); // como no Mac: o estalo no volume novo ao soltar
                }
                cs.drag = None;
                let _ = ReleaseCapture();
                cs.k_frame = anim::now();
                ui::frame_clock(h, WM_CC_FRAME, true);
                paint();
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            // issue #1417: só com a Central aberta e o ponteiro em cima dela (ver som::roda_no_painel)
            if !crate::som::roda_e_do_painel(h, cs.open && !cs.closing, l) {
                return crate::som::roda_adiante(h, w, l);
            }
            let v = with_st(|s| s.volume);
            let dz = ((w.0 >> 16) as u16 as i16) as f32 / 120.0;
            set_volume(v + dz * 0.04);
            paint();
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            // 07/12/2026: igual à Central de Notificações — com o painel em foco o gancho não vê o Win, que abria o
            // Iniciar do Windows. O Win chega aqui: o gancho fica sabendo e o painel sai da frente na hora
            if crate::win_painel::tecla(h, w.0 as u16, close) {
                return LRESULT(0); // a frente sai do painel e ele fica visível (ver win_painel)
            }
            if m == WM_SYSKEYDOWN {
                return DefWindowProcW(h, m, w, l);
            }
            if !cs.open {
                return LRESULT(0);
            }
            if w.0 == VK_ESCAPE.0 as usize {
                if cs.editing {
                    end_edit();
                } else if cs.detail.is_some() {
                    close_detail();
                    paint();
                } else {
                    close();
                }
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            let to = HWND(l.0 as *mut c_void);
            if w.0 & 0xFFFF == WA_INACTIVE as usize && !crate::win_painel::segurando() && !cs.menu && !(cs.editing && (to == gal().w || to == gal().back)) {
                close();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
fn formats() {
    let cs = c();
    let b = ui::fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let s = ui::fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL);
    let t = ui::format(11.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    let g = ui::format(14.0, DWRITE_FONT_WEIGHT_NORMAL, true, DWRITE_TEXT_ALIGNMENT_CENTER);
    unsafe {
        for tf in [&b, &s, &g] {
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = comum::cjk::quebrar(tf, DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        let _ = t.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        // texto que não cabe termina em "…" (como no Mac)
        trimming(&b);
        trimming(&s);
    }
    cs.tf_bold = Some(b);
    cs.tf_small = Some(s);
    cs.tf_tile = Some(t);
    cs.tf_glyph = Some(g);
}
pub fn create(hi: HINSTANCE) -> bool {
    let cs = c();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellCentral"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(noact_proc), hInstance: hi, lpszClassName: w!("ShellCentralFundo"), ..Default::default() });
        cs.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentral"), w!("Central de Controle"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        cs.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentralFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if cs.wnd.0.is_null() || cs.back.0.is_null() {
            return false;
        }
        cs.glass = backdrop::attach(cs.back);
        if cs.glass {
            tglass_init(cs.back);
            veil_create(hi);
        }
        if !cs.glass {
            let _ = DestroyWindow(cs.back);
            cs.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellCentralFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            let corner = 2u32;
            let _ = DwmSetWindowAttribute(cs.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
            ui::acrylic(cs.back, if ui::dark() { 0x4020_1E1E } else { 0x40F6_F6F6 });
        } else {
            let corner = 1u32;
            let _ = DwmSetWindowAttribute(cs.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        }
        let none = 0xFFFF_FFFEu32;
        let _ = DwmSetWindowAttribute(cs.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const c_void, 4);
    }
    apps::ours().push(cs.wnd);
    apps::ours().push(cs.back);
    cs.s.hwnd = cs.wnd;
    formats();
    let w = cs.wnd.0 as isize;
    CC_WND.store(w, Ordering::Relaxed);
    std::thread::spawn(move || {
        let ci = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        load_radios(w);
        if ci.is_ok() {
            unsafe { CoUninitialize() };
        }
    });
    gal_create(hi);
    true
}
pub fn is_open() -> bool {
    c().open
}
/// nenhuma tela aceita brilho (as teclas F14/F15 voltam para os outros programas)
pub fn sem_brilho() -> bool {
    BRILHO_TEM.load(Ordering::Relaxed) == 0
}
/// brilho pelas teclas (F14/F15; issue #38): 16 passos, pelo DDC/CI (ou WMI), e o aviso na Ilha
pub fn brilho_passo(dir: i32) {
    if shell::foto() {
        return;
    }
    static ULT: Mutex<(f32, u64)> = Mutex::new((-1.0, 0));
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || {
        let mut u = ULT.lock().unwrap();
        let mut b = if unsafe { GetTickCount64() } - u.1 < 4000 { u.0 } else { -1.0 };
        if b < 0.0 {
            b = ddc_brilho();
            if b < 0.0 {
                unsafe {
                    let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
                    if let Some(sv) = wmi_abre() {
                        b = wmi_brilho_le(&sv);
                    }
                    if ci.is_ok() {
                        CoUninitialize();
                    }
                }
                BRIGHT_WMI.store(b >= 0.0, Ordering::Relaxed);
            } else {
                BRIGHT_WMI.store(false, Ordering::Relaxed);
            }
        }
        BRILHO_TEM.store((b >= 0.0) as i32, Ordering::Relaxed);
        if b < 0.0 {
            log!("brilho: tecla, mas o monitor não aceita DDC/CI (ligue o DDC/CI no menu dele); F14/F15 voltam para os outros programas");
            return;
        }
        b = ((b * 16.0 + dir as f32).round() / 16.0).clamp(0.0, 1.0);
        *u = (b, unsafe { GetTickCount64() });
        with_st(|s| s.bright = b);
        bright_pedir(b);
        let pct = (b * 100.0).round() as i32;
        shell::na_interface(Box::new(move || ilha::brilho(pct)));
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
        }
    });
}
fn ler_brilho() -> f32 {
    let mut b = ddc_brilho();
    if b < 0.0 {
        unsafe {
            let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
            if let Some(sv) = wmi_abre() {
                b = wmi_brilho_le(&sv);
            }
            if ci.is_ok() {
                CoUninitialize();
            }
        }
        BRIGHT_WMI.store(b >= 0.0, Ordering::Relaxed);
    } else {
        BRIGHT_WMI.store(false, Ordering::Relaxed);
    }
    BRILHO_TEM.store((b >= 0.0) as i32, Ordering::Relaxed);
    b
}
// ---- a Central de Controle dentro da Ilha (página do painel, 01/12/2026): o mesmo estado e as mesmas ações daqui
/// o que a Ilha mostra: Wi-Fi e Bluetooth (1 ligado, 0 desligado, -1 não existe, -2 carregando), a rede, o volume, o
/// mudo, o brilho (-1: o monitor não aceita), o Foco (não perturbe) e o modo escuro
pub struct IlhaCc {
    pub radio: [i32; 2],
    pub ssid: String,
    pub volume: f32,
    pub mute: bool,
    pub bright: f32,
    pub focus: bool,
    pub escuro: bool,
}
pub fn ilha_estado() -> IlhaCc {
    with_st(|s| IlhaCc { radio: s.radio, ssid: s.ssid.clone(), volume: s.volume, mute: s.mute, bright: s.bright, focus: s.focus, escuro: ui::dark() })
}
/// a página abriu: lê o rápido (rede, volume, foco), os rádios e o brilho numa thread; `w` recebe `msg` ao chegar
pub fn ilha_atualiza(w: isize, msg: u32) {
    if shell::foto() {
        read_fast_agora();
        return;
    }
    read_fast();
    let cw = c().wnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        if with_st(|s| s.radio.contains(&-2)) {
            load_radios(cw);
        }
        let inicio = GetTickCount64();
        brilho_lido(ler_brilho(), inicio);
        let _ = PostMessageW(HWND(w as *mut c_void), msg, WPARAM(0), LPARAM(0));
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
pub fn ilha_radio(k: usize, on: bool) {
    if k < 2 && with_st(|s| s.radio[k] >= 0) {
        set_radio(k, on);
    }
}
pub fn ilha_volume(v: f32) {
    set_volume(v);
}
pub fn ilha_brilho(v: f32) {
    let v = v.clamp(0.0, 1.0);
    if with_st(|s| s.bright >= 0.0) {
        with_st(|s| s.bright = v);
        bright_pedir(v);
    }
}
/// o item Foco da barra de menus: o Não Perturbe está ligado (as notificações do Windows silenciadas)?
pub fn foco_ligado() -> bool {
    foco_pedido().unwrap_or_else(|| !toasts_do_windows_ligados() || assistente_ligado())
}
/// o estado pedido por último e quando: o Windows leva 2–3 s para refletir a mudança e, até lá, a barra e os menus
/// mostravam o estado antigo
static FOCO_PEDIDO: Global<Option<(bool, u32)>> = Global::new(None);
pub fn foco_pedido() -> Option<bool> {
    let (v, t) = (*FOCO_PEDIDO.get())?;
    (unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(t) < 6000).then_some(v)
}
/// o Assistente de Foco do Windows está ligado (pelo WacOS, pelo Windows ou por uma regra automática dele)?
fn assistente_ligado() -> bool {
    type Le = unsafe extern "system" fn(*const u64, *const c_void, *const c_void, *mut u32, *mut c_void, *mut u32) -> i32;
    const QUIETHOURS: u64 = 0x0D83_063E_A3BF_1C75;
    unsafe {
        use comum::windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        let Ok(nt) = GetModuleHandleW(w!("ntdll.dll")) else { return false };
        let Some(f) = GetProcAddress(nt, s!("NtQueryWnfStateData")) else { return false };
        let f: Le = std::mem::transmute(f);
        let (mut carimbo, mut perfil, mut tam) = (0u32, 0u32, 4u32);
        f(&QUIETHOURS, std::ptr::null(), std::ptr::null(), &mut carimbo, &mut perfil as *mut u32 as *mut c_void, &mut tam) == 0 && tam == 4 && perfil != 0
    }
}
/// o item Foco da barra de menus liga ou desliga o Não Perturbe (o mesmo registro da Central de Controle)
pub fn foco_definir(on: bool) {
    aplica_foco(on);
    if on {
        shell::set_setting("foco_modo", "0");
    }
    with_st(|s| s.focus = on);
}
pub fn ilha_foco() {
    let f = with_st(|s| s.focus);
    if !shell::foto() {
        aplica_foco(!f);
    }
    with_st(|s| s.focus = !f);
}
pub fn ilha_escuro() {
    set_tema_escuro(!ui::dark());
}
pub fn toggle() {
    if crate::liquid::system1() {
        return; // System 1: o Mac de 1984 não tinha este painel (nada moderno no tema)
    }
    let _m = crate::desempenho::Abrir::new("central");
    let cs = c();
    if cs.open {
        close();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(cs.closed_at) < 300 {
        return; // o clique no ícone acabou de fechar (perdeu o foco): não reabre
    }
    pega_detail();
    if with_st(|s| s.radio[1] == 1) {
        load_detail(Det::Bt);
    }
    read_fast();
    read_media();
    // brilho: lido numa thread (DDC/CI demora); o painel abre já e o controle aparece quando chegar
    let w = cs.wnd.0 as isize;
    std::thread::spawn(move || {
        let inicio = unsafe { GetTickCount64() };
        brilho_lido(ler_brilho(), inicio);
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
        }
    });
    // o monitor do ponteiro (o clique na barra dele); só um com barra de menus, senão o principal
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let m = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let ok = GetMonitorInfoW(m, &mut mi).as_bool() && (mi.dwFlags & MONITORINFOF_PRIMARY != 0 || menubar::reserved_on(m) > 0);
        CC_MON.store(if ok { m.0 as isize } else { 0 }, Ordering::Relaxed);
    }
    cs.open = true;
    menubar::sound_changed(false);
    cs.closing = false;
    cs.detail = None;
    cs.editing = false;
    cs.open_at = anim::now();
    place();
    paint();
    unsafe {
        let _ = ShowWindow(cs.wnd, SW_SHOW);
        let _ = SetForegroundWindow(cs.wnd);
        let _ = SetFocus(cs.wnd);
        SetTimer(cs.wnd, T_POLL, 1000, None);
    }
    ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
}
/// modo foto: a Central aberta (como no PC: embaixo do ícone da barra, à direita) na tela da foto; `detalhe` abre um
/// módulo expandido (wifi, bluetooth, foco, tela, som); `editando` mostra o Editar Controles
pub fn foto(tela_w: f32, detalhe: Option<&str>, editando: bool) {
    let cs = c();
    formats();
    let k = ui::foto_scale();
    // leituras na hora (só leitura: nada muda no PC)
    let _ = std::panic::catch_unwind(|| load_radios(0));
    read_fast_agora();
    // a mídia numa thread própria, com prazo: o .get() das chamadas assíncronas do GSMTC nesta thread (STA, sem
    // laço de mensagens no modo foto) podia esperar para sempre e a foto não saía
    if crate::foto::exemplo() {
        // --exemplo: uma faixa e uma rede de exemplo (nada do que toca no PC nem o nome do Wi-Fi)
        let art = (0..96 * 96u32).flat_map(|p| [(200 - p / 96) as u8, (90 + p % 96) as u8, (120 + p / 96) as u8, 255]).collect();
        with_st(|st| {
            st.has_media = true;
            st.playing = true;
            st.title = tr("Música de exemplo");
            st.artist = tr("Artista");
            st.art = art;
            st.art_w = 96;
            st.art_h = 96;
            st.art_new = true;
            st.ssid = "Home".into();
            st.radio = [1, 1];
            st.airdrop = 1;
        });
    } else {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            read_media_agora();
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(std::time::Duration::from_secs(3));
    }
    let b = ler_brilho();
    with_st(|s| s.bright = b);
    cs.open = true;
    cs.editing = editando && tahoe();
    if let Some(d) = detalhe {
        let det = match d {
            "wifi" => Some(Det::Wifi),
            "bluetooth" => Some(Det::Bt),
            "foco" => Some(Det::Foco),
            "tela" => Some(Det::Tela),
            "som" => Some(Det::Som),
            "espelhar" => Some(Det::Espelhar),
            _ => None,
        };
        if let Some(det) = det.filter(|d| tahoe() || *d == Det::Espelhar) {
            cs.detail = Some(det);
            if det == Det::Som {
                cs.det_outs = outputs();
            }
            load_detail(det);
        }
    }
    let (wd, hd) = (panel_w(), panel_h());
    let mut x = tela_w - wd - 8.0;
    let mut y = menubar::bar_pt() + 6.0;
    if tahoe() {
        x = tela_w - wd - (14.0 - T_M);
        y = menubar::bar_pt() + (12.0 - T_M);
    }
    if liquid::leopard() {
        y = menubar::bar_pt();
    }
    let _ = hd;
    cs.foto = Some((x * k, y * k));
    paint();
}

/// PR #178: relê o Bluetooth (com a bateria) se a última leitura tem mais de 10 s
pub fn refresh_bluetooth_batteries() {
    let at = BT_READ_AT.load(Ordering::Relaxed);
    if at == 0 || unsafe { GetTickCount64() }.saturating_sub(at) >= 10000 {
        load_detail(Det::Bt);
    }
}
/// os dispositivos conectados que têm a bateria lida
pub fn bluetooth_batteries() -> Vec<BtDevice> {
    DET_LIST.lock().unwrap().1.iter().filter(|d| d.connected && d.battery >= 0).cloned().collect()
}
/// modo foto --medir: só repinta (o estado do foto() continua)
pub fn foto_repinta() {
    paint();
}

// ---- arrastar um módulo para a barra de menus (como no Mac: Wi-Fi, Bluetooth e Som)
struct Arrasto {
    chave: &'static str,
    sym: &'static str,
    /// o glifo do Segoe para o símbolo que não é um .svg (o Bluetooth é desenhado à mão)
    fb: u16,
    ini: Ponto,
    ativo: bool,
    /// o módulo na Central (pt da janela): a cópia sai do lugar dele e o ponteiro a segura no mesmo ponto
    caixa: RectF,
}
static ARRASTO: Global<Option<Arrasto>> = Global::new(None);
/// o ajuste da barra de menus, o símbolo e o glifo do módulo que pode ir para ela
fn item_da_barra(id: HitId) -> Option<(&'static str, &'static str, u16)> {
    match id {
        HitId::WifiBtn | HitId::Wifi => Some(("barra_wifi", "wifi", 0xE701)),
        HitId::BtBtn | HitId::Bt => Some(("barra_bluetooth", "proprio.bluetooth", 0xE702)),
        HitId::Sound => Some(("barra_som", "speaker.wave.3.fill", 0xE767)),
        HitId::Focus | HitId::FocusText => Some(("barra_foco", "moon.fill", 0xE708)),
        _ => None,
    }
}
/// a linha do módulo na Central (o círculo e o nome, juntos): a cópia arrastada tem o tamanho dela
fn modulo_caixa(id: HitId) -> RectF {
    let par = match id {
        HitId::WifiBtn | HitId::Wifi => [HitId::WifiBtn, HitId::Wifi],
        HitId::BtBtn | HitId::Bt => [HitId::BtBtn, HitId::Bt],
        HitId::Focus | HitId::FocusText => [HitId::Focus, HitId::FocusText],
        _ => [id, id],
    };
    let mut r: Option<RectF> = None;
    for h in c().hits.iter().filter(|h| par.contains(&h.id)) {
        r = Some(match r {
            None => h.r,
            Some(a) => rf(a.left.min(h.r.left), a.top.min(h.r.top), a.right.max(h.r.right), a.bottom.max(h.r.bottom)),
        });
    }
    r.unwrap_or(rf(0.0, 0.0, 170.0, 44.0))
}
/// a cópia que acompanha o ponteiro: o módulo meio transparente; em cima da barra de menus, o ícone dele no tamanho e na
/// cor dos ícones da barra, já no lugar onde vai ficar
static FANTASMA: Global<isize> = Global::new(0);
/// o que está desenhado agora: 0 nada, 1 a cópia do módulo, 2 o ícone da barra
static FANTASMA_MODO: Global<u8> = Global::new(0);
unsafe extern "system" fn proc_fantasma(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(h, m, w, l)
}
fn fantasma_janela() -> HWND {
    unsafe {
        if *FANTASMA.get() == 0 {
            let hi = shell::inst();
            let wc = WNDCLASSW { lpfnWndProc: Some(proc_fantasma), hInstance: hi, lpszClassName: w!("ShellCentralArrasto"), ..Default::default() };
            RegisterClassW(&wc);
            let h = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, w!("ShellCentralArrasto"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
            *FANTASMA.get() = h.0 as isize;
        }
        HWND(*FANTASMA.get() as *mut c_void)
    }
}
/// desenha num bitmap de `wpt` × `hpt` pt e põe a janela em `pos` (px da tela)
unsafe fn fantasma_pinta(wpt: f32, hpt: f32, pos: POINT, desenho: &dyn Fn(&ID2D1RenderTarget)) {
    let h = fantasma_janela();
    if h.0.is_null() {
        return;
    }
    let k = ui::scale(crate::menubar::hwnd());
    let (wpx, hpx) = ((wpt * k).round() as i32, (hpt * k).round() as i32);
    let tela = GetDC(None);
    let mem = CreateCompatibleDC(tela);
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: wpx, biHeight: -hpx, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let mut bits: *mut c_void = std::ptr::null_mut();
    if let Ok(dib) = CreateDIBSection(tela, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
        let velho = SelectObject(mem, dib);
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, pixelFormat: D2D1_PIXEL_FORMAT { format: comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0 * k, dpiY: 96.0 * k, ..Default::default() };
        if let Ok(rt) = ui::d2d().CreateDCRenderTarget(&props) {
            if rt.BindDC(mem, &RECT { left: 0, top: 0, right: wpx, bottom: hpx }).is_ok() {
                rt.BeginDraw();
                rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                desenho(&rt.cast().unwrap());
                let _ = rt.EndDraw(None, None);
            }
        }
        let (zero, size) = (POINT::default(), SIZE { cx: wpx, cy: hpx });
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(h, None, Some(&pos), Some(&size), mem, Some(&zero), COLORREF(0), Some(&bf), ULW_ALPHA);
        let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SelectObject(mem, velho);
        let _ = DeleteObject(dib);
    }
    let _ = DeleteDC(mem);
    ReleaseDC(None, tela);
}
/// o símbolo do módulo (o .svg, ou o glifo do Segoe sem ele)
unsafe fn fantasma_simbolo(rt: &ID2D1RenderTarget, sym: &str, fb: u16, r: RectF, b: &ID2D1SolidColorBrush) {
    let bb: ID2D1Brush = b.cast().unwrap();
    if !simbolo::draw(rt, sym, r, &bb) {
        let tf = ui::format((r.bottom - r.top) * 1.05, DWRITE_FONT_WEIGHT_NORMAL, true, DWRITE_TEXT_ALIGNMENT_CENTER);
        if !simbolo::texto_icone(rt, &String::from_utf16_lossy(&[fb]), &tf, r, &bb) {
            rt.DrawText(&[fb], &tf, &r, b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
}
/// o ícone do item da barra embaixo do ponteiro (também usado para tirar um item da barra com Command + arrastar)
pub fn fantasma_icone(sym: &str, fb: u16, c_: POINT) {
    let k = ui::scale(crate::menubar::hwnd());
    let (wpt, hpt) = (28.0f32, crate::menubar::bar_pt());
    let pos = POINT { x: c_.x - (wpt * k / 2.0) as i32, y: c_.y - (hpt * k / 2.0) as i32 };
    if *FANTASMA_MODO.get() == 2 {
        fantasma_leva(pos);
        return;
    }
    *FANTASMA_MODO.get() = 2;
    let cor = crate::menubar::cor_texto();
    unsafe {
        fantasma_pinta(wpt, hpt, pos, &|rt| {
            if let Ok(b) = rt.CreateSolidColorBrush(&cor, None) {
                fantasma_simbolo(rt, sym, fb, rf(6.0, hpt / 2.0 - 8.0, wpt - 6.0, hpt / 2.0 + 8.0), &b);
            }
        });
    }
}
fn fantasma_leva(pos: POINT) {
    let h = fantasma_janela();
    unsafe {
        let _ = SetWindowPos(h, HWND_TOPMOST, pos.x, pos.y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
    }
}
/// um passo do arrasto: fora da barra, a cópia do módulo presa ao ponteiro no ponto onde foi pega; em cima dela, o ícone
fn fantasma_arrasta(a: &Arrasto, c_: POINT) {
    let mut rb = RECT::default();
    unsafe {
        let _ = GetWindowRect(crate::menubar::hwnd(), &mut rb);
    }
    if unsafe { PtInRect(&rb, c_) }.as_bool() {
        fantasma_icone(a.sym, a.fb, c_);
        return;
    }
    let k = ui::scale(crate::menubar::hwnd());
    let (wpt, hpt) = (a.caixa.right - a.caixa.left, a.caixa.bottom - a.caixa.top);
    let pos = POINT { x: c_.x - ((a.ini.x - a.caixa.left) * k) as i32, y: c_.y - ((a.ini.y - a.caixa.top) * k) as i32 };
    if *FANTASMA_MODO.get() == 1 {
        fantasma_leva(pos);
        return;
    }
    *FANTASMA_MODO.get() = 1;
    let st = snapshot();
    let escuro = ui::dark();
    let (titulo, sub, ligado) = match a.chave {
        "barra_wifi" => ("Wi‑Fi".to_string(), if st.radio[0] == 1 { if st.ssid.is_empty() { tr("Ligado") } else { st.ssid.clone() } } else { tr("Desligado") }, st.radio[0] == 1),
        "barra_bluetooth" => ("Bluetooth".to_string(), if st.radio[1] == 1 { tr("Ligado") } else { tr("Desligado") }, st.radio[1] == 1),
        "barra_foco" => (tr("Foco"), if foco_ligado() { tr("Ligado") } else { tr("Desligado") }, foco_ligado()),
        _ => (tr("Som"), String::new(), true),
    };
    let (sym, fb) = (a.sym, a.fb);
    unsafe {
        fantasma_pinta(wpt, hpt, pos, &|rt| {
            let Ok(b) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.0), None) else { return };
            // como no Mac: a cópia do módulo, meio transparente, num fundo escuro e arredondado
            b.SetColor(&if escuro { col(0.20, 0.20, 0.21, 0.55) } else { col(0.30, 0.30, 0.32, 0.45) });
            rt.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, wpt, hpt), 10.0, 10.0), &b);
            let d = (hpt - 12.0).min(32.0);
            let cx = 6.0 + d / 2.0;
            // o Foco é índigo, como o módulo dele na Central
            let cor_ligado = if a.chave == "barra_foco" { col(0.37, 0.36, 0.90, 0.85) } else { col(0.04, 0.52, 1.0, 0.85) };
            b.SetColor(&if ligado { cor_ligado } else { col(1.0, 1.0, 1.0, 0.25) });
            rt.FillEllipse(&comum::ell(pt(cx, hpt / 2.0), d / 2.0, d / 2.0), &b);
            b.SetColor(&col(1.0, 1.0, 1.0, 0.9));
            fantasma_simbolo(rt, sym, fb, rf(cx - d * 0.3, hpt / 2.0 - d * 0.3, cx + d * 0.3, hpt / 2.0 + d * 0.3), &b);
            let tx = 6.0 + d + 9.0;
            let tf = ui::fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
            let tf2 = ui::fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL);
            b.SetColor(&col(1.0, 1.0, 1.0, 0.85));
            if sub.is_empty() {
                ui::text(rt, &titulo, &tf, rf(tx, 0.0, wpt - 4.0, hpt), &b.cast().unwrap());
            } else {
                ui::text(rt, &titulo, &tf, rf(tx, hpt / 2.0 - 16.0, wpt - 4.0, hpt / 2.0), &b.cast().unwrap());
                b.SetColor(&col(1.0, 1.0, 1.0, 0.6));
                ui::text(rt, &sub, &tf2, rf(tx, hpt / 2.0, wpt - 4.0, hpt / 2.0 + 14.0), &b.cast().unwrap());
            }
        });
    }
}
pub fn fantasma_esconde() {
    *FANTASMA_MODO.get() = 0;
    let h = HWND(*FANTASMA.get() as *mut c_void);
    if !h.0.is_null() {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}
/// as áreas de clique de uma cápsula da Central: o círculo e, à direita, o texto. Quando os dois fazem a mesma coisa
/// (AirDrop), a cápsula inteira é uma área só
fn areas_capsula(r: RectF, cc: Ponto, separadas: bool) -> (RectF, Option<RectF>) {
    let circulo = rf(cc.x - 22.0, cc.y - 22.0, cc.x + 22.0, cc.y + 22.0);
    if separadas {
        (circulo, Some(rf(cc.x + 24.0, r.top, r.right, r.bottom)))
    } else {
        (r, None)
    }
}
#[cfg(test)]
mod testes_capsula {
    use super::*;
    #[test]
    fn capsula_de_uma_acao_so_aceita_o_clique_no_texto() {
        let (r, cc) = (rf(0.0, 0.0, 140.0, 64.0), pt(32.0, 32.0));
        let (a, b) = areas_capsula(r, cc, false);
        assert!(inside(&a, pt(110.0, 32.0)) && inside(&a, cc) && b.is_none());
    }
    #[test]
    fn capsula_de_duas_acoes_separa_o_circulo_do_texto() {
        let (r, cc) = (rf(0.0, 0.0, 140.0, 64.0), pt(32.0, 32.0));
        let (a, b) = areas_capsula(r, cc, true);
        let b = b.unwrap();
        assert!(inside(&a, cc) && !inside(&a, pt(110.0, 32.0)));
        assert!(inside(&b, pt(110.0, 32.0)) && !inside(&b, cc));
    }
}
#[cfg(test)]
mod testes_brilho {
    use super::*;
    /// arrastando: poucos valores vão para o monitor, e o último sempre chega (PR #27 do GitHub)
    #[test]
    fn fila_do_brilho() {
        let t = std::thread::spawn(|| {
            for i in 1..=100 {
                BRIGHT_WANT.store((i as f32 / 100.0).to_bits(), Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(3));
            }
        });
        let mut v = Vec::new();
        bright_fila(100, |x| v.push(x));
        t.join().unwrap();
        assert!(v.len() <= 20 && v.last() == Some(&1.0), "{v:?}");
    }

    #[test]
    fn close_keeps_detail_visible_during_fade_and_clears_on_hide() {
        let cs = c();
        cs.wnd = HWND::default();
        cs.back = HWND::default();
        cs.open = true;
        cs.closing = false;
        cs.detail = Some(Det::Bt);
        cs.editing = false;

        close();
        assert!(!c().open);
        assert!(c().closing);
        assert!(c().detail == Some(Det::Bt));

        hide_now();
        assert!(!c().closing);
        assert!(c().detail.is_none());
        assert!(!c().editing);
    }

    #[test]
    fn bluetooth_subtitle_prefers_connected_devices() {
        let off = vec![BtDevice { address: 1, name: "Headphones".into(), connected: true, battery: 80 }];
        assert_eq!(bt_subtitle(0, &off), tr("Desativado"));
        assert_eq!(bt_subtitle(-1, &off), tr("Indisponível"));
        assert_eq!(bt_subtitle(-2, &off), "…");

        let disconnected = vec![BtDevice { address: 1, name: "Headphones".into(), connected: false, battery: -1 }];
        assert_eq!(bt_subtitle(1, &disconnected), tr("Ativado"));

        let one = vec![BtDevice { address: 1, name: "Studio Headphones".into(), connected: true, battery: 90 }];
        assert_eq!(bt_subtitle(1, &one), "Studio Headphones");

        let two = vec![
            BtDevice { address: 1, name: "Studio Headphones".into(), connected: true, battery: 90 },
            BtDevice { address: 2, name: "Wireless Mouse".into(), connected: true, battery: 50 },
        ];
        assert_eq!(bt_subtitle(1, &two), "Studio Headphones +1");
    }

    #[test]
    fn bluetooth_poll_runs_on_main_grid_and_detail_after_short_interval() {
        assert!(!should_poll_bt(None, 0, 10_000, 0));
        assert!(!should_poll_bt(None, -1, 10_000, 0));
        assert!(should_poll_bt(None, 1, 500, 0));
        assert!(!should_poll_bt(None, 1, 2_000, 1_000));
        assert!(should_poll_bt(None, 1, 4_000, 1_000));
        assert!(should_poll_bt(Some(Det::Bt), 1, 4_000, 1_000));
        assert!(!should_poll_bt(Some(Det::Wifi), 1, 20_000, 1_000));
        assert!(!should_poll_bt(Some(Det::Som), 1, 20_000, 1_000));
    }

    #[test]
    fn bluetooth_refresh_queue_coalesces_concurrent_requests() {
        let mut q = BtRefreshQueue::new();
        assert!(q.begin_or_queue());
        // Multiple requests while a scan is in flight coalesce into one follow-up pass.
        assert!(!q.begin_or_queue());
        assert!(!q.begin_or_queue());
        assert!(q.finish_or_continue());
        assert!(!q.finish_or_continue());
        // After finishing, a fresh request starts a new worker.
        assert!(q.begin_or_queue());
        assert!(!q.finish_or_continue());
    }

    #[test]
    fn bluetooth_device_change_matches_pnp_events() {
        assert!(is_bt_device_change_event(0x0007));
        assert!(is_bt_device_change_event(0x8000));
        assert!(is_bt_device_change_event(0x8004));
        assert!(!is_bt_device_change_event(0));
        assert!(!is_bt_device_change_event(0x0017));
    }
}
