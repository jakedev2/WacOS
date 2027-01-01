//! backdrop.cpp: vidro desfocado com recorte arredondado de qualquer raio (Windows.UI.Composition). O desfoque do DWM
//! (HostBackdropBrush) é recortado por uma geometria com antisserrilhado; no Liquid Glass (Tahoe), o fosco ganha o
//! desfoque gaussiano + a vibrância (efeitos do D2D descritos para a Composição) e o contorno de luz.
//!
//! O "vidro real" (a tela capturada por baixo com refração e aberração cromática, Windows.Graphics.Capture) fica em
//! backdrop_rg.rs (`rg`); sem a captura (modo leve, modo jogo, falha) o vidro é o fosco, como no C++. Na foto (--foto)
//! não há Composição: `foto_vidro` desenha o papel de parede desfocado e a tinta no bitmap da foto.
#![allow(dead_code, non_snake_case)]

use std::collections::HashMap;

use comum::windows::core::*;
use comum::windows::Foundation::Numerics::*;
use comum::windows::Foundation::{IPropertyValue, PropertyValue, TimeSpan};
use comum::windows::Graphics::Effects::*;
use comum::windows::System::DispatcherQueueController;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::System::WinRT::Composition::*;
use comum::windows::Win32::System::WinRT::Graphics::Direct2D::*;
use comum::windows::Win32::System::WinRT::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use comum::windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SET_WINDOW_POS_FLAGS, SWP_HIDEWINDOW, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, WINDOWPOS, WM_NCDESTROY, WM_WINDOWPOSCHANGED};
use comum::windows::UI::Color;
use comum::windows::UI::Composition::Desktop::DesktopWindowTarget;
use comum::windows::UI::Composition::*;
use comum::*;

use crate::{log, shell, ui};

/// Transparência e Efeitos (Ajustes do Sistema): Liquid Glass, reduzir transparência, tinta do vidro
#[derive(Clone, Copy)]
pub struct Style {
    /// liquid_glass: vidro líquido do macOS Tahoe
    pub liquid: bool,
    /// golden_gate (com liquid_glass): tema macOS 27 Golden Gate
    pub golden: bool,
    /// leopard (sem liquid_glass): tema Mac OS X Leopard
    pub leopard: bool,
    /// system1 (sem liquid_glass): tema System 1, o Mac de 1984 em preto e branco (sem vidro nenhum)
    pub system1: bool,
    /// liquid_estilo: "nitido" ou "tingido"
    pub tinted: bool,
    /// liquid_refracao 0..1: força da lente nas bordas
    pub refraction: f32,
    /// reduzir_transparencia
    pub reduce: bool,
    /// vidro_tinta 0..1 (0,5 = a tinta original de cada janela)
    pub tint_k: f32,
    /// vidro_real: Liquid Glass com refração de verdade (backdrop_rg.rs)
    pub real: bool,
    /// vidro_gpu (com o vidro real): o vidro desenhado pelo shader do Direct3D 11 (backdrop_gpu.rs)
    pub gpu: bool,
    /// vidro_fosco (opcional): vidro fosco mais suave com saturação e brilho ajustados para Claro/Escuro
    pub frosted: bool,
}
impl Default for Style {
    fn default() -> Self {
        Style { liquid: false, golden: false, leopard: false, system1: false, tinted: false, refraction: 0.6, reduce: false, tint_k: 0.5, real: false, gpu: false, frosted: false }
    }
}
/// peça de vidro (px, nas coordenadas da janela); goo: a cápsula `cap` unida aos círculos `circ` (o Spotlight)
#[derive(Clone, Default)]
pub struct Piece {
    pub r: RectF,
    pub radius: f32,
    pub goo: bool,
    pub cap: RectF,
    pub cap_r: f32,
    pub circ: Vec<D2D1_ELLIPSE>,
    pub broken: u32,
    /// opacidade mínima da tinta, acima do ajuste de transparência (alertas e painéis de diálogo: no Mac o material
    /// deles apaga o que está atrás; com a transparência no mínimo eles ficavam quase invisíveis). 0 = só o ajuste
    pub piso: f32,
    /// "Animações líquidas" (comum::liquido): a peça desenhada pelo shader do rust-glass, camada por camada, em DIPs da
    /// janela. Vazio = o desenho de sempre. Se o shader não der, volta ao desenho de sempre
    pub camadas: Vec<Camada>,
}
/// uma camada de uma peça do rust-glass (DIPs da janela; o vidro real converte pelo DPI)
#[derive(Clone, Copy, PartialEq)]
pub enum Camada {
    /// o vidro sobre a tela de trás (no lugar da peça); a chave != 0 mede o fundo para o claro/escuro adaptável
    Vidro(comum::liquido::Vidro, u64),
    /// um preenchimento de cantos redondos por cima (o trilho de um slider, que a lente vai dobrar)
    Cheio(RectF, f32, Cor),
    /// uma lente sobre o que já está desenhado na peça (o botão do slider segurado)
    Lente(comum::liquido::Vidro),
}
static STYLE: Global<Style> = Global::new(Style { liquid: false, golden: false, leopard: false, system1: false, tinted: false, refraction: 0.6, reduce: false, tint_k: 0.5, real: false, gpu: false, frosted: false });
/// a opacidade da tinta dos menus de contexto conforme Ajustes > Transparência e Efeitos (backdrop.cpp, mg.alpha)
fn menu_alpha(a: f32) -> f32 {
    let st = *STYLE.get();
    let mut a = a;
    if st.tint_k < 0.5 {
        a *= 0.25 + 1.5 * st.tint_k; // menus: no mínimo 25 % (texto legível)
    } else {
        a += (1.0 - a) * (st.tint_k - 0.5) * 1.4;
    }
    if st.reduce {
        return a.max(0.97);
    }
    if st.liquid {
        a = if st.tinted { a + (1.0 - a) * 0.3 } else { a * 0.72 };
    }
    a.clamp(0.0, 1.0)
}
pub fn current() -> Style {
    *STYLE.get()
}
/// Liquid Glass ligado (e transparência não reduzida)
pub fn liquid() -> bool {
    STYLE.get().liquid && !STYLE.get().reduce
}
/// vidro real ativo (captura das janelas + refração: backdrop_rg.rs)
pub fn real() -> bool {
    STYLE.get().real && rg::active()
}
/// vidro real ativo no monitor desta janela? Fora do monitor da montagem a peça fica no fosco (issue #538)
pub fn real_em(h: HWND) -> bool {
    real() && rg::no_monitor(h)
}
// ---------------------------------------------------------------------------
// efeitos do D2D descritos para a Composição (o que o Win2D faria)
/// desvio-padrão do desfoque (DIP): atrás do vidro o fundo vira mancha
const FROST: f32 = 16.0;
/// saturação do fundo atrás do vidro (vibrância)
const VIBRANCE: f32 = 1.65;
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Fx {
    name: std::cell::RefCell<HSTRING>,
    id: GUID,
    src: IGraphicsEffectSource,
    /// (índice, valor)
    props: Vec<(u32, IInspectable)>,
}
impl IGraphicsEffect_Impl for Fx_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(self.name.borrow().clone())
    }
    fn SetName(&self, n: &HSTRING) -> Result<()> {
        *self.name.borrow_mut() = n.clone();
        Ok(())
    }
}
impl IGraphicsEffectSource_Impl for Fx_Impl {}
impl IGraphicsEffectD2D1Interop_Impl for Fx_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(self.id)
    }
    fn GetNamedPropertyMapping(&self, _n: &PCWSTR, _i: *mut u32, _m: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(self.props.len() as u32)
    }
    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        self.props.iter().find(|(i, _)| *i == index).map(|(_, v)| v.cast()).unwrap_or(Err(E_INVALIDARG.into()))
    }
    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index != 0 {
            return Err(E_INVALIDARG.into());
        }
        Ok(self.src.clone())
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}
fn blur_fx_sigma(src: IGraphicsEffectSource, sigma: f32) -> Result<IGraphicsEffect> {
    let props = vec![
        (D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, PropertyValue::CreateSingle(sigma)?),
        (D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32, PropertyValue::CreateUInt32(D2D1_GAUSSIANBLUR_OPTIMIZATION_BALANCED.0 as u32)?),
        (D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, PropertyValue::CreateUInt32(D2D1_BORDER_MODE_HARD.0 as u32)?),
    ];
    Ok(Fx { name: std::cell::RefCell::new(HSTRING::from("fosco")), id: CLSID_D2D1GaussianBlur, src, props }.into())
}
fn blur_fx(src: IGraphicsEffectSource, sigma: f32) -> Result<IGraphicsEffect> {
    blur_fx_sigma(src, sigma)
}
fn sat_fx(src: IGraphicsEffectSource, sat: f32) -> Result<IGraphicsEffect> {
    let props = vec![(D2D1_SATURATION_PROP_SATURATION.0 as u32, PropertyValue::CreateSingle(sat)?)];
    Ok(Fx { name: std::cell::RefCell::new(HSTRING::from("vibra")), id: CLSID_D2D1Saturation, src, props }.into())
}
// ---------------------------------------------------------------------------
struct Entry {
    hwnd: HWND,
    target: Option<DesktopWindowTarget>,
    root: ContainerVisual,
    blur: SpriteVisual,
    tint: SpriteVisual,
    geo: CompositionRoundedRectangleGeometry,
    tint_brush: CompositionColorBrush,
    liquid_built: bool,
    base_brush: Option<CompositionBrush>,
    host_brush: Option<CompositionBrush>,
    /// estado do "Efeitos de transparência" do Windows quando o pincel do fosco foi escolhido (attach ou apply)
    sem_transp: bool,
    sheen: Option<SpriteVisual>,
    sheen_brush: Option<CompositionLinearGradientBrush>,
    rim: Option<ShapeVisual>,
    rim_geo: Vec<(CompositionRoundedRectangleGeometry, f32)>,
    rim_key: String,
    w: f32,
    h: f32,
    radius: f32,
    tint_in: Cor,
    has_set: bool,
    pieces: Vec<Piece>,
    pecas_fosco: Vec<SpriteVisual>,
    /// vidro pela GPU: lentes extras (retângulo arredondado, px da janela) desenhadas por cima da peça principal; o
    /// Dock põe uma atrás de cada ícone no estilo Transparente/Tingido (set_lentes)
    lentes: Vec<(RectF, f32)>,
    piece_tint: Cor,
    piece_frost: f32,
    content: Option<SpriteVisual>,
    content_surf: Option<CompositionDrawingSurface>,
    content_w: i32,
    content_h: i32,
    /// a geração do dispositivo da interface (ui::gpu_geracao) em que content_surf foi feita
    content_ger: u32,
    /// vidro real: a superfície desenhada com o fundo capturado (rg::use_)
    real: bool,
    /// #420: sem um primeiro quadro completo, mantém o fosco até fechar este menu.
    menu_frost: bool,
    dock_frost: bool,
    /// vidro sem aro nem fio de luz na borda (o vidro atrás da barra de menus: no Mac ela não tem contorno)
    sem_aro: bool,
    /// issue #538: queria o vidro real, mas está noutro monitor (a montagem é só do principal): fica o fosco até voltar
    real_fora: bool,
    surf: Option<CompositionDrawingSurface>,
    surf_brush: Option<CompositionSurfaceBrush>,
    surf_w: i32,
    surf_h: i32,
    last_rect: RECT,
    /// the part of the window its glass uses (px of the window); None = all of it. The Dock's window spans the whole
    /// edge of the screen and only this part has to be captured
    usada: Option<RECT>,
    /// real glass: the copy of the screen with the widgets used in the last drawing (0 = the usual screen)
    sobre_gen: u64,
    /// real glass: the scale of the window's opening animation and the point it grows from (px of the window). The glass
    /// is drawn at that size, so that the background behind it stays where it is (rg::pose)
    escala: (f32, f32, f32),
    /// vidro real: quando o vidro foi redesenhado porque a janela andou (rg::andou)
    andou_em: f64,
    /// vidro real: a montagem do fundo usada no último desenho (0 = desenhar de novo)
    rg_gen: u64,
    ws_glass_cache: Vec<(GlassCacheKey, ID2D1Bitmap1)>,
}

const WS_GLASS_CACHE_MAX: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GlassCacheKey {
    papel_key: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    rad_q: i32,
    tint_rgba: u32,
    style_sig: u64,
    lentes_hash: u64,
}

fn pack_cor(c: Cor) -> u32 {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (u(c.a) << 24) | (u(c.r) << 16) | (u(c.g) << 8) | u(c.b)
}

fn style_sig_for(s: Style, dark: bool, cromatico: i32) -> u64 {
    let flags = (s.liquid as u64)
        | ((s.tinted as u64) << 1)
        | ((s.reduce as u64) << 2)
        | ((s.gpu as u64) << 3)
        | ((dark as u64) << 4)
        | (((cromatico > 0) as u64) << 5);
    let ref_q = (s.refraction.clamp(0.0, 1.0) * 1000.0).round() as u64;
    let tk_q = (s.tint_k.clamp(0.0, 1.0) * 1000.0).round() as u64;
    flags | (ref_q << 16) | (tk_q << 32)
}

fn hash_lentes(lentes: &[(RectF, f32)]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (r, rad) in lentes {
        for v in [r.left, r.top, r.right, r.bottom, *rad] {
            for &b in &((v * 16.0).round() as i32).to_le_bytes() {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    h
}

fn glass_cache_lru_get<T: Clone>(cache: &mut Vec<(GlassCacheKey, T)>, key: GlassCacheKey) -> Option<T> {
    let pos = cache.iter().position(|(k, _)| *k == key)?;
    let item = cache.remove(pos);
    let val = item.1.clone();
    cache.push(item);
    Some(val)
}

fn glass_cache_lru_insert<T>(cache: &mut Vec<(GlassCacheKey, T)>, key: GlassCacheKey, val: T, max_entries: usize) {
    cache.retain(|(k, _)| *k != key);
    cache.push((key, val));
    while cache.len() > max_entries.max(1) {
        cache.remove(0);
    }
}
struct Estado {
    dq: Option<DispatcherQueueController>,
    comp: Option<Compositor>,
    entries: HashMap<isize, Entry>,
    frost_fx: Vec<Option<CompositionEffectFactory>>,
    frost_ok: i32,
    frost_key: (bool, bool),
    leve_fosco: bool,
    content_gfx: Option<CompositionGraphicsDevice>,
    /// a geração do dispositivo da interface (ui::gpu_geracao) em que content_gfx foi feito
    content_ger: u32,
}
static ST: Global<Option<Estado>> = Global::new(None);
fn st() -> &'static mut Estado {
    ST.get().get_or_insert_with(|| Estado { dq: None, comp: None, entries: HashMap::new(), frost_fx: Vec::new(), frost_ok: -1, frost_key: (false, false), leve_fosco: false, content_gfx: None, content_ger: 0 })
}
fn ucol(r: f32, g: f32, b: f32, a: f32) -> Color {
    let c8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: c8(a), R: c8(r), G: c8(g), B: c8(b) }
}
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
fn solid_fallback_color(dark: bool, frosted: bool) -> Color {
    if frosted {
        if dark { ucol(0.157, 0.157, 0.165, 1.0) } else { ucol(0.925, 0.925, 0.925, 1.0) }
    } else if dark {
        ucol(0.14, 0.14, 0.15, 1.0)
    } else {
        ucol(0.92, 0.92, 0.93, 1.0)
    }
}
/// o vidro do Tahoe: fosco + vibrância; se o Windows recusar a receita, só a vibrância e, por fim, o fundo puro
/// O fundo das janelas sem o Liquid Glass (Sequoia, Sobre Este Mac...): o desfoque do Windows, ou um cinza sólido
/// quando ele não vem (Economia de energia, transparência desligada). Antes ficava preto (issue #400, modo leve).
fn fundo_sequoia(host: &CompositionBrush) -> CompositionBrush {
    if SEM_TRANSP.load(std::sync::atomic::Ordering::Relaxed) {
        if let Some(comp) = st().comp.clone() {
            let c = solid_fallback_color(crate::ui::dark(), current().frosted);
            if let Ok(b) = comp.CreateColorBrushWithColor(c).and_then(|b| b.cast::<CompositionBrush>()) {
                return b;
            }
        }
    }
    host.clone()
}
fn make_frost() -> Result<CompositionBrush> {
    let s = st();
    let comp = s.comp.clone().ok_or(Error::from(E_FAIL))?;
    let dark = crate::ui::dark();
    let frosted = current().frosted;
    // Issue #335: com a Economia de energia (notebook na bateria) ou a transparência do Windows desligada o fundo
    // desfocado não vem e o fosco ficava preto: como o "Reduzir transparência" do Mac, vira um cinza sólido
    if SEM_TRANSP.load(std::sync::atomic::Ordering::Relaxed) {
        let c = solid_fallback_color(dark, frosted);
        return Ok(comp.CreateColorBrushWithColor(c)?.cast()?);
    }
    let key = (frosted, dark);
    if s.frost_key != key {
        s.frost_key = key;
        s.frost_fx.clear();
        s.frost_ok = -1;
    }
    let sigma = if frosted { 18.0 } else { FROST };
    let sat = if frosted { if dark { 1.6 } else { 1.8 } } else { VIBRANCE };
    if s.frost_fx.is_empty() && s.frost_ok == -1 {
        let src = || -> Result<IGraphicsEffectSource> { CompositionEffectSourceParameter::Create(&HSTRING::from("fundo"))?.cast() };
        let receitas: [Box<dyn Fn() -> Result<IGraphicsEffect>>; 3] = [
            Box::new(move || sat_fx(blur_fx(src()?, sigma)?.cast()?, sat)),
            Box::new(move || blur_fx(src()?, sigma)),
            Box::new(move || sat_fx(src()?, sat)),
        ];
        for r in receitas.iter() {
            let f = r().and_then(|fx| comp.CreateEffectFactory(&fx));
            if let Err(e) = &f {
                log!("liquid glass: receita recusada ({:08X} {})", e.code().0 as u32, e.message());
            }
            s.frost_fx.push(f.ok());
        }
    }
    if s.frost_ok != -2 {
        // modo leve: só a vibrância (receita 2)
        let mut ini = s.frost_ok.max(0) as usize;
        if s.leve_fosco {
            ini = ini.max(2);
        }
        for i in ini..s.frost_fx.len() {
            let Some(f) = s.frost_fx[i].clone() else { continue };
            let r = (|| -> Result<CompositionBrush> {
                let b = f.CreateBrush()?;
                b.SetSourceParameter(&HSTRING::from("fundo"), &comp.CreateHostBackdropBrush()?)?;
                b.cast()
            })();
            match r {
                Ok(b) => {
                    if s.frost_ok != i as i32 && !s.leve_fosco {
                        log!("liquid glass: vidro com a receita {i} (0 = fosco + vibrância)");
                        s.frost_ok = i as i32;
                    }
                    return Ok(b);
                }
                Err(e) => log!("liquid glass: receita {i} falhou ({:08X} {})", e.code().0 as u32, e.message()),
            }
        }
        if !s.leve_fosco {
            s.frost_ok = -2;
        }
    }
    comp.CreateHostBackdropBrush()?.cast()
}
fn add_stop(comp: &Compositor, b: &CompositionLinearGradientBrush, off: f32, c: Color) -> Result<()> {
    b.ColorStops()?.Append(&comp.CreateColorGradientStopWithOffsetAndColor(off, c)?)
}
fn build_liquid(e: &mut Entry) -> Result<()> {
    if e.liquid_built {
        return Ok(());
    }
    e.liquid_built = true;
    let comp = st().comp.clone().ok_or(Error::from(E_FAIL))?;
    let kids = e.root.Children()?;
    e.base_brush = make_frost().ok(); // o vidro todo (o fundo não pode ser transformado: sem anéis de lente)
    let sheen = comp.CreateSpriteVisual()?;
    let sb = comp.CreateLinearGradientBrush()?;
    sb.SetStartPoint(v2(0.0, 0.0))?;
    sb.SetEndPoint(v2(0.0, 1.0))?;
    sheen.SetBrush(&sb)?;
    kids.InsertAbove(&sheen, &e.tint)?;
    let rim = comp.CreateShapeVisual()?;
    rim.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
    kids.InsertAtTop(&rim)?;
    e.sheen = Some(sheen);
    e.sheen_brush = Some(sb);
    e.rim = Some(rim);
    Ok(())
}
fn set_liquid_visible(e: &Entry, on: bool) -> Result<()> {
    if !e.liquid_built {
        return Ok(());
    }
    if let Some(s) = &e.sheen {
        s.SetIsVisible(on)?;
    }
    if let Some(r) = &e.rim {
        r.SetIsVisible(on)?;
    }
    e.blur.SetClip(None::<&CompositionClip>)?;
    if let (Some(b), Some(h)) = (&e.base_brush, &e.host_brush) {
        if on {
            e.blur.SetBrush(b)?;
        } else {
            e.blur.SetBrush(&fundo_sequoia(h))?;
        }
    }
    Ok(())
}
/// A peça como o fosco a desenha. Com o vidro do rust-glass (Camada::Vidro), o lugar e o canto são os da forma do vidro,
/// não o retângulo da peça: o menu com as "Animações líquidas" põe o vidro numa janela de trás bem maior que o menu (85
/// pt de folga em volta, para a origem e a sombra). Sem o vidro real (desligado, ou a montagem não ficou pronta na
/// abertura do menu: menu_frost), o fosco cobria essa janela inteira e o menu do sistema aparecia como um painel enorme
/// com os itens num canto (Discord/usuário, 18/12). O vidro real já fazia isso no fallback dele (backdrop_rg).
fn no_lugar_do_vidro(p: &Piece, px: f32) -> Piece {
    let Some(Camada::Vidro(v, _)) = p.camadas.first() else { return p.clone() };
    if v.n == 0 {
        return p.clone();
    }
    let f = v.formas[0];
    let r = rf(f.rect.left * px, f.rect.top * px, f.rect.right * px, f.rect.bottom * px);
    let meio = ((r.right - r.left).min(r.bottom - r.top) * 0.5).max(0.0);
    let radius = match f.corner {
        comum::liquido::Corner::Radius(k) | comum::liquido::Corner::Circular(k) => k * px,
        comum::liquido::Corner::Capsule => meio,
        _ => p.radius,
    }
    .clamp(0.0, meio);
    Piece { r, radius, ..p.clone() }
}
/// sem o vidro real e com várias peças: cada peça ganha o seu fosco e a sua tinta, recortados nos cantos dela
fn pecas_sem_real(e: &mut Entry, ativo: bool) -> Result<()> {
    if !ativo {
        for v in &e.pecas_fosco {
            v.SetIsVisible(false)?;
        }
        e.blur.SetIsVisible(true)?;
        return Ok(());
    }
    let comp = st().comp.clone().ok_or(Error::from(E_FAIL))?;
    let kids = e.root.Children()?;
    while e.pecas_fosco.len() < e.pieces.len() * 2 {
        let v = comp.CreateSpriteVisual()?;
        let below: Visual = match e.pecas_fosco.last() {
            Some(l) => l.cast()?,
            None => e.blur.cast()?,
        };
        kids.InsertAbove(&v, &below)?;
        e.pecas_fosco.push(v);
    }
    let pt0 = adjust_tint(e.piece_tint);
    let px = (unsafe { GetDpiForWindow(e.hwnd) } as f32 / 96.0).max(0.5);
    for (i, v) in e.pecas_fosco.iter().enumerate() {
        let k = i / 2;
        if k >= e.pieces.len() {
            v.SetIsVisible(false)?;
            continue;
        }
        let pc = &no_lugar_do_vidro(&e.pieces[k], px);
        let pt_ = Cor { a: pt0.a.max(pc.piso.min(1.0)), ..pt0 };
        let (pw, ph) = (pc.r.right - pc.r.left, pc.r.bottom - pc.r.top);
        v.SetOffset(Vector3 { X: pc.r.left, Y: pc.r.top, Z: 0.0 })?;
        v.SetSize(v2(pw, ph))?;
        let geo = comp.CreateRoundedRectangleGeometry()?;
        geo.SetSize(v2(pw, ph))?;
        geo.SetCornerRadius(v2(pc.radius, pc.radius))?;
        v.SetClip(&comp.CreateGeometricClipWithGeometry(&geo)?)?;
        if i % 2 == 0 {
            v.SetBrush(&e.blur.Brush()?)?; // o fosco
        } else {
            v.SetBrush(&comp.CreateColorBrushWithColor(ucol(pt_.r, pt_.g, pt_.b, pt_.a))?)?; // a tinta da peça
        }
        v.SetIsVisible(true)?;
    }
    e.blur.SetIsVisible(false) // o fosco da janela inteira some
}
/// The tint laid over the dark "Apple Liquid Glass": none, unless it is a color (the accent of the Tinted widgets). That
/// glass already has its face, and the slider only blurs it; this layer got denser along the slider (0 to 81 % of a dark
/// grey), so the widgets and the menu bar panels still got darker towards Tinted
fn tinta_sobre_apple(t: Cor) -> Cor {
    let cinza = t.r.max(t.g).max(t.b) - t.r.min(t.g).min(t.b) < 0.08;
    if cinza {
        Cor { a: 0.0, ..t }
    } else {
        t
    }
}
#[cfg(test)]
mod tinta_apple_tests {
    use super::*;
    #[test]
    fn grey_goes_and_the_accent_stays() {
        for a in [0.0, 0.38, 0.81] {
            assert_eq!(tinta_sobre_apple(col(0.10, 0.10, 0.11, a)).a, 0.0); // the widgets in dark mode
            assert_eq!(tinta_sobre_apple(col(1.0, 1.0, 1.0, a)).a, 0.0); // the "Transparent" widgets
            assert_eq!(tinta_sobre_apple(col(0.04, 0.52, 1.0, a)).a, a); // the accent color of the "Tinted" ones
        }
    }
}
/// O pincel do fosco é escolhido uma vez, em attach. O "Efeitos de transparência" do Windows pode estar desligado
/// já nessa hora (antes do primeiro refresh do estilo) ou ser desligado depois (Economia de energia), e o vidro sem
/// Liquid Glass (o Dock do Sequoia, os painéis) ficava com o pincel antigo: preto até reiniciar o Shell. Aqui o fundo
/// volta a ser o do estado atual, como o resto do vidro faz desde a issue #335.
fn atualiza_sem_transp(e: &mut Entry) {
    if liquid() {
        return; // no Liquid Glass quem manda no fundo é o base_brush (set_liquid_visible)
    }
    let sem = SEM_TRANSP.load(std::sync::atomic::Ordering::Relaxed);
    if sem == e.sem_transp {
        return;
    }
    e.sem_transp = sem;
    if let Some(h) = &e.host_brush {
        let _ = e.blur.SetBrush(&fundo_sequoia(h));
    }
}
fn apply(e: &mut Entry) -> Result<()> {
    if !e.has_set {
        return Ok(());
    }
    let s = current();
    let comp = st().comp.clone().ok_or(Error::from(E_FAIL))?;
    let (w, hgt, radius) = (e.w, e.h, e.radius);
    let dark = ui::dark();
    e.geo.SetSize(v2(w, hgt))?;
    e.geo.SetCornerRadius(v2(radius, radius))?;
    let mut t = adjust_tint(e.tint_in);
    // vidro pela GPU no claro (Nítido): o material do shader já é o do Dock da Apple; a tinta cinza por cima virava um
    // véu leitoso (medido contra um print do macOS 26 no mesmo papel). Fica só um resto dela
    if s.gpu && s.real && !e.dock_frost && !dark && !s.tinted && rg::active() {
        t.a *= rg::gpu::tinta_claro();
    }
    e.tint_brush.SetColor(ucol(t.r, t.g, t.b, t.a))?;
    let liq = s.liquid && !s.reduce;
    pecas_sem_real(e, false)?;
    if !liq {
        set_liquid_visible(e, false)?;
        rg::use_(e, false);
        // issue #71: no fosco (Sequoia, Leopard, "Reduzir transparência") as peças também ganham o fosco e a tinta só
        // nelas; antes o fosco cobria a janela inteira (a folga do brilho da Siri virava um retângulo)
        if !e.pieces.is_empty() && !e.pieces.iter().any(|p| p.goo) {
            pecas_sem_real(e, true)?;
        }
        return Ok(());
    }
    build_liquid(e)?;
    set_liquid_visible(e, true)?;
    // vidro real (captura + refração) quando ligado; senão fica o fosco do make_frost
    rg::use_(e, s.real && !e.menu_frost && !e.dock_frost);
    if e.real && dark && comum::liquido::apple() && !comum::liquido_gpu::falhou() {
        let t = tinta_sobre_apple(t);
        e.tint_brush.SetColor(ucol(t.r, t.g, t.b, t.a))?;
    }
    if !e.pieces.is_empty() {
        // várias peças: a tinta e o contorno são de cada peça (desenhados por quem pediu)
        e.tint_brush.SetColor(ucol(0.0, 0.0, 0.0, 0.0))?;
        if let Some(x) = &e.sheen {
            x.SetIsVisible(false)?;
        }
        if let Some(x) = &e.rim {
            x.SetIsVisible(false)?;
        }
        e.geo.SetCornerRadius(v2(0.0, 0.0))?;
        // uma peça só do tamanho da janela (alertas, progresso): o fosco ganha os cantos e a tinta da peça
        if !e.real && e.pieces.len() == 1 && !e.pieces[0].goo {
            let px = (unsafe { GetDpiForWindow(e.hwnd) } as f32 / 96.0).max(0.5);
            let p = no_lugar_do_vidro(&e.pieces[0], px);
            if p.r.left <= 1.0 && p.r.top <= 1.0 && p.r.right >= e.w - 1.0 && p.r.bottom >= e.h - 1.0 {
                e.geo.SetCornerRadius(v2(p.radius, p.radius))?;
                let mut pt_ = adjust_tint(e.piece_tint);
                pt_.a = pt_.a.max(p.piso.min(1.0));
                e.tint_brush.SetColor(ucol(pt_.r, pt_.g, pt_.b, pt_.a))?;
            } else {
                pecas_sem_real(e, true)?;
            }
        } else if !e.real && !e.pieces.iter().any(|p| p.goo) {
            pecas_sem_real(e, true)?;
        }
        return Ok(());
    }
    let px = unsafe { GetDpiForWindow(e.hwnd) } as f32 / 96.0;
    let px = if px <= 0.0 { 1.0 } else { px };
    let band = ((radius.max(8.0 * px) * 0.95).min(w.min(hgt) * 0.24)).min(22.0 * px);
    let k = s.refraction.clamp(0.0, 1.0);
    // contorno e reflexo: montados só quando o estilo, o tema ou a faixa mudam
    let fio = comum::vidro::contorno(); // vidro_contorno (GitHub #3): a força do aro
    let key = format!("{}{}{}{:.2}{:.2}{:.2}{:.2}", dark as i32, (!s.tinted) as i32, s.real as i32, k, (band * 2.0).round() / 2.0, px, fio);
    if e.rim_key != key {
        e.rim_key = key;
        if let Some(sb) = &e.sheen_brush {
            sb.ColorStops()?.Clear()?;
            add_stop(&comp, sb, 0.0, ucol(1.0, 1.0, 1.0, 0.0))?; // Tahoe: sem reflexo branco no alto
            add_stop(&comp, sb, 1.0, ucol(1.0, 1.0, 1.0, 0.0))?;
        }
        if let Some(rim) = &e.rim {
            let shapes = rim.Shapes()?;
            shapes.Clear()?;
            e.rim_geo.clear();
            let mut add = |inset: f32, thick: f32, brush: &CompositionBrush| -> Result<()> {
                let g = comp.CreateRoundedRectangleGeometry()?;
                let sp = comp.CreateSpriteShapeWithGeometry(&g)?;
                sp.SetStrokeBrush(brush)?;
                sp.SetStrokeThickness(thick)?;
                shapes.Append(&sp)?;
                e.rim_geo.push((g, inset));
                Ok(())
            };
            // borda escura bem fina por fora (no fosco, o contorno ajuda a separar)
            // vidro real: a borda da Apple é só luz (sem contorno escuro); no fosco, o contorno ajuda a separar
            let escura = if s.real {
                if dark {
                    0.18
                } else {
                    0.03
                }
            } else if dark {
                0.38
            } else {
                0.10
            };
            add(0.5 * px, px, &comp.CreateColorBrushWithColor(ucol(0.0, 0.0, 0.0, (escura * fio).min(1.0)))?.cast()?)?;
            // fio de luz: um pouco mais claro em cima e embaixo, quase some dos lados (borda do Dock do Tahoe)
            let spec = comp.CreateLinearGradientBrush()?;
            spec.SetStartPoint(v2(0.0, 0.0))?;
            spec.SetEndPoint(v2(0.0, 1.0))?;
            let (mut hi, mut lo) = if dark { (0.24, 0.06) } else { (0.42, 0.12) };
            if s.real {
                // o vidro real já desenha o brilho especular
                hi *= 0.3;
                lo *= 0.3;
            }
            (hi, lo) = ((hi * fio).min(1.0), (lo * fio).min(1.0));
            add_stop(&comp, &spec, 0.00, ucol(1.0, 1.0, 1.0, hi))?;
            add_stop(&comp, &spec, 0.35, ucol(1.0, 1.0, 1.0, lo))?;
            add_stop(&comp, &spec, 0.65, ucol(1.0, 1.0, 1.0, lo))?;
            add_stop(&comp, &spec, 1.00, ucol(1.0, 1.0, 1.0, hi * 0.75))?;
            add(0.5 * px, px, &spec.cast()?)?;
        }
    }
    if let Some(x) = &e.sheen {
        x.SetSize(v2(w, hgt * 0.55))?;
    }
    for (g, inset) in &e.rim_geo {
        g.SetOffset(v2(*inset, *inset))?;
        g.SetSize(v2((w - 2.0 * inset).max(0.0), (hgt - 2.0 * inset).max(0.0)))?;
        let r = (radius - inset).max(0.0);
        g.SetCornerRadius(v2(r, r))?;
    }
    // vidro pela GPU: o shader desenha o fio de luz da Apple (1 px, luz no alto à esquerda e embaixo à direita); o
    // contorno da Composição por cima virava uma moldura cinza de 2-3 px com uma linha escura por fora
    if let Some(x) = &e.rim {
        x.SetIsVisible(!(e.real && rg::gpu::ligado()) && !e.sem_aro)?;
    }
    Ok(())
}
/// HKCU\...\Themes\Personalize\EnableTransparency = 0
static SEM_TRANSP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// "Efeitos de transparência" desligado ou Economia de energia ligada (issue #335)
pub fn sem_transparencia() -> bool {
    use comum::windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut ps = SYSTEM_POWER_STATUS::default();
    sem_transparencia_windows() || (unsafe { GetSystemPowerStatus(&mut ps).is_ok() && ps.SystemStatusFlag == 1 } && !manter_vidro_economia())
}
/// issue #541: "Manter o vidro na Economia de Energia" (vidro_economia=1). O desfoque do Windows some na Economia de
/// Energia, mas o vidro real do Liquid Glass é desenhado pelo WacOS: ele continua (gasta um pouco mais de bateria).
/// Sem o Liquid Glass com o vidro real não há o que manter e fica o cinza sólido do issue #335.
pub fn manter_vidro_economia() -> bool {
    let set = |k: &str, d: &str| shell::setting(k, d);
    set("vidro_economia", "0") == "1" && set("liquid_glass", "0") == "1" && set("vidro_real", "1") == "1" && set("reduzir_transparencia", "0") != "1" && !rg::sem_captura()
}
pub fn sem_transparencia_windows() -> bool {
    use comum::windows::Win32::System::Registry::*;
    let (mut v, mut n) = (1u32, 4u32);
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("EnableTransparency"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut n)).is_ok() && v == 0
    }
}
pub fn restart() {
    rg::reiniciar();
    reload();
}
pub fn reload() {
    let mut s = Style::default();
    let set = |k: &str, d: &str| shell::setting(k, d);
    s.liquid = set("liquid_glass", "0") == "1";
    s.tinted = set("liquid_estilo", "nitido") == "tingido";
    s.golden = s.liquid && set("golden_gate", "0") == "1";
    s.system1 = !s.liquid && set("system1", "0") == "1";
    s.leopard = !s.liquid && !s.system1 && set("leopard", "0") == "1";
    s.refraction = set("liquid_refracao", "0.6").parse::<f32>().unwrap_or(0.6).clamp(0.0, 1.0);
    s.reduce = set("reduzir_transparencia", "0") == "1";
    s.tint_k = set("vidro_tinta", "0.5").parse::<f32>().unwrap_or(0.5).clamp(0.0, 1.0);
    s.frosted = set("vidro_fosco", "0") == "1";
    comum::liquido::recarregar(); // vidro_animacoes, reduzir movimento/transparência, aumentar contraste, vidro_tinta
    comum::liquido::ritmo_fino(); // timers de 16 ms em 16 ms, não em 31 (o tique de 15,6 ms do Windows)
    comum::vidro::set_contorno(&set("vidro_contorno", "100")); // o aro do Liquid Glass (GitHub #3); os apply abaixo refazem
    let pedido = s.liquid && !s.reduce && set("vidro_real", "1") == "1";
    s.real = pedido && !rg::sem_captura(); // aparece nas gravações (montado pelas janelas)
    // modo jogo: o vidro real remontava o fundo a cada quadro do jogo atrás das peças; fica o vidro comum
    if crate::jogo::vidro_pausado() {
        s.real = false;
    }
    rg::set_sem_ritmo(set("vidro_ritmo", "1") == "0");
    s.gpu = s.real && (set("vidro_gpu", "0") == "1" || set("vidro_lente", "1") == "1");
    if s.gpu && !STYLE.get().gpu {
        rg::gpu::reiniciar(); // religado nos Ajustes: tenta o shader de novo mesmo se falhou antes
    }
    {
        // issues #138 e #140: com "Efeitos de transparência" do Windows desligado, o desfoque do DWM (HostBackdropBrush)
        // vira uma cor sólida: o fosco do Dock, da barra, das notificações e dos painéis fica sólido, e parecia defeito
        let sem = sem_transparencia_windows();
        static ULTIMO_T: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
        if ULTIMO_T.swap(sem as i32, std::sync::atomic::Ordering::Relaxed) != sem as i32 && sem {
            log!("vidro: \"Efeitos de transparência\" do Windows está desligado: o fosco fica sólido");
        }
    }
    crate::leve::atualizar();
    let mut leve_mudou = st().leve_fosco != crate::leve::ativo();
    {
        // issue #335: a transparência do Windows ligou ou desligou (Economia de energia): o fosco é refeito
        let sem = sem_transparencia();
        if SEM_TRANSP.swap(sem, std::sync::atomic::Ordering::Relaxed) != sem {
            leve_mudou = true;
            log!("vidro: transparência do Windows {}", if sem { "desligada (economia de energia ou ajuste): fosco em cinza sólido" } else { "de volta" });
        }
    }
    st().leve_fosco = crate::leve::ativo();
    if st().frost_key != (s.frosted, crate::ui::dark()) {
        leve_mudou = true;
    }
    if crate::leve::ativo() && !(manter_vidro_economia() && shell::setting("modo_leve", "auto") != "1") {
        s.real = false; // modo leve: sem o vidro real (com o vidro mantido na economia, só o modo leve forçado tira)
    }
    {
        // issue #31: diz quem segurou o vidro real
        static ULTIMO: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
        let motivo = if !pedido || s.real {
            0
        } else if rg::sem_captura() {
            1
        } else if crate::jogo::vidro_pausado() {
            2
        } else {
            3
        };
        if ULTIMO.swap(motivo, std::sync::atomic::Ordering::Relaxed) != motivo && motivo != 0 {
            log!("vidro real: ligado nos ajustes, mas fica fosco ({})", ["", "a captura de janelas falhou nesta sessão", "modo jogo", "modo leve ligado"][motivo as usize]);
        }
    }
    // religando (o jogo saiu da frente, o vidro foi ligado nos Ajustes): as peças ficam no fosco até as janelas atrás
    // delas terem quadro. Trocar já mostrava o papel de parede e as janelas de baixo até a captura da de cima chegar
    let aquecendo = s.real && st().comp.is_some() && !rg::pode_mostrar();
    if aquecendo {
        s.real = false;
        s.gpu = false;
    }
    *STYLE.get() = s;
    if leve_mudou && st().comp.is_some() {
        for e in st().entries.values_mut() {
            if e.liquid_built {
                e.base_brush = make_frost().ok();
            } else if let Some(h) = e.host_brush.clone() {
                let _ = e.blur.SetBrush(&fundo_sequoia(&h)); // #400: sem transparência, cinza em vez de preto
            }
        }
    }
    if st().comp.is_some() {
        rg::set_active(s.real || aquecendo);
    }
    // menus (barra de menus, Dock, Central): o vidro dos menus de contexto
    ctxmenu::set_glass(ctxmenu::Glass { liquid: s.liquid && !s.reduce, golden: s.golden, leopard: s.leopard, system1: s.system1, alpha: Some(menu_alpha) });
    for e in st().entries.values_mut() {
        e.ws_glass_cache.clear();
        if let Err(x) = apply(e) {
            log!("vidro: erro ao reaplicar ({:08X} {})", x.code().0 as u32, x.message());
        }
    }
    log!("vidro: liquid={} estilo={} refração={:.2} reduzir={} tinta={:.2} real={} gpu={} fosco={} ({} janelas)", s.liquid as i32, if s.tinted { "tingido" } else { "nítido" }, s.refraction, s.reduce as i32, s.tint_k, s.real as i32, s.gpu as i32, s.frosted as i32, st().entries.len());
}
/// opacidade da tinta conforme os ajustes
pub fn adjust_alpha(mut a: f32) -> f32 {
    // Sem tinta pedida (a janela das peças, a folga do brilho da Siri): continua sem tinta. Com a tinta no máximo ou
    // "Reduzir transparência", o 0 virava 70-97 % e a janela inteira ficava um retângulo preto (issue #71, Sequoia,
    // reduzir=1, tinta 1.00).
    if a <= 0.001 {
        return 0.0;
    }
    let s = current();
    // tinta do vidro: 0 = totalmente transparente, 0,5 = a de cada janela, 1 = bem mais opaco
    if s.tint_k < 0.5 {
        a *= 2.0 * s.tint_k;
    } else {
        a += (1.0 - a) * (s.tint_k - 0.5) * 1.4;
    }
    // Reduzir transparência: no Tahoe cor sólida; no Sequoia 94 %
    if s.reduce {
        return if shell::setting("liquid_glass", "0") == "1" { 1.0 } else { a.max(0.94) };
    }
    if s.liquid && s.tinted {
        a += (1.0 - a) * 0.25; // Tingido 25 % mais fechado, como no 26.1
    }
    a.clamp(0.0, 1.0)
}
pub fn adjust_tint(mut c: Cor) -> Cor {
    c.a = adjust_alpha(c.a);
    c
}
/// janela criada com WS_EX_NOREDIRECTIONBITMAP
pub fn attach(h: HWND) -> bool {
    if ui::em_foto() || h.0.is_null() {
        return false;
    }
    let r = (|| -> Result<()> {
        let s = st();
        if s.comp.is_none() {
            // o compositor precisa de uma DispatcherQueue nesta thread (a do laço de mensagens)
            let o = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
            s.dq = Some(unsafe { CreateDispatcherQueueController(o)? });
            s.comp = Some(Compositor::new()?);
        }
        let comp = s.comp.clone().unwrap();
        unsafe {
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(17), &on as *const _ as *const std::ffi::c_void, 4); // DWMWA_USE_HOSTBACKDROPBRUSH
        }
        let interop: ICompositorDesktopInterop = comp.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(h, false)? };
        let root = comp.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
        let blur = comp.CreateSpriteVisual()?;
        blur.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
        let sem_transp = SEM_TRANSP.load(std::sync::atomic::Ordering::Relaxed);
        let host: CompositionBrush = comp.CreateHostBackdropBrush()?.cast()?;
        blur.SetBrush(&fundo_sequoia(&host))?;
        let tint = comp.CreateSpriteVisual()?;
        tint.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
        let tint_brush = comp.CreateColorBrush()?;
        tint.SetBrush(&tint_brush)?;
        root.Children()?.InsertAtTop(&blur)?;
        root.Children()?.InsertAtTop(&tint)?;
        let geo = comp.CreateRoundedRectangleGeometry()?;
        root.SetClip(&comp.CreateGeometricClipWithGeometry(&geo)?)?;
        target.SetRoot(&root)?;
        let e = Entry {
            hwnd: h,
            target: Some(target),
            root,
            blur,
            tint,
            geo,
            tint_brush,
            liquid_built: false,
            base_brush: None,
            host_brush: Some(host),
            sem_transp,
            sheen: None,
            sheen_brush: None,
            rim: None,
            rim_geo: Vec::new(),
            rim_key: String::new(),
            w: 0.0,
            h: 0.0,
            radius: 0.0,
            tint_in: col(0.0, 0.0, 0.0, 0.0),
            has_set: false,
            pieces: Vec::new(),
            pecas_fosco: Vec::new(),
            lentes: Vec::new(),
            piece_tint: col(0.0, 0.0, 0.0, 0.0),
            piece_frost: 0.0,
            content: None,
            content_surf: None,
            content_w: 0,
            content_h: 0,
            content_ger: 0,
            real: false,
            menu_frost: false,
            dock_frost: false,
            sem_aro: false,
            real_fora: false,
            surf: None,
            surf_brush: None,
            surf_w: 0,
            surf_h: 0,
            last_rect: RECT::default(),
            usada: None,
            sobre_gen: 0,
            escala: (1.0, 0.0, 0.0),
            andou_em: 0.0,
            rg_gen: 0,
            ws_glass_cache: Vec::new(),
        };
        s.entries.insert(h.0 as isize, e);
        unsafe {
            let _ = SetWindowSubclass(h, Some(vidro_andou), SUB_ANDOU, 0);
        }
        if STYLE.get().real && !rg::active() {
            rg::set_active(true); // o ajuste foi lido antes do primeiro vidro existir
        }
        Ok(())
    })();
    if let Err(e) = &r {
        log!("vidro: attach falhou ({:08X} {})", e.code().0 as u32, e.message());
    }
    r.is_ok()
}
const SUB_ANDOU: usize = 0x56_41;
/// The glass shows what is behind it, so it has to be redrawn when its own window moves. The move hook of the real glass
/// skips this process (shell::sem_proprio), and a dragged widget only got new glass from the 250 ms safety timer
unsafe extern "system" fn vidro_andou(h: HWND, m: u32, w: WPARAM, l: LPARAM, id: usize, _: usize) -> LRESULT {
    if m == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(h, Some(vidro_andou), id);
    }
    let r = DefSubclassProc(h, m, w, l);
    if m == WM_WINDOWPOSCHANGED && l.0 != 0 && so_andou((*(l.0 as *const WINDOWPOS)).flags) {
        rg::andou(h);
    }
    r
}
/// only the position changed: whoever resizes or shows the window draws its glass right after
fn so_andou(f: SET_WINDOW_POS_FLAGS) -> bool {
    !f.contains(SWP_NOMOVE) && f.contains(SWP_NOSIZE) && f.0 & (SWP_SHOWWINDOW.0 | SWP_HIDEWINDOW.0) == 0
}
/// a janela vai ser destruída: solta o vidro dela
pub fn detach(h: HWND) {
    unsafe {
        let _ = RemoveWindowSubclass(h, Some(vidro_andou), SUB_ANDOU);
    }
    st().entries.remove(&(h.0 as isize));
}
fn entry(h: HWND) -> Option<&'static mut Entry> {
    st().entries.get_mut(&(h.0 as isize))
}
/// conteúdo desenhado DENTRO do vidro (mesma árvore da Composição): vidro e desenho no mesmo quadro
pub fn content_begin(h: HWND, wpx: i32, hpx: i32, scale: f32) -> Option<ID2D1DeviceContext> {
    let e = entry(h)?;
    let comp = st().comp.clone()?;
    if wpx < 1 || hpx < 1 {
        return None;
    }
    // Dispositivo da interface recriado (driver reiniciado depois de um jogo, troca de placa: ui::gpu_recria): o
    // content_gfx e as superfícies feitas nele eram do dispositivo morto e todo BeginDraw falhava com 887A0005 até
    // reiniciar o Shell (os widgets ficavam com o último desenho, manchado). Refaz no dispositivo novo
    let ger = ui::gpu_geracao();
    if st().content_ger != ger {
        st().content_gfx = None;
        st().content_ger = ger;
    }
    if e.content_ger != ger {
        e.content_surf = None;
        e.content_w = 0;
        e.content_h = 0;
        e.content_ger = ger;
    }
    let r = (|| -> Result<ID2D1DeviceContext> {
        if st().content_gfx.is_none() {
            // do mesmo dispositivo D2D da interface: os ícones já carregados valem aqui
            let dev = unsafe { ui::gpu().ok_or(Error::from(E_FAIL))?.GetDevice()? };
            let ci: ICompositorInterop = comp.cast()?;
            st().content_gfx = Some(unsafe { ci.CreateGraphicsDevice(&dev)? });
        }
        if e.content.is_none() {
            let c = comp.CreateSpriteVisual()?;
            e.root.Children()?.InsertAtTop(&c)?;
            e.content = Some(c);
        }
        let gfx = st().content_gfx.clone().unwrap();
        use comum::windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
        use comum::windows::Foundation::Size;
        if e.content_surf.is_none() {
            let surf = gfx.CreateDrawingSurface(Size { Width: wpx as f32, Height: hpx as f32 }, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
            let b = comp.CreateSurfaceBrushWithSurface(&surf)?;
            b.SetStretch(CompositionStretch::None)?;
            b.SetHorizontalAlignmentRatio(0.0)?;
            b.SetVerticalAlignmentRatio(0.0)?;
            e.content.as_ref().unwrap().SetBrush(&b)?;
            e.content_surf = Some(surf);
            e.content_w = wpx;
            e.content_h = hpx;
        } else if wpx > e.content_w || hpx > e.content_h {
            // só cresce
            e.content_w = e.content_w.max(wpx);
            e.content_h = e.content_h.max(hpx);
            let si: ICompositionDrawingSurfaceInterop = e.content_surf.as_ref().unwrap().cast()?;
            unsafe { si.Resize(SIZE { cx: e.content_w, cy: e.content_h })? };
        }
        e.content.as_ref().unwrap().SetSize(v2(e.content_w as f32, e.content_h as f32))?;
        let si: ICompositionDrawingSurfaceInterop = e.content_surf.as_ref().unwrap().cast()?;
        let mut off = POINT::default();
        let dc: ID2D1DeviceContext = unsafe { si.BeginDraw(None, &mut off)? };
        unsafe {
            dc.SetDpi(96.0 * scale, 96.0 * scale);
            dc.SetTransform(&mat::trans(off.x as f32 / scale, off.y as f32 / scale));
            dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        Ok(dc)
    })();
    match r {
        Ok(dc) => Some(dc),
        Err(x) => {
            let code = x.code().0 as u32;
            if rg::dispositivo_caido(code) {
                // a superfície e o dispositivo dela são jogados fora: o próximo desenho refaz pelo ui::gpu(), que a
                // interface recria quando o EndDraw dela falhar. Anotado uma vez por queda, não a cada quadro
                let anotar = st().content_gfx.is_some();
                st().content_gfx = None;
                e.content_surf = None;
                e.content_w = 0;
                e.content_h = 0;
                if anotar {
                    log!("vidro: conteúdo junto com o dispositivo gráfico caído ({code:08X} {}); refazendo", x.message());
                }
                return None;
            }
            log!("vidro: conteúdo junto indisponível ({:08X} {})", code, x.message());
            None
        }
    }
}
pub fn content_end(h: HWND) {
    let Some(e) = entry(h) else { return };
    if let Some(s) = &e.content_surf {
        if let Ok(si) = s.cast::<ICompositionDrawingSurfaceInterop>() {
            unsafe {
                let _ = si.EndDraw();
            }
        }
    }
}
/// animação: opacidade e escala em volta de (cx, cy) px
pub fn fade(h: HWND, opacity: f32, scale: f32, cx: f32, cy: f32) {
    let Some(e) = entry(h) else { return };
    let _ = e.root.StopAnimation(&HSTRING::from("Opacity"));
    let _ = e.root.StopAnimation(&HSTRING::from("Scale"));
    let _ = e.root.SetOpacity(opacity.clamp(0.0, 1.0));
    let _ = e.root.SetCenterPoint(Vector3 { X: cx, Y: cy, Z: 0.0 });
    let _ = e.root.SetScale(Vector3 { X: scale, Y: scale, Z: 1.0 });
    escala_do_vidro(e, scale, cx, cy);
}
/// the scale of the animation changed: the real glass is drawn again at the new size
fn escala_do_vidro(e: &mut Entry, scale: f32, cx: f32, cy: f32) {
    let nova = if scale == 1.0 { (1.0, 0.0, 0.0) } else { (scale.max(0.02), cx, cy) };
    if e.escala != nova {
        e.escala = nova;
        if e.real && e.has_set {
            rg::redraw(e);
        }
    }
}
fn ms(v: f32) -> TimeSpan {
    TimeSpan { Duration: (v.max(1.0) * 10_000.0) as i64 }
}
/// a mola inteira pela Composição (quadros-chave a cada passo_ms): o DWM toca no ritmo da tela
pub fn fade_anim(h: HWND, cx: f32, cy: f32, escala: &[f32], opac: &[f32], passo_ms: f32) {
    let Some(e) = entry(h) else { return };
    if escala.len() < 2 || opac.len() < 2 {
        return;
    }
    let Some(comp) = st().comp.clone() else { return };
    escala_do_vidro(e, 1.0, 0.0, 0.0); // the DWM plays this one by itself: the glass can't be drawn at each size
    let r = (|| -> Result<()> {
        e.root.SetCenterPoint(Vector3 { X: cx, Y: cy, Z: 0.0 })?;
        let lin = comp.CreateLinearEasingFunction()?;
        let o = comp.CreateScalarKeyFrameAnimation()?;
        let sv = comp.CreateVector3KeyFrameAnimation()?;
        let n = escala.len().min(opac.len());
        for i in 0..n {
            let p = i as f32 / (n - 1) as f32;
            o.InsertKeyFrameWithEasingFunction(p, opac[i].clamp(0.0, 1.0), &lin)?;
            sv.InsertKeyFrameWithEasingFunction(p, Vector3 { X: escala[i], Y: escala[i], Z: 1.0 }, &lin)?;
        }
        let d = ms((n - 1) as f32 * passo_ms);
        o.SetDuration(d)?;
        sv.SetDuration(d)?;
        e.root.StartAnimation(&HSTRING::from("Opacity"), &o)?;
        e.root.StartAnimation(&HSTRING::from("Scale"), &sv)
    })();
    if r.is_err() {
        fade(h, *opac.last().unwrap(), *escala.last().unwrap(), cx, cy);
    }
}
/// some em ms pela Composição (não depende desta thread)
pub fn fade_out_anim(h: HWND, ms_: i32) {
    let Some(e) = entry(h) else { return };
    let Some(comp) = st().comp.clone() else { return };
    let r = (|| -> Result<()> {
        let a = comp.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1.0, 0.0, &comp.CreateCubicBezierEasingFunction(v2(0.3, 0.0), v2(0.6, 1.0))?)?;
        a.SetDuration(ms(ms_ as f32))?;
        e.root.StartAnimation(&HSTRING::from("Opacity"), &a)
    })();
    if r.is_err() {
        let _ = e.root.SetOpacity(0.0);
    }
}
/// O Dock pode usar o mesmo fosco em todas as telas sem desligar o vidro real dos outros painéis.
pub fn dock_frost(h: HWND, on: bool) {
    let Some(e) = entry(h) else { return };
    if e.dock_frost != on {
        e.dock_frost = on;
        e.has_set = false;
    }
}
/// Vidro sem contorno: nem o aro do Liquid Glass, nem o fio de luz, nem o contorno da Composição (a barra de menus
/// de vidro do Mac não tem borda nenhuma; com o aro aparecia uma moldura clara de 1 px em volta da barra)
pub fn sem_aro(h: HWND) {
    let Some(e) = entry(h) else { return };
    if !e.sem_aro {
        e.sem_aro = true;
        e.has_set = false;
    }
}
/// px
pub fn set(h: HWND, w: f32, hgt: f32, radius: f32, tint: Cor) {
    // System 1: nenhum vidro — o painel vira uma caixa branca opaca de canto reto
    let (radius, tint) = if STYLE.get().system1 { (0.0, col(1.0, 1.0, 1.0, 1.0)) } else { (radius, tint) };
    let Some(e) = entry(h) else { return };
    atualiza_sem_transp(e);
    let same_tint = e.tint_in.r == tint.r && e.tint_in.g == tint.g && e.tint_in.b == tint.b && e.tint_in.a == tint.a;
    if e.has_set && e.w == w && e.h == hgt && e.radius == radius && same_tint && e.pieces.is_empty() {
        // abriu noutro monitor: o material (vidro real / fosco) troca já neste quadro
        if rg::trocou_monitor(e) {
            let _ = apply(e);
            return;
        }
        // vidro real: redesenha sempre com o fundo atual (o seletor do Alt+Tab reabre no mesmo lugar)
        if e.real {
            rg::redraw_se_mudou(e);
        }
        return;
    }
    e.pieces.clear();
    let size_only = e.has_set && same_tint && e.radius == radius;
    e.w = w;
    e.h = hgt;
    e.radius = radius;
    e.tint_in = tint;
    e.has_set = true;
    if size_only && !liquid() {
        let _ = e.geo.SetSize(v2(w, hgt)); // caminho rápido (Dock ampliando, Spotlight animando)
        return;
    }
    let _ = apply(e);
}
/// Os dois tipos de menu recebem o fundo antes de aparecer. Não troca de material no meio da abertura.
pub fn set_menu(h: HWND, w: f32, hgt: f32, pieces: &[Piece], tint: Cor, min_frost: f32) {
    if liquid() && real() && !rg::prepare_menu(h) {
        if let Some(e) = entry(h) {
            e.menu_frost = true;
        }
    }
    set_pieces(h, w, hgt, pieces, tint, min_frost);
}
/// Issue #335: uma janela de vidro que fica (a Ilha) e abre de novo: na abertura, se o fundo do vidro real ainda não foi
/// montado (o modo jogo reinicia a captura), fica o fosco em vez de um painel vazio; quando o fundo fica pronto, troca
/// para o vidro real. `abrindo`: o primeiro quadro desta abertura.
pub fn set_pieces_abrindo(h: HWND, w: f32, hgt: f32, pieces: &[Piece], tint: Cor, min_frost: f32, abrindo: bool) {
    if let Some(e) = entry(h) {
        if abrindo {
            let antes = e.menu_frost;
            // já montado (o caso comum): nada a esperar; senão monta agora e, se não deu, fica o fosco
            e.menu_frost = liquid() && real() && !rg::pronto(h) && !rg::prepare_menu(h);
            if antes != e.menu_frost {
                e.has_set = false; // material novo: monta de novo
            }
        } else if e.menu_frost && rg::pronto(h) {
            e.menu_frost = false;
            e.has_set = false;
        }
    }
    set_pieces(h, w, hgt, pieces, tint, min_frost);
}
/// Os alertas (alertas.rs): o 1º quadro nunca espera a montagem do vidro real nem sai vazio. `abrindo`: sem o fundo
/// montado atrás do alerta, fica o fosco com a tinta do piso (Piece::piso), já opaco; `montar`: o quadro seguinte monta
/// o fundo e troca para o vidro real (ou continua no fosco, se a montagem não der).
#[allow(clippy::too_many_arguments)]
pub fn set_pieces_alerta(h: HWND, w: f32, hgt: f32, pieces: &[Piece], tint: Cor, min_frost: f32, abrindo: bool, montar: bool) {
    if let Some(e) = entry(h) {
        let antes = e.menu_frost;
        if abrindo {
            e.menu_frost = liquid() && real() && !rg::pronto(h);
        } else if e.menu_frost && (rg::pronto(h) || (montar && rg::prepare_menu(h))) {
            e.menu_frost = false;
        }
        if antes != e.menu_frost {
            e.has_set = false; // material novo: monta de novo
        }
    }
    set_pieces(h, w, hgt, pieces, tint, min_frost);
}
/// Central de Notificações: sem peças, set_pieces desenharia vidro na janela
/// inteira. Na rolagem, só as peças mudam, sem remontar o material a cada quadro.
pub fn set_scrolling_pieces(h: HWND, w: f32, hgt: f32, pieces: &[Piece], tint: Cor, min_frost: f32) {
    let Some(e) = entry(h) else { return };
    let _ = e.root.SetIsVisible(!pieces.is_empty());
    if pieces.is_empty() {
        return;
    }
    if e.has_set && e.real && !e.pieces.is_empty() && e.w == w && e.h == hgt
        && e.piece_tint == tint && e.piece_frost == min_frost && !rg::trocou_monitor(e)
        && (e.pieces.len() != pieces.len() || e.pieces.iter().zip(pieces).any(|(a, b)| a.r != b.r || a.radius != b.radius))
    {
        e.pieces.clear();
        e.pieces.extend_from_slice(pieces);
        rg::redraw(e);
        return;
    }
    set_pieces(h, w, hgt, pieces, tint, min_frost);
}
/// várias peças de vidro soltas numa janela só (módulos da Central): cada uma com a tinta; o contorno é de quem desenha
pub fn set_pieces(h: HWND, w: f32, hgt: f32, pieces: &[Piece], tint: Cor, min_frost: f32) {
    // System 1: as peças de vidro viram caixas brancas opacas de canto reto
    let retas: Vec<Piece>;
    let (pieces, tint) = if STYLE.get().system1 {
        retas = pieces.iter().map(|p| Piece { radius: 0.0, goo: false, cap_r: 0.0, circ: Vec::new(), camadas: Vec::new(), ..p.clone() }).collect();
        (&retas[..], col(1.0, 1.0, 1.0, 1.0))
    } else {
        (pieces, tint)
    };
    let Some(e) = entry(h) else { return };
    atualiza_sem_transp(e);
    let same = e.has_set
        && e.w == w
        && e.h == hgt
        && e.pieces.len() == pieces.len()
        && e.piece_tint.r == tint.r
        && e.piece_tint.a == tint.a
        && e.pieces.iter().zip(pieces).all(|(a, b)| a.r.left == b.r.left && a.r.top == b.r.top && a.r.right == b.r.right && a.r.bottom == b.r.bottom && a.radius == b.radius && a.goo == b.goo && a.broken == b.broken && a.circ.len() == b.circ.len());
    // a gota do Spotlight: o retângulo da peça fica parado (a janela toda) enquanto a ponta da cápsula e os círculos
    // andam dentro dele. Antes isso contava como "igual" e o vidro ficava parado por trás, com a cápsula ainda comprida
    // (o rastro escuro) e pulando quando outra coisa redesenhava: a abertura dos quatro botões parecia engasgada
    let forma_igual = |a: &Piece, b: &Piece| {
        let rr = |x: &RectF, y: &RectF| x.left == y.left && x.top == y.top && x.right == y.right && x.bottom == y.bottom;
        rr(&a.cap, &b.cap)
            && a.cap_r == b.cap_r
            && a.piso == b.piso
            && a.camadas == b.camadas
            && a.circ.iter().zip(&b.circ).all(|(x, y)| x.point.x == y.point.x && x.point.y == y.point.y && x.radiusX == y.radiusX && x.radiusY == y.radiusY)
    };
    if same && !e.pieces.iter().zip(pieces).all(|(a, b)| forma_igual(a, b)) {
        e.pieces = pieces.to_vec();
        if e.real {
            rg::redraw(e);
        } else {
            let _ = apply(e);
        }
        return;
    }
    if same {
        // as mesmas peças, mas a janela abriu noutro monitor (Spotlight pelo Win no 2º monitor): troca o material já
        // neste quadro, sem esperar o tique de 250 ms do vidro real
        if rg::trocou_monitor(e) {
            let _ = apply(e);
            return;
        }
        if e.real {
            rg::redraw_se_mudou(e); // o Central, o Spotlight e a Ilha chamam a cada quadro da animação
        }
        return;
    }
    // só o tamanho da janela mudou (o Dock ampliando com o vidro do rust-glass, a cada quadro): a superfície cresce e
    // o vidro é redesenhado neste quadro, sem refazer o material inteiro (apply ligava e desligava reflexo, contorno,
    // peças foscas e o pincel do fundo a cada quadro)
    let so_tamanho = e.has_set
        && e.real
        && e.pieces.len() == pieces.len()
        && e.piece_tint.r == tint.r
        && e.piece_tint.a == tint.a
        && e.piece_frost == min_frost
        && pieces.iter().all(|p| !p.camadas.is_empty())
        && !rg::trocou_monitor(e);
    if so_tamanho {
        TROCAS_TAMANHO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        e.w = w;
        e.h = hgt;
        e.pieces = pieces.to_vec();
        let _ = e.geo.SetSize(v2(w, hgt));
        rg::use_(e, true);
        return;
    }
    APLICADOS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    e.w = w;
    e.h = hgt;
    e.radius = 0.0;
    e.tint_in = col(0.0, 0.0, 0.0, 0.0);
    e.has_set = true;
    e.pieces = pieces.to_vec();
    e.piece_tint = tint;
    e.piece_frost = min_frost;
    let _ = apply(e);
}
/// diagnóstico (o resumo de 10 s do vidro real): material refeito inteiro / só o tamanho trocado
pub static APLICADOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static TROCAS_TAMANHO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// o vidro pela GPU (shader do Direct3D 11) está desenhando agora (ligado e sem falha)
pub fn vidro_gpu() -> bool {
    rg::gpu::ligado()
}
/// lentes de vidro por cima da peça da janela (só com o vidro pela GPU: sem ele a lista fica guardada e não aparece).
/// O Dock chama a cada quadro com os ícones de vidro; redesenha só se mudou
pub fn set_lentes(h: HWND, lentes: &[(RectF, f32)]) {
    let Some(e) = entry(h) else { return };
    let igual = e.lentes.len() == lentes.len() && e.lentes.iter().zip(lentes).all(|(a, b)| a.0.left == b.0.left && a.0.top == b.0.top && a.0.right == b.0.right && a.0.bottom == b.0.bottom && a.1 == b.1);
    if igual {
        return;
    }
    e.lentes = lentes.to_vec();
    if e.real && e.has_set && rg::gpu::ligado() {
        rg::redraw(e);
    }
}
/// says which part of the window the next pieces use (None = the whole window); call it before `set_pieces`
pub fn set_usada(h: HWND, r: Option<RECT>) {
    if let Some(e) = entry(h) {
        e.usada = r;
    }
}
/// avisa (PostMessage(to, msg)) quando o que foi desenhado no vidro já chegou à tela (commit do compositor)
pub fn after_commit(to: HWND, msg: u32) {
    if let Some(comp) = st().comp.clone() {
        if let Ok(op) = comp.RequestCommitAsync() {
            let t = to.0 as isize;
            let _ = op.SetCompleted(&comum::windows::Foundation::AsyncActionCompletedHandler::new(move |_, _| {
                unsafe {
                    let _ = PostMessageW(HWND(t as *mut std::ffi::c_void), msg, WPARAM(0), LPARAM(0));
                }
                Ok(())
            }));
            return;
        }
    }
    unsafe {
        let _ = PostMessageW(to, msg, WPARAM(0), LPARAM(0));
    }
}
/// Captura de Tela do projeto: mostrar as peças só durante a foto (o fosco sempre aparece)
pub fn capture_visible(_show: bool) {}
// ---------------------------------------------------------------------------
// modo foto: o vidro desenhado no bitmap da foto (papel de parede desfocado + vibrância + tinta)
static FOTO_FUNDO: Global<Option<ID2D1Image>> = Global::new(None);
/// o papel de parede da foto (desfocado e saturado como o fosco do vidro), na escala da tela da foto
pub fn foto_fundo(dc: &ID2D1DeviceContext, papel: &ID2D1Bitmap) {
    unsafe {
        let r = (|| -> Result<ID2D1Image> {
            let blur = dc.CreateEffect(&CLSID_D2D1GaussianBlur)?;
            blur.SetInput(0, papel, true);
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(FROST * 2.0).to_le_bytes())?;
            blur.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &(D2D1_BORDER_MODE_HARD.0 as u32).to_le_bytes())?;
            let sat = dc.CreateEffect(&CLSID_D2D1Saturation)?;
            sat.SetInput(0, &blur.GetOutput()?, true);
            sat.SetValue(D2D1_SATURATION_PROP_SATURATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &VIBRANCE.to_le_bytes())?;
            sat.GetOutput()
        })();
        *FOTO_FUNDO.get() = r.ok();
    }
}
/// desenha o vidro de uma peça (coordenadas DIP da janela, com a transformação já posta pelo ui::gpu_begin)
pub unsafe fn foto_vidro(dc: &ID2D1DeviceContext, r: RectF, radius: f32, tint: Cor) {
    if STYLE.get().system1 {
        fill_tint(dc, r, 0.0, col(1.0, 1.0, 1.0, 1.0)); // System 1: caixa branca opaca, sem vidro
        return;
    }
    let Some(img) = FOTO_FUNDO.get().clone() else {
        fill_tint(dc, r, radius, tint);
        return;
    };
    let mut t = Default::default();
    dc.GetTransform(&mut t);
    if let Ok(g) = ui::d2d().CreateRoundedRectangleGeometry(&comum::rr(r, radius, radius)) {
        let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(g.into())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
        dc.PushLayer(&lp, None);
        drop(std::mem::ManuallyDrop::into_inner(lp.geometricMask)); // o D2D guarda a própria referência
        dc.SetTransform(&mat::ident()); // o fundo está em px da tela da foto
        dc.DrawImage(&img, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
        dc.SetTransform(&t);
        dc.PopLayer();
    }
    fill_tint(dc, r, radius, tint);
}
/// a foto de um painel com Piece::piso (alertas, Executar, Cores/Fontes): a tinta não desce abaixo da do painel, como
/// ao vivo
pub unsafe fn foto_vidro_piso(dc: &ID2D1DeviceContext, r: RectF, radius: f32, tint: Cor) {
    PISO_FOTO.with(|p| p.set(tint.a));
    foto_vidro(dc, r, radius, tint);
    PISO_FOTO.with(|p| p.set(0.0));
}
thread_local! {
    static PISO_FOTO: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}
unsafe fn fill_tint(dc: &ID2D1DeviceContext, r: RectF, radius: f32, tint: Cor) {
    let mut t = adjust_tint(tint);
    t.a = t.a.max(PISO_FOTO.with(|p| p.get()));
    if let Ok(b) = dc.CreateSolidColorBrush(&t, None) {
        dc.FillRoundedRectangle(&comum::rr(r, radius, radius), &b);
    }
}
/// o compositor do vidro (o mesmo das peças da Central e das notificações), criado na primeira vez (nunca na foto)
pub fn compositor() -> Option<Compositor> {
    if ui::em_foto() {
        return None;
    }
    let s = st();
    if s.comp.is_none() {
        let o = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
        s.dq = unsafe { CreateDispatcherQueueController(o).ok() };
        s.comp = Compositor::new().ok();
    }
    s.comp.clone()
}
/// um pincel novo com o fosco do Shell (desfoque + vibrância sobre o que está atrás)
pub fn frost() -> Option<CompositionBrush> {
    make_frost().ok()
}
/// desfoque gaussiano suave sobre o fundo (véu da Central de Controle e da Central de Notificações)
pub fn soft_blur(sigma: f32) -> Option<CompositionBrush> {
    if current().reduce || SEM_TRANSP.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let comp = compositor()?;
    let r = (|| -> Result<CompositionBrush> {
        let src: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&HSTRING::from("fundo"))?.cast()?;
        let fx = blur_fx_sigma(src, sigma.max(1.0))?;
        let fac = comp.CreateEffectFactory(&fx)?;
        let b = fac.CreateBrush()?;
        b.SetSourceParameter(&HSTRING::from("fundo"), &comp.CreateHostBackdropBrush()?)?;
        b.cast()
    })();
    r.or_else(|_| comp.CreateHostBackdropBrush()?.cast()).ok()
}

#[cfg(test)]
mod backdrop_cache_tests {
    use super::*;

    #[test]
    fn glass_cache_key_changes_with_workspace_position_or_style() {
        let base_style = Style {
            liquid: true,
            tinted: false,
            refraction: 0.6,
            reduce: false,
            tint_k: 0.5,
            real: true,
            gpu: true,
            ..Default::default()
        };
        let k1 = GlassCacheKey {
            papel_key: 111,
            x: 20,
            y: 40,
            w: 300,
            h: 200,
            rad_q: 88,
            tint_rgba: pack_cor(col(0.2, 0.3, 0.4, 0.5)),
            style_sig: style_sig_for(base_style, true, 1),
            lentes_hash: hash_lentes(&[(rf(1.0, 2.0, 49.0, 50.0), 10.0)]),
        };
        let k2 = GlassCacheKey { papel_key: 222, ..k1 };
        let k3 = GlassCacheKey { x: 24, ..k1 };
        let k4 = GlassCacheKey {
            lentes_hash: hash_lentes(&[(rf(1.0, 2.0, 52.0, 50.0), 10.0)]),
            ..k1
        };
        assert_ne!(k1, k2);
        assert_ne!(k1, k3);
        assert_ne!(k1, k4);

        let mut lru = Vec::new();
        glass_cache_lru_insert(&mut lru, k1, 10u32, 2);
        glass_cache_lru_insert(&mut lru, k2, 20u32, 2);
        assert_eq!(glass_cache_lru_get(&mut lru, k1), Some(10u32));
        glass_cache_lru_insert(&mut lru, k3, 30u32, 2);
        assert!(glass_cache_lru_get(&mut lru, k2).is_none());
        assert_eq!(glass_cache_lru_get(&mut lru, k1), Some(10u32));
        assert_eq!(glass_cache_lru_get(&mut lru, k3), Some(30u32));
    }
}

include!("backdrop_rg.rs");
