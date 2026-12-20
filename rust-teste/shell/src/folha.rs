//! A folha do Mac genérica do Shell: título, texto, ícone e uma pilha de controles (texto, caixa de marcar, menu
//! local, número com setas, campo, segmentos, lista com busca, "carregando") com os botões embaixo, no material dos
//! painéis (o mesmo vidro, sombra, cantos e botões do Executar e do painel de Cores, em cada tema). Usada pelas trocas
//! das janelas do Windows que não têm um painel próprio: o conflito de cópia com "Aplicar a Todos", o "Abrir com"
//! (Escolher Aplicativo), a impressão, o emparelhamento Bluetooth, o aviso do Wi-Fi sem localização...
//!
//! Uma folha por vez: `abrir` devolve false se já houver uma na tela (quem chamou deixa a do Windows). Tudo roda na
//! thread da interface do Shell; `semwin::na_ui` traz o trabalho das threads de fundo para cá.
#![allow(dead_code)]

use comum::campo::TextField;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{alertas, anim, apps, backdrop, liquid, log, shell, ui};

const WM_FO_FRAME: u32 = WM_APP + 120;
const T_CARET: usize = 1;
const T_GIRA: usize = 2;
const PAD: f32 = 20.0;
const ESPACO: f32 = 10.0;
const LINHA_CTL: f32 = 26.0;

pub enum Icone {
    Nenhum,
    Img(ui::Img),
    /// símbolo do SF Symbols (comum::simbolo), na cor de destaque
    Simbolo(String),
    /// o ícone de um arquivo ou programa (pelo Shell do Windows)
    Arquivo(String),
}
#[derive(Default)]
pub struct Linha {
    pub img: Option<ui::Img>,
    pub simbolo: String,
    pub texto: String,
    pub sub: String,
    /// livre para quem montou a folha (o caminho do app, o id do aparelho...)
    pub dado: String,
    /// cabeçalho de seção (não escolhe)
    pub secao: bool,
}
pub enum Ctl {
    Texto(String),
    Marca { rotulo: String, on: bool },
    Popup { rotulo: String, opcoes: Vec<String>, sel: usize },
    Numero { rotulo: String, campo: TextField, min: i32, max: i32 },
    Campo { rotulo: String, campo: TextField, dica: String },
    /// campo de senha (mostra bolinhas)
    Senha { rotulo: String, campo: TextField },
    Segmentos { rotulo: String, opcoes: Vec<String>, sel: usize },
    Lista { linhas: Vec<Linha>, sel: i32, vis: usize, alto: f32, busca: Option<TextField>, rol: usize, vazio: String },
    Carregando(String),
    /// pares rótulo: valor (o Obter Informações de vários itens)
    Pares(Vec<(String, String)>),
}
impl Ctl {
    pub fn campo(rotulo: &str, texto: &str, dica: &str) -> Ctl {
        let mut c = TextField::default();
        c.set_text(texto, false);
        Ctl::Campo { rotulo: rotulo.into(), campo: c, dica: dica.into() }
    }
    pub fn numero(rotulo: &str, v: i32, min: i32, max: i32) -> Ctl {
        let mut c = TextField::default();
        c.set_text(&v.to_string(), false);
        Ctl::Numero { rotulo: rotulo.into(), campo: c, min, max }
    }
    pub fn lista(linhas: Vec<Linha>, vis: usize, alto: f32, busca: bool) -> Ctl {
        let sel = linhas.iter().position(|l| !l.secao).map(|i| i as i32).unwrap_or(-1);
        Ctl::Lista { linhas, sel, vis, alto, busca: busca.then(TextField::default), rol: 0, vazio: String::new() }
    }
    pub fn marcado(&self) -> bool {
        matches!(self, Ctl::Marca { on: true, .. })
    }
    pub fn escolha(&self) -> usize {
        match self {
            Ctl::Popup { sel, .. } | Ctl::Segmentos { sel, .. } => *sel,
            _ => 0,
        }
    }
    pub fn valor(&self) -> i32 {
        match self {
            Ctl::Numero { campo, min, max, .. } => campo.string().trim().parse::<i32>().unwrap_or(*min).clamp(*min, *max),
            Ctl::Lista { sel, .. } => *sel,
            _ => 0,
        }
    }
    pub fn texto(&self) -> String {
        match self {
            Ctl::Campo { campo, .. } | Ctl::Numero { campo, .. } | Ctl::Senha { campo, .. } => campo.string(),
            _ => String::new(),
        }
    }
    pub fn linha(&self) -> Option<&Linha> {
        match self {
            Ctl::Lista { linhas, sel, .. } if *sel >= 0 => linhas.get(*sel as usize),
            _ => None,
        }
    }
    fn focavel(&self) -> bool {
        matches!(self, Ctl::Campo { .. } | Ctl::Numero { .. } | Ctl::Senha { .. } | Ctl::Lista { busca: Some(_), .. })
    }
    fn tf(&mut self) -> Option<&mut TextField> {
        match self {
            Ctl::Campo { campo, .. } | Ctl::Numero { campo, .. } | Ctl::Senha { campo, .. } => Some(campo),
            Ctl::Lista { busca: Some(b), .. } => Some(b),
            _ => None,
        }
    }
}
pub struct Folha {
    pub titulo: String,
    pub texto: String,
    pub icone: Icone,
    pub ctls: Vec<Ctl>,
    /// à direita, da esquerda para a direita; o último é o padrão (azul, Enter)
    pub botoes: Vec<String>,
    /// à esquerda (Outro…, Detalhes): chegam como 100 + i
    pub botoes_esq: Vec<String>,
    /// o que o Esc devolve (normalmente o índice do Cancelar)
    pub esc: i32,
    pub largura: f32,
    /// a coluna dos rótulos (0: os controles ocupam a largura toda)
    pub rotulos: f32,
    /// a janela em cima da qual a folha desce (0: o meio da tela do ponteiro)
    pub dono: HWND,
    pub padrao_desligado: bool,
}
impl Default for Folha {
    fn default() -> Self {
        Folha { titulo: String::new(), texto: String::new(), icone: Icone::Nenhum, ctls: Vec::new(), botoes: Vec::new(), botoes_esq: Vec::new(), esc: 0, largura: 440.0, rotulos: 0.0, dono: HWND::default(), padrao_desligado: false }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Evento {
    /// botão (0.. à direita, 100.. à esquerda; o Esc chega como `Folha::esc`)
    Botao(i32),
    /// o controle i mudou (menu, marca, segmento, linha da lista)
    Mudou(usize),
    /// duplo clique numa linha da lista i
    Duplo(usize),
}
/// devolve true para fechar a folha
pub type Resposta = Box<dyn FnMut(Evento, &mut Folha) -> bool>;

#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    shadow: HWND,
    glass: bool,
    s: ui::GpuSurface,
    f: Option<Folha>,
    cb: Option<Resposta>,
    visivel: bool,
    open_at: f64,
    fechando_em: f64,
    altura: f32,
    r_ctl: Vec<RectF>,
    r_btn: Vec<RectF>,
    r_esq: Vec<RectF>,
    hover: i32,
    press: i32,
    foco: i32,
    caret_on: bool,
    gira: f32,
    img_icone: Option<ui::Img>,
}
static SS: Global<Option<S>> = Global::new(None);
fn g() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { hover: -1, press: -1, foco: -1, ..Default::default() })
}
fn tahoe() -> bool {
    liquid::on() && !liquid::golden()
}
fn golden() -> bool {
    liquid::golden()
}
fn sc() -> f32 {
    ui::scale(g().wnd)
}
fn raio() -> f32 {
    if golden() {
        16.0
    } else if tahoe() {
        26.0
    } else {
        12.0
    }
}
fn alto_btn() -> f32 {
    if tahoe() || golden() {
        28.0
    } else {
        24.0
    }
}
pub fn aberta() -> bool {
    let st = g();
    st.f.is_some() && st.visivel
}
fn fmt(size: f32, wt: DWRITE_FONT_WEIGHT, a: DWRITE_TEXT_ALIGNMENT) -> IDWriteTextFormat {
    let tf = ui::format(size, wt, false, a);
    unsafe {
        let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        if let Ok(f) = ui::dw().CreateEllipsisTrimmingSign(&tf) {
            let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = tf.SetTrimming(&t, &f);
        }
    }
    tf
}
fn fmt_quebra(size: f32, wt: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    let tf = ui::format(size, wt, false, DWRITE_TEXT_ALIGNMENT_LEADING);
    unsafe {
        let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_WRAP);
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    }
    tf
}
fn alto_texto(t: &str, tf: &IDWriteTextFormat, larg: f32) -> f32 {
    if t.is_empty() {
        return 0.0;
    }
    unsafe {
        ui::dw()
            .CreateTextLayout(&w(t), tf, larg.max(10.0), 10000.0)
            .ok()
            .and_then(|l| {
                let mut m = DWRITE_TEXT_METRICS::default();
                l.GetMetrics(&mut m).ok().map(|_| m.height)
            })
            .unwrap_or(16.0)
    }
}
fn tinta() -> (Cor, f32) {
    let dark = ui::dark();
    if liquid::leopard() {
        (col(232.0 / 255.0, 232.0 / 255.0, 232.0 / 255.0, 1.0), 0.0)
    } else if golden() {
        (if dark { col(0.15, 0.15, 0.16, 0.88) } else { col(0.97, 0.96, 0.95, 0.86) }, 30.0)
    } else if tahoe() {
        (if dark { col(0.15, 0.15, 0.16, 0.88) } else { col(0.97, 0.97, 0.98, 0.86) }, 30.0)
    } else {
        (if dark { col(0.17, 0.17, 0.18, 0.88) } else { col(0.95, 0.95, 0.96, 0.85) }, 30.0)
    }
}
fn cor_texto() -> Cor {
    if ui::dark() && !liquid::leopard() {
        col(1.0, 1.0, 1.0, 0.92)
    } else {
        col(0.0, 0.0, 0.0, 0.86)
    }
}
fn cor_fraca() -> Cor {
    if ui::dark() && !liquid::leopard() {
        col(1.0, 1.0, 1.0, 0.50)
    } else {
        col(0.0, 0.0, 0.0, 0.45)
    }
}
fn escuro() -> bool {
    ui::dark() && !liquid::leopard()
}
/// as linhas da lista que aparecem com a busca de agora
fn filtradas(linhas: &[Linha], busca: &Option<TextField>) -> Vec<usize> {
    let q = busca.as_ref().map(|b| b.string().to_lowercase()).unwrap_or_default();
    let q = q.trim();
    linhas
        .iter()
        .enumerate()
        .filter(|(_, l)| q.is_empty() || (!l.secao && (l.texto.to_lowercase().contains(q) || l.sub.to_lowercase().contains(q))))
        .map(|(i, _)| i)
        .collect()
}

// ---------------------------------------------------------------- medidas

fn x_texto(f: &Folha) -> f32 {
    if matches!(f.icone, Icone::Nenhum) {
        PAD
    } else {
        PAD + 64.0 + 16.0
    }
}
fn x_ctl(f: &Folha) -> f32 {
    PAD + if f.rotulos > 0.0 { f.rotulos + 8.0 } else { 0.0 }
}
fn largura_btn(t: &str) -> f32 {
    (ui::text_width(&fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), t) + 32.0).max(84.0)
}
fn alto_ctl(c: &Ctl, larg: f32) -> f32 {
    match c {
        Ctl::Texto(t) => alto_texto(t, &fmt_quebra(12.0, DWRITE_FONT_WEIGHT_NORMAL), larg).max(16.0),
        Ctl::Marca { .. } | Ctl::Carregando(_) => 20.0,
        Ctl::Lista { vis, alto, busca, .. } => *vis as f32 * alto + 6.0 + if busca.is_some() { 34.0 } else { 0.0 },
        Ctl::Pares(v) => v.len() as f32 * 19.0,
        _ => LINHA_CTL,
    }
}
/// refaz os retângulos e devolve a altura da folha
fn medir() -> f32 {
    let st = g();
    let Some(f) = &st.f else { return 100.0 };
    let wd = f.largura;
    let xt = x_texto(f);
    let mut y = PAD;
    let mut topo_txt = y;
    if !f.titulo.is_empty() {
        topo_txt += alto_texto(&f.titulo, &fmt_quebra(13.0, DWRITE_FONT_WEIGHT_BOLD), wd - xt - PAD) + 6.0;
    }
    if !f.texto.is_empty() {
        topo_txt += alto_texto(&f.texto, &fmt_quebra(12.0, DWRITE_FONT_WEIGHT_NORMAL), wd - xt - PAD);
    }
    let base_icone = if matches!(f.icone, Icone::Nenhum) { y } else { y + 64.0 };
    y = topo_txt.max(base_icone);
    if !f.titulo.is_empty() || !f.texto.is_empty() || !matches!(f.icone, Icone::Nenhum) {
        y += 14.0;
    }
    st.r_ctl.clear();
    for c in &f.ctls {
        let x0 = match c {
            Ctl::Texto(_) | Ctl::Lista { .. } | Ctl::Carregando(_) | Ctl::Pares(_) => PAD,
            _ => x_ctl(f),
        };
        let h = alto_ctl(c, wd - x0 - PAD);
        st.r_ctl.push(rf(x0, y, wd - PAD, y + h));
        y += h + ESPACO;
    }
    y += 6.0;
    let hb = alto_btn();
    st.r_btn.clear();
    let mut x = wd - PAD;
    let mut v = Vec::new();
    for t in f.botoes.iter().rev() {
        let bw = largura_btn(t);
        v.push(rf(x - bw, y, x, y + hb));
        x -= bw + 8.0;
    }
    v.reverse();
    st.r_btn = v;
    st.r_esq.clear();
    let mut x = PAD;
    for t in &f.botoes_esq {
        let bw = largura_btn(t);
        st.r_esq.push(rf(x, y, x + bw, y + hb));
        x += bw + 8.0;
    }
    if f.botoes.is_empty() && f.botoes_esq.is_empty() {
        y - 6.0 + PAD - ESPACO
    } else {
        y + hb + 16.0
    }
}

// ---------------------------------------------------------------- desenho

unsafe fn txt(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, tf: &IDWriteTextFormat, r: RectF, c: Cor) {
    br.SetColor(&c);
    dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
    dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    dc.PopAxisAlignedClip();
}
unsafe fn simbolo(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, nome: &str, r: RectF, c: Cor) {
    br.SetColor(&c);
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    if !comum::simbolo::draw(&rt, nome, r, &br.cast().unwrap()) {
        dc.FillEllipse(&ell(pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), 3.0, 3.0), br);
    }
}
unsafe fn imagem(dc: &ID2D1DeviceContext, img: &ui::Img, r: RectF) {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    if let Some(b) = ui::bitmap(&rt, img.w, img.h, &img.px) {
        dc.DrawBitmap(&b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
    }
}
/// a caixa clara de campos e listas (a mesma do painel de Fontes)
unsafe fn caixa(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF, rad: f32) {
    let dark = escuro();
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.07) } else { col(1.0, 1.0, 1.0, 0.85) });
    dc.FillRoundedRectangle(&rr(r, rad, rad), br);
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.10) });
    dc.DrawRoundedRectangle(&rr(inflate(r, -0.5), rad - 0.5, rad - 0.5), br, 1.0, None);
}
/// botão do Mac: o padrão em azul, os outros cinza (o mesmo de paineis::botao)
unsafe fn botao(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF, rotulo: &str, padrao: bool, hv: bool, down: bool) {
    let dark = escuro();
    let rad = if tahoe() || golden() { r.bottom - r.top } else { 12.0 } / 2.0;
    if padrao {
        let a = if tahoe() { crate::ui::destaque_ou(col(0.0, 0.525, 1.0, 1.0)) } else { ui::accent() };
        br.SetColor(&if down { col(a.r * 0.85, a.g * 0.85, a.b * 0.85, 1.0) } else { a });
    } else if tahoe() || golden() {
        let a = if dark { 0.13 + if down { 0.09 } else if hv { 0.04 } else { 0.0 } } else { 0.08 + if down { 0.08 } else if hv { 0.03 } else { 0.0 } };
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, a) } else { col(0.0, 0.0, 0.0, a) });
    } else {
        if !dark {
            br.SetColor(&col(0.0, 0.0, 0.0, 0.12));
            dc.FillRoundedRectangle(&rr(rf(r.left, r.top + 0.5, r.right, r.bottom + 0.8), rad, rad), br);
        }
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, if down { 0.30 } else { 0.20 }) } else if down { col(0.90, 0.90, 0.92, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
    }
    let rt_: ID2D1RenderTarget = dc.cast().unwrap();
    if let Some((rg, luz)) = comum::kit::aperto_em_vidro(&rt_, r) {
        let rad = (rg.bottom - rg.top).min(rad * 2.0) / 2.0;
        dc.FillRoundedRectangle(&rr(rg, rad, rad), br);
        br.SetColor(&col(1.0, 1.0, 1.0, luz));
        dc.FillRoundedRectangle(&rr(rg, rad, rad), br);
    } else {
        dc.FillRoundedRectangle(&rr(r, rad, rad), br);
    }
    txt(dc, br, rotulo, &fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), r, if padrao { col(1.0, 1.0, 1.0, 1.0) } else { cor_texto() });
}
unsafe fn rotulo(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, f: &Folha, r: RectF, t: &str) {
    if t.is_empty() || f.rotulos <= 0.0 {
        return;
    }
    txt(dc, br, t, &fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING), rf(PAD, r.top, PAD + f.rotulos, r.bottom), cor_texto());
}
unsafe fn campo(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, c: &mut TextField, r: RectF, focado: bool, caret: bool, dica: &str) {
    let rad = if tahoe() { (r.bottom - r.top) / 2.0 } else if golden() { 8.0 } else { 5.0 };
    caixa(dc, br, r, rad);
    let acc = ui::accent();
    if focado {
        br.SetColor(&col(acc.r, acc.g, acc.b, 0.55));
        dc.DrawRoundedRectangle(&rr(inflate(r, 1.5), rad + 1.5, rad + 1.5), br, 3.0, None);
    }
    let dentro = rf(r.left + 8.0, r.top, r.right - 8.0, r.bottom);
    let tf = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    if c.is_empty() && !dica.is_empty() {
        txt(dc, br, dica, &tf, dentro, cor_fraca());
    }
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    if let (Ok(sel), Ok(tb), Ok(cb)) = (dc.CreateSolidColorBrush(&col(acc.r, acc.g, acc.b, 0.30), None), dc.CreateSolidColorBrush(&cor_texto(), None), dc.CreateSolidColorBrush(&acc, None)) {
        let (sel, tb, cb): (ID2D1Brush, ID2D1Brush, ID2D1Brush) = (sel.cast().unwrap(), tb.cast().unwrap(), cb.cast().unwrap());
        c.draw(&rt, ui::dw(), &tf, dentro, &tb, &sel, &cb, focado && caret, false);
    }
}
unsafe fn desenha(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush) {
    let st = g();
    let (foco, caret, gira, hover, press) = (st.foco, st.caret_on, st.gira, st.hover, st.press);
    let r_ctl = st.r_ctl.clone();
    let (r_btn, r_esq) = (st.r_btn.clone(), st.r_esq.clone());
    let img_icone = st.img_icone.as_ref().map(|i| ui::Img { w: i.w, h: i.h, px: i.px.clone() });
    let Some(f) = st.f.as_mut() else { return };
    let dark = escuro();
    let texto = cor_texto();
    let fraco = cor_fraca();
    let acc = ui::accent();
    let wd = f.largura;
    // ícone, título e texto
    let ir = rf(PAD, PAD, PAD + 64.0, PAD + 64.0);
    match &f.icone {
        Icone::Nenhum => {}
        Icone::Simbolo(n) => simbolo(dc, br, n, inflate(ir, -6.0), acc),
        _ => {
            if let Some(i) = &img_icone {
                imagem(dc, i, ir);
            }
        }
    }
    let xt = x_texto(f);
    let mut y = PAD;
    if !f.titulo.is_empty() {
        let tf = fmt_quebra(13.0, DWRITE_FONT_WEIGHT_BOLD);
        let h = alto_texto(&f.titulo, &tf, wd - xt - PAD);
        br.SetColor(&texto);
        dc.DrawText(&w(&f.titulo), &tf, &rf(xt, y, wd - PAD, y + h + 2.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        y += h + 6.0;
    }
    if !f.texto.is_empty() {
        let tf = fmt_quebra(12.0, DWRITE_FONT_WEIGHT_NORMAL);
        let h = alto_texto(&f.texto, &tf, wd - xt - PAD);
        br.SetColor(&texto);
        dc.DrawText(&w(&f.texto), &tf, &rf(xt, y, wd - PAD, y + h + 2.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
    let rot = f.rotulos;
    let f_rotulos = Folha { rotulos: rot, ..Default::default() };
    for (i, c) in f.ctls.iter_mut().enumerate() {
        let Some(&r) = r_ctl.get(i) else { break };
        let focado = foco == i as i32;
        match c {
            Ctl::Texto(t) => {
                let tf = fmt_quebra(12.0, DWRITE_FONT_WEIGHT_NORMAL);
                br.SetColor(&fraco);
                dc.DrawText(&w(t), &tf, &rf(r.left, r.top, r.right, r.bottom + 2.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
            Ctl::Marca { rotulo: t, on } => {
                let b = rf(r.left, r.top + 3.0, r.left + 14.0, r.top + 17.0);
                if *on {
                    br.SetColor(&acc);
                    dc.FillRoundedRectangle(&rr(b, 3.5, 3.5), br);
                    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                    let rt: ID2D1RenderTarget = dc.cast().unwrap();
                    draw_strokes(&rt, &br.cast().unwrap(), &[(pt(b.left + 3.5, b.top + 7.5), pt(b.left + 6.0, b.top + 10.0)), (pt(b.left + 6.0, b.top + 10.0), pt(b.left + 10.5, b.top + 4.0))], 1.6, None);
                } else {
                    caixa(dc, br, b, 3.5);
                }
                txt(dc, br, t, &fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(b.right + 7.0, r.top, r.right, r.bottom), texto);
            }
            Ctl::Popup { rotulo: t, opcoes, sel } => {
                rotulo(dc, br, &f_rotulos, r, t);
                let rad = if tahoe() { (r.bottom - r.top) / 2.0 } else { 6.0 };
                let b = rf(r.left, r.top + 1.0, r.right, r.bottom - 1.0);
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.13) } else { col(0.0, 0.0, 0.0, 0.07) });
                dc.FillRoundedRectangle(&rr(b, rad, rad), br);
                let v = opcoes.get(*sel).cloned().unwrap_or_default();
                txt(dc, br, &v, &fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(b.left + 10.0, b.top, b.right - 24.0, b.bottom), texto);
                simbolo(dc, br, "chevron.down", rf(b.right - 20.0, b.top + 8.0, b.right - 9.0, b.bottom - 8.0), fraco);
            }
            Ctl::Numero { rotulo: t, campo: cp, .. } => {
                rotulo(dc, br, &f_rotulos, r, t);
                campo(dc, br, cp, rf(r.left, r.top + 1.0, r.left + 64.0, r.bottom - 1.0), focado, caret, "");
                // as setinhas do Mac (NSStepper)
                let s_ = rf(r.left + 70.0, r.top + 1.0, r.left + 86.0, r.bottom - 1.0);
                caixa(dc, br, s_, 5.0);
                let m = (s_.top + s_.bottom) / 2.0;
                simbolo(dc, br, "chevron.compact.up", rf(s_.left + 4.0, s_.top + 3.0, s_.right - 4.0, m - 1.0), texto);
                simbolo(dc, br, "chevron.down", rf(s_.left + 4.0, m + 1.0, s_.right - 4.0, s_.bottom - 3.0), texto);
            }
            Ctl::Campo { rotulo: t, campo: cp, dica } => {
                rotulo(dc, br, &f_rotulos, r, t);
                campo(dc, br, cp, rf(r.left, r.top + 1.0, r.right, r.bottom - 1.0), focado, caret, dica);
            }
            Ctl::Senha { rotulo: t, campo: cp } => {
                rotulo(dc, br, &f_rotulos, r, t);
                let mut bolinhas = cp.clone();
                bolinhas.text = vec!['•' as u16; cp.text.len()];
                campo(dc, br, &mut bolinhas, rf(r.left, r.top + 1.0, r.right, r.bottom - 1.0), focado, caret, "");
            }
            Ctl::Segmentos { rotulo: t, opcoes, sel } => {
                rotulo(dc, br, &f_rotulos, r, t);
                let n = opcoes.len().max(1) as f32;
                let tw = opcoes.iter().map(|o| largura_btn(o) - 20.0).fold(0.0f32, f32::max);
                let total = (tw * n).min(r.right - r.left);
                let b = rf(r.left, r.top + 1.0, r.left + total, r.bottom - 1.0);
                let rad = if tahoe() { (b.bottom - b.top) / 2.0 } else { 6.0 };
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) });
                dc.FillRoundedRectangle(&rr(b, rad, rad), br);
                let sw = total / n;
                for (k, o) in opcoes.iter().enumerate() {
                    let sr = rf(b.left + sw * k as f32, b.top, b.left + sw * (k + 1) as f32, b.bottom);
                    if k == *sel {
                        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.28) } else { col(1.0, 1.0, 1.0, 1.0) });
                        dc.FillRoundedRectangle(&rr(inflate(sr, -2.0), rad - 2.0, rad - 2.0), br);
                    }
                    txt(dc, br, o, &fmt(12.0, if k == *sel { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL }, DWRITE_TEXT_ALIGNMENT_CENTER), sr, texto);
                }
            }
            Ctl::Carregando(t) => {
                let c0 = pt(r.left + 8.0, r.top + 10.0);
                for k in 0..8 {
                    let a = (k as f32 / 8.0) * std::f32::consts::TAU;
                    let fase = ((gira - k as f32 / 8.0).rem_euclid(1.0)) * 0.8 + 0.15;
                    br.SetColor(&col(texto.r, texto.g, texto.b, fase));
                    let rt: ID2D1RenderTarget = dc.cast().unwrap();
                    draw_strokes(&rt, &br.cast().unwrap(), &[(pt(c0.x + a.cos() * 3.5, c0.y + a.sin() * 3.5), pt(c0.x + a.cos() * 7.0, c0.y + a.sin() * 7.0))], 1.6, None);
                }
                txt(dc, br, t, &fmt(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(r.left + 24.0, r.top, r.right, r.bottom), fraco);
            }
            Ctl::Pares(v) => {
                for (k, (a, b)) in v.iter().enumerate() {
                    let y = r.top + k as f32 * 19.0;
                    txt(dc, br, a, &fmt(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_TRAILING), rf(r.left, y, r.left + 110.0, y + 19.0), texto);
                    txt(dc, br, b, &fmt(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(r.left + 118.0, y, r.right, y + 19.0), texto);
                }
            }
            Ctl::Lista { linhas, sel, vis, alto, busca, rol, vazio } => {
                let mut top = r.top;
                if let Some(b) = busca.as_mut() {
                    let br_ = rf(r.left, r.top, r.right, r.top + 26.0);
                    campo(dc, br, b, br_, focado, caret, "");
                    if b.is_empty() {
                        simbolo(dc, br, "magnifyingglass", rf(br_.left + 8.0, br_.top + 7.0, br_.left + 20.0, br_.bottom - 7.0), fraco);
                        txt(dc, br, &tr("Buscar"), &fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(br_.left + 26.0, br_.top, br_.right, br_.bottom), fraco);
                    }
                    top += 34.0;
                }
                let caixa_r = rf(r.left, top, r.right, r.bottom);
                caixa(dc, br, caixa_r, if tahoe() || golden() { 10.0 } else { 6.0 });
                let idx = filtradas(linhas, busca);
                if idx.is_empty() {
                    let t = if vazio.is_empty() { tr("Nenhum item") } else { vazio.clone() };
                    txt(dc, br, &t, &fmt(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER), caixa_r, fraco);
                }
                let rol_ = (*rol).min(idx.len().saturating_sub(*vis));
                *rol = rol_;
                dc.PushAxisAlignedClip(&caixa_r, D2D1_ANTIALIAS_MODE_ALIASED);
                for (k, &li) in idx.iter().skip(rol_).take(*vis).enumerate() {
                    let l = &linhas[li];
                    let y = top + 3.0 + k as f32 * *alto;
                    let lr = rf(caixa_r.left + 4.0, y, caixa_r.right - 4.0, y + *alto);
                    let on = li as i32 == *sel && !l.secao;
                    if on {
                        br.SetColor(&acc);
                        dc.FillRoundedRectangle(&rr(lr, 5.0, 5.0), br);
                    }
                    let cor = if on { col(1.0, 1.0, 1.0, 1.0) } else { texto };
                    if l.secao {
                        txt(dc, br, &l.texto, &fmt(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING), rf(lr.left + 6.0, lr.top, lr.right, lr.bottom), fraco);
                        continue;
                    }
                    let lado = (*alto - 6.0).min(32.0);
                    let icr = rf(lr.left + 6.0, lr.top + (*alto - lado) / 2.0, lr.left + 6.0 + lado, lr.top + (*alto + lado) / 2.0);
                    let mut x = lr.left + 8.0;
                    if let Some(img) = &l.img {
                        imagem(dc, img, icr);
                        x = icr.right + 8.0;
                    } else if !l.simbolo.is_empty() {
                        simbolo(dc, br, &l.simbolo, inflate(icr, -2.0), if on { cor } else { acc });
                        x = icr.right + 8.0;
                    }
                    if l.sub.is_empty() {
                        txt(dc, br, &l.texto, &fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(x, lr.top, lr.right - 6.0, lr.bottom), cor);
                    } else {
                        let m = (lr.top + lr.bottom) / 2.0;
                        txt(dc, br, &l.texto, &fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(x, lr.top + 1.0, lr.right - 6.0, m + 1.0), cor);
                        txt(dc, br, &l.sub, &fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING), rf(x, m, lr.right - 6.0, lr.bottom - 1.0), if on { col(1.0, 1.0, 1.0, 0.8) } else { fraco });
                    }
                }
                dc.PopAxisAlignedClip();
            }
        }
    }
    let n = f.botoes.len();
    for (i, t) in f.botoes.iter().enumerate() {
        if let Some(&r) = r_btn.get(i) {
            let padrao = i + 1 == n && !f.padrao_desligado;
            botao(dc, br, r, t, padrao, hover == i as i32, press == i as i32 && hover == i as i32);
        }
    }
    for (i, t) in f.botoes_esq.iter().enumerate() {
        if let Some(&r) = r_esq.get(i) {
            let k = 100 + i as i32;
            botao(dc, br, r, t, false, hover == k, press == k && hover == k);
        }
    }
}
fn paint() {
    let st = g();
    if st.f.is_none() {
        return;
    }
    let k = sc();
    let wd = st.f.as_ref().map(|f| f.largura).unwrap_or(400.0);
    let ht = st.altura;
    let (wpx, hpx) = ((wd * k).round() as i32, (ht * k).round() as i32);
    let r_ = raio();
    let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
    unsafe {
        if let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) {
            let rt: ID2D1RenderTarget = dc.cast().unwrap();
            if !st.glass || liquid::leopard() {
                br.SetColor(&tinta().0);
                dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, wd, ht), r_, r_), &br);
            }
            if !backdrop::liquid() || !backdrop::real() {
                if liquid::on() {
                    liquid::rim0(&rt, rf(0.0, 0.0, wd, ht), r_, ui::dark());
                } else {
                    br.SetColor(&if ui::dark() { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.12) });
                    dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, wd - 0.5, ht - 0.5), r_ - 0.5, r_ - 0.5), &br, 1.0, None);
                }
            }
            desenha(&dc, &br);
        }
    }
    ui::gpu_end(&mut st.s);
    let (tn, frost) = tinta();
    if st.glass {
        backdrop::set_pieces(st.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: r_ * k, piso: tn.a, ..Default::default() }], tn, frost);
    }
    let mo = anim::panel_in(anim::now() - st.open_at);
    ui::gpu_motion(&st.s, mo.scale, wpx as f32 / 2.0, hpx as f32 / 2.0, mo.fade);
    if st.glass {
        backdrop::fade(st.back, mo.fade, mo.scale, wpx as f32 / 2.0, hpx as f32 / 2.0);
    }
}

// ---------------------------------------------------------------- abrir, mudar, fechar

fn cria() -> bool {
    let st = g();
    if !st.wnd.0.is_null() {
        return true;
    }
    let hi = shell::inst();
    unsafe {
        RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellFolhaMac"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellFolhaMacFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellFolhaMac"), w!("Folha"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellFolhaMacFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let corner: u32 = if st.glass { 1 } else { 2 };
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellFolhaMacFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            ui::acrylic(st.back, if ui::dark() { 0xE020_1E1E } else { 0xE0F6_F6F6 });
        }
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        apps::ours().push(st.wnd);
        apps::ours().push(st.back);
        st.s.hwnd = st.wnd;
    }
    true
}
fn carrega_icone() {
    let st = g();
    st.img_icone = match st.f.as_ref().map(|f| &f.icone) {
        Some(Icone::Img(i)) => Some(ui::Img { w: i.w, h: i.h, px: i.px.clone() }),
        Some(Icone::Arquivo(p)) => ui::file_image(p, 128).or_else(|| ui::shell_image(p, 128, true)),
        _ => None,
    };
}
/// abre a folha (na thread da interface). false: já há uma na tela, ou a janela não nasceu
pub fn abrir(f: Folha, cb: Resposta) -> bool {
    if aberta() || !cria() {
        return false;
    }
    let st = g();
    st.foco = f.ctls.iter().position(|c| c.focavel()).map(|i| i as i32).unwrap_or(-1);
    let dono = f.dono;
    st.f = Some(f);
    st.cb = Some(cb);
    st.hover = -1;
    st.press = -1;
    carrega_icone();
    st.altura = medir();
    unsafe {
        let mut base = RECT::default();
        let dono_ok = !dono.0.is_null() && IsWindowVisible(dono).as_bool() && GetWindowRect(dono, &mut base).is_ok() && base.left > -30000 && base.right - base.left > 300;
        let mon = if dono_ok {
            MonitorFromRect(&base, MONITOR_DEFAULTTONEAREST)
        } else {
            let mut c = POINT::default();
            let _ = GetCursorPos(&mut c);
            MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY)
        };
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let k = ui::scale_mon(mon);
        let wd = st.f.as_ref().map(|f| f.largura).unwrap_or(400.0);
        let (wpx, hpx) = ((wd * k).round() as i32, (st.altura * k).round() as i32);
        let (x, y) = if dono_ok {
            ((base.left + base.right - wpx) / 2, base.top + (52.0 * k) as i32)
        } else {
            ((mi.rcWork.left + mi.rcWork.right - wpx) / 2, mi.rcWork.top + ((mi.rcWork.bottom - mi.rcWork.top - hpx) as f32 * 0.3) as i32)
        };
        let y = y.min(mi.rcWork.bottom - hpx).max(mi.rcWork.top);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.back, st.wnd, x, y, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        alertas::sombra(&mut st.shadow, st.back, x, y, wpx, hpx, k, raio());
        st.visivel = true;
        st.fechando_em = 0.0;
        st.open_at = anim::now();
        st.caret_on = true;
        paint();
        let _ = ShowWindow(st.wnd, SW_SHOW);
        ui::frame_clock(st.wnd, WM_FO_FRAME, true);
        shell::traz_pra_frente(st.wnd);
        let _ = SetFocus(st.wnd);
        SetTimer(st.wnd, T_CARET, 530, None);
        SetTimer(st.wnd, T_GIRA, 80, None);
    }
    true
}
/// muda a folha aberta (lista que chegou de uma thread, texto novo...) e refaz o tamanho, com o topo no lugar
pub fn mudar(f: impl FnOnce(&mut Folha)) {
    let st = g();
    let Some(fo) = st.f.as_mut() else { return };
    f(fo);
    let n = fo.ctls.len() as i32;
    if st.foco >= n {
        st.foco = -1;
    }
    carrega_icone();
    redimensiona();
}
fn redimensiona() {
    let st = g();
    st.altura = medir();
    unsafe {
        let k = sc();
        let mut r = RECT::default();
        let _ = GetWindowRect(st.wnd, &mut r);
        let wd = st.f.as_ref().map(|f| f.largura).unwrap_or(400.0);
        let (wpx, hpx) = ((wd * k).round() as i32, (st.altura * k).round() as i32);
        if r.bottom - r.top != hpx || r.right - r.left != wpx {
            let _ = SetWindowPos(st.wnd, None, r.left, r.top, wpx, hpx, SWP_NOACTIVATE | SWP_NOZORDER);
            let _ = SetWindowPos(st.back, st.wnd, r.left, r.top, wpx, hpx, SWP_NOACTIVATE);
            alertas::sombra(&mut st.shadow, st.back, r.left, r.top, wpx, hpx, k, raio());
        }
    }
    paint();
}
pub fn fechar() {
    let st = g();
    st.f = None;
    st.cb = None;
    st.visivel = false;
    unsafe {
        let _ = KillTimer(st.wnd, T_CARET);
        let _ = KillTimer(st.wnd, T_GIRA);
        if !st.shadow.0.is_null() {
            let _ = ShowWindow(st.shadow, SW_HIDE);
        }
    }
    if !unsafe { IsWindowVisible(st.wnd).as_bool() } {
        some_ja();
        return;
    }
    st.fechando_em = anim::now();
    ui::frame_clock(st.wnd, WM_FO_FRAME, true);
}
fn some_ja() {
    let st = g();
    st.fechando_em = 0.0;
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    ui::frame_clock(st.wnd, WM_FO_FRAME, false);
}
/// manda o evento para quem abriu; fecha se ele pedir
fn evento(e: Evento) {
    let st = g();
    let (Some(mut cb), Some(mut f)) = (st.cb.take(), st.f.take()) else { return };
    let fecha = cb(e, &mut f);
    let st = g();
    if st.f.is_none() && st.cb.is_none() && st.visivel {
        st.f = Some(f);
        st.cb = Some(cb);
        if fecha {
            log!("folha: fechada ({e:?})");
            fechar();
        } else {
            redimensiona();
        }
    }
}

// ---------------------------------------------------------------- entrada

fn hit_btn(x: f32, y: f32) -> i32 {
    let st = g();
    for (i, r) in st.r_btn.iter().enumerate() {
        if in_rect(r, x, y) {
            return i as i32;
        }
    }
    for (i, r) in st.r_esq.iter().enumerate() {
        if in_rect(r, x, y) {
            return 100 + i as i32;
        }
    }
    -1
}
fn hit_ctl(x: f32, y: f32) -> i32 {
    let st = g();
    st.r_ctl.iter().position(|r| in_rect(&inflate(*r, 2.0), x, y)).map(|i| i as i32).unwrap_or(-1)
}
fn padrao() {
    let st = g();
    let Some(f) = &st.f else { return };
    if f.padrao_desligado || f.botoes.is_empty() {
        return;
    }
    evento(Evento::Botao(f.botoes.len() as i32 - 1));
}
fn passo(i: usize, d: i32) {
    let st = g();
    let Some(f) = st.f.as_mut() else { return };
    if let Some(Ctl::Numero { campo, min, max, .. }) = f.ctls.get_mut(i) {
        let v = (campo.string().trim().parse::<i32>().unwrap_or(*min) + d).clamp(*min, *max);
        campo.set_text(&v.to_string(), false);
    }
    evento(Evento::Mudou(i));
}
/// move a seleção da lista (setas), pulando seções e respeitando a busca
fn anda_lista(d: i32) {
    let st = g();
    let Some(f) = st.f.as_mut() else { return };
    let Some(i) = f.ctls.iter().position(|c| matches!(c, Ctl::Lista { .. })) else { return };
    if let Ctl::Lista { linhas, sel, vis, busca, rol, .. } = &mut f.ctls[i] {
        let idx: Vec<usize> = filtradas(linhas, busca).into_iter().filter(|&k| !linhas[k].secao).collect();
        if idx.is_empty() {
            return;
        }
        let pos = idx.iter().position(|&k| k as i32 == *sel);
        let novo = match pos {
            None => 0,
            Some(p) => (p as i32 + d).clamp(0, idx.len() as i32 - 1) as usize,
        };
        *sel = idx[novo] as i32;
        let todas = filtradas(linhas, busca);
        if let Some(p) = todas.iter().position(|&k| k as i32 == *sel) {
            if p < *rol {
                *rol = p;
            } else if p >= *rol + *vis {
                *rol = p + 1 - *vis;
            }
        }
    }
    evento(Evento::Mudou(i));
}
/// a busca mudou: a seleção vai para a primeira linha que aparece
fn busca_mudou(i: usize) {
    let st = g();
    let Some(f) = st.f.as_mut() else { return };
    if let Some(Ctl::Lista { linhas, sel, busca, rol, .. }) = f.ctls.get_mut(i) {
        let idx = filtradas(linhas, busca);
        *rol = 0;
        if !idx.iter().any(|&k| k as i32 == *sel) {
            *sel = idx.iter().copied().find(|&k| !linhas[k].secao).map(|k| k as i32).unwrap_or(-1);
        }
    }
    evento(Evento::Mudou(i));
}
unsafe fn clique(x: f32, y: f32, duplo: bool) {
    let st = g();
    let i = hit_ctl(x, y);
    if i < 0 {
        // o resto da folha arrasta (como a barra de uma janela do Mac)
        let _ = ReleaseCapture();
        let _ = SendMessageW(st.wnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
        return;
    }
    let iu = i as usize;
    let r = st.r_ctl[iu];
    let Some(f) = st.f.as_mut() else { return };
    let tfc = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    match &mut f.ctls[iu] {
        Ctl::Marca { on, .. } => {
            *on = !*on;
            evento(Evento::Mudou(iu));
        }
        Ctl::Segmentos { opcoes, sel, .. } => {
            let n = opcoes.len().max(1) as f32;
            let tw = opcoes.iter().map(|o| largura_btn(o) - 20.0).fold(0.0f32, f32::max);
            let total = (tw * n).min(r.right - r.left);
            if x < r.left + total {
                *sel = (((x - r.left) / (total / n)) as usize).min(opcoes.len() - 1);
                evento(Evento::Mudou(iu));
            }
        }
        Ctl::Popup { opcoes, sel, .. } => {
            let items: Vec<ctxmenu::Item> = opcoes.iter().enumerate().map(|(k, o)| ctxmenu::Item::new(o, k as i32 + 1).checked(k == *sel)).collect();
            let k = sc();
            let mut tl = POINT { x: (r.left * k) as i32, y: (r.top * k) as i32 };
            let mut brp = POINT { x: (r.right * k) as i32, y: (r.bottom * k) as i32 };
            let _ = ClientToScreen(st.wnd, &mut tl);
            let _ = ClientToScreen(st.wnd, &mut brp);
            let campo_r = RECT { left: tl.x, top: tl.y, right: brp.x, bottom: brp.y };
            let wnd = st.wnd;
            let escolhido = ctxmenu::show_dropdown(wnd, campo_r, &items, ui::dark());
            if escolhido > 0 {
                if let Some(Ctl::Popup { sel, .. }) = g().f.as_mut().and_then(|f| f.ctls.get_mut(iu)) {
                    *sel = (escolhido - 1) as usize;
                }
                evento(Evento::Mudou(iu));
            }
            shell::traz_pra_frente(wnd);
        }
        Ctl::Numero { campo, .. } => {
            if x >= r.left + 70.0 && x <= r.left + 86.0 {
                passo(iu, if y < (r.top + r.bottom) / 2.0 { 1 } else { -1 });
            } else {
                st.foco = i;
                campo.click(ui::dw(), &tfc, pt(x, y), false);
            }
        }
        Ctl::Senha { campo, .. } => {
            st.foco = i;
            let n = campo.text.len() as i32;
            campo.select(n, n);
        }
        Ctl::Campo { campo, .. } => {
            st.foco = i;
            if duplo {
                let n = campo.text.len() as i32;
                campo.select(0, n);
            } else {
                campo.click(ui::dw(), &tfc, pt(x, y), GetKeyState(VK_SHIFT.0 as i32) < 0);
            }
        }
        Ctl::Lista { linhas, sel, alto, busca, rol, .. } => {
            let mut top = r.top;
            if let Some(b) = busca.as_mut() {
                if y < r.top + 30.0 {
                    st.foco = i;
                    b.click(ui::dw(), &tfc, pt(x, y), false);
                    paint();
                    return;
                }
                top += 34.0;
            }
            let k = ((y - top - 3.0) / *alto).floor();
            if k < 0.0 {
                return;
            }
            let idx = filtradas(linhas, busca);
            if let Some(&li) = idx.get(*rol + k as usize) {
                if !linhas[li].secao {
                    *sel = li as i32;
                    if duplo {
                        evento(Evento::Duplo(iu));
                    } else {
                        evento(Evento::Mudou(iu));
                    }
                    return;
                }
            }
        }
        _ => {}
    }
    paint();
}
unsafe fn tecla(vk: VIRTUAL_KEY) {
    let st = g();
    let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
    let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
    match vk {
        VK_ESCAPE => {
            let e = st.f.as_ref().map(|f| f.esc).unwrap_or(0);
            evento(Evento::Botao(e));
            return;
        }
        VK_RETURN => {
            padrao();
            return;
        }
        VK_TAB => {
            let Some(f) = &st.f else { return };
            let foc: Vec<i32> = f.ctls.iter().enumerate().filter(|(_, c)| c.focavel()).map(|(i, _)| i as i32).collect();
            if !foc.is_empty() {
                let p = foc.iter().position(|&i| i == st.foco).map(|p| p as i32).unwrap_or(-1);
                let n = foc.len() as i32;
                st.foco = foc[((p + if shift { -1 } else { 1 }).rem_euclid(n)) as usize];
                if let Some(c) = st.f.as_mut().and_then(|f| f.ctls.get_mut(st.foco as usize)).and_then(|c| c.tf()) {
                    let n = c.text.len() as i32;
                    c.select(0, n);
                }
            }
        }
        VK_UP | VK_DOWN => {
            let foco = st.foco;
            if let Some(Ctl::Numero { .. }) = st.f.as_ref().and_then(|f| f.ctls.get(foco.max(0) as usize)) {
                if foco >= 0 {
                    passo(foco as usize, if vk == VK_UP { 1 } else { -1 });
                    return;
                }
            }
            anda_lista(if vk == VK_UP { -1 } else { 1 });
            return;
        }
        _ => {
            let foco = st.foco;
            if foco >= 0 {
                let lista = matches!(st.f.as_ref().and_then(|f| f.ctls.get(foco as usize)), Some(Ctl::Lista { .. }));
                if let Some(c) = st.f.as_mut().and_then(|f| f.ctls.get_mut(foco as usize)).and_then(|c| c.tf()) {
                    let antes = c.text.clone();
                    c.on_key(vk.0, shift, ctrl);
                    let mudou = c.text != antes;
                    st.caret_on = true;
                    if mudou {
                        if lista {
                            busca_mudou(foco as usize);
                        } else {
                            evento(Evento::Mudou(foco as usize));
                        }
                        return;
                    }
                }
            }
        }
    }
    paint();
}
unsafe fn caractere(c: u16) {
    let st = g();
    if c < 32 || c == 127 || st.foco < 0 {
        return;
    }
    let foco = st.foco as usize;
    let Some(f) = st.f.as_mut() else { return };
    let lista = matches!(f.ctls.get(foco), Some(Ctl::Lista { .. }));
    let numero = matches!(f.ctls.get(foco), Some(Ctl::Numero { .. }));
    if numero && !(b'0' as u16..=b'9' as u16).contains(&c) {
        return;
    }
    if let Some(t) = f.ctls.get_mut(foco).and_then(|c| c.tf()) {
        t.on_char(c);
        st.caret_on = true;
    }
    if lista {
        busca_mudou(foco);
    } else {
        evento(Evento::Mudou(foco));
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = g();
    match m {
        WM_FO_FRAME if st.fechando_em > 0.0 && !st.visivel => {
            ui::frame_ack(h, WM_FO_FRAME);
            let mo = anim::panel_out(anim::now() - st.fechando_em);
            let k = sc();
            let (wpx, hpx) = (st.f.as_ref().map(|f| f.largura).unwrap_or(400.0) * k, st.altura * k);
            ui::gpu_motion(&st.s, mo.scale, wpx / 2.0, hpx / 2.0, mo.fade);
            if st.glass {
                backdrop::fade(st.back, mo.fade, mo.scale, wpx / 2.0, hpx / 2.0);
            }
            if mo.done {
                some_ja();
            }
            LRESULT(0)
        }
        WM_FO_FRAME => {
            ui::frame_ack(h, WM_FO_FRAME);
            if st.visivel {
                paint();
            }
            if !st.visivel || anim::panel_in(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_FO_FRAME, false);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match w_.0 {
                T_CARET => {
                    st.caret_on = !st.caret_on;
                    if st.visivel && st.foco >= 0 {
                        paint();
                    }
                }
                T_GIRA => {
                    if st.visivel && st.f.as_ref().is_some_and(|f| f.ctls.iter().any(|c| matches!(c, Ctl::Carregando(_)))) {
                        st.gira = (st.gira + 0.125).rem_euclid(1.0);
                        paint();
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            tecla(VIRTUAL_KEY(w_.0 as u16));
            LRESULT(0)
        }
        WM_CHAR => {
            caractere(w_.0 as u16);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let d = (w_.0 >> 16) as u16 as i16;
            if let Some(f) = st.f.as_mut() {
                for c in f.ctls.iter_mut() {
                    if let Ctl::Lista { rol, .. } = c {
                        *rol = if d > 0 { rol.saturating_sub(2) } else { *rol + 2 };
                    }
                }
            }
            paint();
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let k = sc();
            let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            let hb = hit_btn(x, y);
            if hb != st.hover {
                st.hover = hb;
                paint();
            }
            let mut te = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut te);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover != -1 {
                st.hover = -1;
                paint();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let k = sc();
            let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            let b = hit_btn(x, y);
            if b >= 0 {
                st.press = b;
                st.hover = b;
                SetCapture(h);
                paint();
                return LRESULT(0);
            }
            clique(x, y, m == WM_LBUTTONDBLCLK);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let k = sc();
            let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            let p = st.press;
            st.press = -1;
            let _ = ReleaseCapture();
            if p >= 0 && hit_btn(x, y) == p {
                evento(Evento::Botao(p));
            } else if st.visivel {
                paint();
            }
            LRESULT(0)
        }
        WM_MOVE => {
            if st.visivel {
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let _ = SetWindowPos(st.back, h, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                if !st.shadow.0.is_null() {
                    let m_ = (70.0 * sc()) as i32;
                    let _ = SetWindowPos(st.shadow, st.back, r.left - m_, r.top - m_, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}
pub fn owns(h: HWND) -> bool {
    let st = g();
    !h.0.is_null() && (h == st.wnd || h == st.back)
}
