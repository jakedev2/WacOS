//! Ajustes do Sistema (src\ajustes\main.cpp): janela, barra lateral, barra de ferramentas, grupos e controles no visual
//! do macOS (Sequoia, Tahoe, Golden Gate) e as Preferências do Sistema do Mac OS X Leopard. As páginas estão em
//! paginas*.rs e o que elas leem e mudam no Windows em sistema.rs.
//! Diferenças do C++: desenha numa HwndRenderTarget (o C++ usa o Direct2D do Finder sobre DirectComposition, com a cena
//! desfocada por baixo da busca e da barra de ferramentas no Tahoe, a sombra própria e o acrílico do DWM atrás da
//! lateral do Sequoia); aqui a lateral e o painel de vidro do Tahoe levam a cor do vidro, chapada, e a barra de cima é
//! opaca. A rolagem anda num temporizador (o C++ espera cada quadro do compositor com o DwmFlush numa thread).
//!   WacOSSettings.exe [--pagina=<id>|ms-settings:...] [--nova-janela] [--foto <pasta> [--tema=sequoia|tahoe|golden|leopard|system1] [--escuro] [--ajuste=chave=valor]]
#![windows_subsystem = "windows"]

mod acessibilidade;
mod liq; // "Animações líquidas": o botão do slider e do interruptor do rust-glass
mod accessibility_keyboard;
mod busca;
mod bt_parear; // Dispositivos Próximos do Bluetooth (emparelhar sem o assistente do Windows)
mod cor_mac; // o Painel de Cores do Shell no lugar do ChooseColor do Windows
mod excluidas;
mod sem_liquido; // "Sem animações líquidas em…" (vidro_animacoes_sem)
mod backup;
mod impressoras;
mod modelo;
mod paginas;
mod paginas2;
mod paginas3;
mod wallpaper_grid;
mod mouse;
mod sistema;
mod sentinela; // a interface parou? a pilha vai para o ajustes.log
mod storage;
mod storage_cache;
mod storage_scan;
mod w_apps;
mod w_comum;
mod w_energia;
mod w_hora;
mod w_mac;
mod w_mapa;
mod w_notif;
mod w_priv;
mod w_rede;
mod w_som;
mod w_subst; // Substituições de Texto
mod w_tela;
mod w_tempo;
mod w_teste;
mod w_update;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use comum::app2d::{self, d2d, dw};
use comum::campo::TextField;
use comum::ctxmenu::{self, Item};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use busca::{Alvo, Consulta, IndicePainel, Resultado};
use modelo::*;
use paginas::*;
use paginas3::{open_update_page, sidebar_index_for, sidebar_items, symbol_for};

const SIDE_GAP: f32 = 12.0;
/// Sequoia: 13 pt entre as seções da barra lateral (medido numa captura 2x)
fn side_gap() -> f32 {
    if !a().tahoe && !leo() && !leo_theme() { 13.0 } else { SIDE_GAP }
}
const SEARCH_H: f32 = 28.0;
const ACCOUNT_H: f32 = 50.0;
/// Sequoia (medido numa captura 2x): a linha da conta tem 46 pt e o Wi-Fi começa 13 pt depois dela
fn account_h() -> f32 {
    if !a().tahoe && !leo() { 46.0 } else { ACCOUNT_H }
}
/// Sequoia: a seleção da barra lateral acaba 11 pt antes da divisória (medido numa captura 2x)
fn side_right() -> f32 {
    if !a().tahoe && !leo() && !leo_theme() { 11.0 } else { 10.0 }
}
fn account_gap() -> f32 {
    if !a().tahoe && !leo() { 13.0 } else { 10.0 }
}
/// Sequoia: o ícone da lista começa 6 pt dentro da linha (a seleção vai de 10 a 10 pt das bordas)
fn side_inset() -> f32 {
    if personal_layout() {
        4.0
    } else if !a().tahoe && !leo() {
        6.0
    } else {
        8.0
    }
}
const PAD: f32 = 20.0;
const GROUP_R: f32 = 8.0;
const GROUP_GAP: f32 = 11.0;
const WM_APP_REBUILD: u32 = WM_APP + 1;
const WM_APP_BITMAP: u32 = WM_APP + 2;
const WM_APP_NA_INTERFACE: u32 = WM_APP + 3;
const WM_APP_AJUSTES_LIDOS: u32 = WM_APP + 4;
const T_REFRESH: usize = 1;
const T_CARET: usize = 3;
const T_FRENTE: usize = 4;
const T_BARRA: usize = 5;
const T_BUSCA: usize = 6;
const T_SLIDE: usize = 0x534C;

/// Mola criticamente amortecida para rolagem suave (conteúdo e barra lateral), independente da taxa de atualização
/// da tela e sem salto inicial ou overshoot. Preserva a velocidade entre toques consecutivos ou inversões de direção.
#[derive(Clone, Copy, Default)]
struct ScrollSpring {
    pos: f32,
    vel: f32,
    target: f32,
    last_t: Option<std::time::Instant>,
    /// "Animações líquidas": o quanto a roda passou da borda (cresce com a roda, volta numa mola do rust-glass) e
    /// quando a roda mexeu por último
    elastico: comum::liquido::Spring,
    roda_em: Option<std::time::Instant>,
}
impl ScrollSpring {
    fn snap(&mut self, y: f32) {
        let y = if y.is_finite() { y } else { 0.0 };
        self.pos = y;
        self.target = y;
        self.vel = 0.0;
        self.last_t = None;
    }
    fn clamp_to(&mut self, max: f32) {
        let max = max.max(0.0);
        self.target = self.target.clamp(0.0, max);
        self.pos = self.pos.clamp(0.0, max);
        if self.pos == self.target {
            self.vel = 0.0;
            self.last_t = None;
        }
    }
    fn is_animating(&self) -> bool {
        self.pos != self.target || self.vel != 0.0 || self.elastico.value != 0.0
    }
    /// o elástico visível (pt): cede cada vez menos quanto mais se puxa (rubber_band do rust-glass)
    fn elastico_px(&self) -> f32 {
        comum::liquido::rubber_band(self.elastico.value, 70.0)
    }
    /// a mola do elástico volta a 0 depois de 120 ms sem roda; true enquanto mexe
    fn passo_elastico(&mut self, dt: f32) -> bool {
        if self.elastico.value == 0.0 {
            return false;
        }
        if self.roda_em.is_some_and(|t| t.elapsed().as_secs_f32() < 0.12) {
            return true;
        }
        self.elastico.step_within(0.0, comum::liquido::Tuning::new(0.38, 1.0), dt.max(1.0 / 480.0), 0.05)
    }
    fn set_target(&mut self, target: f32, max: f32, scale: f32, animate: bool) {
        let max = max.max(0.0);
        if animate && comum::liquido::ligado() && !comum::liquido::reduzir_movimento() {
            // passou da borda: o conteúdo cede com elástico (rubber band) e volta sozinho quando a roda para
            let fora = target - target.clamp(0.0, max);
            if fora != 0.0 {
                let e = (self.elastico.value + fora * 0.5).clamp(-240.0, 240.0);
                self.elastico = comum::liquido::Spring::new(e);
                self.roda_em = Some(std::time::Instant::now());
            }
        }
        let mut t = target.clamp(0.0, max);
        if animate {
            let s = scale.max(1.0);
            let snapped = (t * s).round() / s;
            if snapped >= 0.0 && snapped <= max {
                t = snapped;
            }
        }
        if !animate || setting("reduzir_movimento", "0") == "1" {
            self.snap(t);
            return;
        }
        self.target = t;
        if self.pos == self.target && self.vel == 0.0 {
            self.last_t = None;
        } else if self.last_t.is_none() {
            self.last_t = Some(std::time::Instant::now());
        }
    }
    fn scroll_direct(&mut self, delta: f32, max: f32) {
        let max = max.max(0.0);
        let p = (self.pos + delta).clamp(0.0, max);
        self.snap(p);
    }
    fn step(&mut self, now: std::time::Instant, max: f32, scale: f32) -> bool {
        let max = max.max(0.0);
        self.target = self.target.clamp(0.0, max);
        if !self.pos.is_finite() || !self.vel.is_finite() || !self.target.is_finite() {
            self.snap(self.target.clamp(0.0, max));
            return false;
        }
        if setting("reduzir_movimento", "0") == "1" {
            self.snap(self.target);
            return false;
        }
        if self.pos == self.target && self.vel == 0.0 && self.elastico.value == 0.0 {
            self.last_t = None;
            return false;
        }
        let dt = match self.last_t {
            Some(prev) => now.duration_since(prev).as_secs_f32().clamp(0.0, 0.05),
            None => 0.0,
        };
        self.last_t = Some(now);
        self.step_dt(dt, max, scale)
    }
    fn step_dt(&mut self, dt: f32, max: f32, scale: f32) -> bool {
        let max = max.max(0.0);
        self.target = self.target.clamp(0.0, max);
        if !self.pos.is_finite() || !self.vel.is_finite() || !self.target.is_finite() || !dt.is_finite() || dt < 0.0 {
            self.snap(self.target.clamp(0.0, max));
            return false;
        }
        const OMEGA: f32 = 26.0;
        let elastico = self.passo_elastico(dt);
        if comum::liquido::ligado() && dt > 0.0 {
            // a mesma mola, resolvida pelo rust-glass (período 2π/26, sem quique)
            let mut m = comum::liquido::Spring::new(self.pos);
            m.velocity = self.vel;
            m.step_within(self.target, comum::liquido::Tuning::new(std::f32::consts::TAU / OMEGA, 1.0), dt, 0.01);
            self.pos = m.value;
            self.vel = m.velocity;
        } else if dt > 0.0 {
            let dist = self.pos - self.target;
            let c = self.vel + OMEGA * dist;
            let decay = (-OMEGA * dt).exp();
            let next = (dist + c * dt) * decay;
            self.vel = (c - OMEGA * (dist + c * dt)) * decay;
            self.pos = self.target + next;
        }
        if self.pos <= 0.0 && self.target <= 0.0 {
            self.pos = 0.0;
            self.target = 0.0;
            self.vel = 0.0;
            return elastico;
        }
        if self.pos >= max && self.target >= max {
            self.pos = max;
            self.target = max;
            self.vel = 0.0;
            return elastico;
        }
        self.pos = self.pos.clamp(0.0, max);
        let s = scale.max(1.0);
        let px_err = (self.pos - self.target).abs() * s;
        let px_vel = self.vel.abs() * s;
        if !self.pos.is_finite() || !self.vel.is_finite() || (px_err < 0.05 && px_vel < 0.5) {
            self.pos = self.target;
            self.vel = 0.0;
            return elastico;
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq)]
enum H {
    Light,
    Back,
    Fwd,
    Search,
    Side,
    Account,
    Row,
    Toggle,
    Popup,
    Slider,
    Link,
    Button,
    Custom,
    SheetOk,
    SheetCancel,
    SheetField,
    ShowAll,
}
#[derive(Clone, Copy)]
struct Hit {
    kind: H,
    r: RectF,
    a: i32,
    b: i32,
}
fn hit(kind: H, r: RectF, a: i32, b: i32) -> Hit {
    Hit { kind, r, a, b }
}
#[derive(Clone)]
struct Entry {
    side: i32,
    /// subpáginas abertas a partir da página da barra lateral
    stack: Vec<(String, Builder)>,
}
#[derive(Default)]
struct Sheet {
    open: bool,
    title: String,
    message: String,
    ok_label: String,
    password: bool,
    field: TextField,
    ok: Option<Rc<dyn Fn(String)>>,
}
#[derive(Clone, Copy)]
struct Pal {
    side: Cor,
    content: Cor,
    text: Cor,
    text2: Cor,
    text3: Cor,
    line: Cor,
    group: Cor,
    group_line: Cor,
    control: Cor,
    side_sel: Cor,
    side_sel_text: Cor,
    divider: Cor,
}
struct Fonts {
    body: IDWriteTextFormat,
    side: IDWriteTextFormat,
    busca_titulo: IDWriteTextFormat,
    small: IDWriteTextFormat,
    bold: IDWriteTextFormat,
    title: IDWriteTextFormat,
    glyph: IDWriteTextFormat,
    glyph_small: IDWriteTextFormat,
    center: IDWriteTextFormat,
    small_center: IDWriteTextFormat,
    small_bold_center: IDWriteTextFormat,
    tile_text: IDWriteTextFormat,
    // Leopard: Lucida Grande no Mac; no Windows a Lucida Sans Unicode
    lf: IDWriteTextFormat,
    lf_r: IDWriteTextFormat,
    lf_b: IDWriteTextFormat,
    lf_s: IDWriteTextFormat,
    lf_sc: IDWriteTextFormat,
    lf_busca_titulo: IDWriteTextFormat,
    lf_t: IDWriteTextFormat,
}
/// as medidas que mudam com o tema (ApplyWindowTheme)
#[derive(Clone, Copy)]
struct M {
    side_w: f32,
    tool_h: f32,
    side_row: f32,
    row_h: f32,
    search_y: f32,
    account_y: f32,
}
struct FocoBusca {
    alvo: Alvo,
    revelar: bool,
    area: Option<RectF>,
}

struct App {
    hwnd: HWND,
    rt: Option<ID2D1RenderTarget>,
    hrt: Option<ID2D1HwndRenderTarget>,
    scale: f32,
    dark: bool,
    win_active: bool,
    hover_lights: bool,
    tahoe: bool,
    leo_all: bool,
    m: M,
    f: Fonts,
    hist: Vec<Entry>,
    hist_at: i32,
    page: Rc<Page>,
    scroll_s: ScrollSpring,
    content_h: f32,
    side_s: ScrollSpring,
    side_h: f32,
    search: TextField,
    search_focus: bool,
    caret_at: u32,
    sheet: Sheet,
    hits: Vec<Hit>,
    drag: (i32, i32, RectF),
    slider_preview: Option<f32>,
    /// animações das chaves (posição do pino 0..1 dirigida por mola analítica) e o instante do último passo
    toggle_anim: HashMap<String, (comum::movimento::Animado, std::time::Instant)>,
    side_visible: ResultadosBusca,
    side_desenhada: ResultadosBusca,
    timer_busca: bool,
    busca_controles: bool,
    search_query: String,
    foco_busca: Option<FocoBusca>,
    barra_ate: u32,
    barra_hover: bool,
    barra_pega: f32,
    tile_bare: bool,
    foto: Option<(f32, f32)>,
    /// Fingerprint of the page as last painted by an idle refresh; None after any other paint.
    shown_fp: Option<u64>,
    pending_fp: Option<u64>,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
static HWND_ATOM: AtomicIsize = AtomicIsize::new(0);
static FOTO: AtomicBool = AtomicBool::new(false);
pub fn modo_foto() -> bool {
    FOTO.load(Ordering::Relaxed)
}

// ================= ajustes.txt (%APPDATA%\Shell)
static SETTINGS: Global<BTreeMap<String, String>> = Global::new(BTreeMap::new());
static SETTINGS_PATH: Global<String> = Global::new(String::new());
static SLIDE: Global<(bool, u32, String)> = Global::new((false, 0, String::new())); // arrastando, último envio, chave pendente

#[derive(Default)]
struct SettingsWriterState {
    pending: BTreeMap<String, String>,
    in_flight: BTreeMap<String, String>,
    failed: BTreeMap<String, String>,
    generation: u64,
    flushed_generation: u64,
    writing: bool,
    flush_seq: u64,
    shutdown: bool,
}

impl SettingsWriterState {
    fn enqueue(&mut self, k: String, v: String) {
        self.pending.insert(k, v);
        self.generation += 1;
    }

    fn take_batch(&mut self) -> Option<(BTreeMap<String, String>, u64)> {
        if self.failed.is_empty() && self.pending.is_empty() {
            return None;
        }
        let mut batch = std::mem::take(&mut self.failed);
        for (k, v) in std::mem::take(&mut self.pending) {
            batch.insert(k, v);
        }
        self.in_flight = batch.clone();
        self.writing = true;
        Some((batch, self.generation))
    }

    fn finish_ok(&mut self, batch_gen: u64) {
        self.in_flight.clear();
        self.writing = false;
        self.flushed_generation = self.flushed_generation.max(batch_gen);
    }

    fn finish_err(&mut self, batch: BTreeMap<String, String>) {
        self.failed = batch;
        self.in_flight.clear();
        self.writing = false;
    }

    fn overlay(&self, map: &mut BTreeMap<String, String>) {
        for (k, v) in &self.failed {
            map.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.in_flight {
            map.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.pending {
            map.insert(k.clone(), v.clone());
        }
    }

    fn is_idle(&self) -> bool {
        !self.writing && self.pending.is_empty() && self.failed.is_empty()
    }
}

struct SettingsSaverInner {
    state: std::sync::Mutex<SettingsWriterState>,
    cv: std::sync::Condvar,
}

struct SettingsSaver {
    inner: std::sync::Arc<SettingsSaverInner>,
    thread: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl SettingsSaver {
    fn with_hooks<W, N>(write_fn: W, notify_fn: N) -> Self
    where
        W: Fn(&BTreeMap<String, String>) -> std::io::Result<()> + Send + 'static,
        N: Fn(&BTreeMap<String, String>) + Send + 'static,
    {
        let inner = std::sync::Arc::new(SettingsSaverInner {
            state: std::sync::Mutex::new(SettingsWriterState::default()),
            cv: std::sync::Condvar::new(),
        });
        let worker_inner = inner.clone();
        let handle = std::thread::Builder::new()
            .name("settings-saver".into())
            .spawn(move || {
                let mut backoff_ms = 250u64;
                loop {
                    let (batch, batch_gen) = {
                        let mut st = worker_inner.state.lock().unwrap();
                        loop {
                            if let Some(next) = st.take_batch() {
                                break next;
                            }
                            if st.shutdown {
                                return;
                            }
                            st = worker_inner.cv.wait(st).unwrap();
                        }
                    };
                    match write_fn(&batch) {
                        Ok(()) => {
                            backoff_ms = 250;
                            {
                                let mut st = worker_inner.state.lock().unwrap();
                                st.finish_ok(batch_gen);
                                worker_inner.cv.notify_all();
                            }
                            notify_fn(&batch);
                        }
                        Err(e) => {
                            let w = wz(&format!("WacOS Ajustes: não foi possível gravar ajustes.txt ({e})\n"));
                            unsafe { comum::windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(pc(&w)) };
                            let wait_dur = std::time::Duration::from_millis(backoff_ms);
                            backoff_ms = (backoff_ms * 2).min(5000);
                            let mut st = worker_inner.state.lock().unwrap();
                            st.finish_err(batch);
                            let seen_flush = st.flush_seq;
                            worker_inner.cv.notify_all();
                            if st.shutdown {
                                return;
                            }
                            if !st.pending.is_empty() {
                                continue;
                            }
                            let _ = worker_inner
                                .cv
                                .wait_timeout_while(st, wait_dur, |s| {
                                    s.pending.is_empty() && s.flush_seq == seen_flush && !s.shutdown
                                })
                                .unwrap();
                        }
                    }
                }
            })
            .ok();
        Self {
            inner,
            thread: std::sync::Mutex::new(handle),
        }
    }

    fn new(path: std::path::PathBuf) -> Self {
        Self::with_hooks(
            move |batch| {
                ajustes::atualizar_lendo(&path, |m| {
                    for (k, v) in batch {
                        m.insert(k.clone(), v.clone());
                    }
                })
                .map(|_| ())
            },
            notify_shell_batch,
        )
    }

    fn enqueue(&self, k: String, v: String) {
        let mut st = self.inner.state.lock().unwrap();
        st.enqueue(k, v);
        self.inner.cv.notify_all();
    }

    fn overlay(&self, map: &mut BTreeMap<String, String>) {
        let st = self.inner.state.lock().unwrap();
        st.overlay(map);
    }

    fn flush(&self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut st = self.inner.state.lock().unwrap();
        let target = st.generation;
        st.flush_seq = st.flush_seq.wrapping_add(1);
        self.inner.cv.notify_all();
        while st.flushed_generation < target || !st.is_idle() {
            let now = std::time::Instant::now();
            if now >= deadline {
                return false;
            }
            let (next_st, res) = self
                .inner
                .cv
                .wait_timeout(st, deadline.saturating_duration_since(now))
                .unwrap();
            st = next_st;
            if res.timed_out() && (st.flushed_generation < target || !st.is_idle()) {
                return false;
            }
        }
        true
    }
}

impl Drop for SettingsSaver {
    fn drop(&mut self) {
        {
            let mut st = self.inner.state.lock().unwrap();
            st.shutdown = true;
            self.inner.cv.notify_all();
        }
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

static SETTINGS_SAVER: std::sync::OnceLock<std::sync::Mutex<Option<(String, SettingsSaver)>>> =
    std::sync::OnceLock::new();

fn shell_mudaram_msg() -> u32 {
    static MSG_ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MSG_ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("ShellAjustesMudaram")) })
}

fn notify_shell_batch(batch: &BTreeMap<String, String>) {
    let Some(sh) = paginas2::shell_msg_window() else { return };
    let sender = HWND_ATOM.load(Ordering::Relaxed) as usize;
    let mut fallback = false;
    for (k, v) in batch {
        let kv = wz(&format!("{k}={v}"));
        let cd = COPYDATASTRUCT {
            dwData: 0x534A5354,
            cbData: (kv.len() * 2) as u32,
            lpData: kv.as_ptr() as *mut c_void,
        };
        let mut r = 0usize;
        let sent = unsafe {
            SendMessageTimeoutW(
                sh,
                WM_COPYDATA,
                WPARAM(sender),
                LPARAM(&cd as *const _ as isize),
                SMTO_ABORTIFHUNG,
                500,
                Some(&mut r),
            )
            .0 != 0
        };
        if !sent || r == 0 {
            fallback = true;
        }
    }
    if fallback {
        unsafe {
            let _ = PostMessageW(sh, shell_mudaram_msg(), WPARAM(0), LPARAM(0));
        }
    }
}

fn with_settings_saver<T>(f: impl FnOnce(&SettingsSaver) -> T) -> Option<T> {
    let path = SETTINGS_PATH.get().clone();
    if path.is_empty() {
        return None;
    }
    let cell = SETTINGS_SAVER.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = cell.lock().unwrap();
    let recreate = guard.as_ref().is_none_or(|(p, _)| p != &path);
    if recreate {
        if let Some((_, old)) = guard.take() {
            let _ = old.flush(std::time::Duration::from_secs(2));
        }
        *guard = Some((path.clone(), SettingsSaver::new(std::path::PathBuf::from(path))));
    }
    guard.as_ref().map(|(_, saver)| f(saver))
}

fn settings_saver_overlay(map: &mut BTreeMap<String, String>) {
    let Some(cell) = SETTINGS_SAVER.get() else { return };
    let guard = cell.lock().unwrap();
    if let Some((_, saver)) = guard.as_ref() {
        saver.overlay(map);
    }
}

fn flush_settings_writes() {
    let Some(cell) = SETTINGS_SAVER.get() else { return };
    let guard = cell.lock().unwrap();
    if let Some((_, saver)) = guard.as_ref() {
        let _ = saver.flush(std::time::Duration::from_secs(2));
    }
}

// O ajustes.txt é lido numa thread própria (18/12/2026): lido aqui, na thread da interface, a cada tique e a cada
// rebuild(), um disco ocupado parava a janela inteira. A thread lê quando pedem e avisa (WM_APP_AJUSTES_LIDOS) só
// quando o arquivo mudou; a interface aplica o que já chegou, sem esperar.
/// sobe a cada set_setting da interface: uma leitura que começou antes dele pode não ter o valor novo e é descartada
static GERACAO_LOCAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
struct Leitura {
    pedido: bool,
    lido: Option<(u64, BTreeMap<String, String>)>,
}
static LEITURA: Mutex<Leitura> = Mutex::new(Leitura { pedido: false, lido: None });
static LEITURA_CV: std::sync::Condvar = std::sync::Condvar::new();
fn pedir_leitura() {
    static INICIADA: std::sync::Once = std::sync::Once::new();
    INICIADA.call_once(|| {
        let caminho = std::path::PathBuf::from(SETTINGS_PATH.get().as_str());
        let _ = std::thread::Builder::new().name("ler-ajustes".into()).spawn(move || {
            let mut ultimo: Option<BTreeMap<String, String>> = None;
            loop {
                {
                    let mut l = LEITURA.lock().unwrap();
                    while !l.pedido {
                        l = LEITURA_CV.wait(l).unwrap();
                    }
                    l.pedido = false;
                }
                let g = GERACAO_LOCAL.load(Ordering::SeqCst);
                // o que estava na fila de gravação antes de ler e o que entrou durante a leitura
                let mut antes = BTreeMap::new();
                settings_saver_overlay(&mut antes);
                // sem conseguir abrir (arquivo trocado naquele instante), fica o que já estava lido
                let Ok(mut m) = ajustes::ler(&caminho) else { continue };
                m.extend(antes);
                settings_saver_overlay(&mut m);
                if ultimo.as_ref() == Some(&m) {
                    continue;
                }
                ultimo = Some(m.clone());
                LEITURA.lock().unwrap().lido = Some((g, m));
                let h = HWND_ATOM.load(Ordering::Relaxed);
                if h != 0 {
                    unsafe {
                        let _ = PostMessageW(HWND(h as *mut c_void), WM_APP_AJUSTES_LIDOS, WPARAM(0), LPARAM(0));
                    }
                }
            }
        });
    });
    LEITURA.lock().unwrap().pedido = true;
    LEITURA_CV.notify_all();
}
/// aplica a última leitura que chegou (true se mudou algo); nunca toca no disco
fn aplicar_lidos() -> bool {
    let Some((g, mut m)) = LEITURA.lock().unwrap().lido.take() else { return false };
    if g != GERACAO_LOCAL.load(Ordering::SeqCst) {
        pedir_leitura(); // começou antes de um set_setting daqui: lê de novo
        return false;
    }
    settings_saver_overlay(&mut m);
    let changed = *SETTINGS.get() != m;
    *SETTINGS.get() = m;
    changed
}
/// pede uma leitura nova e aplica a que já chegou (sem esperar o disco)
fn load_settings() -> bool {
    if modo_foto() {
        return false;
    }
    pedir_leitura();
    aplicar_lidos()
}
pub fn setting(k: &str, def: &str) -> String {
    SETTINGS.get().get(k).cloned().unwrap_or_else(|| def.to_string())
}
fn flush_slide() {
    let s = SLIDE.get();
    if !a().hwnd.0.is_null() {
        unsafe {
            let _ = KillTimer(a().hwnd, T_SLIDE);
        }
    }
    if s.2.is_empty() {
        return;
    }
    let k = std::mem::take(&mut s.2);
    let v = setting(&k, "");
    s.1 = 0;
    set_setting(&k, &v);
}
/// grava e avisa o Shell para recarregar. No modo foto, só na memória (a foto nunca muda os ajustes do usuário).
pub fn set_setting(k: &str, v: &str) {
    if k != "ajustes_pagina" && !indexando_busca() && setting(k, "") != v {
        *INDICE_BUSCA.get() = None;
    }
    if modo_foto() {
        SETTINGS.get().insert(k.into(), v.into());
        if k == "tema" || k == "destaque" {
            a().dark = read_dark();
        }
        return;
    }
    let s = SLIDE.get();
    let now = unsafe { GetTickCount() };
    // arrastando um slider: o arquivo e o Shell recebem no máximo a cada 120 ms; o último sempre chega
    if s.0 && now.wrapping_sub(s.1) < 120 {
        GERACAO_LOCAL.fetch_add(1, Ordering::SeqCst);
        SETTINGS.get().insert(k.into(), v.into());
        if !s.2.is_empty() && s.2 != k {
            flush_slide();
        }
        SLIDE.get().2 = k.into();
        unsafe {
            SetTimer(a().hwnd, T_SLIDE, 130, None);
        }
        return;
    }
    GERACAO_LOCAL.fetch_add(1, Ordering::SeqCst);
    s.1 = now;
    if s.2 == k {
        s.2.clear();
        unsafe {
            let _ = KillTimer(a().hwnd, T_SLIDE);
        }
    }
    SETTINGS.get().insert(k.into(), v.into());
    // Persist and notify Shell asynchronously on the dedicated SettingsSaver thread so clicks never block on disk/mutex/IPC (S11).
    if with_settings_saver(|saver| saver.enqueue(k.into(), v.into())).is_none() {
        let caminho = std::path::Path::new(SETTINGS_PATH.get().as_str());
        match ajustes::atualizar_lendo(caminho, |m| {
            m.insert(k.into(), v.into());
        }) {
            Ok(m) => {
                *SETTINGS.get() = m;
            }
            Err(e) => {
                let w = wz(&format!("WacOS Ajustes: não foi possível gravar ajustes.txt ({e})\n"));
                unsafe { comum::windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(pc(&w)) };
            }
        }
    }
    if k == "tema" || k == "destaque" || k == "system1" || k == "leopard" || k == "liquid_glass" {
        a().dark = read_dark();
    }
}
fn read_dark() -> bool {
    if leo_theme() || (!tahoe_on() && setting("system1", "0") == "1") {
        return false; // Leopard: sempre claro (o 10.5 não tinha modo escuro); System 1: preto no branco
    }
    match setting("tema", "auto").as_str() {
        "claro" => false,
        "escuro" => true,
        _ => {
            if modo_foto() {
                return FOTO_ESCURO.load(Ordering::Relaxed);
            }
            let (mut v, mut cb) = (1u32, 4u32);
            unsafe {
                let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut c_void), Some(&mut cb));
            }
            v == 0
        }
    }
}
static FOTO_ESCURO: AtomicBool = AtomicBool::new(false);

// ================= API para as páginas
pub fn tahoe_on() -> bool {
    setting("liquid_glass", "0") == "1"
}
fn leo_theme() -> bool {
    !tahoe_on() && !s1_theme() && setting("leopard", "0") == "1"
}
/// System 1: a janela em 1 bit (branco, preto e o destaque invertido), sem vidro e sem cantos
pub(crate) fn s1_theme() -> bool {
    !tahoe_on() && setting("system1", "0") == "1"
}
pub(crate) fn golden() -> bool {
    a().tahoe && setting("golden_gate", "0") == "1"
}
/// o layout das Preferências do 10.5 (sem barra lateral, "Mostrar Todos" em faixas): Leopard e, desenhado em 1 bit,
/// o System 1 (o usuário pediu a base do Leopard nele)
fn leo() -> bool {
    !a().tahoe && (leo_theme() || s1_theme())
}
pub fn rebuild() {
    let h = HWND_ATOM.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut c_void), WM_APP_REBUILD, WPARAM(0), LPARAM(0));
        }
    } else if A.get().is_some() && modo_foto() {
        // a foto refaz a página na hora
    }
}
pub fn redraw() {
    invalidate();
}
pub fn window() -> HWND {
    a().hwnd
}
/// roda f na thread da interface (de uma thread: Setting/SetSetting não são para várias)
pub fn na_interface(f: Box<dyn FnOnce() + Send>) {
    let h = HWND_ATOM.load(Ordering::Relaxed);
    let p = Box::into_raw(Box::new(f));
    unsafe {
        if h == 0 || PostMessageW(HWND(h as *mut c_void), WM_APP_NA_INTERFACE, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}
pub fn dark() -> bool {
    a().dark
}
pub fn accent() -> Cor {
    if s1_theme() {
        return col(0.0, 0.0, 0.0, 1.0); // System 1: o destaque é o preto da inversão
    }
    let d = setting("destaque", "azul");
    // Golden Gate: os tons Claro/Escuro do macOS 27; Sequoia: os do macOS 15 (comum::ajustes::destaque_tema)
    comum::ajustes::destaque_tema(&d, a().dark, golden()).map(gg_rgb).unwrap_or(gg_rgb(if a().dark && !golden() { 0x0A84FF } else { 0x007AFF }))
}
/// ms-settings:..., arquivos, URLs
pub fn open_uri(u: &str) {
    if modo_foto() {
        return;
    }
    if u.starts_with("ms-settings:") {
        // o Shell deixa este Configurações do Windows aberto (com "ajustes_no_lugar_windows" ligado, ele trocaria
        // pelo nosso Ajustes): foi pedido daqui, de propósito
        if let Some(sh) = paginas2::shell_msg_window() {
            unsafe {
                let _ = PostMessageW(sh, reg_msg("WacOSConfiguracoesDoWindows"), WPARAM(0), LPARAM(0));
            }
        }
        unsafe {
            let ok = (|| -> Result<()> {
                let am: IApplicationActivationManager = CoCreateInstance(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER)?;
                let uw = wz(u);
                let it: IShellItem = SHCreateItemFromParsingName(pc(&uw), None)?;
                let arr: IShellItemArray = SHCreateShellItemArrayFromShellItem(&it)?;
                let _ = CoAllowSetForegroundWindow(&am, None);
                am.ActivateForProtocol(w!("windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"), &arr)?;
                Ok(())
            })();
            if ok.is_ok() {
                return;
            }
        }
    }
    shell_open(u, None);
}
fn registra_subpagina(title: &str, b: Builder) {
    let at = a().hist_at as usize;
    let mut e = a().hist[at].clone();
    e.stack.push((title.into(), b));
    a().hist.truncate(at + 1);
    a().hist.push(e);
    a().hist_at += 1;
}

pub fn push(title: &str, b: Builder) {
    if a().hist_at < 0 {
        return;
    }
    a().foco_busca = None;
    registra_subpagina(title, b.clone());
    let mut p = b();
    p.title = title.into();
    a().page = Rc::new(p);
    a().scroll_s.snap(0.0);
    invalidate();
}
pub fn select_side_id(id: &str) {
    let i = sidebar_index_for(id);
    if i >= 0 {
        select_side(i as usize);
    }
}
/// todo texto das páginas passa por aqui: o idioma (Geral > Idioma) se aplica no desenho
pub fn text(c: &Ctx, s: &str, r: RectF, tf: &IDWriteTextFormat, cor: Cor) {
    anota_sem_traducao(s);
    text_raw(c, &tr(s), r, tf, cor);
}
/// --foto ... --textos-faltando=<arquivo>: guarda os textos desenhados que não têm tradução na língua da foto (os que já
/// chegam traduzidos, números e nomes ficam de fora)
static FALTANDO: Global<Option<std::collections::BTreeSet<String>>> = Global::new(None);
fn anota_sem_traducao(s: &str) {
    let Some(set) = FALTANDO.get().as_mut() else { return };
    if idioma::pt() || !s.chars().any(|c| c.is_alphabetic()) || idioma::lookup(s).is_some() {
        return;
    }
    let ja_traduzido = idioma::map_for(idioma::current()).map(|m| m.values().any(|v| *v == s)).unwrap_or(false);
    if !ja_traduzido {
        set.insert(s.to_string());
    }
}
/// o texto já traduzido (ou que não se traduz: números, nomes); a !43 chamava de text_literal
fn text_literal(c: &Ctx, s: &str, r: RectF, tf: &IDWriteTextFormat, cor: Cor) {
    text_raw(c, s, r, tf, cor);
}
pub fn text_raw(c: &Ctx, s: &str, r: RectF, tf: &IDWriteTextFormat, cor: Cor) {
    if s.is_empty() {
        return;
    }
    unsafe {
        c.br.SetColor(&cor);
        // os ícones das linhas e da barra lateral (glifos da Segoe) viram os SF Symbols do macOS ou o desenho próprio
        if comum::simbolo::texto_icone(&c.rt, s, tf, r, &c.br.cast().unwrap()) {
            return;
        }
        c.rt.DrawText(&w(s), tf, &r, &c.br, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
    }
}
static TEXT_W_CACHE: Global<Option<HashMap<(usize, usize, String), f32>>> = Global::new(None);
static TEXT_H_CACHE: Global<Option<HashMap<(usize, usize, u32, bool, String), f32>>> = Global::new(None);
pub fn body_font() -> IDWriteTextFormat {
    a().f.body.clone()
}
pub fn text_width(s: &str, tf: &IDWriteTextFormat) -> f32 {
    text_width_literal(&tr(s), tf)
}
pub fn text_width_literal(s: &str, tf: &IDWriteTextFormat) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let key = (tf.as_raw() as usize, idioma::current() as usize, s.to_string());
    let cache = TEXT_W_CACHE.get().get_or_insert_with(HashMap::new);
    if let Some(&v) = cache.get(&key) {
        return v;
    }
    let v = unsafe {
        let Ok(l) = dw().CreateTextLayout(&w(s), tf, 4000.0, 100.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.widthIncludingTrailingWhitespace
    };
    if cache.len() >= 4096 {
        cache.clear();
    }
    cache.insert(key, v);
    v
}
fn text_height(s: &str, tf: &IDWriteTextFormat, width: f32) -> f32 {
    text_height_impl(s, tf, width, false)
}
fn text_height_literal(s: &str, tf: &IDWriteTextFormat, width: f32) -> f32 {
    text_height_impl(s, tf, width, true)
}
fn text_height_impl(s: &str, tf: &IDWriteTextFormat, width: f32, literal: bool) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let w_clamped = width.max(10.0);
    let key = (tf.as_raw() as usize, idioma::current() as usize, w_clamped.to_bits(), literal, s.to_string());
    let cache = TEXT_H_CACHE.get().get_or_insert_with(HashMap::new);
    if let Some(&v) = cache.get(&key) {
        return v;
    }
    let v = unsafe {
        let texto = if literal { w(s) } else { w(&tr(s)) };
        let Ok(l) = dw().CreateTextLayout(&texto, tf, w_clamped, 4000.0) else { return 0.0 };
        let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.height
    };
    if cache.len() >= 4096 {
        cache.clear();
    }
    cache.insert(key, v);
    v
}
pub fn fmt_center() -> IDWriteTextFormat {
    a().f.center.clone()
}
fn brush(c: &Ctx) -> ID2D1Brush {
    c.br.cast().unwrap()
}
fn half_disc(c: &Ctx, r: RectF, ink: Cor) {
    // Aparência: círculo metade preto, metade branco
    let m = pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let rad = (r.right - r.left) * 0.3;
    unsafe {
        c.br.SetColor(&ink);
        c.rt.DrawEllipse(&ell(m, rad, rad), &c.br, 1.2, None);
        c.rt.PushAxisAlignedClip(&rf(m.x, m.y - rad - 1.0, m.x + rad + 1.0, m.y + rad + 1.0), D2D1_ANTIALIAS_MODE_ALIASED);
        c.rt.FillEllipse(&ell(m, rad, rad), &c.br);
        c.rt.PopAxisAlignedClip();
    }
}
/// o vidro: fio claro e brilho nos cantos (vidro::Borda do C++, a versão clara)
fn glass_rim(c: &Ctx, r: RectF, rad: f32, k: f32) {
    unsafe { comum::vidro::borda(&c.rt, r, rad, 1.0, c.dark, k, true, 1.0, -1.0, -1.0) }
}
fn settings_icons() -> &'static HashMap<String, String> {
    static ICONS: OnceLock<HashMap<String, String>> = OnceLock::new();
    ICONS.get_or_init(|| {
        let dir = install_dir().join("icones").join("ajustes-mac");
        std::fs::read_dir(dir).into_iter().flatten().filter_map(|entry| {
            let path = entry.ok()?.path();
            if !path.extension()?.eq_ignore_ascii_case("png") || !path.is_file() {
                return None;
            }
            Some((path.file_stem()?.to_str()?.to_string(), path.to_str()?.to_string()))
        }).collect()
    })
}

fn personal_layout() -> bool {
    golden() && !settings_icons().is_empty()
}

fn icon_path<'a>(icons: &'a HashMap<String, String>, id: &str, symbol: &str) -> Option<&'a str> {
    icons.get(id).or_else(|| {
        if symbol.is_empty() { None } else { icons.get(&format!("sym-{symbol}")) }
    }).map(String::as_str)
}

fn draw_settings_icon(c: &Ctx, r: RectF, id: &str, symbol: &str) -> bool {
    let Some(path) = icon_path(settings_icons(), id, symbol) else { return false };
    let (mut dpi_x, mut dpi_y) = (0.0, 0.0);
    unsafe { c.rt.GetDpi(&mut dpi_x, &mut dpi_y) };
    let size = ((r.right - r.left) * dpi_x / 96.0).round().max(1.0) as u32;
    let Some(bitmap) = bitmap_cached(format!("settings|{path}|{size}"), move || decode_pixels(path, size, true)) else {
        return false;
    };
    unsafe { c.rt.DrawBitmap(&bitmap, Some(&r), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) };
    true
}

fn dark_symbol_color(color: u32) -> Cor {
    gg_rgb(match color {
        C_BLUE => 0x3E8DEF,
        C_GREEN => 0x65C965,
        C_GRAY => 0x9A9A9F,
        C_RED => 0xE4504B,
        C_PINK => 0xE34860,
        C_INDIGO => 0x6C78EE,
        C_CYAN | C_TEAL => 0x6CCFEF,
        C_PURPLE => 0xB26FEA,
        C_ORANGE => 0xEE9A3C,
        _ => {
            let k = gg_rgb(color);
            if 0.2126 * k.r + 0.7152 * k.g + 0.0722 * k.b < 0.25 {
                0xF1F1F1
            } else {
                return col(k.r * 0.85 + 0.08, k.g * 0.85 + 0.08, k.b * 0.85 + 0.08, 1.0);
            }
        }
    })
}

unsafe fn intelligence_gradient(c: &Ctx, r: RectF) -> Option<ID2D1LinearGradientBrush> {
    gradient(c, &[(0.0, col(1.0, 0.78, 0.25, 1.0)), (0.3, col(1.0, 0.5, 0.2, 1.0)), (0.55, col(1.0, 0.3, 0.5, 1.0)), (0.78, col(0.7, 0.38, 1.0, 1.0)), (1.0, col(0.22, 0.52, 1.0, 1.0))], pt(r.left, r.top), pt(r.right, r.bottom))
}

pub fn tile(c: &Ctx, r: RectF, glyph: u16, color: u32, symbol: &str, id: &str) {
    let w_ = r.right - r.left;
    let color = if golden() { comum::system_color_27(color, c.dark) } else { color };
    unsafe {
        // Tahoe: os ícones seguem Aparência > Estilo de ícones e widgets (Escuro, Transparente, Tingido)
        let mut est = if a().tahoe { setting("estilo_icones", "padrao") } else { "padrao".into() };
        if est == "escuro" && setting("estilo_escuro_auto", "0") == "1" && !a().dark {
            est = "padrao".into();
        }
        let glyph_fmt = |w_: f32| if glyph < 0xE000 { &a().f.tile_text } else if w_ > 22.0 { &c.glyph } else { &c.glyph_small };
        if est == "transparente" {
            tile_clear(c, r, glyph, symbol);
            return;
        }
        if est == "escuro" || est == "tingido" {
            let ink = if est == "escuro" {
                if draw_settings_icon(c, r, id, symbol) {
                    return;
                }
                let stops = [(0.0, gg_rgb(0x1F1F1E)), (1.0, gg_rgb(0x10100F))];
                if let Some(bg) = gradient(c, &stops, pt(0.0, r.top), pt(0.0, r.bottom)) {
                    c.rt.FillRoundedRectangle(&rr(r, w_ * 0.24, w_ * 0.24), &bg);
                } else {
                    fill_rr(c, r, w_ * 0.24, gg_rgb(0x171717));
                }
                dark_symbol_color(color)
            } else {
                let acc = accent();
                fill_rr(c, r, w_ * 0.24, col(acc.r, acc.g, acc.b, if c.dark { 0.62 } else { 0.72 }));
                glass_rim(c, r, w_ * 0.24, 1.0);
                col(1.0, 1.0, 1.0, 1.0)
            };
            let m = w_ * 0.19;
            c.br.SetColor(&ink);
            let pen = if est == "escuro" && symbol == "apple.intelligence" {
                intelligence_gradient(c, r).and_then(|g| g.cast().ok()).unwrap_or_else(|| brush(c))
            } else {
                brush(c)
            };
            if !symbol.is_empty() && simbolo::draw(&c.rt, symbol, rf(r.left + m, r.top + m, r.right - m, r.bottom - m), &pen) {
                return;
            }
            if glyph == 1 {
                half_disc(c, r, ink);
                return;
            }
            if glyph != 0 {
                text(c, &g1(glyph), r, glyph_fmt(w_), ink);
            }
            return;
        }
        // quadradinho com gradiente leve (mais claro em cima), como os ícones do Ajustes do Mac
        let apple_ai = symbol == "apple.intelligence";
        let base = gg_rgb(color);
        let top = col((base.r * 1.08 + 0.05).min(1.0), (base.g * 1.08 + 0.05).min(1.0), (base.b * 1.08 + 0.05).min(1.0), 1.0);
        let lg = if apple_ai {
            intelligence_gradient(c, r)
        } else {
            gradient(c, &[(0.0, top), (1.0, base)], pt(0.0, r.top), pt(0.0, r.bottom))
        };
        match lg {
            Some(lg) => c.rt.FillRoundedRectangle(&rr(r, w_ * 0.24, w_ * 0.24), &lg),
            None => fill_rr(c, r, w_ * 0.24, base),
        }
        if !symbol.is_empty() {
            // SF Symbol branco, ~62% do quadradinho
            let m = w_ * 0.19;
            c.br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            if simbolo::draw(&c.rt, symbol, rf(r.left + m, r.top + m, r.right - m, r.bottom - m), &brush(c)) {
                return;
            }
        }
        if glyph == 1 {
            half_disc(c, r, col(1.0, 1.0, 1.0, 1.0));
            return;
        }
        if glyph != 0 {
            text(c, &g1(glyph), r, glyph_fmt(w_), col(1.0, 1.0, 1.0, 1.0));
        }
    }
}
/// Tahoe, estilo "transparente": na barra lateral só o símbolo; no conteúdo um quadradinho cinza translúcido
fn tile_clear(c: &Ctx, r: RectF, glyph: u16, symbol: &str) {
    let w_ = r.right - r.left;
    unsafe {
        if !a().tile_bare {
            fill_rr(c, r, w_ * 0.24, if c.dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.06) });
        }
        let ink = if c.dark { col(1.0, 1.0, 1.0, 0.85) } else { col(0.0, 0.0, 0.0, 0.72) };
        let m = w_ * if a().tile_bare { 0.14 } else { 0.19 };
        if !symbol.is_empty() {
            c.br.SetColor(&ink);
            if simbolo::draw(&c.rt, symbol, rf(r.left + m, r.top + m, r.right - m, r.bottom - m), &brush(c)) {
                return;
            }
        }
        if glyph == 1 {
            half_disc(c, r, ink);
            return;
        }
        if glyph != 0 {
            text(c, &g1(glyph), r, if glyph < 0xE000 { &a().f.tile_text } else if w_ > 22.0 { &c.glyph } else { &c.glyph_small }, ink);
        }
    }
}

// ================= imagens (miniaturas de fundo de tela, foto da conta, ícones do Leopard)
struct BmpResult {
    key: String,
    px: Option<(u32, u32, Vec<u8>)>,
}
static BMP_PX: Mutex<Option<HashMap<String, Option<(u32, u32, Vec<u8>)>>>> = Mutex::new(None);
static BMP_PENDING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static BMP_D2D: Global<Option<HashMap<String, ID2D1Bitmap>>> = Global::new(None);
fn load_pixels(path: &str, max_px: u32) -> Option<(u32, u32, Vec<u8>)> {
    // miniatura: primeiro a do cache do Windows (rápida, sem decodificar a imagem inteira)
    if max_px <= 512 {
        if let Some((w_, h, mut px)) = shell_thumbnail(path, max_px as i32, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY) {
            if w_ > 0 && h > 0 {
                if !px.iter().skip(3).step_by(4).any(|&x| x != 0) {
                    px.iter_mut().skip(3).step_by(4).for_each(|x| *x = 255); // foto: sem alfa
                }
                return Some((w_, h, px));
            }
        }
    }
    decode_pixels(path, max_px, false)
}

fn icon_bounds(side: u32, pixels: &[u8]) -> Option<WICRect> {
    if !(1..=1024).contains(&side) || pixels.len() != (side * side * 4) as usize {
        return None;
    }
    let (mut left, mut top, mut right, mut bottom) = (side, side, 0, 0);
    for (i, pixel) in pixels.chunks_exact(4).enumerate() {
        if pixel[3] < 128 {
            continue;
        }
        let (x, y) = (i as u32 % side, i as u32 / side);
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
    }
    if left >= right || top >= bottom {
        return None;
    }
    let size = (right - left).max(bottom - top);
    let x = (left + right).saturating_sub(size) / 2;
    let y = (top + bottom).saturating_sub(size) / 2;
    Some(WICRect { X: x.min(side - size) as i32, Y: y.min(side - size) as i32, Width: size as i32, Height: size as i32 })
}

fn decode_pixels(path: &str, max_px: u32, trim_icon: bool) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let p = wz(path);
        let dec = f.CreateDecoderFromFilename(pc(&p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let (mut w0, mut h0) = (0, 0);
        fr.GetSize(&mut w0, &mut h0).ok()?;
        let source: IWICBitmapSource = if trim_icon {
            if w0 != h0 || !(1..=1024).contains(&w0) {
                return None;
            }
            let rgba = f.CreateFormatConverter().ok()?;
            rgba.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            let mut pixels = vec![0; (w0 * h0 * 4) as usize];
            rgba.CopyPixels(std::ptr::null(), w0 * 4, &mut pixels).ok()?;
            let bounds = icon_bounds(w0, &pixels)?;
            let crop = f.CreateBitmapClipper().ok()?;
            crop.Initialize(&rgba, &bounds).ok()?;
            w0 = bounds.Width as u32;
            h0 = bounds.Height as u32;
            crop.cast().ok()?
        } else {
            fr.cast().ok()?
        };
        let k = (max_px as f32 / w0.max(h0) as f32).min(1.0);
        let (w1, h1) = (((w0 as f32 * k) as u32).max(1), ((h0 as f32 * k) as u32).max(1));
        let sc = f.CreateBitmapScaler().ok()?;
        sc.Initialize(&source, w1, h1, WICBitmapInterpolationModeFant).ok()?;
        let cv = f.CreateFormatConverter().ok()?;
        cv.Initialize(&sc, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; (w1 * h1 * 4) as usize];
        cv.CopyPixels(std::ptr::null(), w1 * 4, &mut px).ok()?;
        Some((w1, h1, px))
    }
}
/// miniatura (cache); None se ainda não carregou
pub fn bitmap_from_file(path: &str, max_px: u32) -> Option<ID2D1Bitmap> {
    if path.is_empty() {
        return None;
    }
    let key = format!("{path}|{max_px}");
    let path = path.to_owned();
    bitmap_cached(key, move || load_pixels(&path, max_px))
}

/// como bitmap_from_file, mas carrega na hora (para desenhar dentro do paint, sem esperar a thread)
pub fn bitmap_from_file_sync(path: &str, max_px: u32) -> Option<ID2D1Bitmap> {
    if path.is_empty() {
        return None;
    }
    let key = format!("{path}|{max_px}");
    if let Some(b) = BMP_D2D.get().get_or_insert_with(HashMap::new).get(&key) {
        return Some(b.clone());
    }
    let rt = a().rt.clone()?;
    let (w_, h, px) = load_pixels(path, max_px)?;
    let b = unsafe { bitmap_bgra(&rt, w_, h, &px) }?;
    BMP_D2D.get().get_or_insert_with(HashMap::new).insert(key, b.clone());
    Some(b)
}

fn bitmap_cached(
    key: String,
    load: impl FnOnce() -> Option<(u32, u32, Vec<u8>)> + Send + 'static,
) -> Option<ID2D1Bitmap> {
    if let Some(b) = BMP_D2D.get().get_or_insert_with(HashMap::new).get(&key) {
        return Some(b.clone());
    }
    let px = BMP_PX.lock().unwrap().get_or_insert_with(HashMap::new).get(&key).cloned();
    match px {
        Some(Some((w_, h, px))) => {
            let rt = a().rt.clone()?;
            let b = unsafe { bitmap_bgra(&rt, w_, h, &px) }?;
            BMP_D2D.get().get_or_insert_with(HashMap::new).insert(key, b.clone());
            Some(b)
        }
        Some(None) => None,
        None => {
            if modo_foto() {
                // a foto espera a imagem (sem a thread)
                let (w_, h, pixels) = load()?;
                let rt = a().rt.clone()?;
                let bitmap = unsafe { bitmap_bgra(&rt, w_, h, &pixels) }?;
                BMP_PX.lock().unwrap().get_or_insert_with(HashMap::new).insert(key.clone(), Some((w_, h, pixels)));
                BMP_D2D.get().get_or_insert_with(HashMap::new).insert(key, bitmap.clone());
                return Some(bitmap);
            }
            if !BMP_PENDING.lock().unwrap().get_or_insert_with(HashSet::new).insert(key.clone()) {
                return None;
            }
            let h = HWND_ATOM.load(Ordering::Relaxed);
            std::thread::spawn(move || {
                // no máximo 3 de cada vez: os papéis de parede do Mac têm até 8K
                static SEM: Mutex<i32> = Mutex::new(0);
                loop {
                    let mut n = SEM.lock().unwrap();
                    if *n < 3 {
                        *n += 1;
                        break;
                    }
                    drop(n);
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let res = Box::new(BmpResult { key, px: load() });
                if com.is_ok() {
                    unsafe { CoUninitialize() };
                }
                *SEM.lock().unwrap() -= 1;
                let raw = Box::into_raw(res);
                unsafe {
                    if PostMessageW(HWND(h as *mut c_void), WM_APP_BITMAP, WPARAM(0), LPARAM(raw as isize)).is_err() {
                        drop(Box::from_raw(raw));
                    }
                }
            });
            None
        }
    }
}
/// menu do Mac embaixo de anchor (DIP); índice ou -1
pub fn menu(anchor: RectF, opts: &[String], cur: i32) -> i32 {
    let items: Vec<Item> = opts.iter().enumerate().map(|(i, o)| Item::new(tr(o), i as i32 + 1).checked(i as i32 == cur)).collect();
    let p = app2d::to_screen(a().hwnd, (anchor.left * a().scale) as i32, (anchor.bottom * a().scale) as i32);
    let id = ctxmenu::show_items(a().hwnd, p, &items);
    invalidate();
    if id > 0 {
        id - 1
    } else {
        -1
    }
}
pub fn menu_icons(anchor: RectF, opts: &[(&str, u16)], cur: i32) -> i32 {
    let items: Vec<Item> = opts
        .iter()
        .enumerate()
        .map(|(i, &(o, ic))| Item::new(tr(o), i as i32 + 1).icon(ic).checked(i as i32 == cur))
        .collect();
    let p = app2d::to_screen(a().hwnd, (anchor.left * a().scale) as i32, (anchor.bottom * a().scale) as i32);
    let id = ctxmenu::show_items(a().hwnd, p, &items);
    invalidate();
    if id > 0 {
        id - 1
    } else {
        -1
    }
}
/// ⌃⌄ (no Tahoe, num círculo cinza), como nos menus das linhas
pub fn popup_badge(c: &Ctx, cx: f32, cy: f32) {
    unsafe {
        if a().tahoe {
            fill_ellipse(c, pt(cx, cy), 10.0, if a().dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.06) });
        }
    }
    draw_up_down(c, cx, cy, if a().tahoe { c.text } else { c.text2 });
}
/// botão comum (no Tahoe, cápsula cinza)
pub fn button_face(c: &Ctx, b: RectF, label: &str) {
    draw_button(c, b, label, true, false);
}
/// a folha com campo de texto (pedido de senha do Wi-Fi e parecidos), por cima do conteúdo, como no Mac
pub fn ask_text(title: &str, message: &str, ok_label: &str, password: bool, ok: Rc<dyn Fn(String)>, prefill: &str) {
    let s = &mut a().sheet;
    s.open = true;
    s.title = title.into();
    s.message = message.into();
    s.ok_label = ok_label.into();
    s.password = password;
    s.field.set_text(prefill, false);
    if !prefill.is_empty() {
        let n = s.field.text.len() as i32;
        s.field.select(0, n);
    }
    s.ok = Some(ok);
    a().caret_at = unsafe { GetTickCount() };
    if !a().hwnd.0.is_null() {
        unsafe {
            SetTimer(a().hwnd, T_CARET, 530, None);
        }
    }
    invalidate();
}

// ================= Fontes
fn format(family: &str, size: f32, weight: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, wrap: bool) -> IDWriteTextFormat {
    let f = cjk::format(dw(), family, weight, DWRITE_FONT_STYLE_NORMAL, size, "pt-br").expect("fonte");
    unsafe {
        let _ = comum::cjk::alinhar(&f, al);
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = comum::cjk::quebrar(&f, if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        if !wrap {
            if let Ok(e) = dw().CreateEllipsisTrimmingSign(&f) {
                let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = f.SetTrimming(&t, &e);
            }
        }
    }
    f
}
fn pick_family(names: &[&str]) -> String {
    names.iter().find(|n| app2d::has_font(n)).map(|n| n.to_string()).unwrap_or("Segoe UI".into())
}
fn create_formats() -> Fonts {
    // SF Pro só se estiver instalada neste PC (a licença não permite distribuir); senão a Inter
    // System 1: a fonte do tema em negrito em tudo (comum::tema::FONTE_SYSTEM1)
    let s1 = s1_theme() && app2d::has_font(comum::tema::FONTE_SYSTEM1);
    let ui = if s1 { comum::tema::FONTE_SYSTEM1.to_string() } else { pick_family(&["SF Pro Text", "Inter", "Segoe UI Variable Text", "Segoe UI"]) };
    let disp = if s1 { ui.clone() } else { pick_family(&["SF Pro Display", "SF Pro Text", "Inter", "Segoe UI"]) };
    let body = if s1 { DWRITE_FONT_WEIGHT_BOLD } else if ui == "SF Pro Text" { DWRITE_FONT_WEIGHT_NORMAL } else { DWRITE_FONT_WEIGHT_MEDIUM };
    let icons = pick_family(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]);
    let (l, c) = (DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER);
    let leo = |size: f32, bold: bool, al: DWRITE_TEXT_ALIGNMENT, wrap: bool| {
        // System 1: as mesmas medidas do Leopard, na fonte do tema e sempre em negrito
        let f = if s1 { format(comum::tema::FONTE_SYSTEM1, size, DWRITE_FONT_WEIGHT_BOLD, al, false) } else { format("Lucida Sans Unicode", size, if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL }, al, false) };
        if wrap {
            unsafe {
                let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_WRAP);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            }
        }
        f
    };
    Fonts {
        body: format(&ui, 13.0, body, l, false),
        side: format(&ui, 13.0, body, l, false),
        busca_titulo: format(&ui, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, l, true),
        small: format(&ui, 11.0, body, l, true),
        bold: format(&ui, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, l, false),
        title: format(&disp, 15.0, DWRITE_FONT_WEIGHT_BOLD, l, false),
        glyph: format(&icons, 14.0, DWRITE_FONT_WEIGHT_NORMAL, c, false),
        glyph_small: format(&icons, 11.5, DWRITE_FONT_WEIGHT_NORMAL, c, false),
        center: format(&ui, 13.0, body, c, false),
        small_center: format(&ui, 11.0, body, c, false),
        small_bold_center: format(&ui, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, c, false),
        tile_text: format(&ui, 13.0, DWRITE_FONT_WEIGHT_BOLD, c, false),
        lf: leo(13.0, false, l, false),
        lf_r: leo(13.0, false, DWRITE_TEXT_ALIGNMENT_TRAILING, false),
        lf_b: leo(12.0, true, l, false),
        lf_s: leo(11.0, false, l, true),
        lf_sc: leo(11.0, false, c, true),
        lf_busca_titulo: leo(12.0, true, c, true),
        lf_t: leo(13.0, false, c, false),
    }
}

// ================= Cores
fn colors_base() -> Pal {
    let dark = a().dark;
    let acc = accent();
    let mut sel = if dark { col(acc.r * 0.82, acc.g * 0.82, acc.b * 0.82, 1.0) } else { col(acc.r * 0.9, acc.g * 0.9, acc.b * 0.9, 1.0) };
    // Sequoia: o tom medido na barra lateral dos Ajustes do Sistema do macOS 15 (mais escuro e mais vivo que o destaque)
    if comum::tema::sequoia() && !comum::tema::system1() {
        if let Some(c) = comum::ajustes::selecao_hex(&setting("destaque", "azul"), dark) {
            sel = gg_rgb(c);
        }
    }
    if !a().win_active {
        sel = if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.09) };
    }
    if dark {
        return Pal { side: col(0.0, 0.0, 0.0, 0.22), content: col(0.122, 0.125, 0.137, 1.0), text: col(1.0, 1.0, 1.0, 0.88), text2: col(1.0, 1.0, 1.0, 0.55), text3: col(1.0, 1.0, 1.0, 0.28), line: col(1.0, 1.0, 1.0, 0.08), group: col(1.0, 1.0, 1.0, 0.035), group_line: col(1.0, 1.0, 1.0, 0.07), control: col(1.0, 1.0, 1.0, 0.16), side_sel: sel, side_sel_text: col(1.0, 1.0, 1.0, 1.0), divider: col(0.0, 0.0, 0.0, 0.55) };
    }
    let act = a().win_active;
    Pal { side: col(0.95, 0.95, 0.95, 0.25), content: col(0.925, 0.925, 0.925, 1.0), text: col(0.0, 0.0, 0.0, 0.85), text2: col(0.0, 0.0, 0.0, 0.5), text3: col(0.0, 0.0, 0.0, 0.25), line: col(0.0, 0.0, 0.0, 0.08), group: col(0.0, 0.0, 0.0, 0.028), group_line: col(0.0, 0.0, 0.0, 0.055), control: col(1.0, 1.0, 1.0, 1.0), side_sel: if act { sel } else { col(0.0, 0.0, 0.0, 0.09) }, side_sel_text: if act { col(1.0, 1.0, 1.0, 1.0) } else { col(0.0, 0.0, 0.0, 0.85) }, divider: col(0.0, 0.0, 0.0, 0.12) }
}
fn colors() -> Pal {
    let mut p = colors_base();
    let dark = a().dark;
    if golden() {
        // medido: claro = barra (236,235,236), conteúdo branco, caixas 247; escuro = conteúdo (29,28,29), caixas (49,48,48),
        // barra lateral (43,41,40); seleção na cor de destaque pura
        p.side = if dark { rgb(43, 41, 40, 1.0) } else { rgb(236, 235, 236, 1.0) };
        p.content = if dark { rgb(29, 28, 29, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) };
        let ink = if dark { 1.0 } else { 0.0 };
        p.text = col(ink, ink, ink, 0.847);
        p.text2 = col(ink, ink, ink, if dark { 0.549 } else { 0.498 });
        p.text3 = col(ink, ink, ink, if dark { 0.247 } else { 0.259 });
        p.group = if dark { col(1.0, 1.0, 1.0, 0.088) } else { col(0.0, 0.0, 0.0, 0.031) };
        p.divider = if dark { col(0.0, 0.0, 0.0, 0.5) } else { col(0.0, 0.0, 0.0, 0.06) };
        if a().win_active {
            let destaque = setting("destaque", "azul");
            if destaque == "amarelo" {
                p.side_sel_text = col(0.0, 0.0, 0.0, 0.847);
            }
            p.side_sel = if dark && personal_layout() && destaque == "azul" {
                gg_rgb(0x3478F6)
            } else {
                accent()
            };
        }
        return p;
    }
    if a().tahoe {
        p.content = app2d::tinted(p.content); // Tahoe: o fundo da janela leva um pouco da cor do papel de parede
    }
    if !a().tahoe && leo_theme() {
        p.side = leopard::sidebar(a().win_active, dark);
        p.content = rgb(232, 232, 232, 1.0);
        p.group = col(0.0, 0.0, 0.0, 0.04);
        p.group_line = col(0.0, 0.0, 0.0, 0.14);
        p.line = col(0.0, 0.0, 0.0, 0.1);
        p.side_sel_text = col(1.0, 1.0, 1.0, 1.0);
    }
    if !a().tahoe && s1_theme() {
        // System 1: só preto e branco; o item escolhido da lateral invertido
        let (pr, br_) = (col(0.0, 0.0, 0.0, 1.0), col(1.0, 1.0, 1.0, 1.0));
        return Pal { side: br_, content: br_, text: pr, text2: pr, text3: col(0.0, 0.0, 0.0, 0.5), line: pr, group: br_, group_line: pr, control: br_, side_sel: pr, side_sel_text: br_, divider: pr };
    }
    if !a().tahoe && !leo_theme() && !dark {
        // Sequoia claro (medido numa captura 2x): caixa 232 no fundo 236, divisória 221, borda mais leve
        p.group = col(0.0, 0.0, 0.0, 0.017);
        p.group_line = col(0.0, 0.0, 0.0, 0.036);
        p.line = col(0.0, 0.0, 0.0, 0.047);
        p.side = rgb(225, 224, 223, 1.0); // a lateral do Sequoia claro na mesma captura
        p.content = rgb(237, 237, 236, 1.0);
    }
    p
}
/// a cor do acrílico do DWM que o C++ deixa aparecer atrás da lateral (aqui chapada)
fn acrilico() -> Cor {
    if a().dark {
        col(0.17, 0.17, 0.18, 1.0)
    } else {
        col(0.9, 0.9, 0.91, 1.0)
    }
}
fn round_stroke() -> Option<ID2D1StrokeStyle> {
    static R: Global<Option<ID2D1StrokeStyle>> = Global::new(None);
    if R.get().is_none() {
        let sp = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() };
        *R.get() = unsafe { d2d().CreateStrokeStyle(&sp, None).ok() };
    }
    R.get().clone()
}
fn line(c: &Ctx, x1: f32, y1: f32, x2: f32, y2: f32, w_: f32) {
    unsafe { c.rt.DrawLine(pt(x1, y1), pt(x2, y2), &c.br, w_, round_stroke().as_ref()) }
}
fn polyline(c: &Ctx, pts: &[Ponto], w_: f32) {
    unsafe { draw_polyline(&c.rt, &c.br, pts, w_, false, round_stroke().as_ref()) }
}
fn strokes(c: &Ctx, segs: &[(Ponto, Ponto)], w_: f32) {
    unsafe { draw_strokes(&c.rt, &c.br, segs, w_, round_stroke().as_ref()) }
}
/// degradê vertical com cantos (rad) — usado pelos controles Aqua
fn leo_fill(c: &Ctx, r: RectF, rad: f32, st: &[(f32, Cor)]) {
    if s1_theme() {
        // System 1: sem degradê nem gel; o branco chapado (o contorno preto vem de quem chama)
        unsafe {
            c.br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            c.rt.FillRoundedRectangle(&rr(r, rad, rad), &c.br);
        }
        return;
    }
    unsafe {
        if let Some(lb) = gradient(c, st, pt(0.0, r.top), pt(0.0, r.bottom)) {
            c.rt.FillRoundedRectangle(&rr(r, rad, rad), &lb);
        }
    }
}
/// gel do Aqua: claro em cima, a quebra do brilho no meio e a luz de baixo (azul) ou o branco perolado (pílula comum)
fn leo_gel(c: &Ctx, r: RectF, rad: f32, blue: bool) {
    if blue {
        leo_fill(c, r, rad, &[(0.0, col(0.66, 0.8, 0.98, 1.0)), (0.5, col(0.38, 0.6, 0.93, 1.0)), (0.5, col(0.24, 0.47, 0.87, 1.0)), (1.0, col(0.58, 0.82, 1.0, 1.0))]);
    } else {
        leo_fill(c, r, rad, &[(0.0, col(1.0, 1.0, 1.0, 1.0)), (0.5, col(0.95, 0.95, 0.95, 1.0)), (0.5, col(0.88, 0.88, 0.88, 1.0)), (1.0, col(0.98, 0.98, 0.98, 1.0))]);
    }
}
fn group_r() -> f32 {
    if a().tahoe {
        11.0
    } else {
        GROUP_R
    }
}
fn panel_r() -> f32 {
    19.0
}
fn panel_rect(h: f32) -> RectF {
    rf(7.0, 7.0, a().m.side_w - 1.0, (h - 7.0).floor())
}
fn client_dip() -> (f32, f32) {
    if let Some(s) = a().foto {
        return s;
    }
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(a().hwnd, &mut r);
    }
    (r.right as f32 / a().scale, r.bottom as f32 / a().scale)
}
fn invalidate() {
    if A.get().is_some() && !a().hwnd.0.is_null() {
        unsafe {
            let _ = InvalidateRect(a().hwnd, None, FALSE);
        }
    }
}
fn inr(r: &RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
/// Posição atual da rolagem em DIPs (subpixel durante o movimento para deslizar liso; o destino já cai no pixel)
thread_local! {
    /// a página mostrada e quando ela mudou
    static PAGINA_EM: std::cell::RefCell<(String, Option<std::time::Instant>)> = const { std::cell::RefCell::new((String::new(), None)) };
}
/// "Animações líquidas": a página nova entra deslizando 24 pt da direita na mola do popup do rust-glass (0,36 / 0,80).
/// Devolve a transformação de antes para restaurar depois do conteúdo
fn transicao_pagina(rt: &ID2D1RenderTarget) -> Option<comum::windows::Foundation::Numerics::Matrix3x2> {
    let titulo = a().page.title.clone();
    let t = PAGINA_EM.with(|p| {
        let mut p = p.borrow_mut();
        if p.0 != titulo {
            let primeira = p.0.is_empty();
            p.0 = titulo;
            p.1 = if primeira { None } else { Some(std::time::Instant::now()) };
        }
        p.1.map(|t| t.elapsed().as_secs_f32())
    })?;
    if !comum::liquido::em_tudo() || comum::liquido::reduzir_movimento() || t > 0.8 {
        return None;
    }
    let e = comum::liquido_mola(t, 0.36, 0.80);
    let mut old = mat::ident();
    unsafe {
        rt.GetTransform(&mut old);
        rt.SetTransform(&mat::mul(&mat::trans(24.0 * (1.0 - e), 0.0), &old));
    }
    invalidate();
    Some(old)
}
fn rolo_px() -> f32 {
    a().scroll_s.pos + a().scroll_s.elastico_px()
}
/// Posição da rolagem para DESENHAR, alinhada ao pixel físico: o DirectWrite encaixa a linha de base do texto na
/// grade de pixels, então rolar em subpixel fazia os rótulos (botões, linhas) oscilarem ~1 px em relação às faces
/// durante a mola. A mola continua contínua; só o desenho anda em passos de pixel do dispositivo.
fn rolo_desenho() -> f32 {
    let s = a().scale.max(1.0);
    ((a().scroll_s.pos + a().scroll_s.elastico_px()) * s).round() / s
}
fn side_rolo_px() -> f32 {
    a().side_s.pos + a().side_s.elastico_px()
}
fn side_rolo_desenho() -> f32 {
    let s = a().scale.max(1.0);
    ((a().side_s.pos + a().side_s.elastico_px()) * s).round() / s
}

// ================= Navegação
fn show_page() {
    if a().hist_at < 0 {
        return;
    }
    if a().slider_preview.is_some() {
        finish_slider(false);
    }
    let items = sidebar_items();
    let e = &mut a().hist[a().hist_at as usize];
    if e.side < 0 || e.side as usize >= items.len() {
        e.side = 0;
    }
    let e = e.clone();
    let (b, t) = match e.stack.last() {
        None => (items[e.side as usize].build.clone(), items[e.side as usize].name.clone()),
        Some((t, b)) => (b.clone(), t.clone()),
    };
    let t0 = std::time::Instant::now();
    let mut p = b();
    let ms = t0.elapsed().as_millis();
    // ajustes.log: cada página aberta com o tempo de montagem (e as remontagens lentas), para o próximo travamento
    if !modo_foto() && (t != a().page.title || ms >= 100) {
        sentinela::log_linha(&format!("página \"{t}\" montada em {ms} ms"));
    }
    p.title = t;
    if let Some(alvo) = a().foco_busca.as_ref().map(|f| f.alvo) {
        if !mesmo_alvo_busca(alvo, &a().page, &p) {
            a().foco_busca = None;
        }
    }
    a().page = Rc::new(p);
}

fn mesmo_alvo_busca(alvo: Alvo, anterior: &Page, novo: &Page) -> bool {
    let Some((antes, depois)) = anterior.groups.get(alvo.grupo).zip(novo.groups.get(alvo.grupo)) else {
        return false;
    };
    if antes.title != depois.title {
        return false;
    }
    let Some(i) = alvo.linha else { return antes.subtitle == depois.subtitle; };
    antes.rows.get(i).zip(depois.rows.get(i)).is_some_and(|(a, b)| {
        a.kind == b.kind && a.label == b.label && a.button == b.button
            && (!a.label.is_empty() || a.detail == b.detail)
    })
}

fn select_side(i: usize) {
    if i >= sidebar_items().len() {
        return;
    }
    if a().foco_busca.take().is_some() {
        invalidate();
    }
    if leo() && (a().leo_all || searching()) {
        // Leopard: abriu um painel
        a().leo_all = false;
        a().search.set_text("", false);
        a().search_focus = false;
        update_side_visible();
        invalidate();
    }
    if a().hist_at >= 0 {
        let e = &a().hist[a().hist_at as usize];
        if e.side == i as i32 && e.stack.is_empty() {
            return;
        }
    }
    let at = a().hist_at;
    a().hist.truncate((at + 1) as usize);
    a().hist.push(Entry { side: i as i32, stack: Vec::new() });
    a().hist_at += 1;
    show_page();
    a().scroll_s.snap(0.0);
    let id = sidebar_items()[i].id.clone();
    set_setting("ajustes_pagina", &id);
    invalidate();
}
/// volta uma página (o botão ‹ da barra)
pub fn go_back() {
    go(-1);
}
fn go(delta: i32) {
    let to = a().hist_at + delta;
    if to < 0 || to as usize >= a().hist.len() {
        return;
    }
    a().foco_busca = None;
    a().hist_at = to;
    show_page();
    a().scroll_s.snap(0.0);
    invalidate();
}
// Issue #292: a busca só olhava o nome do painel e umas palavras-chave; "gênio" não achava a opção do efeito. Agora
// cada painel é montado uma vez (na primeira busca) e entram no texto procurado os títulos dos grupos, os rótulos, as
// descrições e as opções de cada linha, no português do código e na língua do WacOS.
static SIDE_TEXTO: Global<Vec<Option<String>>> = Global::new(Vec::new());
fn texto_do_painel(i: usize) -> String {
    let items = sidebar_items();
    let cache = SIDE_TEXTO.get();
    if cache.len() != items.len() {
        *cache = vec![None; items.len()];
    }
    if let Some(t) = &cache[i] {
        return t.clone();
    }
    let mut t = String::new();
    let mut add = |s: &str| {
        if s.is_empty() {
            return;
        }
        t.push(' ');
        t.push_str(s);
        let tr_ = tr(s);
        if tr_ != s {
            t.push(' ');
            t.push_str(&tr_);
        }
    };
    let pg = (items[i].build)();
    for g in &pg.groups {
        add(&g.title);
        add(&g.subtitle);
        for r in &g.rows {
            add(&r.label);
            add(&r.detail);
            add(&r.button);
            for o in &r.options {
                add(o);
            }
        }
    }
    let t = t.to_lowercase();
    SIDE_TEXTO.get()[i] = Some(t.clone());
    t
}
fn filtrar_paineis() {
    let q = a().search.string().to_lowercase();
    let n = sidebar_items().len();
    a().side_visible = (0..n)
        .filter(|&i| sidebar_items()[i].id != "conta") // é o cabeçalho da conta, no topo
        .filter(|&i| {
            if q.is_empty() {
                return true;
            }
            let it = &sidebar_items()[i];
            let base = format!("{} {} {}", it.name, tr(&it.name), it.keywords).to_lowercase();
            base.contains(&q) || texto_do_painel(i).contains(&q)
        })
        .map(|i| (i, None))
        .collect();
    a().search_query = q;
}

// Guarda os textos por campo para mostrar de onde veio o resultado (issue #292).
struct PaginaIndexada {
    rota: Rc<[String]>,
    caminho: Rc<str>,
    indice: IndicePainel,
    atalhos: Vec<(Alvo, Rc<[String]>)>,
}

struct ResultadoPagina {
    rota: Rc<[String]>,
    caminho: Rc<str>,
    texto: Resultado,
}

type ResultadosBusca = Rc<[(usize, Option<ResultadoPagina>)]>;

struct PaginaPendente {
    painel: usize,
    rota: Vec<String>,
    montar: Builder,
}

struct IndiceBusca {
    idioma: usize,
    paineis: Vec<Vec<PaginaIndexada>>,
    pendentes: Vec<PaginaPendente>,
}

static INDICE_BUSCA: Global<Option<IndiceBusca>> = Global::new(None);

thread_local! {
    static INDEXANDO_BUSCA: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub fn indexando_busca() -> bool {
    INDEXANDO_BUSCA.get()
}

fn montar_indice<T>(f: impl FnOnce() -> T) -> T {
    let anterior = INDEXANDO_BUSCA.replace(true);
    let resultado = f();
    INDEXANDO_BUSCA.set(anterior);
    resultado
}

fn contexto_busca(it: &SideItem, rota: &[String]) -> String {
    std::iter::once(tr(&it.name)).chain(rota.iter().take(rota.len().saturating_sub(1)).map(|s| tr(s)))
        .collect::<Vec<_>>().join(" ")
}

fn textos_do_painel(it: &SideItem, pg: &Page, rota: &[String]) -> IndicePainel {
    let titulo = rota.last().unwrap_or(&it.name);
    let mut indice = IndicePainel::new(tr(titulo));
    if !rota.is_empty() {
        indice = indice.com_contexto(contexto_busca(it, rota));
    }
    let add = |indice: &mut IndicePainel, s: &str, prioridade, alvo| {
        let traducao = tr(s);
        if traducao != s {
            indice.adicionar(s.replace(['\r', '\n'], " "), prioridade - 12, alvo);
        }
        indice.adicionar(traducao.replace(['\r', '\n'], " "), prioridade, alvo);
    };
    for (grupo, g) in pg.groups.iter().enumerate() {
        let cabecalho = Alvo { grupo, linha: None };
        indice.rotular(cabecalho, tr(&g.title));
        add(&mut indice, &g.title, 34, Some(cabecalho));
        add(&mut indice, &g.subtitle, 12, Some(cabecalho));
        for (linha, r) in g.rows.iter().enumerate() {
            let linha = Alvo { grupo, linha: Some(linha) };
            let rotulo = if r.nota { &g.title } else if r.label.is_empty() { &r.button } else { &r.label };
            indice.rotular(linha, tr(rotulo).replace(['\r', '\n'], " "));
            let alvo = Some(linha);
            add(&mut indice, &r.label, 38, alvo);
            add(&mut indice, &r.detail, 12, alvo);
            add(&mut indice, &r.button, 38, alvo);
            for o in &r.options {
                add(&mut indice, o, 34, alvo);
                let rotulo = tr(&r.label);
                let opcao = tr(o);
                if !rotulo.is_empty() {
                    indice.adicionar(format!("{rotulo} · {opcao}"), 30, alvo);
                }
            }
        }
    }
    indice.adicionar(titulo.clone(), 18, None);
    if rota.is_empty() {
        indice.adicionar(it.keywords.clone(), -16, None);
    }
    indice
}

fn indexar_pagina(it: &SideItem, pg: &Page, rota: &[String]) -> PaginaIndexada {
    let caminho = std::iter::once(tr(&it.name)).chain(rota.iter().map(|s| tr(s)))
        .collect::<Vec<_>>().join(busca::SEPARADOR_CAMINHO);
    let atalhos = pg.groups.iter().enumerate().flat_map(|(grupo, g)| {
        g.rows.iter().enumerate().filter_map(move |(linha, r)| {
            r.subpagina.as_ref().map(|sub| (Alvo { grupo, linha: Some(linha) }, sub))
        })
    }).map(|(alvo, sub)| {
        let rota = rota.iter().cloned().chain(std::iter::once(sub.titulo.clone())).collect();
        (alvo, rota)
    }).collect();
    PaginaIndexada {
        rota: Rc::from(rota),
        caminho: caminho.into(),
        indice: textos_do_painel(it, pg, rota),
        atalhos,
    }
}

impl IndiceBusca {
    fn novo(idioma: usize, items: &[SideItem]) -> Self {
        let mut paineis = Vec::with_capacity(items.len());
        let mut pendentes = Vec::new();
        for (painel, it) in items.iter().enumerate() {
            if it.id == "conta" {
                paineis.push(Vec::new());
                continue;
            }
            // Nomes e palavras-chave disponíveis antes de montar qualquer painel.
            paineis.push(vec![indexar_pagina(it, &Page::default(), &[])]);
            pendentes.push(PaginaPendente { painel, rota: Vec::new(), montar: Rc::clone(&it.build) });
        }
        pendentes.reverse();
        Self { idioma, paineis, pendentes }
    }

    fn indexar_proxima(&mut self, items: &[SideItem]) -> bool {
        let Some(PaginaPendente { painel, rota, montar }) = self.pendentes.pop() else {
            return false;
        };
        let pg = montar_indice(|| montar());
        let indexada = indexar_pagina(&items[painel], &pg, &rota);
        for sub in pg.groups.iter().rev().flat_map(|g| g.rows.iter().rev()).filter_map(|r| r.subpagina.as_ref()) {
            if !rota.contains(&sub.titulo) {
                let mut rota = rota.clone();
                rota.push(sub.titulo.clone());
                self.pendentes.push(PaginaPendente { painel, rota, montar: builder(sub.montar) });
            }
        }
        if rota.is_empty() {
            self.paineis[painel][0] = indexada;
        } else {
            self.paineis[painel].push(indexada);
        }
        true
    }

    fn buscar(&self, consulta: &Consulta) -> ResultadosBusca {
        let buscar = |corrigir| {
            self.paineis.iter().enumerate().flat_map(|(i, paginas)| {
                paginas.iter().filter_map(move |p| {
                    let (pontos, texto) = p.indice.buscar(consulta, corrigir)?;
                    let atalho = p.atalhos.iter().find(|(alvo, _)| Some(*alvo) == texto.alvo).map(|(_, rota)| rota.clone());
                    Some((i, pontos, ResultadoPagina { rota: p.rota.clone(), caminho: p.caminho.clone(), texto }, atalho))
                })
            }).collect::<Vec<_>>()
        };
        let mut vis = buscar(false);
        if vis.is_empty() && self.pendentes.is_empty() && consulta.aceita_correcao() {
            vis = buscar(true);
        }
        // Se a subpágina já aparece como resultado, omite a linha que só leva a ela.
        let paginas_diretas: HashSet<_> = vis.iter().filter(|(_, _, r, _)| r.texto.alvo.is_none())
            .map(|(i, _, r, _)| (*i, r.rota.clone())).collect();
        vis.retain(|(i, _, _, atalho)| atalho.as_ref().is_none_or(|rota| !paginas_diretas.contains(&(*i, rota.clone()))));
        vis.sort_by_key(|(_, pontos, _, _)| std::cmp::Reverse(*pontos));
        vis.into_iter().map(|(i, _, resultado, _)| (i, Some(resultado))).collect()
    }
}

fn indice_desatualizado(indice: &Option<IndiceBusca>, items: &[SideItem]) -> bool {
    indice.as_ref().is_none_or(|i| i.idioma != idioma::current() || i.paineis.len() != items.len())
}

fn searching() -> bool {
    !a().search_query.is_empty()
}
fn update_side_visible() {
    let detalhada = setting("ajustes_busca_controles", "0") == "1";
    if a().busca_controles != detalhada {
        a().busca_controles = detalhada;
        a().foco_busca = None;
        a().side_s.snap(0.0);
        *INDICE_BUSCA.get() = None;
    }
    if !detalhada {
        return filtrar_paineis();
    }
    let consulta = Consulta::new(&a().search.string());
    if consulta.frase != a().search_query {
        a().foco_busca = None;
        a().side_s.snap(0.0);
        if leo() {
            a().scroll_s.snap(0.0);
        }
    }
    let items = sidebar_items();
    let cache = INDICE_BUSCA.get();
    let desatualizado = indice_desatualizado(cache, items);
    if consulta.frase == a().search_query && !desatualizado {
        return;
    }
    a().side_visible = if consulta.frase.is_empty() {
        items.iter().enumerate().filter(|(_, it)| it.id != "conta").map(|(i, _)| (i, None)).collect()
    } else {
        if desatualizado {
            *cache = Some(IndiceBusca::novo(idioma::current(), items));
        }
        cache.as_ref().unwrap().buscar(&consulta)
    };
    a().search_query = consulta.frase;
    if searching() {
        agendar_indice_busca();
    }
}

fn agendar_indice_busca() {
    if !a().busca_controles || a().timer_busca || a().hwnd.0.is_null() {
        return;
    }
    let cache = INDICE_BUSCA.get();
    if indice_desatualizado(cache, sidebar_items()) || cache.as_ref().is_some_and(|i| !i.pendentes.is_empty()) {
        a().timer_busca = unsafe { SetTimer(a().hwnd, T_BUSCA, 10, None) } != 0;
    }
}

fn avancar_indice_busca() -> bool {
    if !a().busca_controles || (!searching() && !a().search_focus) {
        return false;
    }
    let items = sidebar_items();
    let cache = INDICE_BUSCA.get();
    if indice_desatualizado(cache, items) {
        *cache = Some(IndiceBusca::novo(idioma::current(), items));
    }
    let indice = cache.as_mut().unwrap();
    let inicio = std::time::Instant::now();
    // WM_TIMER deixa entrada e pintura passarem entre lotes.
    while indice.indexar_proxima(items) {
        if inicio.elapsed() >= std::time::Duration::from_millis(5) {
            break;
        }
    }
    if searching() {
        a().side_visible = indice.buscar(&Consulta::new(&a().search_query));
        invalidate();
    }
    !indice.pendentes.is_empty()
}

fn estado_busca_vazia() -> String {
    if a().timer_busca {
        tr_pick("Buscando…", "Searching…")
    } else {
        tr_pick("Nenhum resultado.", "No results.")
    }
}

fn resultado_selecionado(i: usize, resultado: Option<&ResultadoPagina>) -> bool {
    let Some(e) = usize::try_from(a().hist_at).ok().and_then(|n| a().hist.get(n)) else { return false; };
    e.side == i as i32 && resultado.is_none_or(|r| {
        e.stack.len() == r.rota.len() && e.stack.iter().zip(r.rota.iter()).all(|((titulo, _), passo)| titulo == passo)
    })
}

fn abrir_resultado_busca(vis: ResultadosBusca, pos: usize) {
    let Some((i, resultado)) = vis.get(pos) else { return; };
    let i = *i;
    let Some(resultado) = resultado else { select_side(i); return; };
    let consulta = Consulta::new(&a().search_query);
    if leo() || !resultado_selecionado(i, Some(resultado)) {
        select_side(i);
        let mut pagina = Rc::clone(&a().page);
        let mut caminho = Vec::new();
        for (n, passo) in resultado.rota.iter().enumerate() {
            let sub = pagina.groups.iter().flat_map(|g| &g.rows)
                .filter_map(|r| r.subpagina.as_ref()).find(|sub| sub.titulo == *passo).cloned();
            let Some(sub) = sub else { return; };
            if n + 1 < resultado.rota.len() {
                pagina = Rc::new(montar_indice(sub.montar));
            }
            caminho.push(sub);
        }
        if let Some((destino, ancestrais)) = caminho.split_last() {
            // Registra os pais para Voltar sem ler dados de cada tela intermediária.
            for sub in ancestrais {
                registra_subpagina(&sub.titulo, builder(sub.montar));
            }
            if let Some(abrir) = destino.abrir {
                abrir();
            } else {
                push_page(&destino.titulo, destino.montar);
            }
        }
    }
    a().search_focus = false;
    // O painel pode ter mudado desde que entrou no índice. Localiza a linha
    // na página aberta, usando a consulta original (inclusive no Leopard).
    let indice = textos_do_painel(&sidebar_items()[i], &a().page, &resultado.rota);
    let encontrado = indice.buscar(&consulta, false)
        .or_else(|| consulta.aceita_correcao().then(|| indice.buscar(&consulta, true)).flatten());
    a().foco_busca = encontrado.and_then(|(_, r)| r.alvo)
        .map(|alvo| FocoBusca { alvo, revelar: true, area: None });
    invalidate();
}

fn desenhar_foco_busca(c: &Ctx, alvo: Alvo, area: RectF) {
    let Some(foco) = a().foco_busca.as_mut().filter(|f| f.alvo == alvo) else {
        return;
    };
    if foco.revelar {
        foco.area = Some(area);
    }
    if area.bottom - area.top > 4.0 {
        let r = inflate(area, -2.0);
        let acc = c.accent;
        unsafe {
            fill_rr(c, r, 6.0, col(acc.r, acc.g, acc.b, 0.13));
            stroke_rr(c, r, 6.0, acc, 1.5);
        }
    }
}

fn rolo_alvo_busca(atual: f32, area: RectF, topo: f32, fundo: f32, maximo: f32) -> f32 {
    let topo = topo + 12.0;
    let fundo = fundo - 12.0;
    if area.top >= topo && area.bottom <= fundo {
        return atual;
    }
    let delta = if area.bottom - area.top > fundo - topo {
        area.top - topo
    } else {
        (area.top + area.bottom - topo - fundo) * 0.5
    };
    (atual + delta).clamp(0.0, maximo)
}

// ================= Layout do conteúdo
fn row_height(r: &Row, w_: f32) -> f32 {
    if let Some(height) = &r.height_for_width {
        return height(w_);
    }
    if r.nota {
        return (9.0 + text_height(&r.label, &a().f.small, w_ - 20.0) + 11.0).max(38.0);
    }
    if r.kind == Kind::Custom || r.height > 0.0 {
        return r.height;
    }
    let mut h = if r.icon != 0 {
        if golden() {
            49.0
        } else if !a().tahoe && !leo() {
            43.0 // Sequoia: 43 pt entre as divisórias (medido numa captura 2x)
        } else {
            42.0
        }
    } else {
        a().m.row_h
    };
    if r.kind == Kind::Slider && r.has_def {
        h += 14.0; // espaço para a marca "Padrão" embaixo do trilho
    }
    if !r.detail.is_empty() {
        let (topo, reserva) = detail_box(r);
        let tw = w_ - 20.0 - if r.icon != 0 { 32.0 } else { 0.0 } - reserva;
        h = h.max(topo + text_height(&r.detail, &a().f.small, tw) + 12.0);
    }
    h
}
/// a explicação embaixo do rótulo: onde começa (pt do topo da linha) e quanto da direita fica para o controle. A mesma
/// conta na altura e no desenho: antes a altura media numa largura e o desenho quebrava noutra (mais estreita, a do
/// valor do menu), e o texto passava do fundo da linha. Com controle baixo (botão, chave) o texto fica ao lado dele;
/// com menu, valor ou link, usa a largura toda, logo abaixo do controle
fn detail_box(r: &Row) -> (f32, f32) {
    match r.kind {
        Kind::Toggle => (29.0, if a().tahoe { 50.0 } else { 40.0 }),
        Kind::Button => (29.0, button_rect(&r.button, 0.0, 0.0).right - button_rect(&r.button, 0.0, 0.0).left + 10.0),
        _ => (35.0, 0.0),
    }
}
fn header_height(g: &Group, w_: f32) -> f32 {
    if g.title.is_empty() && g.subtitle.is_empty() {
        return 0.0;
    }
    let mut h = 0.0;
    if !g.title.is_empty() {
        h += 18.0;
    }
    if !g.subtitle.is_empty() {
        h += text_height(&g.subtitle, &a().f.small, w_ - 20.0) + 2.0;
    }
    h + if !a().tahoe && !leo() && !golden() { 9.0 } else { 7.0 } // Sequoia: 2 pt a mais até a caixa
}

// ================= Desenho dos controles
/// os tons dos controles cheios no Sequoia (topo, meio, base), medidos no macOS 15; nos outros temas, nada
fn tons_controle() -> Option<[Cor; 3]> {
    if !comum::tema::sequoia() || comum::tema::system1() {
        return None;
    }
    comum::ajustes::controle_hex(&setting("destaque", "azul"), a().dark).map(|t| [gg_rgb(t[0]), gg_rgb(t[1]), gg_rgb(t[2])])
}
/// a cor de um controle cheio: o tom do meio medido no Sequoia, o destaque nos outros temas
pub fn cor_controle(c: &Ctx) -> Cor {
    tons_controle().map(|t| t[1]).unwrap_or(c.accent)
}
fn draw_toggle(c: &Ctx, r: RectF, on: bool, t: f32, enabled: bool, chave: &str) {
    let dark = a().dark;
    unsafe {
        if leo() {
            // Leopard: caixa de seleção Aqua de 14 px (gel azul com o visto ligada; perolada desligada)
            let (x, y) = (r.right - 10.0 - 14.0, (r.top + r.bottom) / 2.0 - 7.0);
            let b = rf(x, y, x + 14.0, y + 14.0);
            fill_rr(c, rf(b.left, b.top + 1.0, b.right, b.bottom + 1.0), 3.0, col(1.0, 1.0, 1.0, 0.6));
            leo_gel(c, b, 3.0, on);
            stroke_rr(c, inflate(b, -0.5), 2.5, if on { col(0.12, 0.27, 0.58, if enabled { 0.9 } else { 0.4 }) } else { col(0.0, 0.0, 0.0, if enabled { 0.42 } else { 0.2 }) }, 1.0);
            if on {
                c.br.SetColor(&col(0.05, 0.08, 0.15, if enabled { 0.95 } else { 0.4 }));
                polyline(c, &[pt(x + 3.2, y + 7.2), pt(x + 6.0, y + 10.5), pt(x + 11.5, y + 2.8)], 2.0);
            }
            return;
        }
        if a().tahoe {
            // Tahoe: switch pequeno de 36 × 16, o pino uma pílula branca
            let (tw, th) = (36.0, 16.0);
            let (x, y) = (r.right - 10.0 - tw, (r.top + r.bottom) / 2.0 - th / 2.0);
            // "Animações líquidas": o botão do Toggle do rust-glass (vira lente ao ser segurado, pula na troca)
            let knob = comum::liquido::Cor4 { r: 1.0, g: 1.0, b: 1.0, a: if enabled { 1.0 } else { 0.7 } };
            let liq_pos = liq::interruptor(chave, rf(x, y, x + tw, y + th), on, enabled, knob, dark);
            let pos = liq_pos.unwrap_or(if on { t } else { 1.0 - t });
            let pc_ = pos.clamp(0.0, 1.0);
            let off = if dark { col(1.0, 1.0, 1.0, 0.18) } else { col(0.0, 0.0, 0.0, 0.1) };
            let onc = c.accent;
            let mut cl = col(off.r + (onc.r - off.r) * pc_, off.g + (onc.g - off.g) * pc_, off.b + (onc.b - off.b) * pc_, off.a + (onc.a - off.a) * pc_);
            if !enabled {
                cl.a *= 0.5;
            }
            fill_rr(c, rf(x, y, x + tw, y + th), th / 2.0, cl);
            if liq_pos.is_some() {
                return;
            }
            let kw = 20.0;
            let kx = x + 2.0 + pos * (tw - 4.0 - kw);
            let k = rf(kx, y + 2.0, kx + kw, y + th - 2.0);
            let kr = (th - 4.0) / 2.0;
            fill_rr(c, rf(k.left, k.top + 0.6, k.right, k.bottom + 0.6), kr, col(0.0, 0.0, 0.0, 0.16));
            fill_rr(c, k, kr, col(1.0, 1.0, 1.0, if enabled { 1.0 } else { 0.7 }));
            return;
        }
        // chave "mini" do Ajustes do Sequoia: 26 x 15
        let (x, y) = (r.right - 10.0 - 26.0, (r.top + r.bottom) / 2.0 - 7.5);
        let pos = if on { t } else { 1.0 - t };
        let off = if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.09) };
        let onc = cor_controle(c);
        let mut cl = col(off.r + (onc.r - off.r) * pos, off.g + (onc.g - off.g) * pos, off.b + (onc.b - off.b) * pos, off.a + (onc.a - off.a) * pos);
        if !enabled {
            cl.a *= 0.5;
        }
        let track = rf(x, y, x + 26.0, y + 15.0);
        fill_rr(c, track, 7.5, cl);
        // Sequoia: a chave ligada é um degradê do tom de cima ao de baixo, como no Mac
        if let (Some(tons), true) = (tons_controle(), enabled && pos > 0.0) {
            if let Some(g) = paginas::gradient(c, &[(0.0, tons[0]), (1.0, tons[2])], pt(x, y), pt(x, y + 15.0)) {
                g.SetOpacity(pos);
                c.rt.FillRoundedRectangle(&rr(track, 7.5, 7.5), &g);
            }
        }
        if !dark && pos < 0.5 {
            stroke_rr(c, track, 7.5, col(0.0, 0.0, 0.0, 0.06), 0.6);
        }
        let kx = x + 7.5 + pos * 11.0;
        fill_ellipse(c, pt(kx, y + 7.9), 6.8, col(0.0, 0.0, 0.0, 0.18));
        fill_ellipse(c, pt(kx, y + 7.5), 6.5, col(1.0, 1.0, 1.0, if enabled { 1.0 } else { 0.7 }));
    }
}
fn draw_up_down(c: &Ctx, cx: f32, cy: f32, cl: Cor) {
    unsafe { c.br.SetColor(&cl) };
    polyline(c, &[pt(cx - 3.0, cy - 1.8), pt(cx, cy - 4.6), pt(cx + 3.0, cy - 1.8)], 1.25);
    polyline(c, &[pt(cx - 3.0, cy + 1.8), pt(cx, cy + 4.6), pt(cx + 3.0, cy + 1.8)], 1.25);
}
fn draw_chevron_right(c: &Ctx, cx: f32, cy: f32, cl: Cor) {
    unsafe { c.br.SetColor(&cl) };
    if !a().tahoe && !leo() && !leo_theme() {
        // Sequoia (medido numa captura 2x): mais curta e meio ponto à esquerda
        let cx = cx - 0.5;
        polyline(c, &[pt(cx - 2.0, cy - 4.0), pt(cx + 2.5, cy), pt(cx - 2.0, cy + 4.0)], 1.5);
        return;
    }
    polyline(c, &[pt(cx - 2.0, cy - 4.5), pt(cx + 2.5, cy), pt(cx - 2.0, cy + 4.5)], 1.5);
}
fn button_rect(label: &str, right: f32, cy: f32) -> RectF {
    // Tahoe: botão regular de 24 em cápsula (raio = altura / 2)
    let w_ = (text_width(label, &a().f.center) + if a().tahoe { 28.0 } else { 22.0 }).max(60.0);
    let h = if a().tahoe { 12.0 } else { 11.0 };
    rf(right - w_, cy - h, right, cy + h)
}
fn draw_button(c: &Ctx, b: RectF, label: &str, enabled: bool, primary: bool) {
    let dark = a().dark;
    let cf_ = a().f.center.clone();
    unsafe {
        if leo() {
            // Leopard: pílula Aqua perolada (o botão padrão em gel azul), contorno cinza e o relevo branco embaixo
            let rad = (b.bottom - b.top) / 2.0;
            fill_rr(c, rf(b.left, b.top + 1.0, b.right, b.bottom + 1.0), rad, col(1.0, 1.0, 1.0, 0.6));
            leo_gel(c, b, rad, primary);
            stroke_rr(c, inflate(b, -0.5), rad - 0.5, if primary { col(0.12, 0.27, 0.58, 0.9) } else { col(0.0, 0.0, 0.0, 0.4) }, 1.0);
            text(c, label, b, &cf_, col(0.0, 0.0, 0.0, if enabled { 0.9 } else { 0.35 }));
            return;
        }
        let papel = if primary { comum::kit::Papel::Principal } else { comum::kit::Papel::Plano };
        let rotulo = tr(label);
        comum::kit::Botao::novo(b, &rotulo, papel).ativo(enabled).em(&c.rt, &c.br).formato(&cf_).destaque(c.accent).tema(dark, a().tahoe).raio(if a().tahoe { (b.bottom - b.top) / 2.0 } else { 5.5 }).desenhar();
    }
}
fn slider_value(r: &Row) -> f32 {
    r.get_f.as_ref().map(|g| ((g() - r.min) / (r.max - r.min).max(0.0001)).clamp(0.0, 1.0)).unwrap_or(0.0)
}
/// trilho do slider (à direita da linha, com espaço para os ícones/rótulos das pontas)
fn slider_track(r: &Row, row: RectF) -> RectF {
    // macOS 27 (Ajustes > Aparência, 2x): trilho de 5,75 de 213 da borda da caixa até 33,5 da outra
    if r.gg {
        return rf(row.left + 213.0, row.top + 15.75 - 2.875, row.right - 33.5, row.top + 15.75 + 2.875);
    }
    let small = a().f.small.clone();
    let gw = |s: &str| if s.is_empty() { 0.0 } else if s.encode_utf16().next().unwrap_or(0) >= 0xE000 { 22.0 } else { text_width(s, &small) + 10.0 };
    let (max_w, min_w) = (gw(&r.max_glyph), gw(&r.min_glyph));
    let right = row.right - 12.0 - max_w;
    let w_ = 240f32.min((row.right - row.left) * 0.5);
    let mut left = right - w_;
    let label_end = row.left + 10.0 + text_width(&r.label, &a().f.body) + 16.0; // o rótulo nunca fica embaixo do slider
    if left - min_w < label_end {
        left = label_end + min_w;
    }
    let cy = if r.has_def { row.top + a().m.row_h / 2.0 } else { (row.top + row.bottom) / 2.0 };
    rf(left, cy - 2.0, right, cy + 2.0)
}
fn slider_default(r: &Row) -> f32 {
    ((r.def - r.min) / (r.max - r.min).max(0.0001)).clamp(0.0, 1.0)
}
fn draw_slider(c: &Ctx, r: &Row, row: RectF, arrastando: bool, chave: &str) {
    let t = slider_track(r, row);
    let v = slider_value(r);
    let dark = a().dark;
    unsafe {
        if leo() {
            // Leopard: trilho fino afundado e o botão redondo de gel perolado do Aqua
            let cy = (t.top + t.bottom) / 2.0;
            let tr_ = rf(t.left, cy - 2.5, t.right, cy + 2.5);
            leo_fill(c, tr_, 2.5, &[(0.0, col(0.55, 0.55, 0.55, 1.0)), (1.0, col(0.8, 0.8, 0.8, 1.0))]);
            stroke_rr(c, tr_, 2.5, col(0.0, 0.0, 0.0, 0.3), 0.8);
            let kx = t.left + v * (t.right - t.left);
            fill_ellipse(c, pt(kx, cy + 1.2), 8.2, col(0.0, 0.0, 0.0, 0.22));
            leo_gel(c, rf(kx - 8.0, cy - 8.0, kx + 8.0, cy + 8.0), 8.0, false);
            c.br.SetColor(&col(0.0, 0.0, 0.0, 0.42));
            c.rt.DrawEllipse(&ell(pt(kx, cy), 7.5, 7.5), &c.br, 1.0, None);
            return;
        }
        if r.gg {
            // macOS 27: trilho arredondado, botão em cápsula branca de 20 × 16 com sombra, os dois pontinhos embaixo das
            // pontas e, nas pontas, os ícones de "transparente" (contorno) e "opaco" (cheio)
            let (cy, rad) = ((t.top + t.bottom) / 2.0, (t.bottom - t.top) / 2.0);
            fill_rr(c, t, rad, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.09) });
            let kx = t.left + 10.0 + v * (t.right - t.left - 20.0);
            // "Animações líquidas": o botão do Slider do rust-glass (lente que estica), o preenchimento até ele
            let liq_x = liq::slider(chave, t, v, arrastando, 16.0, comum::liquido::Cor4::WHITE, dark);
            let kx = liq_x.map(|x| x.max(t.left + (t.bottom - t.top))).unwrap_or(kx);
            fill_rr(c, rf(t.left, t.top, kx, t.bottom), rad, c.accent);
            let dot = if dark { col(1.0, 1.0, 1.0, 0.3) } else { col(0.0, 0.0, 0.0, 0.25) };
            fill_ellipse(c, pt(t.left + 9.5, cy + 8.0), 1.1, dot);
            fill_ellipse(c, pt(t.right - 9.5, cy + 8.0), 1.1, dot);
            // arrastando: o botão cresce (20 × 16 → 25 × 20) e vira uma lente de vidro com o trilho ampliado por dentro
            let kg = if arrastando { 1.25 } else { 1.0 };
            let kg = if liq_x.is_some() { 0.0 } else { kg };
            let (kw2, kh2) = (10.0 * kg, 8.0 * kg);
            let kb = rf(kx - kw2, cy - kh2, kx + kw2, cy + kh2);
            for s in (1..=3).rev().filter(|_| liq_x.is_none()) {
                let s = s as f32;
                fill_rr(c, rf(kb.left - s * 0.5, kb.top + s * 0.4, kb.right + s * 0.5, kb.bottom + s * 0.8), kh2 + s * 0.5, col(0.0, 0.0, 0.0, (if dark { 0.1 } else { 0.045 }) * if arrastando { 1.6 } else { 1.0 }));
            }
            if liq_x.is_some() {
            } else if !arrastando {
                fill_rr(c, kb, kh2, col(1.0, 1.0, 1.0, 1.0));
            } else if push_round(c, kb, kh2) {
                fill_rr(c, kb, kh2, col(1.0, 1.0, 1.0, if dark { 0.1 } else { 0.28 })); // corpo do vidro, quase transparente
                let mut old = mat::ident();
                c.rt.GetTransform(&mut old);
                c.rt.SetTransform(&mat::mul(&mat::scale(1.18, 1.9, kx, cy), &old)); // refração: o trilho ampliado
                fill_rr(c, t, rad, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.09) });
                fill_rr(c, rf(t.left, t.top, kx, t.bottom), rad, c.accent);
                c.rt.SetTransform(&old);
                glass_rim(c, kb, kh2, 1.2);
                c.rt.PopLayer();
            }
            let box_bg = if dark { col(0.19, 0.19, 0.19, 1.0) } else { col(0.97, 0.97, 0.97, 1.0) };
            let two_boxes = |cx: f32, filled: bool| {
                let back = rf(cx - 7.5, cy - 6.0, cx + 3.0, cy + 2.0);
                let front = rf(cx - 4.5, cy - 3.0, cx + 7.5, cy + 6.0);
                if filled {
                    fill_rr(c, back, 2.5, c.text2);
                    stroke_rr(c, front, 4.0, box_bg, 1.4);
                    fill_rr(c, front, 4.0, c.text2);
                } else {
                    stroke_rr(c, back, 2.5, c.text2, 1.1);
                    fill_rr(c, front, 4.0, box_bg);
                    stroke_rr(c, front, 4.0, c.text2, 1.1);
                }
            };
            two_boxes(row.left + 199.0, false);
            two_boxes(row.right - 20.0, true);
            return;
        }
        let cy = (t.top + t.bottom) / 2.0;
        fill_rr(c, t, 2.0, if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.1) });
        let kx = t.left + v * (t.right - t.left);
        let knob = if dark { comum::liquido::Cor4 { r: 0.85, g: 0.85, b: 0.86, a: 1.0 } } else { comum::liquido::Cor4::WHITE };
        let liq_x = if a().tahoe { liq::slider(chave, t, v, arrastando, 18.0, knob, dark) } else { None };
        let kx = liq_x.map(|x| x.max(t.left + (t.bottom - t.top))).unwrap_or(kx);
        fill_rr(c, rf(t.left, t.top, kx, t.bottom), 2.0, cor_controle(c));
        let small = a().f.small.clone();
        if r.has_def {
            // marca do padrão: tracinho embaixo do trilho e "Padrão" centralizado nele, como no Mac
            let dx = (t.left + slider_default(r) * (t.right - t.left)).round() + 0.5;
            c.br.SetColor(&c.text3);
            c.rt.DrawLine(pt(dx, t.bottom + 5.0), pt(dx, t.bottom + 10.0), &c.br, 1.0, None);
            let _ = comum::cjk::alinhar(&small, DWRITE_TEXT_ALIGNMENT_CENTER);
            text(c, "Padrão", rf(dx - 40.0, t.bottom + 10.0, dx + 40.0, t.bottom + 24.0), &small, c.text2);
            let _ = comum::cjk::alinhar(&small, DWRITE_TEXT_ALIGNMENT_LEADING);
        }
        // botão: círculo branco com sombra, como no Mac (com as animações líquidas, a lente da fila)
        if liq_x.is_none() {
            fill_ellipse(c, pt(kx, cy + 0.6), 9.6, col(0.0, 0.0, 0.0, if dark { 0.45 } else { 0.18 }));
            fill_ellipse(c, pt(kx, cy), 9.0, if dark { col(0.85, 0.85, 0.86, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
        }
        let end = |s: &str, left: bool| {
            if s.is_empty() {
                return;
            }
            let glyph = s.encode_utf16().next().unwrap_or(0) >= 0xE000;
            let w_ = if glyph { 22.0 } else { text_width(s, &small) + 10.0 };
            let (top, bottom) = (cy - 19.0, cy + 19.0); // rótulos das pontas na altura do trilho
            let r_ = if left { rf(t.left - w_ - 2.0, top, t.left - 6.0, bottom) } else { rf(t.right + 8.0, top, t.right + w_ + 2.0, bottom) };
            if glyph {
                text(c, s, r_, &c.glyph_small, c.text2);
            } else {
                let _ = comum::cjk::alinhar(&small, if left { DWRITE_TEXT_ALIGNMENT_TRAILING } else { DWRITE_TEXT_ALIGNMENT_LEADING });
                text(c, s, r_, &small, c.text2);
                let _ = comum::cjk::alinhar(&small, DWRITE_TEXT_ALIGNMENT_LEADING);
            }
        };
        end(&r.min_glyph, true);
        end(&r.max_glyph, false);
    }
}
fn row_key(g: usize, r: usize) -> String {
    format!("{}#{g}#{r}", a().page.title)
}
fn draw_number_slider(c: &Ctx, r: &Row, row: RectF, gi: i32, ri: i32) {
    let left = row.left + 12.0;
    let right = row.right - 12.0;
    let cy = row.top + 46.0;
    let label_color = if r.enabled { c.text } else { c.text3 };
    text(c, &r.label, rf(left, row.top + 5.0, right, row.top + 29.0), &c.body, label_color);
    let preview = if a().drag.0 == gi && a().drag.1 == ri { a().slider_preview } else { None };
    let current = preview.or_else(|| r.get_f.as_ref().map(|get| get())).unwrap_or(r.min);
    let value = r.slider_readout.as_ref().map(|readout| readout(current)).unwrap_or_default();
    let value_left = right - 58.0;
    let track = rf(left + 8.0, cy - 2.0, value_left - 16.0, cy + 2.0);
    let fraction = ((current - r.min) / (r.max - r.min)).clamp(0.0, 1.0);
    let thumb = track.left + fraction * (track.right - track.left);
    unsafe {
        fill_rr(c, track, 2.0, c.control);
        if r.enabled {
            fill_rr(c, rf(track.left, track.top, thumb, track.bottom), 2.0, cor_controle(c));
        }
        fill_ellipse(c, pt(thumb, cy), 7.0, if r.enabled { cor_controle(c) } else { c.text3 });
    }
    if r.enabled {
        a().hits.push(hit(H::Slider, rf(track.left - 10.0, cy - 12.0, track.right + 10.0, cy + 12.0), gi, ri));
    }
    text_literal(c, &value, rf(value_left, cy - 12.0, right, cy + 12.0), &c.note, label_color);
}
fn draw_row(c: &Ctx, r: &Row, rr_: RectF, gi: usize, ri: usize) {
    if r.slider_readout.is_some() {
        draw_number_slider(c, r, rr_, gi as i32, ri as i32);
        return;
    }
    let mut x = rr_.left + 10.0;
    let (mut tx, mut tx2) = (c.text, c.text2);
    if !r.enabled {
        tx.a *= 0.45;
        tx2.a *= 0.45;
    }
    let (gi_, ri_) = (gi as i32, ri as i32);
    if r.kind == Kind::Custom {
        if let Some(d) = &r.draw {
            d(c, rr_);
        }
        a().hits.push(hit(H::Custom, rr_, gi_, ri_));
        return;
    }
    if r.icon != 0 {
        let cy = if r.detail.is_empty() { (rr_.top + rr_.bottom) / 2.0 } else { rr_.top + 21.0 };
        let sym = symbol_for(&r.label);
        let id = match r.label.as_str() {
            "VPN" => "vpn",
            "AirDrop e Continuidade" => "sym-airplay.audio",
            "Time Machine" => "sym-clock.arrow.trianglehead.counterclockwise.rotate.90",
            _ => "",
        };
        // Sequoia (medido numa captura 2x): ícone de 20 pt e o texto 10 pt depois dele
        let (isz, gap) = if !a().tahoe && !leo() && !leo_theme() { (20.0, 10.0) } else { (22.0, 10.0) };
        tile(c, rf(x, cy - isz / 2.0, x + isz, cy + isz / 2.0), r.icon, r.icon_color, &sym, id);
        x += isz + gap;
    }
    // área à direita (controle), para o rótulo não passar por cima
    let mut right = rr_.right - 10.0;
    let cy = (rr_.top + rr_.bottom) / 2.0;
    let body = a().f.body.clone();
    let dark = a().dark;
    unsafe {
        match r.kind {
            Kind::Toggle => {
                let on = r.get.as_ref().map(|g| g()).unwrap_or(false);
                let key = row_key(gi, ri);
                // progresso 0..1 da animação (0 = pino no lado oposto, 1 = pino no lado de `on`); a mola
                // analítica é avançada em step_anims e vive em termos da posição do pino (0..1)
                let t = if let Some((an, _)) = a().toggle_anim.get(&key) {
                    if on { an.valor } else { 1.0 - an.valor }.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                draw_toggle(c, rr_, on, t, r.enabled, &key);
                a().hits.push(hit(H::Toggle, rr_, gi_, ri_));
                right -= if a().tahoe { 50.0 } else { 40.0 };
            }
            Kind::Popup => {
                // with a detail description below, align the popup with the title line instead of centering over the text
                let (pcy, ptop, pbot) = if r.detail.is_empty() { (cy, rr_.top, rr_.bottom) } else { (rr_.top + 19.0, rr_.top + 8.0, rr_.top + 30.0) };
                let v = r.value.as_ref().map(|f| f()).unwrap_or_else(|| {
                    let i = r.get_idx.as_ref().map(|g| g()).unwrap_or(-1);
                    if i >= 0 && (i as usize) < r.options.len() {
                        r.options[i as usize].clone()
                    } else {
                        String::new()
                    }
                });
                let v = v.strip_prefix('!').unwrap_or(&v).to_string();
                if r.gg && !leo() {
                    // macOS 27 (Ajustes > Aparência, 2x): botão redondo de 19,5 a 13,5 da borda da caixa, o valor a 13
                    // dele e a bolinha de 16 a 8,5 do texto
                    let sx = rr_.right - 13.5 - 9.75;
                    fill_ellipse(c, pt(sx, pcy), 9.75, if dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.075) });
                    draw_up_down(c, sx, pcy, tx);
                    let w_ = text_width(&v, &body);
                    let tx0 = sx - 9.75 - 13.0 - w_;
                    text(c, &v, rf(tx0, ptop, sx - 9.75 - 13.0 + 2.0, pbot), &body, tx);
                    let dx = tx0 - 8.5 - 8.0;
                    if let Some(d) = &r.dot {
                        let cl = d(r.get_idx.as_ref().map(|g| g()).unwrap_or(0));
                        if cl.a < 0.0 {
                            if let Some(lb) = gradient(c, &[(0.0, col(0.62, 0.55, 0.85, 1.0)), (1.0, col(1.0, 0.6, 0.6, 1.0))], pt(dx - 8.0, pcy), pt(dx + 8.0, pcy)) {
                                c.rt.FillEllipse(&ell(pt(dx, pcy), 8.0, 8.0), &lb);
                            }
                        } else {
                            fill_ellipse(c, pt(dx, pcy), 8.0, cl);
                        }
                    }
                    a().hits.push(hit(H::Popup, rf(dx - 10.0, ptop, rr_.right - 8.0, pbot), gi_, ri_));
                    right = dx - 16.0;
                } else if leo() {
                    let w_ = text_width(&v, &body).min(260.0);
                    let b = rf(right - w_ - 40.0, pcy - 10.0, right + 6.0, pcy + 10.0);
                    leo_popup_box(c, b, pcy);
                    text(c, &v, rf(b.left + 9.0, b.top, b.right - 23.0, b.bottom), &body, col(0.0, 0.0, 0.0, 0.9));
                    a().hits.push(hit(H::Popup, b, gi_, ri_));
                    right = b.left - 4.0;
                } else {
                    if a().tahoe {
                        // Tahoe: ⌃⌄ num círculo cinza
                        fill_ellipse(c, pt(right - 4.0, pcy), 10.0, if dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.06) });
                        draw_up_down(c, right - 4.0, pcy, tx);
                    } else {
                        draw_up_down(c, right - 4.0, pcy, tx2);
                    }
                    let w_ = text_width(&v, &body);
                    let _ = comum::cjk::alinhar(&body, DWRITE_TEXT_ALIGNMENT_TRAILING);
                    let gap = if a().tahoe { 6.0 } else { 0.0 }; // o círculo é mais largo que as setinhas
                    text(c, &v, rf(right - 16.0 - gap - w_.min(260.0) - 2.0, ptop, right - 14.0 - gap, pbot), &body, tx);
                    let _ = comum::cjk::alinhar(&body, DWRITE_TEXT_ALIGNMENT_LEADING);
                    a().hits.push(hit(H::Popup, rf(right - 30.0 - w_, ptop, right + 6.0, pbot), gi_, ri_));
                    right -= 30.0 + w_;
                }
            }
            Kind::Slider => {
                let arr = a().drag.0 == gi_ && a().drag.1 == ri_;
                draw_slider(c, r, rr_, arr, &row_key(gi_ as usize, ri_ as usize));
                let t = slider_track(r, rr_);
                a().hits.push(hit(H::Slider, rf(t.left - 10.0, rr_.top, t.right + 10.0, rr_.bottom), gi_, ri_));
                right = t.left - 30.0;
            }
            Kind::Link => {
                draw_chevron_right(c, right - 3.0, cy, c.text3);
                let v = r.value.as_ref().map(|f| f()).unwrap_or_default();
                if !v.is_empty() {
                    let _ = comum::cjk::alinhar(&body, DWRITE_TEXT_ALIGNMENT_TRAILING);
                    text(c, &v, rf(rr_.left + 160.0, rr_.top, right - 16.0, rr_.bottom), &body, tx2);
                    let _ = comum::cjk::alinhar(&body, DWRITE_TEXT_ALIGNMENT_LEADING);
                    right -= text_width(&v, &body) + 10.0;
                }
                a().hits.push(hit(H::Link, rr_, gi_, ri_));
                right -= 20.0;
            }
            Kind::Button => {
                let b = button_rect(&r.button, right, cy);
                draw_button(c, b, &r.button, r.enabled, false);
                a().hits.push(hit(H::Button, b, gi_, ri_));
                right = b.left - 10.0;
            }
            Kind::Value => {
                let v = r.value.as_ref().map(|f| f()).unwrap_or_default();
                if !v.is_empty() {
                    let _ = comum::cjk::alinhar(&body, DWRITE_TEXT_ALIGNMENT_TRAILING);
                    let display = if r.literal_value { v } else { tr(&v) };
                    let w_ = text_width_literal(&display, &body).min((rr_.right - rr_.left) * 0.62);
                    text_literal(c, &display, rf(right - w_ - 1.0, rr_.top, right, rr_.bottom), &body, tx2);
                    let _ = comum::cjk::alinhar(&body, DWRITE_TEXT_ALIGNMENT_LEADING);
                    right -= w_ + 12.0;
                }
                if r.click.is_some() {
                    a().hits.push(hit(H::Row, rr_, gi_, ri_));
                }
            }
            Kind::Custom => {}
        }
        if r.detail.is_empty() {
            let bottom = if r.kind == Kind::Slider && r.has_def { rr_.top + a().m.row_h } else { rr_.bottom };
            text(c, &r.label, rf(x, rr_.top, right.max(x + 40.0), bottom), &body, tx);
        } else {
            text(c, &r.label, rf(x, rr_.top + 10.0, right.max(x + 40.0), rr_.top + 28.0), &body, tx);
            let small = a().f.small.clone();
            let (topo, reserva) = detail_box(r);
            let dr = rr_.right - 10.0 - reserva;
            let h = text_height(&r.detail, &small, dr - x);
            let _ = small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            text(c, &r.detail, rf(x, rr_.top + topo, dr, rr_.top + topo + h + 2.0), &small, tx2);
            let _ = small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
    }
}
/// o pop-up Aqua do Leopard: corpo perolado e a ponta azul com ⌃⌄
fn leo_popup_box(c: &Ctx, b: RectF, cy: f32) {
    unsafe {
        fill_rr(c, rf(b.left, b.top + 1.0, b.right, b.bottom + 1.0), 4.0, col(1.0, 1.0, 1.0, 0.6));
        leo_gel(c, b, 4.0, false);
        let cap = rf(b.right - 19.0, b.top, b.right, b.bottom);
        c.rt.PushAxisAlignedClip(&cap, D2D1_ANTIALIAS_MODE_ALIASED);
        leo_gel(c, b, 4.0, true);
        c.rt.PopAxisAlignedClip();
        stroke_rr(c, inflate(b, -0.5), 3.5, col(0.0, 0.0, 0.0, 0.4), 1.0);
        c.br.SetColor(&col(0.12, 0.27, 0.58, 0.7));
        c.rt.DrawLine(pt(cap.left + 0.5, b.top + 1.0), pt(cap.left + 0.5, b.bottom - 1.0), &c.br, 1.0, None);
        draw_up_down(c, (cap.left + cap.right) / 2.0, cy, col(1.0, 1.0, 1.0, 1.0));
    }
}

// ================= Barra lateral
/// semaforos_direita=1: a faixa dos três botões é a da direita, com a mesma largura espelhada
fn faixa_x(p: Ponto, x0: f32, x1: f32) -> bool {
    let (cw, _) = client_dip();
    if semaforo::direita() {
        p.x >= cw - x1 && p.x < cw - x0
    } else {
        p.x >= x0 && p.x < x1
    }
}
fn draw_lights(c: &Ctx) {
    if semaforo::system1() {
        // System 1: só a caixa de fechar quadrada
        let (cw, _) = client_dip();
        let p = pt(semaforo::luz_x(0, cw, 23.0, 23.0), 25.0);
        unsafe { semaforo::caixa_system1(&c.rt, p, a().win_active || a().hover_lights, a().hover_lights, &c.br) };
        a().hits.push(hit(H::Light, rf(p.x - 9.0, p.y - 9.0, p.x + 9.0, p.y + 9.0), 0, -1));
        return;
    }
    let on = semaforo::pick([col(1.0, 0.373, 0.341, 1.0), col(0.996, 0.737, 0.18, 1.0), col(0.157, 0.784, 0.251, 1.0)], semaforo::Kind::Fill);
    let lit = a().win_active || a().hover_lights;
    let dark = a().dark;
    let (cw, _) = client_dip();
    for k in 0..3 {
        // padrão do projeto: 14 pt, 23 entre centros; semaforos_direita=1 espelha para a direita
        let p = pt(semaforo::luz_x(k as i32, cw, 23.0, 23.0), 25.0);
        // "Apple Liquid Glass" (experimental): the button stretches when pulled
        let _puxa = comum::elastico::puxar(&c.rt, a().hwnd, k as i32, p, 7.0);
        unsafe {
            fill_ellipse(c, p, 7.0, if lit {
                on[k]
            } else {
                semaforo::apagado(dark)
            });
            semaforo::gloss(&c.rt, p, 7.0, &c.br);
            c.br.SetColor(&col(0.0, 0.0, 0.0, 0.14));
            c.rt.DrawEllipse(&ell(p, 6.75, 6.75), &c.br, 0.5, None);
        }
        a().hits.push(hit(H::Light, rf(p.x - 9.0, p.y - 9.0, p.x + 9.0, p.y + 9.0), k as i32, -1));
        if !a().hover_lights {
            continue;
        }
        unsafe { c.br.SetColor(&col(0.0, 0.0, 0.0, 0.55)) };
        let s = 2.6;
        match k {
            0 => strokes(c, &[(pt(p.x - s, p.y - s), pt(p.x + s, p.y + s)), (pt(p.x - s, p.y + s), pt(p.x + s, p.y - s))], 1.2),
            1 => line(c, p.x - 3.2, p.y, p.x + 3.2, p.y, 1.3),
            _ => strokes(c, &[(pt(p.x - 3.2, p.y), pt(p.x + 3.2, p.y)), (pt(p.x, p.y - 3.2), pt(p.x, p.y + 3.2))], 1.3),
        }
    }
}
fn caret_on() -> bool {
    (unsafe { GetTickCount() }.wrapping_sub(a().caret_at) / 530) % 2 == 0
}
fn draw_field(c: &Ctx, field: &mut TextField, tf: &IDWriteTextFormat, r: RectF, ink: Cor, sel: Cor, caret: bool) {
    unsafe {
        let (Ok(tb), Ok(sb)) = (c.rt.CreateSolidColorBrush(&ink, None), c.rt.CreateSolidColorBrush(&sel, None)) else { return };
        let (tb, sb): (ID2D1Brush, ID2D1Brush) = (tb.cast().unwrap(), sb.cast().unwrap());
        field.draw(&c.rt, dw(), tf, r, &tb, &sb, &tb, caret, false);
    }
}
/// o anel de foco da busca: 0 → 1 numa mola SNAP com as "Animações líquidas"; sem elas, liga e desliga na hora
fn foco_busca_mola(foco: bool) -> f32 {
    let alvo = foco as u32 as f32;
    if !comum::liquido::ligado() || comum::liquido::reduzir_movimento() {
        return alvo;
    }
    thread_local! {
        static MOLA: std::cell::RefCell<(comum::liquido::Spring, comum::liquido::Relogio)> = std::cell::RefCell::new(Default::default());
    }
    MOLA.with(|m| {
        let mut m = m.borrow_mut();
        let dt = m.1.dt();
        if m.0.step_within(alvo, comum::liquido::Tuning::SNAP, dt, 0.002) {
            invalidate();
        } else {
            m.1.parar();
        }
        m.0.value
    })
}
fn draw_search(c: &Ctx, pal: &Pal) {
    let m = a().m;
    let sr = if golden() {
        rf(10.0, m.search_y - 1.0, m.side_w - 10.0, m.search_y + SEARCH_H)
    } else if a().tahoe {
        rf(15.0, m.search_y - 2.0, m.side_w - 9.0, m.search_y + SEARCH_H + 2.0)
    } else if !leo() {
        // Sequoia (medido numa captura 2x): 196,5 × 27,5 pt, a 9 pt da borda e 53 do alto
        rf(9.0, m.search_y + 1.0, m.side_w - 9.5, m.search_y + 28.5)
    } else {
        rf(10.0, m.search_y, m.side_w - 10.0, m.search_y + SEARCH_H)
    };
    let sr_r = if a().tahoe { (sr.bottom - sr.top) / 2.0 } else { 6.0 }; // Tahoe: busca em cápsula
    let dark = a().dark;
    unsafe {
        if a().tahoe {
            // Tahoe: a busca flutua sobre a lista: cápsula translúcida com sombra fraca e contorno de luz
            for k in (1..=3).rev() {
                let k = k as f32;
                fill_rr(c, rf(sr.left - k * 0.5, sr.top + k * 0.5, sr.right + k * 0.5, sr.bottom + k), sr_r + k * 0.5, col(0.0, 0.0, 0.0, if dark { 0.05 } else { 0.025 }));
            }
            fill_rr(c, sr, sr_r, if dark { col(0.3, 0.3, 0.32, 0.55) } else { col(0.9, 0.9, 0.92, 0.62) });
            stroke_rr(c, inflate(sr, -0.5), sr_r - 0.5, if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(1.0, 1.0, 1.0, 0.75) }, 1.0);
        } else {
            fill_rr(c, sr, sr_r, if dark { col(1.0, 1.0, 1.0, 0.07) } else { col(0.0, 0.0, 0.0, 0.055) });
        }
        // "Animações líquidas": o anel de foco acende/apaga e encolhe até o campo numa mola SNAP do rust-glass
        let foco = foco_busca_mola(a().search_focus);
        if foco > 0.01 {
            let g = 1.5 + 4.0 * (1.0 - foco);
            stroke_rr(c, inflate(sr, g), sr_r + g, col(c.accent.r, c.accent.g, c.accent.b, 0.55 * foco.min(1.0)), 3.0);
        }
        c.br.SetColor(&pal.text2);
        let seq = !a().tahoe && !leo() && !leo_theme();
        // Sequoia (medido numa captura 2x): a lupa tem 12 pt e começa 7 pt dentro do campo
        let lupa = if seq { rf(sr.left + 7.0, sr.top + 7.5, sr.left + 19.5, sr.bottom - 7.5) } else { rf(sr.left + 8.0, sr.top + 8.0, sr.left + 20.0, sr.bottom - 8.0) };
        if !simbolo::draw(&c.rt, "magnifyingglass", lupa, &brush(c)) {
            text(c, &g1(0xE721), rf(sr.left + 4.0, sr.top, sr.left + 24.0, sr.bottom), &c.glyph_small, pal.text2);
        }
    }
    let tr_ = rf(sr.left + if !a().tahoe && !leo() && !leo_theme() { 27.0 } else { 26.0 }, sr.top, sr.right - 8.0, sr.bottom);
    if a().search.is_empty() && !a().search_focus {
        text(c, "Buscar", tr_, &a().f.body.clone(), pal.text3);
    } else {
        let caret = a().search_focus && caret_on();
        let mut f = std::mem::take(&mut a().search);
        draw_field(c, &mut f, &a().f.body.clone(), tr_, pal.text, col(c.accent.r, c.accent.g, c.accent.b, 0.35), caret);
        a().search = f;
    }
    a().hits.push(hit(H::Search, sr, -1, -1));
}
fn sidebar_clip(m: M, hh: f32) -> RectF {
    let top = m.search_y + SEARCH_H + 6.0;
    let bottom = hh - if a().tahoe && !golden() { 9.0 } else { 0.0 };
    rf(0.0, top, m.side_w, bottom.max(top))
}

struct AlturasResultado {
    titulo: f32,
    caminho: f32,
    trecho: f32,
}

impl AlturasResultado {
    fn total(&self) -> f32 {
        self.titulo + self.caminho + self.trecho
    }
}

fn medir_resultado(resultado: &ResultadoPagina, fontes: (&IDWriteTextFormat, &IDWriteTextFormat), largura: f32) -> AlturasResultado {
    AlturasResultado {
        titulo: text_height_literal(resultado.texto.titulo.texto(), fontes.0, largura).ceil() + 3.0,
        caminho: text_height_literal(&resultado.caminho, fontes.1, largura).ceil() + 3.0,
        trecho: if resultado.texto.trecho.is_some() { 18.0 } else { 0.0 },
    }
}

fn desenhar_resultado(c: &Ctx, resultado: &ResultadoPagina, area: RectF, alturas: &AlturasResultado, fontes: (&IDWriteTextFormat, &IDWriteTextFormat), cores: (Cor, Cor)) {
    let (x0, x1) = (area.left, area.right);
    let fim_titulo = area.top + alturas.titulo;
    busca::desenhar(c, &resultado.texto.titulo, rf(x0, area.top, x1, fim_titulo), fontes.0, cores.0);
    let fim_caminho = fim_titulo + alturas.caminho;
    let pais = Cor { a: (cores.1.a + 0.08).min(1.0), ..cores.1 };
    let destino = Cor { a: cores.0.a * 0.9, ..cores.0 };
    busca::desenhar_caminho(c, &resultado.caminho, rf(x0, fim_titulo, x1, fim_caminho), fontes.1, pais, destino);
    if let Some(trecho) = &resultado.texto.trecho {
        busca::desenhar(c, trecho, rf(x0, fim_caminho, x1, fim_caminho + alturas.trecho), fontes.1, cores.1);
    }
}

fn draw_sidebar(c0: &Ctx, pal: &Pal, hh: f32) {
    let m = a().m;
    let panel = if golden() { rf(0.0, 0.0, m.side_w - 0.5, hh) } else { panel_rect(hh) };
    let tahoe = a().tahoe;
    let dark = a().dark;
    // Tahoe (com a Composição): a lista rola por baixo dos botões da janela e da busca (borda de rolagem desfocada)
    let main_dc = CUR_DC.get().clone();
    let (cw_, _) = client_dip();
    let sdc = match (&main_dc, tahoe) {
        (Some(d), true) => unsafe { comum::tahoe::scene_begin(d, 1, cw_, hh, a().scale * 96.0) },
        _ => None,
    };
    let cs = sdc.as_ref().map(|d| make_ctx(&d.cast().unwrap(), &c0.br, pal));
    let c = cs.as_ref().unwrap_or(c0);
    let clipped = tahoe && !golden() && unsafe { push_round(c0, panel, panel_r()) };
    unsafe {
        c.rt.PushAxisAlignedClip(&rf(0.0, if sdc.is_some() { panel.top } else { m.search_y + SEARCH_H + 6.0 }, m.side_w, hh - if tahoe && !golden() { 9.0 } else { 0.0 }), D2D1_ANTIALIAS_MODE_ALIASED);
    }
    let side_scroll = side_rolo_desenho();
    let mut y = m.account_y - side_scroll;
    let items = sidebar_items();
    let searching = searching();
    let detalhada = searching && a().busca_controles;
    let vis = Rc::clone(&a().side_visible);
    a().side_desenhada = Rc::clone(&vis);
    // conta (no topo, como "Iniciar sessão com sua Conta Apple")
    if !searching {
        let inf = sistema::about();
        // como no Sequoia (medido numa captura dele): a foto da conta tem 38 pt (os ícones da lista, 20), começa na
        // borda esquerda deles e o nome vem 8 pt à direita dela
        let row_l = if tahoe && !golden() { 13.0 } else { 10.0 };
        let icon_l = row_l + side_inset();
        let ra = 19.0;
        let ar = rf(10.0, y, m.side_w - side_right(), y + account_h());
        let mc = pt(icon_l + ra, y + account_h() / 2.0);
        let text_x = mc.x + ra + 8.0;
        // como no Mac: com a página da conta aberta, a linha fica com a cor de destaque
        let cur_id = if a().hist_at >= 0 { items.get(a().hist[a().hist_at as usize].side as usize).map(|it| it.id.clone()) } else { None };
        let sel = cur_id.as_deref() == Some("conta") && !leo();
        if sel {
            let sel_r = if golden() { 8.0 } else if tahoe { 9.0 } else { 6.0 };
            unsafe { fill_rr(c, ar, sel_r, pal.side_sel) };
        }
        let (t1, mut t2) = if sel { (pal.side_sel_text, pal.side_sel_text) } else { (pal.text, pal.text2) };
        if sel {
            t2.a *= 0.8;
        }
        unsafe {
            match account_picture() {
                Some(pic) if push_ellipse(c, mc, ra) => {
                    c.rt.DrawBitmap(&pic, Some(&rf(mc.x - ra, mc.y - ra, mc.x + ra, mc.y + ra)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                    c.rt.PopLayer();
                }
                _ if modo_foto() => paginas::avatar_exemplo(c, mc, ra),
                _ => {
                    fill_ellipse(c, mc, ra, if dark { col(0.55, 0.55, 0.58, 1.0) } else { col(0.62, 0.62, 0.65, 1.0) });
                    text(c, &g1(0xE77B), rf(mc.x - ra, mc.y - ra, mc.x + ra, mc.y + ra), &c.glyph, col(1.0, 1.0, 1.0, 1.0));
                }
            }
        }
        let dy = (account_h() - ACCOUNT_H) / 2.0;
        text(c, &inf.full_name, rf(text_x, y + 8.0 + dy, m.side_w - 12.0, y + 26.0 + dy), &a().f.bold.clone(), t1);
        // como no Mac (pedido de 05/12/2026): "Conta Apple" embaixo do nome, sem falar em Windows
        text(c, "Conta Apple", rf(text_x, y + 25.0 + dy, m.side_w - 12.0, y + 41.0 + dy), &a().f.body.clone(), t2);
        a().hits.push(hit(H::Account, ar, -1, -1));
        y += account_h() + account_gap();
    } else {
        y = m.search_y + SEARCH_H + 14.0 - side_scroll;
        if detalhada && vis.is_empty() {
            text(c, &estado_busca_vazia(), rf(18.0, y, m.side_w - 10.0, y + m.side_row), &c.body, pal.text2);
        }
    }
    let mut last_group = -100;
    let side_f = a().f.side.clone();
    let busca_f = a().f.busca_titulo.clone();
    for (pos, (i, resultado)) in vis.iter().enumerate() {
        let i = *i;
        let it = &items[i];
        if !searching && last_group != -100 && it.group != last_group {
            y += side_gap();
        }
        last_group = it.group;
        let (left, right) = if tahoe && !golden() { (13.0, m.side_w - 8.0) } else { (10.0, m.side_w - side_right()) };
        let icon_size: f32 = if detalhada { 18.0 } else { 20.0 };
        let inset = side_inset();
        let text_left = left + icon_size + inset + if detalhada { 7.0 } else if !tahoe && !leo() { 4.5 } else { 8.0 };
        let text_right = right - inset;
        let fontes = (&busca_f, &c.note);
        let resultado = resultado.as_ref().map(|r| (r, medir_resultado(r, fontes, text_right - text_left)));
        let altura = resultado.as_ref().map_or(m.side_row, |(_, medidas)| medidas.total() + 14.0);
        let r = rf(left, y, right, y + altura);
        if r.bottom <= 0.0 || r.top >= hh {
            y += altura + if detalhada { 2.0 } else { 0.0 };
            continue;
        }
        let sel = resultado_selecionado(i, resultado.as_ref().map(|(r, _)| *r));
        let sel_r = if golden() {
            8.0
        } else if tahoe {
            9.0
        } else {
            6.0
        };
        unsafe {
            if sel && detalhada {
                fill_rr(c, r, sel_r, col(pal.text.r, pal.text.g, pal.text.b, 0.075));
                stroke_rr(c, inflate(r, -0.5), sel_r - 0.5, col(pal.text.r, pal.text.g, pal.text.b, 0.12), 1.0);
            } else if sel && leo() {
                let full = rf(0.0, r.top, m.side_w, r.bottom);
                let act = a().win_active;
                leo_fill(c, full, 0.0, &[(0.0, if act { col(0.43, 0.6, 0.85, 1.0) } else { col(0.68, 0.68, 0.7, 1.0) }), (1.0, if act { col(0.24, 0.44, 0.76, 1.0) } else { col(0.53, 0.53, 0.55, 1.0) })]);
                c.br.SetColor(&if act { col(0.33, 0.52, 0.8, 1.0) } else { col(0.6, 0.6, 0.62, 1.0) });
                c.rt.FillRectangle(&rf(0.0, full.top, m.side_w, full.top + 1.0), &c.br);
            } else if sel {
                fill_rr(c, r, sel_r, pal.side_sel);
            }
        }
        let sym = symbol_for(&it.name);
        a().tile_bare = true;
        // centrado na linha (28 no Sequoia, 32 no Tahoe: o ícone ficava 2 px acima do nome, issue #259)
        let altura_icone = resultado.as_ref().map_or(m.side_row, |(_, medidas)| medidas.titulo + 14.0);
        let ty = r.top + (altura_icone - icon_size) / 2.0;
        let icon_left = r.left + inset;
        let icon = rf(icon_left, ty, icon_left + icon_size, ty + icon_size);
        if detalhada {
            tile_clear(c, icon, it.glyph, &sym);
        } else {
            tile(c, icon, it.glyph, it.color, &sym, &it.id);
        }
        a().tile_bare = false;
        let cor = if sel && !detalhada { pal.side_sel_text } else { pal.text };
        if let Some((resultado, medidas)) = resultado {
            desenhar_resultado(c, resultado, rf(text_left, r.top + 7.0, text_right, r.bottom), &medidas, fontes, (cor, pal.text2));
        } else {
            text(c, &it.name, rf(text_left, r.top, text_right, r.bottom), &side_f, cor);
        }
        a().hits.push(hit(H::Side, r, i as i32, pos as i32));
        y += altura + if detalhada { 2.0 } else { 0.0 };
    }
    a().side_h = y + side_scroll + 12.0 - m.account_y;
    unsafe {
        c.rt.PopAxisAlignedClip();
        if let (Some(_), Some(d)) = (&sdc, &main_dc) {
            comum::tahoe::scene_end(1);
            comum::tahoe::scene_draw(d, 1, panel, m.search_y + SEARCH_H + 12.0 - panel.top, col(0.0, 0.0, 0.0, 0.0));
        }
    }
    if clipped {
        unsafe { c0.rt.PopLayer(); }
    }
    draw_lights(c0);
    draw_search(c0, pal);
}

// ================= Folha (sheet)
fn sheet_rect() -> RectF {
    let (sw, _) = client_dip();
    let (w_, h) = (300.0, if a().sheet.message.is_empty() { 150.0 } else { 180.0 });
    let side = a().m.side_w;
    let cx = side + (sw - side) / 2.0;
    rf(cx - w_ / 2.0, a().m.tool_h, cx + w_ / 2.0, a().m.tool_h + h)
}
fn draw_sheet(c: &Ctx, pal: &Pal) {
    let (sw, sh) = client_dip();
    let dark = a().dark;
    unsafe {
        c.br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
        c.rt.FillRectangle(&rf(0.0, 0.0, sw, sh), &c.br);
        let r = sheet_rect();
        for k in (1..=6).rev() {
            let k = k as f32;
            fill_rr(c, rf(r.left - k, r.top - k + 4.0, r.right + k, r.bottom + k + 4.0), 12.0 + k, col(0.0, 0.0, 0.0, 0.035));
        }
        fill_rr(c, r, 12.0, if dark { col(0.17, 0.17, 0.18, 1.0) } else { col(0.96, 0.96, 0.96, 1.0) });
        stroke_rr(c, r, 12.0, pal.group_line, 1.0);
        let mut y = r.top + 18.0;
        text(c, &a().sheet.title.clone(), rf(r.left + 20.0, y, r.right - 20.0, y + 18.0), &a().f.bold.clone(), pal.text);
        y += 22.0;
        if !a().sheet.message.is_empty() {
            let small = a().f.small.clone();
            let _ = small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            text(c, &a().sheet.message.clone(), rf(r.left + 20.0, y, r.right - 20.0, y + 30.0), &small, pal.text2);
            let _ = small.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            y += 30.0;
        }
        let fr = rf(r.left + 20.0, y + 4.0, r.right - 20.0, y + 28.0);
        fill_rr(c, fr, 5.0, if dark { col(1.0, 1.0, 1.0, 0.08) } else { col(1.0, 1.0, 1.0, 1.0) });
        stroke_rr(c, inflate(fr, 1.0), 6.0, col(c.accent.r, c.accent.g, c.accent.b, 0.6), 2.5);
        let mut shown = a().sheet.field.clone();
        if a().sheet.password {
            shown.text = vec!['•' as u16; a().sheet.field.text.len()];
        }
        draw_field(c, &mut shown, &a().f.body.clone(), rf(fr.left + 6.0, fr.top, fr.right - 6.0, fr.bottom), pal.text, col(c.accent.r, c.accent.g, c.accent.b, 0.35), caret_on());
        a().sheet.field.last_rect = shown.last_rect;
        a().sheet.field.last_offset = shown.last_offset;
        a().hits.push(hit(H::SheetField, fr, -1, -1));
        let by = r.bottom - 20.0;
        let ok_l = a().sheet.ok_label.clone();
        let ok = button_rect(&ok_l, r.right - 20.0, by - 11.0);
        let cancel = button_rect("Cancelar", ok.left - 10.0, by - 11.0);
        draw_button(c, cancel, "Cancelar", true, false);
        draw_button(c, ok, &ok_l, true, true);
        a().hits.push(hit(H::SheetCancel, cancel, -1, -1));
        a().hits.push(hit(H::SheetOk, ok, -1, -1));
    }
}

// ================= Mac OS X Leopard: as Preferências do Sistema do 10.5
// Desenho próprio do tema: janela cinza 232 sem barra lateral; barra "unified" de metal com o título em cima e, embaixo,
// ◀ ▶ segmentados, "Mostrar Todos" e a busca em pílula. "Mostrar Todos" é a grade de painéis em faixas por categoria com
// os ícones do 10.5 (icones\leopard\pref <id>.png); cada painel é um formulário com rótulos alinhados à direita.
const LEO_CATS: [(&str, &[&str]); 4] = [
    ("Pessoal", &["aparencia", "fundo", "protetor", "dock", "central", "ilha", "geral", "spotlight"]),
    ("Hardware", &["telas", "som", "energia", "teclado", "mouse", "trackpad", "impressoras", "bluetooth"]),
    ("Internet e Rede", &["rede", "wifi", "contas", "nuvem", "jogos"]),
    ("Sistema", &["usuarios", "privacidade", "senha", "bloqueio", "acessibilidade", "inteligencia", "notificacoes", "foco", "tempo", "experimental"]),
];
fn leo_icon_path(id: &str) -> String {
    let dir = install_dir().join("icones\\leopard");
    let f = dir.join(format!("pref {id}.png"));
    if f.exists() {
        f.to_string_lossy().to_string()
    } else {
        dir.join("pref geral.png").to_string_lossy().to_string()
    }
}
/// texto com relevo branco 1 px abaixo (os textos sobre o metal e o cinza do 10.5)
fn leo_text(c: &Ctx, s: &str, r: RectF, f: &IDWriteTextFormat, cl: Cor, emboss: bool) {
    let cl = if s1_theme() { col(0.0, 0.0, 0.0, 1.0) } else { cl };
    if emboss && !s1_theme() {
        text(c, s, rf(r.left, r.top + 1.0, r.right, r.bottom + 1.0), f, col(1.0, 1.0, 1.0, 0.55));
    }
    text(c, s, r, f, cl);
}
/// pílula Aqua (botão comum perolado; padrão/apertado em gel azul)
fn leo_pill(c: &Ctx, b: RectF, label: &str, enabled: bool, blue: bool) {
    let rad = (b.bottom - b.top) / 2.0;
    unsafe {
        fill_rr(c, rf(b.left, b.top + 1.0, b.right, b.bottom + 1.0), rad, col(1.0, 1.0, 1.0, 0.6));
        leo_gel(c, b, rad, blue);
        stroke_rr(c, inflate(b, -0.5), rad - 0.5, if blue { col(0.12, 0.27, 0.58, 0.9) } else { col(0.0, 0.0, 0.0, 0.42) }, 1.0);
        let t = a().f.lf_t.clone();
        let _ = t.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        text(c, label, b, &t, col(0.0, 0.0, 0.0, if enabled { 0.9 } else { 0.35 }));
    }
}
fn leo_detail_h(r: &Row, w_: f32) -> f32 {
    if r.detail.is_empty() {
        0.0
    } else {
        text_height(&r.detail, &a().f.lf_s, w_) + 6.0
    }
}
fn leo_row_h(r: &Row, col_w: f32) -> f32 {
    if r.slider_readout.is_some() {
        return r.height;
    }
    if r.kind == Kind::Custom {
        return if r.height > 0.0 { r.height } else { 40.0 };
    }
    let base = if r.kind == Kind::Toggle { 24.0 } else { 30.0 };
    base + leo_detail_h(r, col_w - if r.kind == Kind::Toggle { 20.0 } else { 0.0 })
}
fn leo_row(c: &Ctx, r: &Row, rr_: RectF, x0: f32, col_x: f32, gi: usize, ri: usize) {
    if r.slider_readout.is_some() {
        draw_number_slider(c, r, rr_, gi as i32, ri as i32);
        return;
    }
    let ink = col(0.0, 0.0, 0.0, if r.enabled { 0.88 } else { 0.35 });
    let gray = col(0.0, 0.0, 0.0, if r.enabled { 0.55 } else { 0.3 });
    let (gi_, ri_) = (gi as i32, ri as i32);
    if r.kind == Kind::Custom {
        if let Some(d) = &r.draw {
            d(c, rr_);
        }
        a().hits.push(hit(H::Custom, rr_, gi_, ri_));
        return;
    }
    let f = &a().f;
    let (lf, lf_r, lf_s, lf_sc, lf_t) = (f.lf.clone(), f.lf_r.clone(), f.lf_s.clone(), f.lf_sc.clone(), f.lf_t.clone());
    let cy = rr_.top + 13.0;
    let right_label = || {
        if !r.label.is_empty() {
            leo_text(c, &format!("{}:", tr(&r.label)), rf(x0, cy - 10.0, col_x - 6.0, cy + 10.0), &lf_r, ink, false);
        }
    };
    let detail = |dx: f32| {
        if !r.detail.is_empty() {
            let h = leo_detail_h(r, rr_.right - dx);
            text(c, &r.detail, rf(dx, rr_.top + 25.0, rr_.right, rr_.top + 25.0 + h), &lf_s, gray);
        }
    };
    unsafe {
        match r.kind {
            Kind::Toggle => {
                let on = r.get.as_ref().map(|g| g()).unwrap_or(false);
                let b = rf(col_x, cy - 7.0, col_x + 14.0, cy + 7.0);
                fill_rr(c, rf(b.left, b.top + 1.0, b.right, b.bottom + 1.0), 3.0, col(1.0, 1.0, 1.0, 0.6));
                leo_gel(c, b, 3.0, on);
                stroke_rr(c, inflate(b, -0.5), 2.5, if on { col(0.12, 0.27, 0.58, if r.enabled { 0.9 } else { 0.4 }) } else { col(0.0, 0.0, 0.0, if r.enabled { 0.45 } else { 0.2 }) }, 1.0);
                if on {
                    c.br.SetColor(&col(0.05, 0.08, 0.15, if r.enabled { 0.95 } else { 0.4 }));
                    polyline(c, &[pt(col_x + 3.2, cy + 0.2), pt(col_x + 6.0, cy + 3.5), pt(col_x + 11.5, cy - 4.2)], 2.0);
                }
                leo_text(c, &tr(&r.label), rf(col_x + 20.0, cy - 10.0, rr_.right, cy + 10.0), &lf, ink, false);
                detail(col_x + 20.0);
                a().hits.push(hit(H::Toggle, rf(col_x - 4.0, rr_.top, rr_.right.min(col_x + 30.0 + text_width(&r.label, &lf)), rr_.top + 26.0), gi_, ri_));
            }
            Kind::Popup => {
                right_label();
                let v = r.value.as_ref().map(|f| f()).unwrap_or_else(|| {
                    let i = r.get_idx.as_ref().map(|g| g()).unwrap_or(-1);
                    if i >= 0 && (i as usize) < r.options.len() {
                        r.options[i as usize].clone()
                    } else {
                        String::new()
                    }
                });
                let v = tr(v.strip_prefix('!').unwrap_or(&v));
                let w_ = (text_width(&v, &lf).min(300.0) + 46.0).max(120.0);
                let b = rf(col_x, cy - 10.0, col_x + w_, cy + 10.0);
                leo_popup_box(c, b, cy);
                text(c, &v, rf(b.left + 9.0, b.top, b.right - 23.0, b.bottom), &lf, ink);
                detail(col_x);
                a().hits.push(hit(H::Popup, b, gi_, ri_));
            }
            Kind::Button => {
                right_label();
                let w_ = (text_width(&r.button, &lf_t) + 30.0).max(80.0);
                let b = rf(col_x, cy - 10.0, col_x + w_, cy + 10.0);
                leo_pill(c, b, &tr(&r.button), r.enabled, false);
                detail(col_x);
                a().hits.push(hit(H::Button, b, gi_, ri_));
            }
            Kind::Link => {
                // abre um painel/folha: botão "Nome…"
                let mut t = tr(&r.label);
                if !t.ends_with('…') && !t.ends_with("...") {
                    t.push('…');
                }
                let w_ = (text_width(&t, &lf_t) + 30.0).max(80.0);
                let b = rf(col_x, cy - 10.0, col_x + w_, cy + 10.0);
                leo_pill(c, b, &t, r.enabled, false);
                let v = r.value.as_ref().map(|f| f()).unwrap_or_default();
                if !v.is_empty() {
                    text(c, &v, rf(b.right + 10.0, cy - 10.0, rr_.right, cy + 10.0), &lf, gray);
                }
                a().hits.push(hit(H::Link, b, gi_, ri_));
            }
            Kind::Value => {
                right_label();
                let v = r.value.as_ref().map(|f| f()).unwrap_or_default();
                let draw = if r.literal_value { text_literal } else { text };
                draw(c, &v, rf(col_x, cy - 10.0, rr_.right, cy + 10.0), &lf, ink);
                detail(col_x);
                if r.click.is_some() {
                    a().hits.push(hit(H::Row, rr_, gi_, ri_));
                }
            }
            Kind::Slider => {
                right_label();
                let v = slider_value(r);
                let tr_ = rf(col_x + 8.0, cy - 2.5, (rr_.right - 20.0).min(col_x + 268.0), cy + 2.5);
                leo_fill(c, tr_, 2.5, &[(0.0, col(0.55, 0.55, 0.55, 1.0)), (1.0, col(0.82, 0.82, 0.82, 1.0))]);
                stroke_rr(c, tr_, 2.5, col(0.0, 0.0, 0.0, 0.3), 0.8);
                let kx = tr_.left + v * (tr_.right - tr_.left);
                fill_ellipse(c, pt(kx, cy + 1.2), 8.2, col(0.0, 0.0, 0.0, 0.22));
                leo_gel(c, rf(kx - 8.0, cy - 8.0, kx + 8.0, cy + 8.0), 8.0, false);
                c.br.SetColor(&col(0.0, 0.0, 0.0, 0.42));
                c.rt.DrawEllipse(&ell(pt(kx, cy), 7.5, 7.5), &c.br, 1.0, None);
                if r.min_glyph.encode_utf16().next().map(|x| x < 0xE000).unwrap_or(false) {
                    text(c, &r.min_glyph, rf(col_x - 60.0, cy + 6.0, col_x + 60.0, cy + 20.0), &lf_sc, gray);
                }
                detail(col_x);
                a().hits.push(hit(H::Slider, rf(tr_.left - 10.0, cy - 10.0, tr_.right + 10.0, cy + 10.0), gi_, ri_)); // slider_to tira 10 de cada lado
            }
            Kind::Custom => {}
        }
    }
}
/// System 1: o ícone do painel desenhado em 1 bit — a caixa branca de borda preta com a sombra seca de 1 pixel e o
/// símbolo do painel em preto no meio (desenho próprio, nada das imagens do Leopard)
fn icone_s1(c: &Ctx, r: RectF, nome: &str) {
    unsafe {
        let (x0, y0, x1, y1) = (r.left.round(), r.top.round(), r.right.round(), r.bottom.round());
        c.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
        c.br.SetColor(&col(0.0, 0.0, 0.0, 1.0));
        c.rt.FillRectangle(&rf(x0 + 2.0, y0 + 2.0, x1 + 2.0, y1 + 2.0), &c.br);
        c.br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        c.rt.FillRectangle(&rf(x0, y0, x1, y1), &c.br);
        c.br.SetColor(&col(0.0, 0.0, 0.0, 1.0));
        c.rt.DrawRectangle(&rf(x0 + 1.0, y0 + 1.0, x1 - 1.0, y1 - 1.0), &c.br, 2.0, None);
        let sym = paginas::symbol_for(nome);
        let m = 8.0;
        if sym.is_empty() || !simbolo::draw(&c.rt, &sym, rf(x0 + m, y0 + m, x1 - m, y1 - m), &c.br.cast::<ID2D1Brush>().unwrap()) {
            c.rt.FillRectangle(&rf(x0 + 12.0, y0 + 12.0, x1 - 12.0, y1 - 12.0), &c.br);
        }
        c.rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
}
fn leo_show_all(c: &Ctx, sw: f32, top: f32) {
    let items = sidebar_items();
    let q = searching();
    let mut y = top - rolo_desenho();
    let lf_b = a().f.lf_b.clone();
    let lf_sc = a().f.lf_sc.clone();
    let busca_f = a().f.lf_busca_titulo.clone();
    let fontes = (&busca_f, &lf_sc);
    let vis = Rc::clone(&a().side_visible);
    a().side_desenhada = Rc::clone(&vis);
    let detalhada = q && a().busca_controles;
    if detalhada && vis.is_empty() {
        text(c, &estado_busca_vazia(), rf(12.0, top + 12.0, sw - 12.0, top + 36.0), &lf_sc, c.text2);
    }
    let bands: Vec<(&str, Vec<usize>)> = if detalhada {
        vec![("", (0..vis.len()).collect())]
    } else {
        LEO_CATS.iter().map(|(name, ids)| {
            let ids = ids.iter().filter_map(|id| {
                let i = usize::try_from(sidebar_index_for(id)).ok()?;
                vis.iter().position(|(painel, _)| *painel == i)
            }).collect();
            (*name, ids)
        }).collect()
    };
    for (band, (name, ids)) in bands.into_iter().filter(|(_, ids)| !ids.is_empty()).enumerate() {
        let pitch = if detalhada { 152.0 } else { 84.0 };
        let row_h = if detalhada {
            let texto_h = ids.iter().filter_map(|&pos| vis[pos].1.as_ref())
                .map(|r| medir_resultado(r, fontes, pitch - 4.0).total()).fold(0.0f32, f32::max);
            48.0 + texto_h
        } else {
            82.0
        };
        let band_top = if detalhada { 14.0 } else { 24.0 };
        let per_row = (((sw - 24.0) / pitch) as usize).max(1);
        let rows = ids.len().div_ceil(per_row);
        let h = band_top + rows as f32 * row_h + 6.0;
        unsafe {
            // faixas alternadas (cinza claro / cinza do 10.5) com a linha fina entre elas
            let s1 = s1_theme();
            c.br.SetColor(&if s1 { col(1.0, 1.0, 1.0, 1.0) } else if band % 2 == 0 { col(0.93, 0.93, 0.93, 1.0) } else { col(0.87, 0.87, 0.87, 1.0) });
            c.rt.FillRectangle(&rf(0.0, y, sw, y + h), &c.br);
            c.br.SetColor(&col(0.0, 0.0, 0.0, if s1 { 1.0 } else { 0.12 }));
            c.rt.FillRectangle(&rf(0.0, y + h - 1.0, sw, y + h), &c.br);
        }
        if !name.is_empty() {
            leo_text(c, &tr(name), rf(12.0, y + 4.0, sw, y + 22.0), &lf_b, col(0.0, 0.0, 0.0, 0.75), true);
        }
        for (k, &pos) in ids.iter().enumerate() {
            let (i, resultado) = &vis[pos];
            let i = *i;
            let resultado = resultado.as_ref();
            let x = 14.0 + (k % per_row) as f32 * pitch;
            let iy = y + band_top + (k / per_row) as f32 * row_h;
            if s1_theme() {
                icone_s1(c, rf(x + pitch / 2.0 - 18.0, iy + 2.0, x + pitch / 2.0 + 18.0, iy + 38.0), &items[i].name);
            } else if let Some(b) = bitmap_from_file(&leo_icon_path(&items[i].id), 64) {
                unsafe {
                    c.rt.DrawBitmap(&b, Some(&rf(x + pitch / 2.0 - 20.0, iy, x + pitch / 2.0 + 20.0, iy + 40.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                }
            }
            let label = rf(x + 2.0, iy + 42.0, x + pitch - 2.0, iy + row_h);
            if let Some(resultado) = resultado {
                let alturas = medir_resultado(resultado, fontes, pitch - 4.0);
                desenhar_resultado(c, resultado, label, &alturas, fontes, (c.text, c.text2));
            } else {
                text(c, &tr(&items[i].name), label, &lf_sc, col(0.0, 0.0, 0.0, 0.85));
            }
            a().hits.push(hit(H::Side, rf(x, iy, x + pitch, iy + row_h), i as i32, pos as i32));
        }
        y += h;
    }
    a().content_h = y + rolo_px() - top + 8.0;
}
fn leo_page(c: &Ctx, sw: f32, sh: f32, top: f32) {
    let (x0, x1) = (20.0, sw - 20.0);
    let wd = x1 - x0;
    let col_x = x0 + 170f32.max(wd * 0.38);
    let mut y = top + 18.0 - rolo_desenho();
    let page = Rc::clone(&a().page);
    let (lf_b, lf_s) = (a().f.lf_b.clone(), a().f.lf_s.clone());
    for (gi, g) in page.groups.iter().enumerate() {
        if g.rows.is_empty() && g.title.is_empty() && g.subtitle.is_empty() {
            continue;
        }
        if gi > 0 {
            // a linha gravada entre os grupos (escura e o fio branco embaixo)
            y += 8.0;
            unsafe {
                c.br.SetColor(&col(0.0, 0.0, 0.0, 0.14));
                c.rt.FillRectangle(&rf(x0, y, x1, y + 1.0), &c.br);
                c.br.SetColor(&col(1.0, 1.0, 1.0, 0.7));
                c.rt.FillRectangle(&rf(x0, y + 1.0, x1, y + 2.0), &c.br);
            }
            y += 12.0;
        }
        let th = if g.subtitle.is_empty() { 0.0 } else { text_height(&g.subtitle, &lf_s, wd) };
        let cabecalho = if g.title.is_empty() { 0.0 } else { 22.0 };
        let altura = cabecalho + if th > 0.0 { th + 4.0 } else { 0.0 };
        if altura > 0.0 {
            desenhar_foco_busca(c, Alvo { grupo: gi, linha: None }, rf(x0, y - 2.0, x1, y + altura));
        }
        if !g.title.is_empty() {
            leo_text(c, &tr(&g.title), rf(x0, y, x1, y + 18.0), &lf_b, col(0.0, 0.0, 0.0, 0.8), true);
            y += 22.0;
        }
        if !g.subtitle.is_empty() {
            text(c, &g.subtitle, rf(x0, y, x1, y + th + 2.0), &lf_s, col(0.0, 0.0, 0.0, 0.55));
            y += th + 8.0;
        }
        for (ri, r) in g.rows.iter().enumerate() {
            let rh = r.height_for_width.as_ref().map_or_else(|| leo_row_h(r, x1 - col_x), |height| height(x1 - x0));
            let rr_ = rf(x0, y, x1, y + rh);
            desenhar_foco_busca(c, Alvo { grupo: gi, linha: Some(ri) }, rr_);
            if rr_.bottom > top - 60.0 && rr_.top < sh + 60.0 {
                leo_row(c, r, rr_, x0, col_x, gi, ri);
            }
            y += rh;
        }
    }
    a().content_h = y + rolo_px() - top + 20.0;
}
fn make_ctx(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, pal: &Pal) -> Ctx {
    let f = &a().f;
    if leo() {
        if s1_theme() {
            // System 1: preto no branco, sem cinzas
            return Ctx { rt: rt.clone(), br: br.clone(), dark: false, text: col(0.0, 0.0, 0.0, 1.0), text2: col(0.0, 0.0, 0.0, 1.0), text3: col(0.0, 0.0, 0.0, 0.5), accent: accent(), line: col(0.0, 0.0, 0.0, 1.0), group: col(1.0, 1.0, 1.0, 1.0), control: col(1.0, 1.0, 1.0, 1.0), body: f.lf.clone(), note: f.lf_s.clone(), bold: f.lf_b.clone(), title: f.lf_b.clone(), glyph: f.glyph.clone(), glyph_small: f.glyph_small.clone(), center: f.lf_t.clone(), note_center: f.lf_sc.clone(), note_bold_center: f.lf_sc.clone() };
        }
        return Ctx { rt: rt.clone(), br: br.clone(), dark: false, text: col(0.0, 0.0, 0.0, 0.88), text2: col(0.0, 0.0, 0.0, 0.55), text3: col(0.0, 0.0, 0.0, 0.3), accent: accent(), line: col(0.0, 0.0, 0.0, 0.12), group: col(0.0, 0.0, 0.0, 0.04), control: col(1.0, 1.0, 1.0, 1.0), body: f.lf.clone(), note: f.lf_s.clone(), bold: f.lf_b.clone(), title: f.lf_b.clone(), glyph: f.glyph.clone(), glyph_small: f.glyph_small.clone(), center: f.lf_t.clone(), note_center: f.lf_sc.clone(), note_bold_center: f.lf_sc.clone() };
    }
    Ctx { rt: rt.clone(), br: br.clone(), dark: a().dark, text: pal.text, text2: pal.text2, text3: pal.text3, accent: accent(), line: pal.line, group: pal.group, control: pal.control, body: f.body.clone(), note: f.small.clone(), bold: f.bold.clone(), title: f.title.clone(), glyph: f.glyph.clone(), glyph_small: f.glyph_small.clone(), center: f.center.clone(), note_center: f.small_center.clone(), note_bold_center: f.small_bold_center.clone() }
}
fn render_leopard(rt: &ID2D1RenderTarget) {
    let (sw, sh) = client_dip();
    let pal = colors();
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) }) else { return };
    let c = make_ctx(rt, &br, &pal);
    let tool_h = a().m.tool_h;
    a().hits.clear();
    let all = a().leo_all || searching();
    unsafe {
        rt.Clear(Some(&if s1_theme() { col(1.0, 1.0, 1.0, 1.0) } else { rgb(232, 232, 232, 1.0) }));
        rt.PushAxisAlignedClip(&rf(0.0, tool_h, sw, sh), D2D1_ANTIALIAS_MODE_ALIASED);
        if all {
            leo_show_all(&c, sw, tool_h);
        } else {
            leo_page(&c, sw, sh, tool_h);
        }
        rt.PopAxisAlignedClip();
        // barra "unified": metal, título, botões da janela e a linha de ferramentas
        if s1_theme() {
            // System 1: branco, as listras do título (janela ativa) e a linha preta embaixo da barra
            br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            rt.FillRectangle(&rf(0.0, 0.0, sw, tool_h), &br);
            br.SetColor(&col(0.0, 0.0, 0.0, 1.0));
            if a().win_active {
                for k in 0..6 {
                    let y = 5.0 + 2.0 * k as f32;
                    rt.FillRectangle(&rf(2.0, y, sw - 2.0, y + 1.0), &br);
                }
            }
            rt.FillRectangle(&rf(0.0, 21.0, sw, 22.0), &br);
            rt.FillRectangle(&rf(0.0, tool_h - 1.0, sw, tool_h), &br);
        } else {
            leopard::metal(rt, rf(0.0, 0.0, sw, tool_h), a().win_active, false, true, 0.0);
        }
    }
    let lf_t = a().f.lf_t.clone();
    let title = if all { tr("Preferências do Sistema") } else { tr(&a().page.title) };
    if s1_theme() {
        // System 1: o título numa faixa branca que corta as listras, e só a caixa de fechar
        let tw = text_width(&title, &lf_t).min(sw - 160.0);
        unsafe {
            br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            rt.FillRectangle(&rf(((sw - tw) / 2.0 - 8.0).round(), 0.0, ((sw + tw) / 2.0 + 8.0).round(), 21.0), &br);
        }
    }
    leo_text(&c, &title, rf(80.0, 0.0, sw - 80.0, 22.0), &lf_t, col(0.0, 0.0, 0.0, if a().win_active { 0.85 } else { 0.45 }), true);
    let on = semaforo::pick([col(1.0, 0.373, 0.341, 1.0), col(0.996, 0.737, 0.18, 1.0), col(0.157, 0.784, 0.251, 1.0)], semaforo::Kind::Fill);
    for k in 0..3 {
        let p = pt(semaforo::luz_x(k as i32, sw, 14.5, 21.0), 11.0);
        if s1_theme() {
            if k == 0 {
                unsafe { semaforo::caixa_system1(rt, p, a().win_active || a().hover_lights, a().hover_lights, &br) };
                a().hits.push(hit(H::Light, rf(p.x - 9.0, p.y - 9.0, p.x + 9.0, p.y + 9.0), 0, -1));
            }
            continue;
        }
        let _puxa = comum::elastico::puxar(rt, a().hwnd, k as i32, p, 7.0);
        unsafe {
            fill_ellipse(&c, p, 7.0, if a().win_active || a().hover_lights { on[k] } else { col(0.75, 0.75, 0.75, 1.0) });
            semaforo::gloss(rt, p, 7.0, &br);
        }
        a().hits.push(hit(H::Light, rf(p.x - 9.0, p.y - 9.0, p.x + 9.0, p.y + 9.0), k as i32, -1));
        if !a().hover_lights {
            continue;
        }
        unsafe { br.SetColor(&col(0.0, 0.0, 0.0, 0.6)) };
        let s = 2.6;
        match k {
            0 => strokes(&c, &[(pt(p.x - s, p.y - s), pt(p.x + s, p.y + s)), (pt(p.x - s, p.y + s), pt(p.x + s, p.y - s))], 1.2),
            1 => line(&c, p.x - 3.2, p.y, p.x + 3.2, p.y, 1.3),
            _ => strokes(&c, &[(pt(p.x - 3.2, p.y), pt(p.x + 3.2, p.y)), (pt(p.x, p.y - 3.2), pt(p.x, p.y + 3.2))], 1.3),
        }
    }
    // ◀ ▶ segmentados (moldura de metal claro)
    let can_back = !all || a().hist_at > 0;
    let can_fwd = a().hist_at + 1 < a().hist.len() as i32;
    let seg = rf(10.0, 30.0, 62.0, 52.0);
    unsafe {
        fill_rr(&c, rf(seg.left, seg.top + 1.0, seg.right, seg.bottom + 1.0), 4.0, col(1.0, 1.0, 1.0, 0.45));
        leo_fill(&c, seg, 4.0, &[(0.0, col(0.99, 0.99, 0.99, 1.0)), (1.0, col(0.84, 0.84, 0.84, 1.0))]);
        stroke_rr(&c, inflate(seg, -0.5), 3.5, col(0.0, 0.0, 0.0, 0.42), 1.0);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.3));
        rt.DrawLine(pt(36.5, seg.top + 1.0), pt(36.5, seg.bottom - 1.0), &br, 1.0, None);
        let tri = |cx: f32, left: bool, on: bool| {
            let Ok(g) = d2d().CreatePathGeometry() else { return };
            if let Ok(sk) = g.Open() {
                let (d, cy) = (if left { -1.0 } else { 1.0 }, 41.0);
                sk.BeginFigure(pt(cx + d * 3.5, cy), D2D1_FIGURE_BEGIN_FILLED);
                sk.AddLine(pt(cx - d * 3.0, cy - 4.5));
                sk.AddLine(pt(cx - d * 3.0, cy + 4.5));
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sk.Close();
                br.SetColor(&col(0.18, 0.18, 0.19, if on { 0.9 } else { 0.3 }));
                rt.FillGeometry(&g, &br, None);
            }
        };
        tri(23.0, true, can_back);
        tri(49.0, false, can_fwd);
    }
    a().hits.push(hit(H::Back, rf(10.0, 30.0, 36.0, 52.0), -1, -1));
    a().hits.push(hit(H::Fwd, rf(36.0, 30.0, 62.0, 52.0), -1, -1));
    let sa = tr("Mostrar Todos");
    let sb = rf(70.0, 30.0, 70.0 + (text_width(&sa, &lf_t) + 26.0).max(84.0), 52.0);
    leo_pill(&c, sb, &sa, true, false);
    a().hits.push(hit(H::ShowAll, sb, -1, -1));
    // busca: pílula branca afundada com a lupa; com o foco, o anel azul
    let sr = rf(sw - 180.0, 31.0, sw - 12.0, 51.0);
    let sr_r = (sr.bottom - sr.top) / 2.0;
    unsafe {
        if a().search_focus {
            stroke_rr(&c, inflate(sr, 1.5), sr_r + 1.5, col(0.36, 0.6, 0.95, 0.75), 3.0);
        }
        fill_rr(&c, sr, sr_r, col(1.0, 1.0, 1.0, 1.0));
        leo_fill(&c, rf(sr.left + 1.0, sr.top + 1.0, sr.right - 1.0, sr.top + 5.0), 2.0, &[(0.0, col(0.0, 0.0, 0.0, 0.14)), (1.0, col(0.0, 0.0, 0.0, 0.0))]);
        stroke_rr(&c, inflate(sr, -0.5), sr_r - 0.5, col(0.0, 0.0, 0.0, 0.45), 1.0);
        br.SetColor(&col(0.25, 0.25, 0.27, 1.0));
        let my = (sr.top + sr.bottom) / 2.0;
        rt.DrawEllipse(&ell(pt(sr.left + 13.0, my - 1.0), 4.0, 4.0), &br, 1.5, None);
        line(&c, sr.left + 16.0, my + 2.0, sr.left + 19.0, my + 5.0, 1.8);
    }
    let tr_ = rf(sr.left + 24.0, sr.top, sr.right - 8.0, sr.bottom);
    if !a().search.is_empty() || a().search_focus {
        let caret = a().search_focus && caret_on();
        let mut f = std::mem::take(&mut a().search);
        draw_field(&c, &mut f, &a().f.lf.clone(), tr_, col(0.0, 0.0, 0.0, 0.9), col(0.36, 0.6, 0.95, 0.35), caret);
        a().search = f;
    }
    a().hits.push(hit(H::Search, sr, -1, -1));
    if a().sheet.open {
        a().hits.clear();
        draw_sheet(&c, &pal);
    }
}

// ================= Quadro
fn max_scroll() -> f32 {
    (a().content_h - (client_dip().1 - a().m.tool_h)).max(0.0)
}
/// o indicador de rolagem: trilho (top, h) e o pedaço (by, bh), em DIP
fn barra_geo(max_s: f32) -> (f32, f32, f32, f32) {
    let top = a().m.tool_h + 4.0;
    let h = client_dip().1 - 6.0 - top;
    let bh = (h * h / (h + max_s)).max(28.0);
    let by = top + (h - bh) * (a().scroll_s.pos / max_s).clamp(0.0, 1.0);
    (top, h, by, bh)
}
/// PR #456 (Enesuygurs): a página encolheu (ex.: "Mostrar todas as resoluções" desligado em Telas). O content_h só é
/// medido ao desenhar, e a rolagem ficava além do fim, com o pé da janela vazio até rolar de novo: volta e redesenha
fn prende_rolo() {
    let ms = side_max_scroll();
    if a().side_s.pos > ms + 0.5 || a().side_s.target > ms + 0.5 {
        a().side_s.clamp_to(ms);
    }
    let m = max_scroll();
    if a().scroll_s.pos <= m + 0.5 && a().scroll_s.target <= m + 0.5 {
        return;
    }
    a().scroll_s.clamp_to(m);
    // o content_h é medido no desenho: se ele oscilar entre dois valores, prender e redesenhar a cada quadro piscava a
    // janela (pedido de 02/12, "Ajustes piscando"). Um redesenho de correção a cada 250 ms no máximo
    static ULT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let agora = unsafe { GetTickCount() };
    if agora.wrapping_sub(ULT.load(Ordering::Relaxed)) >= 250 {
        ULT.store(agora, Ordering::Relaxed);
        invalidate();
    }
}
fn render(rt: &ID2D1RenderTarget) {
    // System 1: o texto sem suavização (1 bit)
    unsafe { rt.SetTextAntialiasMode(if s1_theme() { D2D1_TEXT_ANTIALIAS_MODE_ALIASED } else { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE }) };
    render_pagina(rt);
    if let Some(foco) = a().foco_busca.as_mut().filter(|f| f.revelar) {
        foco.revelar = false;
        if let Some(area) = foco.area.take() {
            let destino = rolo_alvo_busca(rolo_px(), area, a().m.tool_h, client_dip().1, max_scroll());
            if (destino - rolo_px()).abs() > 0.5 {
                a().scroll_s.snap(destino);
                invalidate();
            }
        }
    }
    prende_rolo();
}
fn render_pagina(rt: &ID2D1RenderTarget) {
    if leo() {
        render_leopard(rt);
        return;
    }
    let pal = colors();
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&pal.text, None) }) else { return };
    let c = make_ctx(rt, &br, &pal);
    a().hits.clear();
    let (sw, sh) = client_dip();
    let m = a().m;
    let (tahoe, dark) = (a().tahoe, a().dark);
    let main_dc = CUR_DC.get().clone();
    unsafe {
        // fundo: barra lateral translúcida (com a Composição, o acrílico do sistema; sem ela, chapado) e conteúdo opaco
        let hw = a().hwnd;
        let win_r = if tahoe && main_dc.is_some() {
            comum::tahoe::radius(hw, golden())
        } else if main_dc.is_some() && cantos_win10() && !IsZoomed(hw).as_bool() {
            10.0 // Sequoia
        } else {
            0.0
        };
        let win_clip = match &main_dc {
            Some(d) => {
                rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                comum::tahoe::push_window_clip(d, sw, sh, win_r) // raio 0 (sem recorte): false
            }
            None => false,
        };
        *WIN_CLIP.get() = (win_clip, win_r);
        if golden() {
            comum::tahoe::set_panel(hw, rf(0.0, 0.0, 0.0, 0.0), 0.0);
            // Golden Gate: a barra lateral é uma coluna de cor cheia até a borda (sem o vidro flutuante do Tahoe)
            br.SetColor(&pal.side);
            rt.FillRectangle(&rf(0.0, 0.0, m.side_w, sh), &br);
            br.SetColor(&pal.content);
            rt.FillRectangle(&rf(m.side_w, 0.0, sw, sh), &br);
            br.SetColor(&pal.divider);
            rt.FillRectangle(&rf(m.side_w - 0.5, 0.0, m.side_w, sh), &br);
        } else if tahoe {
            // Tahoe: janela inteira na cor do conteúdo; a barra lateral é um painel de vidro flutuante
            let panel = panel_rect(sh);
            if main_dc.is_some() {
                comum::tahoe::set_panel(hw, panel, panel_r());
                type TahoeGeoKey = (u32, u32, u32, u32, u32);
                static TAHOE_GEO: Global<Option<(TahoeGeoKey, Option<ID2D1PathGeometry>, Option<ID2D1PathGeometry>)>> = Global::new(None);
                let gkey: TahoeGeoKey = (sw.to_bits(), sh.to_bits(), panel.top.to_bits(), panel.bottom.to_bits(), panel.right.to_bits());
                let cached = TAHOE_GEO.get();
                if cached.as_ref().map(|c| c.0) != Some(gkey) {
                    let f = rt.GetFactory().unwrap();
                    let hole = comum::squircle::squircle(&f, panel, panel_r()); // canto contínuo
                    let rest = match (f.CreateRectangleGeometry(&rf(0.0, 0.0, sw, sh)), &hole, f.CreatePathGeometry()) {
                        (Ok(all), Some(hole), Ok(rest)) => {
                            let ok = rest.Open().is_ok_and(|sk| {
                                all.CombineWithGeometry(hole, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sk).is_ok() && sk.Close().is_ok()
                            });
                            if ok { Some(rest) } else { None }
                        }
                        _ => None,
                    };
                    *cached = Some((gkey, hole, rest));
                }
                if let Some((_, hole, rest)) = cached.as_ref() {
                    if let Some(rest) = rest {
                        br.SetColor(&pal.content);
                        rt.FillGeometry(rest, &br, None);
                    }
                    br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.1) } else { col(1.0, 1.0, 1.0, 0.18) });
                    if let Some(hole) = hole {
                        rt.FillGeometry(hole, &br, None);
                    }
                }
            } else {
                rt.Clear(Some(&pal.content));
                fill_rr(&c, panel, panel_r(), acrilico());
                fill_rr(&c, panel, panel_r(), if dark { col(0.0, 0.0, 0.0, 0.1) } else { col(1.0, 1.0, 1.0, 0.18) });
            }
        } else {
            // sem a Composição, ou no Windows 10 com os cantos desenhados (cantos_win10: sem o quadro do DWM não há mais
            // fundo atrás da lateral translúcida, que ficava quase transparente): o acrílico chapado por baixo
            if main_dc.is_none() || cantos_win10() {
                br.SetColor(&acrilico());
                rt.FillRectangle(&rf(0.0, 0.0, m.side_w, sh), &br);
            }
            br.SetColor(&pal.side);
            rt.FillRectangle(&rf(0.0, 0.0, m.side_w, sh), &br);
            br.SetColor(&pal.content);
            rt.FillRectangle(&rf(m.side_w, 0.0, sw, sh), &br);
            if !leo_theme() && !a().dark {
                // Sequoia claro: linha fina (meio ponto) e uma sombra leve de 2,5 pt do lado da barra lateral
                for (i, al) in [0.004f32, 0.009, 0.013, 0.022, 0.054].iter().enumerate() {
                    br.SetColor(&col(0.0, 0.0, 0.0, *al));
                    let x = m.side_w - 3.0 + i as f32 * 0.5;
                    rt.FillRectangle(&rf(x, 0.0, x + 0.5, sh), &br);
                }
                br.SetColor(&col(0.0, 0.0, 0.0, 0.10));
                rt.FillRectangle(&rf(m.side_w - 0.5, 0.0, m.side_w, sh), &br);
            } else {
                br.SetColor(&pal.divider);
                rt.FillRectangle(&rf(m.side_w - 0.5, 0.0, m.side_w + 0.5, sh), &br);
            }
        }
        // Leopard (sem Tahoe e com a página moderna): a barra de cima é o metal "unified" do 10.5
        if !tahoe && leo_theme() {
            leopard::metal(rt, rf(0.0, 0.0, sw, m.tool_h), a().win_active, dark, true, 0.0);
        }
        // conteúdo — Golden Gate: caixas a 21 da barra lateral e 20,5 da direita, a primeira a 64,5 do alto
        let x0 = m.side_w + if golden() { 21.0 } else { PAD };
        let x1 = sw - if golden() { 20.5 } else { PAD };
        let wd = x1 - x0;
        // Tahoe (com a Composição): o conteúdo rola por baixo de Voltar/Avançar e do título (borda de rolagem desfocada)
        let cdc = match (&main_dc, tahoe) {
            (Some(d), true) => comum::tahoe::scene_begin(d, 0, sw, sh, a().scale * 96.0),
            _ => None,
        };
        let rt_c: ID2D1RenderTarget = cdc.as_ref().map(|d| d.cast().unwrap()).unwrap_or_else(|| rt.clone());
        let cc = make_ctx(&rt_c, &br, &pal);
        let clip_top = if cdc.is_some() { 0.0 } else { m.tool_h };
        rt_c.PushAxisAlignedClip(&rf(m.side_w + 0.5, clip_top, sw, sh), D2D1_ANTIALIAS_MODE_ALIASED);
        liq::comecar(if leo() { None } else { cdc.clone() });
        let pagina_antes = transicao_pagina(&rt_c);
        let mut y = (if golden() { 64.5 } else { m.tool_h + 6.0 }) - rolo_desenho();
        let page = Rc::clone(&a().page);
        let (bold_f, small_f) = (a().f.bold.clone(), a().f.small.clone());
        for (gi, g) in page.groups.iter().enumerate() {
            if golden() && !g.title.is_empty() && g.subtitle.is_empty() {
                let hy = if gi > 0 { y + 30.5 } else { y };
                desenhar_foco_busca(&cc, Alvo { grupo: gi, linha: None }, rf(x0, hy - 2.0, x1, hy + 21.0));
                // macOS 27: 57,5 entre as caixas, com o título em negrito centrado a 39,5 da caixa de cima
                if gi > 0 {
                    text(&cc, &g.title, rf(x0 + 10.0, y + 30.5, x1 - 10.0, y + 48.5), &bold_f, pal.text);
                    y += 57.5;
                } else {
                    text(&cc, &g.title, rf(x0 + 10.0, y, x1 - 10.0, y + 18.0), &bold_f, pal.text);
                    y += 25.0;
                }
            } else {
                if gi > 0 {
                    y += if golden() { 10.5 } else if !a().tahoe && !leo() { 9.0 } else { GROUP_GAP }; // Sequoia: 9 pt entre as caixas (medido numa captura 2x)
                }
                let hh = header_height(g, wd);
                if hh > 0.0 {
                    // Sequoia (medido numa captura 2x): o título da seção fica 8,5 pt mais longe da caixa de cima
                    let seq = !a().tahoe && !leo();
                    if gi > 0 {
                        y += if seq { 18.5 } else { 10.0 };
                    }
                    desenhar_foco_busca(&cc, Alvo { grupo: gi, linha: None }, rf(x0, y - 2.0, x1, y + hh - 2.0));
                    let mut hy = y;
                    if !g.title.is_empty() {
                        text(&cc, &g.title, rf(x0 + 10.0, hy, x1 - 10.0, hy + 18.0), &bold_f, pal.text);
                        hy += 18.0;
                    }
                    if !g.subtitle.is_empty() {
                        let th = text_height(&g.subtitle, &small_f, wd - 20.0);
                        let _ = small_f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                        text(&cc, &g.subtitle, rf(x0 + 10.0, hy, x1 - 10.0, hy + th + 2.0), &small_f, pal.text2);
                        let _ = small_f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    }
                    y += hh;
                }
            }
            let gh: f32 = g.rows.iter().map(|r| row_height(r, wd)).sum();
            if g.rows.is_empty() {
                continue;
            }
            let bx = rf(x0, y, x1, y + gh);
            if g.boxed && bx.bottom > clip_top - 10.0 && bx.top < sh + 10.0 {
                if !tahoe && !leo_theme() && !a().dark {
                    // Sequoia claro (medido numa captura 2x): a caixa começa meio ponto mais abaixo (e acaba meio ponto antes), com uma borda fina
                    // (meio ponto) e um fio mais claro logo dentro dela
                    let bi = rf(bx.left, bx.top + 0.5, bx.right, bx.bottom - 0.5);
                    fill_rr(&cc, bi, group_r() - 0.5, pal.group);
                    stroke_rr(&cc, inflate(bi, -0.25), group_r() - 0.75, col(0.0, 0.0, 0.0, 0.056), 0.5);
                    stroke_rr(&cc, inflate(bi, -0.75), group_r() - 1.25, col(0.0, 0.0, 0.0, 0.017), 0.5);
                } else {
                    fill_rr(&cc, bx, group_r(), pal.group);
                    if !tahoe {
                        // Tahoe: caixa só pelo tom, sem contorno
                        stroke_rr(&cc, inflate(bx, -0.5), group_r(), pal.group_line, 1.0);
                    }
                }
            }
            let mut ry = y;
            for (ri, r) in g.rows.iter().enumerate() {
                let rh = row_height(r, wd);
                let rr_ = rf(x0, ry, x1, ry + rh);
                desenhar_foco_busca(&cc, Alvo { grupo: gi, linha: Some(ri) }, rr_);
                if rr_.bottom > clip_top - 50.0 && rr_.top < sh + 50.0 {
                    if ri > 0 && g.boxed && !r.no_line {
                        cc.br.SetColor(&pal.line);
                        rt_c.FillRectangle(&rf(x0 + 10.0, ry - 0.5, x1 - 10.0, ry + 0.5), &cc.br);
                    }
                    draw_row(&cc, r, rr_, gi, ri);
                }
                ry += rh;
            }
            y += gh;
        }
        a().content_h = y + rolo_px() + 20.0 - m.tool_h;
        comum::liquido_gpu::base([pal.content.r, pal.content.g, pal.content.b]);
        liq::terminar();
        comum::liquido_gpu::base([0.0; 3]);
        if let Some(t) = pagina_antes {
            unsafe { rt_c.SetTransform(&t) };
        }
        rt_c.PopAxisAlignedClip();
        if let (Some(_), Some(d)) = (&cdc, &main_dc) {
            comum::tahoe::scene_end(0);
            comum::tahoe::scene_draw(d, 0, rf(m.side_w + 0.5, 0.0, sw, sh), m.tool_h + 10.0, col(pal.content.r, pal.content.g, pal.content.b, 0.9));
        } else if !(!tahoe && leo_theme()) {
            // barra de ferramentas: setas e título; linha embaixo quando há rolagem
            br.SetColor(&pal.content);
            rt.FillRectangle(&rf(m.side_w + 0.5, 0.0, sw, m.tool_h), &br);
        }
        if cdc.is_none() && a().scroll_s.pos > 1.0 {
            br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.5) } else { col(0.0, 0.0, 0.0, 0.1) });
            rt.FillRectangle(&rf(m.side_w, m.tool_h - 1.0, sw, m.tool_h), &br);
        }
        let can_back = a().hist_at > 0;
        let can_fwd = a().hist_at + 1 < a().hist.len() as i32;
        if tahoe && main_dc.is_some() {
            // Voltar/Avançar numa cápsula de vidro
            comum::tahoe::capsule(rt, &br, rf(m.side_w + 10.0, 8.0, m.side_w + 82.0, 42.0), -1.0, dark, 1.0);
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.12) });
            rt.FillRectangle(&rf(m.side_w + 46.0 - 0.5, 17.0, m.side_w + 46.0 + 0.5, 33.0), &br); // divisória entre as setas
        } else if tahoe {
            // Voltar/Avançar numa cápsula de vidro
            let q = rf(m.side_w + 10.0, 8.0, m.side_w + 82.0, 42.0);
            fill_rr(&c, rf(q.left, q.top + 1.0, q.right, q.bottom + 1.5), 17.0, col(0.0, 0.0, 0.0, if dark { 0.22 } else { 0.045 }));
            fill_rr(&c, q, 17.0, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.962, 0.965, 0.972, 0.94) });
            stroke_rr(&c, inflate(q, -0.5), 16.5, if dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.06) }, 1.0);
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.12) });
            rt.FillRectangle(&rf(m.side_w + 46.0 - 0.5, 17.0, m.side_w + 46.0 + 0.5, 33.0), &br); // divisória entre as setas
        }
        let chev = |cx: f32, left: bool, on: bool| {
            br.SetColor(&if on { pal.text2 } else { pal.text3 });
            let d = if left { 1.0 } else { -1.0 };
            // Sequoia (medido numa captura 2x): a seta tem 8 × 14 pt
            let (w, h) = if !tahoe && !leo() { (3.5, 6.5) } else { (2.5, 6.0) };
            polyline(&c, &[pt(cx + w * d, 25.0 - h), pt(cx - w * d, 25.0), pt(cx + w * d, 25.0 + h)], 1.7);
        };
        chev(m.side_w + 28.0, true, can_back);
        chev(m.side_w + if !tahoe && !leo() { 65.0 } else { 64.0 }, false, can_fwd);
        a().hits.push(hit(H::Back, rf(m.side_w + 14.0, 10.0, m.side_w + 44.0, 40.0), -1, -1));
        a().hits.push(hit(H::Fwd, rf(m.side_w + 50.0, 10.0, m.side_w + 80.0, 40.0), -1, -1));
        if !(golden() && a().page.title == "Geral") {
            // macOS 27: a Geral não tem título na barra (tem o cartão grande)
            text(&c, &a().page.title.clone(), rf(m.side_w + if tahoe { 94.0 } else { 88.0 }, 0.0, sw - 20.0, 50.0), &a().f.title.clone(), pal.text);
        }
        if tahoe && !golden() && main_dc.is_some() {
            comum::tahoe::panel(rt, &br, panel_rect(sh), panel_r(), dark);
        } else if tahoe && !golden() {
            // a borda de luz do painel de vidro (tahoe::Panel)
            stroke_rr(&c, inflate(panel_rect(sh), -0.5), panel_r() - 0.5, if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.8) }, 1.0);
            stroke_rr(&c, inflate(panel_rect(sh), 0.5), panel_r() + 0.5, if dark { col(0.0, 0.0, 0.0, 0.35) } else { col(0.0, 0.0, 0.0, 0.08) }, 1.0);
        }
        let max_s = max_scroll();
        if max_s > 0.0 && (GetTickCount() < a().barra_ate || a().barra_hover || a().barra_pega >= 0.0) && !a().sheet.open {
            let (top, h, by, bh) = barra_geo(max_s);
            let largo = a().barra_hover || a().barra_pega >= 0.0;
            if largo {
                // o trilho do Mac ao passar o ponteiro
                fill_rr(&c, rf(sw - 13.0, top, sw - 2.0, top + h), 5.5, if dark { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.05) });
            }
            let (bx0, bx1) = (if largo { sw - 11.0 } else { sw - 9.0 }, sw - 4.0);
            fill_rr(&c, rf(bx0, by, bx1, by + bh), (bx1 - bx0) / 2.0, if dark { col(1.0, 1.0, 1.0, if largo { 0.5 } else { 0.38 }) } else { col(0.0, 0.0, 0.0, if largo { 0.45 } else { 0.35 }) });
        }
    }
    draw_sidebar(&c, &pal, sh);
    if a().sheet.open {
        a().hits.clear();
        draw_sheet(&c, &pal);
    }
    let (win_clip, win_r) = *WIN_CLIP.get();
    if win_clip {
        unsafe {
            rt.PopLayer();
            if tahoe {
                comum::tahoe::window_rim(rt, &br, sw, sh, win_r, dark);
            } else {
                comum::tahoe::sequoia_rim(rt, &br, sw, sh, win_r, dark);
            }
        }
    }
}
/// a janela desenhada pela Composição (finder/gfx.cpp), com o vidro, o canto contínuo e as bordas de rolagem do Tahoe
static GFX: Global<Option<comum::tahoe::Gfx>> = Global::new(None);
static SOMBRA: Global<Option<comum::tahoe::Shadow>> = Global::new(None);
/// o contexto da Composição do quadro atual (None: HwndRenderTarget, sem o vidro)
static CUR_DC: Global<Option<ID2D1DeviceContext>> = Global::new(None);
/// recorte da janela aberto no quadro (aberto, raio)
static WIN_CLIP: Global<(bool, f32)> = Global::new((false, 0.0));
fn sombra_update() {
    if let Some(sh) = SOMBRA.get().as_mut() {
        sh.update();
    }
}
fn reduzir() -> bool {
    setting("reduzir_transparencia", "0") == "1"
}
fn paint() {
    unsafe {
        if let Some(g) = GFX.get().as_ref() {
            let Some(dc) = g.begin(GetDpiForWindow(a().hwnd) as f32) else { return };
            let rt: ID2D1RenderTarget = dc.cast().unwrap();
            if a().rt.as_ref() != Some(&rt) {
                a().rt = Some(rt.clone());
            }
            *CUR_DC.get() = if leo() { None } else { Some(dc.clone()) };
            *WIN_CLIP.get() = (false, 0.0);
            render(&rt);
            *CUR_DC.get() = None;
            if g.end().is_err() {
                *BMP_D2D.get() = None;
            }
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
            *BMP_D2D.get() = None; // os bitmaps são do alvo antigo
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

// ================= Interação
fn hit_at(p: Ponto) -> Option<Hit> {
    let m = a().m;
    for h in a().hits.iter().rev() {
        // de cima para baixo (o último desenhado primeiro)
        if matches!(h.kind, H::Row | H::Toggle | H::Popup | H::Slider | H::Link | H::Button | H::Custom) && (p.y < m.tool_h || p.x < m.side_w) {
            continue; // linhas roladas para baixo da barra de ferramentas
        }
        if matches!(h.kind, H::Side | H::Account) && !leo() && !inr(&sidebar_clip(m, client_dip().1), p) {
            continue; // itens da lista rolados para baixo da busca (o recorte do desenho não corta os cliques)
        }
        if inr(&h.r, p) {
            return Some(*h);
        }
    }
    None
}
fn row_of(h: &Hit) -> Option<Row> {
    a().page.groups.get(h.a as usize)?.rows.get(h.b as usize).cloned()
}
fn slider_to(h: &Hit, x: f32) {
    let Some(r) = row_of(h) else { return };
    let Some(set) = r.set_f.clone() else { return };
    // h.r é a área de toque (trilho ± 10)
    let mut v = ((x - (h.r.left + 10.0)) / ((h.r.right - 10.0) - (h.r.left + 10.0)).max(1.0)).clamp(0.0, 1.0);
    if r.gg {
        // macOS 27: o botão anda de 10 em 10 pt para dentro das pontas
        v = ((x - (h.r.left + 20.0)) / ((h.r.right - 20.0) - (h.r.left + 20.0)).max(1.0)).clamp(0.0, 1.0);
    }
    // ímã no padrão: perto da marca (até 6 pt), o botão gruda nela
    if r.has_def {
        let d = slider_default(&r);
        let w_ = ((h.r.right - 10.0) - (h.r.left + 10.0)).max(1.0);
        if (v - d).abs() * w_ <= 6.0 {
            v = d;
        }
    }
    let value = r.min + v * (r.max - r.min);
    if r.slider_readout.is_some() {
        a().slider_preview = Some(value);
    } else {
        set(value);
    }
    invalidate();
}
fn finish_slider(commit: bool) {
    let (group, row, track) = a().drag;
    let preview = a().slider_preview.take();
    a().drag = (-1, -1, rf(0.0, 0.0, 0.0, 0.0));
    SLIDE.get().0 = false;
    if commit {
        if let Some(value) = preview {
            if let Some(set) = row_of(&hit(H::Slider, track, group, row)).filter(|r| r.enabled).and_then(|r| r.set_f) {
                set(value);
            }
        }
    }
    flush_slide();
    if unsafe { GetCapture() } == a().hwnd {
        unsafe { let _ = ReleaseCapture(); }
    }
    invalidate();
}
fn open_popup(h: &Hit) {
    let Some(r) = row_of(h) else { return };
    if !r.enabled || r.options.is_empty() {
        return;
    }
    let cur = r.get_idx.as_ref().map(|g| g()).unwrap_or(-1);
    let items: Vec<Item> = r
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| {
            if o == "-" {
                return Item::sep();
            }
            let (l, dis) = match o.strip_prefix('!') {
                Some(x) => (x, true),
                None => (o.as_str(), false),
            };
            Item::new(tr(l), i as i32 + 1).checked(i as i32 == cur).disabled(dis)
        })
        .collect();
    let p = app2d::to_screen(a().hwnd, (h.r.left * a().scale) as i32, (h.r.bottom * a().scale) as i32);
    let id = ctxmenu::show_items(a().hwnd, p, &items);
    if id > 0 {
        if let Some(s) = &r.set_idx {
            s(id - 1);
            show_page();
        }
    }
    invalidate();
}
fn close_sheet() {
    a().sheet.open = false;
    a().sheet.field.set_text("", false);
    invalidate();
}
fn sheet_ok() {
    let f = a().sheet.ok.clone();
    let t = a().sheet.field.string();
    close_sheet();
    if let Some(f) = f {
        f(t);
    }
}
fn click(p: Ponto) {
    let Some(h) = hit_at(p) else {
        if a().search_focus {
            a().search_focus = false;
            invalidate();
        }
        return;
    };
    if h.kind != H::Search {
        a().search_focus = false;
    }
    if h.kind == H::ShowAll {
        // Leopard: "Mostrar Todos" (a grade de painéis)
        a().leo_all = true;
        a().foco_busca = None;
        a().search.set_text("", false);
        update_side_visible();
        a().scroll_s.snap(0.0);
        invalidate();
        return;
    }
    if h.kind == H::Back && leo() && !a().leo_all && a().hist_at <= 0 {
        a().leo_all = true;
        a().foco_busca = None;
        a().scroll_s.snap(0.0);
        invalidate();
        return;
    }
    let hw = a().hwnd;
    match h.kind {
        H::Light => unsafe {
            let k = h.a;
            if !comum::elastico::segurar(hw, k) {
                return;
            }
            match k {
                0 => {
                    let _ = PostMessageW(hw, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                1 => {
                    let _ = ShowWindow(hw, SW_MINIMIZE);
                }
                _ => ampliacao::alternar(hw),
            }
        },
        H::Back => go(-1),
        H::Fwd => go(1),
        H::Search => {
            a().search_focus = true;
            agendar_indice_busca();
            a().caret_at = unsafe { GetTickCount() };
            let tf = if leo() { a().f.lf.clone() } else { a().f.body.clone() };
            a().search.click(dw(), &tf, p, false);
            unsafe {
                SetTimer(hw, T_CARET, 530, None);
            }
        }
        H::Side => abrir_resultado_busca(Rc::clone(&a().side_desenhada), h.b as usize),
        H::Account => select_side_id("conta"),
        H::Toggle => {
            let Some(r) = row_of(&h) else { return };
            if !r.enabled {
                return;
            }
            let Some(set) = r.set.clone() else { return };
            let nv = !r.get.as_ref().map(|g| g()).unwrap_or(false);
            set(nv);
            if !leo() && setting("reduzir_movimento", "0") != "1" {
                let key = row_key(h.a as usize, h.b as usize);
                let now = std::time::Instant::now();
                // molas no modelo duration/bounce do liquid-rust/SwiftUI: no Tahoe a mola medida no switch
                // do macOS 26 (resposta 0,44 s, amortecimento 0,74 → bounce 0,26); no Sequoia, curva seca curta
                let mola = if a().tahoe { comum::movimento::Mola::new(0.44, 0.26) } else { comum::movimento::Mola::new(0.22, 0.0) };
                let alvo = if nv { 1.0 } else { 0.0 };
                if let Some((an, ultimo)) = a().toggle_anim.get_mut(&key) {
                    // interrompido no meio do voo: mantém a velocidade e reaponta
                    an.animar_para(alvo, mola);
                    *ultimo = now;
                } else {
                    let mut an = comum::movimento::Animado::new(1.0 - alvo, mola);
                    an.animar_para(alvo, mola);
                    a().toggle_anim.insert(key, (an, now));
                }
            } else {
                a().toggle_anim.clear();
            }
            show_page();
        }
        H::Popup => open_popup(&h),
        H::Slider => {
            let Some(r) = row_of(&h) else { return };
            if !r.enabled {
                return;
            }
            a().drag = (h.a, h.b, h.r);
            SLIDE.get().0 = true;
            unsafe {
                SetCapture(hw);
            }
            slider_to(&h, p.x);
        }
        H::Link | H::Row | H::Button => {
            if let Some(r) = row_of(&h) {
                if r.enabled {
                    if let Some(f) = r.click.clone() {
                        f();
                    }
                }
            }
        }
        H::Custom => {
            if let Some(r) = row_of(&h) {
                if let Some(f) = r.click_at.clone() {
                    f(p, h.r);
                }
            }
        }
        H::SheetCancel => close_sheet(),
        H::SheetOk => sheet_ok(),
        H::SheetField => {
            let tf = a().f.body.clone();
            a().sheet.field.click(dw(), &tf, p, false);
            a().caret_at = unsafe { GetTickCount() };
        }
        H::ShowAll => {}
    }
    invalidate();
}
fn na_barra(p: Ponto) -> bool {
    !a().sheet.open && max_scroll() > 0.0 && p.x >= client_dip().0 - 14.0 && p.y > a().m.tool_h
}
fn rola_para(y: f32, suave: bool) {
    comum::liquido::rolar(y - a().scroll_s.target); // a luz do vidro gira um pouco ao rolar (add_scroll_energy)
    a().scroll_s.set_target(y, max_scroll(), a().scale, suave);
    unsafe {
        a().barra_ate = GetTickCount() + 900;
        SetTimer(a().hwnd, T_BARRA, 950, None);
    }
    invalidate();
}
fn side_rola_para(y: f32, suave: bool) {
    a().side_s.set_target(y, side_max_scroll(), a().scale, suave);
    invalidate();
}
fn ensure_side_visible(side_idx: usize) {
    if leo() || searching() {
        return;
    }
    let items = sidebar_items();
    let m = a().m;
    let mut y = m.account_y + account_h() + account_gap();
    let mut last_group = -100;
    for &(i, _) in a().side_visible.iter() {
        let it = &items[i];
        if last_group != -100 && it.group != last_group {
            y += side_gap();
        }
        last_group = it.group;
        if i == side_idx {
            let clip = sidebar_clip(m, client_dip().1);
            let cur = a().side_s.target;
            let top = y - cur;
            let bottom = top + m.side_row;
            if top < clip.top + 4.0 {
                side_rola_para(cur - (clip.top + 4.0 - top), true);
            } else if bottom > clip.bottom - 4.0 {
                side_rola_para(cur + (bottom - (clip.bottom - 4.0)), true);
            }
            return;
        }
        y += m.side_row;
    }
}
fn step_anims() -> bool {
    let now = std::time::Instant::now();
    let sc = a().scale;
    let mut more = a().scroll_s.step(now, max_scroll(), sc);
    if more {
        unsafe {
            a().barra_ate = GetTickCount() + 900;
            SetTimer(a().hwnd, T_BARRA, 950, None);
        }
    }
    more |= a().side_s.step(now, side_max_scroll(), sc);
    // chaves: cada linha tem a própria mola analítica; avança pelo tempo real desde o último passo
    let mut mais_chaves = false;
    {
        let mapa = &mut a().toggle_anim;
        mapa.retain(|_, (an, ultimo)| {
            let dt = now.duration_since(*ultimo).as_secs_f32().clamp(0.0, 0.1);
            *ultimo = now;
            let mexendo = an.step(dt);
            mais_chaves |= mexendo;
            mexendo
        });
    }
    more |= mais_chaves;
    more |= liq::mexendo();
    more
}
fn snap_anims() {
    a().scroll_s.snap(a().scroll_s.target.clamp(0.0, max_scroll()));
    a().side_s.snap(a().side_s.target.clamp(0.0, side_max_scroll()));
    a().toggle_anim.clear();
}
fn side_max_scroll() -> f32 {
    (a().side_h - (client_dip().1 - a().m.account_y)).max(0.0)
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
        let d = pt(p_.x as f32 / s, p_.y as f32 / s);
        if a().sheet.open {
            return LRESULT(HTCLIENT as isize);
        }
        let m = a().m;
        if leo() {
            // Leopard: a barra inteira arrasta, menos os botões, a busca e os três botões da janela
            if d.y >= m.tool_h || a().hits.iter().any(|hh| inr(&hh.r, d)) {
                return LRESULT(HTCLIENT as isize);
            }
            return LRESULT(HTCAPTION as isize);
        }
        let lights = faixa_x(d, 10.0, 76.0) && d.y < 40.0;
        let arrows = d.x >= m.side_w + 10.0 && d.x < m.side_w + 84.0 && d.y < m.tool_h;
        if !lights && !arrows && d.y < m.tool_h - 4.0 && (d.x >= m.side_w || d.y < m.search_y - 4.0) {
            return LRESULT(HTCAPTION as isize);
        }
    }
    LRESULT(HTCLIENT as isize)
}
fn apply_window_theme() {
    let tahoe = a().tahoe;
    let gg = golden();
    let lo = leo();
    a().m = M {
        side_w: if lo {
            0.0 // Leopard: as Preferências do Sistema não têm barra lateral (Mostrar Todos)
        } else if tahoe {
            if gg {
                231.0
            } else {
                247.0
            }
        } else if leo_theme() {
            215.0
        } else {
            216.0 // Sequoia: medido numa captura 2x (o conteúdo começa em 216)
        },
        tool_h: if lo { 56.0 } else { 52.0 },
        side_row: if tahoe { 32.0 } else { 28.0 },
        row_h: if tahoe {
            if gg {
                37.5
            } else {
                42.0
            }
        } else {
            38.0
        },
        search_y: if gg { 62.0 } else { 52.0 },
        account_y: if gg { 96.0 } else { 90.0 },
    };
    let h = a().hwnd;
    if h.0.is_null() {
        return;
    }
    unsafe {
        let dm = BOOL::from(a().dark);
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &dm as *const _ as *const c_void, 4);
        let com_gfx = GFX.get().is_some();
        if com_gfx && tahoe {
            // Tahoe: cantos de 26 pt com o vidro da Composição
            comum::tahoe::frame(h, true);
            comum::tahoe::size(h, a().dark, reduzir());
            if let Some(sh) = SOMBRA.get().as_mut() {
                sh.set_radius(comum::tahoe::window_r(gg));
            }
            return;
        }
        if com_gfx {
            comum::tahoe::frame(h, false);
            if let Some(sh) = SOMBRA.get().as_mut() {
                sh.set_radius(0.0);
            }
        }
        let s1 = s1_theme();
        let border = if s1 { app2d::colorref(0, 0, 0) } else if a().dark { app2d::colorref(88, 88, 92) } else { app2d::colorref(196, 196, 200) };
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &border as *const _ as *const c_void, 4);
        // issue #235: sem a cor de destaque do Windows no topo da barra lateral (ver o mesmo trecho no Finder)
        let sem_barra = 0xFFFF_FFFEu32; // DWMWA_COLOR_NONE
        if DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(35), &sem_barra as *const _ as *const c_void, 4).is_err() {
            let lateral = if a().dark { app2d::colorref(0x2D, 0x2D, 0x2F) } else { app2d::colorref(0xE9, 0xE9, 0xEA) };
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(35), &lateral as *const _ as *const c_void, 4);
        }
        let corner: u32 = if s1 { 1 } else { 2 }; // DWMWCP_ROUND (System 1: DONOTROUND)
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        if com_gfx {
            let backdrop = if s1 { 1i32 } else { 3i32 }; // DWMSBT_TRANSIENTWINDOW: acrílico do sistema na barra lateral (System 1: nenhum)
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(38), &backdrop as *const _ as *const c_void, 4);
        }
    }
    if !comum::squircle::win11() {
        // Windows 10: sem o quadro do DWM quando a janela desenha os próprios cantos (senão ele pinta o retângulo inteiro
        // por trás dos cantos transparentes); a sombra própria acompanha o raio
        let w10 = cantos_win10();
        let p = if w10 { DWMNCRP_DISABLED } else { DWMNCRP_USEWINDOWSTYLE };
        unsafe {
            let _ = DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY, &p as *const _ as *const c_void, 4);
        }
        if let Some(sh) = SOMBRA.get().as_mut() {
            sh.set_radius(if w10 { 10.0 } else { 0.0 });
        }
    }
}
/// Windows 10 no Sequoia: o DWMWCP_ROUND acima só existe no Windows 11 e a janela ficava com cantos retos. Com a
/// Composição (swap chain com transparência) ela mesma recorta o conteúdo no canto contínuo de 10 pt, com borda
/// suavizada, e desenha o contorno do Mac (tahoe::sequoia_rim), como o Tahoe já fazia. No Windows 11 nada muda.
fn cantos_win10() -> bool {
    !comum::squircle::win11() && !a().tahoe && GFX.get().is_some() && !leo() && !modo_foto()
}
/// Renomear um app (pedido no Discord, 24/11/2026): o Dock e o Launchpad abrem os Ajustes com
/// --pagina="renomear:<nome atual>|<chave>|<chave>...". O nome novo vai para %APPDATA%\Shell\nomes-apps.txt
fn pedido_renomear(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("renomear:") else { return false };
    let p: Vec<String> = rest.split('|').map(|s| s.to_string()).collect();
    if p.len() < 2 {
        return true;
    }
    let atual = p[0].clone();
    let chaves: Vec<String> = p[1..].to_vec();
    select_side_id("dock");
    ask_text(&format!("{} {}{}{}", tr("Renomear"), tr("“"), atual, tr("”")), &tr("O nome novo aparece no Dock, no Launchpad e na barra de menus. Deixe vazio para voltar ao nome original."), "Renomear", false, Rc::new(move |novo: String| {
        if modo_foto() {
            return;
        }
        let novo = novo.replace(['\t', '\r', '\n'], " ").trim().to_string();
        let f = data_path("nomes-apps.txt");
        let mut linhas: Vec<String> = app2d::read_lines(&f)
            .into_iter()
            .filter(|s| match s.split_once('\t') {
                Some((k, _)) => !chaves.iter().any(|c| c.eq_ignore_ascii_case(k)),
                None => false,
            })
            .collect();
        if !novo.is_empty() {
            for k in &chaves {
                linhas.push(format!("{k}\t{novo}"));
            }
        }
        app2d::write_lines(&f, &linhas);
        if let Some(sh) = find_window("ShellMensagens") {
            unsafe {
                let _ = PostMessageW(sh, reg_msg("ShellIconeMudou"), WPARAM(0), LPARAM(0)); // o Dock e o Launchpad redesenham já
            }
        }
    }), &atual);
    true
}
fn reload_theme() -> bool {
    let t = tahoe_on();
    if t != a().tahoe {
        a().tahoe = t;
        a().dark = read_dark();
        apply_window_theme();
        return true;
    }
    false
}

// Posição e tamanho da janela entre uma abertura e outra (issue #236): %APPDATA%\Shell\ajustes-janela.txt com
// "x y largura altura" em px (o mesmo arquivo do C++). Fora do ajustes.txt de propósito: o Shell relê tudo a cada gravação.
fn janela_arq() -> Option<String> {
    std::env::var("APPDATA").ok().map(|a| format!("{a}\\Shell\\ajustes-janela.txt"))
}
fn guarda_janela(h: HWND) {
    unsafe {
        if h.0.is_null() || IsZoomed(h).as_bool() || IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() || modo_foto() {
            return;
        }
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() {
            return;
        }
        if let Some(f) = janela_arq() {
            let _ = std::fs::write(f, format!("{} {} {} {}\n", r.left, r.top, r.right - r.left, r.bottom - r.top));
        }
    }
}
/// a guardada, se ainda cabe num monitor (o monitor pode ter saído) e não é menor que o mínimo
fn le_janela(sc: f32) -> Option<(i32, i32, i32, i32)> {
    let t = std::fs::read_to_string(janela_arq()?).ok()?;
    let v: Vec<i32> = t.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if v.len() != 4 || v[2] < (680.0 * sc) as i32 || v[3] < (420.0 * sc) as i32 {
        return None;
    }
    let r = RECT { left: v[0], top: v[1], right: v[0] + v[2], bottom: v[1] + v[3] };
    unsafe {
        let mon = MonitorFromRect(&r, MONITOR_DEFAULTTONULL);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if mon.0.is_null() || !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return None;
        }
        let w = mi.rcWork;
        let iw = r.right.min(w.right) - r.left.max(w.left);
        let ih = r.bottom.min(w.bottom) - r.top.max(w.top);
        if iw < 200 || ih < 100 {
            return None; // quase toda fora da tela
        }
        Some((v[0], v[1].max(w.top), v[2].min(w.right - w.left), v[3].min(w.bottom - w.top)))
    }
}

extern "system" fn wnd_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if A.get().is_none() || a().hwnd.0.is_null() {
            return DefWindowProcW(h, m, w_, l);
        }
        let s = a().scale;
        let pcli = || pt(get_x_lparam(l) as f32 / s, get_y_lparam(l) as f32 / s);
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
            WM_NCLBUTTONDBLCLK if w_.0 == HTCAPTION as usize => {
                ampliacao::alternar(h);
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(l.0 as *mut MINMAXINFO);
                mm.ptMinTrackSize = POINT { x: (680.0 * s) as i32, y: (420.0 * s) as i32 };
                return LRESULT(0);
            }
            WM_SIZE => {
                if let Some(g) = GFX.get().as_mut() {
                    if w_.0 != SIZE_MINIMIZED as usize {
                        g.resize(loword(l.0 as usize), hiword(l.0 as usize));
                        if a().tahoe {
                            comum::tahoe::size(h, a().dark, reduzir());
                        }
                    }
                }
                if let Some(r) = &a().hrt {
                    let _ = r.Resize(&D2D_SIZE_U { width: loword(l.0 as usize), height: hiword(l.0 as usize) });
                }
                a().scroll_s.clamp_to(max_scroll());
                a().side_s.clamp_to(side_max_scroll());
                invalidate();
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                a().scale = hiword(w_.0) as f32 / 96.0;
                a().rt = None;
                a().hrt = None;
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                return LRESULT(0);
            }
            WM_ACTIVATE => {
                a().win_active = loword(w_.0) != WA_INACTIVE;
                if a().win_active && a().page.refresh_when_idle.is_some() && a().drag.0 < 0 {
                    show_page();
                }
                if let Some(sh) = SOMBRA.get().as_mut() {
                    sh.set_active(a().win_active);
                    sh.update();
                }
                invalidate();
            }
            WM_WINDOWPOSCHANGED => {
                sombra_update();
                return DefWindowProcW(h, m, w_, l); // WM_SIZE e WM_MOVE (sem isso, maximizada, o desenho ficava do tamanho antigo no canto)
            }
            WM_SETTINGCHANGE => {
                if a().page.refresh_when_idle.is_some() {
                    invalidate();
                }
                if l.0 != 0 && PCWSTR(l.0 as *const u16).to_string().is_ok_and(|area| area.eq_ignore_ascii_case("ImmersiveColorSet")) {
                    a().dark = read_dark();
                    apply_window_theme();
                    invalidate();
                }
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                a().shown_fp = a().pending_fp.take();
                let more = if IsIconic(h).as_bool() {
                    snap_anims();
                    false
                } else {
                    step_anims()
                };
                paint();
                let _ = EndPaint(h, &ps);
                if more {
                    invalidate();
                }
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_MOUSEMOVE => {
                let p = pcli();
                let lbtn = w_.0 & 1 != 0;
                if a().drag.0 >= 0 && lbtn {
                    liq::PONTEIRO.with(|x| x.set(p.x));
                    let (g_, r_, tr_) = a().drag;
                    slider_to(&hit(H::Slider, tr_, g_, r_), p.x);
                    return LRESULT(0);
                }
                if a().barra_pega >= 0.0 {
                    if !lbtn {
                        a().barra_pega = -1.0;
                        let _ = ReleaseCapture();
                        invalidate();
                        return LRESULT(0);
                    }
                    let max_s = max_scroll();
                    let (top, hh, _, bh) = barra_geo(max_s);
                    if hh > bh {
                        rola_para((p.y - a().barra_pega - top) / (hh - bh) * max_s, false);
                    }
                    return LRESULT(0);
                }
                let nb = na_barra(p);
                if nb != a().barra_hover {
                    a().barra_hover = nb;
                    invalidate();
                }
                let hl = faixa_x(p, 10.0, 84.0) && p.y < 40.0;
                ampliacao::verde(h, hl && faixa_x(p, 58.0, 81.0));
                if hl != a().hover_lights {
                    a().hover_lights = hl;
                    invalidate();
                }
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                let ht = hit_at(p);
                SetCursor(LoadCursorW(None, if ht.map(|x| x.kind == H::Search).unwrap_or(false) { IDC_IBEAM } else { IDC_ARROW }).unwrap_or_default());
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                ampliacao::verde(h, false);
                if a().hover_lights || a().barra_hover {
                    a().hover_lights = false;
                    a().barra_hover = false;
                    invalidate();
                }
                return LRESULT(0);
            }
            WM_SETCURSOR if loword(l.0 as usize) == HTCLIENT => return LRESULT(1),
            WM_LBUTTONDOWN => {
                let _ = SetFocus(h);
                let p = pcli();
                if na_barra(p) {
                    let max_s = max_scroll();
                    let (_, _, by, bh) = barra_geo(max_s);
                    if p.y >= by && p.y <= by + bh {
                        a().barra_pega = p.y - by;
                        SetCapture(h);
                        invalidate();
                    } else {
                        let tela = client_dip().1 - a().m.tool_h - 40.0;
                        rola_para(a().scroll_s.target + if p.y < by { -tela } else { tela }, true); // o trilho: uma tela
                    }
                    return LRESULT(0);
                }
                liq::PONTEIRO.with(|x| x.set(p.x));
                if let Some(ht) = hit_at(p).filter(|ht| ht.kind == H::Toggle) {
                    liq::SEGURADO.with(|s| *s.borrow_mut() = Some(row_key(ht.a as usize, ht.b as usize)));
                }
                click(p);
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if liq::SEGURADO.with(|s| s.borrow_mut().take()).is_some() {
                    invalidate();
                }
                if a().barra_pega >= 0.0 {
                    a().barra_pega = -1.0;
                    let _ = ReleaseCapture();
                    invalidate();
                    return LRESULT(0);
                }
                if a().drag.0 >= 0 {
                    if a().slider_preview.is_some() {
                        let (group, row, track) = a().drag;
                        slider_to(&hit(H::Slider, track, group, row), pcli().x);
                    }
                    finish_slider(true);
                    show_page();
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE if a().drag.0 >= 0 => {
                finish_slider(false);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let p_ = app2d::screen_to_client(h, l);
                let raw_delta = app2d::wheel_delta(w_);
                let delta_i = raw_delta.round() as i32;
                let notched = delta_i.abs() >= 120 && delta_i % 120 == 0;
                let linhas = {
                    let mut n = 3u32;
                    let _ = SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some(&mut n as *mut u32 as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                    if n == u32::MAX {
                        ((client_dip().1 - a().m.tool_h - 40.0) / 40.0).max(1.0)
                    } else if n == 0 || n > 20 {
                        3.0
                    } else {
                        n as f32
                    }
                };
                let d = -raw_delta / 120.0 * linhas * 40.0;
                if (p_.x as f32 / s) < a().m.side_w {
                    if notched {
                        side_rola_para(a().side_s.target + d, true);
                    } else {
                        a().side_s.scroll_direct(d, side_max_scroll());
                        invalidate();
                    }
                } else if notched {
                    rola_para(a().scroll_s.target + d, true);
                } else {
                    a().scroll_s.scroll_direct(d, max_scroll());
                    a().barra_ate = GetTickCount() + 900;
                    SetTimer(h, T_BARRA, 950, None);
                    invalidate();
                }
                return LRESULT(0);
            }
            WM_TIMER => {
                match w_.0 {
                    T_SLIDE => flush_slide(),
                    T_BUSCA => {
                        if !avancar_indice_busca() {
                            let _ = KillTimer(h, T_BUSCA);
                            a().timer_busca = false;
                        }
                    }
                    T_BARRA => {
                        let _ = KillTimer(h, T_BARRA);
                        invalidate(); // o indicador de rolagem some
                    }
                    T_FRENTE => {
                        // já à mostra: para a frente de verdade
                        let _ = KillTimer(h, T_FRENTE);
                        if GetForegroundWindow() != h {
                            let _ = SetForegroundWindow(h);
                        }
                        let _ = BringWindowToTop(h);
                    }
                    T_REFRESH => {
                        let settings_changed = load_settings();
                        let theme_changed = reload_theme();
                        if theme_changed {
                            invalidate();
                        }
                        let scrolling = a().scroll_s.is_animating() || a().side_s.is_animating();
                        if !scrolling && !a().sheet.open && a().drag.0 < 0 && !ctxmenu::is_open() {
                            let d = read_dark();
                            let dark_changed = d != a().dark;
                            if dark_changed {
                                a().dark = d;
                                apply_window_theme();
                            }
                            // Armazenamento (!41) e as páginas com refresh_when_idle (!44) não se refazem a cada tique
                            let storage_page = storage::is_page(&a().page.title);
                            let changed = settings_changed || theme_changed || dark_changed;
                            if a().page.needs_rebuild(changed, storage_page) {
                                show_page();
                                // Repaint only when what the page shows has changed.
                                let fp = a().page.fingerprint();
                                if changed || fp.is_none() || fp != a().shown_fp {
                                    invalidate();
                                    a().pending_fp = fp;
                                }
                            } else if storage::sense_changed(&a().page.title) {
                                invalidate();
                            }
                        }
                    }
                    T_CARET => {
                        if !a().search_focus && !a().sheet.open {
                            let _ = KillTimer(h, T_CARET);
                        }
                        invalidate();
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_KEYDOWN => {
                let k = w_.0 as u16;
                let v = VIRTUAL_KEY(k);
                let (shift, ctrl) = (app2d::key_down(VK_SHIFT.0), app2d::key_down(VK_CONTROL.0));
                if a().sheet.open {
                    if v == VK_ESCAPE {
                        close_sheet();
                    } else if v == VK_RETURN {
                        sheet_ok();
                    } else if a().sheet.field.on_key(k, shift, ctrl) {
                        a().caret_at = GetTickCount();
                        invalidate();
                    }
                    return LRESULT(0);
                }
                if ctrl && k == 0x46 {
                    a().search_focus = true;
                    agendar_indice_busca();
                    let n = a().search.text.len() as i32;
                    a().search.select(0, n);
                    SetTimer(h, T_CARET, 530, None);
                    invalidate();
                    return LRESULT(0);
                }
                if ctrl && k == 0x57 {
                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                    return LRESULT(0);
                }
                if ctrl && v == VK_OEM_4 {
                    go(-1);
                    return LRESULT(0);
                }
                if ctrl && v == VK_OEM_6 {
                    go(1);
                    return LRESULT(0);
                }
                if a().search_focus {
                    if v == VK_ESCAPE {
                        a().search.set_text("", false);
                        a().search_focus = false;
                        update_side_visible();
                        invalidate();
                        return LRESULT(0);
                    }
                    if v == VK_RETURN {
                        if !a().side_visible.is_empty() {
                            abrir_resultado_busca(Rc::clone(&a().side_visible), 0);
                        }
                        return LRESULT(0);
                    }
                    if a().search.on_key(k, shift, ctrl) {
                        a().caret_at = GetTickCount();
                        update_side_visible();
                        invalidate();
                    }
                    return LRESULT(0);
                }
                if [VK_NEXT, VK_PRIOR, VK_HOME, VK_END, VK_SPACE].contains(&v) {
                    // rola o conteúdo
                    let tela = client_dip().1 - a().m.tool_h - 40.0;
                    let y = if v == VK_HOME {
                        0.0
                    } else if v == VK_END {
                        max_scroll()
                    } else {
                        a().scroll_s.target + if v == VK_PRIOR || (v == VK_SPACE && shift) { -tela } else { tela }
                    };
                    rola_para(y, true);
                    return LRESULT(0);
                }
                if v == VK_UP || v == VK_DOWN {
                    // anda pela barra lateral
                    let vis = a().side_visible.clone();
                    let pos = match vis.iter().position(|(i, r)| resultado_selecionado(*i, r.as_ref())) {
                        None => 0,
                        Some(p) => p as i32 + if v == VK_DOWN { 1 } else { -1 },
                    };
                    if pos >= 0 && (pos as usize) < vis.len() {
                        let target_side = vis[pos as usize].0;
                        abrir_resultado_busca(vis, pos as usize);
                        ensure_side_visible(target_side);
                    }
                }
                return LRESULT(0);
            }
            WM_CHAR => {
                let ch = w_.0 as u16;
                if ch < 32 {
                    return LRESULT(0);
                }
                if a().sheet.open {
                    a().sheet.field.on_char(ch);
                    a().caret_at = GetTickCount();
                    invalidate();
                    return LRESULT(0);
                }
                if !a().search_focus {
                    // digitar vai para a busca, como no Mac
                    a().search_focus = true;
                    SetTimer(h, T_CARET, 530, None);
                }
                a().search.on_char(ch);
                a().caret_at = GetTickCount();
                update_side_visible();
                invalidate();
                return LRESULT(0);
            }
            WM_COPYDATA => {
                // outra instância pediu uma página
                let cd = &*(l.0 as *const COPYDATASTRUCT);
                if cd.dwData == 0x414A5354 && cd.cbData > 0 {
                    let id = String::from_utf16_lossy(std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2));
                    let i = sidebar_index_for(&id);
                    if pedido_renomear(&id) {
                    } else if w_mapa::abrir(&id) {
                    } else if id == "armazenamento" {
                        select_side_id("geral");
                        storage::open();
                    } else if i >= 0 {
                        select_side(i as usize);
                    } else if id == "atualizacao" {
                        select_side_id("geral");
                        open_update_page();
                    }
                }
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h); // já aberta: para a frente
                let _ = BringWindowToTop(h);
                return LRESULT(1);
            }
            WM_APP_REBUILD => {
                load_settings();
                reload_theme(); // Tema trocado aqui mesmo
                if searching() {
                    update_side_visible();
                }
                if a().drag.0 < 0 && !ctxmenu::is_open() {
                    show_page();
                }
                invalidate();
                return LRESULT(0);
            }
            WM_APP_AJUSTES_LIDOS => {
                // o ajustes.txt mudou (o Shell ou outro app gravou): como o WM_APP_REBUILD, sem reler nada aqui
                if aplicar_lidos() {
                    reload_theme();
                    let d = read_dark();
                    if d != a().dark {
                        a().dark = d;
                        apply_window_theme();
                    }
                    if searching() {
                        update_side_visible();
                    }
                    if a().drag.0 < 0 && !ctxmenu::is_open() && !a().sheet.open {
                        show_page();
                    }
                    invalidate();
                }
                return LRESULT(0);
            }
            WM_APP_NA_INTERFACE => {
                let f = Box::from_raw(l.0 as *mut Box<dyn FnOnce() + Send>);
                f();
                return LRESULT(0);
            }
            WM_APP_BITMAP => {
                let res = Box::from_raw(l.0 as *mut BmpResult);
                BMP_PENDING.lock().unwrap().get_or_insert_with(HashSet::new).remove(&res.key);
                BMP_PX.lock().unwrap().get_or_insert_with(HashMap::new).insert(res.key.clone(), res.px);
                invalidate();
                return LRESULT(0);
            }
            WM_EXITSIZEMOVE => guarda_janela(h),
            WM_CLOSE => {
                guarda_janela(h);
                flush_slide();
                flush_settings_writes();
                let _ = DestroyWindow(h);
                return LRESULT(0);
            }
            WM_DESTROY => {
                if let Some(sh) = SOMBRA.get().as_mut() {
                    sh.destroy();
                }
                PostQuitMessage(0);
                return LRESULT(0);
            }
        // tema trocado nos Ajustes (comum::tema::avisar)
            _ if comum::tema::mudou(m) => {
                reload_theme();
                invalidate();
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

/// modo foto: cada página num PNG (2x), sem janela à mostra e sem gravar nada
fn foto(pasta: &str, so: Option<String>) {
    let _ = std::fs::create_dir_all(pasta);
    let (w_, h) = a().foto.unwrap();
    let ids: Vec<(i32, String)> = match &so {
        Some(id) if id == "armazenamento" => Vec::new(),
        Some(id) => vec![(sidebar_index_for(id), id.clone())],
        None => sidebar_items().iter().enumerate().map(|(i, it)| (i as i32, it.id.clone())).collect(),
    };
    let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap() };
    let shot = |nome: &str| -> Result<()> {
        unsafe {
            let bmp = wic.CreateBitmap((w_ * 2.0) as u32, (h * 2.0) as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 192.0, dpiY: 192.0, ..Default::default() };
            let rt: ID2D1RenderTarget = d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            a().rt = Some(rt.clone());
            *BMP_D2D.get() = None;
            // duas passadas: a primeira mede a página (content_h) e carrega as imagens
            for _ in 0..2 {
                rt.BeginDraw();
                rt.Clear(Some(&col(1.0, 1.0, 1.0, 1.0)));
                render(&rt);
                rt.EndDraw(None, None)?;
            }
            app2d::salvar_png(&bmp, &format!("{pasta}\\{nome}.png"))
        }
    };
    let rolar = std::env::args().any(|x| x == "--rolar");
    for (n, (i, id)) in ids.iter().enumerate() {
        if *i < 0 {
            println!("{id}: página não existe");
            continue;
        }
        a().leo_all = false;
        a().hist = vec![Entry { side: *i, stack: Vec::new() }];
        a().hist_at = 0;
        a().scroll_s.snap(0.0);
        show_page();
        if so.is_some() {
            w_mapa::abre_sub(id);
        }
        let nome = format!("{:02}-{id}", n + 1);
        println!("{nome}: {:?}", shot(&nome));
        if rolar {
            // a página rolada até o fim (o que não coube na primeira foto)
            let ms = max_scroll();
            if ms > 0.0 {
                a().scroll_s.snap(ms);
                println!("{nome}-fim: {:?}", shot(&format!("{nome}-fim")));
            }
        }
    }
    if so.is_none() && leo() {
        a().leo_all = true;
        a().scroll_s.snap(0.0);
        println!("00-mostrar-todos: {:?}", shot("00-mostrar-todos"));
    }
    if so.as_deref() == Some("armazenamento") {
        a().hist = vec![Entry { side: sidebar_index_for("geral"), stack: Vec::new() }];
        a().hist_at = 0;
        a().leo_all = false;
        storage::capture_pages(|name| {
            println!("{name}: {:?}", shot(name));
            if rolar {
                let end = max_scroll();
                if end > 0.0 {
                    a().scroll_s.snap(end);
                    println!("{name}-fim: {:?}", shot(&format!("{name}-fim")));
                }
            }
        });
    }
    // a folha de senha do Wi-Fi e as subpáginas de Geral
    if so.is_none() {
        a().hist = vec![Entry { side: sidebar_index_for("geral"), stack: Vec::new() }];
        a().hist_at = 0;
        a().leo_all = false;
        show_page();
        for (t, f) in [("Sobre", sobre as fn() -> Page), ("Atualização de Software", atualizacao), ("Transparência e Efeitos", paginas2::transparencia_efeitos)] {
            push(t, Rc::new(f));
            println!("sub {t}: {:?}", shot(&format!("sub-{}", t.split(' ').next().unwrap().to_lowercase())));
        }
        ask_text(&format!("{}Casa{}", tr("A rede Wi\u{2011}Fi “"), tr("” requer uma senha.")), "", "Conectar", true, Rc::new(|_| {}), "segredo");
        println!("folha: {:?}", shot("folha-senha"));
        close_sheet();
    }
}

/// issue #508: o Ajustes fechava sem deixar rastro (panic = "abort"): o lugar do pânico vai para bin\ajustes-panico.log
fn instala_panico() {
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
        let pilha = std::backtrace::Backtrace::force_capture();
        let versao = std::env::current_exe().ok().and_then(|e| std::fs::read_to_string(e.with_file_name("versao.txt")).ok()).unwrap_or_default();
        let base = unsafe { comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map(|m| m.0 as usize).unwrap_or(0) };
        let txt = format!(
            "=== {:04}-{:02}-{:02} {:02}:{:02}:{:02} pânico no Ajustes\n{info}\nversão: {}\nbase do WacOSSettings.exe: {base:#x}\n{pilha}\n\n",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, versao.trim().replace('\n', " / ")
        );
        if let Ok(exe) = std::env::current_exe() {
            let p = exe.with_file_name("ajustes-panico.log");
            if std::fs::metadata(&p).map(|m| m.len() > 1024 * 1024).unwrap_or(false) {
                let _ = std::fs::remove_file(&p);
            }
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
                let _ = f.write_all(txt.as_bytes());
            }
        }
    }));
}
fn main() {
    instala_panico();
    comum::tahoe::texto_cinza(true); // a barra Tahoe do Ajustes com o mesmo texto do resto da janela (GitHub #146)
    let args: Vec<String> = std::env::args().collect();
    if let Some(out) = args.iter().find_map(|x| x.strip_prefix("--teste-ajustes=")) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        std::process::exit(w_teste::rodar(out));
    }
    let foto_dir = args.iter().position(|x| x == "--foto").and_then(|i| args.get(i + 1).cloned());
    let new_window = args.iter().any(|arg| arg == "--nova-janela");
    FOTO.store(foto_dir.is_some(), Ordering::Relaxed);
    let page = args.iter().skip(1).find_map(|a_| a_.strip_prefix("--pagina=").map(|s| s.to_string()).or_else(|| if a_.starts_with("ms-settings:") { Some(a_.clone()) } else { None })).unwrap_or_default();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // uma janela só: se já está aberta, só leva para a página pedida
        if foto_dir.is_none() && !new_window {
            if let Some(other) = find_window("AjustesJanela") {
                let pw: Vec<u16> = page.encode_utf16().collect();
                let cd = COPYDATASTRUCT { dwData: 0x414A5354, cbData: (pw.len() * 2) as u32, lpData: pw.as_ptr() as *mut c_void };
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let mut r = 0usize;
                SendMessageTimeoutW(other, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut r));
                return;
            }
        }
    }
    if !app2d::init() {
        std::process::exit(1);
    }
    *SETTINGS_PATH.get() = data_path("ajustes.txt").to_string_lossy().to_string();
    // a foto lê os ajustes de verdade uma vez e depois só mexe na cópia da memória
    if let Ok(m) = ajustes::ler(std::path::Path::new(SETTINGS_PATH.get().as_str())) {
        *SETTINGS.get() = m;
    }
    if foto_dir.is_some() {
        if let Some(t) = args.iter().find_map(|x| x.strip_prefix("--tema=")) {
            let (lg, gg, leo_) = match t {
                "golden" => ("1", "1", "0"),
                "tahoe" => ("1", "0", "0"),
                "leopard" => ("0", "0", "1"),
                _ => ("0", "0", "0"),
            };
            let s = SETTINGS.get();
            s.insert("liquid_glass".into(), lg.into());
            s.insert("golden_gate".into(), gg.into());
            s.insert("leopard".into(), leo_.into());
            s.insert("system1".into(), if t == "system1" { "1" } else { "0" }.into());
            // os botões da janela (semaforo) leem o tema do arquivo: na foto ele fica fixo na memória também
            semaforo::forcar(semaforo::Estado { liquid: lg == "1", aqua: lg == "1" && gg == "1", leopard: leo_ == "1", system1: t == "system1", ..Default::default() });
        }
        // --ajuste=chave=valor (pode repetir): a foto com um ajuste trocado, só na memória
        for (k, v) in args.iter().filter_map(|x| x.strip_prefix("--ajuste=")?.split_once('=')) {
            SETTINGS.get().insert(k.into(), v.into());
        }
        let esc = args.iter().any(|x| x == "--escuro");
        FOTO_ESCURO.store(esc, Ordering::Relaxed);
        SETTINGS.get().insert("tema".into(), if esc { "escuro".into() } else { "claro".into() });
    }
    let tahoe = tahoe_on();
    let fonts = create_formats();
    let gg0 = tahoe && setting("golden_gate", "0") == "1";
    let foto_size = if gg0 {
        (740.0, 690.0)
    } else if tahoe {
        (801.0, 625.0)
    } else {
        (715.0, 640.0)
    };
    *A.get() = Some(App {
        hwnd: HWND::default(),
        rt: None,
        hrt: None,
        scale: 1.0,
        dark: false,
        win_active: true,
        hover_lights: false,
        tahoe,
        leo_all: true,
        m: M { side_w: 215.0, tool_h: 52.0, side_row: 28.0, row_h: 38.0, search_y: 52.0, account_y: 90.0 },
        f: fonts,
        hist: Vec::new(),
        hist_at: -1,
        page: Rc::new(Page::default()),
        scroll_s: ScrollSpring::default(),
        content_h: 0.0,
        side_s: ScrollSpring::default(),
        side_h: 0.0,
        search: TextField::default(),
        search_focus: false,
        caret_at: 0,
        sheet: Sheet::default(),
        hits: Vec::new(),
        drag: (-1, -1, rf(0.0, 0.0, 0.0, 0.0)),
        slider_preview: None,
        toggle_anim: HashMap::new(),
        side_visible: Rc::from([]),
        side_desenhada: Rc::from([]),
        timer_busca: false,
        busca_controles: false,
        search_query: String::new(),
        foco_busca: None,
        barra_ate: 0,
        barra_hover: false,
        barra_pega: -1.0,
        tile_bare: false,
        foto: foto_dir.as_ref().map(|_| foto_size),
        shown_fp: None,
        pending_fp: None,
    });
    a().dark = read_dark();
    if let Some(l) = SETTINGS.get().get("idioma").cloned() {
        idioma::set(idioma::from_code(&l));
    }
    // --foto --idioma=<código>: a foto noutra língua (só na memória, o ajustes.txt fica como está)
    if foto_dir.is_some() {
        if let Some(l) = args.iter().find_map(|x| x.strip_prefix("--idioma=")) {
            idioma::set(idioma::from_code(l));
        }
    }
    apply_window_theme();
    update_side_visible();
    let start = {
        let s = sidebar_index_for(&if page.is_empty() { setting("ajustes_pagina", "geral") } else { page.clone() });
        if s < 0 {
            sidebar_index_for("geral")
        } else {
            s
        }
    };
    a().hist.push(Entry { side: start.max(0), stack: Vec::new() });
    a().hist_at = 0;
    show_page();
    a().leo_all = page.is_empty(); // Leopard: abre no Mostrar Todos, a não ser que tenham pedido um painel
    if let Some(dir) = foto_dir {
        let so = if page.is_empty() { None } else { Some(page.clone()) };
        let faltando = args.iter().find_map(|x| x.strip_prefix("--textos-faltando=")).map(|s| s.to_string());
        if faltando.is_some() {
            *FALTANDO.get() = Some(Default::default());
        }
        foto(&dir, so);
        if let (Some(arq), Some(set)) = (faltando, FALTANDO.get().take()) {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(arq) {
                for s in set {
                    let _ = writeln!(f, "{}\t{}", page, s.replace('\n', " / "));
                }
            }
        }
        return;
    }
    if page == "atualizacao" {
        open_update_page();
    } else if !page.is_empty() {
        w_mapa::abre_sub(&page); // ms-settings:... e ids como "apps": a subpágina equivalente
    }
    pedido_renomear(&page);
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class = if new_window { w!("AjustesJanelaAvulsa") } else { w!("AjustesJanela") };
        let wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wnd_proc), hInstance: hi, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), hIcon: LoadIconW(hi, PCWSTR(1 as *const u16)).unwrap_or_default(), lpszClassName: class, ..Default::default() };
        RegisterClassExW(&wc);
        // 715 x 640 pt (Tahoe 801 × 625; macOS 27 740 × 690), centralizada na área de trabalho
        let dpi = GetDpiForSystem() as f32;
        let sc = dpi / 96.0;
        let mut wa = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut RECT as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let ww = (foto_size.0 * sc) as i32;
        let wh = (foto_size.1.min((wa.bottom - wa.top) as f32 / sc - 60.0) * sc) as i32;
        let wx = wa.left + (wa.right - wa.left - ww) / 2;
        let wy = (wa.top + (wa.bottom - wa.top - wh) / 2 - (20.0 * sc) as i32).max(wa.top);
        // como estava ao fechar (issue #236); a foto sempre no tamanho padrão
        let (wx, wy, ww, wh) = if modo_foto() { None } else { le_janela(sc) }.unwrap_or((wx, wy, ww, wh));
        let titulo = wz(&tr_pick("Ajustes do Sistema", "System Settings"));
        // sem bitmap de redirecionamento: o desenho vai pela Composição (como no C++)
        let Ok(h) = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, class, pc(&titulo), WS_OVERLAPPEDWINDOW, wx, wy, ww, wh, None, None, hi, None) else { std::process::exit(1) };
        match comum::tahoe::Gfx::init(h) {
            Some(g) => *GFX.get() = Some(g),
            None => {
                MessageBoxW(None, &HSTRING::from(tr("Não foi possível iniciar o Direct2D.")), &HSTRING::from(tr("Ajustes do Sistema")), MB_ICONERROR);
                std::process::exit(1);
            }
        }
        *SOMBRA.get() = Some(comum::tahoe::Shadow::create(h));
        a().hwnd = h;
        HWND_ATOM.store(h.0 as isize, Ordering::Relaxed);
        if page == "armazenamento" {
            storage::open();
        }
        app2d::s().wnd = h;
        ampliacao::janela_com_cantos(h);
        a().scale = GetDpiForWindow(h) as f32 / 96.0;
        let mg = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(h, &mg);
        apply_window_theme();
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        ampliacao::revelar(h);
        SetTimer(h, T_REFRESH, 2500, None);
        SetTimer(h, T_FRENTE, 350, None);
        sentinela::log_linha(&format!("Ajustes aberto (versão {})", env!("CARGO_PKG_VERSION")));
        sentinela::start(h);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            sentinela::ULTIMA_MSG.store(msg.message, Ordering::Relaxed);
            sentinela::ULTIMA_JANELA.store(msg.hwnd.0 as isize, Ordering::Relaxed);
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        flush_slide();
        flush_settings_writes();
    }
}

#[cfg(test)]
mod settings_icon_tests {
    use super::*;

    #[test]
    fn matches_sidebar_ids_before_page_symbols() {
        let icons = HashMap::from([
            ("geral".into(), "general.png".into()),
            ("sym-gearshape.fill".into(), "gear.png".into()),
            ("sym-gear.badge".into(), "update.png".into()),
        ]);
        assert_eq!(icon_path(&icons, "geral", "gearshape.fill").unwrap(), "general.png");
        assert_eq!(icon_path(&icons, "", &symbol_for("Atualização de Software")).unwrap(), "update.png");
        assert!(icon_path(&icons, "ilha", "menubar.dock.rectangle").is_none());
    }

    #[test]
    fn both_png_margins_fill_the_same_tile_without_the_shadow() {
        for (x, y, width) in [(7, 8, 114), (12, 12, 104)] {
            let mut pixels = vec![0; 128 * 128 * 4];
            for row in y..y + width {
                for col in x..x + width {
                    pixels[(row * 128 + col) * 4 + 3] = 255;
                }
            }
            pixels[3] = 27;
            let crop = icon_bounds(128, &pixels).unwrap();
            assert_eq!((crop.X, crop.Y, crop.Width, crop.Height), (x as i32, y as i32, width as i32, width as i32));
        }
    }

    #[test]
    fn empty_files_fall_back_to_visible_dark_symbols() {
        assert!(icon_bounds(128, &[]).is_none());
        assert!(icon_bounds(32, &[0; 32 * 32 * 4]).is_none());
        let ink = dark_symbol_color(0x1C1C1E);
        assert!(ink.r > 0.9 && ink.g > 0.9 && ink.b > 0.9);
    }
}

#[cfg(test)]
mod scroll_tests {
    #[test]
    fn revela_resultado_sem_mover_uma_linha_ja_visivel() {
        let rect = |top, bottom| super::rf(0.0, top, 100.0, bottom);
        let destino = |atual, area| super::rolo_alvo_busca(atual, area, 50.0, 400.0, 600.0);
        assert_eq!(destino(125.0, rect(100.0, 150.0)), 125.0);
        assert_eq!(destino(0.0, rect(520.0, 560.0)), 315.0);
        assert_eq!(destino(100.0, rect(900.0, 940.0)), 600.0);
        assert_eq!(destino(0.0, rect(300.0, 730.0)), 238.0);
    }
    use super::ScrollSpring;

    #[test]
    fn spring_is_framerate_independent_and_never_overshoots() {
        let mut s60 = ScrollSpring::default();
        s60.target = 120.0;
        let mut s240 = ScrollSpring::default();
        s240.target = 120.0;

        for _ in 0..10 {
            s60.step_dt(1.0 / 60.0, 500.0, 1.0);
            assert!(s60.pos <= 120.001, "overshoot at 60Hz: {}", s60.pos);
        }
        for _ in 0..40 {
            s240.step_dt(1.0 / 240.0, 500.0, 1.0);
            assert!(s240.pos <= 120.001, "overshoot at 240Hz: {}", s240.pos);
        }
        assert!((s60.pos - s240.pos).abs() < 0.05, "60Hz={} vs 240Hz={}", s60.pos, s240.pos);

        for _ in 0..200 {
            s240.step_dt(1.0 / 240.0, 500.0, 1.0);
        }
        assert!(!s240.is_animating());
        assert_eq!(s240.pos, 120.0);
    }

    #[test]
    fn spring_preserves_velocity_on_reversal_and_clamps() {
        let mut s = ScrollSpring::default();
        s.target = 240.0;
        for _ in 0..5 {
            s.step_dt(1.0 / 120.0, 500.0, 1.0);
        }
        assert!(s.vel > 0.0);
        let prev = s.pos;
        s.target = 0.0;
        s.step_dt(1.0 / 120.0, 500.0, 1.0);
        assert!(s.pos > 0.0 && s.pos >= prev * 0.5);

        s.scroll_direct(900.0, 300.0);
        assert_eq!(s.pos, 300.0);
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn spring_guards_non_finite_state() {
        let mut s = ScrollSpring { pos: f32::NAN, vel: 10.0, target: 80.0, last_t: None, ..Default::default() };
        assert!(!s.step_dt(0.016, 200.0, 1.0));
        assert_eq!(s.pos, 80.0);
        assert_eq!(s.vel, 0.0);
    }
}

#[cfg(test)]
mod settings_writer_tests {
    use super::*;

    #[test]
    fn settings_writer_state_coalesces_and_recovers_failed_batches() {
        let mut st = SettingsWriterState::default();
        st.enqueue("tema".into(), "tahoe".into());
        st.enqueue("tema".into(), "sequoia".into());
        st.enqueue("destaque".into(), "azul".into());
        assert_eq!(st.generation, 3);

        let (batch1, gen1) = st.take_batch().unwrap();
        assert_eq!(gen1, 3);
        assert_eq!(batch1.get("tema").map(String::as_str), Some("sequoia"));
        assert_eq!(batch1.get("destaque").map(String::as_str), Some("azul"));

        // New change arrives while batch1 is in flight, then batch1 fails.
        st.enqueue("tema".into(), "golden".into());
        st.finish_err(batch1);

        let mut loaded = BTreeMap::from([("other".into(), "1".into()), ("tema".into(), "old".into())]);
        st.overlay(&mut loaded);
        assert_eq!(loaded.get("other").map(String::as_str), Some("1"));
        assert_eq!(loaded.get("destaque").map(String::as_str), Some("azul"));
        assert_eq!(loaded.get("tema").map(String::as_str), Some("golden"));

        // Retry merges failed batch with newer pending key overriding failed value.
        let (batch2, gen2) = st.take_batch().unwrap();
        assert_eq!(gen2, 4);
        assert_eq!(batch2.get("tema").map(String::as_str), Some("golden"));
        assert_eq!(batch2.get("destaque").map(String::as_str), Some("azul"));
        st.finish_ok(gen2);
        assert!(st.is_idle());
        assert_eq!(st.flushed_generation, 4);
    }

    #[test]
    fn async_settings_saver_does_not_block_while_lock_is_held_and_merges_external_writes() {
        use std::sync::mpsc::channel;
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};

        let dir = std::env::temp_dir().join(format!(
            "wacos-s11-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ajustes.txt");
        let lock_name = format!(
            "Local\\WacOS_S11_Test_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        );

        let notify_batches = Arc::new(Mutex::new(Vec::<BTreeMap<String, String>>::new()));
        let notify_sink = notify_batches.clone();

        let (locked_tx, locked_rx) = channel();
        let (release_tx, release_rx) = channel();
        let holder_path = path.clone();
        let holder_lock = lock_name.clone();
        let holder = std::thread::spawn(move || {
            ajustes::com_trava_nomeada(&holder_lock, 2000, || {
                locked_tx.send(()).unwrap();
                let _ = release_rx.recv_timeout(Duration::from_secs(5));
                // External Shell write while lock is held.
                let external = BTreeMap::from([("shell_key".into(), "from_shell".into())]);
                ajustes::gravar_texto_atomico_sem_trava(
                    &holder_path,
                    ajustes::serializar(&external).as_bytes(),
                )
                .unwrap();
            })
            .unwrap();
        });
        locked_rx.recv_timeout(Duration::from_secs(3)).unwrap();

        let writer_path = path.clone();
        let writer_lock = lock_name.clone();
        let saver = SettingsSaver::with_hooks(
            move |batch| {
                ajustes::com_trava_nomeada(&writer_lock, 80, || {
                    let mut m = match ajustes::ler(&writer_path) {
                        Ok(existing) => existing,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
                        Err(e) => return Err(e),
                    };
                    for (k, v) in batch {
                        m.insert(k.clone(), v.clone());
                    }
                    ajustes::gravar_texto_atomico_sem_trava(
                        &writer_path,
                        ajustes::serializar(&m).as_bytes(),
                    )
                })?
            },
            move |batch| {
                notify_sink.lock().unwrap().push(batch.clone());
            },
        );

        let t0 = Instant::now();
        saver.enqueue("tema".into(), "sequoia".into());
        saver.enqueue("tema".into(), "tahoe".into());
        saver.enqueue("dock_pos".into(), "bottom".into());
        assert!(
            t0.elapsed() < Duration::from_millis(50),
            "enqueue should not block while lock is held (took {:?})",
            t0.elapsed()
        );

        let mut overlay = BTreeMap::new();
        saver.overlay(&mut overlay);
        assert_eq!(overlay.get("tema").map(String::as_str), Some("tahoe"));
        assert_eq!(overlay.get("dock_pos").map(String::as_str), Some("bottom"));

        release_tx.send(()).unwrap();
        holder.join().unwrap();

        assert!(saver.flush(Duration::from_secs(3)), "saver should recover and flush once lock releases");

        let disk = ajustes::ler(&path).unwrap();
        assert_eq!(disk.get("shell_key").map(String::as_str), Some("from_shell"));
        assert_eq!(disk.get("tema").map(String::as_str), Some("tahoe"));
        assert_eq!(disk.get("dock_pos").map(String::as_str), Some("bottom"));
        assert!(!notify_batches.lock().unwrap().is_empty());

        drop(saver);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
