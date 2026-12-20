//! Kit de componentes do WacOS: os controles que os apps desenhavam cada um do seu jeito (botão, interruptor,
//! caixa de seleção, barra de progresso, segmentos). Desenham no alvo do `app2d` e seguem o tema atual
//! (`tema::vidro()`: Tahoe e Golden Gate = vidro; Sequoia = chapado). O app só diz onde, o quê e em que estado;
//! guardar a área clicável continua com o app (cada um já tem a sua lista de `hits`).
//!
//! Para o app que já tem as suas cores (Forçar Encerrar, Relógio), `Papel::Cores` e `Botao::borda` mantêm o visual
//! que ele tinha; quem não tem usa `Papel::Normal`/`Principal`/`Perigo` e herda o tema.
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::app2d::{self, br, dark, fill, fmt_wa, rt, stroke_rect, text};
use crate::*;

/// o azul de destaque do sistema
pub fn destaque() -> Cor {
    rgb(0, 122, 255, 1.0)
}
/// o vermelho de ação destrutiva
pub fn perigo() -> Cor {
    rgb(255, 59, 48, 1.0)
}

#[derive(Clone, Copy)]
pub enum Papel {
    /// a ação principal: cor de destaque, texto branco
    Principal,
    /// a ação comum: vidro no Tahoe, cinza chapado nos outros temas
    Normal,
    /// a ação comum sem vidro: cápsula cinza translúcida (Tahoe) ou o botão branco com sombra fina (Sequoia)
    Plano,
    /// ação destrutiva: vermelho, texto branco
    Perigo,
    /// o app manda o fundo e o texto
    Cores { fundo: Cor, texto: Cor },
}

type Alvo<'a> = (&'a ID2D1RenderTarget, &'a ID2D1SolidColorBrush);

#[derive(Clone, Copy)]
pub struct Botao<'a> {
    pub r: RectF,
    pub texto: &'a str,
    pub papel: Papel,
    pub ativo: bool,
    /// o ponteiro está em cima
    pub hover: bool,
    /// contorno fino (só para `Papel::Cores` e `Normal` chapado)
    pub borda: Option<Cor>,
    /// raio dos cantos; None = cápsula no vidro e 6 nos outros temas
    pub raio: Option<f32>,
    pub tamanho: f32,
    /// para o app que desenha num alvo próprio (Finder, Ajustes): None = o alvo do app2d
    pub alvo: Option<Alvo<'a>>,
    /// a fonte do app (com a troca de fonte para CJK); None = a do app2d no `tamanho`
    pub formato: Option<&'a IDWriteTextFormat>,
    /// a cor de destaque do app (a escolhida nos Ajustes); None = o azul do sistema
    pub destaque: Option<Cor>,
    /// força escuro/claro e vidro/chapado (o app que já sabe); None = o do tema atual
    pub escuro: Option<bool>,
    pub vidro: Option<bool>,
}

impl<'a> Botao<'a> {
    pub fn novo(r: RectF, texto: &'a str, papel: Papel) -> Self {
        Botao { r, texto, papel, ativo: true, hover: false, borda: None, raio: None, tamanho: 13.0, alvo: None, formato: None, destaque: None, escuro: None, vidro: None }
    }
    pub fn ativo(mut self, v: bool) -> Self {
        self.ativo = v;
        self
    }
    pub fn hover(mut self, v: bool) -> Self {
        self.hover = v;
        self
    }
    pub fn borda(mut self, c: Cor) -> Self {
        self.borda = Some(c);
        self
    }
    pub fn raio(mut self, v: f32) -> Self {
        self.raio = Some(v);
        self
    }
    pub fn tamanho(mut self, v: f32) -> Self {
        self.tamanho = v;
        self
    }
    pub fn em(mut self, rt: &'a ID2D1RenderTarget, br: &'a ID2D1SolidColorBrush) -> Self {
        self.alvo = Some((rt, br));
        self
    }
    pub fn formato(mut self, f: &'a IDWriteTextFormat) -> Self {
        self.formato = Some(f);
        self
    }
    pub fn destaque(mut self, c: Cor) -> Self {
        self.destaque = Some(c);
        self
    }
    pub fn tema(mut self, escuro: bool, vidro: bool) -> Self {
        self.escuro = Some(escuro);
        self.vidro = Some(vidro);
        self
    }
    pub fn desenhar(self) {
        botao(self)
    }
}

fn clarear(c: Cor, d: f32) -> Cor {
    col((c.r + d).min(1.0), (c.g + d).min(1.0), (c.b + d).min(1.0), c.a)
}
unsafe fn cheio(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: RectF, c: Cor, rad: f32) {
    br.SetColor(&c);
    rt.FillRoundedRectangle(&rr(r, rad, rad), br);
}
unsafe fn contorno(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: RectF, c: Cor, rad: f32, larg: f32) {
    br.SetColor(&c);
    rt.DrawRoundedRectangle(&rr(r, rad, rad), br, larg, None);
}

/// o botão redondo de vidro (sombra em três camadas, fundo claro/escuro, fio fino). Usado pelo `Botao` e por
/// `app2d::glass_button`.
pub unsafe fn vidro_botao(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: RectF, escuro: bool, hot: bool, rad: f32) {
    // os botões de vidro dos apps ficam em barras e folhas de vidro: preenchimento, como o Button do rust-glass
    if liquido_on() && botao_em_vidro(rt, r, rad, escuro) {
        return;
    }
    for k in (1..=3).rev() {
        let k = k as f32;
        cheio(rt, br, rf(r.left - k * 0.5, r.top + k * 0.6, r.right + k * 0.5, r.bottom + k * 1.1), col(0.0, 0.0, 0.0, if escuro { 0.10 } else { 0.035 }), rad + k);
    }
    let v = if hot { 0.95 } else { 0.985 };
    let mut c = if escuro { col(0.24, 0.24, 0.245, 1.0) } else { col(v, v, v, 1.0) };
    if escuro && hot {
        c = col(0.29, 0.29, 0.295, 1.0);
    }
    cheio(rt, br, r, c, rad);
    contorno(rt, br, rf(r.left + 0.25, r.top + 0.25, r.right - 0.25, r.bottom - 0.25), if escuro { col(1.0, 1.0, 1.0, 0.13) } else { col(0.0, 0.0, 0.0, 0.09) }, rad - 0.25, 0.5);
}

/// desenha um botão (o texto centralizado, o fundo conforme o papel e o estado)
pub fn botao(b: Botao) {
    let escuro = b.escuro.unwrap_or_else(dark);
    let vidro = b.vidro.unwrap_or_else(crate::tema::vidro);
    let (rt_, br_) = b.alvo.unwrap_or_else(|| (rt(), br()));
    let r = b.r;
    let alt = r.bottom - r.top;
    let rad = b.raio.unwrap_or(if vidro || alt < 14.0 { alt / 2.0 } else { 6.0 });
    let mut cor_texto = if escuro { rgb(255, 255, 255, 1.0) } else { rgb(0, 0, 0, 0.85) };
    let azul = b.destaque.unwrap_or_else(destaque);
    unsafe {
        let preenchido = |c: Cor| cheio(rt_, br_, r, if b.hover { clarear(c, 0.06) } else { c }, rad);
        match b.papel {
            Papel::Principal | Papel::Perigo if b.ativo => {
                preenchido(if matches!(b.papel, Papel::Perigo) { perigo() } else { azul });
                if vidro && b.destaque.is_none() {
                    // um brilho fino no alto, como o botão de destaque do Tahoe
                    contorno(rt_, br_, rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), col(1.0, 1.0, 1.0, 0.28), (rad - 0.5).max(0.0), 0.7);
                }
                cor_texto = rgb(255, 255, 255, 1.0);
            }
            Papel::Cores { fundo, texto } => {
                preenchido(fundo);
                cor_texto = texto;
            }
            Papel::Principal | Papel::Perigo => {
                // desligado: o destaque apagado
                cheio(rt_, br_, r, Cor { a: 0.5, ..if matches!(b.papel, Papel::Perigo) { perigo() } else { azul } }, rad);
                cor_texto = col(1.0, 1.0, 1.0, 0.5);
            }
            Papel::Plano if !vidro => {
                // Sequoia: branco com a sombra fina embaixo, ou o cinza claro no escuro
                if escuro {
                    cheio(rt_, br_, r, col(1.0, 1.0, 1.0, if b.hover { 0.22 } else { 0.17 }), rad);
                    br_.SetColor(&col(1.0, 1.0, 1.0, 0.06));
                    rt_.DrawLine(pt(r.left + 4.0, r.top + 0.5), pt(r.right - 4.0, r.top + 0.5), br_, 0.8, None);
                } else {
                    cheio(rt_, br_, rf(r.left, r.top + 0.5, r.right, r.bottom + 0.8), col(0.0, 0.0, 0.0, 0.1), rad);
                    cheio(rt_, br_, r, if b.hover { col(0.93, 0.93, 0.94, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) }, rad);
                    contorno(rt_, br_, r, col(0.0, 0.0, 0.0, 0.08), rad, 0.6);
                }
            }
            Papel::Plano => {
                // Tahoe: a cápsula cinza translúcida, sem sombra nem borda
                let base = if escuro { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.07) };
                cheio(rt_, br_, r, Cor { a: base.a + if b.hover && b.ativo { 0.05 } else { 0.0 }, ..base }, rad);
            }
            Papel::Normal => {
                if vidro && b.borda.is_none() {
                    vidro_botao(rt_, br_, r, escuro, b.hover && b.ativo, rad);
                } else {
                    let base = if escuro { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.07) };
                    cheio(rt_, br_, r, if b.hover && b.ativo { Cor { a: (base.a + 0.05).min(1.0), ..base } } else { base }, rad);
                }
            }
        }
        if let Some(c) = b.borda {
            contorno(rt_, br_, rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), c, rad, 1.0);
        }
        if !b.ativo && !matches!(b.papel, Papel::Principal | Papel::Perigo) {
            cor_texto = Cor { a: cor_texto.a * 0.45, ..cor_texto };
        }
        if b.texto.is_empty() {
            return;
        }
        let padrao;
        let f = match b.formato {
            Some(f) => f,
            None => {
                padrao = fmt_wa(b.tamanho, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER);
                &padrao
            }
        };
        br_.SetColor(&cor_texto);
        rt_.DrawText(&crate::util::w(b.texto), f, &r, br_, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
    }
}

/// o interruptor (38 x 22): trilho verde ligado, cinza desligado, bolinha branca
pub fn interruptor(r: RectF, ligado: bool, ativo: bool) {
    let escuro = dark();
    if liquido_on() {
        interruptor_liquido(r, ligado, ativo, escuro);
        return;
    }
    let rad = (r.bottom - r.top) / 2.0;
    let a = if ativo { 1.0 } else { 0.4 };
    let trilho = if ligado {
        rgb(52, 199, 89, a)
    } else if escuro {
        col(1.0, 1.0, 1.0, 0.16 * a)
    } else {
        col(0.0, 0.0, 0.0, 0.12 * a)
    };
    fill(r, trilho, rad);
    let d = (r.bottom - r.top) - 4.0;
    let x = if ligado { r.right - 2.0 - d } else { r.left + 2.0 };
    unsafe {
        br().SetColor(&col(0.0, 0.0, 0.0, 0.18 * a));
        rt().FillEllipse(&ell(pt(x + d / 2.0, r.top + 2.0 + d / 2.0 + 0.8), d / 2.0, d / 2.0), br());
        br().SetColor(&col(1.0, 1.0, 1.0, a));
        rt().FillEllipse(&ell(pt(x + d / 2.0, r.top + 2.0 + d / 2.0), d / 2.0, d / 2.0), br());
    }
}

/// a caixa de seleção (16 x 16) com o centro em `c`
pub fn caixa(c: Ponto, ligada: bool, ativa: bool) {
    let escuro = dark();
    let a = if ativa { 1.0 } else { 0.4 };
    let r = rf(c.x - 8.0, c.y - 8.0, c.x + 8.0, c.y + 8.0);
    if ligada {
        fill(r, Cor { a, ..destaque() }, 4.0);
        app2d::polyline(&[pt(c.x - 4.0, c.y), pt(c.x - 1.0, c.y + 3.0), pt(c.x + 4.5, c.y - 3.5)], col(1.0, 1.0, 1.0, a), 1.8, false);
    } else {
        fill(r, if escuro { col(1.0, 1.0, 1.0, 0.10 * a) } else { col(1.0, 1.0, 1.0, a) }, 4.0);
        stroke_rect(inflate(r, -0.5), if escuro { col(1.0, 1.0, 1.0, 0.30 * a) } else { col(0.0, 0.0, 0.0, 0.25 * a) }, 4.0, 1.0);
    }
}

/// a barra de progresso (altura qualquer; 4 a 6 é o normal), `frac` de 0 a 1
pub fn progresso(r: RectF, frac: f32) {
    let escuro = dark();
    if crate::liquido::ligado() && !crate::liquido::reduzir_movimento() {
        progresso_liquido(r, frac, escuro);
        return;
    }
    let rad = (r.bottom - r.top) / 2.0;
    fill(r, if escuro { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.10) }, rad);
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        let w = ((r.right - r.left) * f).max(r.bottom - r.top);
        fill(rf(r.left, r.top, r.left + w, r.bottom), destaque(), rad);
    }
}

// ---- animação do destaque dos segmentos e das abas
struct Anim {
    de: RectF,
    para: RectF,
    t0: std::time::Instant,
}
thread_local! {
    static ANIMS: std::cell::RefCell<std::collections::HashMap<u64, Anim>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static ANIMANDO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
const DURACAO_MS: f32 = 320.0;
const TIMER_ANIM: usize = 0x4B17;

fn suave(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}
/// o retângulo do destaque agora: a borda que vai na frente chega primeiro e a de trás vem atrás, então a pílula
/// se estica no caminho e se recolhe no fim (o "líquido" do Liquid Glass)
fn entre(de: RectF, para: RectF, t: f32) -> RectF {
    let (frente, atras) = (suave(t * 1.35), suave(t * 0.85));
    let direita = para.left >= de.left;
    let (el, er) = if direita { (atras, frente) } else { (frente, atras) };
    let l = |a: f32, b: f32, k: f32| a + (b - a) * k;
    RectF { left: l(de.left, para.left, el), right: l(de.right, para.right, er), top: l(de.top, para.top, t), bottom: l(de.bottom, para.bottom, t) }
}
unsafe extern "system" fn tick_anim(_: windows::Win32::Foundation::HWND, _: u32, _: usize, _: u32) {
    use windows::Win32::UI::WindowsAndMessaging::KillTimer;
    if !ANIMANDO.with(|a| a.get()) {
        let _ = KillTimer(app2d::wnd(), TIMER_ANIM);
    }
    app2d::invalidate();
}

/// o destaque que desliza até o item selecionado. `id` separa uma tira da outra (qualquer número fixo por tira);
/// `alvo` é o retângulo do item selecionado agora. A primeira vez aparece parado; depois, cada troca anima sozinha
/// (o kit agenda os redesenhos). Chame antes de desenhar o texto dos itens.
pub fn destaque_animado(id: u64, alvo: RectF, cor: Cor, raio: f32) {
    // "Animações líquidas" (todos os temas): o destaque anda num SpringRect do rust-glass (centro e tamanho em molas
    // SMOOTH separadas, interrompível no meio)
    if crate::liquido::ligado() && !crate::liquido::reduzir_movimento() {
        thread_local! {
            static MOLAS: std::cell::RefCell<std::collections::HashMap<u64, (crate::liquido::SpringRect, crate::liquido::Relogio)>> = std::cell::RefCell::new(std::collections::HashMap::new());
        }
        let (r, mexe) = MOLAS.with(|m| {
            let mut m = m.borrow_mut();
            let e = m.entry(id).or_insert_with(|| (crate::liquido::SpringRect::new(alvo), Default::default()));
            let dt = e.1.dt();
            let t = crate::liquido::Tuning::SMOOTH;
            let mexe = e.0.step_within(alvo, t, t, dt, crate::liquido::POINTS);
            if !mexe {
                e.1.parar();
            }
            (e.0.rect(), mexe)
        });
        fill(r, cor, raio);
        pede_quadro(mexe);
        return;
    }
    let agora = std::time::Instant::now();
    let r = ANIMS.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(id).or_insert(Anim { de: alvo, para: alvo, t0: agora - std::time::Duration::from_millis(DURACAO_MS as u64 + 1) });
        let t = (agora - e.t0).as_secs_f32() * 1000.0 / DURACAO_MS;
        let atual = if t >= 1.0 { e.para } else { entre(e.de, e.para, t) };
        let mudou = (alvo.left - e.para.left).abs() > 0.5 || (alvo.right - e.para.right).abs() > 0.5 || (alvo.top - e.para.top).abs() > 0.5 || (alvo.bottom - e.para.bottom).abs() > 0.5;
        if mudou {
            e.de = atual;
            e.para = alvo;
            e.t0 = agora;
            return entre(e.de, e.para, 0.0);
        }
        atual
    });
    let ainda = ANIMS.with(|m| m.borrow().get(&id).map(|e| (agora - e.t0).as_secs_f32() * 1000.0 < DURACAO_MS).unwrap_or(false));
    fill(r, cor, raio);
    if ainda {
        ANIMANDO.with(|a| a.set(true));
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::SetTimer;
            if !app2d::wnd().0.is_null() {
                SetTimer(app2d::wnd(), TIMER_ANIM, crate::liquido::QUADRO_MS, Some(tick_anim));
            }
        }
    } else {
        ANIMANDO.with(|a| a.set(false));
    }
}

/// os segmentos: uma tira com um rótulo por parte, o selecionado destacado (o destaque desliza ao trocar).
/// Devolve a área de cada segmento para o app guardar nos cliques.
pub fn segmentos(id: u64, r: RectF, rotulos: &[&str], sel: usize) -> Vec<RectF> {
    let escuro = dark();
    let rad = (r.bottom - r.top) / 2.0;
    let radius = if crate::tema::vidro() { rad } else { 6.0 };
    fill(r, if escuro { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) }, radius);
    let n = rotulos.len().max(1) as f32;
    let w = (r.right - r.left - 4.0) / n;
    let areas: Vec<RectF> = (0..rotulos.len()).map(|i| rf(r.left + 2.0 + w * i as f32, r.top + 2.0, r.left + 2.0 + w * (i as f32 + 1.0), r.bottom - 2.0)).collect();
    if liquido_on() {
        segmentos_liquido(id, r, &areas, sel, escuro, rotulos, radius);
        return areas;
    } else if let Some(a) = areas.get(sel) {
        destaque_animado(id, *a, if escuro { col(1.0, 1.0, 1.0, 0.20) } else { col(1.0, 1.0, 1.0, 1.0) }, (radius - 2.0).max(4.0));
    }
    let f = fmt_wa(12.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER);
    for (t, s) in rotulos.iter().zip(&areas) {
        text(t, &f, *s, if escuro { rgb(255, 255, 255, 1.0) } else { rgb(0, 0, 0, 0.85) });
    }
    areas
}

/// o campo de busca (lupa + texto ou o aviso em cinza). `foco` desenha o anel de destaque. O texto digitado
/// continua com o app (ou com `app2d::field_open`).
pub fn campo_busca(r: RectF, texto: &str, aviso: &str, foco: bool) {
    let escuro = dark();
    app2d::glass_field(r, escuro);
    let rad = if crate::tema::vidro() { (r.bottom - r.top) / 2.0 } else { 6.0 };
    if foco {
        stroke_rect(inflate(r, -0.5), Cor { a: 0.8, ..destaque() }, rad, 2.0);
    }
    let cy = (r.top + r.bottom) / 2.0;
    app2d::icon_search(pt(r.left + 14.0, cy), if escuro { col(1.0, 1.0, 1.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.5) }, 1.0);
    let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let (t, c) = if texto.is_empty() {
        (aviso, if escuro { col(1.0, 1.0, 1.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.40) })
    } else {
        (texto, if escuro { rgb(255, 255, 255, 0.9) } else { rgb(0, 0, 0, 0.85) })
    };
    text(t, &f, rf(r.left + 28.0, r.top, r.right - 10.0, r.bottom), c);
}

/// o cartão: um painel de cantos redondos (vidro claro no Tahoe, chapado nos outros temas)
pub fn cartao(r: RectF, raio: f32) {
    let escuro = dark();
    if liquido_on() && unsafe { vidro_liquido(rt(), r, raio, escuro, crate::liquido::Material::REGULAR, false) } {
        return;
    }
    if crate::tema::vidro() {
        app2d::glass_field(r, escuro);
        fill(r, if escuro { col(1.0, 1.0, 1.0, 0.04) } else { col(1.0, 1.0, 1.0, 0.5) }, raio);
    } else {
        fill(r, if escuro { col(1.0, 1.0, 1.0, 0.06) } else { col(1.0, 1.0, 1.0, 0.8) }, raio);
    }
    stroke_rect(inflate(r, -0.5), if escuro { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.08) }, raio, 1.0);
}

// ---- "Animações líquidas" (comum::liquido): os controles do rust-glass, com as mesmas molas e formas
// (widgets/segmented.rs, toggle.rs, progress.rs). Num alvo do Direct3D (liquido_gpu::disponivel) o botão vira a
// lente do shader; no HwndRenderTarget do app2d fica a forma e o movimento, com o corpo leitoso da lente levantada.

fn liquido_on() -> bool {
    crate::liquido::ligado() && crate::tema::vidro()
}
#[derive(Default)]
struct EstadoLiq {
    thumb: crate::liquido::Thumb,
    peg: crate::liquido::Pegada,
    rel: crate::liquido::Relogio,
    sel: Option<usize>,
    on: Option<bool>,
    valor: crate::liquido::Spring,
    segurado: bool,
}
thread_local! {
    static LIQ: std::cell::RefCell<std::collections::HashMap<u64, EstadoLiq>> = std::cell::RefCell::new(std::collections::HashMap::new());
}
fn chave_de(r: RectF, tipo: u64) -> u64 {
    (tipo << 56) ^ ((r.left.to_bits() as u64) << 24) ^ (r.top.to_bits() as u64)
}
/// o ponteiro em DIPs da janela e o botão esquerdo apertado (o kit não recebe os eventos do mouse)
fn ponteiro() -> (crate::Ponto, bool) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = ScreenToClient(app2d::wnd(), &mut p);
        let k = app2d::sc().max(0.01);
        (pt(p.x as f32 / k, p.y as f32 / k), GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0)
    }
}
fn pede_quadro(mexendo: bool) {
    if mexendo {
        ANIMANDO.with(|a| a.set(true));
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::SetTimer;
            if !app2d::wnd().0.is_null() {
                SetTimer(app2d::wnd(), TIMER_ANIM, crate::liquido::QUADRO_MS, Some(tick_anim));
            }
        }
    }
}
/// o vidro do botão: a lente do shader quando o alvo é do Direct3D; senão o corpo (sólido em repouso, leitoso levantado)
/// o vidro do botão pelo shader: no alvo do Direct3D lê o que já está desenhado; no HwndRenderTarget do app2d o
/// `fundo` desenha o que fica atrás (num contexto próprio) e o vidro volta pela CPU. Se o shader falhar neste quadro,
/// o botão sólido (nunca some)
fn botao_liquido(g: &crate::liquido::Vidro, fundo: &mut dyn FnMut(&ID2D1DeviceContext)) {
    unsafe {
        if let Ok(dc) = windows::core::Interface::cast::<ID2D1DeviceContext>(rt()) {
            if crate::liquido_gpu::disponivel(&dc) && crate::liquido_gpu::desenhar(&dc, g, crate::liquido_gpu::Fundo::Alvo, 0) {
                return;
            }
        }
        let escuro = dark();
        crate::liquido_gpu::base(if escuro { [30.0 / 255.0, 30.0 / 255.0, 32.0 / 255.0] } else { [246.0 / 255.0, 246.0 / 255.0, 247.0 / 255.0] });
        let ok = crate::liquido_gpu::desenhar_sem_d3d(rt(), g, fundo);
        crate::liquido_gpu::base([0.0; 3]);
        if ok {
            return;
        }
    }
    let r = g.formas[0].rect;
    let rad = (r.bottom - r.top).min(r.right - r.left) / 2.0;
    fill(r, g.material.tint.map(|t| t.alpha(1.0).d2d()).unwrap_or(col(1.0, 1.0, 1.0, 1.0)), rad);
}
/// preenche num contexto qualquer (o fundo desenhado à parte para o vidro)
unsafe fn encher(dc: &ID2D1DeviceContext, r: RectF, c: Cor, rad: f32) {
    if let Ok(b) = dc.CreateSolidColorBrush(&c, None) {
        dc.FillRoundedRectangle(&rr(r, rad, rad), &b);
    }
}

fn segmentos_liquido(id: u64, r: RectF, cells: &[RectF], sel: usize, escuro: bool, rotulos: &[&str], radius: f32) {
    use crate::liquido::{v2, Tuning};
    let n = cells.len();
    if n == 0 {
        return;
    }
    let h = r.bottom - r.top;
    let k = h / 34.0;
    let ox = r.left;
    let (p, botao) = ponteiro();
    let dentro = p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    let (pos, f, cell_w) = LIQ.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(id).or_default();
        let dt = e.rel.dt();
        let held = botao && (dentro || e.segurado);
        let pressed = held && !e.segurado;
        e.segurado = held;
        let cx = |i: usize| (cells[i].left + cells[i].right) * 0.5 - ox;
        let (first, last) = (cx(0), cx(n - 1));
        let dragged = e.peg.alvo(held, pressed, Some(p.x - ox), e.thumb.pos.value, first, last, 8.0 * k);
        let mudou = e.sel.is_some_and(|s| s != sel);
        e.sel = Some(sel);
        if mudou && e.thumb.lift.value < 0.3 {
            e.thumb.lift.value = 0.31; // um toque: pula para dentro da lente na viagem
        }
        let target = dragged.unwrap_or(cx(sel.min(n - 1)));
        let perto = (0..n).min_by(|a, b| (cx(*a) - target).abs().total_cmp(&(cx(*b) - target).abs())).unwrap_or(0);
        let cell_w = cells[perto].right - cells[perto].left;
        let inset = 0.5 * k;
        let rest = v2(cell_w, h - 2.0 * inset);
        let lifted = v2(cell_w * 1.07 + 4.0 * k, h * 1.34);
        let follow = if dragged.is_some() && !pressed { Tuning::new(0.13, 0.9) } else { Tuning::new(0.36, 0.80) };
        let f = e.thumb.step(dt, target, follow, held, rest, lifted);
        if !f.movendo {
            e.rel.parar();
        }
        (e.thumb.pos.value, f, cell_w)
    });
    let _ = cell_w;
    pede_quadro(f.movendo);
    let thumb = crate::liquido::thumb_rect(v2(ox + pos, (r.top + r.bottom) * 0.5), &f, app2d::sc());
    let knob = if escuro { col(0.42, 0.42, 0.42, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) };
    // widgets/segmented.rs: a trilha, os rótulos, o prato do botão (claro ao levantar) e por cima a lente sem tinta
    let lift = f.lift.clamp(0.0, 1.0);
    let clear = crate::liquido::lerp(0.68, 0.92, crate::liquido::tinta_acima_do_padrao());
    let prato = Cor { a: crate::liquido::lerp(1.0, clear, lift), ..knob };
    let trilha = if escuro { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) };
    // os rótulos de fora (médio, cor secundária) e os de dentro do botão (semibold, na cor do texto, maiores
    // com ele levantado), cada um na sua máscara, como no rust-glass
    let quieto = fmt_wa(12.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_CENTER);
    let forte = fmt_wa(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER);
    let cor_q = if escuro { col(1.0, 1.0, 1.0, 0.55 * 0.78) } else { col(0.0, 0.0, 0.0, 0.5 * 0.78) };
    let cor_t = if escuro { col(1.0, 1.0, 1.0, 1.0) } else { col(0.0, 0.0, 0.0, 1.0) };
    let rd = (thumb.bottom - thumb.top) / 2.0;
    let grow = 1.0 + 0.15 * lift;
    let pinta = |alvo: &ID2D1RenderTarget| unsafe { rotulos_mascarados(alvo, r, thumb, rd, rotulos, cells, prato, cor_q, cor_t, grow, &quieto, &forte) };
    pinta(rt());
    let mut g = crate::liquido::thumb_glass(thumb, &f, crate::liquido::Cor4::de(knob), k, escuro);
    let m = &mut g.material;
    m.tint = None;
    m.blur = 0.0;
    m.refraction *= 0.72;
    m.depth *= 0.55;
    m.dispersion *= 0.06;
    m.dark_edge *= 0.10;
    m.inner_glow *= 1.9;
    m.shadow *= 0.48;
    m.shadow_radius *= 1.0 + 0.7 * lift;
    m.shadow_y *= 1.0 + 0.9 * lift;
    m.shadow_tint *= 0.3;
    m.saturation = 1.0;
    m.light_range.0 = 0.0;
    m.dark_range.0 = 0.0;
    botao_liquido(&g, &mut |dc| unsafe {
        encher(dc, r, trilha, radius);
        if let Ok(alvo) = windows::core::Interface::cast::<ID2D1RenderTarget>(dc) {
            pinta(&alvo);
        }
    });
}
/// os rótulos fora do botão (máscara invertida), o prato do botão e os rótulos dentro dele (segmented.rs)
#[allow(clippy::too_many_arguments)]
unsafe fn rotulos_mascarados(rt: &ID2D1RenderTarget, r: RectF, thumb: RectF, rd: f32, rotulos: &[&str], cells: &[RectF], prato: Cor, cor_q: Cor, cor_t: Cor, grow: f32, quieto: &IDWriteTextFormat, forte: &IDWriteTextFormat) {
    let Ok(f) = rt.GetFactory() else { return };
    let Ok(dentro) = f.CreateRoundedRectangleGeometry(&rr(thumb, rd, rd)) else { return };
    let Ok(tudo) = f.CreateRectangleGeometry(&inflate(r, 40.0)) else { return };
    let Ok(fora) = f.CreatePathGeometry() else { return };
    if let Ok(sink) = fora.Open() {
        let _ = tudo.CombineWithGeometry(&dentro, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink);
        let _ = sink.Close();
    }
    let Ok(b) = rt.CreateSolidColorBrush(&cor_q, None) else { return };
    let camada = |g: ID2D1Geometry| D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(g)), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: crate::util::mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
    if let Ok(g) = windows::core::Interface::cast::<ID2D1Geometry>(&fora) {
        let lp = camada(g);
        rt.PushLayer(&lp, None);
        let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
        for (t, c) in rotulos.iter().zip(cells) {
            rt.DrawText(&crate::util::w(t), quieto, c, &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        rt.PopLayer();
    }
    b.SetColor(&prato);
    rt.FillRoundedRectangle(&rr(thumb, rd, rd), &b);
    if let Ok(g) = windows::core::Interface::cast::<ID2D1Geometry>(&dentro) {
        let lp = camada(g);
        rt.PushLayer(&lp, None);
        let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
        b.SetColor(&cor_t);
        let mut old = crate::util::mat::ident();
        rt.GetTransform(&mut old);
        for (t, c) in rotulos.iter().zip(cells) {
            let (cx, cy) = ((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0);
            rt.SetTransform(&crate::util::mat::mul(&crate::util::mat::scale(grow, grow, cx, cy), &old));
            rt.DrawText(&crate::util::w(t), forte, c, &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        rt.SetTransform(&old);
        rt.PopLayer();
    }
}

fn interruptor_liquido(r: RectF, ligado: bool, ativo: bool, escuro: bool) {
    use crate::liquido::{v2, Tuning};
    let k = (r.bottom - r.top) / 27.0;
    let rest = v2(36.0 * k, 23.0 * k);
    let lifted = v2(52.0 * k, 35.0 * k);
    let pad = 2.0 * k;
    let x0 = pad + rest.x * 0.5;
    let x1 = (r.right - r.left) - pad - rest.x * 0.5;
    let (p, botao) = ponteiro();
    let dentro = p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    let (pos, f) = LIQ.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(chave_de(r, 1)).or_default();
        let dt = e.rel.dt();
        let held = ativo && botao && dentro;
        let home = if ligado { x1 } else { x0 };
        if e.on.is_none() {
            e.thumb.pos.set(home);
        }
        if e.on.is_some_and(|o| o != ligado) && e.thumb.lift.value < 0.3 {
            e.thumb.lift.value = 0.31;
        }
        e.on = Some(ligado);
        let f = e.thumb.step(dt, home, Tuning::new(0.32, 0.80), held, rest, lifted);
        if !f.movendo {
            e.rel.parar();
        }
        (e.thumb.pos.value, f)
    });
    pede_quadro(f.movendo || botao && dentro);
    let a = if ativo { 1.0 } else { 0.4 };
    let t = ((pos - x0) / (x1 - x0)).clamp(0.0, 1.0);
    let rad = (r.bottom - r.top) / 2.0;
    fill(r, if escuro { col(1.0, 1.0, 1.0, 0.16 * a) } else { col(0.0, 0.0, 0.0, 0.12 * a) }, rad);
    fill(r, rgb(52, 199, 89, a * t), rad);
    let thumb = crate::liquido::thumb_rect(v2(r.left + pos, (r.top + r.bottom) * 0.5), &f, app2d::sc());
    let g = crate::liquido::thumb_glass(thumb, &f, crate::liquido::Cor4 { r: 1.0, g: 1.0, b: 1.0, a }, k, escuro);
    let (off, on) = (if escuro { col(1.0, 1.0, 1.0, 0.16 * a) } else { col(0.0, 0.0, 0.0, 0.12 * a) }, rgb(52, 199, 89, a * t));
    botao_liquido(&g, &mut |dc| unsafe {
        encher(dc, r, off, rad);
        encher(dc, r, on, rad);
    });
}

/// ProgressBar do rust-glass: o valor anda numa mola (0,5 s, sem quique) e abaixo da altura vira um ponto
fn progresso_liquido(r: RectF, frac: f32, escuro: bool) {
    let h = r.bottom - r.top;
    let v = LIQ.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(chave_de(r, 2)).or_default();
        let dt = e.rel.dt();
        let mexendo = e.valor.step(frac.clamp(0.0, 1.0), crate::liquido::tuning(crate::liquido::Tuning::new(0.5, 1.0)), dt);
        if !mexendo {
            e.rel.parar();
        }
        pede_quadro(mexendo);
        e.valor.value
    });
    fill(r, if escuro { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.10) }, h / 2.0);
    if v > 0.0005 {
        let fw = (r.right - r.left) * v;
        let hh = h.min(fw.max(h * 0.5));
        let cy = (r.top + r.bottom) / 2.0;
        fill(rf(r.left, cy - hh * 0.5, r.left + fw.max(hh), cy + hh * 0.5), destaque(), hh / 2.0);
    }
}

/// Gauge do rust-glass: o anel com o valor numa mola (0,6 s, 0,85), as pontas redondas e o rótulo no meio
pub fn medidor(c: crate::Ponto, tamanho: f32, valor: f32, rotulo: &str, tinta: Cor) {
    use std::f32::consts::TAU;
    let escuro = dark();
    let r = rf(c.x - tamanho / 2.0, c.y - tamanho / 2.0, c.x + tamanho / 2.0, c.y + tamanho / 2.0);
    let v = LIQ.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(chave_de(r, 3)).or_default();
        let dt = e.rel.dt();
        let mexendo = e.valor.step(valor.clamp(0.0, 1.0), crate::liquido::tuning(crate::liquido::Tuning::new(0.6, 0.85)), dt);
        if !mexendo {
            e.rel.parar();
        }
        pede_quadro(mexendo);
        e.valor.value
    });
    let radius = tamanho * 0.5;
    let w = (tamanho * 0.11).clamp(1.0, radius * 0.6);
    let rr = radius - w * 0.5;
    app2d::circle(c, rr, if escuro { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) }, false, w);
    if v > 0.001 {
        let cap = w / (radius - w * 0.5);
        let sweep = (v * TAU).min(TAU - cap * 0.35);
        let passos = ((sweep / TAU) * 96.0).ceil().max(2.0) as usize;
        let a0 = -TAU / 4.0;
        let fim = Cor { r: tinta.r + (1.0 - tinta.r) * 0.2, g: tinta.g + (1.0 - tinta.g) * 0.2, b: tinta.b + (1.0 - tinta.b) * 0.2, a: tinta.a };
        // o degradê do arco: de 20 % mais claro no começo até a tinta no fim (Painter::arc com duas cores)
        for i in 0..passos {
            let (t0, t1) = (i as f32 / passos as f32, (i + 1) as f32 / passos as f32);
            let (b0, b1) = (a0 + sweep * t0, a0 + sweep * t1);
            let cor = Cor { r: fim.r + (tinta.r - fim.r) * t0, g: fim.g + (tinta.g - fim.g) * t0, b: fim.b + (tinta.b - fim.b) * t0, a: tinta.a };
            app2d::line(pt(c.x + rr * b0.cos(), c.y + rr * b0.sin()), pt(c.x + rr * b1.cos(), c.y + rr * b1.sin()), cor, w);
        }
        app2d::circle(pt(c.x + rr * a0.cos(), c.y + rr * a0.sin()), w * 0.5, fim, true, 0.0);
        let b1 = a0 + sweep;
        app2d::circle(pt(c.x + rr * b1.cos(), c.y + rr * b1.sin()), w * 0.5, tinta, true, 0.0);
    }
    let f = fmt_wa((tamanho * 0.22).max(7.0), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER);
    text(rotulo, &f, rf(r.left, c.y - tamanho * 0.2, r.right, c.y + tamanho * 0.2), if escuro { col(0.97, 0.97, 0.97, 1.0) } else { col(0.04, 0.04, 0.04, 1.0) });
}

/// Spinner do rust-glass: 8 traços girando a 1,1 voltas por segundo, a cauda apagando
pub fn girador(c: crate::Ponto, tamanho: f32) {
    use std::f32::consts::TAU;
    let escuro = dark();
    let t = {
        static INICIO: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        INICIO.get_or_init(std::time::Instant::now).elapsed().as_secs_f32()
    };
    let n = 8;
    let head = (t * 1.1).fract() * n as f32;
    let cor = if escuro { col(0.97, 0.97, 0.97, 1.0) } else { col(0.04, 0.04, 0.04, 1.0) };
    for i in 0..n {
        let a = i as f32 / n as f32 * TAU - TAU / 4.0;
        let age = (head - i as f32).rem_euclid(n as f32) / n as f32;
        let k = tamanho * 0.5;
        let (dx, dy) = (a.cos(), a.sin());
        app2d::line(pt(c.x + dx * k * 0.46, c.y + dy * k * 0.46), pt(c.x + dx * k * 0.86, c.y + dy * k * 0.86), Cor { a: 0.12 + 0.62 * (1.0 - age).powf(1.8), ..cor }, tamanho * 0.10);
    }
    pede_quadro(true);
}

// ---- o vidro do rust-glass nos botões, campos e cartões de todos os apps (Animações líquidas)

#[derive(Default)]
struct ToqueLiq {
    toque: crate::liquido::Toque,
    rel: crate::liquido::Relogio,
    segurado: bool,
    quadro: u64,
}
thread_local! {
    static TOQUES: std::cell::RefCell<std::collections::HashMap<u64, ToqueLiq>> = std::cell::RefCell::new(std::collections::HashMap::new());
    static QUADRO_TOQUE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
/// o ponteiro nas coordenadas do alvo (a janela ativa desta thread, a transformação do alvo) e o botão esquerdo
unsafe fn ponteiro_no(rt: &ID2D1RenderTarget) -> (crate::liquido::V2, bool, windows::Win32::Foundation::HWND) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ScreenToClient;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetAsyncKeyState, VK_LBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, WindowFromPoint};
    let mut p = POINT::default();
    let _ = GetCursorPos(&mut p);
    // a janela sob o ponteiro (painéis do Shell sem foco, apps): senão a ativa desta thread
    let sob = WindowFromPoint(p);
    let h = if sob.0.is_null() { GetActiveWindow() } else { sob };
    let _ = ScreenToClient(h, &mut p);
    // as coordenadas do alvo são DIPs do DPI dele (não o da janela: há alvos em px, com 96)
    let (mut dx, mut dy) = (96.0f32, 96.0f32);
    rt.GetDpi(&mut dx, &mut dy);
    let k = (dx / 96.0).max(0.5);
    let mut m = windows::Foundation::Numerics::Matrix3x2::default();
    rt.GetTransform(&mut m);
    let (x, y) = (p.x as f32 / k, p.y as f32 / k);
    let v = crate::liquido::V2 { x: (x - m.M31) / m.M11.max(0.01), y: (y - m.M32) / m.M22.max(0.01) };
    (v, GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0, h)
}
/// O toque do rust-glass num botão que é um preenchimento sobre um painel de vidro (Button do rust-glass: "vidro sobre
/// vidro turva os dois", então o botão é cor e acende ao apertar): a forma inchada/esticada e quanto clarear
/// (0,05 × hover + 0,08 × aperto). None = as animações líquidas estão desligadas (o desenho de sempre)
/// Um botão sobre uma superfície de vidro (barra de ferramentas, folha, alerta), como o Button do rust-glass faz
/// (`(_, true)`: "glass on glass muddies both"): um preenchimento `fill_color` do tema (preto 8,5 % no claro, branco
/// 13 % no escuro) mais o clarão do toque (branco 0,05 × hover + 0,08 × aperto), na forma que incha e estica. Antes
/// estes botões eram vidro sobre vidro, com o aro do lado de baixo (a luz que atravessa o corpo) aceso duas vezes: o
/// arco branco grosso embaixo do "Cancelar" e das cápsulas do Safari. false = as animações líquidas estão desligadas
pub unsafe fn botao_em_vidro(rt: &ID2D1RenderTarget, r: RectF, rad: f32, escuro: bool) -> bool {
    let Some((g, luz)) = aperto_em_vidro(rt, r) else { return false };
    let k = if (r.bottom - r.top) > 0.0 { (g.bottom - g.top) / (r.bottom - r.top) } else { 1.0 };
    let raio = if rad >= (r.bottom - r.top).min(r.right - r.left) / 2.0 - 0.5 { (g.bottom - g.top).min(g.right - g.left) / 2.0 } else { rad * k };
    let base = if escuro { col(1.0, 1.0, 1.0, 0.13) } else { col(0.0, 0.0, 0.0, 0.085) };
    if let Ok(b) = rt.CreateSolidColorBrush(&base, None) {
        rt.FillRoundedRectangle(&crate::rr(g, raio, raio), &b);
        if luz > 0.001 {
            b.SetColor(&col(1.0, 1.0, 1.0, luz));
            rt.FillRoundedRectangle(&crate::rr(g, raio, raio), &b);
        }
    }
    true
}
/// Um campo de texto ou de busca sobre uma barra ou painel de vidro: a mesma regra do `botao_em_vidro` (vidro sobre
/// vidro turva os dois e acende o aro de baixo duas vezes: o brilho forte embaixo e na ponta direita da busca da App
/// Store), como o campo do macOS 26: o preenchimento do tema (preto 8,5 % no claro, branco 13 % no escuro) e um fio
/// fino e igual em volta, sem o toque (o campo recebe o texto, não incha)
pub unsafe fn campo_em_vidro(rt: &ID2D1RenderTarget, r: RectF, rad: f32, escuro: bool) {
    let base = if escuro { col(1.0, 1.0, 1.0, 0.13) } else { col(0.0, 0.0, 0.0, 0.085) };
    let fio = if escuro { col(1.0, 1.0, 1.0, 0.07) } else { col(0.0, 0.0, 0.0, 0.05) };
    if let Ok(b) = rt.CreateSolidColorBrush(&base, None) {
        rt.FillRoundedRectangle(&crate::rr(r, rad, rad), &b);
        b.SetColor(&fio);
        let m = rf(r.left + 0.25, r.top + 0.25, r.right - 0.25, r.bottom - 0.25);
        rt.DrawRoundedRectangle(&crate::rr(m, (rad - 0.25).max(0.0), (rad - 0.25).max(0.0)), &b, 0.5, None);
    }
}
pub unsafe fn aperto_em_vidro(rt: &ID2D1RenderTarget, r: RectF) -> Option<(RectF, f32)> {
    if !liquido_on() {
        return None;
    }
    let (p, botao, janela) = ponteiro_no(rt);
    let dentro = p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
    let a = TOQUES.with(|t| {
        let mut t = t.borrow_mut();
        let e = t.entry(chave_de(r, 10)).or_default();
        let held = botao && (dentro || e.segurado);
        let pressed = held && !e.segurado;
        e.segurado = held;
        let dt = e.rel.dt();
        let a = e.toque.update(&crate::liquido::Entrada { rect: r, held, hovered: dentro, pressed, pointer: Some(p), press_origin: p }, 1.0, dt);
        if !a.movendo {
            e.rel.parar();
        }
        a
    });
    if a.movendo {
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(janela, None, false);
    }
    Some((a.rect, 0.05 * a.hover + 0.08 * a.amount.max(0.0)))
}
/// Um botão, campo ou cartão de vidro do rust-glass: o material `m`, o toque (cresce, estica para o dedo, acende onde
/// tocou: PressEffect) quando `aperta`, e o claro/escuro do tema. No alvo do Direct3D lê o que já está desenhado; no
/// HwndRenderTarget o vidro sobre a cor da janela (guardado enquanto não muda). false = não deu (o desenho de sempre)
pub unsafe fn vidro_liquido(rt: &ID2D1RenderTarget, r: RectF, rad: f32, escuro: bool, m: crate::liquido::Material, aperta: bool) -> bool {
    vidro_liquido_fundo(rt, r, rad, escuro, m, aperta, None)
}
/// `vidro_liquido` com o fundo de verdade desenhado por quem chama (no contexto que recebe, nas coordenadas do alvo):
/// para vidro dentro de camadas do D2D ou em janelas que não têm o que está atrás no próprio alvo
pub unsafe fn vidro_liquido_fundo(rt: &ID2D1RenderTarget, r: RectF, rad: f32, escuro: bool, m: crate::liquido::Material, aperta: bool, mut fundo: Option<&mut dyn FnMut(&ID2D1DeviceContext)>) -> bool {
    use crate::liquido::{Corner, Entrada, Vidro};
    if crate::liquido_gpu::falhou() || r.right - r.left < 4.0 || r.bottom - r.top < 4.0 {
        return false;
    }
    let canto = if rad >= (r.bottom - r.top).min(r.right - r.left) / 2.0 - 0.5 { Corner::Capsule } else { Corner::Radius(rad) };
    let mut g = Vidro::new(r, canto, m).darkness(escuro as u32 as f32);
    if aperta {
        let (p, botao, janela) = ponteiro_no(rt);
        let dentro = p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
        let q = QUADRO_TOQUE.with(|q| {
            q.set(q.get() + 1);
            q.get()
        });
        let a = TOQUES.with(|t| {
            let mut t = t.borrow_mut();
            let e = t.entry(chave_de(r, 9)).or_default();
            e.quadro = q;
            let held = botao && (dentro || e.segurado) && (e.segurado || dentro);
            let pressed = held && !e.segurado;
            e.segurado = held;
            let dt = e.rel.dt();
            let a = e.toque.update(&Entrada { rect: r, held, hovered: dentro, pressed, pointer: Some(p), press_origin: p }, 1.0, dt);
            if !a.movendo {
                e.rel.parar();
            }
            a
        });
        // os botões que sumiram não seguram memória
        if q % 512 == 0 {
            TOQUES.with(|t| t.borrow_mut().retain(|_, e| q - e.quadro < 512));
        }
        if a.movendo {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(janela, None, false);
        }
        g.formas[0].rect = a.rect;
        a.aplicar(&mut g);
        // a luz do toque num vidro de barra, como o corpo da TabBar do rust-glass: glow * lerp(0.5, 0.2, darkness).
        // Com a força cheia ela virava um clarão branco nas barras escuras ("luzes fortes demais")
        if let Some((p, f)) = g.glow {
            g.glow = Some((p, f * crate::liquido::lerp(0.5, 0.2, escuro as u32 as f32)));
        }
    }
    // onde o que está atrás é transparente (a janela de vidro da Composição), a cor da janela por baixo
    crate::liquido_gpu::base(if escuro { [30.0 / 255.0, 30.0 / 255.0, 32.0 / 255.0] } else { [246.0 / 255.0, 246.0 / 255.0, 247.0 / 255.0] });
    if let Ok(dc) = windows::core::Interface::cast::<ID2D1DeviceContext>(rt) {
        if crate::liquido_gpu::disponivel(&dc) {
            let f = match fundo.as_mut() {
                Some(f) => crate::liquido_gpu::Fundo::Desenhar(*f),
                None => crate::liquido_gpu::Fundo::Alvo,
            };
            let ok = crate::liquido_gpu::desenhar(&dc, &g, f, 0);
            crate::liquido_gpu::base([0.0; 3]);
            return ok;
        }
    }
    if let Some(f) = fundo {
        let ok = crate::liquido_gpu::desenhar_sem_d3d(rt, &g, f);
        crate::liquido_gpu::base([0.0; 3]);
        return ok;
    }
    let ok = crate::liquido_gpu::desenhar_sem_d3d_parado(rt, &g);
    crate::liquido_gpu::base([0.0; 3]);
    ok
}
