//! As interações do Liquid Glass do rust-glass (https://github.com/MasterKPG/rust-glass, MIT/Apache-2.0), portadas
//! com as mesmas constantes: molas (`animation.rs`), o botão que vira lente (`widgets/thumb.rs`), a resposta ao toque
//! (`widgets/press.rs`), os materiais (`material.rs`) e a conta que transforma um vidro nos números do shader
//! (`paint.rs`, `Painter::glass`). O desenho na placa de vídeo fica em `liquido_gpu.rs`.
//!
//! Tudo aqui é sem alocação: os apps guardam os estados (`Spring`, `Thumb`, `Toque`...) nas suas próprias estruturas
//! e chamam `step` a cada quadro só enquanto algo se mexe (os `step` devolvem `true` enquanto ainda se movem).
//!
//! Ajustes: `vidro_animacoes` (Ajustes > Transparência e Efeitos > "Animações líquidas", padrão 1) liga tudo;
//! `reduzir_movimento`, `reduzir_transparencia` e `aumentar_contraste` (Acessibilidade) entram como no `Theme` do
//! rust-glass; `vidro_tinta` (0..1, 0,5 = padrão do WacOS) vira o `glass_tint` (0,35 = padrão do rust-glass).
use std::sync::atomic::{AtomicU32, Ordering};

use crate::RectF;

// ================= Geometria mínima (Vec2 do rust-glass)

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V2 {
    pub x: f32,
    pub y: f32,
}
pub const fn v2(x: f32, y: f32) -> V2 {
    V2 { x, y }
}
impl V2 {
    pub const ZERO: V2 = v2(0.0, 0.0);
    pub fn splat(v: f32) -> V2 {
        v2(v, v)
    }
    pub fn lerp(self, o: V2, t: f32) -> V2 {
        v2(self.x + (o.x - self.x) * t, self.y + (o.y - self.y) * t)
    }
    pub fn max(self, o: V2) -> V2 {
        v2(self.x.max(o.x), self.y.max(o.y))
    }
    pub fn min(self, o: V2) -> V2 {
        v2(self.x.min(o.x), self.y.min(o.y))
    }
    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }
}
impl std::ops::Add for V2 {
    type Output = V2;
    fn add(self, o: V2) -> V2 {
        v2(self.x + o.x, self.y + o.y)
    }
}
impl std::ops::Sub for V2 {
    type Output = V2;
    fn sub(self, o: V2) -> V2 {
        v2(self.x - o.x, self.y - o.y)
    }
}
impl std::ops::Mul<f32> for V2 {
    type Output = V2;
    fn mul(self, k: f32) -> V2 {
        v2(self.x * k, self.y * k)
    }
}
impl std::ops::Neg for V2 {
    type Output = V2;
    fn neg(self) -> V2 {
        v2(-self.x, -self.y)
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
/// 0 abaixo de `e0`, 1 acima de `e1` e a curva S no meio (geometry.rs)
pub fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
pub fn centro(r: RectF) -> V2 {
    v2((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5)
}
pub fn tamanho(r: RectF) -> V2 {
    v2(r.right - r.left, r.bottom - r.top)
}
pub fn de_centro(c: V2, s: V2) -> RectF {
    RectF { left: c.x - s.x * 0.5, top: c.y - s.y * 0.5, right: c.x + s.x * 0.5, bottom: c.y + s.y * 0.5 }
}
/// `r` dentro de `lim`: desliza para dentro e, se for maior que `lim`, encolhe para caber. Para o que a mola estica,
/// incha ou leva além do repouso não passar da borda da janela (onde seria cortado)
pub fn caber_em(r: RectF, lim: RectF) -> RectF {
    let caber = |a: f32, b: f32, lo: f32, hi: f32| -> (f32, f32) {
        if b - a >= hi - lo {
            (lo, hi)
        } else if a < lo {
            (lo, lo + (b - a))
        } else if b > hi {
            (hi - (b - a), hi)
        } else {
            (a, b)
        }
    };
    let (left, right) = caber(r.left, r.right, lim.left, lim.right);
    let (top, bottom) = caber(r.top, r.bottom, lim.top, lim.bottom);
    RectF { left, top, right, bottom }
}
pub fn expandir(r: RectF, d: f32) -> RectF {
    RectF { left: r.left - d, top: r.top - d, right: r.right + d, bottom: r.bottom + d }
}
pub fn uniao(a: RectF, b: RectF) -> RectF {
    RectF { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}
pub fn lerp_rect(a: RectF, b: RectF, t: f32) -> RectF {
    RectF { left: lerp(a.left, b.left, t), top: lerp(a.top, b.top, t), right: lerp(a.right, b.right, t), bottom: lerp(a.bottom, b.bottom, t) }
}
/// arredonda as bordas para pixels inteiros (Rect::snap)
pub fn alinhar(r: RectF, ppp: f32) -> RectF {
    let a = |v: f32| (v * ppp).round() / ppp;
    RectF { left: a(r.left), top: a(r.top), right: a(r.right), bottom: a(r.bottom) }
}

// ================= Ajustes

const NAO_LIDO: u32 = u32::MAX;
static FLAGS: AtomicU32 = AtomicU32::new(NAO_LIDO);
static TINTA: AtomicU32 = AtomicU32::new(NAO_LIDO);
const F_LIGADO: u32 = 1;
const F_REDUZIR_MOV: u32 = 2;
const F_REDUZIR_TRANSP: u32 = 4;
const F_CONTRASTE: u32 = 8;
/// "Onde usar: Em tudo" (vidro_animacoes_escopo=tudo)
const F_EM_TUDO: u32 = 16;
/// Settings > Experimental > "Apple Liquid Glass" (vidro_apple)
const F_APPLE: u32 = 32;

fn flags() -> u32 {
    let f = FLAGS.load(Ordering::Relaxed);
    if f != NAO_LIDO {
        return f;
    }
    // a primeira leitura; depois uma thread relê a cada 2 s (a lista "Sem animações líquidas em…", o interruptor e a
    // velocidade valem no app aberto sem reiniciar). Antes quem pedia releia aqui mesmo a cada 2 s: o arquivo de
    // ajustes e o SystemParametersInfo do alto contraste na thread da interface, que travou o Shell por 13 s num
    // clique na barra de menus (18/12: NtUserSystemParametersInfo esperando outro processo)
    ALTO_CONTRASTE.store(alto_contraste_do_windows(), Ordering::Relaxed);
    recarregar();
    static RELEITURA: std::sync::Once = std::sync::Once::new();
    RELEITURA.call_once(|| {
        let _ = std::thread::Builder::new().name("liquido-ajustes".into()).spawn(|| loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            ALTO_CONTRASTE.store(alto_contraste_do_windows(), Ordering::Relaxed);
            recarregar();
        });
    });
    FLAGS.load(Ordering::Relaxed)
}
/// o alto contraste do Windows, lido pela thread de releitura (nunca na thread da interface)
static ALTO_CONTRASTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static VELOCIDADE: AtomicU32 = AtomicU32::new(0x3F80_0000); // 1.0
/// Ajustes > "Velocidade das animações": 0,5 (metade da velocidade) a 2 (o dobro), 1 = como sempre. Vale para todas as
/// animações do WacOS: as molas andam o `dt` vezes isto (o mesmo quique, mais rápido ou mais devagar) e as animações
/// marcadas por tempo duram 1/isto. Relido com os outros ajustes (no máximo a cada 2 s), sem reiniciar
pub fn velocidade() -> f32 {
    let _ = flags();
    f32::from_bits(VELOCIDADE.load(Ordering::Relaxed)).clamp(0.5, 2.0)
}
/// Ajustes > Transparência e Efeitos > "Sem animações líquidas em…" (vidro_animacoes_sem, nomes de .exe separados por
/// "|"): a lista lida por último
static SEM: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// o nome do .exe deste processo, em minúsculas
fn exe_atual() -> &'static str {
    static E: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    E.get_or_init(|| std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase())).unwrap_or_default())
}
/// as animações líquidas estão desligadas para este programa (a lista "Sem animações líquidas em…")
pub fn desligado_em(exe: &str) -> bool {
    let _ = flags();
    let e = exe.trim().to_lowercase();
    !e.is_empty() && SEM.lock().unwrap_or_else(|x| x.into_inner()).iter().any(|x| *x == e)
}
/// o programa dono da janela `h` está na lista "Sem animações líquidas em…" (os menus que o Shell desenha por ele)
pub fn desligado_na_janela(h: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    if SEM.lock().unwrap_or_else(|x| x.into_inner()).is_empty() {
        return false;
    }
    unsafe {
        let mut pid = 0u32;
        windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(ph) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut b = [0u16; 260];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, windows::core::PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(ph);
        ok && desligado_em(String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().unwrap_or(""))
    }
}
/// lê os ajustes de novo (o Shell chama a cada ShellAjustesMudaram; os apps quando o controle muda)
pub fn recarregar() {
    let s = crate::ajustes::ler_padrao();
    let um = |k: &str, p: &str| s.get(k).map(|v| v.trim() == "1").unwrap_or(p == "1");
    let mut f = 0;
    let sem: Vec<String> = s.get("vidro_animacoes_sem").map(|v| v.split(['|', ',']).map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
    let este_sem = sem.iter().any(|x| x == exe_atual());
    *SEM.lock().unwrap_or_else(|x| x.into_inner()) = sem;
    // só com o Liquid Glass: nos Ajustes o controle fica apagado sem ele, mas o valor padrão (1) continuava valendo e
    // o Sequoia (e os outros temas sem o Liquid Glass) ganhava as molas sem poder desligar
    if um("vidro_animacoes", "1") && um("liquid_glass", "0") && !este_sem {
        f |= F_LIGADO;
    }
    // the experimental glass is drawn by the same shader, so it turns the liquid path on as well
    if um("vidro_apple", "0") && um("liquid_glass", "0") && !este_sem {
        f |= F_APPLE | F_LIGADO;
    }
    // System 1 guarda o jeito do Mac de 1984: o que lá era instantâneo continua instantâneo (sem molas)
    let system1 = !um("liquid_glass", "0") && um("system1", "0");
    if um("reduzir_movimento", "0") || system1 {
        f |= F_REDUZIR_MOV;
    }
    if s.get("vidro_animacoes_escopo").map(|v| v.trim() == "tudo").unwrap_or(false) {
        f |= F_EM_TUDO;
    }
    if um("reduzir_transparencia", "0") {
        f |= F_REDUZIR_TRANSP;
    }
    if um("aumentar_contraste", "0") || ALTO_CONTRASTE.load(Ordering::Relaxed) {
        f |= F_CONTRASTE;
    }
    FLAGS.store(f, Ordering::Relaxed);
    // Ajustes > "Velocidade das animações" (animacoes_velocidade, 0,5× a 2×; antes anim_velocidade em % da duração)
    let vel = s
        .get("animacoes_velocidade")
        .and_then(|v| v.trim().replace(',', ".").parse::<f32>().ok())
        .or_else(|| s.get("anim_velocidade").and_then(|v| v.trim().parse::<f32>().ok()).filter(|p| *p > 0.0).map(|p| 100.0 / p))
        .unwrap_or(1.0)
        .clamp(0.5, 2.0);
    VELOCIDADE.store(vel.to_bits(), Ordering::Relaxed);
    if f & F_LIGADO != 0 {
        ritmo_fino(); // todo processo que usa as molas (o Finder e outros não passam pelo app2d::init)
    }
    let k = s.get("vidro_tinta").and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.5).clamp(0.0, 1.0);
    TINTA.store(k.to_bits(), Ordering::Relaxed);
}
fn alto_contraste_do_windows() -> bool {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};
    let mut h = HIGHCONTRASTW { cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, h.cbSize, Some(&mut h as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() && h.dwFlags & HCF_HIGHCONTRASTON == HCF_HIGHCONTRASTON }
}
/// "Animações líquidas" (vidro_animacoes, padrão 1)
pub fn ligado() -> bool {
    flags() & F_LIGADO != 0
}
/// Ajustes > Animações líquidas > "Onde usar": "Como no macOS" (padrão: só os controles de vidro, as cápsulas das
/// barras, a Central crescendo para o detalhe, popovers saindo do botão (os menus aparecem na hora, como no Mac), as seleções do Alt+Tab e das abas, a
/// Ilha, a lente e a rolagem elástica) ou "Em tudo" (vidro_animacoes_escopo=tudo: também as janelas abrindo, fechando
/// e ampliando em molas, o Dock esticando no toque, o Mission Control e as notificações inchando, os itens da barra
/// de menus esticando e o Launchpad, o Spotlight e os alertas entrando em molas). true = ligado e "Em tudo"
pub fn em_tudo() -> bool {
    let f = flags();
    f & F_LIGADO != 0 && f & F_EM_TUDO != 0
}
/// muda na hora (o Ajustes, ao trocar o controle)
pub fn set_ligado(v: bool) {
    let f = flags();
    FLAGS.store(if v { f | F_LIGADO } else { f & !F_LIGADO }, Ordering::Relaxed);
}
/// Settings > Experimental > "Apple Liquid Glass" (vidro_apple, off by default): the glass with Apple's measured recipe
/// (`receita`) and controls that stretch when pulled (`elastico`)
pub fn apple() -> bool {
    match FORCA_APPLE.load(Ordering::Relaxed) {
        0 => flags() & F_APPLE != 0,
        v => v == 2,
    }
}
static FORCA_APPLE: AtomicU32 = AtomicU32::new(0);
static FORCA_POSICAO: AtomicU32 = AtomicU32::new(NAO_LIDO);
/// the test programs: on or off, and the place of the slider, without touching the person's settings (None = as set)
pub fn forcar_apple(v: Option<bool>, posicao: Option<f32>) {
    FORCA_APPLE.store(v.map_or(0, |v| 1 + v as u32), Ordering::Relaxed);
    FORCA_POSICAO.store(posicao.map_or(NAO_LIDO, f32::to_bits), Ordering::Relaxed);
}
/// Apple's glass slider, 0 (Clear) to 1 (Tinted): WacOS's own (vidro_tinta), as it is
fn posicao_apple() -> f32 {
    let f = FORCA_POSICAO.load(Ordering::Relaxed);
    if f != NAO_LIDO {
        return f32::from_bits(f);
    }
    let _ = tinta_vidro(); // reads the setting the first time
    f32::from_bits(TINTA.load(Ordering::Relaxed))
}
/// Theme::reduce_motion
pub fn reduzir_movimento() -> bool {
    flags() & F_REDUZIR_MOV != 0
}
/// Theme::reduce_transparency
pub fn reduzir_transparencia() -> bool {
    flags() & F_REDUZIR_TRANSP != 0
}
/// Theme::increase_contrast (o ajuste próprio ou o Alto contraste do Windows)
pub fn aumentar_contraste() -> bool {
    flags() & F_CONTRASTE != 0
}
/// Theme::glass_tint: o vidro_tinta do WacOS (0,5 = padrão) no ponto do rust-glass (0,35 = padrão)
pub fn tinta_vidro() -> f32 {
    let _ = flags();
    let k = f32::from_bits(TINTA.load(Ordering::Relaxed));
    if k <= 0.5 {
        TINTA_PADRAO * k / 0.5
    } else {
        TINTA_PADRAO + (1.0 - TINTA_PADRAO) * (k - 0.5) / 0.5
    }
}
/// Theme::DEFAULT_GLASS_TINT
pub const TINTA_PADRAO: f32 = 0.35;
/// Theme::tint_above_default
pub fn tinta_acima_do_padrao() -> f32 {
    if reduzir_transparencia() {
        1.0
    } else {
        ((tinta_vidro() - TINTA_PADRAO) / (1.0 - TINTA_PADRAO)).clamp(0.0, 1.0)
    }
}
/// Theme::tab_blob_veil
pub fn veu_da_bolha() -> f32 {
    if reduzir_transparencia() {
        1.0
    } else {
        tinta_vidro().clamp(0.0, 1.0) * 0.75
    }
}

// ================= Molas (animation.rs)

/// Precisão de posições e tamanhos em pontos: menos de três centésimos de pixel em qualquer escala.
pub const POINTS: f32 = 0.01;

/// Como uma mola se move, na convenção do SwiftUI: `response` é o período da mola sem amortecimento (s), `damping` a
/// razão de amortecimento (1 = chega sem passar).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    pub response: f32,
    pub damping: f32,
}
impl Tuning {
    pub const fn new(response: f32, damping: f32) -> Self {
        Self { response, damping }
    }
    /// rápida e sem passar: cor e opacidade
    pub const SNAP: Tuning = Tuning::new(0.22, 1.0);
    /// o padrão para posição e tamanho
    pub const SMOOTH: Tuning = Tuning::new(0.38, 0.86);
    /// levantar, apertar e esticar
    pub const PRESS: Tuning = Tuning::new(0.36, 0.62);
    /// um quique claro: menus e gotas
    pub const BOUNCY: Tuning = Tuning::new(0.48, 0.68);
}
/// Context::tuning: com Reduzir movimento toda mola fica curta e sem quique
pub fn tuning(t: Tuning) -> Tuning {
    if reduzir_movimento() {
        Tuning::new(t.response.min(0.25), 1.0)
    } else {
        t
    }
}

/// Um valor que segue o alvo como uma mola amortecida (solução exata: igual em qualquer taxa de quadros e
/// interrompível a qualquer momento).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    started: bool,
}
impl Spring {
    pub const PRECISION: f32 = 0.002;
    pub const fn new(value: f32) -> Self {
        Self { value, velocity: 0.0, started: true }
    }
    /// Anda `dt` segundos rumo a `target`; `true` enquanto ainda se move. O primeiro passo de uma mola `Default`
    /// pula direto para o alvo.
    pub fn step(&mut self, target: f32, tuning: Tuning, dt: f32) -> bool {
        self.step_within(target, tuning, dt, Self::PRECISION)
    }
    /// Como `step`, parando quando o resto do movimento fica a menos de `precision` do alvo.
    pub fn step_within(&mut self, target: f32, tuning: Tuning, dt: f32, precision: f32) -> bool {
        if !self.started {
            *self = Spring::new(target);
            return false;
        }
        let dt = dt * velocidade(); // "Velocidade das animações": o mesmo movimento, no tempo da escolha
        let w = std::f32::consts::TAU / tuning.response.max(0.01);
        let z = tuning.damping.clamp(0.05, 1.0);
        let x0 = self.value - target;
        let v0 = self.velocity;
        let (x, v, reach) = if z > 0.999 {
            let c = v0 + w * x0;
            let e = (-w * dt).exp();
            let (x, v) = ((x0 + c * dt) * e, (v0 - w * c * dt) * e);
            (x, v, x.abs() + (v + w * x).abs() / (std::f32::consts::E * w))
        } else {
            let wd = w * (1.0 - z * z).sqrt();
            let e = (-z * w * dt).exp();
            let (s, c) = (wd * dt).sin_cos();
            let b = (v0 + z * w * x0) / wd;
            let (x, v) = (e * (x0 * c + b * s), e * (v0 * c - (z * w * b + wd * x0) * s));
            (x, v, x.hypot((v + z * w * x) / wd))
        };
        self.value = target + x;
        self.velocity = v;
        if reach < precision {
            self.value = target;
            self.velocity = 0.0;
            return false;
        }
        true
    }
    /// pula para `value` e para
    pub fn set(&mut self, value: f32) {
        *self = Spring::new(value);
    }
}

/// Duas molas, uma por eixo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Spring2d {
    pub x: Spring,
    pub y: Spring,
}
impl Spring2d {
    pub fn new(v: V2) -> Self {
        Self { x: Spring::new(v.x), y: Spring::new(v.y) }
    }
    pub fn value(&self) -> V2 {
        v2(self.x.value, self.y.value)
    }
    pub fn velocity(&self) -> V2 {
        v2(self.x.velocity, self.y.velocity)
    }
    pub fn step(&mut self, t: V2, tuning: Tuning, dt: f32) -> bool {
        self.x.step(t.x, tuning, dt) | self.y.step(t.y, tuning, dt)
    }
    pub fn step_within(&mut self, t: V2, tuning: Tuning, dt: f32, precision: f32) -> bool {
        self.x.step_within(t.x, tuning, dt, precision) | self.y.step_within(t.y, tuning, dt, precision)
    }
    pub fn set(&mut self, v: V2) {
        *self = Self::new(v);
    }
}

/// Um retângulo com o centro e o tamanho em molas separadas: o que dá o jeito líquido às superfícies que mudam de forma.
#[derive(Clone, Copy, Debug, Default)]
pub struct SpringRect {
    pub center: Spring2d,
    pub size: Spring2d,
}
impl SpringRect {
    pub fn new(r: RectF) -> Self {
        Self { center: Spring2d::new(centro(r)), size: Spring2d::new(tamanho(r)) }
    }
    pub fn step(&mut self, target: RectF, center: Tuning, size: Tuning, dt: f32) -> bool {
        self.center.step(centro(target), center, dt) | self.size.step(tamanho(target), size, dt)
    }
    pub fn step_within(&mut self, target: RectF, center: Tuning, size: Tuning, dt: f32, precision: f32) -> bool {
        self.center.step_within(centro(target), center, dt, precision) | self.size.step_within(tamanho(target), size, dt, precision)
    }
    pub fn rect(&self) -> RectF {
        de_centro(self.center.value(), self.size.value().max(V2::splat(1.0)))
    }
}

/// O relógio de um elemento: devolve o `dt` (s) desde o último quadro, limitado como no rust-glass (um quadro perdido
/// não pula a mola; a primeira chamada devolve 1/60).
#[derive(Clone, Copy, Debug, Default)]
pub struct Relogio {
    ultimo: Option<std::time::Instant>,
    /// a corrida de agora (a medida de quadros por segundo): começo, quadros e o pior intervalo (s)
    inicio: Option<std::time::Instant>,
    quadros: u32,
    pior: f32,
    /// quem anda neste relógio (o arquivo:linha de quem chama dt): o nome da animação no log
    onde: Option<&'static std::panic::Location<'static>>,
}
impl Relogio {
    #[track_caller]
    pub fn dt(&mut self) -> f32 {
        self.onde = Some(std::panic::Location::caller());
        let agora = std::time::Instant::now();
        let bruto = self.ultimo.map(|t| (agora - t).as_secs_f32());
        if bruto.is_some_and(|d| d > 0.25) {
            self.fechar(); // parado faz tempo sem ninguém chamar parar(): a corrida anterior acabou
        }
        match bruto {
            Some(d) if d <= 0.25 => {
                self.quadros += 1;
                self.pior = self.pior.max(d);
            }
            _ => {
                self.inicio = Some(agora);
                self.quadros = 0;
                self.pior = 0.0;
            }
        }
        let dt = bruto.unwrap_or(1.0 / 60.0);
        self.ultimo = Some(agora);
        dt.clamp(1.0 / 480.0, 0.1)
    }
    /// esquece o último quadro (o próximo dt é de 1/60): chame quando nada se mexia
    pub fn parar(&mut self) {
        self.fechar();
        self.ultimo = None;
    }
    /// soma a corrida que acabou na medida do processo (ritmo())
    fn fechar(&mut self) {
        if let (Some(i), Some(u)) = (self.inicio.take(), self.ultimo) {
            if self.quadros >= 4 {
                let us = (u - i).as_micros() as u64;
                let nome = self.onde.map(|l| format!("{}:{}", l.file().rsplit(['/', '\\']).next().unwrap_or(""), l.line())).unwrap_or_default();
                let mut v = RITMO.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(x) = v.iter_mut().find(|x| x.0 == nome) {
                    x.1 += 1;
                    x.2 += self.quadros as u64;
                    x.3 += us;
                    x.4 = x.4.max((self.pior * 1e6) as u64);
                } else if v.len() < 64 {
                    v.push((nome, 1, self.quadros as u64, us, (self.pior * 1e6) as u64));
                }
            }
        }
        self.quadros = 0;
        self.pior = 0.0;
    }
}
/// por animação (arquivo:linha): corridas, quadros, duração (µs) e o pior intervalo (µs)
static RITMO: std::sync::Mutex<Vec<(String, u64, u64, u64, u64)>> = std::sync::Mutex::new(Vec::new());
/// As animações das molas que terminaram desde a última chamada, por nome (arquivo:linha): (nome, corridas, quadros
/// por segundo, pior quadro em ms), as mais lentas primeiro. Zera a conta.
pub fn ritmo() -> Vec<(String, u64, f64, f64)> {
    let v = std::mem::take(&mut *RITMO.lock().unwrap_or_else(|e| e.into_inner()));
    let mut r: Vec<(String, u64, f64, f64)> = v.into_iter().filter(|x| x.3 > 0).map(|(n, c, q, us, p)| (n, c, q as f64 * 1e6 / us as f64, p as f64 / 1000.0)).collect();
    r.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
    r
}
/// Os timers do Windows andam no tique do sistema (15,6 ms): um SetTimer de 16 ms caía em 31,25 ms e as molas
/// andavam a 32 quadros por segundo ("as animações estão travando"). Com as animações líquidas, o processo pede a
/// resolução de 1 ms (no Windows 11 vale só para ele, e só pesa enquanto há timers rodando)
/// O intervalo dos timers das molas: abaixo do quadro da tela de propósito. O desenho dos apps (HwndRenderTarget)
/// espera a atualização da tela no EndDraw; um timer de 16 ms batia com os 16,7 ms da tela e perdia um quadro a
/// cada dois ou três (o Finder rolava a ~40 quadros por segundo no vídeo de 18/12). Mais rápido que a tela, todo
/// quadro da tela tem uma pintura pronta; o WM_PAINT junta os pedidos que sobram
pub const QUADRO_MS: u32 = 10;
pub fn ritmo_fino() {
    static FEITO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if ligado() && !FEITO.swap(true, Ordering::Relaxed) {
        unsafe {
            let _ = windows::Win32::Media::timeBeginPeriod(1);
        }
        crate::liquido_gpu::aquecer(); // e os shaders do vidro compilados antes do primeiro uso
    }
}

// ================= A luz virtual (Context::begin_frame)

/// A luz virtual fica parada (de cima), a não ser pela inclinação do aparelho e um quase nada enquanto rola: o
/// ângulo anda numa mola (0,55 s, sem quique) até `inclinação + energia da rolagem × 0,22`; a energia some a e^(−9 t).
#[derive(Clone, Copy, Debug, Default)]
struct Luz {
    angulo: Spring,
    energia: f32,
    inclinacao: f32,
    rel: Relogio,
}
thread_local! {
    static LUZ: std::cell::RefCell<Luz> = std::cell::RefCell::new(Luz::default());
}
/// a rolagem andou `pontos` (add_scroll_energy: × 0,004, limitada a ±1)
pub fn rolar(pontos: f32) {
    LUZ.with(|l| {
        let mut l = l.borrow_mut();
        l.energia = (l.energia + pontos * 0.004).clamp(-1.0, 1.0);
    });
}
/// a inclinação do aparelho em radianos (set_tilt; sem sensor fica 0)
pub fn inclinar(rad: f32) {
    LUZ.with(|l| l.borrow_mut().inclinacao = rad);
}
/// avança a luz um quadro; `true` enquanto ainda gira (peça outro quadro)
pub fn luz_passo() -> bool {
    LUZ.with(|l| {
        let mut l = l.borrow_mut();
        let dt = l.rel.dt();
        let mut alvo = l.inclinacao + l.energia * 0.22;
        l.energia *= (-dt * 9.0).exp();
        if l.energia.abs() < 1e-4 {
            l.energia = 0.0;
        }
        if reduzir_movimento() {
            alvo = 0.0;
        }
        let mexe = l.angulo.step(alvo, Tuning::new(0.55, 1.0), dt) || l.energia != 0.0;
        if !mexe {
            l.rel.parar();
        }
        mexe
    })
}
/// o vetor unitário para a luz: [sen a, −cos a]
pub fn luz() -> [f32; 2] {
    let a = luz_angulo();
    [a.sin(), -a.cos()]
}
/// o ângulo da luz agora (rad)
pub fn luz_angulo() -> f32 {
    LUZ.with(|l| l.borrow().angulo.value)
}
thread_local! {
    /// as janelas que rolaram e são redesenhadas enquanto a luz gira; o relógio dos quadros da luz
    static ROLARAM: std::cell::RefCell<([isize; 8], usize, usize)> = const { std::cell::RefCell::new(([0; 8], 0, 0)) };
}
/// a rolagem de uma janela andou `pontos`: gira a luz (add_scroll_energy) e redesenha `janela` até ela assentar
pub fn rolar_em(janela: windows::Win32::Foundation::HWND, pontos: f32) {
    if !ligado() {
        return;
    }
    rolar(pontos);
    ROLARAM.with(|r| {
        let mut r = r.borrow_mut();
        let h = janela.0 as isize;
        if h != 0 && !r.0[..r.1].contains(&h) && r.1 < 8 {
            let n = r.1;
            r.0[n] = h;
            r.1 += 1;
        }
        if r.2 == 0 {
            r.2 = unsafe { windows::Win32::UI::WindowsAndMessaging::SetTimer(None, 0, QUADRO_MS, Some(tique_luz)) };
        }
    });
}
unsafe extern "system" fn tique_luz(_: windows::Win32::Foundation::HWND, _: u32, id: usize, _: u32) {
    let mexe = luz_passo();
    ROLARAM.with(|r| {
        let mut r = r.borrow_mut();
        for &h in &r.0[..r.1] {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(windows::Win32::Foundation::HWND(h as *mut _), None, false);
        }
        if !mexe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id);
            r.1 = 0;
            r.2 = 0;
        }
    });
}

// ================= Toque (widgets/press.rs)

/// Quanto uma borda elástica cede ao ser puxada por `distance`: chega perto de `limit` sem alcançar.
pub fn rubber_band(distance: f32, limit: f32) -> f32 {
    let a = distance.abs() * 0.55;
    distance.signum() * (1.0 - 1.0 / (a / limit + 1.0)) * limit
}

/// O estado do toque de um controle (PressState)
#[derive(Clone, Copy, Debug, Default)]
pub struct Toque {
    press: Spring,
    pull: Spring2d,
    hover: Spring,
    glow: Spring,
    glow_at: V2,
}
/// A resposta do toque neste quadro (PressEffect)
#[derive(Clone, Copy, Debug)]
pub struct Aperto {
    /// onde desenhar a superfície (igual ao retângulo do controle em repouso)
    pub rect: RectF,
    /// escala do conteúdo, para crescer junto
    pub scale: f32,
    pub amount: f32,
    pub hover: f32,
    /// giro dos brilhos ao puxar de lado (rad)
    pub bend: f32,
    /// a luz do toque: onde e a força (0..1)
    pub glow: Option<(V2, f32)>,
    /// ainda se mexendo: peça outro quadro
    pub movendo: bool,
}
/// a entrada de um quadro para `Toque::update` (o `Response` do rust-glass)
#[derive(Clone, Copy, Debug)]
pub struct Entrada {
    pub rect: RectF,
    pub held: bool,
    pub hovered: bool,
    /// o botão desceu neste quadro
    pub pressed: bool,
    pub pointer: Option<V2>,
    /// onde o botão desceu
    pub press_origin: V2,
}
impl Toque {
    pub fn update(&mut self, r: &Entrada, strength: f32, dt: f32) -> Aperto {
        let s = self;
        let held = r.held;
        let rest = r.rect;
        let motion = if reduzir_movimento() { 0.0 } else { strength };
        let mut pull = V2::ZERO;
        if held {
            if let Some(p) = r.pointer {
                let d = p - r.press_origin;
                let lim = ((rest.bottom - rest.top) * if apple() { 0.6 } else { 0.42 }).clamp(8.0, if apple() { 26.0 } else { 18.0 });
                pull = v2(rubber_band(d.x, lim), rubber_band(d.y, lim));
            }
        }
        let inside = held && r.hovered;
        let mut shaped = s.press.step(
            if held {
                if inside {
                    1.0
                } else {
                    0.55
                }
            } else {
                0.0
            },
            tuning(if held { Tuning::new(0.24, 0.78) } else { Tuning::new(0.40, 0.80) }),
            dt,
        );
        // the experimental glass: the springs measured in Apple's (follow 0.15/0.85, let go 0.4/0.5, which wobbles)
        let mola = if apple() { Tuning::new(if held { 0.15 } else { 0.40 }, if held { 0.85 } else { 0.50 }) } else { Tuning::new(if held { 0.16 } else { 0.42 }, 0.62) };
        shaped |= s.pull.step(pull, tuning(mola), dt);
        let c = centro(rest);
        if held {
            if let Some(p) = r.pointer {
                if r.pressed || s.glow.value < 0.05 {
                    s.glow_at = p - c;
                } else {
                    let half = tamanho(rest) * 0.5;
                    let to = (p - c).max(-half).min(half);
                    s.glow_at = s.glow_at.lerp(to, 0.25);
                }
            }
        }
        let glowing = s.glow.step(held as u32 as f32, if held { Tuning::new(0.16, 1.0) } else { Tuning::new(0.55, 1.0) }, dt);
        let moving = s.hover.step(r.hovered as u32 as f32, Tuning::SNAP, dt) | shaped | glowing;
        let size = tamanho(rest);
        let grow = (size.y * 0.16).min(7.0) * s.press.value * motion;
        let p = s.pull.value() * motion;
        // (and it gets thinner across by half of what it gains along)
        let (ao_longo, de_lado) = if apple() { (0.80, 0.40) } else { (0.55, 0.22) };
        let stretch = v2(p.x.abs() * ao_longo - p.y.abs() * de_lado, p.y.abs() * ao_longo - p.x.abs() * de_lado);
        let rect = de_centro(c + p * 0.5, (size + V2::splat(grow) + stretch).max(V2::splat(4.0)));
        Aperto {
            rect: if shaped || held { rect } else { rest },
            scale: 1.0 + grow.max(0.0) / size.y.max(1.0) * 0.45,
            amount: s.press.value,
            hover: s.hover.value,
            bend: p.x * 0.018,
            glow: (s.glow.value > 0.003 && strength > 0.0).then(|| {
                let k = (rect.right - rect.left) / size.x.max(1.0);
                (centro(rect) + s.glow_at * k, s.glow.value.clamp(0.0, 1.0))
            }),
            movendo: moving,
        }
    }
}
impl Aperto {
    /// PressEffect::apply: o vidro do controle clareia, a luz do toque, o giro do brilho e a lente/sombra mais fortes
    pub fn aplicar(&self, g: &mut Vidro) {
        let press = self.amount.max(0.0);
        g.brightness = 0.02 * press;
        g.glow = self.glow;
        g.light_bend = self.bend;
        g.material.refraction *= 1.0 + 0.25 * press;
        g.material.shadow *= 1.0 + 0.35 * press;
    }
}

// ================= O botão que vira lente (widgets/thumb.rs)

/// Onde o botão está sendo arrastado (drag_target): guarda o desvio do ponteiro ao pegar
#[derive(Clone, Copy, Debug, Default)]
pub struct Pegada {
    off: f32,
    on: bool,
}
impl Pegada {
    /// `x` = ponteiro relativo ao controle; `pos` = centro atual do botão; devolve o alvo do arrasto
    pub fn alvo(&mut self, held: bool, pressed: bool, x: Option<f32>, pos: f32, lo: f32, hi: f32, limit: f32) -> Option<f32> {
        let mut out = None;
        if held {
            if let Some(px) = x {
                if pressed {
                    *self = Pegada { off: 0.0, on: true };
                    if (px - pos).abs() < limit * 2.5 {
                        self.off = px - pos;
                    }
                }
                if self.on {
                    let x = px - self.off;
                    out = Some(x.clamp(lo, hi) + rubber_band(x - x.clamp(lo, hi), limit));
                }
            }
        } else {
            self.on = false;
        }
        out
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Thumb {
    /// centro no eixo do movimento, da borda esquerda do controle
    pub pos: Spring,
    pub lift: Spring,
    chase: Spring,
}
#[derive(Clone, Copy, Debug)]
pub struct ThumbFrame {
    pub size: V2,
    pub base: V2,
    pub lift: f32,
    pub bend: f32,
    pub at_rest: bool,
    /// ainda se mexendo (o `request_repaint` do rust-glass)
    pub movendo: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct ThumbFlex {
    pub chase: Tuning,
    pub amount: f32,
    pub at: f32,
    pub width: f32,
    pub settle: Tuning,
}
impl ThumbFlex {
    pub const THUMB: ThumbFlex = ThumbFlex { chase: Tuning::new(0.628, 0.5), amount: 0.159, at: 2.4, width: 1.0, settle: Tuning::new(0.36, 0.76) };
    pub const BLOB: ThumbFlex = ThumbFlex { chase: Tuning::new(0.42, 0.90), amount: 0.16, at: 2.3, width: 1.0, settle: Tuning::new(0.20, 0.95) };
    pub fn liquid(self, liquidity: f32) -> ThumbFlex {
        let l = liquidity.clamp(0.0, 1.0);
        let (amount, response, damping) = if l <= 0.5 {
            let t = l / 0.5;
            (self.amount * t, lerp(0.25, self.chase.response, t), lerp(1.0, self.chase.damping, t))
        } else {
            let t = (l - 0.5) / 0.5;
            (self.amount * (1.0 + 0.6 * t), self.chase.response * (1.0 + 1.4 * t), self.chase.damping * (1.0 - 0.35 * t))
        };
        ThumbFlex { chase: Tuning::new(response, damping), amount, ..self }
    }
}
impl Thumb {
    /// `raised` mantém a gota levantada; `rest` e `lifted` são os tamanhos dela
    pub fn step(&mut self, dt: f32, target: f32, follow: Tuning, raised: bool, rest: V2, lifted: V2) -> ThumbFrame {
        let k = (rest.y / 24.0).clamp(1.0, 3.0);
        let flex = ThumbFlex { at: ThumbFlex::THUMB.at * k, ..ThumbFlex::THUMB }.liquid(Material::LENS.liquidity);
        self.step_flex(dt, target, follow, raised, rest, lifted, flex)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn step_flex(&mut self, dt: f32, target: f32, follow: Tuning, raised: bool, rest: V2, lifted: V2, flex: ThumbFlex) -> ThumbFrame {
        let follow = tuning(follow);
        let mut moving = self.pos.step_within(target, follow, dt, POINTS);
        let far = (self.pos.value - target).abs() > rest.x * 0.18;
        let up = raised || (far && self.lift.value > 0.3);
        let t = if up { Tuning::new(0.27, 0.72) } else { flex.settle };
        moving |= self.lift.step(up as u32 as f32, tuning(t), dt);
        let lift = self.lift.value.max(0.0);
        let base = rest.lerp(lifted, lift);
        let stretch = base.x.max(base.y) * flex.amount / (flex.at * 1000.0) * (0.2 + 0.8 * lift.min(1.0));
        let rate = std::f32::consts::TAU / flex.chase.response.max(0.01);
        let precision = POINTS / (stretch * rate).max(1e-6);
        moving |= self.chase.step_within(self.pos.velocity, flex.chase, dt, precision);
        let u = self.chase.velocity / 1000.0;
        let s = if reduzir_movimento() { 0.0 } else { flex.amount * (u / flex.at).tanh() };
        let w = 1.0 + s * (0.2 + 0.8 * lift.min(1.0));
        ThumbFrame { size: v2(base.x * w.powf(flex.width), base.y / w), base, lift, bend: (self.pos.velocity / 1800.0).clamp(-0.35, 0.35), at_rest: !moving && !raised, movendo: moving }
    }
}
/// thumb_rect: onde o botão é desenhado (alinhado ao pixel em repouso)
pub fn thumb_rect(center: V2, f: &ThumbFrame, ppp: f32) -> RectF {
    let r = de_centro(center, f.size);
    if f.at_rest {
        alinhar(r, ppp)
    } else {
        r
    }
}
/// thumb_glass: botão sólido em repouso, lente clara levantado. `k` é a escala do controle
pub fn thumb_glass(rect: RectF, f: &ThumbFrame, knob: Cor4, k: f32, dark: bool) -> Vidro {
    let mut lens = Material::LENS.scaled(k);
    let veil = tinta_acima_do_padrao() * 0.75;
    lens.light_range.0 = lerp(lens.light_range.0, 0.62, veil);
    lens.dark_range.0 = lerp(lens.dark_range.0, 0.30, veil);
    lens.refraction *= 1.0 - 0.35 * veil;
    lens.dispersion *= 1.0 - 0.6 * veil;
    let mut rest = lens;
    rest.refraction = 0.0;
    rest.outer_refraction = 0.0;
    rest.dispersion = 0.0;
    rest.blur = 9.0;
    rest.inner_glow = 0.0;
    rest.inner_shadow = 0.0;
    rest.dark_edge = 0.0;
    rest.rim = 1.0;
    rest.rim_base = 0.3;
    rest.rim_width = 0.6 * k.max(1.0).sqrt();
    rest.light_spill = 0.0;
    rest.shadow = 0.15;
    rest.shadow_radius = 9.0 * k;
    rest.shadow_y = 2.5 * k;
    rest.shadow_tint = 0.0;
    rest.tint = Some(knob);
    rest.tint_follow = 0.0;
    let t = f.lift.clamp(0.0, 1.0);
    let mut m = rest.lerp(&lens, t);
    m.tint = Some(knob.fade((1.0 - t * 1.35).max(0.0).powf(1.2)));
    m.tint_follow = 0.0;
    m.blur = lerp(9.0, lens.blur, (t * 1.1).min(1.0));
    let mut g = Vidro::new(rect, Corner::Capsule, m);
    g.light_bend = f.bend;
    g.darkness = dark as u32 as f32;
    g
}

// ================= Material (material.rs)

/// cor linear 0..1 com alfa (Color do rust-glass)
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Cor4 {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}
pub const fn cor4(r: f32, g: f32, b: f32, a: f32) -> Cor4 {
    Cor4 { r, g, b, a }
}
impl Cor4 {
    pub const WHITE: Cor4 = cor4(1.0, 1.0, 1.0, 1.0);
    pub const TRANSPARENT: Cor4 = cor4(0.0, 0.0, 0.0, 0.0);
    pub fn gray(v: f32) -> Cor4 {
        cor4(v, v, v, 1.0)
    }
    pub fn fade(self, k: f32) -> Cor4 {
        Cor4 { a: self.a * k, ..self }
    }
    pub fn alpha(self, a: f32) -> Cor4 {
        Cor4 { a, ..self }
    }
    pub fn lerp(self, o: Cor4, t: f32) -> Cor4 {
        cor4(lerp(self.r, o.r, t), lerp(self.g, o.g, t), lerp(self.b, o.b, t), lerp(self.a, o.a, t))
    }
    pub fn de(c: crate::Cor) -> Cor4 {
        cor4(c.r, c.g, c.b, c.a)
    }
    pub fn d2d(self) -> crate::Cor {
        crate::Cor { r: self.r, g: self.g, b: self.b, a: self.a }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corner {
    Radius(f32),
    Capsule,
    Stretched { base: V2, power: f32 },
    Circular(f32),
}
impl Corner {
    /// os raios e o expoente do canto para um retângulo de `size`
    pub fn resolve(self, size: V2) -> (V2, f32) {
        let half = V2::splat(size.x.min(size.y) * 0.5);
        match self {
            Corner::Capsule => {
                let mut r = half * 1.16;
                r = r.min(size * 0.5);
                let k = ((size.x.max(size.y) / size.x.min(size.y).max(0.1)) - 1.0).clamp(0.0, 0.3) / 0.3;
                (half.lerp(r, k), lerp(2.0, 2.18, k))
            }
            Corner::Stretched { base, power } => {
                let (r, _) = Corner::Capsule.resolve(base);
                (v2(r.x * size.x / base.x.max(0.1), r.y * size.y / base.y.max(0.1)), power)
            }
            Corner::Radius(r) => {
                let want = r * 1.35;
                let room = (half.x - r).max(0.0) / (want - r).max(0.01);
                let k = room.clamp(0.0, 1.0);
                (V2::splat(lerp(r.min(half.x), want, k).max(0.01)), lerp(2.0, 2.83, k))
            }
            Corner::Circular(r) => (V2::splat(r.min(half.x)), 2.0),
        }
    }
}

/// Os parâmetros óticos do vidro, em pontos (Material do rust-glass, mesmos números)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    pub refraction: f32,
    pub depth: f32,
    pub outer_refraction: f32,
    pub outer_depth: f32,
    pub pinch: f32,
    pub pinch_width: f32,
    pub sideways: f32,
    pub dispersion: f32,
    pub corner_dispersion: f32,
    pub blur: f32,
    pub magnify: f32,
    pub light_range: (f32, f32),
    pub dark_range: (f32, f32),
    pub saturation: f32,
    pub rim: f32,
    pub rim_width: f32,
    pub rim_base: f32,
    pub dark_edge: f32,
    pub light_spill: f32,
    pub inner_glow: f32,
    pub inner_shadow: f32,
    pub shadow: f32,
    pub shadow_radius: f32,
    pub shadow_y: f32,
    pub shadow_tint: f32,
    pub tint: Option<Cor4>,
    pub tint_follow: f32,
    pub glass_tint_response: f32,
    pub liquidity: f32,
}
impl Material {
    /// controles e barras
    pub const REGULAR: Material = Material {
        refraction: 17.0,
        depth: 13.0,
        outer_refraction: 3.0,
        outer_depth: 4.0,
        pinch: 0.0,
        pinch_width: 20.0,
        sideways: 0.0,
        dispersion: 0.10,
        corner_dispersion: 0.0,
        blur: 4.2,
        magnify: 1.0,
        light_range: (0.62, 1.0),
        dark_range: (0.06, 0.52),
        saturation: 1.45,
        rim: 0.75,
        rim_width: 0.8,
        rim_base: 0.34,
        dark_edge: 0.22,
        light_spill: 0.18,
        inner_glow: 0.16,
        inner_shadow: 0.05,
        shadow: 0.16,
        shadow_radius: 16.0,
        shadow_y: 6.0,
        shadow_tint: 0.35,
        tint: None,
        tint_follow: 1.0,
        glass_tint_response: 1.0,
        liquidity: 0.5,
    };
    /// vidro claro sobre fotos e vídeo
    pub const CLEAR: Material = Material {
        refraction: 24.0,
        depth: 18.0,
        outer_refraction: 4.0,
        outer_depth: 4.0,
        dispersion: 0.20,
        blur: 0.5,
        light_range: (0.10, 1.0),
        dark_range: (0.04, 0.92),
        saturation: 1.25,
        rim: 0.85,
        inner_glow: 0.12,
        inner_shadow: 0.07,
        ..Material::REGULAR
    };
    /// menus, folhas, janelas e painéis
    pub const THICK: Material = Material {
        refraction: 34.0,
        depth: 26.0,
        outer_refraction: 4.0,
        outer_depth: 5.0,
        dispersion: 0.10,
        blur: 11.0,
        light_range: (0.68, 1.0),
        dark_range: (0.09, 0.44),
        saturation: 1.6,
        shadow: 0.26,
        shadow_radius: 34.0,
        shadow_y: 14.0,
        light_spill: 0.26,
        inner_glow: 0.10,
        ..Material::REGULAR
    };
    /// a lente em que o botão do slider, do interruptor e dos segmentos vira ao ser segurado
    pub const LENS: Material = Material {
        refraction: 20.0,
        depth: 9.4,
        outer_refraction: 6.0,
        outer_depth: 1.6,
        dispersion: 0.17,
        blur: 0.0,
        light_range: (0.15, 1.0),
        dark_range: (0.06, 1.0),
        saturation: 1.06,
        rim: 1.0,
        rim_width: 0.75,
        rim_base: 0.06,
        dark_edge: 0.92,
        light_spill: 0.0,
        inner_glow: 0.20,
        inner_shadow: 0.09,
        shadow: 0.17,
        shadow_radius: 9.0,
        shadow_y: 5.0,
        shadow_tint: 0.95,
        glass_tint_response: 0.0,
        ..Material::REGULAR
    };
    /// a seleção da barra de abas segurada: a bolha clara
    pub const BLOB: Material = Material {
        refraction: 24.0,
        depth: 8.0,
        outer_refraction: 0.0,
        outer_depth: 2.0,
        pinch: 6.0,
        pinch_width: 26.0,
        dispersion: 1.2,
        corner_dispersion: 0.3,
        light_range: (0.0, 1.0),
        dark_range: (0.0, 1.0),
        saturation: 1.05,
        rim: 0.55,
        rim_width: 0.6,
        rim_base: 0.12,
        dark_edge: 0.0,
        inner_glow: 0.05,
        inner_shadow: 0.0,
        shadow: 0.13,
        shadow_radius: 11.0,
        shadow_y: 5.0,
        shadow_tint: 0.2,
        ..Material::LENS
    };
    /// dobra os rótulos das abas debaixo da bolha
    pub const BLOB_LABELS: Material = Material {
        refraction: 23.0,
        depth: 16.0,
        outer_refraction: 0.0,
        pinch: 0.0,
        sideways: 0.5,
        dispersion: 0.18,
        corner_dispersion: 0.0,
        saturation: 1.0,
        inner_glow: 0.0,
        shadow: 0.0,
        ..Material::BLOB
    };
    /// vidro que só desfoca (o conteúdo entrando em foco)
    pub fn blur(radius: f32) -> Material {
        Material {
            refraction: 0.0,
            depth: 0.1,
            outer_refraction: 0.0,
            outer_depth: 0.1,
            pinch: 0.0,
            dispersion: 0.0,
            corner_dispersion: 0.0,
            blur: radius,
            magnify: 1.0,
            light_range: (0.0, 1.0),
            dark_range: (0.0, 1.0),
            saturation: 1.0,
            rim: 0.0,
            rim_base: 0.0,
            dark_edge: 0.0,
            light_spill: 0.0,
            inner_glow: 0.0,
            inner_shadow: 0.0,
            shadow: 0.0,
            shadow_radius: 0.0,
            shadow_y: 0.0,
            shadow_tint: 0.0,
            tint: None,
            glass_tint_response: 0.0,
            ..Material::REGULAR
        }
    }
    pub fn tinted(mut self, c: Cor4) -> Self {
        self.tint = Some(c);
        self
    }
    pub fn scaled(mut self, k: f32) -> Material {
        self.refraction *= k;
        self.depth *= k;
        self.outer_refraction *= k;
        self.outer_depth *= k;
        self.pinch *= k;
        self.pinch_width *= k;
        self.rim_width *= k.max(1.0).sqrt();
        self.shadow_radius *= k;
        self.shadow_y *= k;
        self
    }
    pub fn lerp(&self, o: &Material, t: f32) -> Material {
        let l = |a: f32, b: f32| lerp(a, b, t);
        let l2 = |a: (f32, f32), b: (f32, f32)| (l(a.0, b.0), l(a.1, b.1));
        Material {
            refraction: l(self.refraction, o.refraction),
            depth: l(self.depth, o.depth),
            outer_refraction: l(self.outer_refraction, o.outer_refraction),
            outer_depth: l(self.outer_depth, o.outer_depth),
            pinch: l(self.pinch, o.pinch),
            pinch_width: l(self.pinch_width, o.pinch_width),
            sideways: l(self.sideways, o.sideways),
            dispersion: l(self.dispersion, o.dispersion),
            corner_dispersion: l(self.corner_dispersion, o.corner_dispersion),
            blur: l(self.blur, o.blur),
            magnify: l(self.magnify, o.magnify),
            light_range: l2(self.light_range, o.light_range),
            dark_range: l2(self.dark_range, o.dark_range),
            saturation: l(self.saturation, o.saturation),
            rim: l(self.rim, o.rim),
            rim_width: l(self.rim_width, o.rim_width),
            rim_base: l(self.rim_base, o.rim_base),
            dark_edge: l(self.dark_edge, o.dark_edge),
            light_spill: l(self.light_spill, o.light_spill),
            inner_glow: l(self.inner_glow, o.inner_glow),
            inner_shadow: l(self.inner_shadow, o.inner_shadow),
            shadow: l(self.shadow, o.shadow),
            shadow_radius: l(self.shadow_radius, o.shadow_radius),
            shadow_y: l(self.shadow_y, o.shadow_y),
            shadow_tint: l(self.shadow_tint, o.shadow_tint),
            tint: match (self.tint, o.tint) {
                (None, None) => None,
                (Some(a), Some(b)) => Some(a.lerp(b, t)),
                (Some(a), None) => Some(a.fade(1.0 - t)),
                (None, Some(b)) => Some(b.fade(t)),
            },
            tint_follow: l(self.tint_follow, o.tint_follow),
            glass_tint_response: l(self.glass_tint_response, o.glass_tint_response),
            liquidity: l(self.liquidity, o.liquidity),
        }
    }
}
/// vidro colorido (widgets/button.rs `tinted`)
pub fn tingido(mut m: Material, c: Cor4) -> Material {
    m.tint = Some(c.alpha(0.86));
    m.inner_glow = 0.15;
    m.rim = 0.8;
    m.shadow_tint = 0.7;
    m
}

/// No máximo quantas formas um vidro funde (o "+" do rust-glass usa 1 + gotas)
pub const MAX_FORMAS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forma {
    pub rect: RectF,
    pub corner: Corner,
    pub tint: Option<Cor4>,
}
/// Um vidro pronto para desenhar (Glass do rust-glass), em pontos (DIPs)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vidro {
    pub formas: [Forma; MAX_FORMAS],
    pub n: usize,
    pub material: Material,
    pub fuse: f32,
    pub presence: f32,
    pub darkness: f32,
    pub shadow_boost: f32,
    pub brightness: f32,
    pub light_bend: f32,
    pub glow: Option<(V2, f32)>,
    /// só desfoca uma camada transparente, mantendo o alfa (o conteúdo de um menu entrando em foco por cima do vidro)
    pub camada: bool,
    /// camada: quanto do conteúdo some dentro da forma (1 − a opacidade da revelação), 0 = nada
    pub esconder: f32,
    /// recorte em pontos (o vidro só aparece dentro), como o clip/máscara do Painter
    pub clip: Option<RectF>,
    /// o ângulo da luz virtual quando o vidro foi montado (rad; 0 = de cima): parte do vidro, então a peça é
    /// redesenhada enquanto a luz gira
    pub luz: f32,
}
impl Vidro {
    pub fn new(rect: RectF, corner: Corner, material: Material) -> Self {
        let f = Forma { rect, corner, tint: None };
        Self { formas: [f; MAX_FORMAS], n: 1, material, fuse: 12.0, presence: 1.0, darkness: 0.0, shadow_boost: 0.0, brightness: 0.0, light_bend: 0.0, glow: None, camada: false, esconder: 0.0, clip: None, luz: luz_angulo() }
    }
    /// soma uma forma que se funde com as outras quando chegam perto
    pub fn com(mut self, rect: RectF, corner: Corner, tint: Option<Cor4>) -> Self {
        if self.n < MAX_FORMAS {
            self.formas[self.n] = Forma { rect, corner, tint };
            self.n += 1;
        }
        self
    }
    pub fn presence(mut self, p: f32) -> Self {
        self.presence = p.clamp(0.0, 1.0);
        self
    }
    pub fn glow(mut self, pos: V2, strength: f32) -> Self {
        self.glow = (strength > 0.001).then_some((pos, strength.min(1.0)));
        self
    }
    pub fn fuse(mut self, d: f32) -> Self {
        self.fuse = d;
        self
    }
    pub fn darkness(mut self, d: f32) -> Self {
        self.darkness = d.clamp(0.0, 1.0);
        self
    }
    pub fn bounds(&self) -> RectF {
        let mut b = self.formas[0].rect;
        for f in &self.formas[1..self.n] {
            b = uniao(b, f.rect);
        }
        b
    }
    /// a área que o desenho cobre (vidro, sombra e o limite da fusão), em pontos
    pub fn cobertura(&self) -> RectF {
        let m = &self.material;
        expandir(self.bounds(), m.shadow_radius * 2.0 + m.shadow_y.abs() + 3.0 + self.fuse * 0.3)
    }
    /// A sombra de fora só até onde ela cabe em `area` (a janela que recebe o desenho, em pontos). O shader pinta a
    /// sombra em todo pixel fora da forma (`cov < 1`): numa peça do tamanho da janela (Spotlight, alertas, painéis) ou
    /// encostada na borda durante uma mola, a sombra não tinha para onde se espalhar e enchia os cantos entre o canto
    /// redondo e a borda reta da janela, cortada reta: o "retângulo escuro" de cantos retos em volta do vidro
    /// (issues #997 e #1052). Agora a sombra encolhe junto com a folga que sobra até a borda; sem folga, não há sombra.
    pub fn sombra_que_cabe(mut self, area: RectF) -> Self {
        let b = self.bounds();
        let m = &mut self.material;
        let precisa = m.shadow_radius * 2.0 + m.shadow_y.abs();
        if m.shadow <= 0.0 || precisa <= 0.0 {
            return self;
        }
        let folga = (b.left - area.left).min(b.top - area.top).min(area.right - b.right).min(area.bottom - b.bottom);
        let f = (folga / precisa).clamp(0.0, 1.0);
        if f < 1.0 {
            m.shadow *= f;
            m.shadow_radius *= f;
            m.shadow_y *= f;
        }
        self
    }
}

/// Os números de um vidro para o shader (GlassInst + GShapeInst do rust-glass), em pixels. Layout = o cbuffer do
/// `liquido_gpu.rs` (float4 alinhados).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Inst {
    pub bounds: [f32; 4],
    pub clip: [f32; 4],
    /// sideways, corner_dispersion, darkness, tint_follow
    pub tint: [f32; 4],
    /// n formas, 0, 0, fuse
    pub conta: [f32; 4],
    /// inner_amount, inner_height, outer_amount, outer_height
    pub lente: [f32; 4],
    /// dispersion, blur, magnify, opacity
    pub disp: [f32; 4],
    /// face_lo, face_hi, saturation, light_bend
    pub face: [f32; 4],
    /// rim, rim_width, dark_edge, light_spill
    pub aro: [f32; 4],
    /// inner_glow, inner_shadow, brightness, rim_base
    pub luz: [f32; 4],
    /// pinch, pinch_width, origin.x, origin.y
    pub pinch: [f32; 4],
    /// shadow, shadow_radius, shadow_y, shadow_tint
    pub sombra: [f32; 4],
    /// glow_pos.x, glow_pos.y, glow, glow_radius
    pub brilho: [f32; 4],
    /// o miolo desenhado em meia resolução (x0, y0, x1, y1); vazio = tudo aqui
    pub interior: [f32; 4],
    /// "Apple Liquid Glass": on, lens, lift, chroma gain
    pub maca: [f32; 4],
    /// "Apple Liquid Glass": emission, transmittance, border, border directionality
    pub cara: [f32; 4],
    /// "Apple Liquid Glass": glint, inner shadow, clear, unused
    pub brio: [f32; 4],
    /// por forma: (centro.x, centro.y, meia largura, meia altura), (raio x, raio y, expoente, 0), tinta rgba
    pub formas: [[[f32; 4]; 3]; MAX_FORMAS],
}
/// Painter::glass do rust-glass: o vidro `g` (em pontos) nos números do shader, em pixels (`s` = pixels por ponto),
/// com a origem em `o` (px). None = não desenha (sem presença).
pub fn instancia(g: &Vidro, s: f32, o: V2) -> Option<Inst> {
    if g.presence <= 0.001 || g.n == 0 {
        return None;
    }
    let m = &g.material;
    let setting = tinta_vidro().clamp(0.0, 1.0);
    let preset = TINTA_PADRAO;
    let frost = ((setting - preset) / (1.0 - preset)).max(0.0) * m.glass_tint_response;
    let clear = ((preset - setting) / preset).max(0.0) * m.glass_tint_response;
    let solid_ui = if reduzir_transparencia() { m.glass_tint_response } else { 0.0 };
    let presence = g.presence;
    let mut inst = Inst::default();
    let mut min_half = f32::MAX;
    let px = |x: f32, y: f32| [x * s - o.x, y * s - o.y];
    for (i, sh) in g.formas[..g.n].iter().enumerate() {
        let size = tamanho(sh.rect).max(V2::splat(0.5));
        let (rad, n) = sh.corner.resolve(size);
        let c = centro(sh.rect);
        min_half = min_half.min(size.x.min(size.y) * 0.5);
        let tint = sh.tint.or(m.tint).unwrap_or(Cor4::TRANSPARENT);
        let tint = if tint.a <= 0.0 { m.tint.unwrap_or(Cor4::WHITE).alpha(0.0) } else { tint };
        let cp = px(c.x, c.y);
        inst.formas[i] = [[cp[0], cp[1], size.x * 0.5 * s, size.y * 0.5 * s], [rad.x * s, rad.y * s, n, 0.0], [tint.r, tint.g, tint.b, tint.a]];
    }
    let max_depth = min_half * 0.98;
    let k = (max_depth / m.depth.max(0.1)).min(1.0);
    let depth = m.depth * k;
    let refraction = m.refraction * k.max(0.35) * presence;
    let d = g.darkness;
    let mut lo = lerp(m.light_range.0, m.dark_range.0, d);
    let mut hi = lerp(m.light_range.1, m.dark_range.1, d);
    let solid = (solid_ui * 0.9).max(frost * 0.72);
    let target = lerp(0.97, 0.13, d);
    if m.tint.is_none() {
        // tinta do vidro abaixo do padrão (estilo Nítido): o vidro vai para a faixa do Material::CLEAR e deixa o fundo
        // aparecer com a cor dele, como o Clear do macOS 26 (antes só baixava 5 % e o Dock ficava leitoso sobre o
        // papel de parede escuro)
        lo = lerp(lo, lerp(0.10, 0.04, d), 0.85 * clear);
        hi = lerp(hi, 1.0, 0.25 * clear);
    }
    if m.tint.is_none() || m.tint_follow > 0.5 {
        lo = lerp(lo, target, solid);
        hi = lerp(hi, lerp(1.0, 0.18, d), solid);
    }
    let blur = m.blur * (1.0 + frost * 1.5) * (1.0 - 0.62 * clear) + 12.0 * solid_ui;
    let bounds = g.bounds();
    let grow = m.shadow_radius * 2.0 + m.shadow_y.abs() + 3.0;
    let shadow = (m.shadow * (1.0 + g.shadow_boost)).min(0.6);
    let hc = if aumentar_contraste() && m.rim > 0.0 { 0.5 } else { 0.0 };
    let c = centro(bounds);
    let (glow_at, glow) = g.glow.unwrap_or((c, 0.0));
    let glow_radius = ((bounds.right - bounds.left).max(bounds.bottom - bounds.top) * 0.5).clamp(22.0, 70.0);
    let b = expandir(bounds, grow + g.fuse * 0.3);
    let b0 = px(b.left, b.top);
    let b1 = px(b.right, b.bottom);
    inst.bounds = [b0[0], b0[1], b1[0], b1[1]];
    inst.clip = match g.clip {
        Some(c) => {
            let (a, b) = (px(c.left, c.top), px(c.right, c.bottom));
            [a[0], a[1], b[0], b[1]]
        }
        None => [-1e9, -1e9, 1e9, 1e9],
    };
    inst.tint = [m.sideways, m.corner_dispersion, d, m.tint_follow];
    inst.conta = [g.n as f32, g.camada as u32 as f32, g.esconder.clamp(0.0, 1.0), g.fuse * s];
    inst.lente = [refraction * s, depth * s, m.outer_refraction * k * presence * s, m.outer_depth * k * s];
    inst.disp = [m.dispersion, blur * s * presence.sqrt(), lerp(1.0, m.magnify, presence), presence];
    inst.face = [lo, hi, m.saturation, g.light_bend];
    // vidro_contorno (GitHub #3): a força do aro, como nos outros desenhos do vidro; 100 % = o original. Abaixo disso a linha
    // escura some junto: sem o aro por cima, ela virava um contorno escuro no modo claro
    let fio = crate::vidro::contorno();
    inst.aro = [(m.rim * lerp(1.0, 0.72, d)).min(1.0) * fio, m.rim_width * s.max(1.0), (m.dark_edge * fio.min(1.0) + hc).min(0.9), m.light_spill * presence];
    inst.luz = [m.inner_glow * lerp(1.0, 0.6, d), m.inner_shadow, g.brightness, m.rim_base];
    let oc = px(c.x, c.y);
    inst.pinch = [m.pinch * k * presence * s, m.pinch_width * k * s, oc[0], oc[1]];
    inst.sombra = [shadow * presence, m.shadow_radius * s, m.shadow_y * s, m.shadow_tint];
    let gp = px(glow_at.x, glow_at.y);
    inst.brilho = [gp[0], gp[1], glow * presence, glow_radius * s];
    if apple() && receita(&mut inst, m, d, min_half * 2.0, solid_ui, presence, s) {
        return Some(inst);
    }
    sem_luz(&mut inst);
    Some(inst)
}
/// The value of a setting of Apple's glass slider: clear (0), middle (0.5), tinted (1)
fn deslizador(s: f32, claro: f32, meio: f32, tingido: f32) -> f32 {
    let s = s.clamp(0.0, 1.0);
    if s <= 0.5 {
        lerp(claro, meio, s * 2.0)
    } else {
        lerp(meio, tingido, s * 2.0 - 1.0)
    }
}
/// "Apple Liquid Glass" (experimental). The numbers are measurements of Apple's own glass that others published; the
/// code is ours. From whynotmake-it/flutter_liquid_glass (Apache-2.0, pull requests 171 and 174, fitted against
/// UIGlassEffect on iOS 27): the bevel (20 pt, 60 pt, quarter circle, no dispersion), the face, the glint and the
/// border. From the macOS 26.6 measurements of spacedouut/liquid-glass: the blur that grows with the short side.
/// Returns false for a glass that is not a surface (a plain blur, the tab labels), which stays as it was.
fn receita(inst: &mut Inst, m: &Material, d: f32, lado: f32, solid: f32, presence: f32, s: f32) -> bool {
    if m.sideways > 0.0 || m.refraction <= 0.0 {
        return false;
    }
    // the border and the glint follow "vidro_contorno", and a glass with no edge (the menu bar) has neither
    let fio = if m.rim > 0.0 { crate::vidro::contorno() } else { 0.0 };
    let meia = lado * 0.5;
    // the thumb that turns into a lens while held: Apple's loupe, with no wash
    let lente = m.glass_tint_response <= 0.0;
    // the clear variant, which ignores the slider
    let claro = (lente || m.light_range.0 < 0.3) as u32 as f32;
    let frost = posicao_apple();
    // Apple keeps some frost at the Clear end of its slider; here the last quarter of the way fades to the blur and the
    // face of its clear variant, so that all the way to Clear is clear (the bending stays the one of regular glass)
    // (with "Reduce transparency" the glass is solid at any place of the slider)
    let solto = claro.max(1.0 - smoothstep(0.0, 0.25, frost)) * (1.0 - solid);
    let (altura, desvio) = if lente {
        ((8.0f32).min(meia * 0.5), (34.5f32).min(meia))
    } else {
        // regular glass fits its shape, clear glass does not
        (lerp((20.0f32).min(meia * 0.5), (20.0f32).min(meia), claro), lerp((60.0f32).min(meia), 60.0, claro))
    };
    inst.lente = [desvio * presence * s, altura.max(0.1) * s, 0.0, 0.1];
    inst.pinch[0] = 0.0;
    inst.disp[0] = 0.0;
    // the larger the glass, the softer what is behind it
    let base = 1.6 * (4.0 - (160.0 - lado) / 42.0).clamp(4.0 / 3.0, 4.0);
    let cresce = (frost.min(0.5) + 2.0 * (frost - 0.5).max(0.0)).exp();
    let regular = base * cresce;
    let sigma = if lente { 0.0 } else { lerp(regular, 0.35, solto) + 12.0 * solid };
    inst.disp[1] = SIGMA_PARA_RAIO * sigma * s * presence.sqrt();
    // The face. Light glass is a near-white wash that gets denser towards Tinted. Apple's regular dark glass gets darker
    // on that way; dark glass here has the face of Apple's clear variant at any place of the slider, which "only blurs"
    // there (asked for by a user: more blur, not darker)
    let t_claro = deslizador(frost, 0.592, 0.468, 0.286);
    let limpa = if lente { (0.0, 1.0) } else { (0.126, 0.954) };
    let fosco = 1.0 - 0.9 * solid;
    let limpo = solto.max(d);
    let t = lerp(t_claro, limpa.1, limpo) * fosco;
    let e = lerp((1.0 - t_claro * fosco) * 0.99, limpa.0, limpo);
    let lift = lerp(0.13, 0.0, limpo);
    let croma = lerp(deslizador(frost, 1.17, 0.982, 0.751), if lente { 1.0 } else { 1.057 }, limpo) * fosco;
    inst.maca = [1.0, lente as u32 as f32, lift, croma];
    let hc = if aumentar_contraste() { 0.4 } else { 0.0 };
    inst.cara = [e, t, ((lerp(lerp(0.43, 0.88, d), 0.36, claro) + hc) * fio).min(1.0), lerp(lerp(0.77, 1.0, d), 1.0, claro) * (1.0 - hc)];
    inst.brio = [0.252 * fio * if lente { 0.9 } else { 1.0 }, lerp(0.036, 0.0, claro), claro, 0.0];
    // dark glass casts a weaker shadow
    inst.sombra[0] *= lerp(1.0, 0.6, d);
    true
}
/// the radius `sample_bg` takes for a Gaussian of 1 px (measured by WacOSVidroApple)
const SIGMA_PARA_RAIO: f32 = 1.4;
/// O vidro do WacOS sem a luz do rust-glass (pedido do usuário, 18-19/12: "remover essa luz embaixo de tudo"): sem a
/// luz que atravessa o corpo e acende a borda de baixo (inner_glow e o halo dela), sem o fundo de fora puxado para a
/// borda (light_spill), o aro igual em volta toda (rim_base = 1, fino e uniforme), a sombra neutra (shadow_tint = 0) e
/// sem o clarão do toque (o inchar e esticar do toque continuam). Vale para toda peça, em qualquer material
fn sem_luz(inst: &mut Inst) {
    inst.luz[0] = 0.0; // inner_glow
    inst.luz[3] = 1.0; // rim_base
    inst.aro[3] = 0.0; // light_spill
    inst.sombra[3] = 0.0; // shadow_tint
    inst.brilho[2] = 0.0; // a luz do toque
}

// ================= Claro/escuro conforme o fundo (Context::backdrop)

/// o que o vidro pequeno mede atrás de si e a troca claro/escuro com histerese (Adapt do rust-glass)
#[derive(Clone, Copy, Debug, Default)]
pub struct Adapta {
    pub mean: f32,
    pub dev: f32,
    pub known: bool,
    pub is_dark: bool,
    pub dark: Spring,
    pub boost: Spring,
    iniciado: bool,
}
/// Backdrop: 0 = vidro claro com rótulos escuros, 1 = vidro escuro com rótulos claros
#[derive(Clone, Copy, Debug)]
pub struct Fundo {
    pub darkness: f32,
    pub shadow_boost: f32,
    pub movendo: bool,
}
impl Fundo {
    /// a cor do texto por cima (Surface::text_color do vidro)
    pub fn cor_texto(&self) -> Cor4 {
        if self.darkness > 0.5 {
            Cor4::gray(0.97)
        } else {
            Cor4::gray(0.04)
        }
    }
}
impl Adapta {
    /// `adaptive` = elemento pequeno (troca com o fundo); senão segue o tema
    pub fn passo(&mut self, dark_theme: bool, adaptive: bool, dt: f32) -> Fundo {
        if !self.iniciado {
            self.iniciado = true;
            self.mean = if dark_theme { 0.1 } else { 0.9 };
            self.is_dark = dark_theme;
        }
        if !adaptive {
            self.is_dark = dark_theme;
        } else if self.known {
            let (to_dark, to_light) = if dark_theme { (0.62, 0.78) } else { (0.30, 0.44) };
            if self.is_dark && self.mean > to_light {
                self.is_dark = false;
            } else if !self.is_dark && self.mean < to_dark {
                self.is_dark = true;
            }
        }
        let mut moving = self.dark.step(self.is_dark as u32 as f32, Tuning::new(0.32, 1.0), dt);
        moving |= self.boost.step((self.dev * 4.0).min(1.0), Tuning::new(0.4, 1.0), dt);
        Fundo { darkness: self.dark.value.clamp(0.0, 1.0), shadow_boost: self.boost.value.clamp(0.0, 1.0), movendo: moving }
    }
    /// apply_stats: uma medida nova (luminância média e desvio). `true` = o desenho mudaria
    pub fn medida(&mut self, mean: f32, dev: f32) -> bool {
        let mut changed = false;
        if !self.known {
            changed = true;
            self.known = true;
            self.dark = Spring::default();
        }
        changed |= (self.mean - mean).abs() > 0.012 || (self.dev - dev).abs() > 0.02;
        self.mean = mean;
        self.dev = dev;
        changed
    }
}

// ================= Surgir (widgets/popup.rs)

/// o desfoque do conteúdo de uma superfície que acabou de começar a se formar
pub const BLUR_WHILE_FORMING: f32 = 10.0;
/// quanto o vidro de um popup existe no progresso `t`
pub fn popup_presence(t: f32) -> f32 {
    smoothstep(0.0, 0.4, t)
}
/// Um popup/menu/diálogo que cresce da origem (o botão que o abriu) e volta para ela ao fechar
#[derive(Clone, Copy, Debug, Default)]
pub struct Surgir {
    pub shape: SpringRect,
    pub t: Spring,
    pub vivo: bool,
}
/// um quadro do surgir: a forma agora, o progresso, a presença do vidro, a opacidade e o desfoque do conteúdo
#[derive(Clone, Copy, Debug)]
pub struct QuadroSurgir {
    pub shape: RectF,
    pub t: f32,
    pub presence: f32,
    pub show: f32,
    pub blur: f32,
    pub raio: f32,
    pub movendo: bool,
    /// fechou de vez: pode esconder a janela
    pub acabou: bool,
}
impl Surgir {
    /// `origem` = o controle que abriu; `cheio` = o retângulo aberto; `raio_cheio` = 22 no rust-glass
    pub fn passo(&mut self, aberto: bool, origem: RectF, cheio: RectF, raio_cheio: f32, dt: f32) -> QuadroSurgir {
        if aberto && !self.vivo {
            *self = Surgir { shape: SpringRect::new(origem), t: Spring::new(0.0), vivo: true };
        }
        let target = if aberto { cheio } else { origem };
        let (pt, st) = if aberto { (tuning(Tuning::new(0.36, 0.80)), tuning(Tuning::new(0.40, 0.72))) } else { (tuning(Tuning::new(0.30, 0.95)), tuning(Tuning::new(0.30, 0.95))) };
        let mut moving = self.shape.step_within(target, pt, st, dt, POINTS);
        moving |= self.t.step(aberto as u32 as f32, tuning(Tuning::new(if aberto { 0.30 } else { 0.24 }, 1.0)), dt);
        let acabou = !aberto && (!moving || self.t.value < 0.01);
        if acabou {
            self.vivo = false;
        }
        let t = self.t.value.clamp(0.0, 1.0);
        let shape = self.shape.rect();
        let raio = lerp((origem.bottom - origem.top) * 0.5, raio_cheio, t).min((shape.bottom - shape.top) * 0.5);
        QuadroSurgir {
            shape,
            t,
            presence: popup_presence(t),
            show: smoothstep(0.30, 0.85, t),
            blur: BLUR_WHILE_FORMING * (1.0 - smoothstep(0.30, 0.95, t)),
            raio,
            movendo: moving,
            acabou,
        }
    }
}
/// o material de um popup no progresso `t` (regular virando thick)
pub fn material_popup(t: f32) -> Material {
    Material::REGULAR.lerp(&Material::THICK, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sombra_some_sem_folga_e_fica_inteira_com_folga() {
        let rf = |left: f32, top: f32, right: f32, bottom: f32| RectF { left, top, right, bottom };
        let v = Vidro::new(rf(0.0, 0.0, 200.0, 100.0), Corner::Radius(20.0), Material::THICK);
        // a peça do tamanho da janela: nenhuma sombra (antes enchia os cantos retos da janela)
        let s0 = v.sombra_que_cabe(rf(0.0, 0.0, 200.0, 100.0));
        assert_eq!(s0.material.shadow, 0.0);
        // folga de sobra: a sombra fica como estava
        let m = v.material;
        let longe = m.shadow_radius * 2.0 + m.shadow_y.abs() + 10.0;
        let s1 = v.sombra_que_cabe(rf(-longe, -longe, 200.0 + longe, 100.0 + longe));
        assert_eq!(s1.material.shadow, m.shadow);
        assert_eq!(s1.material.shadow_radius, m.shadow_radius);
        // meia folga: a sombra encolhe e cabe
        let meio = (m.shadow_radius * 2.0 + m.shadow_y.abs()) / 2.0;
        let s2 = v.sombra_que_cabe(rf(-meio, -meio, 200.0 + meio, 100.0 + meio));
        assert!(s2.material.shadow > 0.0 && s2.material.shadow < m.shadow);
        assert!(s2.material.shadow_radius * 2.0 + s2.material.shadow_y.abs() <= meio + 1e-3);
    }

    /// the menu bar has no edge: same Apple face, without the border and the glint
    /// (called by the test below: both read `vidro_contorno`, which is shared)
    fn apple_glass_without_an_edge() {
        let faz = |m: Material| {
            let mut i = Inst::default();
            assert!(receita(&mut i, &m, 1.0, 37.0, 0.0, 1.0, 1.0));
            i
        };
        let com = faz(Material::REGULAR);
        let sem = faz(Material { rim: 0.0, rim_base: 0.0, ..Material::REGULAR });
        assert!(com.cara[2] > 0.0 && com.brio[0] > 0.0);
        assert_eq!((sem.cara[2], sem.brio[0]), (0.0, 0.0));
        assert_eq!((sem.cara[0], sem.cara[1], sem.disp[1], sem.maca), (com.cara[0], com.cara[1], com.disp[1], com.maca));
    }
    #[test]
    fn contorno_do_vidro_muda_o_aro() {
        forcar_apple(Some(false), None); // the usual glass, whatever this PC has set
        let v = Vidro::new(RectF { left: 0.0, top: 0.0, right: 200.0, bottom: 100.0 }, Corner::Radius(20.0), Material::THICK);
        let aro = |c: &str| {
            crate::vidro::set_contorno(c);
            instancia(&v, 1.0, V2::ZERO).unwrap().aro
        };
        let (nada, normal, forte) = (aro("0"), aro("100"), aro("200"));
        crate::vidro::set_contorno("100");
        forcar_apple(None, None);
        apple_glass_without_an_edge();
        assert_eq!(nada[0], 0.0);
        assert_eq!(normal[0], Material::THICK.rim.min(1.0)); // 100 % = o desenho original
        assert_eq!(forte[0], normal[0] * 2.0);
        assert!(nada[2] < normal[2]); // a linha escura some com o aro
        assert_eq!(forte[1..], normal[1..]);
    }

    #[test]
    fn primeiro_passo_pula() {
        let mut s = Spring::default();
        assert!(!s.step(5.0, Tuning::PRESS, 0.016));
        assert_eq!(s.value, 5.0);
    }

    #[test]
    fn independe_da_taxa() {
        let run = |dt: f32, n: usize| {
            let mut s = Spring::new(0.0);
            for _ in 0..n {
                s.step(1.0, Tuning::PRESS, dt);
            }
            s.value
        };
        assert!((run(1.0 / 60.0, 12) - run(1.0 / 240.0, 48)).abs() < 1e-3);
    }

    #[test]
    fn area_conservada_levantado() {
        let mut d = Thumb::default();
        let dt = 1.0 / 60.0;
        for i in 0..120 {
            let t = i as f32 * dt;
            let f = d.step(dt, 200.0 + 120.0 * (t * 6.0).sin(), Tuning::new(0.085, 0.95), true, v2(37.0, 24.0), v2(50.0, 34.0));
            if i >= 60 {
                assert!((f.size.x * f.size.y / (50.0 * 34.0) - 1.0).abs() < 0.02, "{:?}", f.size);
            }
        }
    }

    #[test]
    fn elastico_nunca_passa() {
        for d in [-1e4, -10.0, 0.0, 3.0, 1e5] {
            assert!(rubber_band(d, 12.0).abs() <= 12.0);
        }
    }
}

// ================= Rolagem com molas e elástico (para todos os apps e o Shell)

#[derive(Clone, Copy)]
struct Rolando {
    campo: *mut f32,
    janela: isize,
    /// a posição sem o elástico e o alvo da roda (pode passar das bordas)
    pos: Spring,
    alvo: f32,
    max: f32,
    roda_em: std::time::Instant,
    rel: Relogio,
    /// o último valor escrito no campo: se o app o mudou (limitou no desenho), esse é o fim de verdade
    escrito: f32,
}
thread_local! {
    static ROLANDO: std::cell::RefCell<(Vec<Rolando>, usize)> = const { std::cell::RefCell::new((Vec::new(), 0)) };
}
/// Rola `campo` (a posição da rolagem de um app, em pt) por `delta` dentro de 0..`max`: com as "Animações líquidas" a
/// posição segue a roda numa mola do rust-glass (rolagem com inércia, interrompível), passa da borda com elástico
/// (rubber_band) e volta quando a roda para; `janela` é redesenhada a cada quadro. Desligado (ou Reduzir movimento):
/// muda na hora, como antes. `campo` tem de durar (o estado global do app).
pub fn rolar_campo(campo: &'static mut f32, delta: f32, max: f32, janela: windows::Win32::Foundation::HWND) {
    let max = max.max(0.0);
    if !ligado() || reduzir_movimento() {
        *campo = (*campo + delta).clamp(0.0, max);
        return;
    }
    let p = campo as *mut f32;
    ROLANDO.with(|r| {
        let mut r = r.borrow_mut();
        let agora = std::time::Instant::now();
        if let Some(e) = r.0.iter_mut().find(|e| e.campo == p) {
            e.alvo = (e.alvo + delta).clamp(-160.0, max + 160.0);
            e.max = max;
            e.roda_em = agora;
        } else {
            let v = unsafe { *p };
            r.0.push(Rolando { campo: p, janela: janela.0 as isize, pos: Spring::new(v), alvo: (v + delta).clamp(-160.0, max + 160.0), max, roda_em: agora, rel: Relogio::default(), escrito: v });
        }
        if r.1 == 0 {
            r.1 = unsafe { windows::Win32::UI::WindowsAndMessaging::SetTimer(None, 0, QUADRO_MS, Some(tique_rolagem)) };
        }
    });
}
/// a rolagem de `campo` está andando (o app não deve mexer no valor enquanto isso)
pub fn rolando(campo: &f32) -> bool {
    let p = campo as *const f32 as *mut f32;
    ROLANDO.with(|r| r.borrow().0.iter().any(|e| e.campo == p))
}
/// Um passo das rolagens desta thread (a mola de cada campo, com o dt de verdade). true = alguma ainda anda.
/// Os campos são válidos até `esquecer_rolagem` (o contrato de `rolar_campo`), como no timer de antes.
unsafe fn passo_rolagens() -> bool {
    ROLANDO.with(|r| {
        let mut r = r.borrow_mut();
        r.0.retain_mut(|e| {
            let dt = e.rel.dt();
            // o app limitou a rolagem (o fim que só ele sabe): passa a ser o máximo
            let atual = *e.campo;
            if atual < e.escrito - 0.5 && e.escrito > 0.0 {
                e.max = e.max.min(atual.max(0.0));
                e.alvo = e.alvo.min(e.max + 160.0);
                e.pos.set(atual);
            }
            // passou da borda e a roda parou há 120 ms: o alvo volta para dentro (o elástico solta)
            if e.roda_em.elapsed().as_secs_f32() > 0.12 {
                e.alvo = e.alvo.clamp(0.0, e.max);
            }
            let mexe = e.pos.step_within(e.alvo, Tuning::new(0.30, 1.0), dt, 0.05);
            let v = e.pos.value;
            let visivel = if v < 0.0 {
                -rubber_band(-v, 70.0)
            } else if v > e.max {
                e.max + rubber_band(v - e.max, 70.0)
            } else {
                v
            };
            *e.campo = if mexe { visivel } else { e.alvo.clamp(0.0, e.max) };
            e.escrito = *e.campo;
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(windows::Win32::Foundation::HWND(e.janela as *mut _), None, false);
            mexe || e.roda_em.elapsed().as_secs_f32() <= 0.12
        });
        !r.0.is_empty()
    })
}
unsafe extern "system" fn tique_rolagem(_: windows::Win32::Foundation::HWND, _: u32, id: usize, _: u32) {
    if !passo_rolagens() {
        ROLANDO.with(|r| {
            let mut r = r.borrow_mut();
            if r.0.is_empty() && r.1 == id {
                let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(None, id);
                r.1 = 0;
            }
        });
    }
}
/// A rolagem no ritmo da tela: chame no começo do WM_PAINT e peça o próximo quadro enquanto devolver true. O timer
/// de QUADRO_MS anda fora de fase com a tela: o EndDraw/Present espera a atualização, e o tique que chegava tarde no
/// quadro deixava pouco tempo para pintar; o quadro era perdido e o seguinte pulava o dobro (a barra lateral do
/// Finder "travando": no vídeo de 21/12, deslocamentos de +21 +0 +30 +0 +43 px por quadro). Dando o passo no próprio
/// quadro, cada pintura sai logo depois da atualização da tela, com a mola no tempo certo. O timer continua como
/// reserva (janela coberta, quadro que não espera a tela).
pub fn rolagem_no_quadro() -> bool {
    unsafe { passo_rolagens() }
}
/// o campo vai deixar de existir (um menu fechando): a rolagem dele para de escrever nele
pub fn esquecer_rolagem(campo: *const f32) {
    ROLANDO.with(|r| r.borrow_mut().0.retain(|e| e.campo as *const f32 != campo));
}

/// A mola do rust-glass saindo de 0 para 1 em repouso, `t` s depois do começo (a solução exata; para animações
/// marcadas por tempo, como nos apps): passa de 1 com amortecimento < 1
pub fn mola_de_0_a_1(t: f32, response: f32, damping: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    let mut m = Spring::new(0.0);
    m.step_within(1.0, tuning(Tuning::new(response, damping)), t, 1e-4); // (step_within já aplica a velocidade)
    m.value
}
