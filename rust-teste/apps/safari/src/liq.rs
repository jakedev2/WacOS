//! As "Animações líquidas" do rust-glass (comum::liquido e comum::liquido_gpu) no Safari, como no Finder e no Ajustes:
//!
//! - as cápsulas da barra (voltar/avançar, campo, compartilhar, +, Visão de Abas, extensões) e os botões das faixas
//!   viram vidro do shader, com o toque (cresce, estica para o dedo e acende onde tocou: PressEffect);
//! - o campo de endereço cresce numa mola ao focar e as sugestões saem dele (o Surgir dos popups);
//! - na barra de abas cada aba anda e abre espaço numa mola, e a aba ativa é a gota da TabBar: desliza entre as abas,
//!   levanta virando lente ao arrastar e assenta com mola;
//! - os cartões da Visão de Abas entram numa mola.
//!
//! Tudo atrás de `vidro_animacoes` (Ajustes > Transparência e Efeitos > Animações líquidas) e só nos temas de vidro; com
//! "Reduzir movimento" as molas ficam curtas e sem quique (liquido::tuning). Desligado, o desenho de sempre.

use std::collections::HashMap;

use comum::app2d::*;
use comum::liquido::{self, v2, Corner, Material, QuadroSurgir, Relogio, SpringRect, Surgir, Thumb, ThumbFlex, Tuning, Vidro};
use comum::windows::core::Interface;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::*;

use crate::{a, Tema};

/// as animações líquidas valem agora (ajuste ligado, tema de vidro, o shader não falhou)
pub fn ligado() -> bool {
    liquido::ligado() && a().ajustes.liquid_glass && !crate::ui::escalando() && a().tema != Tema::Sequoia && !comum::liquido_gpu::falhou() && !app2d::modo_foto()
}
/// alguma mola ainda se mexe: o timer de animação da janela pede outro quadro
fn mais_um_quadro() {
    crate::ui::animar("liq", 48);
}

/// o contexto do Direct3D da janela (a swap chain da Composição), onde o shader lê o que já foi desenhado
fn dc() -> Option<ID2D1DeviceContext> {
    let dc: ID2D1DeviceContext = rt().cast().ok()?;
    unsafe { comum::liquido_gpu::disponivel(&dc) }.then_some(dc)
}

/// Uma cápsula de vidro do rust-glass com o toque. false = desligado (quem chamou desenha a de sempre)
pub fn capsula(r: RectF, escuro: bool) -> bool {
    if !ligado() {
        return false;
    }
    // sobre a barra de vidro: preenchimento que incha e acende (Button do rust-glass sobre vidro), não vidro sobre vidro
    unsafe { comum::kit::botao_em_vidro(rt(), r, (r.bottom - r.top) / 2.0, escuro) }
}
/// um botão de vidro com canto `rad` (as faixas de busca e tradução, os botões dos Ajustes)
pub fn botao(r: RectF, rad: f32, escuro: bool) -> bool {
    if !ligado() {
        return false;
    }
    unsafe { comum::kit::botao_em_vidro(rt(), r, rad, escuro) }
}

// ------------------------------------------------------------------ o campo de endereço
struct Campo {
    forma: SpringRect,
    rel: Relogio,
}
static CAMPO: Global<Option<Campo>> = Global::new(None);
/// o campo anda até `alvo` numa mola (cresce ao focar, encolhe ao sair, segue a janela)
pub fn campo(alvo: RectF) -> RectF {
    if !ligado() {
        *CAMPO.get() = None;
        return alvo;
    }
    let c = CAMPO.get().get_or_insert_with(|| Campo { forma: SpringRect::new(alvo), rel: Relogio::default() });
    let dt = c.rel.dt();
    let mexe = c.forma.step_within(alvo, liquido::tuning(Tuning::new(0.36, 0.80)), liquido::tuning(Tuning::new(0.40, 0.72)), dt, liquido::POINTS);
    if mexe {
        mais_um_quadro();
    } else {
        c.rel.parar();
    }
    c.forma.rect()
}

// ------------------------------------------------------------------ popups que saem da origem
struct Popup {
    s: Surgir,
    rel: Relogio,
}
static POPUPS: Global<Option<HashMap<&'static str, Popup>>> = Global::new(None);
/// um quadro do popup `nome` saindo de `origem` até `cheio` (aberto) ou voltando (fechado). None = desligado
pub fn surgir(nome: &'static str, aberto: bool, origem: RectF, cheio: RectF) -> Option<QuadroSurgir> {
    if !ligado() {
        return None;
    }
    let m = POPUPS.get().get_or_insert_with(HashMap::new);
    let p = m.entry(nome).or_insert_with(|| Popup { s: Surgir::default(), rel: Relogio::default() });
    if !aberto && !p.s.vivo {
        return None;
    }
    let dt = p.rel.dt();
    let q = p.s.passo(aberto, origem, cheio, 22.0, dt);
    if q.movendo {
        mais_um_quadro();
    } else {
        p.rel.parar();
    }
    Some(q)
}
/// o popup fechou de vez sem animar (o próximo abre saindo da origem de novo)
pub fn esquecer(nome: &'static str) {
    if let Some(m) = POPUPS.get().as_mut() {
        m.remove(nome);
    }
}
/// o que vem depois fica com a opacidade `k` até `camada_fim(k)` (o conteúdo do popup aparecendo, o cartão entrando)
pub fn camada_inicio(k: f32) {
    if k >= 0.999 {
        return;
    }
    unsafe {
        let lp = D2D1_LAYER_PARAMETERS {
            contentBounds: rf(-1e7, -1e7, 1e7, 1e7),
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: comum::windows::Foundation::Numerics::Matrix3x2::identity(),
            opacity: k.clamp(0.0, 1.0),
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        rt().PushLayer(&lp, None);
    }
}
pub fn camada_fim(k: f32) {
    if k < 0.999 {
        unsafe {
            rt().PopLayer();
        }
    }
}
/// o corpo de um popup em vidro grosso (THICK) na forma do quadro; false = sem o shader (desenhe o de sempre)
pub fn corpo_popup(q: &QuadroSurgir, escuro: bool) -> bool {
    let Some(dc) = dc() else { return false };
    let g = Vidro::new(q.shape, Corner::Radius(q.raio), Material::THICK).presence(q.presence).darkness(escuro as u32 as f32);
    comum::liquido_gpu::base(if escuro { [0.17, 0.17, 0.18] } else { [0.97, 0.97, 0.98] });
    let ok = unsafe { comum::liquido_gpu::desenhar(&dc, &g, comum::liquido_gpu::Fundo::Alvo, 0) };
    comum::liquido_gpu::base([0.0; 3]);
    ok
}

// ------------------------------------------------------------------ a barra de abas
struct Abas {
    /// cada aba (pelo id) anda e muda de largura numa mola
    formas: HashMap<u32, SpringRect>,
    gota: Thumb,
    gota_y: f32,
    iniciada: bool,
    rel: Relogio,
    /// a gota do último quadro, para a lente desenhada por cima dos títulos
    quadro: Option<(RectF, liquido::ThumbFrame)>,
}
static ABAS: Global<Option<Abas>> = Global::new(None);
/// começa um quadro da barra de abas: devolve o dt
pub fn abas_inicio() -> f32 {
    let s = ABAS.get().get_or_insert_with(|| Abas { formas: HashMap::new(), gota: Thumb::default(), gota_y: 0.0, iniciada: false, rel: Relogio::default(), quadro: None });
    s.rel.dt()
}
/// onde a aba `id` está agora (andando até `alvo`); uma aba nova nasce estreita e abre espaço
pub fn aba(id: u32, alvo: RectF, dt: f32) -> RectF {
    if !ligado() {
        return alvo;
    }
    let Some(s) = ABAS.get().as_mut() else { return alvo };
    let f = s.formas.entry(id).or_insert_with(|| SpringRect::new(rf(alvo.left, alvo.top, alvo.left + 2.0, alvo.bottom)));
    let mexe = f.step_within(alvo, liquido::tuning(Tuning::new(0.34, 0.86)), liquido::tuning(Tuning::new(0.34, 0.86)), dt, liquido::POINTS);
    if mexe {
        mais_um_quadro();
    }
    f.rect()
}
/// tira as abas que fecharam
pub fn abas_fim(vivas: &[u32]) {
    if let Some(s) = ABAS.get().as_mut() {
        s.formas.retain(|k, _| vivas.contains(k));
        let mexe = s.quadro.is_some_and(|q| q.1.movendo);
        if !mexe && !crate::ui::anim_rodando("liq") {
            s.rel.parar();
        }
    }
}
/// a gota da aba ativa: desliza até `alvo` (o retângulo da aba ativa), levanta ao arrastar (`segurada`). Devolve onde
/// desenhar a pílula e quanto ela está levantada (0..1). None = desligado
pub fn gota(alvo: RectF, segurada: bool, dt: f32) -> Option<(RectF, f32)> {
    if !ligado() {
        return None;
    }
    let s = ABAS.get().as_mut()?;
    let (w, h) = (alvo.right - alvo.left, alvo.bottom - alvo.top);
    let cx = (alvo.left + alvo.right) / 2.0;
    if !s.iniciada {
        s.gota.pos.set(cx);
        s.iniciada = true;
    }
    s.gota_y = (alvo.top + alvo.bottom) / 2.0;
    let k = (h / 30.0).max(0.5);
    let flex = ThumbFlex::BLOB.liquid(Material::BLOB.liquidity);
    // levantada cresce pouco na altura: a aba do Safari é larga e baixa (a do rust-glass é uma pílula quase redonda) e a
    // gota não pode sair da barra de abas
    let f = s.gota.step_flex(dt, cx, Tuning::new(0.30, 0.90), segurada, v2(w, h), v2(w + 6.0 * k, h * 1.12), flex);
    if f.movendo {
        mais_um_quadro();
    }
    let r = liquido::thumb_rect(v2(s.gota.pos.value, s.gota_y), &f, 1.0);
    s.quadro = Some((r, f));
    Some((r, f.lift.clamp(0.0, 1.0)))
}
/// a lente da gota levantada (Material::BLOB da TabBar) sobre os títulos, dentro de `barra` (nada vaza para a página).
/// Devolve onde a gota está, para quem chamou desenhar o título dela nítido por cima (como os rótulos dentro da gota
/// do rust-glass); None = não há lente agora
pub fn lente_da_gota(escuro: bool, barra: RectF) -> Option<RectF> {
    let (r, f) = ABAS.get().as_ref().and_then(|s| s.quadro)?;
    let lift = f.lift.clamp(0.0, 1.0);
    if lift < 0.003 || !ligado() {
        return None;
    }
    let dc = dc()?;
    let veu = liquido::veu_da_bolha();
    let mut m = Material::BLOB;
    // a ótica da gota é medida para uma pílula de ~60 px: numa aba larga e baixa ela puxa a imagem de longe e
    // estica tudo em faixas. Aqui ela dobra só a beirada, na escala da altura da aba
    let alto = ((r.bottom - r.top) / 44.0).clamp(0.35, 1.0);
    m.refraction *= 0.45 * alto * (1.0 - 0.55 * veu);
    m.depth *= 0.6;
    m.pinch = 0.0;
    m.dispersion *= 0.35 * (1.0 - 0.7 * veu);
    m.corner_dispersion *= 0.3;
    m.shadow *= 0.7;
    m.shadow_radius *= 0.6;
    m.shadow_y *= 0.5;
    m.inner_glow += 0.10 * veu;
    let mut g = Vidro::new(r, Corner::Stretched { base: f.base, power: liquido::lerp(2.18, 2.3, lift) }, m).presence(lift).darkness(escuro as u32 as f32);
    g.light_bend = f.bend;
    // (sem g.clip: o shader escreve sem mistura e o recorte deixaria um buraco transparente; a gota baixa e a sombra
    // curta já ficam dentro da barra)
    let _ = barra;
    comum::liquido_gpu::base(if escuro { [0.16, 0.16, 0.17] } else { [0.97, 0.97, 0.98] });
    let ok = unsafe { comum::liquido_gpu::desenhar(&dc, &g, comum::liquido_gpu::Fundo::Alvo, 0) };
    comum::liquido_gpu::base([0.0; 3]);
    ok.then_some(r)
}

// ------------------------------------------------------------------ a Visão de Abas
struct Cartoes {
    entrada: HashMap<u32, liquido::Spring>,
    rel: Relogio,
}
static CARTOES: Global<Option<Cartoes>> = Global::new(None);
/// a Visão de Abas abriu: os cartões entram de novo
pub fn cartoes_de_novo() {
    *CARTOES.get() = None;
}
/// começa um quadro da Visão de Abas: o dt
pub fn cartoes_inicio() -> f32 {
    CARTOES.get().get_or_insert_with(|| Cartoes { entrada: HashMap::new(), rel: Relogio::default() }).rel.dt()
}
/// o cartão `k` (na ordem da grade) entrando: escala e opacidade (0..1). Um atraso pequeno por cartão, como uma onda
pub fn cartao(id: u32, ordem: usize, r: RectF, dt: f32) -> (RectF, f32) {
    if !ligado() {
        return (r, 1.0);
    }
    let Some(c) = CARTOES.get().as_mut() else { return (r, 1.0) };
    let s = c.entrada.entry(id).or_insert_with(|| liquido::Spring::new(-(ordem.min(12) as f32) * 0.06));
    let mexe = s.step(1.0, liquido::tuning(Tuning::new(0.42, 0.74)), dt);
    if mexe {
        mais_um_quadro();
    }
    let t = s.value.max(0.0);
    let k = 0.86 + 0.14 * t;
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let (w, h) = ((r.right - r.left) * k, (r.bottom - r.top) * k);
    (rf(cx - w / 2.0, cy - h / 2.0 + (1.0 - t.min(1.0)) * 18.0, cx + w / 2.0, cy + h / 2.0 + (1.0 - t.min(1.0)) * 18.0), t.clamp(0.0, 1.0))
}

// ------------------------------------------------------------------ o zoom da aba (Visão de Abas <-> página)
/// a foto da aba anda numa mola entre o cartão da Visão de Abas e a página. Enquanto anda, a janela do motor fica
/// escondida (a foto ocupa o lugar dela) e só volta quando a mola assenta
struct Zoom {
    id: u32,
    forma: SpringRect,
    de: RectF,
    alvo: Option<RectF>,
    rel: Relogio,
    /// true = do cartão para a página; false = da página de volta para o cartão
    abrindo: bool,
    /// quadros esperando a grade dizer onde fica o cartão (o cartão pode não aparecer: busca, fora da vista)
    espera: u32,
}
static ZOOM: Global<Option<Zoom>> = Global::new(None);
/// abrir uma aba pela Visão de Abas: do cartão `de` até a página `para`
pub fn zoom_abrir(id: u32, de: RectF, para: RectF) {
    if !ligado() || de.right <= de.left {
        return;
    }
    *ZOOM.get() = Some(Zoom { id, forma: SpringRect::new(de), de, alvo: Some(para), rel: Relogio::default(), abrindo: true, espera: 0 });
    mais_um_quadro();
}
/// voltar para a Visão de Abas: da página `de` até o cartão da aba (que a grade informa ao se desenhar)
pub fn zoom_fechar(id: u32, de: RectF) {
    if !ligado() || de.right <= de.left {
        return;
    }
    *ZOOM.get() = Some(Zoom { id, forma: SpringRect::new(de), de, alvo: None, rel: Relogio::default(), abrindo: false, espera: 0 });
    mais_um_quadro();
}
/// a grade da Visão de Abas desenhou o cartão `id` em `r`: é para lá que a foto volta
pub fn zoom_alvo_cartao(id: u32, r: RectF) {
    if let Some(z) = ZOOM.get().as_mut() {
        if !z.abrindo && z.id == id && z.alvo.is_none() {
            z.alvo = Some(r);
        }
    }
}
/// o zoom está andando (a janela do motor fica escondida)
pub fn zoom_ativo() -> bool {
    ZOOM.get().is_some()
}
/// a aba voltando para o cartão (a grade não desenha esse cartão enquanto a foto chega nele)
pub fn zoom_voltando(id: u32) -> bool {
    ZOOM.get().as_ref().is_some_and(|z| !z.abrindo && z.id == id)
}
/// um quadro do zoom: (aba, onde a foto está, raio do canto). None = sem zoom (ao assentar, devolve a página)
pub fn zoom_quadro() -> Option<(u32, RectF, f32)> {
    let z = ZOOM.get().as_mut()?;
    let Some(alvo) = z.alvo else {
        // a grade ainda não disse onde fica o cartão: a foto parada onde está; se ele não aparecer (a busca o
        // esconde, a vista mudou), desiste sem prender a página escondida
        z.espera += 1;
        if z.espera > 20 || a().vista != crate::Vista::VisaoAbas {
            *ZOOM.get() = None;
            crate::posicionar();
            crate::invalidar();
            return None;
        }
        mais_um_quadro();
        return Some((z.id, z.forma.rect(), 0.0));
    };
    let dt = z.rel.dt();
    let mexe = z.forma.step_within(alvo, liquido::tuning(Tuning::new(0.42, 0.86)), liquido::tuning(Tuning::new(0.42, 0.86)), dt, liquido::POINTS);
    let r = z.forma.rect();
    // o canto: 12 no cartão, 0 na página, pela largura
    let (w0, w1, w) = (z.de.right - z.de.left, alvo.right - alvo.left, r.right - r.left);
    let prog = if (w1 - w0).abs() > 1.0 { ((w - w0) / (w1 - w0)).clamp(0.0, 1.0) } else { 1.0 };
    let raio = if z.abrindo { 12.0 * (1.0 - prog) } else { 12.0 * prog };
    if mexe {
        mais_um_quadro();
        Some((z.id, r, raio))
    } else {
        let id = z.id;
        *ZOOM.get() = None;
        crate::posicionar();
        crate::invalidar();
        Some((id, r, raio))
    }
}

// ------------------------------------------------------------------ o pedido de salvar senha
/// o painel de vidro do "Salvar senha?" fechando (a forma volta para o campo; a página volta quando acaba)
static SENHA_FECHANDO: Global<Option<RectF>> = Global::new(None);
pub fn senha_fechando() -> bool {
    SENHA_FECHANDO.get().is_some()
}
/// o painel fechou: anima a volta da forma `cheio` para o campo (com as animações ligadas)
pub fn senha_fechar(cheio: RectF) {
    if ligado() && cheio.right > cheio.left {
        *SENHA_FECHANDO.get() = Some(cheio);
        mais_um_quadro();
    }
}
/// um quadro da volta: a forma (sem conteúdo). None = acabou
pub fn senha_volta(campo: RectF, escuro: bool) {
    let Some(cheio) = *SENHA_FECHANDO.get() else { return };
    match surgir("senha", false, campo, cheio) {
        Some(q) if !q.acabou => {
            if !corpo_popup(&q, escuro) {
                fill(q.shape, if escuro { rgb(44, 44, 46, 0.98 * q.presence) } else { rgb(250, 250, 252, 0.98 * q.presence) }, q.raio);
            }
        }
        _ => {
            *SENHA_FECHANDO.get() = None;
            esquecer("senha");
            crate::posicionar();
            crate::invalidar();
        }
    }
}
/// abrir uma aba: a página só tem o tamanho certo depois de trocar de vista (quem chamou informa aqui)
pub fn zoom_alvo(r: RectF) {
    if let Some(z) = ZOOM.get().as_mut() {
        z.alvo = Some(r);
    }
}
