//! genio.cpp: o efeito gênio do Mac ao minimizar (e ao contrário ao restaurar pelo Dock). A janela é fatiada em faixas
//! horizontais; juntas desenham o funil: o pé estreita em direção ao lugar no Dock e a janela escorre funil abaixo (as
//! faixas de baixo chegam primeiro). Antes de minimizar, o Windows pergunta à "barra de tarefas" para onde a janela vai
//! (HSHELL_GETMINRECT, com a janela ainda na tela): o gênio começa nessa hora.
//! Dois motores: o do compositor (padrão, genio_motor=composicao): uma foto da janela (miniatura do DWM numa janela nossa,
//! PrintWindow) vira superfícies do DirectComposition em vários níveis de detalhe, cada faixa um trapézio exato com o
//! caminho entregue de uma vez ao compositor (o DWM anima na GPU, sem passar pela thread do Shell); e o antigo, quadro a
//! quadro, com uma miniatura viva do DWM por faixa (se o do compositor falhar).
//! Efeito escala (minimizar_efeito=escala, como "Minimizar janelas usando: Efeito escala" do Mac): o mesmo caminho, só
//! que as faixas não se deformam: a janela inteira encolhe, sem distorcer, até o lugar no Dock e some aos poucos.
#![allow(dead_code)]

use std::collections::HashMap;

use comum::windows::core::*;
use comum::windows::Foundation::Numerics::{Matrix3x2, Matrix4x4};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::DirectComposition::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Dxgi::IDXGIDevice;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, dock, liquid, log, mesa, revelar, shell, ui};

const MAX_STRIPS: i32 = 120; // uma faixa a cada ~5 px de janela: a curva do funil sem degraus
pub(crate) const DURATION: f32 = 0.52; // s, ritmo equilibrado do efeito Gênio no macOS
const WM_GN_FRAME: u32 = WM_APP + 90;
const WM_GN_MEDIA: u32 = WM_APP + 91;
const WM_GN_PASSO: u32 = WM_APP + 92; // o passo do fim que o timer não trouxe a tempo
const MAX_LEVELS: usize = 6;
const T_BACK: usize = 1;
const T_END: usize = 2;
const T_SETTLE: usize = 3;
const T_FADE: usize = 4;
/// ms: a camada some aos poucos no fim do restaurar, com a janela de verdade já pronta por baixo (issue #155)
const FADE_MS: f32 = 140.0;
const PW_RENDERFULLCONTENT: u32 = 2;

/// para onde o funil escorre (issue #1608). A conta é sempre a do Dock embaixo, no "espaço do funil": y cresce em direção
/// ao Dock e x corre ao longo da borda dele. Com o Dock de lado, só a passagem para a tela gira
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(crate) enum Lado {
    #[default]
    Baixo,
    Esquerda,
    Direita,
}
impl Lado {
    /// `pos` é o dock::posicao(). Janela do outro lado do Dock (no monitor vizinho): o funil vai ao encontro dele
    fn de(pos: i32, win: &RECT, slot: &RECT) -> Lado {
        let meio = (win.left + win.right) / 2;
        match pos {
            1 if meio < slot.left => Lado::Direita,
            1 => Lado::Esquerda,
            2 if meio > slot.right => Lado::Esquerda,
            2 => Lado::Direita,
            _ => Lado::Baixo,
        }
    }
    /// retângulo da tela -> espaço do funil
    fn gira(self, r: RECT) -> RECT {
        match self {
            Lado::Baixo => r,
            Lado::Esquerda => RECT { left: r.top, top: -r.right, right: r.bottom, bottom: -r.left },
            Lado::Direita => RECT { left: r.top, top: r.left, right: r.bottom, bottom: r.right },
        }
    }
    /// faixa (l, r, ya, yb) do funil -> retângulo na tela (left, top, right, bottom)
    fn desgira(self, (l, r, ya, yb): (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        match self {
            Lado::Baixo => (l, ya, r, yb),
            Lado::Esquerda => (-yb, l, -ya, r),
            Lado::Direita => (ya, l, yb, r),
        }
    }
    /// o canto (left, top) da camada no espaço do funil: as faixas são relativas a ele
    pub(crate) fn origem(self, left: f32, top: f32) -> (f32, f32) {
        match self {
            Lado::Baixo => (left, top),
            Lado::Esquerda => (top, -left),
            Lado::Direita => (top, left),
        }
    }
    /// ponto do funil, relativo à `origem` -> ponto da camada
    pub(crate) fn ponto(self, [x, y]: [f32; 2]) -> [f32; 2] {
        match self {
            Lado::Baixo => [x, y],
            Lado::Esquerda => [-y, x],
            Lado::Direita => [y, x],
        }
    }
    /// coordenada da imagem (0..1) no funil -> na foto da janela
    pub(crate) fn uv(self, [u, v]: [f32; 2]) -> [f32; 2] {
        match self {
            Lado::Baixo => [u, v],
            Lado::Esquerda => [1.0 - v, u],
            Lado::Direita => [v, u],
        }
    }
    /// largura e altura no espaço do funil
    pub(crate) fn medidas<T>(self, w_: T, h: T) -> (T, T) {
        if self == Lado::Baixo {
            (w_, h)
        } else {
            (h, w_)
        }
    }
    /// a mesma passagem de `ponto`, para o compositor
    fn matriz(self) -> Matrix3x2 {
        let (a, b) = (self.ponto([1.0, 0.0]), self.ponto([0.0, 1.0]));
        Matrix3x2 { M11: a[0], M12: a[1], M21: b[0], M22: b[1], M31: 0.0, M32: 0.0 }
    }
    /// a foto virada para o espaço do funil (o lado do Dock vira a última linha), em blocos por causa do cache
    fn gira_foto(self, px: Vec<u32>, w_: i32, h: i32) -> (Vec<u32>, i32, i32) {
        if self == Lado::Baixo {
            return (px, w_, h);
        }
        const B: usize = 32;
        let (wu, hu) = (w_ as usize, h as usize);
        let mut out = vec![0u32; wu * hu];
        for y0 in (0..hu).step_by(B) {
            for x0 in (0..wu).step_by(B) {
                for y in y0..(y0 + B).min(hu) {
                    for x in x0..(x0 + B).min(wu) {
                        let linha = if self == Lado::Esquerda { wu - 1 - x } else { x };
                        out[linha * hu + y] = px[y * wu + x];
                    }
                }
            }
        }
        (out, h, w_)
    }
}

#[derive(Default)]
struct Anim {
    target: HWND,
    /// tela: a janela (parte visível) e o lugar no Dock
    win: RECT,
    slot: RECT,
    /// parte da janela usada (sem a borda invisível)
    src: RECT,
    inset: i32,
    maxed: bool,
    /// true: do Dock para a tela
    restore: bool,
    t0: f64,
    n: i32,
    strips: Vec<isize>,
    /// restaurar: a janela de verdade já voltou (atrás da camada)
    real_back: bool,
    replica: Vec<isize>,
    /// restaurar: esperando a janela redesenhar antes de tirar a camada
    settle_at: f64,
    /// Efeito escala em vez do gênio (minimizar_efeito=escala)
    escala: bool,
    /// a borda do Dock para onde o funil escorre
    lado: Lado,
    /// s: DURATION vezes a velocidade das animações (anim_velocidade), fixa durante a animação
    dur: f32,
    /// onde a animação começa (0 = na tela, 1 = no Dock): uma volta no meio sai de onde a outra estava
    inicio: f32,
}
#[derive(Clone, Copy)]
struct Lembrada {
    normal: RECT,
    vis: RECT,
    src: RECT,
    inset: i32,
}
#[derive(Default)]
struct Strip {
    v: Option<IDCompositionVisual2>,
    v2: Option<IDCompositionVisual2>,
    level: usize,
}
/// as cópias feitas na thread: os níveis menores (metade da largura de cada anterior) e as de linhas em média
struct Medias {
    gen: u32,
    n: usize,
    px: Vec<Vec<u32>>,
    w: Vec<i32>,
    h: Vec<i32>,
    strips: Vec<i32>,
}
#[derive(Default)]
struct Comp {
    ctx: Option<ID3D11DeviceContext>,
    dev: Option<IDCompositionDesktopDevice>,
    target: Option<IDCompositionTarget>,
    root: Option<IDCompositionVisual2>,
    fx: Option<IDCompositionEffectGroup>,
    surf: Vec<Option<IDCompositionSurface>>,
    avg: Vec<Option<IDCompositionSurface>>,
    level: Vec<Option<IDCompositionVisual2>>,
    levels: usize,
    wnd: HWND,
    cap: HWND,
    cap_th: isize,
    ok: bool,
    tried: bool,
    active: bool,
    /// o próximo passo do fim (T_END, T_SETTLE ou T_FADE; 0 = nenhum) e a hora dele em ms
    prox: (usize, f64),
    strips: Vec<Strip>,
    gen: u32,
    /// placa de vídeo integrada/fraca (pouca memória própria): menos faixas (issue #150)
    leve: bool,
}
#[derive(Default)]
struct S {
    ov: HWND,
    ov_rect: RECT,
    a: Anim,
    running: bool,
    hook: HWINEVENTHOOK,
    prev_anim: bool,
    changed_anim: bool,
    lembradas: HashMap<isize, Lembrada>,
    pause_until: u32,
    last_min_at: f64,
    last_min_hwnd: HWND,
    c: Comp,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { prev_anim: true, ..Default::default() })
}
fn c() -> &'static mut Comp {
    &mut s().c
}
fn clamp01(x: f32) -> f32 {
    x.clamp(0.0, 1.0)
}
fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = clamp01((x - e0) / (e1 - e0));
    t * t * (3.0 - 2.0 * t)
}
/// restaurar: a janela de verdade volta escondida atrás da camada (o app tem tempo de redesenhar)
pub(crate) fn real_back() {
    let st = s();
    if st.a.real_back || !unsafe { IsWindow(st.a.target).as_bool() } {
        return;
    }
    st.a.real_back = true;
    shell::restaurar(st.a.target);
    shell::traz_pra_frente(st.a.target);
    unsafe {
        let _ = SetForegroundWindow(st.a.target);
        // Issues #142 e #143: o app só refazia o quadro (cantos arredondados, botões do semáforo, barra de rolagem do
        // Chromium) depois que a camada saía, e isso aparecia como um estalo. Força o quadro e o conteúdo a se refazerem
        // já, ainda escondidos (de outro processo: sem esperar a resposta, senão um app travado travava o Shell junto; ele
        // refaz no tempo dele, ainda dentro dos 320 ms em que a camada fica por cima)
        let _ = SetWindowPos(st.a.target, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS);
        let _ = comum::windows::Win32::Graphics::Gdi::RedrawWindow(st.a.target, None, None, comum::windows::Win32::Graphics::Gdi::RDW_INVALIDATE | comum::windows::Win32::Graphics::Gdi::RDW_FRAME | comum::windows::Win32::Graphics::Gdi::RDW_ALLCHILDREN);
        let _ = SetWindowPos(st.ov, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); // a camada continua por cima
    }
    dock::raise();
}
fn finish() {
    let st = s();
    for t in st.a.strips.drain(..).chain(st.a.replica.drain(..)) {
        if t != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(t);
            }
        }
    }
    unsafe {
        let _ = ShowWindow(st.ov, SW_HIDE);
    }
    ui::frame_clock(st.ov, WM_GN_FRAME, false);
    st.running = false;
    end_common();
}
/// o fim das duas versões: a janela volta (restaurar sem ter voltado) e o Dock se atualiza
pub(crate) fn end_common() {
    hide_cap();
    let st = s();
    let h = st.a.target;
    let (restore, rb) = (st.a.restore, st.a.real_back);
    st.a.target = HWND::default();
    GENIO_ALVO.store(0, std::sync::atomic::Ordering::Relaxed);
    if restore && unsafe { IsWindow(h).as_bool() } && !rb {
        shell::restaurar(h);
        unsafe {
            let _ = SetForegroundWindow(h);
        }
    }
    apps::refresh();
    dock::update(); // a miniatura entra (ou sai) do Dock só agora
}
pub(crate) fn genie_fade(p: f32) -> f32 {
    1.0 - smooth(0.88, 1.0, p)
}
/// opacidade da janela inteira no instante p: some de todo ao entrar no Dock (issue #16); a escala some mais cedo
fn fade_of(p: f32) -> f32 {
    if s().a.escala {
        1.0 - smooth(0.55, 1.0, p)
    } else {
        genie_fade(p)
    }
}
/// Efeito escala: o retângulo da janela no instante p, do lugar dela até o lugar no Dock (no tamanho que cabe nele, sem
/// distorcer), com o centro e o tamanho andando juntos
fn scale_rect(p: f32) -> (f32, f32, f32, f32) {
    let a = &s().a;
    let (w_, sl) = (a.win, a.slot);
    let (ww, wh) = ((w_.right - w_.left).max(1) as f32, (w_.bottom - w_.top).max(1) as f32);
    let (sw, sh) = ((sl.right - sl.left).max(1) as f32, (sl.bottom - sl.top).max(1) as f32);
    let k = (sw / ww).min(sh / wh);
    let (tw, th) = (ww * k, wh * k);
    let (tx, ty) = ((sl.left + sl.right) as f32 / 2.0 - tw / 2.0, (sl.top + sl.bottom) as f32 / 2.0 - th / 2.0);
    let l = w_.left as f32 + (tx - w_.left as f32) * p;
    let t = w_.top as f32 + (ty - w_.top as f32) * p;
    (l, t, ww + (tw - ww) * p, wh + (th - wh) * p)
}
/// curva S senoidal profunda (gargalo de garrafa do Gênio no macOS): larga no topo, aperta fundo perto do Dock
fn genie_scurve(u: f32) -> f32 {
    let us = clamp01(u).powf(1.22);
    0.5 - 0.5 * (std::f32::consts::PI * us).cos()
}
pub(crate) fn lado() -> Lado {
    s().a.lado
}
/// onde fica a faixa [v0, v1] da janela (v = 0 no alto, 1 no pé) no instante p (0 = janela na tela, 1 = no Dock), no
/// espaço do funil (ver Lado)
pub(crate) fn strip_at(p: f32, v0: f32, v1: f32) -> (f32, f32, f32, f32) {
    let a = &s().a;
    if a.escala {
        let (l, t, w_, h) = scale_rect(p);
        return (l, l + w_, t + v0 * h, t + v1 * h);
    }
    funil(p, v0, v1, a.lado.gira(a.win), a.lado.gira(a.slot))
}
fn funil(p: f32, v0: f32, v1: f32, w_: RECT, sl: RECT) -> (f32, f32, f32, f32) {
    let (wh, sh) = ((w_.bottom - w_.top) as f32, (sl.bottom - sl.top) as f32);
    // Fase 1 (0..0.42): as laterais curvam fundo em S em direção ao ícone do Dock enquanto o topo ainda segura
    let f_t = clamp01(p / 0.42);
    let funnel = 0.5 - 0.5 * (std::f32::consts::PI * f_t).cos();
    // Fase 2: o pé entra cedo (0.06..0.80) e o topo espera o funil abrir (0.34..1.00), escorrendo com aceleração
    let ypos = |v: f32| {
        let start = 0.34 * (1.0 - v) + 0.06 * v;
        let end = 1.00 * (1.0 - v) + 0.80 * v;
        let u = clamp01((p - start) / (end - start));
        let k = anim::bezier(u, 0.32, 0.0, 0.22, 1.0);
        let y0 = w_.top as f32 + v * wh;
        let y1 = sl.top as f32 + v * sh;
        y0 + (y1 - y0) * k
    };
    let (ya, yb) = (ypos(v0), ypos(v1));
    let ym = (ya + yb) / 2.0;
    let y_top = w_.top as f32;
    let y_bot = (sl.top as f32).max(y_top + 40.0);
    let u_y = clamp01((ym - y_top) / (y_bot - y_top));
    let k = genie_scurve(u_y) * funnel;
    (w_.left as f32 + (sl.left - w_.left) as f32 * k, w_.right as f32 + (sl.right - w_.right) as f32 * k, ya, yb)
}

// ---------------------------------------------------------------- motor novo: o compositor anima
fn comp_init(hi: HINSTANCE) -> bool {
    let cm = c();
    if cm.tried {
        return cm.ok;
    }
    cm.tried = true;
    // o mesmo dispositivo da GPU do resto do Shell, não um só para o gênio
    let Some(d3d) = ui::d3d() else { return false };
    unsafe {
        cm.ctx = d3d.GetImmediateContext().ok();
        let dev: Result<IDCompositionDesktopDevice> = d3d.cast::<IDXGIDevice>().and_then(|dx| DCompositionCreateDevice3(&dx));
        let dev = match dev {
            Ok(d) => d,
            Err(e) => {
                log!("gênio (compositor): sem dispositivo ({:08X})", e.code().0 as u32);
                return false;
            }
        };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(comp_proc), hInstance: hi, lpszClassName: w!("ShellGenioComposicao"), ..Default::default() });
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT;
        cm.wnd = CreateWindowExW(ex, w!("ShellGenioComposicao"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
        cm.cap = CreateWindowExW(ex, w!("ShellGenioComposicao"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
        if cm.wnd.0.is_null() || cm.cap.0.is_null() {
            return false;
        }
        apps::ours().push(cm.wnd);
        apps::ours().push(cm.cap);
        let Ok(target) = dev.CreateTargetForHwnd(cm.wnd, true) else { return false };
        let Ok(root) = dev.CreateVisual() else { return false };
        let root: IDCompositionVisual2 = root.cast().unwrap();
        cm.fx = dev.CreateEffectGroup().ok();
        if let Some(fx) = &cm.fx {
            let _ = root.SetEffect(fx);
        }
        let _ = root.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR);
        // borda suave: o contorno do funil sai suavizado; cada faixa desce 1 linha por baixo da seguinte (sem fresta)
        let _ = root.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT);
        let _ = target.SetRoot(&root);
        let _ = dev.Commit();
        cm.surf = vec![None; MAX_LEVELS];
        cm.avg = vec![None; MAX_LEVELS];
        cm.level = vec![None; MAX_LEVELS];
        cm.dev = Some(dev);
        cm.target = Some(target);
        cm.root = Some(root);
        // issue #150 (Intel HD 630): cada faixa é um visual com uma transformação 3D animada, que o DWM compõe a cada
        // quadro. Placa integrada (menos de 1 GB de memória própria, como as Intel HD/UHD e o WARP) fica com menos
        let mem = d3d.cast::<IDXGIDevice>().and_then(|dx| dx.GetAdapter()).and_then(|ad| ad.GetDesc()).map(|d| d.DedicatedVideoMemory).ok();
        cm.leve = mem.is_some_and(|m| m < 1 << 30);
    }
    cm.ok = true;
    log!("gênio (compositor): pronto{}", if cm.leve { " (placa integrada: menos faixas)" } else { "" });
    true
}
/// curva suave pelos pontos (Hermite com as inclinações de Catmull-Rom): o compositor interpola sozinho
fn curve(v: &[f32], dur: f32) -> Option<IDCompositionAnimation> {
    let dev = c().dev.as_ref()?;
    unsafe {
        let an = dev.CreateAnimation().ok()?;
        let k_ = v.len();
        let dt = dur / (k_ - 1) as f32;
        let slope = |k: usize| {
            if k == 0 {
                (v[1] - v[0]) / dt
            } else if k == k_ - 1 {
                (v[k_ - 1] - v[k_ - 2]) / dt
            } else {
                (v[k + 1] - v[k - 1]) / (2.0 * dt)
            }
        };
        for k in 0..k_ - 1 {
            let (p0, p1, m0, m1) = (v[k], v[k + 1], slope(k), slope(k + 1));
            let d = (p1 - p0) / dt;
            let _ = an.AddCubic(k as f64 * dt as f64, p0, m0, (3.0 * d - 2.0 * m0 - m1) / dt, (m0 + m1 - 2.0 * d) / (dt * dt));
        }
        let _ = an.End(dur as f64, v[k_ - 1]);
        Some(an)
    }
}
static HIDE_CAP_SLOT: std::sync::OnceLock<std::sync::Arc<(std::sync::Mutex<Option<(isize, u32, u32)>>, std::sync::Condvar)>> = std::sync::OnceLock::new();

pub(crate) fn schedule_async_flush_post(hwnd: HWND, msg: u32, gen: u32) {
    if hwnd.0.is_null() {
        return;
    }
    let shared = HIDE_CAP_SLOT.get_or_init(|| {
        let pair = std::sync::Arc::new((std::sync::Mutex::new(None::<(isize, u32, u32)>), std::sync::Condvar::new()));
        let bg = pair.clone();
        let _ = std::thread::Builder::new().name("genio-hide-cap".into()).spawn(move || {
            let (lock, cv) = &*bg;
            loop {
                let job = {
                    let mut guard = lock.lock().unwrap();
                    while guard.is_none() {
                        guard = cv.wait(guard).unwrap();
                    }
                    guard.take().unwrap()
                };
                unsafe {
                    let _ = DwmFlush();
                    let _ = PostMessageW(HWND(job.0 as *mut _), job.1, WPARAM(job.2 as usize), LPARAM(0));
                }
            }
        });
        pair
    });
    let (lock, cv) = &**shared;
    *lock.lock().unwrap() = Some((hwnd.0 as isize, msg, gen));
    cv.notify_one();
}

pub(crate) fn hide_cap() {
    let cm = c();
    if cm.cap_th != 0 {
        unsafe {
            let _ = DwmUnregisterThumbnail(cm.cap_th);
        }
        cm.cap_th = 0;
    }
    unsafe {
        let _ = ShowWindow(cm.cap, SW_HIDE);
        let f = HWND(FOTO.load(std::sync::atomic::Ordering::Relaxed) as *mut _);
        if !f.0.is_null() {
            let _ = ShowWindow(f, SW_HIDE);
        }
    }
}
unsafe extern "system" fn foto_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w_, l)
}
static FOTO: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// a foto tratada (cantos do tema, sem margem) no lugar da janela, numa janela em camadas por cima de tudo, até o
/// compositor entrar; esticada para o tamanho visível da janela, como o compositor a desenha no primeiro quadro
fn mostra_foto(px: &[u32], w_: i32, hh: i32, vis: RECT) {
    let (vw, vh) = (vis.right - vis.left, vis.bottom - vis.top);
    if w_ < 1 || hh < 1 || vw < 1 || vh < 1 || vw > 16384 || vh > 16384 {
        return;
    }
    unsafe {
        let mut f = HWND(FOTO.load(std::sync::atomic::Ordering::Relaxed) as *mut _);
        if f.0.is_null() {
            let hi = shell::inst();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(foto_proc), hInstance: hi, lpszClassName: w!("ShellGenioFoto"), ..Default::default() });
            let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
            f = CreateWindowExW(ex, w!("ShellGenioFoto"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
            if f.0.is_null() {
                return;
            }
            apps::ours().push(f);
            FOTO.store(f.0 as isize, std::sync::atomic::Ordering::Relaxed);
        }
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: vw, biHeight: -vh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        if let Ok(bm) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let out = std::slice::from_raw_parts_mut(bits as *mut u32, (vw * vh) as usize);
            let (wu, vwu) = (w_ as usize, vw as usize);
            for y in 0..vh as usize {
                let sy = (y * hh as usize / vh as usize).min(hh as usize - 1);
                for x in 0..vwu {
                    out[y * vwu + x] = px[sy * wu + (x * wu / vwu).min(wu - 1)];
                }
            }
            let old = SelectObject(mdc, bm);
            let pos = POINT { x: vis.left, y: vis.top };
            let zero = POINT::default();
            let size = SIZE { cx: vw, cy: vh };
            let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(f, sdc, Some(&pos), Some(&size), mdc, Some(&zero), COLORREF(0), Some(&bf), ULW_ALPHA);
            let _ = SetWindowPos(f, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SelectObject(mdc, old);
            let _ = DeleteObject(bm);
        }
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        dock::raise();
    }
}
fn clear() {
    let cm = c();
    for st in cm.strips.drain(..) {
        if let Some(l) = &cm.level[st.level] {
            unsafe {
                if let Some(v) = &st.v {
                    let _ = l.RemoveVisual(v);
                }
                if let Some(v) = &st.v2 {
                    let _ = l.RemoveVisual(v);
                }
            }
        }
    }
    cm.gen = cm.gen.wrapping_add(1);
    for k in 0..MAX_LEVELS {
        if let (Some(l), Some(root)) = (cm.level[k].take(), &cm.root) {
            unsafe {
                let _ = root.RemoveVisual(&l);
            }
        }
        cm.surf[k] = None;
        cm.avg[k] = None;
    }
    cm.levels = 0;
    if let Some(d) = &cm.dev {
        unsafe {
            let _ = d.Commit();
        }
    }
    hide_cap();
}
fn finish_comp() {
    let cm = c();
    unsafe {
        let _ = KillTimer(cm.wnd, T_BACK);
        let _ = KillTimer(cm.wnd, T_END);
        let _ = KillTimer(cm.wnd, T_SETTLE);
        let _ = KillTimer(cm.wnd, T_FADE);
    }
    clear();
    unsafe {
        let _ = ShowWindow(c().wnd, SW_HIDE);
    }
    c().active = false;
    c().prox = (0, 0.0);
    s().running = false;
    end_common();
}
/// marca o próximo passo do fim: pelo timer ou, com a fila cheia, pelo quadro do Dock (vigia)
fn agenda(id: usize, ms: u32) {
    let cm = c();
    cm.prox = (id, anim::now() + ms as f64);
    unsafe {
        SetTimer(cm.wnd, id, ms, None);
    }
}
/// issue #1097: o WM_TIMER só sai com a fila vazia, e os quadros do Dock não a deixam esvaziar. A folga deixa o timer
/// chegar primeiro quando ele consegue
const FOLGA_MS: f64 = 30.0;
fn vencido(prox: (usize, f64), agora: f64) -> Option<usize> {
    (prox.0 != 0 && agora >= prox.1 + FOLGA_MS).then_some(prox.0)
}
fn passo(id: usize) {
    let cm = c();
    if cm.prox.0 != id {
        return; // já feito pelo outro caminho
    }
    cm.prox = (0, 0.0);
    unsafe {
        let _ = KillTimer(cm.wnd, id);
    }
    match id {
        T_END => {
            if s().a.restore {
                // o último quadro fica enquanto a janela redesenha
                real_back();
                if c().prox.0 != 0 || !c().active {
                    return; // real_back despacha mensagens: outra janela já começou a animação dela
                }
                unsafe {
                    let _ = SetWindowPos(cm.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                // como no T_BACK: subir a camada depois do real_back também a punha acima do Dock até o fim
                dock::raise();
                agenda(T_SETTLE, 320);
            } else {
                finish_comp();
            }
        }
        T_SETTLE => {
            if !fade_out() {
                finish_comp();
            }
        }
        T_FADE => finish_comp(),
        _ => {}
    }
}
/// fim do restaurar: a última imagem some aos poucos por cima da janela de verdade (que já redesenhou por baixo), em vez
/// de sair de uma vez; assim o contorno e o que mudou na janela aparecem num esmaecer (issue #155). false: sai já
fn fade_out() -> bool {
    let ms = FADE_MS * anim::velocidade();
    if ms < 1.0 {
        return false;
    }
    const K: usize = 8;
    let v: Vec<f32> = (0..K).map(|k| 1.0 - smooth(0.0, 1.0, k as f32 / (K - 1) as f32)).collect();
    let Some(an) = curve(&v, ms / 1000.0) else { return false };
    let cm = c();
    let (Some(dev), Some(fx)) = (cm.dev.as_ref(), cm.fx.as_ref()) else { return false };
    unsafe {
        if fx.SetOpacity(&an).is_err() || dev.Commit().is_err() {
            return false;
        }
    }
    agenda(T_FADE, ms.round() as u32 + 20);
    true
}
/// diagnóstico (arquivo bin\genio-diag presente): grava a imagem que vai para a placa, para ver os cantos
fn diag_grava(nome: &str, px: &[u32], w_: i32, hh: i32) {
    let Ok(exe) = std::env::current_exe() else { return };
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    if !dir.join("genio-diag").exists() {
        return;
    }
    let mut b = Vec::with_capacity(54 + px.len() * 4);
    let tam = 54 + px.len() as u32 * 4;
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&tam.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&w_.to_le_bytes());
    b.extend_from_slice(&(-hh).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(&[0u8; 24]);
    for c_ in px {
        b.extend_from_slice(&c_.to_le_bytes());
    }
    let _ = std::fs::write(dir.join(format!("genio-{nome}.bmp")), b);
}
fn upload(px: &[u32], w_: i32, hh: i32) -> Option<IDCompositionSurface> {
    let cm = c();
    let dev = cm.dev.as_ref()?;
    let ctx = cm.ctx.as_ref()?;
    unsafe {
        let surf = dev.CreateSurface(w_ as u32, hh as u32, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED).ok()?;
        let mut off = POINT::default();
        let tex: ID3D11Texture2D = surf.BeginDraw(None, &mut off).ok()?;
        let bx = D3D11_BOX { left: off.x as u32, top: off.y as u32, front: 0, right: (off.x + w_) as u32, bottom: (off.y + hh) as u32, back: 1 };
        ctx.UpdateSubresource(&tex, 0, Some(&bx), px.as_ptr() as *const _, (w_ * 4) as u32, 0);
        drop(tex);
        surf.EndDraw().ok()?;
        Some(surf)
    }
}
/// metade da largura: cada pixel é a média dos 2 vizinhos (cores pré-multiplicadas: vale para o alfa também)
fn half(inp: &[u32], w_: i32, h: i32) -> (Vec<u32>, i32, i32) {
    let ow = ((w_ + 1) / 2).max(1);
    let mut out = vec![0u32; (ow * h) as usize];
    for y in 0..h as usize {
        let row = &inp[y * w_ as usize..];
        for x in 0..ow as usize {
            let (a, b) = (row[2 * x], row[(2 * x + 1).min(w_ as usize - 1)]);
            out[y * ow as usize + x] = (a | b) - (((a ^ b) & 0xFEFE_FEFE) >> 1); // média byte a byte
        }
    }
    (out, ow, h)
}
/// metade da altura: cada pixel é a média dos 2 de cima e de baixo (o efeito escala encolhe nas duas direções)
fn half_v(inp: &[u32], w_: i32, h: i32) -> (Vec<u32>, i32) {
    let (wu, hu) = (w_ as usize, h as usize);
    let oh = ((h + 1) / 2).max(1);
    let mut out = vec![0u32; wu * oh as usize];
    for y in 0..oh as usize {
        let (r0, r1) = (2 * y * wu, (2 * y + 1).min(hu - 1) * wu);
        for x in 0..wu {
            let (a, b) = (inp[r0 + x], inp[r1 + x]);
            out[y * wu + x] = (a | b) - (((a ^ b) & 0xFEFE_FEFE) >> 1); // média byte a byte
        }
    }
    (out, oh)
}
/// cópia em que as linhas de cada uma das n faixas viram a média delas
fn row_avg(inp: &[u32], w_: i32, h: i32, n: i32) -> Vec<u32> {
    let (w_, h) = (w_ as usize, h as usize);
    let mut out = vec![0u32; w_ * h];
    let mut acc = vec![0u32; w_ * 4];
    let mut y0 = 0usize;
    for i in 0..n {
        if y0 >= h {
            break;
        }
        let y1 = if i + 1 < n { h.min(((i + 1) as f32 * h as f32 / n as f32 + 0.5).floor() as usize) } else { h };
        if y1 <= y0 {
            continue;
        }
        acc.iter_mut().for_each(|a| *a = 0);
        for y in y0..y1 {
            for x in 0..w_ {
                let c_ = inp[y * w_ + x];
                acc[x * 4] += c_ & 255;
                acc[x * 4 + 1] += (c_ >> 8) & 255;
                acc[x * 4 + 2] += (c_ >> 16) & 255;
                acc[x * 4 + 3] += c_ >> 24;
            }
        }
        // a cor é a média da faixa, mas a forma (o alfa) é a de cada ponto: com o alfa em média, a cópia (que fica por
        // baixo da faixa) enchia a curva do canto e a janela ficava quadrada no meio do gênio (gravado em 10/12)
        for x in 0..w_ {
            let sa = acc[x * 4 + 3];
            for y in y0..y1 {
                let a = inp[y * w_ + x] >> 24;
                out[y * w_ + x] = if sa == 0 || a == 0 {
                    0
                } else {
                    let ch = |k: usize| (acc[x * 4 + k] * a + sa / 2) / sa;
                    ch(0).min(a) | ch(1).min(a) << 8 | ch(2).min(a) << 16 | a << 24
                };
            }
        }
        y0 = y1;
    }
    out
}
/// a cor do contorno que o DWM desenha na janela (B, G, R), quando dá para saber: a que o app pôs (se o DWM a devolver)
/// ou a do contorno do Mac que a DLL das janelas põe (mj5::canto_leve, marcada na propriedade MacJanelaCanto)
fn cor_do_contorno(h: HWND) -> Option<(u32, u32, u32)> {
    unsafe {
        let mut c_ = 0u32;
        // 0xFFFFFFFF = padrão, 0xFFFFFFFE = sem contorno: só uma COLORREF de verdade vale
        if DwmGetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &mut c_ as *mut _ as *mut _, 4).is_ok() && c_ != 0 && c_ & 0xFF00_0000 == 0 {
            return Some(((c_ >> 16) & 0xFF, (c_ >> 8) & 0xFF, c_ & 0xFF));
        }
        match GetPropW(h, w!("MacJanelaCanto")).0 as isize {
            1 => Some((0xC5, 0xC2, 0xC2)), // janela clara: rgb(C2, C2, C5)
            2 => Some((0x4D, 0x4A, 0x4A)), // escura: rgb(4A, 4A, 4D)
            _ => None,                     // 3 = tela cheia, sem contorno
        }
    }
}
/// contorno de 1 px na borda da foto (já recortada com o canto de raio r, cores pré-multiplicadas), como o do DWM
fn contorno(px: &mut [u32], w_: i32, hh: i32, r: f32, (cb, cg, cr): (u32, u32, u32)) {
    let (wu, hu) = (w_ as usize, hh as usize);
    if wu < 4 || hu < 4 {
        return;
    }
    // cs: quanto do pixel é contorno; keep: quanto do conteúdo (pré-multiplicado) fica
    let mix = |c_: u32, cs: f32, keep: f32| -> u32 {
        let ch = |sh: u32, b: u32| ((((c_ >> sh) & 0xFF) as f32 * keep + b as f32 * cs).round().min(255.0)) as u32;
        ch(24, 255) << 24 | ch(16, cr) << 16 | ch(8, cg) << 8 | ch(0, cb)
    };
    let rr = (r.max(0.0).ceil() as usize).min(wu / 2).min(hu / 2);
    for x in rr..wu - rr {
        px[x] = mix(px[x], 1.0, 0.0);
        px[(hu - 1) * wu + x] = mix(px[(hu - 1) * wu + x], 1.0, 0.0);
    }
    for y in rr..hu - rr {
        px[y * wu] = mix(px[y * wu], 1.0, 0.0);
        px[y * wu + wu - 1] = mix(px[y * wu + wu - 1], 1.0, 0.0);
    }
    for y in 0..rr {
        for x in 0..rr {
            let (dx, dy) = (r - (x as f32 + 0.5), r - (y as f32 + 0.5));
            let d = (dx * dx + dy * dy).sqrt();
            let (a_out, a_in) = ((r + 0.5 - d).clamp(0.0, 1.0), (r - 0.5 - d).clamp(0.0, 1.0));
            if a_out <= 0.0 || a_in >= 1.0 {
                continue;
            }
            let (cs, keep) = (a_out - a_in, a_in / a_out);
            for i in [y * wu + x, y * wu + (wu - 1 - x), (hu - 1 - y) * wu + x, (hu - 1 - y) * wu + (wu - 1 - x)] {
                px[i] = mix(px[i], cs, keep);
            }
        }
    }
}
/// A miniatura do DWM vem maior que a parte visível da janela: uma margem transparente de alguns px nas laterais, no pé
/// e no alto (medido em 10/12: 4 px a 100%), além do canto arredondado da própria janela. O alfa vira opaco logo antes,
/// então isso saía como uma linha preta nas laterais e no pé e uma lasca preta curva nos cantos de cima durante o gênio
/// inteiro (gravado quadro a quadro), e a foto ficava 8 px mais larga que a janela. Aqui as margens pretas inteiras são
/// cortadas (a foto passa a ter o tamanho visível da janela) e o canto que sobrou recebe a cor da mesma linha mais para
/// dentro; o recorte do canto vem depois e faz a curva com a cor certa. Conteúdo preto de verdade: no máximo 12 px
/// de cada lado, e só linhas/colunas quase inteiras pretas
fn apara_borda_preta(px: Vec<u32>, w_: i32, hh: i32, r: f32) -> (Vec<u32>, i32, i32) {
    let (wu, hu) = (w_ as usize, hh as usize);
    if wu < 64 || hu < 64 {
        return (px, w_, hh);
    }
    let preto = |c_: u32| (c_ & 0xFF) + ((c_ >> 8) & 0xFF) + ((c_ >> 16) & 0xFF) < 24;
    const FUNDO: usize = 12;
    let col_preta = |x: usize| (hu / 8..hu - hu / 8).filter(|&y| preto(px[y * wu + x])).count() * 10 >= (hu - 2 * (hu / 8)) * 9;
    let lin_preta = |y: usize| (wu / 8..wu - wu / 8).filter(|&x| preto(px[y * wu + x])).count() * 10 >= (wu - 2 * (wu / 8)) * 9;
    let (mut l, mut rt, mut t, mut b) = (0, 0, 0, 0);
    while l < FUNDO && col_preta(l) {
        l += 1;
    }
    while rt < FUNDO && col_preta(wu - 1 - rt) {
        rt += 1;
    }
    while t < FUNDO && lin_preta(t) {
        t += 1;
    }
    while b < FUNDO && lin_preta(hu - 1 - b) {
        b += 1;
    }
    // tudo preto até o limite: é o conteúdo (app escuro), não margem
    let (l, rt, t, b) = (if l == FUNDO { 0 } else { l }, if rt == FUNDO { 0 } else { rt }, if t == FUNDO { 0 } else { t }, if b == FUNDO { 0 } else { b });
    let (nw, nh) = (wu - l - rt, hu - t - b);
    let mut out = if l + rt + t + b == 0 {
        px
    } else {
        let mut o = Vec::with_capacity(nw * nh);
        for y in t..t + nh {
            o.extend_from_slice(&px[y * wu + l..y * wu + l + nw]);
        }
        o
    };
    // cantos: o canto arredondado da janela de verdade (transparente na miniatura) vira a cor da mesma linha, mais para
    // dentro (a barra de título e o pé costumam ser lisos na horizontal)
    let q = ((r.max(8.0) * 1.6).ceil() as usize + 2).min(nw / 2 - 1).min(nh / 2 - 1);
    for y in 0..q {
        for (yy, x0, passo) in [(y, 0i32, 1i32), (y, nw as i32 - 1, -1), (nh - 1 - y, 0, 1), (nh - 1 - y, nw as i32 - 1, -1)] {
            let base = yy * nw;
            let cor = out[base + (x0 + passo * q as i32) as usize];
            if preto(cor) {
                continue;
            }
            for i in 0..q as i32 {
                let x = base + (x0 + passo * i) as usize;
                if preto(out[x]) {
                    out[x] = cor;
                } else {
                    break;
                }
            }
        }
    }
    (out, nw as i32, nh as i32)
}
/// o DWM está dando às janelas o canto do tema (o ajudante WacOSCantos desta versão instalado), não o de 8 px do Windows
fn cantos_dwm_ativos() -> bool {
    shell::setting("cantos_dwm", "0") == "1" && comum::cantos_dwm::instalado()
}
unsafe extern "system" fn canto_cb(w_: HWND, l: LPARAM) -> BOOL {
    let b = &mut *(l.0 as *mut (HWND, bool));
    if GetWindow(w_, GW_OWNER).unwrap_or_default() != b.0 {
        return TRUE;
    }
    let mut cl = [0u16; 32];
    let n = GetClassNameW(w_, &mut cl);
    if String::from_utf16_lossy(&cl[..n.max(0) as usize]) == "MacJanelaCanto" {
        b.1 = true;
        return FALSE;
    }
    TRUE
}
/// a foto da janela (miniatura do DWM numa janela nossa). show: a janela da foto aparece no lugar da janela (ao
/// minimizar, cobre o instante em que ela já sumiu e o compositor ainda não entrou)
/// a borda transparente da foto da janela inteira (pontos zerados), em cada lado, até `max` px: só conta a linha ou
/// coluna em que quase tudo (98%, no miolo) está zerado
fn medir_margens(px: &[u32], w_: i32, hh: i32, max: i32) -> (i32, i32, i32, i32) {
    let vazio = |c_: u32| c_ & 0xFF_FFFF == 0;
    let col = |x: i32| {
        let (y0, y1) = (hh / 8, hh - hh / 8);
        let n = (y0..y1).filter(|&y| vazio(px[(y * w_ + x) as usize])).count() as i32;
        n * 100 >= (y1 - y0) * 98
    };
    let row = |y: i32| {
        let (x0, x1) = (w_ / 8, w_ - w_ / 8);
        let n = (x0..x1).filter(|&x| vazio(px[(y * w_ + x) as usize])).count() as i32;
        n * 100 >= (x1 - x0) * 98
    };
    let l = (0..max.min(w_ / 4)).take_while(|&x| col(x)).count() as i32;
    let r = (0..max.min(w_ / 4)).take_while(|&x| col(w_ - 1 - x)).count() as i32;
    let t = (0..max.min(hh / 4)).take_while(|&y| row(y)).count() as i32;
    let b = (0..max.min(hh / 4)).take_while(|&y| row(hh - 1 - y)).count() as i32;
    (l, t, r, b)
}
unsafe extern "system" fn barra_cb(w_: HWND, l: LPARAM) -> BOOL {
    let b = &mut *(l.0 as *mut (HWND, HWND));
    if GetWindow(w_, GW_OWNER).unwrap_or_default() != b.0 {
        return TRUE;
    }
    let mut cl = [0u16; 32];
    let n = GetClassNameW(w_, &mut cl);
    if String::from_utf16_lossy(&cl[..n.max(0) as usize]) == "MacJanelaBarra" {
        b.1 = w_;
        return FALSE;
    }
    TRUE
}
// A miniatura da faixa tem fundo preto nas partes transparentes. Na cópia
// direta da tela esses pixels já foram compostos e o preto deve ser preservado.
fn colar_faixa(px: &mut [u32], largura: usize, faixa: &[u8], passo: usize, dx: i32, dy: i32, na_tela: bool) -> usize {
    let mut postos = 0;
    for (y, linha) in faixa.chunks_exact(passo).enumerate() {
        let ty = dy + y as i32;
        if ty < 0 || ty as usize >= px.len() / largura {
            continue;
        }
        for (x, bgra) in linha.chunks_exact(4).enumerate() {
            let tx = dx + x as i32;
            if tx < 0 || tx as usize >= largura {
                continue;
            }
            let cor = u32::from_le_bytes([bgra[0], bgra[1], bgra[2], 255]);
            if !na_tela && cor == 0xFF00_0000 {
                continue;
            }
            px[ty as usize * largura + tx as usize] = cor;
            postos += 1;
        }
    }
    postos
}

#[test]
fn faixa_do_dwm_preserva_o_fundo_e_recorta_as_bordas() {
    let mut px = [7; 4];
    let faixa = [9, 8, 7, 0, 0, 0, 0, 255, 1, 2, 3, 0, 4, 5, 6, 0];
    assert_eq!(colar_faixa(&mut px, 2, &faixa, 16, -1, 1, false), 1);
    assert_eq!(px, [7, 7, 7, 0xff03_0201]);
}

#[test]
fn faixa_da_tela_mantem_preto_opaco() {
    let mut px = [7; 4];
    let faixa = [9, 8, 7, 0, 0, 0, 0, 255];
    assert_eq!(colar_faixa(&mut px, 2, &faixa, 4, 0, -1, true), 1);
    assert_eq!(px, [0xff00_0000, 7, 7, 7]);
}

/// A faixa do Mac (janela separada, modo 1) não entra na foto da janela.
fn compoe_barra(h: HWND, px: &mut [u32], w_: i32, hh: i32, win: RECT) {
    unsafe {
        let mut b = (h, HWND::default());
        let _ = EnumWindows(Some(barra_cb), LPARAM(&mut b as *mut _ as isize));
        let barra = b.1;
        if barra.0.is_null() {
            return;
        }
        let mut br = RECT::default();
        if GetWindowRect(barra, &mut br).is_err() {
            return;
        }
        let (bw, bh) = (br.right - br.left, br.bottom - br.top);
        let (dx, dy) = (br.left - win.left, br.top - win.top);
        if bw <= 0 || bh <= 0 || bw > 16384 || bh > 16384 || dx < -bw || dy < -bh || dx >= w_ || dy >= hh {
            return;
        }
        // a faixa está à mostra, sem outra janela por cima dos botões e do título?
        let na_tela = IsWindowVisible(barra).as_bool()
            && [(br.left + 24, (br.top + br.bottom) / 2), ((br.left + br.right) / 2, (br.top + br.bottom) / 2)].iter().all(|&(x, y)| {
                let sob = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
                sob == barra || sob == h
            });
        // A faixa pertence à thread do aplicativo. PrintWindow nela pode
        // bloquear o Dock ao restaurar. A foto do DWM usa uma janela nossa.
        // Sem miniatura, a animação prossegue com a imagem original.
        if !na_tela {
            let origem = RECT { left: 0, top: 0, right: bw, bottom: bh };
            if let Some((foto, largura, _)) = crate::fotojanela::window(barra, origem, 0.0) {
                let postos = colar_faixa(px, w_ as usize, &foto, largura as usize * 4, dx, dy, false);
                log!("gênio: faixa composta na foto (DWM, {postos} px)");
            }
            return;
        }
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: bw, biHeight: -bh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        if let Ok(bm) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mdc, bm);
            if BitBlt(mdc, 0, 0, bw, bh, sdc, br.left, br.top, SRCCOPY | CAPTUREBLT).is_ok() {
                let _ = GdiFlush();
                let passo = bw as usize * 4;
                let src = std::slice::from_raw_parts(bits as *const u8, passo * bh as usize);
                let postos = colar_faixa(px, w_ as usize, src, passo, dx, dy, true);
                log!("gênio: faixa composta na foto (tela, {postos} px)");
            }
            SelectObject(mdc, old);
            let _ = DeleteObject(bm);
        }
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
    }
}
pub(crate) fn capture_raw(h: HWND, show: bool) -> Option<(Vec<u32>, i32, i32, f32)> {
    let st = s();
    if c().cap_th != 0 {
        hide_cap();
    }
    let cap = c().cap;
    if cap.0.is_null() {
        return None;
    }
    unsafe {
        let th = DwmRegisterThumbnail(cap, h).ok()?;
        c().cap_th = th;
        // issue #352: maximizada, o tamanho da miniatura já vem sem a borda, mas o recorte conta a partir da janela com ela.
        // Tirar a borda de novo deixava a foto menor, esticada até a área de trabalho, e no fim do gênio o conteúdo pulava
        // até 18 px. O recorte do window_area já é o certo para ela
        if let (false, Ok(sz)) = (st.a.maxed, DwmQueryThumbnailSourceSize(th)) {
            if let Some(r) = fonte_da_miniatura(sz) {
                st.a.src = r;
            }
        }
        // Proton VPN (10/12): já minimizada, a borda invisível é um palpite (7 px). Janelas sem ela (WinUI 3 com barra
        // própria) perdiam 7 px de conteúdo de cada lado, junto com os cantos arredondados (a foto saía quadrada) e
        // voltavam num lugar diferente do de verdade. Agora a foto pega a janela inteira e a borda transparente é medida
        // nela (medir_margens, logo depois da foto)
        let antes = st.a.src;
        let medir = !st.a.maxed && antes.left >= 0 && antes.top >= 0;
        if medir {
            if let Ok(sz) = DwmQueryThumbnailSourceSize(th) {
                st.a.src = RECT { left: 0, top: 0, right: sz.cx, bottom: sz.cy };
            }
        }
        let (w_, hh) = (st.a.src.right - st.a.src.left, st.a.src.bottom - st.a.src.top);
        if !(4..=16384).contains(&w_) || !(4..=16384).contains(&hh) {
            hide_cap();
            return None;
        }
        // a miniatura crua nunca aparece: de uma janela já minimizada ela vem com margem transparente e sem o canto do
        // tema (o canto ficava quadrado no começo do gênio, gravado em 10/12). Quem cobre o começo é a foto já tratada
        // (mostra_foto, logo abaixo)
        // Exceção (issue #414): com a animação do Windows desligada (o gênio desliga), o Windows não pergunta
        // HSHELL_GETMINRECT; o gênio começa pelo EVENT_SYSTEM_MINIMIZESTART, com a janela já saindo da tela. A foto leva
        // 30-60 ms e nesse meio-tempo não havia nada no lugar (a janela "piscava", 2-3 quadros gravados a 60 Hz). Já
        // minimizada, a miniatura crua fica à mostra até a foto cobrir (1-2 quadros, com o canto abaixo), em vez de sumir
        let cloak: i32 = if show && IsIconic(h).as_bool() { 0 } else { 1 };
        let _ = DwmSetWindowAttribute(cap, DWMWA_CLOAK, &cloak as *const _ as *const _, 4);
        // cantos arredondados também na foto (sem isto os cantos "ficavam pontudos" no começo do gênio: issue #28)
        let corner: u32 = if st.a.maxed && !crate::ampliar::canto_na_maximizada() { 1 } else { 2 };
        let _ = DwmSetWindowAttribute(cap, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        // com `medir` a miniatura inteira inclui a borda invisível: a janela de captura vai para a esquerda/cima dessa
        // borda (o palpite `antes`), para a miniatura à mostra bater com a janela de verdade (o PrintWindow não muda)
        let (dx, dy) = (antes.left - st.a.src.left, antes.top - st.a.src.top);
        let _ = SetWindowPos(cap, HWND_TOPMOST, st.a.win.left - dx, st.a.win.top - dy, w_, hh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let tp = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcSource: st.a.src,
            rcDestination: RECT { left: 0, top: 0, right: w_, bottom: hh },
            fVisible: true.into(),
            opacity: 255,
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        let _ = DwmUpdateThumbnailProperties(th, &tp);
        if show {
            dock::raise();
        }
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -hh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let mut got = None;
        if let Ok(bm) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mdc, bm);
            let p = std::slice::from_raw_parts(bits as *const u32, (w_ * hh) as usize);
            for tries in 0..2 {
                if tries > 0 {
                    let _ = DwmFlush();
                }
                if !PrintWindow(cap, mdc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool() {
                    continue;
                }
                let _ = GdiFlush();
                let any = (0..hh as usize).step_by(7).any(|y| (0..w_ as usize).step_by(7).any(|x| p[y * w_ as usize + x] & 0xFF_FFFF != 0));
                if any {
                    got = Some(p.to_vec());
                    break;
                }
            }
            SelectObject(mdc, old);
            let _ = DeleteObject(bm);
        }
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        let Some(mut px) = got else {
            hide_cap();
            return None;
        };
        let (mut w_, mut hh) = (w_, hh);
        if medir {
            let (l, tp, rt, bt) = medir_margens(&px, w_, hh, muldiv(16, GetDpiForWindow(h).max(96), 96));
            if l + rt < w_ / 2 && tp + bt < hh / 2 {
                let (nw, nh) = (w_ - l - rt, hh - tp - bt);
                if (l, tp, rt, bt) != (0, 0, 0, 0) {
                    let mut np = Vec::with_capacity((nw * nh) as usize);
                    for y in tp..tp + nh {
                        let o = (y * w_ + l) as usize;
                        np.extend_from_slice(&px[o..o + nw as usize]);
                    }
                    px = np;
                }
                // a janela de verdade ocupa o retângulo inteiro menos a borda medida
                let (ox, oy) = (st.a.win.left - antes.left, st.a.win.top - antes.top);
                st.a.win = RECT { left: ox + l, top: oy + tp, right: ox + w_ - rt, bottom: oy + hh - bt };
                st.a.src = RECT { left: l, top: tp, right: w_ - rt, bottom: hh - bt };
                (w_, hh) = (nw, nh);
                log!("gênio: borda transparente medida {l},{tp},{rt},{bt} (palpite era {},{},{},{})", antes.left, antes.top, w_ + l + rt - antes.right, hh + tp + bt - antes.bottom);
            } else {
                st.a.src = antes;
            }
        }
        compoe_barra(h, &mut px, w_, hh, st.a.win);
        // opaca, com os cantos arredondados das janelas do Windows 11 (maximizada não tem)
        let mut dpi = GetDpiForWindow(h);
        if dpi == 0 {
            dpi = 96;
        }
        let mut r = if st.a.maxed { 0.0 } else { 8.0 * dpi as f32 / 96.0 };
        if cantos_dwm_ativos() {
            // cantos do Mac pelo DWM (cantos_dwm=1): a janela de verdade tem o raio do tema (16 pt no Liquid Glass, 12 no
            // resto), também maximizada quando "Arredondar também as janelas maximizadas" está ligado. A foto usa o mesmo
            // raio, senão o canto troca de forma no começo e no fim do gênio (o mesmo do ampliar.rs, commit 59a068a9)
            if !st.a.maxed || crate::ampliar::canto_na_maximizada() {
                r = crate::ampliar::raio_janela(h);
            }
        } else if !st.a.maxed {
            // issue #56: janela com as "capas" de canto do Mac (MacJanelaCanto): canto de 12 pt (16 no Tahoe)
            let mut b = (h, false);
            let _ = EnumWindows(Some(canto_cb), LPARAM(&mut b as *mut _ as isize));
            if b.1 {
                r = (if liquid::on() { 16.0 } else { 12.0 }) * dpi as f32 / 96.0;
            }
        }
        px.iter_mut().for_each(|c_| *c_ |= 0xFF00_0000);
        // maximizada não tem margem: as linhas escuras de cima são conteúdo (o Chrome maximizado tem ~7 px escuros
        // acima das abas). Aparadas, a foto subia esses pixels e a janela de verdade "descia" no fim do gênio
        let (px, w_, hh) = if st.a.maxed { (px, w_, hh) } else { apara_borda_preta(px, w_, hh, r) };
        if !show {
            hide_cap();
        }
        Some((px, w_, hh, r))
    }
}
fn snap(h: HWND, show: bool) -> Option<(Vec<u32>, i32, i32)> {
    let (mut px, w_, hh, mut r) = capture_raw(h, show)?;
    let st = s();
    unsafe {
        let mut dpi = GetDpiForWindow(h);
        if dpi == 0 {
            dpi = 96;
        }
        // Discord (Mahdi, Ren, Giloca): os apps do WacOS no Tahoe/Golden Gate têm canto contínuo de 26 pt (16 no Golden
        // Gate e no Notas), transparente fora da curva; com o recorte de 8 px do Windows a foto ficava com os cantos
        // quadrados (e escuros) ao minimizar, fechar e restaurar. Nesses, o recorte segue o mesmo squircle
        if !st.a.maxed && liquid::on() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let exe = apps::exe_of_pid(pid).to_lowercase();
            let nome = exe.rsplit('\\').next().unwrap_or("").to_string();
            if nome.starts_with("wacos") && !nome.contains("shell") {
                let pt_ = if nome.contains("notes") || nome.contains("notas") || liquid::golden() { 16.0 } else { 26.0 };
                let rq = pt_ * dpi as f32 / 96.0;
                let sq = comum::squircle::perfil_sq(rq);
                let p_ = sq.p.ceil() as i32;
                let (wu, hu) = (w_ as usize, hh as usize);
                for y in 0..p_.min(hh / 2) {
                    for x in 0..p_.min(w_ / 2) {
                        let a = ((y as f32 + 0.5) - sq.y_at(x as f32 + 0.5) + 0.5).clamp(0.0, 1.0);
                        if a >= 1.0 {
                            continue;
                        }
                        let fade = |c_: &mut u32| {
                            let b = ((*c_ & 0xFF) as f32 * a) as u32;
                            let g = (((*c_ >> 8) & 0xFF) as f32 * a) as u32;
                            let rch = (((*c_ >> 16) & 0xFF) as f32 * a) as u32;
                            *c_ = ((255.0 * a) as u32) << 24 | rch << 16 | g << 8 | b;
                        };
                        let (x, y) = (x as usize, y as usize);
                        fade(&mut px[y * wu + x]);
                        fade(&mut px[y * wu + (wu - 1 - x)]);
                        fade(&mut px[(hu - 1 - y) * wu + x]);
                        fade(&mut px[(hu - 1 - y) * wu + (wu - 1 - x)]);
                    }
                }
                r = 0.0;
            }
        }
        if r > 0.0 {
            let rr = r.ceil() as i32;
            let (wu, hu) = (w_ as usize, hh as usize);
            for y in 0..rr.min(hh) {
                for x in 0..rr.min(w_) {
                    let (dx, dy) = (r - (x as f32 + 0.5), r - (y as f32 + 0.5));
                    let a = (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0);
                    if a >= 1.0 {
                        continue;
                    }
                    let fade = |c_: &mut u32| {
                        let b = ((*c_ & 0xFF) as f32 * a) as u32;
                        let g = (((*c_ >> 8) & 0xFF) as f32 * a) as u32;
                        let rch = (((*c_ >> 16) & 0xFF) as f32 * a) as u32;
                        *c_ = ((255.0 * a) as u32) << 24 | rch << 16 | g << 8 | b;
                    };
                    let (x, y) = (x as usize, y as usize);
                    fade(&mut px[y * wu + x]);
                    fade(&mut px[y * wu + (wu - 1 - x)]);
                    fade(&mut px[(hu - 1 - y) * wu + x]);
                    fade(&mut px[(hu - 1 - y) * wu + (wu - 1 - x)]);
                }
            }
            // issue #155: a miniatura do DWM não traz o contorno fino que o DWM desenha em volta da janela; sem ele na
            // foto, o contorno sumia de repente ao minimizar e aparecia de repente no fim do restaurar
            if !st.a.maxed {
                if let Some(cor) = cor_do_contorno(h) {
                    contorno(&mut px, w_, hh, r, cor);
                }
            }
        }
        if show {
            mostra_foto(&px, w_, hh, st.a.win);
        } else {
            hide_cap();
        }
        Some((px, w_, hh))
    }
}
/// o visual de referência do AddVisual (a interface base)
fn vis1(v: &Option<IDCompositionVisual2>) -> Option<IDCompositionVisual> {
    v.as_ref().and_then(|x| x.cast().ok())
}
fn mat4(m11: f32, m21: f32, m41: f32, m22: f32, m24: f32, m42: f32, m44: f32) -> Matrix4x4 {
    Matrix4x4 { M11: m11, M12: 0.0, M13: 0.0, M14: 0.0, M21: m21, M22: m22, M23: 0.0, M24: m24, M31: 0.0, M32: 0.0, M33: 1.0, M34: 0.0, M41: m41, M42: m42, M43: 0.0, M44: m44 }
}
/// true: o compositor está animando (o motor antigo não roda)
fn comp_start(h: HWND) -> bool {
    if !c().ok {
        return false;
    }
    let st = s();
    let t0 = anim::now();
    let Some((px, sw, sh)) = snap(h, !st.a.restore) else {
        log!("gênio (compositor): sem foto da janela; motor antigo");
        return false;
    };
    let t_snap = anim::now() - t0;
    if !st.a.restore {
        esconde_anexos(h); // a foto já tem a faixa; a de verdade some antes de o compositor entrar
    }
    // faixas de ~6 px de janela no nível 0 (em trapézio a borda é uma linha quebrada sem degraus); cada nível menor só
    // aparece com a janela já estreita e baixa no funil, com menos faixas
    // Efeito escala: a janela não se deforma, então uma faixa por nível basta (eram centenas de visuais animados para
    // uma escala só); os níveis menores encolhem nas duas direções. Placa integrada: faixas de ~10 px (issue #150)
    let escala = st.a.escala;
    let lado = st.a.lado;
    let comprido = lado.gira(st.a.win);
    let comprido = comprido.bottom - comprido.top; // da janela, na direção do Dock
    let leve = match shell::setting("genio_leve", "auto").as_str() {
        "1" => true,
        "0" => false,
        _ => c().leve,
    };
    let n0 = if escala {
        1
    } else if leve {
        (comprido / 10).clamp(16, 64)
    } else {
        (comprido / 6).clamp(24, 110)
    };
    let n_min = if leve { 8 } else { 10 };
    let strips_of = |lvl: usize| if escala { 1 } else if lvl == 0 { n0 } else { n_min.max((n0 as f32 * 0.55f32.powi(lvl as i32)).round() as i32) };
    let cm = c();
    cm.gen = cm.gen.wrapping_add(1);
    // só o nível 0 (a foto inteira) sobe agora; os menores e as médias são feitos na thread
    diag_grava("nivel0", &px, sw, sh);
    let (px, sw, sh) = lado.gira_foto(px, sw, sh);
    let Some(s0) = upload(&px, sw, sh) else {
        log!("gênio (compositor): superfície falhou; motor antigo");
        clear();
        return false;
    };
    cm.surf[0] = Some(s0);
    let mut md = Medias { gen: cm.gen, n: 0, px: vec![Vec::new(); MAX_LEVELS], w: vec![0; MAX_LEVELS], h: vec![0; MAX_LEVELS], strips: vec![0; MAX_LEVELS] };
    let mut dims = [(0i32, 0i32); MAX_LEVELS];
    let (mut lw, mut lh) = (sw, sh);
    cm.levels = 0;
    while cm.levels < MAX_LEVELS {
        let k = cm.levels;
        dims[k] = (lw, lh);
        md.w[k] = lw;
        md.h[k] = lh;
        md.strips[k] = strips_of(k);
        cm.levels += 1;
        if lw < 24 || (escala && lh < 24) {
            break;
        }
        lw = ((lw + 1) / 2).max(1); // as medidas de half
        if escala {
            lh = ((lh + 1) / 2).max(1); // as de half_v
        }
    }
    md.px[0] = px;
    md.n = cm.levels;
    let (dev, root) = (cm.dev.clone().unwrap(), cm.root.clone().unwrap());
    unsafe {
        let _ = root.SetTransform2(&lado.matriz()); // Dock de lado: o funil inteiro deitado
        // grupos de cada nível: o de baixo (o menor) primeiro, cada um por cima do anterior
        for k in (0..cm.levels).rev() {
            let Ok(v) = dev.CreateVisual() else {
                clear();
                return false;
            };
            let v: IDCompositionVisual2 = v.cast().unwrap();
            let refv = if k + 1 < cm.levels { cm.level[k + 1].clone() } else { None };
            let _ = root.AddVisual(&v, true, vis1(&refv).as_ref());
            cm.level[k] = Some(v);
        }
        let ovr = st.ov_rect;
        let _ = SetWindowPos(cm.wnd, HWND_TOPMOST, ovr.left, ovr.top, ovr.right - ovr.left, ovr.bottom - ovr.top, SWP_NOACTIVATE);
    }
    let d = st.a.dur;
    const K: usize = 28; // pontos por curva (Hermite entre eles: curva S profunda sem quebras)
    let mut total = 0;
    let restore = st.a.restore;
    let (ovx, ovy) = lado.origem(st.ov_rect.left as f32, st.ov_rect.top as f32);
    for lvl in 0..cm.levels {
        let n = strips_of(lvl);
        let mut prev: Option<IDCompositionVisual2> = None; // cada faixa entra por baixo da anterior
        let (lw2, lh2) = (dims[lvl].0 as f32, dims[lvl].1 as f32);
        for i in 0..n {
            let (v0, v1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            let (top, bot) = (v0 * lh2, v1 * lh2);
            let bh = bot - top;
            unsafe {
                let Ok(v) = dev.CreateVisual() else {
                    clear();
                    return false;
                };
                let v: IDCompositionVisual2 = v.cast().unwrap();
                if let Some(sf) = &c().surf[lvl] {
                    let _ = v.SetContent(sf);
                }
                // 1 linha por baixo da seguinte (as bordas batem; mais que isso a perspectiva pode virar do avesso)
                let clip = D2D_RECT_F { left: 0.0, top, right: lw2, bottom: if i + 1 < n { lh2.min(bot + 1.0) } else { bot } };
                let _ = v.SetClip2(&clip);
                // cada faixa vira um trapézio exato: em cima de L0 a R0 (altura ya), embaixo de L1 a R1 (yb), as mesmas
                // bordas das vizinhas: uma perspectiva só na altura
                let mut m = [[0f32; K]; 7];
                let (mut op, mut op2) = ([0f32; K], [0f32; K]);
                let (mut fades, mut fades2, mut low) = (false, false, false);
                for k in 0..K {
                    let t = k as f32 / (K - 1) as f32;
                    let pp = progresso(ritmo(t, escala, s().a.dur), restore, s().a.inicio);
                    let (mut l0, mut r0, ya, _) = strip_at(pp, v0, v0);
                    let (mut l1, mut r1, yb, _) = strip_at(pp, v1, v1);
                    l0 -= ovx;
                    r0 -= ovx;
                    l1 -= ovx;
                    r1 -= ovx;
                    let (ya, yb) = (ya - ovy, yb - ovy);
                    let w1 = (r1 - l1).max(0.05);
                    let w0 = (r0 - l0).max(0.3 * w1);
                    let hh = (w0 - w1) / w1;
                    let (a, b, e) = (w0, l1 - l0 + hh * l1, yb - ya + hh * yb);
                    m[0][k] = a / lw2;
                    m[1][k] = b / bh;
                    m[2][k] = l0 - b * top / bh;
                    m[3][k] = e / bh;
                    m[4][k] = hh / bh;
                    m[5][k] = ya - e * top / bh;
                    m[6][k] = 1.0 - hh * top / bh;
                    let sxk = (w0 + w1) / 2.0 / lw2;
                    let syk = ((yb - ya) / bh).max(0.0);
                    // escala deste nível na tela: abaixo de ~0,5 o filtro do compositor pula pixels; o nível menor assume
                    // (no efeito escala ele encolhe nas duas direções: vale a menor das duas)
                    let sk = if escala { sxk.min(syk) } else { sxk };
                    op2[k] = if lvl + 1 < c().levels { smooth(0.5, 0.65, sk) } else { 1.0 };
                    // o nível menor só aparece quando o de cima começa a sumir. Antes ficava inteiro por baixo desde o
                    // começo e, com faixas mais altas (bordas retas entre menos pontos), saía pelos cantos arredondados:
                    // o canto ficava quadrado no meio do gênio (Proton VPN, gravado em 10/12)
                    if lvl > 0 {
                        op2[k] *= 1.0 - smooth(0.64, 0.67, sk * 0.5);
                    }
                    // some quando a faixa fica baixa (a média por baixo assume); no efeito escala não há média
                    op[k] = if escala { op2[k] } else { op2[k] * smooth(0.3, 0.5, syk) };
                    fades2 |= op2[k] < 0.999;
                    fades |= op[k] < 0.999;
                    low |= !escala && syk < 0.5;
                }
                let (Ok(m3), Ok(fx)) = (dev.CreateMatrixTransform3D(), dev.CreateEffectGroup()) else {
                    clear();
                    return false;
                };
                let _ = m3.SetMatrix(&mat4(m[0][0], m[1][0], m[2][0], m[3][0], m[4][0], m[5][0], m[6][0]));
                let rc = [(0, 0), (1, 0), (3, 0), (1, 1), (1, 3), (3, 1), (3, 3)];
                for j in 0..7 {
                    if let Some(an) = curve(&m[j], d) {
                        let _ = m3.SetMatrixElement(rc[j].0, rc[j].1, &an);
                    }
                }
                // a transformação 3D direto na faixa (IDCompositionVisual3); pelo grupo de efeitos a faixa sumia
                let set3d = |vis: &IDCompositionVisual2| vis.cast::<IDCompositionVisual3>().map(|v3| v3.SetTransform(&m3).is_ok()).unwrap_or(false);
                if !set3d(&v) {
                    clear();
                    return false;
                }
                if fades {
                    if let Some(ao) = curve(&op, d) {
                        let _ = fx.SetOpacity(&ao);
                    }
                }
                let _ = v.SetEffect(&fx);
                let lvlv = c().level[lvl].clone().unwrap();
                let mut st_ = Strip { v: Some(v.clone()), v2: None, level: lvl };
                // a mesma faixa na cópia de linhas em média, logo por baixo (mesmo recorte e mesmo movimento)
                let v2 = if low { dev.CreateVisual().ok().map(|x| x.cast::<IDCompositionVisual2>().unwrap()) } else { None };
                if let Some(v2) = v2 {
                    if let Some(av) = &c().avg[lvl] {
                        let _ = v2.SetContent(av);
                    }
                    let _ = v2.SetClip2(&clip);
                    if let Ok(fx2) = dev.CreateEffectGroup() {
                        set3d(&v2);
                        if fades2 {
                            if let Some(ao) = curve(&op2, d) {
                                let _ = fx2.SetOpacity(&ao);
                            }
                        }
                        let _ = v2.SetEffect(&fx2);
                    }
                    let _ = lvlv.AddVisual(&v2, false, vis1(&prev).as_ref());
                    let _ = lvlv.AddVisual(&v, true, &v2);
                    prev = Some(v2.clone());
                    st_.v2 = Some(v2);
                } else {
                    let _ = lvlv.AddVisual(&v, false, vis1(&prev).as_ref());
                    prev = Some(v);
                }
                c().strips.push(st_);
                total += 1;
            }
        }
    }
    let t_strips = anim::now() - t0;
    if let Some(fx) = &c().fx {
        // some de todo ao entrar no Dock (e aparece do nada ao sair dele): issue #16
        let op: Vec<f32> = (0..K)
            .map(|k| {
                let t = k as f32 / (K - 1) as f32;
                let pp = progresso(ritmo(t, escala, s().a.dur), restore, s().a.inicio);
                fade_of(pp)
            })
            .collect();
        if let Some(ao) = curve(&op, d) {
            unsafe {
                let _ = fx.SetOpacity(&ao);
            }
        }
    }
    st.running = true;
    c().active = true;
    st.a.t0 = anim::now();
    unsafe {
        let _ = dev.Commit();
    }
    // as cópias em média e os níveis menores, fora desta thread (o preparo todo levava 115 ms: issue #29)
    let wnd = c().wnd.0 as isize;
    std::thread::spawn(move || {
        let mut job = md;
        for k in 1..job.n {
            let (p, w_, h_) = half(&job.px[k - 1], job.w[k - 1], job.h[k - 1]);
            let (p, h_) = if escala { half_v(&p, w_, h_) } else { (p, h_) };
            job.px[k] = p;
            job.w[k] = w_;
            job.h[k] = h_;
        }
        if job.n > 1 {
            diag_grava("nivel1", &job.px[1], job.w[1], job.h[1]);
        }
        if escala {
            post_medias(wnd, 1, Box::new(job)); // sem as médias de linhas (não há faixas baixas)
            return;
        }
        let niveis = Box::new(Medias { gen: job.gen, n: job.n, px: job.px.clone(), w: job.w.clone(), h: job.h.clone(), strips: job.strips.clone() });
        post_medias(wnd, 1, niveis);
        for k in 0..job.n {
            job.px[k] = row_avg(&job.px[k], job.w[k], job.h[k], job.strips[k]);
            if k == 0 {
                diag_grava("media0", &job.px[0], job.w[0], job.h[0]);
            }
        }
        post_medias(wnd, 0, Box::new(job));
    });
    unsafe {
        let _ = SetWindowPos(c().wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); // por cima da foto
    }
    dock::raise();
    if !restore {
        unsafe {
            let _ = DwmFlush();
        }
        hide_cap(); // o compositor já está na tela: a foto parada sai
    }
    // restaurar: a janela de verdade só volta no fim, por baixo do último quadro (nada cobre o resto da tela)
    agenda(T_END, (d * 1000.0).round() as u32 + 20);
    log!("gênio (compositor): {total} faixas em {} níveis, foto {sw}x{sh} em {t_snap:.1} ms, faixas até {t_strips:.1} ms, preparo {:.1} ms; o resto é com o DWM", c().levels, anim::now() - t0);
    dock::update();
    true
}
fn post_medias(wnd: isize, w_: usize, m: Box<Medias>) {
    // diagnóstico: bin\genio-sem-medias / genio-sem-niveis desligam as cópias (para achar qual muda o canto)
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        if dir.join(if w_ == 1 { "genio-sem-niveis" } else { "genio-sem-medias" }).exists() {
            return;
        }
    }
    let p = Box::into_raw(m);
    unsafe {
        if PostMessageW(HWND(wnd as *mut _), WM_GN_MEDIA, WPARAM(w_), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}
unsafe extern "system" fn comp_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let cm = c();
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_TIMER && h == cm.wnd {
        match w_.0 {
            T_BACK => {
                let _ = KillTimer(h, T_BACK);
                real_back();
                let _ = SetWindowPos(cm.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                dock::raise();
            }
            id => passo(id),
        }
        return LRESULT(0);
    }
    if m == WM_GN_PASSO && h == cm.wnd {
        // confere de novo: o timer ou outra animação podem ter chegado antes
        if let Some(id) = vencido(cm.prox, anim::now()) {
            passo(id);
        }
        return LRESULT(0);
    }
    if m == WM_GN_MEDIA && h == cm.wnd {
        // as cópias chegaram da thread: sobem para a placa e entram por baixo
        let md = Box::from_raw(l.0 as *mut Medias);
        if md.gen != cm.gen || !cm.active {
            return LRESULT(0);
        }
        if w_.0 == 1 {
            // os níveis menores
            for k in 1..md.n.min(cm.levels) {
                if cm.surf[k].is_none() {
                    cm.surf[k] = upload(&md.px[k], md.w[k], md.h[k]);
                }
            }
            for st in &cm.strips {
                if st.level > 0 {
                    if let (Some(v), Some(sf)) = (&st.v, &cm.surf[st.level]) {
                        let _ = v.SetContent(sf);
                    }
                }
            }
        } else {
            for k in 0..md.n.min(cm.levels) {
                if cm.avg[k].is_none() {
                    cm.avg[k] = upload(&md.px[k], md.w[k], md.h[k]);
                }
            }
            for st in &cm.strips {
                if let (Some(v2), Some(av)) = (&st.v2, &cm.avg[st.level]) {
                    let _ = v2.SetContent(av);
                }
            }
        }
        if let Some(d) = &cm.dev {
            let _ = d.Commit();
        }
        log!("gênio (compositor): {} na tela {:.0} ms depois do começo", if w_.0 == 1 { "níveis menores" } else { "médias" }, anim::now() - s().a.t0);
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w_, l)
}
// ---------------------------------------------------------------- motor antigo: uma faixa de cada vez, quadro a quadro
/// o tempo da animação (0..1) virado em progresso: com as "Animações líquidas" uma mola do rust-glass sem quique
/// (criticamente amortecida, período = a duração), senão a curva de sempre
fn ritmo(t: f32, escala: bool, dur: f32) -> f32 {
    if comum::liquido::em_tudo() && !anim::reduce_motion() {
        let d = dur.max(0.05);
        return (anim::spring(t.clamp(0.0, 1.0) * d, d, 1.0) / anim::spring(d, d, 1.0)).min(1.0);
    }
    if escala {
        anim::ease(t)
    } else {
        t
    }
}
/// 0 = janela na tela, 1 = no Dock, saindo de `inicio`
fn progresso(u: f32, restore: bool, inicio: f32) -> f32 {
    if restore {
        inicio * (1.0 - u)
    } else {
        inicio + (1.0 - inicio) * u
    }
}
fn frame() {
    let st = s();
    if st.a.settle_at > 0.0 {
        if anim::now() - st.a.settle_at > 260.0 {
            finish(); // a janela já redesenhou atrás
        }
        return;
    }
    let t = (((anim::now() - st.a.t0) / 1000.0) as f32 / st.a.dur.max(0.05)).min(1.0);
    let p = progresso(ritmo(t, st.a.escala, st.a.dur), st.a.restore, st.a.inicio); // 0 = janela na tela, 1 = no Dock
    if st.a.restore && t >= 0.4 {
        real_back(); // volta cedo, escondida: tem tempo de redesenhar
    }
    let n = st.a.n;
    let lado = st.a.lado;
    let src = lado.gira(st.a.src);
    let shs = src.bottom - src.top;
    let ovr = st.ov_rect;
    for i in 0..n {
        let (v0, v1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
        let (l, r, ya, yb) = strip_at(p, v0, v1);
        let fonte = (src.left as f32, src.right as f32, src.top as f32 + (v0 * shs as f32).round(), src.top as f32 + (v1 * shs as f32).round());
        let (fl, ft, fr, fb) = lado.desgira(fonte);
        // as faixas se encostam na direção do Dock: para fora nela, arredondado na outra
        let (dl, dt, dr, db) = lado.desgira((l.round(), r.round(), ya.floor(), yb.ceil()));
        let tp = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcSource: RECT { left: fl as i32, top: ft as i32, right: fr as i32, bottom: fb as i32 },
            rcDestination: RECT { left: dl as i32 - ovr.left, top: dt as i32 - ovr.top, right: dr as i32 - ovr.left, bottom: db as i32 - ovr.top },
            fVisible: (yb - ya >= 0.2 && r - l >= 1.0).into(),
            opacity: (255.0 * fade_of(p)).round() as u8, // some de todo ao entrar no Dock
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        if let Some(&th) = st.a.strips.get(i as usize).filter(|t| **t != 0) {
            unsafe {
                let _ = DwmUpdateThumbnailProperties(th, &tp);
            }
        }
    }
    if t >= 1.0 {
        if st.a.restore {
            real_back();
            st.a.settle_at = anim::now(); // o último quadro fica até a janela redesenhar
        } else {
            finish();
        }
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_GN_FRAME {
        ui::frame_ack(h, WM_GN_FRAME);
        if s().running {
            frame();
        }
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w_, l)
}
fn mon_info(m: HMONITOR) -> MONITORINFO {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(m, &mut mi);
    }
    mi
}
fn muldiv(a: i32, b: u32, c_: i32) -> i32 {
    (a as i64 * b as i64 / c_ as i64) as i32
}
/// retângulo visível da janela na tela, mesmo minimizada. Encaixada (meia tela) ou ajustada, a posição "normal" do
/// Windows é a de antes do encaixe: vale a lembrada de quando ela minimizou (issue #8 e #16)
fn window_area(h: HWND) -> Option<(RECT, RECT)> {
    let st = s();
    unsafe {
        let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        GetWindowPlacement(h, &mut wp).ok()?;
        let mi = mon_info(MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST));
        let (dx, dy) = (mi.rcWork.left - mi.rcMonitor.left, mi.rcWork.top - mi.rcMonitor.top);
        let full = RECT { left: wp.rcNormalPosition.left + dx, top: wp.rcNormalPosition.top + dy, right: wp.rcNormalPosition.right + dx, bottom: wp.rcNormalPosition.bottom + dy };
        // issue #153: WPF_RESTORETOMAXIMIZED só vale com a janela minimizada. Na tela, ele é o que sobrou da última vez
        // que ela minimizou maximizada: maximizada, restaurada ("Restaurar tamanho") e minimizada de novo, o gênio a
        // tratava como maximizada (a área de trabalho inteira, sem canto: a foto saía quadrada). Na tela vale o IsZoomed
        let maxed = if IsIconic(h).as_bool() { wp.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0 } else { IsZoomed(h).as_bool() };
        let mut dpi = GetDpiForWindow(h);
        if dpi == 0 {
            dpi = 96;
        }
        let border = if maxed { 0 } else { muldiv(7, dpi, 96) }; // a borda invisível das janelas normais
        let mut vis = if maxed { mi.rcWork } else { RECT { left: full.left + border, top: full.top, right: full.right - border, bottom: full.bottom - border } };
        // a miniatura tem o tamanho da janela inteira: a fonte é a parte visível dela
        // a borda de verdade da maximizada: os 8 pt fixos davam 10 px em 125%, e o Windows usa 9
        let m8 = GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        let fw = if maxed { mi.rcWork.right - mi.rcWork.left + 2 * m8 } else { full.right - full.left };
        let fh = if maxed { mi.rcWork.bottom - mi.rcWork.top + 2 * m8 } else { full.bottom - full.top };
        let mut inset = if maxed { m8 } else { border };
        let mut src = RECT { left: inset, top: if maxed { inset } else { 0 }, right: fw - inset, bottom: fh - inset };
        // ainda na tela (pergunta do Windows ou aviso pré-minimizar da DLL): o lugar de verdade manda
        let mut wr = RECT::default();
        let mut fb = RECT::default();
        let on_screen = GetWindowRect(h, &mut wr).is_ok() && wr.left > -30000 && wr.top > -30000;
        if !maxed
            && on_screen
            && IsWindowVisible(h).as_bool()
            && DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_ok()
            && fb.right > fb.left
            && fb.bottom > fb.top
            && fb.left >= wr.left
            && fb.top >= wr.top
        {
            vis = fb;
            inset = fb.left - wr.left;
            src = RECT { left: inset, top: fb.top - wr.top, right: (wr.right - wr.left) - (wr.right - fb.right), bottom: (wr.bottom - wr.top) - (wr.bottom - fb.bottom) };
            if st.lembradas.len() > 128 {
                st.lembradas.clear();
            }
            st.lembradas.insert(h.0 as isize, Lembrada { normal: wp.rcNormalPosition, vis, src, inset });
        } else if !maxed && IsIconic(h).as_bool() {
            if let Some(l) = st.lembradas.get(&(h.0 as isize)).filter(|l| l.normal == wp.rcNormalPosition) {
                if vis != l.vis {
                    log!("gênio: volta para onde a janela estava ({},{} {}x{}), não para a posição normal", l.vis.left, l.vis.top, l.vis.right - l.vis.left, l.vis.bottom - l.vis.top);
                }
                vis = l.vis;
                src = l.src;
                inset = l.inset;
            }
        }
        st.a.inset = inset;
        st.a.maxed = maxed;
        (vis.right > vis.left && vis.bottom > vis.top).then_some((vis, src))
    }
}
/// a parte visível dentro da miniatura de tamanho `sz` (tira a borda invisível `inset`). Maximizada: no Windows 11
/// (build 26300; Edge e uma janela Win32 medidos) o DwmQueryThumbnailSourceSize dá só a área visível (1920x1047), mas a
/// origem da fonte continua no canto da janela inteira (com a borda). `sz - inset` cortava conteúdo à direita e embaixo e
/// a foto saía esticada (pulava na troca janela -> foto -> funil, issue #414). Começo na borda e o tamanho visível vale
/// nos dois casos (com ou sem a borda no tamanho informado)
fn fonte_da_miniatura(sz: SIZE) -> Option<RECT> {
    let st = s();
    let ins = st.a.inset;
    if st.a.maxed {
        let (vw, vh) = (st.a.win.right - st.a.win.left, st.a.win.bottom - st.a.win.top);
        return (vw > 0 && vh > 0).then(|| RECT { left: ins, top: ins, right: ins + vw, bottom: ins + vh });
    }
    (sz.cx > 2 * ins && sz.cy > 2 * ins).then(|| RECT { left: ins, top: 0, right: sz.cx - ins, bottom: sz.cy - ins })
}
fn thumb_props(src: RECT, dst: RECT) -> DWM_THUMBNAIL_PROPERTIES {
    DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
        rcSource: src,
        rcDestination: dst,
        fVisible: true.into(),
        opacity: 255,
        fSourceClientAreaOnly: false.into(),
        ..Default::default()
    }
}
/// cópia viva da tela por baixo do gênio: a mesa e as janelas visíveis (de baixo para cima), menos a que anima
fn build_replica(except: HWND) {
    let st = s();
    let (mut desk, mut wins) = (Vec::new(), Vec::new());
    unsafe {
        let mut w_ = GetTopWindow(None).unwrap_or_default();
        while !w_.0.is_null() {
            let next = GetWindow(w_, GW_HWNDNEXT).unwrap_or_default();
            if w_ != except && w_ != st.ov && IsWindowVisible(w_).as_bool() && !IsIconic(w_).as_bool() {
                let mut cl = [0u16; 32];
                let n = GetClassNameW(w_, &mut cl);
                let cls = String::from_utf16_lossy(&cl[..n.max(0) as usize]);
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(w_, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
                let mut r = RECT::default();
                let _ = GetWindowRect(w_, &mut r);
                let on = r.left < st.ov_rect.right && r.right > st.ov_rect.left && r.top < st.ov_rect.bottom && r.bottom > st.ov_rect.top;
                if mesa::is_desk_class(&cls) {
                    desk.push(w_);
                } else if !apps::is_shell_window(w_) && cloaked == 0 && on {
                    wins.push(w_); // Dock e barra de menus ficam de verdade, por cima
                }
            }
            w_ = next;
        }
        for &w_ in desk.iter().rev().chain(wins.iter().rev()) {
            let Ok(th) = DwmRegisterThumbnail(st.ov, w_) else { continue };
            let mut wr = RECT::default();
            let _ = GetWindowRect(w_, &mut wr);
            let mut vis = wr;
            let _ = DwmGetWindowAttribute(w_, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32); // sem a borda invisível
            let o = st.ov_rect;
            let p = thumb_props(RECT { left: vis.left - wr.left, top: vis.top - wr.top, right: vis.right - wr.left, bottom: vis.bottom - wr.top }, RECT { left: vis.left - o.left, top: vis.top - o.top, right: vis.right - o.left, bottom: vis.bottom - o.top });
            let _ = DwmUpdateThumbnailProperties(th, &p);
            st.a.replica.push(th);
        }
    }
}
/// a sombra do Mac e a faixa da barra (janelas à parte, da DLL das janelas) somem já ao minimizar. Quem as esconde é a
/// thread do app, quando ela vê a janela minimizada; num app lento (Proton VPN, WinUI 3) a sombra ficava na tela uns
/// quadros, com o recorte quadrado da janela no meio, por baixo do gênio (o "quadradinho" no canto, 10/12). A DLL as
/// mostra de novo sozinha quando a janela volta
unsafe extern "system" fn esconde_anexo(w_: HWND, l: LPARAM) -> BOOL {
    let dona = HWND(l.0 as *mut _);
    let mut cl = [0u16; 32];
    let n = GetClassNameW(w_, &mut cl);
    let cls = String::from_utf16_lossy(&cl[..n.max(0) as usize]);
    let dela = match cls.as_str() {
        "MacJanelaSombra" => GetPropW(w_, w!("MacSombraDono")).0 == dona.0 || GetWindow(w_, GW_OWNER).unwrap_or_default() == dona,
        "MacJanelaBarra" => GetWindow(w_, GW_OWNER).unwrap_or_default() == dona,
        _ => false,
    };
    if dela && IsWindowVisible(w_).as_bool() {
        let _ = ShowWindowAsync(w_, SW_HIDE);
    }
    TRUE
}
fn esconde_anexos(h: HWND) {
    unsafe {
        let _ = EnumWindows(Some(esconde_anexo), LPARAM(h.0 as isize));
    }
}
fn minimize_ja_em_curso(fase: i32) -> bool {
    fase == 1
}
fn restore_ja_em_curso(fase: i32) -> bool {
    fase == 2
}
#[allow(clippy::too_many_arguments)]
fn progresso_reverso(
    running: bool,
    same_target: bool,
    old_restore: bool,
    new_restore: bool,
    old_real_back: bool,
    t_norm: f32,
    escala: bool,
    dur: f32,
    inicio: f32,
) -> Option<f32> {
    if !running || !same_target || old_restore == new_restore {
        return None;
    }
    if old_restore && old_real_back {
        return Some(0.0);
    }
    Some(progresso(ritmo(t_norm.clamp(0.0, 1.0), escala, dur), old_restore, inicio))
}
fn start(h: HWND, slot: RECT, restore: bool) {
    let st = s();
    // a faixa só some depois da foto (comp_start): escondida antes, a foto saía sem ela e o gênio mostrava a
    // barra de título do próprio app (iCloud, 14/12/2026). No motor antigo ela some logo abaixo, antes das faixas
    // "Animações líquidas": minimizar e voltar no meio da outra sai de onde ela estava (interrompível)
    let t_prev = (((anim::now() - st.a.t0) / 1000.0) as f32 / st.a.dur.max(0.05)).clamp(0.0, 1.0);
    // a volta do meio do caminho continua sendo só das "Animações líquidas" (como antes)
    let volta = progresso_reverso(
        st.running && comum::liquido::em_tudo(),
        st.a.target == h,
        st.a.restore,
        restore,
        st.a.real_back,
        t_prev,
        st.a.escala,
        st.a.dur,
        st.a.inicio,
    );
    if st.running {
        if st.a.target == h && st.a.restore && !restore {
            st.a.real_back = true;
        }
        // uma de cada vez
        if c().active {
            finish_comp();
        } else {
            finish();
        }
    }
    if crate::genio_gpu::is_active() {
        crate::genio_gpu::finish();
    }
    let area = window_area(h);
    let Some((vis, src)) = area.filter(|_| slot.right > slot.left) else {
        if !restore {
            esconde_anexos(h);
        }
        if restore {
            shell::restaurar(h);
            unsafe {
                let _ = SetForegroundWindow(h);
            }
        }
        return;
    };
    st.ov_rect = mon_info(unsafe { MonitorFromRect(&vis, MONITOR_DEFAULTTONEAREST) }).rcMonitor;
    {
        // issue #336: janela no segundo monitor e o Dock no principal: a camada do gênio cobria só o monitor da
        // janela, e a animação sumia no meio do caminho. Agora cobre os dois monitores.
        let ms = mon_info(unsafe { MonitorFromRect(&slot, MONITOR_DEFAULTTONEAREST) }).rcMonitor;
        let o = st.ov_rect;
        st.ov_rect = RECT { left: o.left.min(ms.left), top: o.top.min(ms.top), right: o.right.max(ms.right), bottom: o.bottom.max(ms.bottom) };
    }
    let (inset, maxed) = (st.a.inset, st.a.maxed); // calculados pelo window_area
    if !restore {
        st.last_min_at = anim::now();
        st.last_min_hwnd = h;
    }
    let escala = shell::setting("minimizar_efeito", "genio") == "escala";
    // o efeito escala encolhe para qualquer lado sem girar nada
    let lado = if escala { Lado::Baixo } else { Lado::de(dock::posicao(), &vis, &slot) };
    let deitada = lado.gira(vis);
    GENIO_ALVO.store(h.0 as isize, std::sync::atomic::Ordering::Relaxed);
    st.a = Anim { target: h, win: vis, slot, src, restore, inset, maxed, escala, lado, dur: DURATION * anim::velocidade(), n: ((deitada.bottom - deitada.top) / 5).clamp(24, MAX_STRIPS), inicio: volta.unwrap_or(if restore { 1.0 } else { 0.0 }), ..Default::default() };
    let motor = shell::setting("genio_motor", "composicao");
    if !escala && motor == "gpu" && comp_init(shell::inst()) && crate::genio_gpu::start(shell::inst(), h, st.ov_rect, restore) {
        return;
    }
    if (motor == "composicao" || motor == "gpu") && comp_start(h) {
        return;
    }
    if !restore {
        esconde_anexos(h);
    }
    let o = st.ov_rect;
    unsafe {
        let _ = SetWindowPos(st.ov, HWND_TOPMOST, o.left, o.top, o.right - o.left, o.bottom - o.top, SWP_NOACTIVATE);
        let mut whole = 0isize;
        if !restore && IsIconic(h).as_bool() {
            // já sumiu (sem a pergunta do Windows): a janela inteira na hora
            if let Ok(th) = DwmRegisterThumbnail(st.ov, h) {
                whole = th;
                let _ = DwmUpdateThumbnailProperties(th, &thumb_props(src, RECT { left: vis.left - o.left, top: vis.top - o.top, right: vis.right - o.left, bottom: vis.bottom - o.top }));
                let _ = ShowWindow(st.ov, SW_SHOWNOACTIVATE);
                dock::raise();
            }
        }
        for _ in 0..st.a.n {
            st.a.strips.push(DwmRegisterThumbnail(st.ov, h).unwrap_or(0));
        }
        if let Some(&t0) = st.a.strips.first().filter(|t| **t != 0) {
            // o tamanho de verdade da miniatura manda no recorte
            if let (false, Ok(sz)) = (st.a.maxed, DwmQueryThumbnailSourceSize(t0)) {
                if let Some(r) = fonte_da_miniatura(sz) {
                    st.a.src = r;
                }
            }
        }
        st.running = true;
        st.a.t0 = anim::now();
        frame();
        let _ = ShowWindow(st.ov, SW_SHOWNOACTIVATE);
        if whole != 0 {
            let _ = DwmFlush();
            let _ = DwmUnregisterThumbnail(whole); // as faixas já estão no lugar
        }
    }
    dock::raise(); // o Dock por cima: a janela entra nele
    ui::frame_clock(st.ov, WM_GN_FRAME, true);
    dock::update(); // o Dock já abre (ou fecha) o espaço, aos poucos
}
fn wanted(h: HWND) -> bool {
    unsafe {
        if h.0.is_null() || apps::is_shell_window(h) || GetAncestor(h, GA_ROOT) != h || crate::janelas::fora_de_tudo(h) || crate::shell::native_for(h, "native_animation_apps") {
            return false;
        }
        let st = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        // janelas de moldura própria (Chromium maximizado, ChatGPT, Spotify...) vêm sem WS_CAPTION: o gênio as recusava e
        // elas sumiam sem animação. Quem tem o botão de minimizar também vale (como no #494 da edição C++)
        !ex.contains(WS_EX_TOOLWINDOW) && st.0 & (WS_CAPTION.0 | WS_MINIMIZEBOX.0) != 0 && !frameless_overlay(st, ex) && !jogo_sem_animacao(h)
    }
}
/// issue #658: a floating panel with no native frame (the Recordly HUD) is mostly transparent, and the snapshot is made
/// opaque, so the empty area around it showed up as a black box. The open animation already skips these windows
fn frameless_overlay(st: WINDOW_STYLE, ex: WINDOW_EX_STYLE) -> bool {
    let framed = st.0 & WS_CAPTION.0 == WS_CAPTION.0 || st.contains(WS_THICKFRAME);
    !framed && (ex.contains(WS_EX_TOPMOST) || ex.contains(WS_EX_LAYERED))
}
fn is_frameless_overlay(h: HWND) -> bool {
    unsafe { frameless_overlay(WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32), WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32)) }
}
/// jogo (pela classe da janela ou pelo programa): com "Animar jogos ao minimizar" desligado (o padrão), o jogo
/// minimiza e volta na hora, sem o gênio/escala; no Alt+Tab de um jogo em tela cheia não se espera a animação acabar
fn jogo_sem_animacao(h: HWND) -> bool {
    if shell::setting("genio_jogos", "0") == "1" {
        return false;
    }
    if crate::jogos::classe_de_jogo(&shell::class_name(h)) {
        return true;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let path = apps::exe_of_pid(pid);
    !path.is_empty() && crate::jogos::programa_de_jogo(&path)
}
fn paused() -> bool {
    (s().pause_until.wrapping_sub(unsafe { GetTickCount() }) as i32) > 0
}
/// gesto de 3 dedos para baixo / Win+M: várias janelas diferentes minimizando em rajada (<180 ms) — pausa o gênio para
/// não travar nem atropelar as animações
fn burst_minimize(h: HWND) -> bool {
    let st = s();
    let now = anim::now();
    let rapid = h != st.last_min_hwnd
        && ((st.running && !st.a.restore && st.a.target != h && now - st.a.t0 < 250.0)
            || (st.last_min_at > 0.0 && now - st.last_min_at < 180.0));
    if rapid {
        if st.running {
            if c().active {
                finish_comp();
            } else {
                finish();
            }
        }
        pause(900);
        log!("gênio: várias janelas minimizando juntas; pausado");
        return true;
    }
    false
}
unsafe extern "system" fn on_minimize(hk: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, a: i32, b: u32, c_: u32) {
    if obj != OBJID_WINDOW.0 || ev != EVENT_SYSTEM_MINIMIZESTART {
        return;
    }
    on_minimize_(hk, ev, h, obj, a, b, c_);
    // a capa (se apareceu) sai: no quadro seguinte ao gênio, ou já, se esta minimização não tem gênio
    capa_esconde(s().running && s().a.target == h);
}
unsafe fn on_minimize_(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || ev != EVENT_SYSTEM_MINIMIZESTART || !wanted(h) {
        return;
    }
    let oculta = apps::is_hidden(h);
    if revelar::owns(h) || (oculta && !apps::oculta_com_genio(h)) || paused() {
        return; // Ocultar: só a da frente vai pelo gênio; Win+D: sem o gênio
    }
    if minimize_ja_em_curso(phase(h)) {
        log!("gênio: aviso de minimizou {:.1} ms depois do começo", anim::now() - s().a.t0);
        return; // já começou pela pergunta do Windows
    }
    if burst_minimize(h) {
        return;
    }
    let slot = if oculta { dock::app_icon_target(h) } else { dock::minimize_target(h) };
    if slot.right > slot.left {
        start(h, slot, false);
    }
}
// O valor salvo do usuário. O que está em vigor pode ser o que um Shell fechado à força (ou que caiu) deixou:
// a animação do Windows ficava desligada até sair da conta, mesmo com o gênio desligado (#449).
fn min_animate_salvo() -> Option<bool> {
    use comum::windows::Win32::System::Registry::*;
    let mut b = [0u16; 8];
    let mut n = (b.len() * 2) as u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Control Panel\\Desktop\\WindowMetrics"), w!("MinAnimate"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut n)).ok().ok()?;
    }
    let t = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(0)]);
    Some(t.trim().parse::<i32>().unwrap_or(0) != 0)
}
// o gênio liga e desliga pelo Ajustes na hora, sem reiniciar o Shell (#404, #448)
static LIGADO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static COMP_INICIADO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Reduzir movimento: sem o gênio (a janela minimiza e volta como no Windows, sem deformar e deslizar até o Dock)
fn ligado() -> bool {
    LIGADO.load(std::sync::atomic::Ordering::Relaxed) && !anim::reduce_motion()
}
// ---------------------------------------------------------------------------
// capa: a janela da frente já pronta para cobrir o próprio lugar no instante em que minimiza.
// Sem a WacOSWindow.dll (Ajustes > janelas do Mac desligado), o Shell só sabe da minimização pelo
// EVENT_SYSTEM_MINIMIZESTART, com a janela já saindo da tela; até a miniatura do gênio entrar (6-9 ms de preparo, mais
// a fila da thread da interface) a tela mostrava o que estava atrás por 1 a 4 quadros (gravado a 60 Hz: a janela
// "piscava" e só depois o gênio começava). Aqui, numa thread só para isso, a miniatura do DWM da janela da frente já
// fica registrada numa janela escondida, com o lugar dela sempre atualizado; ao minimizar basta mostrá-la (uma
// chamada), e a interface a esconde quando o gênio já está na tela (ou na hora, se não houver gênio)
const WM_CAPA_ESCONDE: u32 = WM_APP + 1;
const WM_CAPA_ESCONDE_DEPOIS: u32 = WM_APP + 2;
const T_CAPA: usize = 1;
static CAPA_WND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// a janela que o gênio está animando (começou pela pergunta do Windows ou pelo aviso da DLL): a capa não entra
static GENIO_ALVO: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
#[derive(Default)]
struct Capa {
    wnd: HWND,
    fg: HWND,
    th: isize,
    rect: RECT,
    loc: HWINEVENTHOOK,
}
thread_local! {
    static CAPA: std::cell::RefCell<Capa> = std::cell::RefCell::new(Capa::default());
}
fn capa_elegivel(h: HWND) -> bool {
    unsafe {
        if h.0.is_null() || GetAncestor(h, GA_ROOT) != h || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == std::process::id() {
            return false;
        }
        let st = GetWindowLongW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        ex & WS_EX_TOOLWINDOW.0 == 0 && st & (WS_CAPTION.0 | WS_MINIMIZEBOX.0) != 0
    }
}
/// o lugar da janela na tela (só enquanto ela está na tela de verdade)
fn capa_lugar(c: &mut Capa) {
    let mut r = RECT::default();
    unsafe {
        if !IsIconic(c.fg).as_bool() && GetWindowRect(c.fg, &mut r).is_ok() && r.left > -30000 && r.top > -30000 && r.right > r.left && r.bottom > r.top {
            c.rect = r;
        }
    }
}
fn capa_esconde_ja(c: &mut Capa) {
    unsafe {
        let _ = KillTimer(c.wnd, T_CAPA);
        let _ = ShowWindow(c.wnd, SW_HIDE);
        if c.th != 0 {
            let tp = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE, fVisible: false.into(), ..Default::default() };
            let _ = DwmUpdateThumbnailProperties(c.th, &tp);
        }
    }
}
/// outra janela na frente: a miniatura passa a ser dela, e o lugar dela é acompanhado (só os avisos do programa dela)
fn capa_frente(h: HWND) {
    CAPA.with(|c| {
        let c = &mut *c.borrow_mut();
        if h == c.fg {
            return;
        }
        unsafe {
            if c.th != 0 {
                capa_esconde_ja(c);
                let _ = DwmUnregisterThumbnail(c.th);
                c.th = 0;
            }
            if !c.loc.is_invalid() {
                let _ = UnhookWinEvent(c.loc);
                c.loc = HWINEVENTHOOK::default();
            }
            c.fg = HWND::default();
            c.rect = RECT::default();
            if !capa_elegivel(h) {
                return;
            }
            let Ok(th) = DwmRegisterThumbnail(c.wnd, h) else { return };
            c.th = th;
            c.fg = h;
            capa_lugar(c);
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            c.loc = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(capa_evento), pid, 0, WINEVENT_OUTOFCONTEXT);
        }
    });
}
fn capa_mostra(h: HWND) {
    CAPA.with(|c| {
        let c = &mut *c.borrow_mut();
        if h != c.fg || c.th == 0 || c.rect.right <= c.rect.left || !ligado() || GENIO_ALVO.load(std::sync::atomic::Ordering::Relaxed) == h.0 as isize {
            return;
        }
        unsafe {
            // só a parte dentro do monitor dela (a maximizada passa uns pixels para o monitor vizinho)
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromRect(&c.rect, MONITOR_DEFAULTTONEAREST), &mut mi);
            let m = mi.rcMonitor;
            let r = c.rect;
            let v = RECT { left: r.left.max(m.left), top: r.top.max(m.top), right: r.right.min(m.right), bottom: r.bottom.min(m.bottom) };
            if v.right <= v.left || v.bottom <= v.top {
                return;
            }
            let tp = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                rcSource: RECT { left: v.left - r.left, top: v.top - r.top, right: v.right - r.left, bottom: v.bottom - r.top },
                rcDestination: RECT { left: 0, top: 0, right: v.right - v.left, bottom: v.bottom - v.top },
                fVisible: true.into(),
                opacity: 255,
                fSourceClientAreaOnly: false.into(),
                ..Default::default()
            };
            let _ = DwmUpdateThumbnailProperties(c.th, &tp);
            let _ = SetWindowPos(c.wnd, HWND_TOPMOST, v.left, v.top, v.right - v.left, v.bottom - v.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            // rede de segurança: se a interface não avisar, some sozinha
            SetTimer(c.wnd, T_CAPA, 300, None);
        }
    });
}
unsafe extern "system" fn capa_evento(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 {
        return;
    }
    match ev {
        EVENT_SYSTEM_FOREGROUND => capa_frente(h),
        EVENT_SYSTEM_MINIMIZESTART => capa_mostra(h),
        EVENT_OBJECT_LOCATIONCHANGE => CAPA.with(|c| {
            let c = &mut *c.borrow_mut();
            if h == c.fg {
                capa_lugar(c);
            }
        }),
        _ => {}
    }
}
unsafe extern "system" fn capa_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_CAPA_ESCONDE | WM_CAPA_ESCONDE_DEPOIS | WM_TIMER => {
            if m == WM_CAPA_ESCONDE_DEPOIS {
                let _ = DwmFlush(); // o gênio já foi entregue ao DWM: some no quadro seguinte, sem buraco entre os dois
            }
            CAPA.with(|c| capa_esconde_ja(&mut c.borrow_mut()));
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
fn capa_inicia(hi: HINSTANCE) {
    if CAPA_WND.load(std::sync::atomic::Ordering::Relaxed) != 0 {
        return;
    }
    CAPA_WND.store(-1, std::sync::atomic::Ordering::Relaxed);
    let hi = hi.0 as isize;
    std::thread::spawn(move || unsafe {
        let hi = HINSTANCE(hi as *mut _);
        // o aviso precisa ser atendido antes do próximo quadro do DWM: a thread não pode esperar na fila
        let _ = comum::windows::Win32::System::Threading::SetThreadPriority(comum::windows::Win32::System::Threading::GetCurrentThread(), comum::windows::Win32::System::Threading::THREAD_PRIORITY_TIME_CRITICAL);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(capa_proc), hInstance: hi, lpszClassName: w!("ShellGenioCapa"), ..Default::default() });
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT;
        let Ok(wnd) = CreateWindowExW(ex, w!("ShellGenioCapa"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None) else {
            return;
        };
        CAPA.with(|c| c.borrow_mut().wnd = wnd);
        CAPA_WND.store(wnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let f = WINEVENT_OUTOFCONTEXT | shell::sem_proprio();
        let _ = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(capa_evento), 0, 0, f);
        let _ = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART, None, Some(capa_evento), 0, 0, f);
        capa_frente(GetForegroundWindow());
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}
/// a interface avisa a capa: `depois` = o gênio desta janela já está na tela (some no próximo quadro); senão, some já
fn capa_esconde(depois: bool) {
    let w_ = CAPA_WND.load(std::sync::atomic::Ordering::Relaxed);
    if w_ > 0 {
        unsafe {
            let _ = PostMessageW(HWND(w_ as *mut _), if depois { WM_CAPA_ESCONDE_DEPOIS } else { WM_CAPA_ESCONDE }, WPARAM(0), LPARAM(0));
        }
    }
}
pub fn create(hi: HINSTANCE) -> bool {
    if LIGADO.load(std::sync::atomic::Ordering::Relaxed) {
        return true;
    }
    let salvo = min_animate_salvo();
    if shell::setting("genio", "1") != "1" {
        let mut ai = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
        unsafe {
            if salvo == Some(true) && SystemParametersInfoW(SPI_GETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() && ai.iMinAnimate == 0 {
                ai.iMinAnimate = 1;
                let _ = SystemParametersInfoW(SPI_SETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                log!("gênio: desligado; a animação de minimizar do Windows tinha ficado desligada e voltou");
            }
        }
        return true;
    }
    let st = s();
    unsafe {
        if st.ov.0.is_null() {
            // ligado de novo pelo Ajustes: a mesma janela
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellGenio"), ..Default::default() });
            st.ov = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT, w!("ShellGenio"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
            if st.ov.0.is_null() {
                return true;
            }
            apps::ours().push(st.ov);
        }
        // a animação de minimizar do Windows sai de cena enquanto o Shell roda (só nesta sessão, sem gravar)
        let mut ai = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 0 };
        if SystemParametersInfoW(SPI_GETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() {
            st.prev_anim = salvo.unwrap_or(ai.iMinAnimate != 0);
            if ai.iMinAnimate != 0 {
                ai.iMinAnimate = 0;
                let _ = SystemParametersInfoW(SPI_SETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            }
            st.changed_anim = st.prev_anim; // ao sair devolve a do usuário, mesmo que um Shell anterior a tenha deixado desligada
        }
        if !COMP_INICIADO.load(std::sync::atomic::Ordering::Relaxed)
            && matches!(shell::setting("genio_motor", "composicao").as_str(), "composicao" | "gpu")
        {
            comp_init(hi);
            COMP_INICIADO.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if shell::setting("genio_motor", "composicao") == "gpu" {
            crate::genio_gpu::prewarm_shaders();
        }
        LIGADO.store(true, std::sync::atomic::Ordering::Relaxed);
        st.hook = SetWinEventHook(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZESTART, None, Some(on_minimize), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
    }
    capa_inicia(hi);
    log!("gênio: ligado (animação do Windows {})", if st.changed_anim { "desligada nesta sessão" } else { "já estava desligada" });
    true
}
pub fn stop() {
    LIGADO.store(false, std::sync::atomic::Ordering::Relaxed);
    let st = s();
    unsafe {
        if !st.hook.is_invalid() {
            let _ = UnhookWinEvent(st.hook);
            st.hook = HWINEVENTHOOK::default();
        }
    }
    if st.running {
        if c().active {
            finish_comp();
        } else {
            finish();
        }
    }
    crate::genio_gpu::finish();
    if st.changed_anim {
        // devolve a animação do Windows
        let mut ai = ANIMATIONINFO { cbSize: std::mem::size_of::<ANIMATIONINFO>() as u32, iMinAnimate: st.prev_anim as i32 };
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETANIMATION, ai.cbSize, Some(&mut ai as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        }
        st.changed_anim = false;
    }
}
pub fn compositor_running() -> bool {
    c().active && s().running
}
/// rede de segurança (GitHub PR #67, Badalemo): se o fim do gênio (T_END/T_SETTLE) não chegou muito depois da hora,
/// termina aqui. Chamado pelo Dock a cada quadro; sem isto um timer perdido deixa o Dock animando para sempre.
/// Porte: o limite usa a duração real (`a.dur`, já com a Velocidade das animações), não a constante
pub fn vigia() {
    if !compositor_running() {
        return;
    }
    if vencido(c().prox, anim::now()).is_some() {
        // fora do quadro: de dentro dele só o Dock deste monitor se atualizaria no fim
        unsafe {
            let _ = PostMessageW(c().wnd, WM_GN_PASSO, WPARAM(0), LPARAM(0));
        }
    }
    let st = s();
    let limite = (st.a.dur as f64) * 1000.0 + 20.0 + 320.0 + (FADE_MS * anim::velocidade()) as f64 + 1500.0;
    let passou = anim::now() - st.a.t0;
    if passou > limite {
        log!("gênio (compositor): fim atrasado ({:.0} ms), terminando", passou);
        finish_comp(); // end_common devolve a janela se for restaurar
    }
}
pub fn busy(h: HWND) -> bool {
    (s().running && s().a.target == h) || crate::genio_gpu::busy(h)
}
/// Win+D: sem gênio por `ms`
pub fn pause(ms: u32) {
    s().pause_until = unsafe { GetTickCount() }.wrapping_add(ms);
}
/// HSHELL_GETMINRECT: o Windows vai minimizar `h` (ela ainda está na tela). Começa o gênio agora e responde com o lugar
/// no Dock. false: não é uma janela nossa de animar
pub fn on_min_rect(h: HWND, out: &mut RECT) -> bool {
    let st = s();
    let mut wr = RECT::default();
    let off_screen = unsafe { IsIconic(h).as_bool() && (GetWindowRect(h, &mut wr).is_err() || wr.left <= -30000 || wr.top <= -30000) };
    if st.ov.0.is_null() || !ligado() || !wanted(h) || revelar::owns(h) || off_screen || paused() {
        return false;
    }
    if minimize_ja_em_curso(phase(h)) {
        *out = s().a.slot;
        return true;
    }
    if burst_minimize(h) {
        return false;
    }
    // oculta pelo clique no ícone do Dock: entra no ícone do app pelo gênio (issue #29); só a da frente
    let oculta = apps::is_hidden(h);
    if oculta && !apps::oculta_com_genio(h) {
        return false;
    }
    let slot = if oculta { dock::app_icon_target(h) } else { dock::minimize_target(h) };
    if slot.right <= slot.left {
        return false;
    }
    let t0 = anim::now();
    start(h, slot, false);
    log!("gênio: pergunta do Windows, preparo {:.1} ms, {} faixas", anim::now() - t0, s().a.n);
    *out = slot;
    true
}
/// 0 parado, 1 minimizando, 2 restaurando
pub fn phase(h: HWND) -> i32 {
    let gp = crate::genio_gpu::phase(h);
    if gp != 0 {
        return gp;
    }
    let st = s();
    if st.running && st.a.target == h {
        if st.a.restore {
            2
        } else {
            1
        }
    } else {
        0
    }
}
/// clique na miniatura do Dock: a janela sai do lugar dela (tela) e volta pelo funil
pub fn restore(h: HWND, from_slot: RECT) -> bool {
    if s().ov.0.is_null() || !ligado() || is_frameless_overlay(h) || jogo_sem_animacao(h) {
        return false;
    }
    if restore_ja_em_curso(phase(h)) {
        return true;
    }
    start(h, from_slot, true);
    true
}
/// restaura `h` pelo gênio saindo da miniatura ou do ícone correspondente no Dock (Alt+Tab, menu do Dock, barra de menus, Exposé)
pub fn restore_auto(h: HWND) -> bool {
    if s().ov.0.is_null() || !ligado() || !wanted(h) || paused() {
        return false;
    }
    let from = dock::restore_origin(h);
    if from.right > from.left {
        return restore(h, from);
    }
    false
}

#[cfg(test)]
mod overlay_tests {
    use super::*;

    #[test]
    fn transparent_overlays_skip_the_genie_but_app_windows_keep_it() {
        // Electron transparent + alwaysOnTop: no caption or sizing border, minimize box kept
        assert!(frameless_overlay(WS_MINIMIZEBOX | WS_SYSMENU, WS_EX_TOPMOST));
        assert!(frameless_overlay(WS_MINIMIZEBOX, WS_EX_LAYERED));
        // custom title bars keep the sizing border; a pinned normal window keeps its caption
        assert!(!frameless_overlay(WS_THICKFRAME | WS_MINIMIZEBOX, WS_EX_TOPMOST));
        assert!(!frameless_overlay(WS_CAPTION | WS_MINIMIZEBOX, WS_EX_TOPMOST));
        assert!(!frameless_overlay(WS_MINIMIZEBOX, WINDOW_EX_STYLE(0)));
    }

    #[test]
    fn clique_rapido_nao_pula_minimizar_nem_duplica_restaurar() {
        assert!(!minimize_ja_em_curso(0));
        assert!(minimize_ja_em_curso(1));
        assert!(!minimize_ja_em_curso(2));
        assert!(!restore_ja_em_curso(0));
        assert!(!restore_ja_em_curso(1));
        assert!(restore_ja_em_curso(2));

        assert_eq!(progresso_reverso(false, true, true, false, false, 0.5, false, 0.3, 1.0), None);
        assert_eq!(progresso_reverso(true, false, true, false, false, 0.5, false, 0.3, 1.0), None);
        assert_eq!(progresso_reverso(true, true, true, true, false, 0.5, false, 0.3, 1.0), None);
        assert_eq!(progresso_reverso(true, true, true, false, true, 0.5, false, 0.3, 1.0), Some(0.0));
        let mid = progresso_reverso(true, true, true, false, false, 0.5, false, 0.3, 1.0).unwrap();
        assert!(mid > 0.0 && mid < 1.0);
    }
}
#[cfg(test)]
mod testes_fim {
    use super::*;
    #[test]
    fn passo_atrasado_sai_pelo_quadro_do_dock() {
        assert_eq!(vencido((0, 0.0), 9999.0), None); // nada marcado
        assert_eq!(vencido((T_END, 1000.0), 1000.0), None); // ainda na folga: é a vez do timer
        assert_eq!(vencido((T_END, 1000.0), 1000.0 + FOLGA_MS), Some(T_END));
        assert_eq!(vencido((T_SETTLE, 1000.0), 5000.0), Some(T_SETTLE));
    }
}
#[cfg(test)]
mod testes_lado {
    use super::*;
    const JANELA: RECT = RECT { left: 700, top: 300, right: 1500, bottom: 900 };
    const EMBAIXO: RECT = RECT { left: 1200, top: 1380, right: 1248, bottom: 1428 };
    const ESQUERDA: RECT = RECT { left: 12, top: 1000, right: 60, bottom: 1048 };
    const DIREITA: RECT = RECT { left: 2500, top: 1000, right: 2548, bottom: 1048 };

    fn na_tela(lado: Lado, slot: RECT, p: f32, v0: f32, v1: f32) -> (f32, f32, f32, f32) {
        lado.desgira(funil(p, v0, v1, lado.gira(JANELA), lado.gira(slot)))
    }
    fn perto(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
        [a.0 - b.0, a.1 - b.1, a.2 - b.2, a.3 - b.3].iter().all(|d| d.abs() < 0.01)
    }

    #[test]
    fn dock_at_the_bottom_keeps_the_same_funnel() {
        // values from before the funnel could turn
        let antes = |p: f32, v0: f32, v1: f32| {
            let (w_, sl) = (JANELA, EMBAIXO);
            let funnel = 0.5 - 0.5 * (std::f32::consts::PI * clamp01(p / 0.42)).cos();
            let ypos = |v: f32| {
                let (start, end) = (0.34 * (1.0 - v) + 0.06 * v, 1.00 * (1.0 - v) + 0.80 * v);
                let k = anim::bezier(clamp01((p - start) / (end - start)), 0.32, 0.0, 0.22, 1.0);
                let (y0, y1) = (w_.top as f32 + v * 600.0, sl.top as f32 + v * 48.0);
                y0 + (y1 - y0) * k
            };
            let (ya, yb) = (ypos(v0), ypos(v1));
            let k = genie_scurve(clamp01(((ya + yb) / 2.0 - 300.0) / 1080.0)) * funnel;
            (700.0 + 500.0 * k, ya, 1500.0 - 252.0 * k, yb)
        };
        for i in 0..=20 {
            for v in 0..10 {
                let (p, v0, v1) = (i as f32 / 20.0, v as f32 / 10.0, (v + 1) as f32 / 10.0);
                assert_eq!(na_tela(Lado::Baixo, EMBAIXO, p, v0, v1), antes(p, v0, v1));
            }
        }
        assert_eq!(Lado::Baixo.matriz(), Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
        assert_eq!(Lado::Baixo.gira_foto(vec![1, 2, 3, 4, 5, 6], 3, 2), (vec![1, 2, 3, 4, 5, 6], 3, 2));
    }
    #[test]
    fn side_funnel_starts_on_the_window_and_ends_on_the_slot() {
        for (lado, slot) in [(Lado::Esquerda, ESQUERDA), (Lado::Direita, DIREITA)] {
            assert!(perto(na_tela(lado, slot, 0.0, 0.0, 1.0), (700.0, 300.0, 1500.0, 900.0)));
            let fim = na_tela(lado, slot, 1.0, 0.0, 1.0);
            assert!((fim.0 - slot.left as f32).abs() < 0.01 && (fim.2 - slot.right as f32).abs() < 0.01, "{fim:?}");
            // at the slot the strips are as tall as the icon
            let pe = na_tela(lado, slot, 1.0, 1.0, 1.0);
            assert!((pe.1 - 1000.0).abs() < 0.01 && (pe.3 - 1048.0).abs() < 0.01, "{pe:?}");
        }
    }
    #[test]
    fn the_edge_next_to_the_dock_leaves_first() {
        // the far edge only starts at 0.34
        for (lado, slot, perto_, longe) in [(Lado::Esquerda, ESQUERDA, 700.0f32, 1500.0f32), (Lado::Direita, DIREITA, 1500.0, 700.0)] {
            let (d, l) = (na_tela(lado, slot, 0.3, 1.0, 1.0), na_tela(lado, slot, 0.3, 0.0, 0.0));
            assert!((l.0 - longe).abs() < 0.01, "{lado:?} {l:?}");
            let rumo = (slot.left as f32 - perto_).signum();
            assert!((d.0 - perto_) * rumo > 50.0, "{lado:?} {d:?}");
            assert!(d.3 - d.1 < l.3 - l.1); // and is already narrower
        }
    }
    #[test]
    fn a_window_past_the_side_dock_flows_back_to_it() {
        let vizinha = RECT { left: -1000, top: 100, right: -200, bottom: 700 };
        assert_eq!(Lado::de(1, &JANELA, &ESQUERDA), Lado::Esquerda);
        assert_eq!(Lado::de(1, &vizinha, &ESQUERDA), Lado::Direita);
        assert_eq!(Lado::de(2, &JANELA, &DIREITA), Lado::Direita);
        assert_eq!(Lado::de(2, &RECT { left: 2700, right: 3500, ..vizinha }, &DIREITA), Lado::Esquerda);
        assert_eq!(Lado::de(0, &vizinha, &EMBAIXO), Lado::Baixo);
    }
    #[test]
    fn photo_points_and_uv_turn_the_same_way() {
        // 3x2: 1 2 3 / 4 5 6; the row next to the Dock comes last
        assert_eq!(Lado::Direita.gira_foto(vec![1, 2, 3, 4, 5, 6], 3, 2), (vec![1, 4, 2, 5, 3, 6], 2, 3));
        assert_eq!(Lado::Esquerda.gira_foto(vec![1, 2, 3, 4, 5, 6], 3, 2), (vec![3, 6, 2, 5, 1, 4], 2, 3));
        for lado in [Lado::Baixo, Lado::Esquerda, Lado::Direita] {
            // a big photo crosses the blocks: every pixel must land where uv() reads it
            let (w_, h) = (70i32, 45i32);
            let foto: Vec<u32> = (0..(w_ * h) as u32).collect();
            let (g, gw, gh) = lado.gira_foto(foto, w_, h);
            assert_eq!((gw, gh), lado.medidas(w_, h));
            for y in 0..gh {
                for x in 0..gw {
                    let [u, v] = lado.uv([(x as f32 + 0.5) / gw as f32, (y as f32 + 0.5) / gh as f32]);
                    let (ox, oy) = ((u * w_ as f32) as i32, (v * h as f32) as i32);
                    assert_eq!(g[(y * gw + x) as usize], (oy * w_ + ox) as u32);
                }
            }
            // ponto + origem give the same place as desgira
            let (ox, oy) = lado.origem(100.0, 50.0);
            let f = lado.gira(JANELA);
            let [a, b] = lado.ponto([f.left as f32 - ox, f.top as f32 - oy]);
            let t = lado.desgira((f.left as f32, f.right as f32, f.top as f32, f.bottom as f32));
            assert_eq!(t, (700.0, 300.0, 1500.0, 900.0));
            let canto = if lado == Lado::Esquerda { t.2 } else { t.0 };
            assert_eq!((a + 100.0, b + 50.0), (canto, t.1));
        }
    }
}
