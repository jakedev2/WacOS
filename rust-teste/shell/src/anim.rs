//! anim.cpp: animações no jeito do macOS. Relógio de alta precisão (QueryPerformanceCounter), a curva padrão do Core
//! Animation, cubic-bezier(0.25, 0.1, 0.25, 1.0), e molas como as do SwiftUI (resposta e amortecimento).
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use comum::windows::Win32::System::SystemInformation::GetTickCount;

/// Ajustes > Acessibilidade > Reduzir movimento (reduzir_movimento=1): o que move ou escala vira corte seco ou fade curto
pub static REDUCE_MOTION: AtomicBool = AtomicBool::new(false);
pub fn reduce_motion() -> bool {
    REDUCE_MOTION.load(Ordering::Relaxed)
}
/// Ajustes > Mesa e Dock > Área de Trabalho > Animar transições entre áreas de trabalho (`animar_espacos`, padrão "1")
pub static WORKSPACE_ANIMS: AtomicBool = AtomicBool::new(true);
pub fn workspace_anims_enabled(setting_val: &str, reduce: bool) -> bool {
    setting_val.trim() != "0" && !reduce
}
pub fn workspace_anims() -> bool {
    WORKSPACE_ANIMS.load(Ordering::Relaxed) && !reduce_motion()
}
pub const PANEL_OUT_MS: f64 = 150.0;
/// Ajustes > Mesa e Dock > Velocidade das animações (anim_velocidade, em %: 100 = como sempre, 50 = na metade do tempo,
/// 200 = no dobro): multiplica a duração do gênio/escala e das animações de abrir, fechar e ampliar janelas. Com Reduzir
/// movimento essas animações já não rodam
pub fn velocidade() -> f32 {
    if reduce_motion() {
        return 1.0;
    }
    // agora a fração da DURAÇÃO a partir da "Velocidade das animações" (animacoes_velocidade, 0,5× a 2×; lê o
    // anim_velocidade antigo se o novo não existe): 2× = metade do tempo
    1.0 / comum::liquido::velocidade()
}
/// a "Velocidade das animações" (0,5 a 2; 1 com Reduzir movimento, que já não anima)
pub fn rapidez() -> f32 {
    if reduce_motion() {
        1.0
    } else {
        comum::liquido::velocidade()
    }
}
/// opt-in (animacao_molas=1): Dock magnification and auto-hide follow an interruptible spring, and wheel scrolling in
/// the Widgets gallery glides with momentum. Off: the original exponential ease, linear reveal and direct scrolling.
pub fn springs_on() -> bool {
    // "Animações líquidas" também liga as molas (o Dock ampliando e escondendo, a rolagem das Widgets)
    crate::shell::setting("animacao_molas", "0") == "1" || comum::liquido::em_tudo()
}

/// diagnóstico dos trancos: `nome` levou mais de 8 ms desde `t0` (anim::now) → uma linha no log (as 40 primeiras de
/// cada nome, depois uma a cada 50)
pub fn lento(nome: &'static str, t0: f64) {
    let ms = now() - t0;
    if ms <= 8.0 {
        return;
    }
    static CONTA: std::sync::Mutex<Vec<(&'static str, u32)>> = std::sync::Mutex::new(Vec::new());
    let n = {
        let mut v = CONTA.lock().unwrap_or_else(|e| e.into_inner());
        match v.iter_mut().find(|x| x.0 == nome) {
            Some(x) => {
                x.1 += 1;
                x.1
            }
            None => {
                v.push((nome, 1));
                1
            }
        }
    };
    if n <= 40 || n % 50 == 0 {
        crate::log!("lento: {nome} levou {ms:.1} ms");
    }
}
/// ms, QueryPerformanceCounter
pub fn now() -> f64 {
    unsafe {
        let (mut f, mut c) = (0i64, 0i64);
        let _ = QueryPerformanceFrequency(&mut f);
        let _ = QueryPerformanceCounter(&mut c);
        c as f64 * 1000.0 / f.max(1) as f64
    }
}
/// cubic-bezier (0,0)-(x1,y1)-(x2,y2)-(1,1): acha o parâmetro pelo x (Newton + bisseção) e devolve o y
pub fn bezier(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let bx = |u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * u * x1 + 3.0 * v * u * u * x2 + u * u * u
    };
    let by = |u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * u * y1 + 3.0 * v * u * u * y2 + u * u * u
    };
    let dx = |u: f32| {
        let v = 1.0 - u;
        3.0 * v * v * x1 + 6.0 * v * u * (x2 - x1) + 3.0 * u * u * (1.0 - x2)
    };
    let mut u = t;
    for _ in 0..6 {
        let (e, d) = (bx(u) - t, dx(u));
        if e.abs() < 1e-4 || d.abs() < 1e-6 {
            break;
        }
        u -= e / d;
    }
    if !(0.0..=1.0).contains(&u) || (bx(u) - t).abs() > 1e-3 {
        // garantia: bisseção
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        u = t;
        for _ in 0..30 {
            let x = bx(u);
            if (x - t).abs() < 1e-5 {
                break;
            }
            if x < t {
                lo = u;
            } else {
                hi = u;
            }
            u = (lo + hi) / 2.0;
        }
    }
    by(u)
}
/// curva padrão do sistema
pub fn ease(t: f32) -> f32 {
    bezier(t, 0.25, 0.1, 0.25, 1.0)
}
/// entra e sai devagar
pub fn ease_in_out(t: f32) -> f32 {
    bezier(t, 0.42, 0.0, 0.58, 1.0)
}
/// começa rápido
pub fn ease_out(t: f32) -> f32 {
    bezier(t, 0.0, 0.0, 0.58, 1.0)
}
/// Mola partindo de 0 e indo a 1. response: período sem amortecimento (s); damping: 1 = sem quique, < 1 = quica.
/// `t_sec` é o tempo de verdade: a "Velocidade das animações" entra aqui (o mesmo quique, mais rápido ou mais lento)
pub fn spring(t_sec: f32, response: f32, damping: f32) -> f32 {
    spring_cru(t_sec * rapidez(), response, damping)
}
/// a mola sem a velocidade das animações (quem já escalou o tempo)
pub fn spring_cru(t_sec: f32, response: f32, damping: f32) -> f32 {
    if t_sec <= 0.0 {
        return 0.0;
    }
    let w = 2.0 * std::f32::consts::PI / response;
    if damping >= 1.0 {
        return 1.0 - (1.0 + w * t_sec) * (-w * t_sec).exp(); // crítica: sem passar do ponto
    }
    let wd = w * (1.0 - damping * damping).sqrt();
    1.0 - (-damping * w * t_sec).exp() * ((wd * t_sec).cos() + damping * w / wd * (wd * t_sec).sin())
}
pub fn spring_default(t_sec: f32) -> f32 {
    spring(t_sec, 0.55, 0.825)
}
fn out_expo(t: f32) -> f32 {
    if t >= 1.0 {
        1.0
    } else {
        1.0 - 2f32.powf(-10.0 * t)
    }
}
/// A mola dos painéis do Shell: abrindo, aparece em 180 ms e cresce de 96% a 100%; fechando, 150 ms acelerando.
#[derive(Clone, Copy)]
pub struct Panel {
    pub fade: f32,
    pub scale: f32,
    pub done: bool,
}
impl Default for Panel {
    fn default() -> Self {
        Panel { fade: 1.0, scale: 1.0, done: true }
    }
}
/// Tahoe (gravado no macOS 26): fade de ~80 ms e cresce de 98 % a 100 % numa curva out-expo até ~300 ms
pub fn panel_in(ms: f64) -> Panel {
    let ms = ms * rapidez() as f64; // a velocidade das animações
    let t = (ms / 1000.0) as f32;
    let mut p = Panel::default();
    if reduce_motion() {
        return p; // aparece na hora (o Spotlight do Mac também)
    }
    if crate::liquid::on() {
        p.fade = ease_out((t / 0.08).min(1.0));
        p.scale = 0.98 + 0.02 * out_expo((t / 0.30).min(1.0));
        p.done = ms >= 300.0;
        return p;
    }
    p.fade = ease((t / 0.18).min(1.0));
    p.scale = 0.96 + 0.04 * spring_cru(t, 0.30, 0.78);
    p.done = ms >= 520.0;
    p
}
pub fn panel_out(ms: f64) -> Panel {
    let ms = ms * rapidez() as f64;
    if reduce_motion() {
        // fade curto, sem encolher
        let u = (ms / 120.0).min(1.0) as f32;
        return Panel { fade: 1.0 - u, scale: 1.0, done: ms >= 120.0 };
    }
    if crate::liquid::on() {
        // o out-expo da opacidade sumia em ~10 ms (parecia um corte): agora a curva de saída do sistema em 120 ms
        let u = (ms / 120.0).min(1.0) as f32;
        return Panel { fade: 1.0 - ease_out(u), scale: 0.98 + 0.02 * (1.0 - ease(u)), done: ms >= 120.0 };
    }
    let t = 1.0 - (ms / PANEL_OUT_MS).min(1.0) as f32;
    let fade = t * t;
    Panel { fade, scale: 0.96 + 0.04 * fade, done: ms >= PANEL_OUT_MS }
}
/// Central de Controle do Tahoe: nasce com ~95 % da largura e cresce em ~100 ms; módulos com fade de ~250 ms
pub fn cc_in(ms: f64) -> Panel {
    let ms = ms * rapidez() as f64;
    let t = (ms / 1000.0) as f32;
    Panel {
        fade: ease_out((t / 0.25).min(1.0)),
        scale: if reduce_motion() { 1.0 } else { 0.95 + 0.05 * bezier((t / 0.10).min(1.0), 0.2, 0.9, 0.3, 1.0) },
        done: ms >= 260.0,
    }
}
/// fechando: fade de ~220 ms na curva do sistema (era linear), encolhendo para ~88 %; Reduzir movimento: fade de 150 ms
pub fn cc_out(ms: f64) -> Panel {
    let ms = ms * rapidez() as f64;
    let d = if reduce_motion() { 150.0 } else { 220.0 };
    let u = (ms / d).min(1.0) as f32;
    Panel { fade: 1.0 - ease(u), scale: if reduce_motion() { 1.0 } else { 1.0 - 0.12 * ease_in_out(u) }, done: ms >= d }
}
/// a saída partindo de onde a entrada estava (fechar no meio da abertura não pula para opaco antes de sumir)
pub fn de_onde_estava(saida: Panel, de: Panel) -> Panel {
    Panel { fade: saida.fade * de.fade, scale: saida.scale * de.scale, done: saida.done }
}
/// "Animações líquidas": o popup do rust-glass para os painéis (Central, Notificações, menus da barra). O painel
/// cresce do ponto de onde saiu (o centro da escala de quem chama: o ícone da barra) do tamanho do ícone (~10 %) até o
/// inteiro na mola do tamanho (0,40 s, 0,72: passa um pouco e volta), com a presença na mola 0,30 / 1,0; fecha nas
/// molas 0,30 / 0,95 e 0,24 / 1,0
fn liq_painel() -> bool {
    // as molas valem em todos os temas (Sequoia, Leopard...); o System 1 já tem o reduce_motion
    comum::liquido::ligado() && !reduce_motion()
}
const LIQ_ORIGEM: f32 = 0.10;
fn liq_in(ms: f64) -> Panel {
    static FIM: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let fim = *FIM.get_or_init(|| spring_duration_cru(0.40, 0.72).max(spring_duration_cru(0.30, 1.0)));
    let t = (ms / 1000.0) as f32 * rapidez();
    let tam = spring_cru(t, 0.40, 0.72);
    let pres = spring_cru(t, 0.30, 1.0);
    Panel { fade: comum::liquido::popup_presence(pres), scale: LIQ_ORIGEM + (1.0 - LIQ_ORIGEM) * tam, done: t >= fim }
}
fn liq_out(ms: f64) -> Panel {
    static FIM: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let fim = *FIM.get_or_init(|| spring_duration_cru(0.30, 0.95).min(0.6));
    let t = (ms / 1000.0) as f32 * rapidez();
    let tam = 1.0 - spring_cru(t, 0.30, 0.95);
    let pres = 1.0 - spring_cru(t, 0.24, 1.0);
    let fade = comum::liquido::popup_presence(pres);
    Panel { fade, scale: LIQ_ORIGEM + (1.0 - LIQ_ORIGEM) * tam.max(0.0), done: t >= fim || fade < 0.004 }
}
/// a saída do rust-glass partindo de onde a entrada estava: a escala e a presença continuam do ponto em que estavam
fn liq_de_onde(saida: Panel, de: Panel) -> Panel {
    let k = |s: f32, d: f32| LIQ_ORIGEM + (d - LIQ_ORIGEM) * ((s - LIQ_ORIGEM) / (1.0 - LIQ_ORIGEM));
    Panel { fade: saida.fade * de.fade, scale: k(saida.scale, de.scale), done: saida.done }
}
/// um painel da barra de menus abrindo (Bateria, Clima, Foco, o painel da IA): o popup do rust-glass com as
/// "Animações líquidas", senão o panel_in de sempre
pub fn painel_barra(ms: f64) -> Panel {
    if liq_painel() {
        liq_in(ms)
    } else {
        panel_in(ms)
    }
}
/// o painel sem as animações líquidas (o Spotlight, que tem a própria entrada)
pub fn painel_classico(aberto: bool, aberto_em: f64, fechado_em: f64, agora: f64) -> Panel {
    if aberto {
        return panel_in(agora - aberto_em);
    }
    let de = if fechado_em > aberto_em { panel_in(fechado_em - aberto_em) } else { Panel::default() };
    de_onde_estava(panel_out(agora - fechado_em), de)
}
/// abrir e fechar de um painel com panel_in/panel_out, contínuo quando fecha durante a abertura
pub fn painel(aberto: bool, aberto_em: f64, fechado_em: f64, agora: f64) -> Panel {
    if liq_painel() {
        if aberto {
            return liq_in(agora - aberto_em);
        }
        let de = if fechado_em > aberto_em { liq_in(fechado_em - aberto_em) } else { Panel::default() };
        return liq_de_onde(liq_out(agora - fechado_em), de);
    }
    if aberto {
        return panel_in(agora - aberto_em);
    }
    let de = if fechado_em > aberto_em { panel_in(fechado_em - aberto_em) } else { Panel::default() };
    de_onde_estava(panel_out(agora - fechado_em), de)
}
/// o mesmo com as curvas da Central do Tahoe
pub fn painel_cc(aberto: bool, aberto_em: f64, fechado_em: f64, agora: f64) -> Panel {
    if liq_painel() {
        return painel(aberto, aberto_em, fechado_em, agora);
    }
    if aberto {
        return cc_in(agora - aberto_em);
    }
    let de = if fechado_em > aberto_em { cc_in(fechado_em - aberto_em) } else { Panel::default() };
    de_onde_estava(cc_out(agora - fechado_em), de)
}
/// quanto tempo a mola leva para assentar (|1 - x| < 0,1%)
/// (em segundos de verdade: com a velocidade das animações)
pub fn spring_duration(response: f32, damping: f32) -> f32 {
    spring_duration_cru(response, damping) / rapidez()
}
fn spring_duration_cru(response: f32, damping: f32) -> f32 {
    let mut t = 0.05f32;
    while t < 4.0 {
        let mut settled = true;
        let mut u = t;
        while u < t + 0.3 {
            if (1.0 - spring_cru(u, response, damping)).abs() > 0.001 {
                settled = false;
                break;
            }
            u += 0.02;
        }
        if settled {
            return t;
        }
        t += 0.01;
    }
    4.0
}
/// mesma base do GetTickCount, com fração de milissegundo (compara com marcas gravadas por GetTickCount)
pub fn tick() -> f64 {
    use comum::windows::Win32::System::WindowsProgramming::QueryInterruptTimePrecise;
    static OFFSET: comum::Global<Option<f64>> = comum::Global::new(None);
    unsafe {
        let t = QueryInterruptTimePrecise();
        let off = *OFFSET.get().get_or_insert_with(|| t as f64 / 10000.0 - GetTickCount() as f64); // alinha uma vez
        t as f64 / 10000.0 - off
    }
}

/// Critically damped spring that preserves velocity across mid-flight target reversals.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub omega: f32,
}
impl Default for Spring {
    fn default() -> Self {
        Self::at(0.0, 24.0)
    }
}
impl Spring {
    pub fn at(value: f32, omega: f32) -> Self {
        Self { value, velocity: 0.0, target: value, omega }
    }
    pub fn is_settled(&self) -> bool {
        self.value == self.target && self.velocity == 0.0
    }
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }
    pub fn step(&mut self, dt: f32) -> f32 {
        let dt = dt * rapidez(); // a velocidade das animações
        if !self.target.is_finite() {
            self.snap(0.0);
            return 0.0;
        }
        if reduce_motion()
            || !dt.is_finite()
            || dt <= 0.0
            || !self.value.is_finite()
            || !self.velocity.is_finite()
            || !self.omega.is_finite()
            || self.omega <= 0.0
        {
            self.value = self.target;
            self.velocity = 0.0;
            return self.value;
        }
        let dt = dt.min(0.1);
        let distance = self.value - self.target;
        let c = self.velocity + self.omega * distance;
        let decay = (-self.omega * dt).exp();
        let next = (distance + c * dt) * decay;
        self.velocity = (c - self.omega * (distance + c * dt)) * decay;
        self.value = self.target + next;
        if !self.value.is_finite() || !self.velocity.is_finite() {
            self.value = self.target;
            self.velocity = 0.0;
        } else if next.abs() < 0.001 && self.velocity.abs() < 0.01 {
            self.value = self.target;
            self.velocity = 0.0;
        }
        self.value
    }
}

/// Smooth inertial wheel-scroll helper backed by a critically damped spring.
#[derive(Clone, Copy, Debug)]
pub struct MomentumScroll {
    pub spring: Spring,
    pub max: f32,
}
impl Default for MomentumScroll {
    fn default() -> Self {
        Self::new()
    }
}
impl MomentumScroll {
    pub fn new() -> Self {
        Self { spring: Spring::at(0.0, 24.0), max: 0.0 }
    }
    pub fn reset(&mut self, pos: f32) {
        let p = pos.clamp(0.0, self.max.max(0.0));
        self.spring.snap(p);
    }
    pub fn set_max(&mut self, max: f32) {
        self.max = max.max(0.0);
        self.spring.target = self.spring.target.clamp(0.0, self.max);
        self.spring.value = self.spring.value.clamp(0.0, self.max);
        if self.spring.value == self.spring.target {
            self.spring.velocity = 0.0;
        }
    }
    pub fn impulse(&mut self, delta: f32, max: f32) {
        self.max = max.max(0.0);
        self.spring.target = (self.spring.target + delta).clamp(0.0, self.max);
        if reduce_motion() {
            self.spring.snap(self.spring.target);
        }
    }
    pub fn step(&mut self, dt: f32) -> bool {
        self.spring.step(dt);
        self.spring.value = self.spring.value.clamp(0.0, self.max);
        !self.spring.is_settled()
    }
    pub fn pos(&self) -> f32 {
        self.spring.value
    }
}

#[cfg(test)]
mod spring_motion_tests {
    use super::*;

    #[test]
    fn spring_settles_without_overshoot_and_is_framerate_independent() {
        let mut s_slow = Spring::at(0.0, 28.0);
        s_slow.target = 1.0;
        for _ in 0..5 {
            s_slow.step(1.0 / 50.0);
            assert!(s_slow.value <= 1.0001);
        }
        let mut s_fast = Spring::at(0.0, 28.0);
        s_fast.target = 1.0;
        for _ in 0..20 {
            s_fast.step(1.0 / 200.0);
            assert!(s_fast.value <= 1.0001);
        }
        assert!((s_slow.value - s_fast.value).abs() < 1e-3);
        for _ in 0..200 {
            s_fast.step(1.0 / 200.0);
        }
        assert!(s_fast.is_settled());
    }

    #[test]
    fn spring_preserves_velocity_on_midflight_reversal() {
        let mut s = Spring::at(0.0, 24.0);
        s.target = 1.0;
        for _ in 0..4 {
            s.step(0.016);
        }
        assert!(s.velocity > 0.0);
        let prev_val = s.value;
        s.target = 0.0;
        s.step(0.016);
        assert!(s.value.is_finite());
        assert!(s.value >= 0.0 && prev_val > 0.0);
    }

    #[test]
    fn momentum_scroll_clamps_and_settles() {
        let mut m = MomentumScroll::new();
        m.impulse(180.0, 120.0);
        assert_eq!(m.spring.target, 120.0);
        while m.step(0.016) {}
        assert_eq!(m.pos(), 120.0);
        m.impulse(-500.0, 120.0);
        assert_eq!(m.spring.target, 0.0);
        while m.step(0.016) {}
        assert_eq!(m.pos(), 0.0);
    }

    #[test]
    fn spring_rejects_non_finite_dt_and_state() {
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.016] {
            let mut s = Spring::at(0.25, 24.0);
            s.target = 1.0;
            s.velocity = 3.0;
            let v = s.step(bad_dt);
            assert_eq!(v, 1.0);
            assert_eq!(s.velocity, 0.0);
            assert!(s.is_settled());
        }
        let mut s = Spring::at(f32::NAN, 24.0);
        s.target = 0.5;
        let v = s.step(0.016);
        assert_eq!(v, 0.5);
        assert_eq!(s.velocity, 0.0);
        assert!(s.is_settled());
    }
}

#[cfg(test)]
mod anim_tests {
    use super::*;

    #[test]
    fn workspace_anims_enabled_respects_setting_and_reduce_motion() {
        assert!(workspace_anims_enabled("1", false));
        assert!(workspace_anims_enabled("", false));
        assert!(!workspace_anims_enabled("0", false));
        assert!(!workspace_anims_enabled(" 0 ", false));
        assert!(!workspace_anims_enabled("1", true));
        assert!(!workspace_anims_enabled("0", true));
    }
}
