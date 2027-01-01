//! Finder (porte em Rust de src\finder): o navegador de arquivos no visual do macOS (Sequoia, Tahoe, Golden Gate e
//! Leopard). Ícones, lista, colunas, galeria e Cover Flow; barra lateral com favoritos, discos e etiquetas; busca;
//! abas; Quick Look; Obter Informações; arrastar e soltar; Lixeira; janela de Abrir/Salvar (--escolher).
//!
//! Diferenças deste teste (como nos outros apps): HwndRenderTarget em vez de Direct2D+DirectComposition (sem o vidro,
//! o desfoque e a sombra do Tahoe), menus do próprio Windows e a reserva escondida (--reserva: um Finder pronto e
//! escondido, mantido pelo Shell, que recebe o pedido por WM_COPYDATA e aparece na hora). Os modos nativo (MacFinder.dll)
//! e embutido (MacDialogo.dll) do C++ ficaram com a barra nativa, abandonada (não entram no build).
//!
//!   WacOSFinder.exe [pasta|arquivo] [--lista|--colunas|--galeria] [--grupos] [--opcoes] [--info] [--aba <pasta>]
//!                   [--selecionar <caminho>: a pasta de cima com o item selecionado; a janela que já mostra a pasta é reusada]
//!                   [--new-instance] [--ql <arquivo>] [--buscar <texto>] [--buscar-aqui <texto>] [--spotlight] [--etiqueta <n>]
//!                   [--escolher abrir|salvar|pasta --tipos "Texto|*.txt||Todos|*.*" --nome x --resultado arq --pai hwnd]
//!                   [--marcar <arquivo> <cor>] [--padrao on|off|status [--quieto]] [--info-admin <caminho> x y]
//!   foto (sem abrir janela e sem gravar nada da pessoa):
//!                   --foto=<saida.png> [--tema=sequoia|tahoe|golden|leopard] [--escuro] [--tamanho=1060x680]
//!                   [--ql <arquivo>] [--info-foto=<caminho>] [--ir=<texto>] [--selecionar=<nome>] [os outros acima]
#![windows_subsystem = "windows"]
#![allow(dead_code)]

use comum::abrircom; // Escolha compartilhada com as pilhas do Dock (issue #478)
mod acoes;
mod archive_browser;
mod base;
mod busca;
mod conflito; // GitLab #6: o alerta de nome repetido do Finder
mod cover;
mod desenho;
mod drop;
mod escolher;
mod estado;
mod nuvem;
mod fileops;
mod everything;
mod graficos;
mod info;
mod lateral;
mod listing;
mod media;
mod opcoes;
mod padrao;
mod painel;
mod pasta;
mod pastacor;
mod personalizar; // Personalizar Pasta… em painel, como no macOS 26/27
mod power;
mod quicklook;
mod rodape;
mod search;
mod shellmenu;
mod tags;
mod thumbs;
mod vistas;
mod watch;
mod zipar; // GitLab #11: Comprimir/Expandir sem o tar.exe
mod zip_vfs;

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::SystemServices::{MK_CONTROL, MK_LBUTTON, MK_SHIFT};
use comum::windows::Win32::System::Threading::AttachThreadInput;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::Ole::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::GetCurrentThreadId;
use comum::windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use base::*;
use desenho::*;
use estado::*;
use pasta::*;

/// (faltam no windows 0.58)
pub const CMIC_MASK_UNICODE: u32 = 0x4000;
pub const CMIC_MASK_FLAG_NO_UI: u32 = 0x400;
pub const T_CARET: usize = 1;
pub const T_SEARCH: usize = 2;
pub const T_SCROLLBAR: usize = 3;
pub const T_RELOAD: usize = 4;
pub const T_REWATCH: usize = 14;
pub const T_AUTOSCROLL: usize = 5;
pub const T_QL: usize = 6;
pub const T_SLOWRENAME: usize = 7;
pub const T_MEDIA: usize = 8;
pub const T_WARMUP: usize = 9;
pub const T_TAHOE: usize = 10;
pub const T_DRIVES: usize = 11;
pub const T_FRENTE: usize = 12;
pub const T_ZIP: usize = 13; // redesenha o progresso do Comprimir/Expandir
pub const WM_APP_THUMB: u32 = WM_APP + 1;
pub const WM_APP_CHANGE: u32 = WM_APP + 2;
pub const WM_APP_SEARCH: u32 = WM_APP + 3;
pub const WM_APP_TAGS: u32 = WM_APP + 4;
pub const WM_APP_MEDIA: u32 = WM_APP + 5;
pub const WM_APP_WARMUP: u32 = WM_APP + 6;
pub const WM_APP_INFO: u32 = WM_APP + 7;
const WM_RELEASE_RESERVE: u32 = WM_APP + 8;
pub const WM_APP_LIST: u32 = WM_APP + 9;
pub const WM_APP_WATCH: u32 = WM_APP + 10;
pub const WM_APP_TAGVIEW: u32 = WM_APP + 11;
pub const WM_APP_SIDEBAR: u32 = WM_APP + 12;
pub const WM_APP_CHILD: u32 = WM_APP + 13;
pub const WM_APP_DRIVE: u32 = WM_APP + 14;
pub const WM_APP_WATCH_PIDL: u32 = WM_APP + 15;

// ---------------------------------------------------------------------------
// tema (ajustes.txt, como o tahoe.cpp): Liquid Glass, Golden Gate, Leopard, cor das pastas e de destaque
#[derive(Clone, Default)]
struct Tema {
    liquid: bool,
    golden: bool,
    leopard: bool,
    /// System 1 (system1=1 sem liquid_glass): o Finder de 1984 em 1 bit
    system1: bool,
    folder: i32,
    accent: String,
    lido: u32,
}
static TEMA: Global<Option<Tema>> = Global::new(None);
static FOTO: AtomicBool = AtomicBool::new(false);
static FOTO_ESCURO: AtomicBool = AtomicBool::new(false);
static FOTO_EXEMPLO: AtomicBool = AtomicBool::new(false);
fn ler_tema(m: &BTreeMap<String, String>) -> Tema {
    let v = |k: &str| m.get(k).map(String::as_str).unwrap_or("");
    let liquid = v("liquid_glass") == "1";
    let system1 = !liquid && v("system1") == "1";
    Tema { liquid, golden: liquid && v("golden_gate") == "1", leopard: !liquid && !system1 && v("leopard") == "1", system1, folder: v("cor_pastas").parse().unwrap_or(-1), accent: v("destaque").to_string(), lido: unsafe { GetTickCount() } }
}
fn tema() -> &'static Tema {
    let t = TEMA.get();
    if t.is_none() || (!modo_foto() && unsafe { GetTickCount() }.wrapping_sub(t.as_ref().unwrap().lido) > 1000) {
        *t = Some(ler_tema(&ajustes::ler_padrao()));
    }
    t.as_ref().unwrap()
}
pub fn modo_foto() -> bool {
    FOTO.load(Ordering::Relaxed)
}
/// foto --exemplo: a barra lateral sem nada da pessoa (sem a pasta pessoal, discos, nuvens e rede), para prints públicos
pub fn foto_exemplo() -> bool {
    modo_foto() && FOTO_EXEMPLO.load(Ordering::Relaxed)
}
pub fn foto_escuro() -> Option<bool> {
    modo_foto().then(|| FOTO_ESCURO.load(Ordering::Relaxed))
}
pub fn liquid_on() -> bool {
    tema().liquid
}
pub fn golden() -> bool {
    s().tahoe && tema().golden
}
/// Ajustes > Aparência > Reduzir transparência: o vidro fica opaco
pub fn reduzir_transparencia() -> bool {
    comum::ajustes::setting("reduzir_transparencia", "0") == "1"
}
pub fn leopard_theme() -> bool {
    tema().leopard
}
/// System 1: branco e preto, a faixa listrada do título com a caixa de fechar, texto sem suavização
pub fn system1_theme() -> bool {
    tema().system1
}
/// Aparência > Cor das pastas (-1 = automática); só no Tahoe
pub fn folder_color() -> i32 {
    if tema().liquid {
        tema().folder
    } else {
        -1
    }
}
/// cor de destaque escolhida nos Ajustes; no escuro um tom mais claro
pub fn accent(dark: bool) -> Cor {
    if tema().system1 {
        return col(0.0, 0.0, 0.0, 1.0); // System 1: preto (ícones da lateral, seleção)
    }
    const COLS: [(&str, u32); 9] = [("azul", 0x007AFF), ("roxo", 0x953D96), ("rosa", 0xF74F9E), ("vermelho", 0xE0383E), ("laranja", 0xF7821B), ("amarelo", 0xFCB827), ("verde", 0x62BA46), ("grafite", 0x8C8C8C), ("lavanda", 0x98A8D9)];
    let c = COLS.iter().find(|(n, _)| *n == tema().accent).map(|x| x.1).unwrap_or(0x007AFF);
    let (mut r, mut g, mut b) = (((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0);
    if dark {
        r += (1.0 - r) * 0.22;
        g += (1.0 - g) * 0.22;
        b += (1.0 - b) * 0.22;
    }
    col(r, g, b, 1.0)
}
pub fn rgb_u32(c: u32) -> Cor {
    col(((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0)
}
thread_local! {
    /// quando a pasta aberta mudou (now_ms): o conteúdo entra numa mola
    static NAV_EM: std::cell::Cell<f64> = const { std::cell::Cell::new(-1e9) };
}
/// "Animações líquidas": quanto a entrada da pasta aberta já andou (0 → 1, a mola do popup); 1 desligado ou parado
pub fn entrada_pasta_e() -> f32 {
    let t = ((now_ms() - NAV_EM.with(|n| n.get())) / 1000.0) as f32;
    if !comum::liquido::em_tudo() || comum::liquido::reduzir_movimento() || !(0.0..0.9).contains(&t) {
        return 1.0;
    }
    invalidate();
    comum::liquido_mola(t, 0.36, 0.80)
}
/// a pasta mudou (abriu, voltou): "Animações líquidas" faz o conteúdo entrar
pub fn pasta_abriu() {
    NAV_EM.with(|n| n.set(now_ms()));
}
/// "Animações líquidas": o conteúdo da pasta aberta entra crescendo de 97 % na mola do popup do rust-glass (0,36 /
/// 0,80), com a opacidade subindo; desligado, aparece como antes
unsafe fn entrada_pasta(rt: &ID2D1RenderTarget, sw: f32, w_: f32, h: f32, f: &mut dyn FnMut()) {
    let t = ((now_ms() - NAV_EM.with(|n| n.get())) / 1000.0) as f32;
    if !comum::liquido::em_tudo() || comum::liquido::reduzir_movimento() || !(0.0..0.9).contains(&t) {
        f();
        return;
    }
    let e = comum::liquido_mola(t, 0.36, 0.80);
    let k = 0.97 + 0.03 * e;
    let mut old = Default::default();
    rt.GetTransform(&mut old);
    let (cx, cy) = ((sw + w_) / 2.0, h / 2.0);
    rt.SetTransform(&mat::mul(&mat::scale(k, k, cx, cy), &old));
    let op = comum::liquido::popup_presence(comum::liquido_mola(t, 0.30, 1.0));
    let lp = D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
    rt.PushLayer(&lp, None);
    f();
    rt.PopLayer();
    rt.SetTransform(&old);
    invalidate(); // o próximo quadro
}
pub fn now_ms() -> f64 {
    static T0: Global<Option<std::time::Instant>> = Global::new(None);
    T0.get().get_or_insert_with(std::time::Instant::now).elapsed().as_secs_f64() * 1000.0
}
// ---------------------------------------------------------------------------
// janela
pub fn invalidate() {
    if !modo_foto() && s_pronto() && !s().hwnd.0.is_null() {
        unsafe {
            let _ = InvalidateRect(s().hwnd, None, false);
        }
    }
}
pub fn set_timer(id: usize, ms: u32) {
    if !modo_foto() && !s().hwnd.0.is_null() {
        unsafe {
            SetTimer(s().hwnd, id, ms, None);
        }
    }
}
pub fn kill_timer(id: usize) {
    if !s().hwnd.0.is_null() {
        unsafe {
            let _ = KillTimer(s().hwnd, id);
        }
    }
}
pub fn set_title() {
    if s().hwnd.0.is_null() {
        return;
    }
    let t = wz(&current_title());
    unsafe {
        let _ = SetWindowTextW(s().hwnd, pc(&t));
    }
}
/// imagem pronta para a chave: Some(Some(bmp)); ainda não chegou: None
pub fn image_for(key: &str) -> Option<Option<ID2D1Bitmap>> {
    s().images.get(key).map(Some)
}
/// modo foto: as miniaturas são feitas na hora e entram no próximo desenho
static FOTO_THUMBS: Global<Vec<thumbs::Resultado>> = Global::new(Vec::new());
pub fn request_thumb(path: &str, key: &str, px: i32, priority: bool) {
    let st = s();
    if let Some(requests) = &mut st.thumb_frame {
        requests.push(thumbs::Request { gen: st.gen, path: path.into(), key: key.into(), px, priority, cached: true });
        return;
    }
    if !st.requested.insert(key.into()) {
        return;
    }
    if modo_foto() {
        if let Some(r) = thumbs::render(s().gen, path, key, px) {
            FOTO_THUMBS.get().push(r);
        }
        return;
    }
    thumbs::request(s().gen, path, key, px);
}
fn take_thumb(rt: &ID2D1RenderTarget, r: thumbs::Resultado) {
    if r.gen != s().gen {
        return;
    }
    let bytes = r.bgra.len();
    let bounded = s().thumbnail_cache && !modo_foto();
    if bounded && !thumbs::GpuCache::fits(bytes) {
        s().kinds.insert(r.key, thumbs::Kind::Document);
        return;
    }
    if r.kind != thumbs::Kind::Image {
        s().kinds.insert(r.key.clone(), r.kind);
        if r.kind != thumbs::Kind::Associated { return; }
    }
    if let Some(b) = unsafe { bitmap_bgra(rt, r.w, r.h, &r.bgra) } {
        if !modo_foto() && !s().images.contains_key(&r.key) {
            s().img_born.insert(r.key.clone(), now_ms()); // primeira vez: entra com fade
        }
        if bounded {
            s().images.remove(&r.key);
            for key in s().images.evict_to_fit(bytes) {
                s().img_born.remove(&key);
                s().kinds.remove(&key);
                s().requested.remove(&key);
            }
        }
        s().images.insert(r.key, b, bytes);
    } else if bounded {
        s().kinds.insert(r.key, thumbs::Kind::Document);
    }
}

pub fn reset_thumbnails() {
    s().gen = s().gen.wrapping_add(1);
    thumbs::set_generation(s().gen);
    s().thumb_frame = None;
    pasta::release_images();
}
/// recorte arredondado (camada); false se não deu
pub unsafe fn push_round_clip(rt: &ID2D1RenderTarget, r: RectF, rad: f32) -> bool {
    let Ok(g) = app2d::d2d().CreateRoundedRectangleGeometry(&rr(r, rad, rad)) else { return false };
    let lp = D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(g.into())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
    rt.PushLayer(&lp, None);
    drop(std::mem::ManuallyDrop::into_inner(lp.geometricMask));
    true
}
// ---------------------------------------------------------------------------
// fontes
fn format(fam: &str, size: f32, weight: DWRITE_FONT_WEIGHT, align: DWRITE_TEXT_ALIGNMENT, para: DWRITE_PARAGRAPH_ALIGNMENT, wrap: bool) -> IDWriteTextFormat {
    let tf = cjk::format(app2d::dw(), fam, weight, DWRITE_FONT_STYLE_NORMAL, size, "pt-br").or_else(|| cjk::format(app2d::dw(), "Segoe UI", weight, DWRITE_FONT_STYLE_NORMAL, size, "pt-br")).expect("fonte");
    unsafe {
        let _ = comum::cjk::alinhar(&tf, align);
        let _ = tf.SetParagraphAlignment(para);
        let _ = comum::cjk::quebrar(&tf, if wrap { DWRITE_WORD_WRAPPING_EMERGENCY_BREAK } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        if let Ok(el) = app2d::dw().CreateEllipsisTrimmingSign(&tf) {
            let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = tf.SetTrimming(&t, &el);
        }
    }
    tf
}
fn pick_family(names: &[&str]) -> String {
    names.iter().find(|n| app2d::has_font(n)).map(|n| n.to_string()).unwrap_or("Segoe UI".into())
}
fn create_formats() -> (Fonts, String, String, DWRITE_FONT_WEIGHT) {
    // a SF Pro só se estiver instalada (a licença da Apple não deixa distribuí-la); sem ela, a Inter
    // issue #283: no tema Mac OS X (Leopard), Lucida (Grande no Mac; a Lucida Sans Unicode do Windows)
    // System 1: a fonte do tema em negrito em tudo (comum::tema::FONTE_SYSTEM1)
    let s1 = comum::semaforo::system1();
    let primeira = if s1 { comum::tema::FONTE_SYSTEM1 } else if comum::semaforo::leopard() { "Lucida Sans Unicode" } else { "SF Pro Text" };
    let ui = pick_family(&[primeira, "SF Pro Text", "Inter", "Segoe UI Variable Text", "Segoe UI"]);
    let body = if s1 { DWRITE_FONT_WEIGHT_BOLD } else if ui == "SF Pro Text" { DWRITE_FONT_WEIGHT_NORMAL } else { DWRITE_FONT_WEIGHT_MEDIUM };
    let icons = pick_family(&["Segoe Fluent Icons", "Segoe MDL2 Assets"]);
    let mono = pick_family(&["SF Mono", "Cascadia Mono", "Consolas"]);
    let (l, c, r) = (DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING);
    let (n, m) = (DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let sb = DWRITE_FONT_WEIGHT_SEMI_BOLD;
    let nw = DWRITE_FONT_WEIGHT_NORMAL;
    let f = |sz, wt, a, p, wr| format(&ui, sz, wt, a, p, wr);
    let none = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_NONE, delimiter: 0, delimiterCount: 0 };
    let search = f(13.0, nw, l, m, false);
    let rename = f(12.0, nw, l, m, false);
    let go_field = f(17.0, nw, l, m, false);
    unsafe {
        // campos de texto rolam; sem reticências
        for t in [&search, &rename, &go_field] {
            let _ = t.SetTrimming(&none, None);
        }
    }
    let fonts = Fonts {
        glyph: format(&icons, 14.0, nw, c, m, false),
        side_glyph: format(&icons, 18.0, nw, c, m, false),
        side: f(13.0, body, l, m, false),
        side_hdr: f(11.0, sb, l, n, false),
        title: f(15.0, sb, l, m, false),
        status: f(11.0, nw, c, m, false),
        search,
        label: f(12.0, body, c, n, true),
        row: f(13.0, body, l, m, false),
        row_r: f(13.0, body, r, m, false),
        header: f(11.5, sb, l, m, false),
        header_l: f(11.5, nw, l, m, false),
        header_r: f(11.5, nw, r, m, false),
        group: f(12.0, sb, l, n, false),
        preview_name: f(14.0, sb, c, n, true),
        preview_info: f(11.5, nw, c, m, false),
        path: f(11.5, nw, l, m, false),
        rename,
        leo_header: format("Lucida Grande", 11.0, nw, l, m, false),
        leo_ql_title: f(12.0, DWRITE_FONT_WEIGHT_BOLD, c, m, false),
        leo_ql_info: f(11.0, nw, c, m, false),
        gg_ql_title: f(13.0, DWRITE_FONT_WEIGHT_BOLD, l, m, false),
        cf_name: f(12.0, DWRITE_FONT_WEIGHT_BOLD, c, m, false),
        cf_kind: f(11.0, nw, c, m, false),
        mono: format(&mono, 12.0, nw, l, n, false),
        ql_title: f(13.0, sb, c, m, false),
        ql_button: f(12.0, nw, c, m, false),
        ql_glyph: format(&icons, 15.0, nw, c, m, false),
        ql_time: f(11.0, nw, c, m, false),
        ql_artist: f(13.0, nw, c, m, false),
        go_field,
        go_row: f(15.0, nw, l, m, false),
        go_row_b: f(15.0, DWRITE_FONT_WEIGHT_BOLD, l, m, false),
        go_head: f(13.0, sb, l, m, false),
    };
    (fonts, ui, icons, body)
}
/// corpo do texto (nomes nos ícones, lista e colunas) no tamanho escolhido nas Opções
pub fn make_body_formats() {
    let (ui, wt) = (s().ui_family.clone(), s().body_weight);
    s().f.label = format(&ui, s().label_size, wt, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, true);
    s().f.row = format(&ui, s().row_text_size, wt, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    s().f.row_r = format(&ui, s().row_text_size, wt, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, false);
    invalidate();
}
// ---------------------------------------------------------------------------
// tema da janela
fn apply_window_theme() {
    let tahoe = s().tahoe;
    if s().tahoe_lay != tahoe {
        // medidas do tema (Sequoia: vídeo do Sequoia; Tahoe: guia, seção 42)
        s().tahoe_lay = tahoe;
        s().lay.side_row_h = if tahoe { 32.0 } else { 28.7 };
        s().lay.side_hdr_h = if tahoe { 19.0 } else { 23.5 };
    }
    // Leopard: a barra "unified" do 10.5 tem 56; os botões descem para a segunda linha e a barra lateral começa abaixo
    let leo = !tahoe && leopard_theme();
    // System 1: os botões descem para a segunda linha, como no Leopard, e a faixa listrada do título fica em cima
    let s1 = !tahoe && system1_theme();
    if leo {
        if s().view == View::Gallery {
            s().view = View::List;
            s().cover_flow = true;
            s().rows_dirty = true;
        }
    } else if s().cover_flow {
        s().cover_flow = false;
        s().view = View::Gallery;
        s().rows_dirty = true;
    }
    s().lay.toolbar_h = if tahoe {
        52.0
    } else if leo || s1 {
        56.0
    } else {
        53.0
    };
    s().lay.tool_cy = if leo || s1 { 38.5 } else { 26.3 };
    s().lay.header_h = if leo { 17.0 } else { 28.0 };
    s().rows_dirty = true;
    s().lay.side_top = if leo || s1 { s().lay.toolbar_h + 8.0 } else { 47.0 };
    tags::tema(tahoe, s().dark);
    let h = s().hwnd;
    if h.0.is_null() {
        return;
    }
    unsafe {
        let dm = BOOL::from(s().dark);
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &dm as *const _ as *const c_void, 4);
        let com_gfx = GFX.get().is_some();
        if tahoe && com_gfx {
            // Tahoe: cantos de 26 pt com o vidro da Composição e sombra arredondada
            comum::tahoe::frame(h, true);
            comum::tahoe::size(h, s().dark, reduzir_transparencia());
            if let Some(sh) = SOMBRA.get().as_mut() {
                sh.set_radius(comum::tahoe::window_r(golden()));
            }
            return;
        }
        if com_gfx {
            comum::tahoe::frame(h, false);
            if let Some(sh) = SOMBRA.get().as_mut() {
                sh.set_radius(0.0);
            }
        }
        let corner = if s1 { 1u32 } else { 2u32 }; // cantos arredondados do Windows 11 (System 1: retos)
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        let border = if s1 { app2d::colorref(0, 0, 0) } else if s().dark { app2d::colorref(88, 88, 92) } else { app2d::colorref(196, 196, 200) }; // borda fina e clara, como no Mac
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &border as *const _ as *const c_void, 4);
        // issue #235: com "Mostrar a cor de destaque nas barras de título" do Windows ligado, o DWM pintava o topo da barra
        // lateral (atrás dos semáforos) com a cor de destaque na janela ativa. Sem cor de barra (DWMWA_COLOR_NONE); se o
        // Windows recusar, a cor da barra lateral
        let sem_barra = 0xFFFF_FFFEu32;
        if DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(35), &sem_barra as *const _ as *const c_void, 4).is_err() {
            let lateral = if s().dark { app2d::colorref(0x2D, 0x2D, 0x2F) } else { app2d::colorref(0xE9, 0xE9, 0xEA) };
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(35), &lateral as *const _ as *const c_void, 4);
        }
        if com_gfx {
            // acrílico do sistema, sem tinta extra nossa (DWMSBT_TRANSIENTWINDOW); System 1: nenhum (DWMSBT_NONE)
            let backdrop = if s1 { 1i32 } else { 3i32 };
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(38), &backdrop as *const _ as *const c_void, 4);
        }
        if !comum::squircle::win11() {
            // Windows 10: sem o quadro do DWM quando a janela desenha os próprios cantos (senão ele pinta o retângulo
            // inteiro por trás dos cantos transparentes); a sombra própria acompanha o raio
            let w10 = cantos_win10();
            let p = if w10 { DWMNCRP_DISABLED } else { DWMNCRP_USEWINDOWSTYLE };
            let _ = DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY, &p as *const _ as *const c_void, 4);
            if let Some(sh) = SOMBRA.get().as_mut() {
                sh.set_radius(if w10 { 10.0 } else { 0.0 });
            }
        }
    }
}
/// Windows 10 no Sequoia: o DWMWCP_ROUND acima só existe no Windows 11 e a janela ficava com cantos retos. Com a
/// Composição ela mesma recorta o conteúdo no canto contínuo de 10 pt, com borda suavizada, e desenha o contorno do Mac
/// (tahoe::sequoia_rim), como o Tahoe já fazia. No Windows 11 nada muda.
fn cantos_win10() -> bool {
    !comum::squircle::win11() && !s().tahoe && GFX.get().is_some() && !leopard_theme() && !modo_foto()
}
// ---------------------------------------------------------------------------
// desenho
/// a janela desenhada pela Composição (gfx.cpp): None no modo foto e se o DirectComposition falhou
pub static GFX: Global<Option<comum::tahoe::Gfx>> = Global::new(None);
/// a sombra grande do Mac atrás da janela (shadow.cpp)
pub static SOMBRA: Global<Option<comum::tahoe::Shadow>> = Global::new(None);
pub fn sombra_update() {
    if let Some(sh) = SOMBRA.get().as_mut() {
        sh.update();
    }
}
/// o desenho com a Composição (o vidro da janela, a borda de rolagem e o canto contínuo do Tahoe), como no C++
unsafe fn render_gfx(dc: &ID2D1DeviceContext) -> Result<()> {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    rt.SetTextAntialiasMode(if system1_theme() { D2D1_TEXT_ANTIALIAS_MODE_ALIASED } else { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE });
    quicklook::ql_sync_media();
    media::update_frame(&rt);
    let mut pal = colors();
    let (w_, h) = client_dip();
    let b = rt.CreateSolidColorBrush(&pal.text, None)?;
    let bb = br(&b);
    let sw = s().lay.sidebar_w;
    let dark = s().dark;
    let tahoe = s().tahoe;
    let leo = !tahoe && leopard_theme();
    let hw = s().hwnd;
    let dpi = s().scale * 96.0;
    // barra lateral transparente (acrílico do DWM); barras de cima e de baixo sólidas, como no Finder
    rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
    let w10 = cantos_win10();
    let win_r = if tahoe {
        comum::tahoe::radius(hw, golden())
    } else if w10 && !IsZoomed(hw).as_bool() {
        10.0 // Sequoia no Windows 10
    } else {
        0.0
    };
    let win_clip = comum::tahoe::push_window_clip(dc, w_, h, win_r); // raio 0 (sem recorte): false
    if golden() {
        pal.bar = pal.content;
        comum::tahoe::set_panel(hw, rf(0.0, 0.0, 0.0, 0.0), 0.0);
        b.SetColor(&if dark { rgb(43, 41, 40, 1.0) } else { rgb(237, 237, 236, 1.0) });
        rt.FillRectangle(&rf(0.0, 0.0, sw, h), &b);
        b.SetColor(&pal.content);
        rt.FillRectangle(&rf(sw, 0.0, w_, h), &b);
    } else if tahoe {
        // Tahoe: a janela inteira na cor do conteúdo, com a barra lateral num painel de vidro flutuante (o desfoque
        // da janela aparece só dentro dele); barras de cima e de baixo sem faixa nem divisa
        pal.bar = pal.content;
        let panel = side_panel_rect();
        comum::tahoe::set_panel(hw, panel, side_panel_r());
        let f = rt.GetFactory().unwrap();
        let hole = comum::squircle::squircle(&f, panel, side_panel_r()); // canto contínuo
        if let (Ok(all), Some(hole), Ok(rest)) = (f.CreateRectangleGeometry(&rf(0.0, 0.0, w_, h)), &hole, f.CreatePathGeometry()) {
            if let Ok(sk) = rest.Open() {
                if all.CombineWithGeometry(hole, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sk).is_ok() && sk.Close().is_ok() {
                    b.SetColor(&pal.content);
                    rt.FillGeometry(&rest, &b, None);
                }
            }
        }
        b.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.10) } else { col(1.0, 1.0, 1.0, 0.18) }); // tinta do painel
        if let Some(hole) = &hole {
            rt.FillGeometry(hole, &b, None);
        }
    } else {
        if w10 {
            // Windows 10: sem o quadro do DWM não há acrílico atrás da lateral translúcida; o fundo chapado do desenho
            // sem a Composição por baixo
            b.SetColor(&if dark { col(0.16, 0.16, 0.17, 1.0) } else { app2d::tinted(col(0.925, 0.925, 0.93, 1.0)) });
            rt.FillRectangle(&rf(0.0, 0.0, sw, h), &b);
        }
        b.SetColor(&pal.side);
        rt.FillRectangle(&rf(0.0, 0.0, sw, h), &b);
        b.SetColor(&pal.content);
        rt.FillRectangle(&rf(sw, 0.0, w_, h), &b);
    }
    let idc = if tahoe { comum::tahoe::scene_begin(dc, 0, w_, h, dpi) } else { None };
    if let Some(idc) = &idc {
        // Tahoe: o conteúdo rola por baixo da barra de ferramentas, desfocado e sumindo (sem faixa opaca)
        let irt: ID2D1RenderTarget = idc.cast().unwrap();
        ITEMS_SCENE.store(true, Ordering::Relaxed);
        entrada_pasta(&irt, sw, w_, h, &mut || cover::draw_items(&irt, &pal, &b));
        ITEMS_SCENE.store(false, Ordering::Relaxed);
        comum::tahoe::scene_end(0);
        comum::tahoe::scene_draw(dc, 0, rf(sw, 0.0, w_, h - s().lay.footer_h), s().lay.toolbar_h + 10.0, col(pal.content.r, pal.content.g, pal.content.b, 0.9));
        if s().view == View::List {
            cover::draw_list_header(&rt, &pal, &b);
        }
    } else {
        entrada_pasta(&rt, sw, w_, h, &mut || cover::draw_items(&rt, &pal, &b));
        b.SetColor(&pal.bar); // tema escuro: barra um tom mais clara que a lista
        rt.FillRectangle(&rf(sw, 0.0, w_, s().lay.toolbar_h), &b);
    }
    b.SetColor(&pal.bar); // status também um tom mais claro; a barra de caminho fica na cor da lista
    rt.FillRectangle(&rf(sw, h - s().lay.status_h, w_, h), &b);
    if leo {
        // Leopard: a janela "unified" do 10.5 — título e ferramentas numa peça só de metal, de ponta a ponta
        leopard::metal(&rt, rf(0.0, 0.0, w_, s().lay.toolbar_h), s().win_active, dark, true, 0.0);
        leopard::metal(&rt, rf(sw, h - s().lay.status_h, w_, h), s().win_active, dark, false, 0.0);
        b.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.6) } else { col(0.55, 0.58, 0.62, 1.0) });
        rt.DrawLine(pt(sw + 0.5, s().lay.toolbar_h), pt(sw + 0.5, h), &b, 1.0, None);
    } else if golden() {
    } else if tahoe {
        comum::tahoe::panel(&rt, &b, side_panel_rect(), side_panel_r(), dark);
    } else {
        b.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.6) } else { col(0.0, 0.0, 0.0, 0.12) }); // divisas escuras
        rt.DrawLine(pt(sw + 0.5, 0.0), pt(sw + 0.5, h), &b, 1.0, None);
        rt.DrawLine(pt(sw, s().lay.toolbar_h - 0.5), pt(w_, s().lay.toolbar_h - 0.5), &b, 1.0, None);
    }
    let sdc = if tahoe { comum::tahoe::scene_begin(dc, 1, w_, h, dpi) } else { None };
    if let Some(sdc) = &sdc {
        // Tahoe: a lista lateral rola por baixo dos botões da janela, desfocada
        let srt: ID2D1RenderTarget = sdc.cast().unwrap();
        let panel = side_panel_rect();
        *SIDE_CLIP_TOP.get() = Some(panel.top);
        draw_sidebar(&srt, &pal, &b);
        *SIDE_CLIP_TOP.get() = None;
        comum::tahoe::scene_end(1);
        comum::tahoe::scene_draw(dc, 1, panel, s().lay.side_top + 4.0 - panel.top, col(0.0, 0.0, 0.0, 0.0));
        draw_lights(&rt, &b);
    } else {
        draw_lights(&rt, &b);
        draw_sidebar(&rt, &pal, &b);
    }
    if cover::cover_flow_h() > 0.0 {
        cover::draw_cover_flow(&rt, &b); // Leopard: o painel de capas em cima da lista
    }
    draw_toolbar(&rt, &pal, &b);
    rodape::draw_scrollbar(&rt, &pal, &b);
    draw_separators(&rt, &b, w_, h, tahoe || leo);
    rodape::draw_rename_field(&rt, &pal, &b);
    if s().pick.on {
        escolher::draw_picker(&rt, &pal, &b);
    } else {
        b.SetColor(&pal.text2);
        text(&rt, &rodape::status_text(), &s().f.status.clone(), rf(sw, h - s().lay.status_h, w_, h), &bb);
        rodape::draw_zip_progress(&rt, &pal, &b, sw, w_, h);
    }
    rodape::draw_path_bar(&rt, &pal, &b);
    if s().view == View::Icons && !s().pick.on {
        rodape::draw_slider(&rt, &pal, &b); // só nessa visão; no Abrir/Salvar o rodapé é dos botões
    }
    painel::draw_tab_bar(&rt, &pal, &b);
    painel::draw_scope_bar(&rt, &pal, &b);
    painel::draw_trash_bar(&rt, &pal, &b);
    if s().view_opts {
        opcoes::draw_view_options(&rt, &pal, &b);
    }
    quicklook::ql_sync_shell();
    if s().ql {
        quicklook::draw_quick_look(&rt, &pal, &b);
    }
    painel::draw_go_to(&rt, &pal, &b);
    power::draw_overlay(&rt, &pal, &b);
    if win_clip {
        dc.PopLayer();
        if tahoe {
            comum::tahoe::window_rim(&rt, &b, w_, h, win_r, dark);
        } else {
            comum::tahoe::sequoia_rim(&rt, &b, w_, h, win_r, dark);
        }
    }
    Ok(())
}
/// PR #345: divisas finas, alinhadas ao pixel, embaixo da barra de ferramentas (Tahoe e Leopard) e em cima do rodapé
unsafe fn draw_separators(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, w_: f32, h: f32, topo: bool) {
    let px = 1.0 / s().scale.max(0.5);
    let sw = s().lay.sidebar_w;
    let line = |y: f32| {
        let top = (y * s().scale).round() * px - px;
        rt.FillRectangle(&rf(sw, top, w_, top + px), b);
    };
    b.SetColor(&if s().dark { col(1.0, 1.0, 1.0, 0.13) } else { col(0.0, 0.0, 0.0, 0.12) });
    if topo {
        line(s().lay.toolbar_h);
    }
    line(h - s().lay.footer_h);
}
unsafe fn render(rt: &ID2D1RenderTarget) {
    rt.SetTextAntialiasMode(if system1_theme() { D2D1_TEXT_ANTIALIAS_MODE_ALIASED } else { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE });
    quicklook::ql_sync_media();
    media::update_frame(rt);
    let mut pal = colors();
    let (w_, h) = client_dip();
    let Ok(b) = rt.CreateSolidColorBrush(&pal.text, None) else { return };
    let bb = br(&b);
    let sw = s().lay.sidebar_w;
    let dark = s().dark;
    let leo = !s().tahoe && leopard_theme();
    // sem o acrílico do DWM (HwndRenderTarget opaco): a barra lateral leva a cor do vidro sobre o fundo
    rt.Clear(Some(&pal.content));
    if golden() {
        pal.bar = pal.content;
        b.SetColor(&if dark { rgb(43, 41, 40, 1.0) } else { rgb(237, 237, 236, 1.0) });
        rt.FillRectangle(&rf(0.0, 0.0, sw, h), &b);
    } else if s().tahoe {
        // Tahoe: a janela na cor do conteúdo, com a barra lateral num painel flutuante (vidro sem desfoque aqui)
        pal.bar = pal.content;
        let panel = side_panel_rect();
        let a = if dark { 0.74 } else { 0.71 };
        fill_rr(rt, &b, panel, side_panel_r(), if dark { col(0.176, 0.176, 0.185, a) } else { app2d::tinted(col(0.95, 0.95, 0.955, 1.0)) });
        fill_rr(rt, &b, panel, side_panel_r(), if dark { col(0.0, 0.0, 0.0, 0.10) } else { col(1.0, 1.0, 1.0, 0.18) });
    } else {
        b.SetColor(&if leo { pal.side } else if dark { col(0.16, 0.16, 0.17, 1.0) } else { app2d::tinted(col(0.925, 0.925, 0.93, 1.0)) });
        rt.FillRectangle(&rf(0.0, 0.0, sw, h), &b);
        if !leo {
            b.SetColor(&pal.side);
            rt.FillRectangle(&rf(0.0, 0.0, sw, h), &b);
        }
    }
    cover::draw_items(rt, &pal, &b);
    if !s().tahoe {
        b.SetColor(&pal.bar); // tema escuro: barra um tom mais clara que a lista
        rt.FillRectangle(&rf(sw, 0.0, w_, s().lay.toolbar_h), &b);
    } else {
        // Tahoe: o conteúdo some por baixo da barra (aqui um degradê no lugar do desfoque)
        if let Some(g) = gradient(rt, &[(0.0, col(pal.content.r, pal.content.g, pal.content.b, 1.0)), (0.7, col(pal.content.r, pal.content.g, pal.content.b, 0.9)), (1.0, col(pal.content.r, pal.content.g, pal.content.b, 0.0))], pt(0.0, 0.0), pt(0.0, s().lay.toolbar_h + 10.0)) {
            rt.FillRectangle(&rf(sw, 0.0, w_, s().lay.toolbar_h + 10.0), &g);
        }
        if s().view == View::List {
            cover::draw_list_header(rt, &pal, &b);
        }
    }
    b.SetColor(&pal.bar); // status um tom mais claro
    rt.FillRectangle(&rf(sw, h - s().lay.status_h, w_, h), &b);
    if leo {
        // Leopard: a janela "unified" do 10.5 — título e ferramentas numa peça só de metal, de ponta a ponta
        leopard::metal(rt, rf(0.0, 0.0, w_, s().lay.toolbar_h), s().win_active, dark, true, 0.0);
        leopard::metal(rt, rf(sw, h - s().lay.status_h, w_, h), s().win_active, dark, false, 0.0);
        b.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.6) } else { col(0.55, 0.58, 0.62, 1.0) });
        rt.DrawLine(pt(sw + 0.5, s().lay.toolbar_h), pt(sw + 0.5, h), &b, 1.0, None);
    } else if golden() {
    } else if s().tahoe {
        stroke_rr(rt, &b, inflate(side_panel_rect(), -0.5), side_panel_r() - 0.5, if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(1.0, 1.0, 1.0, 0.7) }, 1.0);
    } else {
        b.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.6) } else { col(0.0, 0.0, 0.0, 0.12) }); // divisas escuras
        rt.DrawLine(pt(sw + 0.5, 0.0), pt(sw + 0.5, h), &b, 1.0, None);
        rt.DrawLine(pt(sw, s().lay.toolbar_h - 0.5), pt(w_, s().lay.toolbar_h - 0.5), &b, 1.0, None);
    }
    draw_lights(rt, &b);
    draw_sidebar(rt, &pal, &b);
    if cover::cover_flow_h() > 0.0 {
        cover::draw_cover_flow(rt, &b); // Leopard: o painel de capas em cima da lista
    }
    draw_toolbar(rt, &pal, &b);
    rodape::draw_scrollbar(rt, &pal, &b);
    draw_separators(rt, &b, w_, h, s().tahoe || leo);
    rodape::draw_rename_field(rt, &pal, &b);
    if s().pick.on {
        escolher::draw_picker(rt, &pal, &b);
    } else {
        b.SetColor(&pal.text2);
        text(rt, &rodape::status_text(), &s().f.status.clone(), rf(sw, h - s().lay.status_h, w_, h), &bb);
        rodape::draw_zip_progress(rt, &pal, &b, sw, w_, h);
    }
    rodape::draw_path_bar(rt, &pal, &b);
    if s().view == View::Icons && !s().pick.on {
        rodape::draw_slider(rt, &pal, &b); // só nessa visão; no Abrir/Salvar o rodapé é dos botões
    }
    painel::draw_tab_bar(rt, &pal, &b);
    painel::draw_scope_bar(rt, &pal, &b);
    painel::draw_trash_bar(rt, &pal, &b);
    if s().view_opts {
        opcoes::draw_view_options(rt, &pal, &b);
    }
    quicklook::ql_sync_shell();
    if s().ql {
        quicklook::draw_quick_look(rt, &pal, &b);
    }
    painel::draw_go_to(rt, &pal, &b);
    power::draw_overlay(rt, &pal, &b);
}
/// o alvo onde os bitmaps são criados: o contexto da Composição (gfx) ou o HwndRenderTarget
fn target_rt() -> Option<ID2D1RenderTarget> {
    if s().graficos != graficos::Estado::Normal {
        return None;
    }
    if let Some(g) = GFX.get().as_ref() {
        return g.dc.cast().ok();
    }
    ensure_target().and_then(|r| r.cast().ok())
}
fn ensure_target() -> Option<ID2D1HwndRenderTarget> {
    if let Some(rt) = &s().rt {
        return Some(rt.clone());
    }
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(s().hwnd, &mut rc);
        let dpi = s().scale * 96.0;
        let p = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: dpi, dpiY: dpi, ..Default::default() };
        let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: s().hwnd, pixelSize: D2D_SIZE_U { width: rc.right.max(1) as u32, height: rc.bottom.max(1) as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
        let rt = app2d::d2d().CreateHwndRenderTarget(&p, &hp).ok()?;
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        s().rt = Some(rt.clone());
        Some(rt)
    }
}
/// desenha agora (antes de um menu, para a seleção aparecer)
pub fn render_now() {
    if modo_foto() {
        return;
    }
    unsafe {
        let _ = RedrawWindow(s().hwnd, None, None, RDW_INVALIDATE | RDW_UPDATENOW);
    }
}
fn paint() {
    if s().thumbnail_cache && !modo_foto() {
        s().thumb_frame = Some(Vec::new());
    }
    paint_window();
    if let Some(requests) = s().thumb_frame.take() {
        thumbs::set_viewport(requests);
    }
}

fn paint_window() {
    if GFX.get().is_some() || s().graficos != graficos::Estado::Normal {
        graficos::pintar();
        return;
    }
    let Some(rt) = ensure_target() else { return };
    unsafe {
        rt.BeginDraw();
        render(&rt);
        if rt.EndDraw(None, None).is_err() {
            // dispositivo perdido: tudo que é do alvo de desenho é refeito
            s().rt = None;
            reset_thumbnails();
            s().pack_bmps.clear();
        }
    }
}
// ---------------------------------------------------------------------------
// entrada
fn rects_overlap(a: RectF, b: RectF) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}
fn band_hits_item(view: View, cell: RectF, icon: RectF, label: RectF, bx: RectF) -> bool {
    if matches!(view, View::List | View::Columns) {
        rects_overlap(cell, bx)
    } else {
        rects_overlap(inflate(icon, 2.0), bx) || rects_overlap(label, bx)
    }
}
#[cfg(test)]
mod column_band_tests {
    use super::*;

    #[test]
    fn column_view_band_hits_full_row_and_skips_outside_rows() {
        let cell = rf(142.0, 26.0, 362.0, 48.0);
        let icon = rf(154.0, 29.0, 170.0, 45.0);
        let label = rf(177.0, 26.0, 260.0, 48.0);
        // Dragging through empty space on the right side of the row still selects it in column view.
        let right_side_band = rf(310.0, 30.0, 420.0, 90.0);
        assert!(band_hits_item(View::Columns, cell, icon, label, right_side_band));
        assert!(band_hits_item(View::List, cell, icon, label, right_side_band));
        // Icons view still checks only the icon and label rects.
        assert!(!band_hits_item(View::Icons, cell, icon, label, right_side_band));
        // A band strictly below the row does not hit it.
        let below_band = rf(142.0, 60.0, 362.0, 120.0);
        assert!(!band_hits_item(View::Columns, cell, icon, label, below_band));
        // A band strictly to the right of the column does not hit it.
        let outside_right_band = rf(370.0, 10.0, 460.0, 120.0);
        assert!(!band_hits_item(View::Columns, cell, icon, label, outside_right_band));
    }
}
fn update_band(view_pt: Ponto) {
    let c = content_rect();
    s().band_end = pt(view_pt.x.clamp(c.left, c.right), view_pt.y - c.top + s().scroll);
    let (a, e) = (s().band_start, s().band_end);
    let bx = rf(a.x.min(e.x), a.y.min(e.y), a.x.max(e.x), a.y.max(e.y));
    let view = s().view;
    for i in 0..s().items.len() {
        let h = band_hits_item(view, cell_doc(i), icon_doc(i), label_doc(i), bx); // lista e colunas: a linha inteira conta
        let base = s().band_base.get(i).copied().unwrap_or(false);
        let mods = s().band_mods;
        s().items[i].sel = if mods & MK_CONTROL.0 != 0 {
            base != h
        } else if mods & MK_SHIFT.0 != 0 {
            base || h
        } else {
            h
        };
    }
    invalidate();
}
/// Distância percorrida em cada tick de 16 ms. A faixa ampla e a aceleração quadrática
/// permitem iniciar a rolagem junto à borda e ganhar velocidade ao empurrar o cursor.
fn band_autoscroll_delta(y: f32, top: f32, bottom: f32) -> f32 {
    const EDGE: f32 = 48.0;
    const MAX_PER_TICK: f32 = 14.0;
    if y < top + EDGE {
        let t = ((top + EDGE - y) / EDGE).clamp(0.0, 1.0);
        -MAX_PER_TICK * t * t
    } else if y > bottom - EDGE {
        let t = ((y - (bottom - EDGE)) / EDGE).clamp(0.0, 1.0);
        MAX_PER_TICK * t * t
    } else {
        0.0
    }
}
/// rolagem animada (roda com "dentes"): anda a cada quadro, pelo tempo real
fn step_scroll() -> bool {
    if !s().scroll_anim {
        return false;
    }
    let now = std::time::Instant::now();
    let dt = now.duration_since(s().scroll_t).as_secs_f64().clamp(0.0, 0.05);
    s().scroll_t = now;
    let d = s().scroll_target - s().scroll;
    let k = 1.0 - (1.0f64 - 0.28).powf(dt * 64.0) as f32; // o mesmo "aproxima 28% por passo de 1/64 s"
    if d.abs() < 0.5 {
        s().scroll = s().scroll_target;
        s().scroll_anim = false;
    } else {
        s().scroll += d * k;
    }
    s().scroll_shown_at = unsafe { GetTickCount() };
    if s().drag == Drag::Band {
        update_band(cursor_dip());
    }
    s().scroll_anim
}
fn scroll_by(dy: f32, animate: bool) {
    s().scroll_target = (s().scroll_target + dy).clamp(0.0, max_scroll());
    s().scroll_shown_at = unsafe { GetTickCount() };
    if animate {
        if !s().scroll_anim {
            s().scroll_t = std::time::Instant::now();
        }
        s().scroll_anim = true;
    } else {
        s().scroll = s().scroll_target;
        s().scroll_anim = false;
    }
    set_timer(T_SCROLLBAR, 50);
    invalidate();
}
fn cursor_dip() -> Ponto {
    let mut c = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut c);
        let _ = ScreenToClient(s().hwnd, &mut c);
    }
    pt(c.x as f32 / s().scale, c.y as f32 / s().scale)
}
fn to_dip(l: LPARAM) -> Ponto {
    pt(get_x_lparam(l) as f32 / s().scale, get_y_lparam(l) as f32 / s().scale)
}
fn key(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}
fn profile_or_folder() -> String {
    if s().folder.is_empty() {
        known_folder(&FOLDERID_Profile)
    } else {
        s().folder.clone()
    }
}
fn is_toggle_hidden_key(v: VIRTUAL_KEY, lparam: isize, ctrl: bool, shift: bool) -> bool {
    if !ctrl {
        return false;
    }
    if shift && (v == VK_OEM_PERIOD || v == VK_DECIMAL) {
        return true;
    }
    // porte: só com NumLock ligado (sem isso, Ctrl+Shift+Del do bloco numérico com NumLock desligado disparava)
    // Com NumLock ligado, Shift + Numpad '.' no Windows solta Shift sinteticamente e envia VK_DELETE sem bit estendido (KF_EXTENDED)
    if v == VK_DELETE && lparam != 0 && (lparam & (1 << 24)) == 0 && unsafe { GetKeyState(VK_NUMLOCK.0 as i32) } & 1 != 0 {
        return true;
    }
    false
}
fn handle_key(mut vk: u16, lparam: isize) -> bool {
    let (ctrl, shift, alt) = (key(VK_CONTROL), key(VK_SHIFT), key(VK_MENU));
    if VIRTUAL_KEY(vk) == VK_PROCESSKEY && ctrl && lparam != 0 {
        let sc = ((lparam >> 16) & 0xFF) as u32;
        let mapped = unsafe { MapVirtualKeyW(sc, MAPVK_VSC_TO_VK) } as u16;
        if mapped != 0 {
            vk = mapped;
        }
    }
    s().caret_on = true;
    let v = VIRTUAL_KEY(vk);
    if s().rename_idx >= 0 {
        match v {
            VK_RETURN | VK_TAB => vistas::end_rename(true),
            VK_ESCAPE => vistas::end_rename(false),
            _ => {
                if s().rename.on_key(vk, shift, ctrl) {
                    invalidate();
                    return true;
                }
                return false;
            }
        }
        return true;
    }
    if s().pick.on && s().pick_name_focus {
        // campo "Salvar como". Ctrl+Shift+G e Ctrl+L abrem o Ir para a Pasta e Ctrl+V com um caminho vai para ele,
        // mesmo com o campo no foco (antes ele engolia as teclas, issue #450)
        if ctrl && ((shift && vk == b'G' as u16) || (!shift && vk == b'L' as u16)) {
            s().pick_name_focus = false;
            painel::go_open(true);
            invalidate();
            return true;
        }
        if ctrl && !shift && vk == b'V' as u16 {
            if let Some(t) = clipboard_get_text(s().hwnd) {
                if escolher::vai_para_caminho(&t, false) {
                    invalidate();
                    return true;
                }
            }
        }
        match v {
            VK_RETURN => {
                let t = s().pick_name.string();
                if !escolher::vai_para_caminho(&t, true) {
                    escolher::picker_accept(-1);
                }
                invalidate();
            }
            VK_ESCAPE => escolher::picker_cancel(),
            VK_TAB => {
                s().pick_name_focus = false;
                invalidate();
            }
            _ => {
                if s().pick_name.on_key(vk, shift, ctrl) {
                    invalidate();
                    return true;
                }
                return false;
            }
        }
        return true;
    }
    if power::overlay_key(vk, shift, ctrl) {
        return true;
    }
    if ctrl && shift && vk == b'P' as u16 {
        power::palette_open(true);
        return true;
    }
    if painel::go_key(vk, shift, ctrl) {
        return true; // Ir para a Pasta aberto
    }
    if ctrl && !shift && vk == b'K' as u16 && !s().search_focus && !s().pick.on {
        shell_open("explorer.exe", Some("shell:NetworkPlacesFolder"));
        return true;
    }
    if ctrl && shift && vk == b'G' as u16 {
        painel::go_open(true);
        return true;
    }
    if is_toggle_hidden_key(v, lparam, ctrl, shift) {
        // Mostrar/Ocultar arquivos ocultos (Cmd+Shift+. no Mac)
        toggle_show_hidden(true);
        return true;
    }
    if s().pick.on && !s().search_focus && v == VK_RETURN {
        escolher::picker_accept(-1);
        return true;
    }
    if s().pick.on && !s().search_focus && v == VK_ESCAPE && !s().ql && !s().view_opts {
        escolher::picker_cancel();
        return true;
    }
    if s().search_focus {
        if v == VK_ESCAPE {
            if !s().search.is_empty() {
                s().search.set_text("", false);
                busca::on_search_changed();
            } else {
                acoes::focus_search(false);
            }
            invalidate();
            return true;
        }
        if v == VK_RETURN {
            busca::run_search(); // Enter busca na hora
        }
        if v == VK_RETURN || v == VK_DOWN || v == VK_TAB {
            acoes::focus_search(false);
            if !s().items.is_empty() {
                select_only(0);
            }
            invalidate();
            return true;
        }
        if s().search.on_key(vk, shift, ctrl) {
            busca::on_search_changed();
            invalidate();
            return true;
        }
        return false;
    }
    if v == VK_ESCAPE && zipar::progresso().is_some() && !s().ql && !s().view_opts && !s().searching && s().rename_idx < 0 {
        zipar::cancela(); // Esc cancela o Comprimir/Expandir em andamento (GitLab #29)
        return true;
    }
    if v == VK_ESCAPE && s().ql {
        quicklook::ql_close();
        return true;
    }
    if v == VK_ESCAPE && s().view_opts {
        s().view_opts = false;
        invalidate();
        return true;
    }
    if v == VK_ESCAPE && s().searching {
        busca::exit_search();
        return true;
    }
    let ch = |c: u8| vk == c as u16;
    if ctrl && ch(b'J') {
        s().view_opts = !s().view_opts;
        invalidate();
        return true;
    }
    if ctrl && ch(b'F') {
        acoes::focus_search(true);
        return true;
    }
    if ctrl && !alt && ch(b'T') {
        painel::new_tab(&profile_or_folder());
        return true;
    }
    if ctrl && v == VK_TAB {
        let n = s().tabs.len();
        painel::switch_tab((s().cur_tab + if shift { n - 1 } else { 1 }) % n);
        return true;
    }
    if ctrl && alt && ch(b'T') {
        // adicionar as pastas selecionadas à barra lateral (Ctrl+Cmd+T no Mac)
        for p in s().items.iter().filter(|e| e.sel && e.dir).map(|e| e.path.clone()).collect::<Vec<_>>() {
            lateral::add_favorite(&p, 1 << 20);
        }
        return true;
    }
    if ctrl && (b'1'..=b'4').contains(&(vk as u8)) && vk < 0x80 {
        opcoes::set_view(opcoes::view_from((vk as u8 - b'1') as i32));
        return true;
    }
    if s().view == View::Columns && !ctrl && !alt && (v == VK_LEFT || v == VK_RIGHT) {
        // ← volta uma coluna; → entra na pasta
        if v == VK_LEFT {
            vistas::column_left();
        } else if s().focus >= 0 && s().items[s().focus as usize].dir {
            vistas::column_enter(s().focus, true);
        }
        return true;
    }
    if ctrl && (v == VK_OEM_PLUS || v == VK_ADD) {
        opcoes::set_icon_size(s().icon + 16.0);
        return true;
    }
    if ctrl && (v == VK_OEM_MINUS || v == VK_SUBTRACT) {
        opcoes::set_icon_size(s().icon - 16.0);
        return true;
    }
    if ctrl && ch(b'A') {
        s().items.iter_mut().for_each(|e| e.sel = true);
        invalidate();
        return true;
    }
    if ctrl && shift && ch(b'Z') || (ctrl && !shift && ch(b'Y')) {
        vistas::redo();
        return true;
    }
    if ctrl && ch(b'Z') {
        vistas::undo();
        return true;
    }
    if ctrl && !shift && v == VK_OEM_COMMA {
        lateral::finder_settings();
        return true;
    }
    if ctrl && alt && ch(b'P') {
        // Mostrar/Ocultar Barra de Caminho (Option+Cmd+P no Mac)
        s().path_bar = !s().path_bar;
        crate::rodape::sync_footer_h();
        opcoes::save_options();
        invalidate();
        return true;
    }
    if ctrl && alt && ch(b'C') {
        // Copiar como Nome de Caminho; sem seleção, a pasta aberta
        let mut sel = selected_paths();
        if sel.is_empty() && !s().folder.is_empty() {
            sel = vec![s().folder.clone()];
        }
        copy_pathnames(&sel);
        return true;
    }
    if ctrl && ch(b'C') {
        acoes::run_verb("copy");
        return true;
    }
    if ctrl && ch(b'X') {
        acoes::run_verb("cut");
        return true;
    }
    // Colar um caminho copiado como texto vai direto para ele (como a barra de endereço do Windows); arquivos copiados
    // continuam sendo colados na pasta
    if ctrl && !shift && ch(b'V') && unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() } {
        if let Some(t) = clipboard_get_text(s().hwnd) {
            let mut t = t.trim().to_string();
            if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
                t = t[1..t.len() - 1].to_string();
            }
            if !t.is_empty() && t.len() < 1024 && !t.contains('\n') {
                t = painel::go_expand(&t);
                while t.chars().count() > 3 && t.ends_with('\\') {
                    t.pop();
                }
                let p = std::path::Path::new(&t);
                if p.exists() {
                    if p.is_dir() {
                        navigate(&if t.len() == 2 { format!("{t}\\") } else { t.clone() }, true, "", false);
                    } else {
                        let k = t.rfind('\\').unwrap_or(0);
                        let mut dir = t[..k].to_string();
                        if dir.len() == 2 {
                            dir.push('\\');
                        }
                        navigate(&dir, true, &file_name(&t), false);
                    }
                    return true;
                }
            }
        }
    }
    if ctrl && !shift && ch(b'L') {
        painel::go_open(true); // a barra de endereço do Windows (Ctrl+L): Ir para a Pasta
        return true;
    }
    if ctrl && ch(b'V') {
        if s().folder.is_empty() {
            flash(&tr("Abra uma pasta para colar"));
        } else if drop::paste_into(s().hwnd, &s().folder.clone()).is_err() {
            flash(&tr("Nada para colar"));
        }
        return true;
    }
    if ctrl && shift && ch(b'N') {
        vistas::new_folder();
        return true;
    }
    if ctrl && !shift && ch(b'N') {
        acoes::open_new_window(&s().folder.clone());
        return true;
    }
    if ctrl && ch(b'W') {
        painel::close_tab(s().cur_tab); // última aba fecha a janela
        return true;
    }
    if ctrl && ch(b'I') {
        get_info(selected_paths());
        return true;
    }
    if alt && v == VK_RETURN {
        acoes::run_verb("properties");
        return true;
    }
    if (ctrl && ch(b'O')) || (ctrl && v == VK_DOWN) {
        vistas::open_selection();
        return true;
    }
    if (ctrl || alt) && v == VK_UP {
        vistas::go_up();
        return true;
    }
    if (alt && v == VK_LEFT) || (ctrl && v == VK_OEM_4) || (!ctrl && v == VK_BACK) || v == VK_BROWSER_BACK {
        vistas::go_back();
        return true;
    }
    if (alt && v == VK_RIGHT) || (ctrl && v == VK_OEM_6) || v == VK_BROWSER_FORWARD {
        vistas::go_forward();
        return true;
    }
    if (v == VK_DELETE || (ctrl && v == VK_BACK)) && s().tag_view == VIEW_TRASH {
        trash_verb(&selected_paths(), "delete");
        vistas::refresh_tag_view();
        return true;
    }
    if v == VK_DELETE || (ctrl && v == VK_BACK) {
        acoes::run_verb("delete");
        return true;
    }
    if v == VK_RETURN && s().enter_abre {
        vistas::open_selection(); // issue #302: como no Explorador
        return true;
    }
    if v == VK_RETURN || v == VK_F2 {
        let sc = sel_count();
        if sc >= 2 {
            power::bulk_rename_open();
        } else if sc == 1 {
            // renomeia o item selecionado, mesmo se o foco ficou para trás (-1 ou outro item depois de reler a pasta)
            let f = s().focus;
            let i = if f >= 0 && (f as usize) < s().items.len() && s().items[f as usize].sel { f } else { s().items.iter().position(|e| e.sel).map(|k| k as i32).unwrap_or(-1) };
            vistas::start_rename(i);
        }
        return true;
    }
    if v == VK_SPACE && !ctrl && !alt {
        quicklook::ql_toggle();
        return true;
    }
    if v == VK_F5 {
        reload();
        return true;
    }
    if v == VK_ESCAPE {
        if fileops::is_busy() {
            fileops::cancel_active();
            return true;
        }
        clear_sel();
        s().focus = -1;
        invalidate();
        return true;
    }
    if [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT].contains(&v) {
        acoes::move_focus(vk, shift);
        return true;
    }
    false
}
fn over_title(p: Ponto) -> bool {
    if p.y >= s().lay.toolbar_h {
        return false;
    }
    let tx = tool_rect(TB_FWD).right + 12.0;
    let w_ = text_width(&current_title(), &s().f.title.clone());
    p.x >= tx - 4.0 && p.x <= tx + 25.0 + w_ + 4.0
}
unsafe fn hit_test_nc(h: HWND, l: LPARAM) -> LRESULT {
    // Sem o conteúdo da Composição o DWM pode mostrar seu próprio X.
    // Só aceitar a área de fechar que o próprio Windows reconhece.
    if s().graficos != graficos::Estado::Normal {
        let mut hit = LRESULT(0);
        if DwmDefWindowProc(h, WM_NCHITTEST, WPARAM(0), l, &mut hit).as_bool() && hit.0 == HTCLOSE as isize {
            return hit;
        }
    }
    let p = app2d::screen_to_client(h, l);
    let mut rc = RECT::default();
    let _ = GetClientRect(h, &mut rc);
    if !IsZoomed(h).as_bool() {
        let bd = (6.0 * s().scale) as i32;
        let (lf, rt_, tp, bt) = (p.x < bd, p.x >= rc.right - bd, p.y < bd, p.y >= rc.bottom - bd);
        let r = match (tp, bt, lf, rt_) {
            (true, _, true, _) => HTTOPLEFT,
            (true, _, _, true) => HTTOPRIGHT,
            (_, true, true, _) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (_, _, true, _) => HTLEFT,
            (_, _, _, true) => HTRIGHT,
            (true, _, _, _) => HTTOP,
            (_, true, _, _) => HTBOTTOM,
            _ => HTCLIENT,
        };
        if r != HTCLIENT {
            return LRESULT(r as isize);
        }
    }
    let d = pt(p.x as f32 / s().scale, p.y as f32 / s().scale);
    if s().ql && inr(&quicklook::ql_panel(), d) {
        return LRESULT(HTCLIENT as isize); // o Quick Look fica por cima da barra
    }
    if s().go_open && d.y < 200.0 {
        return LRESULT(HTCLIENT as isize);
    }
    if d.y < s().lay.toolbar_h && !over_lights_area(d) && hit_tool(d) < 0 {
        return LRESULT(HTCAPTION as isize); // arrastar a janela
    }
    LRESULT(HTCLIENT as isize)
}
fn toggle_max(h: HWND) {
    if ampliacao::alternar_cantos(h, false) {
        return;
    }
    unsafe {
        let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
    }
}
unsafe extern "system" fn wnd_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if !s_pronto() {
        return DefWindowProcW(h, m, w, l);
    }
    match m {
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => {
            if let Some(r) = shellmenu::forward_owner_msg(m, w, l) {
                return r;
            }
        }
        WM_NCCALCSIZE if w.0 != 0 => {
            // sem barra de título do Windows: a área cliente ocupa a janela toda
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
        WM_NCLBUTTONDBLCLK if w.0 == HTCAPTION as usize => {
            toggle_max(h);
            return LRESULT(0);
        }
        WM_NCLBUTTONDOWN if w.0 == HTCAPTION as usize => {
            // no título: Ctrl-clique abre o menu do caminho; clique sem arrastar também
            let cp = app2d::screen_to_client(h, l);
            if over_title(pt(cp.x as f32 / s().scale, cp.y as f32 / s().scale)) && !s().folder.is_empty() {
                if key(VK_CONTROL) || key(VK_LWIN) {
                    acoes::path_menu();
                    return LRESULT(0);
                }
                let mut before = POINT::default();
                let _ = GetCursorPos(&mut before);
                let t0 = GetTickCount();
                DefWindowProcW(h, m, w, l); // o laço de mover a janela (volta quando o botão solta)
                let mut after = POINT::default();
                let _ = GetCursorPos(&mut after);
                if (after.x - before.x).abs() <= 3 && (after.y - before.y).abs() <= 3 && GetTickCount().wrapping_sub(t0) < 600 {
                    acoes::path_menu();
                }
                return LRESULT(0);
            }
        }
        WM_NCRBUTTONUP if w.0 == HTCAPTION as usize => {
            let cp = app2d::screen_to_client(h, l);
            if over_title(pt(cp.x as f32 / s().scale, cp.y as f32 / s().scale)) && !s().folder.is_empty() {
                acoes::path_menu();
                return LRESULT(0);
            }
        }
        WM_NCMOUSEMOVE => {
            // o título fica na área de arrastar: o mouse ali chega como "não cliente"
            let cp = app2d::screen_to_client(h, l);
            let over = over_title(pt(cp.x as f32 / s().scale, cp.y as f32 / s().scale));
            if over != s().hover_title {
                s().hover_title = over;
                invalidate();
            }
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
        }
        WM_NCMOUSELEAVE => {
            if s().hover_title {
                s().hover_title = false;
                invalidate();
            }
        }
        WM_GETMINMAXINFO => {
            let mm = &mut *(l.0 as *mut MINMAXINFO);
            mm.ptMinTrackSize = POINT { x: (640.0 * s().scale) as i32, y: (420.0 * s().scale) as i32 };
            return LRESULT(0);
        }
        // issue #169: o Abrir/Salvar é modal (o programa fica desativado até ele fechar) e, como uma folha do Mac, não
        // minimiza: minimizado, sumia sem jeito de voltar e o navegador só apitava a cada clique
        WM_SYSCOMMAND if s().pick.on && (w.0 & 0xFFF0) == SC_MINIMIZE as usize => return LRESULT(0),
        WM_SIZE => {
            if w.0 == SIZE_MINIMIZED as usize && s().pick.on {
                // minimizado por fora (ShowWindow de outro programa, Win+↓...): volta na hora
                let _ = PostMessageW(h, WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
                return LRESULT(0);
            }
            if w.0 != SIZE_MINIMIZED as usize {
                graficos::redimensionar(loword(l.0 as usize), hiword(l.0 as usize));
                if s().tahoe && GFX.get().is_some() {
                    comum::tahoe::size(h, s().dark, reduzir_transparencia());
                }
                if let Some(rt) = &s().rt {
                    let _ = rt.Resize(&D2D_SIZE_U { width: loword(l.0 as usize), height: hiword(l.0 as usize) });
                }
                s().scroll = s().scroll.min(max_scroll());
                s().scroll_target = s().scroll;
                s().side_scroll = s().side_scroll.min(side_max_scroll());
                invalidate();
            }
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE => {
            if !em_reserva() {
                graficos::retomar();
                invalidate();
            }
        }
        WM_DPICHANGED => {
            s().scale = hiword(w.0) as f32 / 96.0;
            s().rt = None;
            reset_thumbnails();
            s().pack_bmps.clear();
            let r = &*(l.0 as *const RECT);
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let mut more = step_scroll();
            // as molas de rolagem (barra lateral, lista, galeria, Quick Look) no ritmo da tela, não do timer
            more |= comum::liquido::rolagem_no_quadro();
            s().thumb_fading = false;
            paint();
            more |= s().thumb_fading;
            let _ = EndPaint(h, &ps);
            if more {
                invalidate(); // próximo quadro
            }
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_ACTIVATE => {
            s().win_active = loword(w.0) != WA_INACTIVE;
            if s().win_active {
                graficos::retomar();
            }
            if !s().win_active {
                rodape::alt_path_up();
            }
            if let Some(sh) = SOMBRA.get().as_mut() {
                sh.set_active(s().win_active);
                sh.update();
            }
            invalidate();
        }
        WM_WINDOWPOSCHANGED => {
            sombra_update(); // a sombra acompanha posição, tamanho e ordem da janela
        }
        WM_ACTIVATEAPP if w.0 == 0 => ctxmenu::close(),
        WM_SETTINGCHANGE => {
            if l.0 != 0 && PCWSTR(l.0 as *const u16).to_string().unwrap_or_default() == "ImmersiveColorSet" {
                s().dark = is_dark_mode();
                apply_window_theme();
                invalidate();
            }
        }
        WM_SETCURSOR if loword(l.0 as usize) == HTCLIENT => {
            let d = cursor_dip();
            let txt = (hit_tool(d) == TB_SEARCH as i32 && search_expanded()) || (s().rename_idx >= 0 && inr(&rename_rect(), d));
            let edge = s().side_resize || COL_DRAG.get().0 || (over_side_edge(d) && !s().ql) || (!s().ql && na_divisoria_coluna(d));
            let _ = SetCursor(LoadCursorW(None, if edge { IDC_SIZEWE } else if txt { IDC_IBEAM } else { IDC_ARROW }).unwrap_or_default());
            return LRESULT(1);
        }
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            on_mouse_move(h, w, l);
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            if s().scroll_hover {
                s().scroll_hover = false;
                s().scroll_shown_at = GetTickCount();
                set_timer(T_SCROLLBAR, 50);
                invalidate();
            }
            comum::dica::quer(s().hwnd, "");
            if s().hover_side >= 0 || s().hover_tool >= 0 || s().hover_lights {
                s().hover_side = -1;
                s().hover_tool = -1;
                s().hover_lights = false;
                invalidate();
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            on_lbutton_down(h, w, l);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            on_lbutton_up(h, w, l);
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            let _ = KillTimer(h, T_SLOWRENAME);
            let p = to_dip(l);
            if s().ql && inr(&quicklook::ql_panel(), p) {
                return LRESULT(0);
            }
            if s().rename_idx >= 0 && inr(&rename_rect(), p) {
                // duplo clique no nome em renomeação: seleciona a palavra (não abre o item)
                let tf = s().f.rename.clone();
                s().rename.select_word(app2d::dw(), &tf, p);
                invalidate();
                return LRESULT(0);
            }
            if escolher::picker_name_dblclick(p) {
                return LRESULT(0);
            }
            if hit_tool(p) == TB_SEARCH as i32 && search_expanded() {
                let n = s().search.string().encode_utf16().count() as i32;
                s().search.select(0, n);
                invalidate();
                return LRESULT(0);
            }
            let i = hit_item(p);
            // PR #481 (Jop3r): o 2º Shift+clique rápido chega como duplo clique; é outro Shift+clique, não abrir
            if w.0 & (MK_SHIFT.0 | MK_CONTROL.0) as usize == MK_SHIFT.0 as usize && hit_item_ex(p, true) >= 0 {
                return SendMessageW(h, WM_LBUTTONDOWN, w, l);
            }
            if i >= 0 {
                s().drag = Drag::None;
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                if w.0 & MK_CONTROL.0 as usize != 0 && s().items[i as usize].dir {
                    painel::new_tab(&s().items[i as usize].path.clone()); // Ctrl+duplo clique: nova aba
                } else {
                    vistas::open(i);
                }
            }
            return LRESULT(0);
        }
        WM_MBUTTONUP => {
            painel::tab_click(to_dip(l), true);
            return LRESULT(0);
        }
        WM_XBUTTONUP => {
            if hiword(w.0) == XBUTTON1 as u32 {
                vistas::go_back();
            } else {
                vistas::go_forward();
            }
            return LRESULT(1);
        }
        WM_CONTEXTMENU => {
            let sp = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
            let kb = sp.x == -1 && sp.y == -1;
            if !kb {
                // na área de arrastar da janela, fica o menu do sistema
                let mut cp = sp;
                let _ = ScreenToClient(h, &mut cp);
                let d = pt(cp.x as f32 / s().scale, cp.y as f32 / s().scale);
                if d.y < s().lay.toolbar_h && d.x >= s().lay.sidebar_w {
                    return DefWindowProcW(h, m, w, l);
                }
                if let Some(seg) = s().path_segs.iter().find(|g| inr(&g.rect, d)).map(|g| g.path.clone()) {
                    acoes::path_seg_menu(&seg, sp); // barra de caminho: o menu do trecho
                    return LRESULT(0);
                }
            }
            if s().rename_idx >= 0 {
                vistas::end_rename(true);
            }
            if !kb && s().view == View::Columns && !s().ql {
                // Colunas (Discord, build 69): botão direito num item da coluna da pasta aberta (ou de uma coluna da
                // esquerda) fechava a coluna, porque o hit_item só vê a coluna ativa e o vazio limpava a seleção. Como
                // no Mac: a coluna do item vira a ativa, ele fica selecionado e o menu é o dele, no ponto do clique
                let mut cp = sp;
                let _ = ScreenToClient(h, &mut cp);
                let d = pt(cp.x as f32 / s().scale, cp.y as f32 / s().scale);
                if inr(&content_rect(), d) && clique_outra_coluna(d, true) {
                    acoes::show_context_menu(sp, true, true);
                    return LRESULT(0);
                }
            }
            acoes::show_context_menu(sp, kb, false);
            return LRESULT(0);
        }
        WM_CAPTURECHANGED | WM_CANCELMODE if COL_SCROLL_DRAG.get().is_some() => {
            *COL_SCROLL_DRAG.get() = None;
            if m == WM_CANCELMODE && GetCapture() == h {
                let _ = ReleaseCapture();
            }
            invalidate();
            return LRESULT(0);
        }
        WM_MOUSEHWHEEL => {
            let mp = app2d::screen_to_client(h, l);
            let p = pt(mp.x as f32 / s().scale, mp.y as f32 / s().scale);
            if s().view == View::Columns && !s().ql && inr(&content_rect(), p) && col_max_x() > 0.0 {
                let delta = hiword(w.0) as u16 as i16 as f32;
                col_scroll_to(col_scroll_x() + col_wheel_delta(delta));
                invalidate();
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            on_wheel(h, w, l);
            return LRESULT(0);
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if w.0 == 0x12 {
                rodape::alt_path_down(); // VK_MENU
            }
            if handle_key(w.0 as u16, l.0) {
                return LRESULT(0);
            }
        }
        WM_KEYUP | WM_SYSKEYUP => {
            if w.0 == 0x12 {
                rodape::alt_path_up();
            }
        }
        WM_CHAR => {
            let c = w.0 as u16;
            if c < 32 {
                return LRESULT(0);
            }
            if power::overlay_char(c) {
                return LRESULT(0);
            }
            if s().go_open {
                painel::go_char(c);
            } else if s().rename_idx >= 0 {
                s().rename.on_char(c);
                invalidate();
            } else if s().pick_name_focus {
                s().pick_name.on_char(c);
                invalidate();
            } else if s().search_focus {
                s().search.on_char(c);
                busca::on_search_changed();
                invalidate();
            } else if !key(VK_CONTROL) && c != b' ' as u16 {
                if let Some(ch) = char::from_u32(c as u32) {
                    acoes::type_ahead(ch); // espaço é o Quick Look
                }
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            on_timer(h, w.0);
            return LRESULT(0);
        }
        // tema trocado nos Ajustes (comum::tema::avisar): o mesmo do temporizador que confere o tema, já
        _ if comum::tema::mudou(m) => {
            on_timer(h, T_TAHOE);
            let _ = InvalidateRect(h, None, FALSE);
            return LRESULT(0);
        }
        quicklook::WM_APP_QLTEXT => {
            // texto do Quick Look lido pela thread (load_ql_text, issue #117)
            quicklook::ql_text_chegou(w, l);
            return LRESULT(0);
        }
        WM_APP_THUMB => {
            let r = Box::from_raw(l.0 as *mut thumbs::Resultado);
            if w.0 == 0 || thumbs::finish(r.gen, &r.key) {
                if let Some(rt) = target_rt() {
                    take_thumb(&rt, *r);
                    invalidate();
                }
            }
            return LRESULT(0);
        }
        WM_APP_MEDIA => {
            media::on_event(w.0 as u32);
            invalidate();
            return LRESULT(0);
        }
        acoes::WM_APP_ZIPDONE => {
            let z = Box::from_raw(l.0 as *mut String);
            acoes::on_zip_done(w.0, *z);
            return LRESULT(0);
        }
        power::WM_APP_FOLDERSIZE => {
            power::on_foldersize_msg(l);
            return LRESULT(0);
        }
        power::WM_APP_GITSTATUS => {
            power::on_gitstatus_msg(l);
            return LRESULT(0);
        }
        fileops::WM_APP_FILEOP => {
            fileops::on_fileop_msg(h, w, l);
            return LRESULT(0);
        }
        WM_APP_WARMUP => {
            let file = s().items.iter().find(|e| !e.dir).map(|e| e.path.clone()).unwrap_or_default();
            shellmenu::warmup_async(profile_or_folder(), file); // sem travar a janela
            return LRESULT(0);
        }
        WM_APP_SEARCH => {
            busca::on_search_ready(w.0 as i32);
            return LRESULT(0);
        }
        WM_DEVICECHANGE => {
            // volume novo ou tirado: a barra lateral e "Este Computador" são relidos
            if w.0 == 0x8000 || w.0 == 0x8004 {
                set_timer(T_DRIVES, 300);
            }
            return LRESULT(1);
        }
        WM_APP_TAGS => {
            let r = Box::from_raw(l.0 as *mut Vec<(String, u32)>);
            if w.0 as u32 == listing::current_gen() {
                apply_tags(&r);
            }
            return LRESULT(0);
        }
        WM_APP_CHANGE => {
            let mut pidls: *mut *mut comum::windows::Win32::UI::Shell::Common::ITEMIDLIST = std::ptr::null_mut();
            let mut ev = 0i32;
            let lock = SHChangeNotification_Lock(HANDLE(w.0 as *mut c_void), l.0 as u32, Some(&mut pidls), Some(&mut ev));
            if !lock.0.is_null() {
                let _ = SHChangeNotification_Unlock(lock);
            }
            set_timer(T_RELOAD, 150); // agrupa rajadas de mudanças
            return LRESULT(0);
        }
        WM_EXITSIZEMOVE => {
            if !s().pick.on {
                opcoes::save_options();
            }
        }
        WM_APP_INFO => {
            get_info(vec![s().folder.clone()]);
            return LRESULT(0);
        }
        WM_RELEASE_RESERVE => {
            retire_spare(h);
            return LRESULT(0);
        }
        WM_APP_LIST => {
            let r = Box::from_raw(l.0 as *mut listing::ListResult);
            pasta::on_list_result(*r);
            return LRESULT(0);
        }
        WM_APP_WATCH => {
            let m = Box::from_raw(l.0 as *mut watch::WatchMsg);
            pasta::on_watch_msg(*m);
            return LRESULT(0);
        }
        WM_APP_TAGVIEW => {
            let r = Box::from_raw(l.0 as *mut listing::TagViewResult);
            vistas::on_tag_view_result(*r);
            return LRESULT(0);
        }
        WM_APP_SIDEBAR => {
            let r = Box::from_raw(l.0 as *mut listing::SidebarResult);
            lateral::on_sidebar_result(*r);
            return LRESULT(0);
        }
        WM_APP_CHILD => {
            let r = Box::from_raw(l.0 as *mut listing::ChildResult);
            vistas::on_child_result(*r);
            return LRESULT(0);
        }
        WM_APP_DRIVE => {
            let r = Box::from_raw(l.0 as *mut listing::DriveProbeResult);
            vistas::on_drive_probe(*r);
            return LRESULT(0);
        }
        WM_APP_WATCH_PIDL => {
            let r = Box::from_raw(l.0 as *mut pasta::WatchPidlResult);
            pasta::on_watch_pidl(*r);
            return LRESULT(0);
        }
        WM_COPYDATA => {
            if l.0 != 0 {
                return on_launch_request(&*(l.0 as *const COPYDATASTRUCT));
            }
            return LRESULT(0);
        }
        WM_CLOSE => {
            if s().pick.on {
                escolher::picker_cancel(); // bolinha vermelha no Abrir/Salvar = Cancelar
                return LRESULT(0);
            }
            opcoes::save_options();
            let _ = DestroyWindow(h);
            return LRESULT(0);
        }
        WM_DESTROY => {
            RESERVA.store(false, Ordering::Relaxed);
            thumbs::stop();
            busca::bump_search_gen();
            listing::cancel();
            listing::cancel_tag_view();
            listing::cancel_sidebar();
            listing::cancel_child();
            pasta::stop_watching();
            if let Some(sh) = SOMBRA.get().as_mut() {
                sh.destroy();
            }
            let _ = RevokeDragDrop(h);
            media::close();
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
fn apply_tags(r: &[(String, u32)]) {
    let m: std::collections::HashMap<&str, u32> = r.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    for e in s().all.iter_mut().chain(s().items.iter_mut()).chain(s().child_items.iter_mut()) {
        if let Some(t) = m.get(e.path.as_str()) {
            e.tags = *t;
        }
    }
    invalidate();
}
fn col_wheel_delta(delta: f32) -> f32 {
    delta / WHEEL_DELTA as f32 * 80.0
}

#[test]
fn horizontal_scroll_preserves_small_touchpad_deltas() {
    assert_eq!(col_wheel_delta(30.0), 20.0);
    assert_eq!(col_wheel_delta(-30.0), -20.0);
    assert_eq!(col_wheel_delta(120.0), 80.0);
}

static COL_SCROLL_DRAG: Global<Option<f32>> = Global::new(None);
/// arrastando a divisória das colunas (issue #60): (arrastando, x de onde começou, largura de quando começou)
static COL_DRAG: Global<(bool, f32, f32)> = Global::new((false, 0.0, 0.0));
/// lista: o botão desceu no espaço vazio de uma linha (fora do ícone e do nome); arrastando, vira retângulo de seleção
static PRESS_BAND: Global<bool> = Global::new(false);
/// lista: o ponto (tela, em DIP) está no ícone ou no texto do nome do item i (o que arrasta o item, como no Mac)
fn no_icone_ou_nome(i: usize, p: Ponto) -> bool {
    let icone = to_view(inflate(icon_doc(i), 2.0));
    if inr(&icone, p) {
        return true;
    }
    let l = to_view(label_doc(i));
    let tw = text_width(&s().items[i].label.clone(), &s().f.row.clone());
    p.y >= l.top && p.y < l.bottom && p.x >= l.left - 2.0 && p.x <= (l.left + tw + 4.0).min(l.right)
}
unsafe fn on_mouse_move(h: HWND, w: WPARAM, l: LPARAM) {
    let p = to_dip(l);
    if let Some(offset) = *COL_SCROLL_DRAG.get() {
        if let Some((track, thumb)) = col_scrollbar() {
            let travel = (track.right - track.left) - (thumb.right - thumb.left);
            if travel > 0.0 { col_scroll_to((p.x - offset - track.left) / travel * col_max_x()); }
            invalidate();
        }
        return;
    }
    if s().scroll_drag {
        rodape::scroll_to_thumb_y(p.y - s().scroll_drag_off);
        return;
    }
    let cd = *COL_DRAG.get();
    if cd.0 {
        let nw = (cd.2 + (p.x - cd.1)).clamp(col_lay::COL_MIN, col_lay::COL_MAX).round();
        if nw != col_lay::col_w() {
            col_lay::set_col_w(nw);
            invalidate();
        }
        return;
    }
    if s().side_resize {
        // largura da barra lateral (a área de conteúdo fica com pelo menos 320)
        let (cw, _) = client_dip();
        let max_w = lay::SIDEBAR_MAX.min(cw - 320.0);
        let nw = p.x.clamp(lay::SIDEBAR_MIN, lay::SIDEBAR_MIN.max(max_w)).round();
        if nw != s().lay.sidebar_w {
            s().lay.sidebar_w = nw;
            s().scroll = s().scroll.min(max_scroll());
            s().scroll_target = s().scroll;
            invalidate();
        }
        return;
    }
    {
        // mouse na borda direita: a barra aparece (e engorda), como no Mac
        let over = rodape::scroll_thumb().is_some_and(|(_, track)| inr(&track, p)) && !s().ql;
        if over != s().scroll_hover {
            s().scroll_hover = over;
            s().scroll_shown_at = GetTickCount();
            set_timer(T_SCROLLBAR, 50);
            invalidate();
        }
    }
    let (hs, ht, hl) = (hit_side_row(p), hit_tool(p), over_lights_area(p));
    if s().hover_title {
        s().hover_title = false;
        invalidate();
    }
    let ht2 = painel::hit_tab(p);
    if ht2 != s().hover_tab {
        s().hover_tab = ht2;
        invalidate();
    }
    if hs != s().hover_side || ht != s().hover_tool || hl != s().hover_lights {
        s().hover_side = hs;
        if ht != s().hover_tool {
            // a dica do botão da barra (mostrada pelo Shell; com as animações líquidas, a do rust-glass)
            comum::dica::quer(s().hwnd, &dica_ferramenta(ht));
        }
        s().hover_tool = ht;
        s().hover_lights = hl;
        invalidate();
    }
    if s().ql && inr(&quicklook::ql_panel(), p) {
        s().ql_mouse_at = GetTickCount(); // mostra os controles do vídeo
    }
    if s().ql_panning {
        quicklook::ql_pan_move(p);
    } else if s().ql_seek_drag {
        quicklook::ql_seek_at(p.x);
    } else if s().opt_slider_drag {
        opcoes::opt_slider(p.x);
    } else if s().side_press >= 0 && s().side[s().side_press as usize].fav >= 0 {
        // arrastando um favorito
        if !s().side_dragging && (p.y - s().side_press_pt.y).abs() > 4.0 {
            s().side_dragging = true;
        }
        if s().side_dragging {
            s().side_insert = fav_insert_at(p.y);
            invalidate();
        }
    } else if s().slider_drag {
        opcoes::set_icon_size_from_slider(p.x);
    } else if s().drag == Drag::Pending {
        let (dx, dy) = ((get_x_lparam(l) - s().drag_start_px.x).abs(), (get_y_lparam(l) - s().drag_start_px.y).abs());
        if dx > GetSystemMetrics(SM_CXDRAG) || dy > GetSystemMetrics(SM_CYDRAG) {
            if *PRESS_BAND.get() {
                // começou no espaço vazio de uma linha da lista: vira retângulo de seleção (band_start já marcado)
                *PRESS_BAND.get() = false;
                let _ = KillTimer(h, T_SLOWRENAME);
                s().band_mods = 0;
                s().band_base = vec![false; s().items.len()];
                s().drag = Drag::Band;
                update_band(p);
            } else {
                drop::start_drag_out();
            }
        }
    } else if s().drag == Drag::Band {
        update_band(p);
        let c = content_rect();
        if p.y < c.top + 48.0 || p.y > c.bottom - 48.0 {
            set_timer(T_AUTOSCROLL, 16);
        } else {
            kill_timer(T_AUTOSCROLL);
        }
    } else if w.0 & MK_LBUTTON.0 as usize != 0 && GetCapture() == h {
        // arrastar para selecionar texto: busca, renomear ou nome do Salvar como
        if s().search_focus {
            let tf = s().f.search.clone();
            s().search.click(app2d::dw(), &tf, p, true);
            invalidate();
        } else if s().rename_idx >= 0 {
            let tf = s().f.rename.clone();
            s().rename.click(app2d::dw(), &tf, p, true);
            invalidate();
        } else if s().pick_name_focus {
            let tf = s().f.search.clone();
            s().pick_name.click(app2d::dw(), &tf, p, true);
            invalidate();
        }
    }
}
/// Colunas: clique numa coluna que não é a ativa (as da esquerda ou a da pasta aberta, à direita) faz dela a coluna
/// ativa, com o item clicado selecionado. so_item (botão direito): só quando acertou um item; no vazio não mexe.
/// true = o clique foi dessa coluna e já foi tratado.
fn clique_outra_coluna(p: Ponto, so_item: bool) -> bool {
    let c = content_rect();
    for k in 0..s().col_trail.len() {
        let x = col_x(k);
        if p.x < x || p.x >= x + col_lay::col_w() {
            continue;
        }
        let cl = s().col_trail[k].clone();
        let j = ((p.y - c.top - 4.0 + cl.scroll) / col_lay::ROW_H) as i32;
        let acertou = j >= 0 && (j as usize) < cl.items.len();
        if so_item && !acertou {
            return false;
        }
        let pick = if acertou { cl.items[j as usize].path.clone() } else { cl.open.clone() };
        vistas::column_activate(k, &pick);
        return true;
    }
    let si = single_selected();
    let rx = active_col_x() + col_lay::col_w();
    if si >= 0 && s().items[si as usize].dir && p.x >= rx && p.x < rx + col_lay::col_w() {
        // coluna da direita (pasta aberta)
        let j = ((p.y - c.top - 4.0) / col_lay::ROW_H) as i32;
        let kids = vistas::child_items(&s().items[si as usize].path.clone());
        let pick = if j >= 0 && (j as usize) < kids.len() { kids[j as usize].name.clone() } else { String::new() };
        if so_item && pick.is_empty() {
            return false;
        }
        vistas::column_enter_select(si, false, &pick);
        invalidate();
        return !pick.is_empty() || s().loading;
    }
    false
}
unsafe fn on_lbutton_down(h: HWND, w: WPARAM, l: LPARAM) {
    comum::dica::quer(h, ""); // o clique esconde a dica, como no Mac: ela ficava por cima do que abria (issue #1103)
    let p = to_dip(l);
    if power::overlay_click(p) || painel::go_click(p) || quicklook::ql_click(p) || cover::cover_flow_click(p) || opcoes::view_opts_click(p) || escolher::picker_click(p) {
        return;
    }
    if !s().ql && s().view == View::Columns {
        if let Some((track, thumb)) = col_scrollbar() {
            if inr(&track, p) {
                let offset = if p.x >= thumb.left && p.x <= thumb.right { p.x - thumb.left } else { (thumb.right - thumb.left) / 2.0 };
                *COL_SCROLL_DRAG.get() = Some(offset);
                let travel = (track.right - track.left) - (thumb.right - thumb.left);
                if travel > 0.0 { col_scroll_to((p.x - offset - track.left) / travel * col_max_x()); }
                SetCapture(h);
                invalidate();
                return;
            }
        }
    }
    if !s().ql && na_divisoria_coluna(p) {
        // largura das colunas
        *COL_DRAG.get() = (true, p.x, col_lay::col_w());
        SetCapture(h);
        return;
    }
    if s().rename_idx >= 0 {
        if inr(&rename_rect(), p) {
            let tf = s().f.rename.clone();
            s().rename.click(app2d::dw(), &tf, p, w.0 & MK_SHIFT.0 as usize != 0);
            SetCapture(h); // arrastar para selecionar texto no nome
            invalidate();
            return;
        }
        vistas::end_rename(true);
    }
    if over_side_edge(p) && !s().ql {
        s().side_resize = true; // arrasta a borda da barra lateral
        SetCapture(h);
        return;
    }
    let light = hit_light(p);
    if light >= 0 {
        s().press_light = light;
        SetCapture(h);
        return;
    }
    let row = hit_side_row(p);
    if row >= 0 && s().side[row as usize].header {
        toggle_section(row as usize);
        invalidate();
        return;
    }
    if painel::tab_click(p, false) || painel::scope_click(p) {
        return;
    }
    if s().tag_view == VIEW_TRASH && p.x >= s().lay.sidebar_w && p.y >= top_h() - TRASH_BAR_H && p.y < top_h() {
        if inr(&painel::trash_empty_rect(), p) {
            s().trash_press = true;
            render_now();
            s().trash_press = false;
            empty_trash();
            invalidate();
        }
        return;
    }
    if row >= 0 {
        s().side_press = row;
        s().side_press_pt = p;
        s().side_dragging = false;
        SetCapture(h);
        return;
    }
    let t = hit_tool(p);
    if t == TB_SEARCH as i32 {
        let was_open = search_expanded();
        acoes::focus_search(true);
        if was_open {
            let tf = s().f.search.clone();
            s().search.click(app2d::dw(), &tf, p, w.0 & MK_SHIFT.0 as usize != 0);
            SetCapture(h);
        }
        invalidate();
        return;
    }
    if t >= 0 {
        s().press_tool = t; // age ao soltar, como botão
        SetCapture(h);
        invalidate();
        return;
    }
    if let Some(hc) = hit_header(p) {
        // cabeçalho da lista: ordena (de novo na mesma coluna inverte); datas e tamanhos: maior primeiro
        if hc == s().sort_col {
            s().sort_asc = !s().sort_asc;
        } else {
            s().sort_col = hc;
            s().sort_asc = matches!(hc, SortCol::Name | SortCol::Kind);
        }
        opcoes::resort();
        return;
    }
    if s().view == View::Icons && !s().pick.on && inr(&inflate(slider_rect(), 6.0), p) {
        s().slider_drag = true;
        SetCapture(h);
        opcoes::set_icon_size_from_slider(p.x);
        return;
    }
    if let Some(seg) = s().path_segs.iter().find(|g| inr(&g.rect, p)).map(|g| g.path.clone()) {
        // barra de caminho: um clique abre o trecho
        if !same_path(&seg, &s().folder) {
            navigate(&seg, true, "", false);
        }
        return;
    }
    if !s().ql {
        // barra de rolagem: arrasta o polegar (ou pula para o ponto clicado no trilho)
        if let Some((mut thumb, track)) = rodape::scroll_thumb() {
            if inr(&track, p) && (s().scroll_hover || GetTickCount().wrapping_sub(s().scroll_shown_at) < 1200) {
                if !inr(&thumb, p) {
                    rodape::scroll_to_thumb_y(p.y - (thumb.bottom - thumb.top) / 2.0);
                    if let Some((t2, _)) = rodape::scroll_thumb() {
                        thumb = t2;
                    }
                }
                s().scroll_drag = true;
                s().scroll_drag_off = p.y - thumb.top;
                SetCapture(h);
                invalidate();
                return;
            }
        }
    }
    if !inr(&content_rect(), p) {
        return;
    }
    acoes::focus_search(false);
    if s().view == View::Columns && clique_outra_coluna(p, false) {
        return;
    }
    // PR #481 (Jop3r): Shift+clique (sem Ctrl) estende a seleção, acerta a caixa inteira do item e não arrasta
    let ctrl = w.0 & MK_CONTROL.0 as usize != 0;
    let shift = w.0 & MK_SHIFT.0 as usize != 0 && !ctrl;
    let i = hit_item_ex(p, shift);
    s().drag_start_px = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
    *PRESS_BAND.get() = false;
    if i < 0 && s().view == View::Gallery {
        // sem retângulo de seleção na galeria
        invalidate();
        return;
    }
    let _ = KillTimer(h, T_SLOWRENAME);
    if i >= 0 {
        if shift {
            extend_click_selection(i);
            s().drag = Drag::None;
            invalidate();
            return;
        }
        let iu = i as usize;
        s().press_was_selected = s().items[iu].sel;
        s().press_was_only = s().items[iu].sel && sel_count() == 1;
        if ctrl {
            s().items[iu].sel = !s().items[iu].sel;
            s().focus = i;
            s().anchor = i;
        } else if !s().items[iu].sel {
            select_only(i);
        } else {
            s().focus = i;
        }
        s().press_item = i;
        s().drag = Drag::Pending;
        // lista: a linha inteira responde ao clique, então numa pasta cheia não sobrava vazio para o retângulo de
        // seleção (Discord, build 69: "selecionar vários com o mouse não funciona"). Como no Finder do Mac, arrastar a
        // partir do espaço da linha fora do ícone e do nome desenha o retângulo; no nome/ícone continua arrastando o item
        if s().view == View::List && !ctrl && !no_icone_ou_nome(iu, p) {
            *PRESS_BAND.get() = true;
            let c = content_rect();
            s().band_start = pt(p.x, p.y - c.top + s().scroll);
            s().band_end = s().band_start;
        }
    } else {
        s().band_mods = w.0 as u32 & (MK_CONTROL.0 | MK_SHIFT.0);
        if s().band_mods == 0 {
            clear_sel();
            s().focus = -1;
        }
        s().band_base = s().items.iter().map(|e| e.sel).collect();
        let c = content_rect();
        s().band_start = pt(p.x, p.y - c.top + s().scroll);
        s().band_end = s().band_start;
        s().drag = Drag::Band;
    }
    SetCapture(h);
    invalidate();
}
unsafe fn on_lbutton_up(h: HWND, w: WPARAM, l: LPARAM) {
    let p = to_dip(l);
    // confirma a seleção com a posição final do cursor: o último WM_MOUSEMOVE pode ter ficado
    // preso no timer de autoscroll, então o retângulo é recalculado antes de fechar o arraste
    if s().drag == Drag::Band {
        update_band(p);
    }
    if s().press_light >= 0 {
        let k = s().press_light;
        s().press_light = -1;
        let _ = ReleaseCapture();
        if hit_light(p) == k {
            match k {
                0 => {
                    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                1 if s().pick.on => {} // issue #169: Abrir/Salvar não minimiza (a bolinha amarela fica apagada)
                1 => {
                    let _ = ShowWindow(h, SW_MINIMIZE);
                }
                _ => toggle_max(h),
            }
        }
        return;
    }
    if COL_SCROLL_DRAG.get().take().is_some() {
        let _ = ReleaseCapture();
        invalidate();
        return;
    }
    if COL_DRAG.get().0 {
        COL_DRAG.get().0 = false;
        let _ = ReleaseCapture();
        opcoes::save_options();
        invalidate();
        return;
    }
    if s().slider_drag {
        s().slider_drag = false;
        let _ = ReleaseCapture();
        opcoes::save_options();
        return;
    }
    if s().side_resize {
        s().side_resize = false;
        let _ = ReleaseCapture();
        s().side_width_set = true;
        opcoes::save_options();
        return;
    }
    if s().scroll_drag {
        s().scroll_drag = false;
        let _ = ReleaseCapture();
        s().scroll_shown_at = GetTickCount();
        set_timer(T_SCROLLBAR, 50);
        invalidate();
        return;
    }
    if s().opt_slider_drag || s().ql_panning || s().ql_seek_drag {
        s().opt_slider_drag = false;
        s().ql_panning = false;
        s().ql_seek_drag = false;
        let _ = ReleaseCapture();
        return;
    }
    if s().side_press >= 0 {
        let row = s().side_press;
        s().side_press = -1;
        let _ = ReleaseCapture();
        if s().side_dragging {
            // favorito arrastado: muda de lugar
            s().side_dragging = false;
            let to = s().side_insert;
            s().side_insert = -1;
            if to >= 0 && (row as usize) < s().side.len() {
                lateral::move_favorite(s().side[row as usize].fav, to);
            }
            invalidate();
            return;
        }
        if (row as usize) < s().side.len() && hit_side_row(p) == row {
            acoes::focus_search(false);
            let e = s().side[row as usize].clone();
            if e.tag >= 0 {
                vistas::navigate_tag(e.tag);
            } else if !e.path.is_empty() {
                navigate(&e.path, true, "", false);
            }
        }
        return;
    }
    if s().press_tool >= 0 {
        let k = s().press_tool;
        s().press_tool = -1;
        let _ = ReleaseCapture();
        invalidate();
        if hit_tool(p) == k {
            acoes::tool_click(k as usize);
        }
        return;
    }
    let mods = w.0 & (MK_CONTROL.0 | MK_SHIFT.0) as usize != 0;
    // clique simples num item já selecionado (sem arrastar) deixa só ele selecionado
    if s().drag == Drag::Pending && s().press_was_selected && !mods {
        select_only(s().press_item);
    }
    // clique no nome do item que já era o único selecionado: renomeia depois de uma pausa, como no Finder
    let pi = s().press_item;
    if s().drag == Drag::Pending && s().press_was_only && !mods && pi >= 0 && (pi as usize) < s().items.len() && inr(&to_view(label_doc(pi as usize)), p) {
        s().slow_rename_idx = pi;
        set_timer(T_SLOWRENAME, GetDoubleClickTime() + 150);
    }
    s().drag = Drag::None;
    *PRESS_BAND.get() = false;
    kill_timer(T_AUTOSCROLL);
    if GetCapture() == h {
        let _ = ReleaseCapture();
    }
    invalidate();
}
unsafe fn on_wheel(h: HWND, w: WPARAM, l: LPARAM) {
    let delta = (hiword(w.0) as u16 as i16) as i32;
    let mp = app2d::screen_to_client(h, l);
    let p = pt(mp.x as f32 / s().scale, mp.y as f32 / s().scale);
    if quicklook::ql_wheel(p, delta) {
        return; // foto do Quick Look: zoom
    }
    let notches = delta as f32 / WHEEL_DELTA as f32;
    if s().view == View::Columns && !s().ql && inr(&content_rect(), p) && key(VK_SHIFT) && col_max_x() > 0.0 {
        col_scroll_to(col_scroll_x() - col_wheel_delta(delta as f32));
        invalidate();
        return;
    }
    if s().ql && !s().ql_closing && s().ql_text_shown {
        comum::liquido::rolar_campo(&mut s().ql_text_scroll, -notches * 51.0, s().ql_text_max, h); // texto do Quick Look (mola e elástico)
        invalidate();
        return;
    }
    if p.x < s().lay.sidebar_w {
        comum::liquido::rolar_campo(&mut s().side_scroll, -notches * 52.0, side_max_scroll(), h); // sobre a barra lateral: rola só ela (mola e elástico)
        invalidate();
        return;
    }
    if s().view == View::Gallery {
        comum::liquido::rolar_campo(&mut s().gallery_x, -notches * 80.0, gallery_max_x(), h); // a roda passa as miniaturas (mola e elástico)
        invalidate();
        return;
    }
    if s().view == View::Columns {
        // colunas da esquerda rolam sozinhas
        for k in 0..s().col_trail.len() {
            if p.x < col_x(k) || p.x >= col_x(k) + col_lay::col_w() {
                continue;
            }
            let c = content_rect();
            let max_s = (s().col_trail[k].items.len() as f32 * col_lay::ROW_H + 8.0 - (c.bottom - c.top)).max(0.0);
            s().col_trail[k].scroll = (s().col_trail[k].scroll - notches * 72.0).clamp(0.0, max_s);
            invalidate();
            return;
        }
        // issue #266: a roda sobre a coluna da pasta aberta (à direita da ativa) rolava a coluna de antes. Como no Mac
        // (rola a coluna embaixo do ponteiro): a pasta aberta vira a coluna ativa e é ela que rola
        let si = single_selected();
        let rx = active_col_x() + col_lay::col_w();
        if si >= 0 && s().items[si as usize].dir && p.x >= rx && p.x < rx + col_lay::col_w() && !vistas::child_items(&s().items[si as usize].path.clone()).is_empty() {
            vistas::column_enter(si, false);
        }
    }
    let notched = delta.abs() >= WHEEL_DELTA as i32 && delta.abs() % WHEEL_DELTA as i32 == 0;
    if comum::liquido::ligado() && notched {
        // "Animações líquidas": a lista e os ícones rolam numa mola do rust-glass com elástico nas pontas
        s().scroll_anim = false;
        comum::liquido::rolar_campo(&mut s().scroll, -notches * 90.0, max_scroll(), h);
        s().scroll_target = (s().scroll_target - notches * 90.0).clamp(0.0, max_scroll());
        s().scroll_shown_at = GetTickCount();
        set_timer(T_SCROLLBAR, 50);
    } else {
        scroll_by(-notches * 90.0, notched); // touchpad: segue o dedo sem animação
    }
    if s().drag == Drag::Band {
        update_band(cursor_dip());
    }
}
unsafe fn on_timer(h: HWND, id: usize) {
    match id {
        nuvem::TIMER => nuvem::tick(),
        graficos::T_GRAFICOS => graficos::temporizador(),
        T_ZIP => {
            // Uma pasta na nuvem pode demorar a responder antes do primeiro byte.
            // WM_APP_ZIPDONE encerra o timer ao terminar a tarefa.
            invalidate();
        }
        T_DRIVES => {
            let _ = KillTimer(h, T_DRIVES);
            lateral::build_sidebar();
            if s().tag_view == VIEW_COMPUTER {
                vistas::refresh_tag_view();
            }
            // a pasta aberta era da unidade tirada: vai para "Este Computador"
            if s().tag_view < 0 && !s().folder.is_empty() {
                if let Some(root) = crate::listing::drive_prefix_root(&s().folder) {
                    let letter = root.as_bytes()[0];
                    let bit = 1u32 << (letter - b'A');
                    let mask = comum::windows::Win32::Storage::FileSystem::GetLogicalDrives();
                    if mask & bit == 0 {
                        vistas::navigate_tag(VIEW_COMPUTER);
                    } else {
                        crate::listing::request_drive_probe(h, &root, true);
                    }
                }
            }
            invalidate();
        }
        T_TAHOE => {
            // tema mudou nos Ajustes do Sistema: troca Sequoia/Tahoe/Leopard sem reabrir
            let t = liquid_on();
            let l = leopard_theme();
            // System 1 ligado ou desligado: a faixa do título e a barra de ferramentas mudam de altura
            static S1_ANTES: AtomicBool = AtomicBool::new(false);
            let s1_mudou = S1_ANTES.swap(system1_theme(), Ordering::Relaxed) != system1_theme();
            if t != s().tahoe || l != s().cover_flow_leo() || s1_mudou {
                s().tahoe = t;
                s().dark = is_dark_mode();
                s().pack_bmps.clear();
                apply_window_theme();
                lateral::build_sidebar();
                invalidate();
            }
        }
        T_SLOWRENAME => {
            let _ = KillTimer(h, T_SLOWRENAME);
            let i = s().slow_rename_idx;
            if i >= 0 && (i as usize) < s().items.len() && s().items[i as usize].sel && sel_count() == 1 && s().rename_idx < 0 && GetCapture() != h && GetForegroundWindow() == h {
                vistas::start_rename(i);
            }
            s().slow_rename_idx = -1;
        }
        T_SCROLLBAR => {
            if GetTickCount().wrapping_sub(s().scroll_shown_at) > 1250 {
                let _ = KillTimer(h, T_SCROLLBAR);
            }
            invalidate();
        }
        T_AUTOSCROLL => {
            if s().drag != Drag::Band {
                let _ = KillTimer(h, T_AUTOSCROLL);
                return;
            }
            let p = cursor_dip();
            let cr = content_rect();
            let delta = band_autoscroll_delta(p.y, cr.top, cr.bottom);
            if delta != 0.0 {
                scroll_by(delta, false);
            }
            update_band(p);
        }
        T_REWATCH => {
            kill_timer(T_REWATCH);
            if !s().searching && s().tag_view < 0 && !s().folder.is_empty() {
                pasta::watch_folder();
                reload();
            }
        }
        T_RELOAD => {
            let _ = KillTimer(h, T_RELOAD);
            reload();
        }
        T_SEARCH => busca::run_search(),
        T_WARMUP => {
            let _ = KillTimer(h, T_WARMUP);
            let _ = PostMessageW(h, WM_APP_WARMUP, WPARAM(0), LPARAM(0));
        }
        T_FRENTE => {
            // a janela nova se defende por uns segundos de quem roubar a frente (sem insistir se o usuário clicou)
            for vk in [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_MENU, VK_CONTROL, VK_LWIN, VK_RWIN, VK_TAB, VK_ESCAPE] {
                if GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000 != 0 {
                    s().frente_input = true;
                }
            }
            if (GetTickCount().wrapping_sub(s().frente_ate) as i32) >= 0 || s().frente_input || !IsWindowVisible(h).as_bool() {
                let _ = KillTimer(h, T_FRENTE);
                return;
            }
            let fg = GetForegroundWindow();
            let mut pergunta = false;
            if !fg.0.is_null() {
                let mut fc = [0u16; 64];
                let n = GetClassNameW(fg, &mut fc);
                let cls = String::from_utf16_lossy(&fc[..n as usize]);
                pergunta = cls == "#32770" || cls == "OperationStatusWindow" || GetWindowLongW(fg, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            }
            // outro Finder veio para a frente depois deste (várias aberturas seguidas): ele é o mais novo, este não
            // briga por ela (antes as janelas trocavam a frente entre si por 3 s, com AttachThreadInput a cada 100 ms)
            let outro_finder = !fg.0.is_null() && fg != h && {
                let mut fc = [0u16; 64];
                let n = GetClassNameW(fg, &mut fc);
                String::from_utf16_lossy(&fc[..n as usize]) == "ArquivosJanela"
            };
            if pergunta || outro_finder {
                let _ = KillTimer(h, T_FRENTE);
                return;
            }
            if !fg.0.is_null() && fg != h && GetAncestor(fg, GA_ROOTOWNER) != h {
                bring_to_front(h);
            }
        }
        T_MEDIA => {
            // quadros do vídeo; tempo da música ~5x por segundo
            static LAST: Global<u32> = Global::new(0);
            if !media::active() || media::failed() {
                let _ = KillTimer(h, T_MEDIA);
                invalidate();
                return;
            }
            if let Some(rt) = target_rt() {
                let fresh = media::update_frame(&rt);
                if fresh || GetTickCount().wrapping_sub(*LAST.get()) > 200 {
                    *LAST.get() = GetTickCount();
                    invalidate();
                }
            }
        }
        T_CARET => {
            s().caret_on = !s().caret_on;
            invalidate();
        }
        T_QL => {
            if !s().ql || (!s().ql_closing && GetTickCount().wrapping_sub(s().ql_opened_at) > if comum::liquido::em_tudo() { 900 } else { 260 }) {
                let _ = KillTimer(h, T_QL);
            }
            invalidate();
        }
        _ => {}
    }
}
impl S {
    /// o Cover Flow só existe no Leopard: serve para notar a troca de tema
    fn cover_flow_leo(&self) -> bool {
        !self.tahoe && leopard_theme_cached()
    }
}
static LEO_ANTES: AtomicBool = AtomicBool::new(false);
fn leopard_theme_cached() -> bool {
    LEO_ANTES.load(Ordering::Relaxed)
}
unsafe fn bring_to_front(h: HWND) {
    let fg = GetForegroundWindow();
    // janela da frente travada (ex.: outro Finder ainda abrindo): AttachThreadInput com ela travaria este também
    let ft = if fg.0.is_null() || IsHungAppWindow(fg).as_bool() { 0 } else { GetWindowThreadProcessId(fg, None) };
    let me = GetCurrentThreadId();
    if ft != 0 && ft != me {
        let _ = AttachThreadInput(me, ft, true);
    }
    let _ = SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
    let _ = SetForegroundWindow(h);
    let _ = SetActiveWindow(h);
    let _ = SetFocus(h);
    if ft != 0 && ft != me {
        let _ = AttachThreadInput(me, ft, false);
    }
}
// ---------------------------------------------------------------------------
// inicialização: o pedido (linha de comando), a posição da janela, aplicar
#[derive(Default)]
struct Launch {
    start: String,
    search_arg: String,
    ql_arg: String,
    select_arg: String,
    /// --selecionar <caminho completo>: abre a pasta de cima com o item selecionado ("Mostrar no Finder")
    revelar: String,
    start_tag: i32,
    search_scope: i32,
    extra_tabs: Vec<String>,
    spotlight: bool,
    info: bool,
    abrir: bool,
}
// ---- a reserva: um Finder já pronto e escondido, mantido pelo Shell (WacOSFinder --reserva), que recebe o pedido por
// WM_COPYDATA ('ARQV') e vira um Finder de verdade com aquela linha de comando: a janela aparece na hora
const RESERVA_TITLE: &str = "\u{200B}ArquivosReserva";
const COPY_LAUNCH: usize = 0x4152_5156; // 'ARQV'
static RESERVA: AtomicBool = AtomicBool::new(false);
// Do not save an unused reserve's layout via WM_CLOSE. Destroy its window
// on the owning thread so WM_DESTROY revokes drag/drop before OLE shuts down.
unsafe fn retire_spare(h: HWND) {
    if release_spare(em_reserva(), IsWindowVisible(h).as_bool()) {
        RESERVA.store(false, Ordering::Relaxed);
        let _ = DestroyWindow(h);
    }
}

fn release_spare(reserve: bool, visible: bool) -> bool {
    reserve && !visible
}

#[test]
fn release_never_closes_a_claimed_or_visible_finder() {
    assert!(release_spare(true, false));
    assert!(!release_spare(true, true));
    assert!(!release_spare(false, false));
    assert!(!release_spare(false, true));
}

#[cfg(test)]
#[test]
#[ignore = "requires a Windows desktop"]
fn reserve_shutdown_destroys_only_an_unclaimed_window() {
    let _guard = estado::TEST_UI.lock().unwrap_or_else(|e| e.into_inner());
    assert!(app2d::init());
    let (fonts, ui, icons, body) = create_formats();
    estado::init(fonts, ui, icons, body);
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            hInstance: hi,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: w!("FinderTestSpareExit"),
            ..Default::default()
        };
        assert_ne!(RegisterClassExW(&wc), 0);
        let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, wc.lpszClassName, w!(""), WS_OVERLAPPEDWINDOW, 0, 0, 960, 640, None, None, hi, None).unwrap();
        s().hwnd = h;
        app2d::s().wnd = h;
        let workers = thumbs::start(h, WM_APP_THUMB);
        RESERVA.store(false, Ordering::Relaxed);
        SendMessageW(h, WM_RELEASE_RESERVE, WPARAM(0), LPARAM(0));
        assert!(IsWindow(h).as_bool(), "stale release closed a claimed window");
        RESERVA.store(true, Ordering::Relaxed);
        SendMessageW(h, WM_RELEASE_RESERVE, WPARAM(0), LPARAM(0));
        let destroyed = !IsWindow(h).as_bool();
        let stopped = workers.wait(2000);
        if !destroyed {
            DestroyWindow(h).unwrap();
        }
        let mut msg = MSG::default();
        assert!(PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_REMOVE).as_bool());
        s().hwnd = HWND::default();
        app2d::s().wnd = HWND::default();
        assert!(destroyed, "reserve skipped WM_DESTROY before quitting");
        assert!(stopped, "thumbnail workers still waiting after WM_DESTROY");
        assert!(!em_reserva());
    }
}

pub fn em_reserva() -> bool {
    RESERVA.load(Ordering::Relaxed)
}
/// os argumentos de uma linha de comando inteira (sem o exe)
fn args_da_linha(cmd: &str) -> Vec<String> {
    unsafe {
        let mut n = 0i32;
        let p = CommandLineToArgvW(pc(&wz(cmd)), &mut n);
        if p.is_null() {
            return Vec::new();
        }
        let v: Vec<String> = (0..n as usize).map(|i| (*p.add(i)).to_string().unwrap_or_default()).skip(1).collect();
        let _ = LocalFree(HLOCAL(p as *mut _));
        v
    }
}
/// A reserva recebe um pedido: vira um Finder de verdade com aquela linha de comando
unsafe fn on_launch_request(cd: &COPYDATASTRUCT) -> LRESULT {
    if cd.dwData == COPY_REVELAR && !cd.lpData.is_null() {
        let w16 = std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2);
        let caminho = String::from_utf16_lossy(w16).trim_end_matches('\0').to_string();
        return if revelar_aqui(&caminho) { LRESULT(comum::windows::Win32::System::Threading::GetCurrentProcessId() as isize) } else { LRESULT(0) };
    }
    if (cd.dwData != COPY_LAUNCH && cd.dwData != COPY_REPETIDO) || cd.lpData.is_null() {
        return LRESULT(0);
    }
    if cd.dwData == COPY_REPETIDO || !em_reserva() {
        // já não é a reserva (outro pedido chegou junto e ficou na fila) ou a pergunta "é o mesmo pedido de agora há
        // pouco?": se for, esta janela vem para a frente e quem pediu sai; senão 0 e ele abre a janela dele
        let w16 = std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2);
        let cmd = String::from_utf16_lossy(w16).trim_end_matches('\0').to_string();
        return if pedido_repetido(&cmd) { LRESULT(comum::windows::Win32::System::Threading::GetCurrentProcessId() as isize) } else { LRESULT(0) };
    }
    {
        // issue #346: a reserva nasceu antes de a pessoa trocar o idioma e abria o Finder no idioma antigo. Idioma
        // mudou: recusa (quem pediu abre um Finder novo, já no idioma certo) e sai; o Shell prepara outra reserva
        let antes = comum::idioma::current();
        comum::idioma::reload();
        if comum::idioma::current() != antes {
            eprintln!("reserva: o idioma mudou desde que ela abriu; saindo para o Shell preparar outra");
            retire_spare(s().hwnd);
            return LRESULT(0);
        }
    }
    let w16 = std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2);
    let cmd = String::from_utf16_lossy(w16).trim_end_matches('\0').to_string();
    let t0 = std::time::Instant::now();
    opcoes::load_options(); // opções atuais (visão, ícones, barra lateral, janela) antes dos argumentos do pedido
    crate::rodape::sync_footer_h();
    let args = args_da_linha(&cmd);
    let mut l = parse_launch(&args);
    let mut st = l.start.clone();
    escolher::picker_recall(&mut st);
    l.start = st;
    RESERVA.store(false, Ordering::Relaxed);
    marcar_pedido(&args);
    let h = s().hwnd;
    let _ = SetWindowTextW(h, w!("Finder"));
    if !resolve_start(&mut l) {
        let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        return LRESULT(comum::windows::Win32::System::Threading::GetCurrentProcessId() as isize);
    }
    picker_layout();
    let r = arrange();
    let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
    apply_launch(&l);
    // Desenha a pasta pedida antes de aparecer.
    paint();
    let _ = ShowWindow(h, SW_SHOWNORMAL);
    garante_aberta(h);
    bring_to_front(h);
    let _ = UpdateWindow(h);
    sombra_update();
    ampliacao::revelar(h); // já desenhada: o Shell anima agora
    if !s().pick.on {
        s().frente_input = false;
        s().frente_ate = GetTickCount() + 3000;
        SetTimer(h, T_FRENTE, 100, None);
    }
    eprintln!("reserva usada: {cmd} (janela na tela em {} ms)", t0.elapsed().as_millis());
    LRESULT(comum::windows::Win32::System::Threading::GetCurrentProcessId() as isize)
}
/// Issue #505: o 1º ShowWindow de um processo troca o pedido pelo do STARTUPINFO de quem abriu (STARTF_USESHOWWINDOW);
/// aberto por um lançador que pede minimizado (ShellExecute com SW_SHOWMINNOACTIVE, o Finder como gerenciador de
/// arquivos padrão), o Finder abria sempre minimizado. O 2º pedido é respeitado: volta ao normal.
unsafe fn garante_aberta(h: HWND) {
    if IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() {
        let _ = ShowWindow(h, SW_RESTORE);
        let _ = ShowWindow(h, SW_SHOWNORMAL);
    }
}
/// Antes de tudo: se há uma reserva pronta, entrega o pedido a ela e (no modo escolher) espera ela terminar para
/// devolver o mesmo código de saída. Custa só abrir e fechar este processo. None: sem reserva (segue normal)
fn forward_to_reserve() -> Option<i32> {
    let cmd = unsafe { comum::windows::Win32::System::Environment::GetCommandLineW().to_string().unwrap_or_default() };
    // --teste-comprimir também: repassado, a reserva abria uma janela do Finder com a pasta do teste em vez de comprimir
    if ["--reserva", "--marcar", "--padrao", "--info-admin", "--info-arquivo", "--info-arquivos", "--foto", "--info-foto", "--teste-busca", "--teste-comprimir"].iter().any(|k| cmd.contains(k)) {
        return None; // administrador: nunca a reserva (ela não é elevada); foto e testes: sem janela
    }
    let escolher = cmd.contains("--escolher"); // Abrir/Salvar: sempre uma janela própria, sem fila nem repetição
    unsafe {
        if !escolher {
            pegar_trava();
            if repetido_em_outra_janela(&cmd) {
                soltar_trava();
                return Some(0);
            }
            if let Some(c) = revelar_do_pedido(&args_da_linha(&cmd)) {
                if revelar_em_janela_aberta(&c) {
                    soltar_trava();
                    return Some(0);
                }
            }
        }
        // sem reserva: segue normal, ainda com a trava (solta quando a janela aparecer)
        let spare = FindWindowW(w!("ArquivosJanela"), pc(&wz(RESERVA_TITLE))).ok()?;
        let mut pid = 0u32;
        GetWindowThreadProcessId(spare, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid); // fomos abertos pelo usuário: passamos a vez para a reserva
        let hp = comum::windows::Win32::System::Threading::OpenProcess(comum::windows::Win32::System::Threading::PROCESS_SYNCHRONIZE | comum::windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok();
        let w16 = wz(&cmd);
        let cd = COPYDATASTRUCT { dwData: COPY_LAUNCH, cbData: (w16.len() * 2) as u32, lpData: w16.as_ptr() as *mut _ };
        let mut r = 0usize;
        // Ableton (10/12): duas janelas de Salvar. A reserva tinha acabado de abrir e ainda se preparava: o pedido esgotava
        // os 3 s, este processo abria a janela dele e a reserva, depois, atendia o pedido que ficou na fila dela (a
        // segunda janela). Agora primeiro só pergunta se ela responde (sem pedido nenhum na fila); respondendo, o
        // pedido vai com prazo longo, e quem decide é a resposta dela
        if SendMessageTimeoutW(spare, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 3000, None).0 == 0 {
            if let Some(h) = hp {
                let _ = CloseHandle(h);
            }
            return None;
        }
        if SendMessageTimeoutW(spare, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 30000, Some(&mut r)).0 == 0 || r == 0 {
            if let Some(h) = hp {
                let _ = CloseHandle(h);
            }
            return None;
        }
        soltar_trava(); // a reserva já marcou o pedido: o próximo igual vai para ela
        let Some(hp) = hp else { return Some(0) };
        if !escolher {
            let _ = CloseHandle(hp);
            return Some(0);
        }
        // a janela de Abrir/Salvar: o resultado é o código de saída
        let _ = comum::windows::Win32::System::Threading::WaitForSingleObject(hp, u32::MAX);
        let mut code = 1u32;
        let _ = comum::windows::Win32::System::Threading::GetExitCodeProcess(hp, &mut code);
        let _ = CloseHandle(hp);
        Some(code as i32)
    }
}
// ---- uma abertura por vez, e o mesmo pedido repetido logo em seguida não abre outra janela
// O duplo clique no ícone do Finder no Dock (o 1º clique abre, o 2º chega antes de a janela nova ser vista) e
// várias aberturas seguidas abriam uma janela por pedido, e muitas juntas brigavam pela frente até travar. Agora quem
// abre pega a trava "abrindo" (um por vez, com prazo: nunca espera para sempre), pergunta às janelas do Finder se o
// mesmo pedido acabou de ser atendido (DEDUP_MS) e, se sim, só traz aquela janela para a frente e sai.
const COPY_REPETIDO: usize = 0x4152_5144; // 'ARQD'
const DEDUP_MS: u32 = 1500;
static STANDALONE: AtomicBool = AtomicBool::new(false);
/// o último pedido que esta janela atendeu: (argumentos normalizados, hora)
static ULTIMO: Global<(String, u32)> = Global::new((String::new(), 0));
/// o mutex "abrindo" deste processo, enquanto ele o tem
static TRAVA: Global<isize> = Global::new(0);
fn chave_pedido(args: &[String]) -> String {
    let v: Vec<String> = args.iter().map(|a| a.trim().trim_end_matches('"').trim_end_matches('\\').to_lowercase()).filter(|a| !a.is_empty()).collect();
    v.join("\u{1}")
}
fn marcar_pedido(args: &[String]) {
    *ULTIMO.get() = (chave_pedido(args), unsafe { GetTickCount() }.max(1));
}
/// este pedido é o mesmo que esta janela atendeu agora há pouco? Se for, ela vem para a frente
unsafe fn pedido_repetido(cmd: &str) -> bool {
    let h = s().hwnd;
    let (k, t) = ULTIMO.get().clone();
    if STANDALONE.load(Ordering::Relaxed) || em_reserva() || s().pick.on || h.0.is_null() || t == 0 || GetTickCount().wrapping_sub(t) > DEDUP_MS || !IsWindowVisible(h).as_bool() {
        return false;
    }
    if chave_pedido(&args_da_linha(cmd)) != k {
        return false;
    }
    if IsIconic(h).as_bool() {
        let _ = ShowWindow(h, SW_RESTORE);
    }
    bring_to_front(h);
    eprintln!("pedido repetido em {} ms: esta janela vem para a frente em vez de abrir outra ({cmd})", GetTickCount().wrapping_sub(t));
    true
}
unsafe fn pegar_trava() {
    use comum::windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
    let Ok(m) = CreateMutexW(None, false, w!("Local\\WacOSFinderAbrindo")) else { return };
    // WAIT_OBJECT_0 (0) ou WAIT_ABANDONED (0x80: quem tinha saiu no meio): é nossa. Prazo: segue sem ela
    let r = WaitForSingleObject(m, 4000).0;
    if r == 0 || r == 0x80 {
        *TRAVA.get() = m.0 as isize;
    } else {
        let _ = CloseHandle(m);
    }
}
fn soltar_trava() {
    let t = std::mem::take(TRAVA.get());
    if t != 0 {
        unsafe {
            let m = HANDLE(t as *mut c_void);
            let _ = comum::windows::Win32::System::Threading::ReleaseMutex(m);
            let _ = CloseHandle(m);
        }
    }
}
// ---- "Mostrar no Finder" (--selecionar <caminho>) com a pasta já aberta numa janela: como no Mac, é ela que vem para a
// frente com o item selecionado, em vez de abrir outra janela igual
const COPY_REVELAR: usize = 0x4152_5153; // 'ARQS'
/// o caminho do --selecionar (só o caminho inteiro: o --selecionar=<nome> é para a pasta pedida junto)
fn revelar_do_pedido(args: &[String]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        let v = if a.eq_ignore_ascii_case("--selecionar") {
            i += 1;
            args.get(i).cloned().unwrap_or_default()
        } else if let Some(v) = a.strip_prefix("--selecionar=") {
            v.to_string()
        } else {
            String::new()
        };
        if v.contains('\\') {
            return Some(v);
        }
        i += 1;
    }
    None
}
/// esta janela mostra a pasta do item? Então seleciona o item e vem para a frente
unsafe fn revelar_aqui(caminho: &str) -> bool {
    let h = s().hwnd;
    if em_reserva() || s().pick.on || h.0.is_null() || !IsWindowVisible(h).as_bool() || s().tag_view >= 0 || s().searching || s().view == View::Columns {
        return false;
    }
    let Some((pasta, nome)) = split_revelar(caminho) else { return false };
    if s().loading || !same_path(&pasta, &s().folder) {
        return false;
    }
    if nome.is_empty() {
        clear_sel();
    } else if let Some(i) = s().items.iter().position(|e| same_path(&e.name, &nome)) {
        select_only(i as i32);
    } else {
        navigate(&pasta, false, &nome, false); // item novo (a lista ainda não o tem): relê a pasta e seleciona
    }
    if IsIconic(h).as_bool() {
        let _ = ShowWindow(h, SW_RESTORE);
    }
    bring_to_front(h);
    invalidate();
    // quem pediu (o Shell, trocando o Explorador) confere com COPY_REPETIDO que o pedido foi atendido aqui
    marcar_pedido(&["--selecionar".to_string(), caminho.to_string()]);
    eprintln!("revelar: {caminho} na janela já aberta");
    true
}
/// pergunta a cada janela visível do Finder se ela já mostra a pasta do item
unsafe fn revelar_em_janela_aberta(caminho: &str) -> bool {
    let w16 = wz(caminho);
    let mut o = FindWindowExW(None, None, w!("ArquivosJanela"), PCWSTR::null()).unwrap_or_default();
    let mut n = 0;
    while !o.0.is_null() && n < 64 {
        n += 1;
        if IsWindowVisible(o).as_bool() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(o, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            let cd = COPYDATASTRUCT { dwData: COPY_REVELAR, cbData: (w16.len() * 2) as u32, lpData: w16.as_ptr() as *mut _ };
            let mut r = 0usize;
            if SendMessageTimeoutW(o, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 500, Some(&mut r)).0 != 0 && r != 0 {
                return true;
            }
        }
        o = FindWindowExW(None, o, w!("ArquivosJanela"), PCWSTR::null()).unwrap_or_default();
    }
    false
}
/// pergunta a cada janela visível do Finder se ela acabou de atender este mesmo pedido
unsafe fn repetido_em_outra_janela(cmd: &str) -> bool {
    let w16 = wz(cmd);
    let mut o = FindWindowExW(None, None, w!("ArquivosJanela"), PCWSTR::null()).unwrap_or_default();
    let mut n = 0;
    while !o.0.is_null() && n < 64 {
        n += 1;
        if IsWindowVisible(o).as_bool() {
            let mut pid = 0u32;
            GetWindowThreadProcessId(o, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid); // fomos abertos pelo usuário: ela pode vir para a frente
            let cd = COPYDATASTRUCT { dwData: COPY_REPETIDO, cbData: (w16.len() * 2) as u32, lpData: w16.as_ptr() as *mut _ };
            let mut r = 0usize;
            if SendMessageTimeoutW(o, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 500, Some(&mut r)).0 != 0 && r != 0 {
                return true;
            }
        }
        o = FindWindowExW(None, o, w!("ArquivosJanela"), PCWSTR::null()).unwrap_or_default();
    }
    false
}
fn parse_launch(args: &[String]) -> Launch {
    let mut l = Launch { start_tag: -1, ..Default::default() };
    let mut a = 0;
    let next = |a: &mut usize| -> String {
        *a += 1;
        args.get(*a).cloned().unwrap_or_default()
    };
    while a < args.len() {
        let x = args[a].to_lowercase();
        match x.as_str() {
            "--abrir" => l.abrir = true,
            "--etiqueta" => l.start_tag = next(&mut a).parse::<i32>().unwrap_or(0) % tags::COUNT as i32,
            "--lista" => s().view = View::List,
            "--colunas" => s().view = View::Columns,
            "--galeria" => s().view = View::Gallery,
            "--grupos" => {
                s().group_by = GroupBy::Kind;
                s().group_main = GroupBy::Kind
            }
            "--opcoes" => s().view_opts = true,
            "--info" => l.info = true,
            "--aba" => l.extra_tabs.push(next(&mut a)),
            "--ql" => l.ql_arg = next(&mut a),
            "--buscar" => l.search_arg = next(&mut a),
            "--buscar-aqui" => {
                l.search_arg = next(&mut a);
                l.search_scope = 1
            }
            "--spotlight" => l.spotlight = true,
            "--escolher" => {
                s().pick.on = true;
                s().exit_code = 1; // fechar a janela = cancelar
                let m = next(&mut a);
                s().pick.mode = match m.as_str() {
                    "salvar" => 1,
                    "pasta" => 2,
                    _ => 0,
                };
            }
            "--multi" => s().pick.multi = true,
            "--pasta-fixa" => s().pick.fixed = true,
            "--sem-confirmar" => s().pick.overwrite = false,
            "--tipos" => {
                // "Texto|*.txt||Todos|*.*"
                for one in next(&mut a).split("||") {
                    if let Some((n, sp)) = one.split_once('|') {
                        s().pick.types.push((n.into(), sp.into()));
                    }
                }
            }
            "--tipo" => s().pick.type_ = next(&mut a).parse().unwrap_or(0),
            "--nome" => {
                let n = next(&mut a);
                s().pick_name.set_text(&n, true)
            }
            "--ok" => s().pick.ok = next(&mut a),
            "--ext" => s().pick.ext = next(&mut a),
            "--resultado" => s().pick.result = next(&mut a),
            "--pai" => s().pick.owner = HWND(next(&mut a).parse::<usize>().unwrap_or(0) as *mut c_void),
            "--selecionar" => {
                let v = next(&mut a);
                if v.contains('\\') {
                    l.revelar = v;
                } else {
                    l.select_arg = v;
                }
            }
            _ => {
                if let Some(v) = args[a].strip_prefix("--selecionar=") {
                    // só o nome (na pasta pedida) ou o caminho inteiro
                    if v.contains('\\') {
                        l.revelar = v.into();
                    } else {
                        l.select_arg = v.into();
                    }
                } else if !args[a].starts_with("--") {
                    l.start = args[a].clone();
                }
            }
        }
        a += 1;
    }
    if let Some((pasta, nome)) = split_revelar(&l.revelar) {
        l.start = pasta;
        l.select_arg = nome;
    }
    l
}
/// "C:\x\y.txt" -> ("C:\x", "y.txt"); "C:\x.txt" -> ("C:\", "x.txt"); a raiz de um disco abre ela mesma
fn split_revelar(caminho: &str) -> Option<(String, String)> {
    let c = caminho.trim().trim_matches('"');
    if c.is_empty() {
        return None;
    }
    let sem_barra = c.trim_end_matches('\\');
    let Some(k) = sem_barra.rfind('\\') else {
        // "D:" ou "D:\": o disco
        return Some((format!("{sem_barra}\\"), String::new()));
    };
    let mut pasta = sem_barra[..k].to_string();
    if pasta.len() == 2 && pasta.ends_with(':') {
        pasta.push('\\');
    }
    if pasta.is_empty() || pasta == "\\" {
        return None; // "\\servidor" sozinho: nada a separar
    }
    Some((pasta, sem_barra[k + 1..].to_string()))
}
#[test]
fn split_revelar_separa_pasta_e_nome() {
    assert_eq!(split_revelar(r"C:\x\y.txt"), Some((r"C:\x".into(), "y.txt".into())));
    assert_eq!(split_revelar(r"C:\y.txt"), Some((r"C:\".into(), "y.txt".into())));
    assert_eq!(split_revelar(r"C:\x\pasta\"), Some((r"C:\x".into(), "pasta".into())));
    assert_eq!(split_revelar(r"D:\"), Some((r"D:\".into(), String::new())));
    assert_eq!(split_revelar(r"\\srv\share\a.txt"), Some((r"\\srv\share".into(), "a.txt".into())));
    assert_eq!(split_revelar(""), None);
}
/// false: não é pasta nossa (pasta especial etc.) e foi repassado ao Explorador
fn resolve_start(l: &mut Launch) -> bool {
    let st = &mut l.start;
    while st.ends_with('"') {
        st.pop(); // "D:\" vem como D:" (a barra final escapa a aspa na linha de comando)
    }
    let low = st.to_lowercase();
    if ["::{20d04fe0-3aea-1069-a2d8-08002b30309d}", "shell:::{20d04fe0-3aea-1069-a2d8-08002b30309d}", "shell:mycomputerfolder", "shell:thispcdesktopfolder"].contains(&low.as_str()) {
        l.start_tag = VIEW_COMPUTER;
        st.clear();
    }
    if ["shell:recyclebinfolder", "::{645ff040-5081-101b-9f08-00aa002f954e}", "shell:::{645ff040-5081-101b-9f08-00aa002f954e}", "--lixeira"].contains(&low.as_str()) {
        l.start_tag = VIEW_TRASH;
        st.clear();
    }
    if low.starts_with("shell:") {
        // shell:Downloads, shell:Personal... viram a pasta de verdade
        let w = wz(st);
        unsafe {
            let mut pidl: *mut comum::windows::Win32::UI::Shell::Common::ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(pc(&w), None, &mut pidl, 0, None).is_ok() {
                let mut real = [0u16; 260];
                if SHGetPathFromIDListW(pidl, &mut real).as_bool() {
                    *st = from_w(&real);
                }
                CoTaskMemFree(Some(pidl as *const c_void));
            }
        }
    }
    if st.len() == 2 && st.ends_with(':') {
        st.push('\\');
    }
    if st.is_empty() {
        *st = known_folder(&FOLDERID_Profile);
    }
    let p = std::path::PathBuf::from(&*st);
    if p.is_file() && l.abrir && !modo_foto() && acoes::is_zip(st) {
        // GitLab #6: "Abrir com > Finder" num .zip expande ao lado (pasta com o nome do zip) e abre o resultado, como o
        // Finder do C++ (build-65 e antes); o porte em Rust mandava para o Explorador
        if let Some(d) = acoes::expand_one(st) {
            *st = d;
            if std::path::Path::new(&*st).is_dir() {
                return true;
            }
            l.abrir = false; // o zip tinha um arquivo só: abre a pasta com ele selecionado
        }
    }
    let p = std::path::PathBuf::from(&*st);
    if p.is_file() {
        if l.abrir && !modo_foto() {
            if acoes::is_archive(st) && acoes::launch_archive("--open", std::slice::from_ref(st)) {
                return false;
            }
            // "abrir" um arquivo que o Windows trata como pasta (.zip, .cab, .iso...): o Explorador abre
            shell_open("explorer.exe", Some(&format!("\"{st}\"")));
            return false;
        }
        // arquivo: abre a pasta com ele selecionado
        let k = st.rfind('\\').unwrap_or(0);
        l.select_arg = st[k + 1..].to_string();
        st.truncate(k);
        if st.len() == 2 {
            st.push('\\');
        }
        return true;
    }
    if !p.is_dir() {
        if !modo_foto() {
            shell_open("explorer.exe", Some(&format!("\"{st}\""))); // pastas especiais ficam com o Explorador
        }
        return false;
    }
    true
}
fn apply_launch(l: &Launch) {
    if l.start_tag >= 0 {
        vistas::navigate_tag_ex(l.start_tag, false);
    } else {
        navigate(&l.start, false, &l.select_arg, false);
    }
    for t in &l.extra_tabs {
        painel::new_tab(t);
    }
    if l.spotlight {
        acoes::focus_search(true);
    }
    if l.info && !modo_foto() {
        unsafe {
            let _ = PostMessageW(s().hwnd, WM_APP_INFO, WPARAM(0), LPARAM(0)); // depois que a janela aparecer
        }
    }
    if s().pick.on {
        if !modo_foto() && !s().hwnd.0.is_null() {
            unsafe {
                // issue #169: sem o botão de minimizar (menu da janela, duplo clique no título com "minimizar", Win+↓)
                let st = GetWindowLongW(s().hwnd, GWL_STYLE) as u32;
                if st & WS_MINIMIZEBOX.0 != 0 {
                    SetWindowLongW(s().hwnd, GWL_STYLE, (st & !WS_MINIMIZEBOX.0) as i32);
                    let _ = SetWindowPos(s().hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
        if !s().pick.owner.0.is_null() && !modo_foto() {
            unsafe {
                SetWindowLongPtrW(s().hwnd, GWLP_HWNDPARENT, s().pick.owner.0 as isize); // fica na frente do programa
                // Discord (Flying pig, recorte do QQ): quem pede é uma janela "sempre na frente" em tela cheia; sem
                // isso o Salvar abria atrás dela e o programa parecia não reagir ao botão
                if GetWindowLongW(s().pick.owner, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 {
                    let _ = SetWindowPos(s().hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
        if s().pick.mode == 1 {
            s().pick_name_focus = true;
            s().caret_on = true;
            set_timer(T_CARET, 530);
        }
    }
    if !l.ql_arg.is_empty() {
        let k = l.ql_arg.rfind('\\').unwrap_or(0);
        pasta::navigate_sync(&l.ql_arg[..k], false, &l.ql_arg[k + 1..], false);
        quicklook::ql_toggle();
    }
    if !l.search_arg.is_empty() {
        s().search_scope = l.search_scope;
        s().search.set_text(&l.search_arg, false);
        busca::on_search_changed();
        busca::run_search();
    }
}
/// tamanho e posição: no monitor do cursor; a janela de Abrir/Salvar menor, sobre quem pediu
fn arrange() -> RECT {
    unsafe {
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let sc = dx as f32 / 96.0;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let wk = mi.rcWork;
        let mut work = wk; // a área útil do monitor onde a janela fica (PR #289)
        let (mut w_, mut h) = ((1060.0 * sc) as i32, (680.0 * sc) as i32);
        let (mut x, mut y) = ((wk.left + wk.right - w_) / 2, (wk.top + wk.bottom - h) / 2);
        let on_screen = |r: &RECT| r.right - r.left > 200 && r.bottom - r.top > 150 && !MonitorFromRect(r, MONITOR_DEFAULTTONULL).0.is_null();
        if s().pick.on {
            w_ = (900.0 * sc) as i32;
            h = (580.0 * sc) as i32;
            let mut orc = RECT::default();
            if !s().pick.owner.0.is_null() && GetWindowRect(s().pick.owner, &mut orc).is_ok() {
                x = (orc.left + orc.right - w_) / 2;
                y = wk.top.max((orc.top + orc.bottom - h) / 2);
            }
            let pr = s().pick_win;
            if on_screen(&pr) && pr.right - pr.left > 300 {
                (x, y, w_, h) = (pr.left, pr.top, pr.right - pr.left, pr.bottom - pr.top);
            }
        } else if on_screen(&s().saved_win) {
            let r = s().saved_win;
            (x, y, w_, h) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
            let sm = MonitorFromRect(&r, MONITOR_DEFAULTTONULL);
            let mut smi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !sm.0.is_null() && GetMonitorInfoW(sm, &mut smi).as_bool() {
                work = smi.rcWork;
            }
            // outra janela do Finder já está aí: desce 22 pt
            let step = (22.0 * sc) as i32;
            for _ in 0..10 {
                let mut taken = false;
                let mut o = FindWindowExW(None, None, w!("ArquivosJanela"), PCWSTR::null()).unwrap_or_default();
                while !o.0.is_null() {
                    let mut orc = RECT::default();
                    if IsWindowVisible(o).as_bool() && GetWindowRect(o, &mut orc).is_ok() && (orc.left - x).abs() < 4 && (orc.top - y).abs() < 4 {
                        taken = true;
                    }
                    o = FindWindowExW(None, o, w!("ArquivosJanela"), PCWSTR::null()).unwrap_or_default();
                }
                if !taken {
                    break;
                }
                x += step;
                y += step;
            }
        }
        // PR #289: a posição salva ou o deslocamento da cascata pode deixar a barra de título fora da área útil
        if !s().pick.on && work.right > work.left && work.bottom > work.top {
            w_ = w_.min(work.right - work.left);
            h = h.min(work.bottom - work.top);
            x = x.clamp(work.left, work.right - w_);
            y = y.clamp(work.top, work.bottom - h);
        }
        RECT { left: x, top: y, right: x + w_, bottom: y + h }
    }
}
fn picker_layout() {
    if s().pick.on {
        s().lay.status_h = 56.0;
        s().lay.footer_h = lay::PATH_H + 56.0;
        s().path_bar_user = s().path_bar;
        s().path_bar = true;
    }
}
// ---------------------------------------------------------------------------
// modo foto: desenha o Finder num PNG, sem janela e sem gravar nada (opções, favoritos, etiquetas, ajustes.txt)
fn foto(out: &str, args: &[String], l: &mut Launch) -> Result<()> {
    let val = |k: &str| args.iter().find_map(|x| x.strip_prefix(k).map(|v| v.to_string()));
    let (fw, fh) = val("--tamanho=").and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))).unwrap_or((1060.0, 680.0));
    s().foto = Some((fw, fh));
    s().scale = 2.0;
    if !resolve_start(l) {
        l.start = known_folder(&FOLDERID_Profile);
    }
    picker_layout();
    lateral::build_sidebar();
    apply_launch(l);
    if let Some(t) = val("--ir=") {
        painel::go_open(true);
        s().go.set_text(&t, false);
        painel::go_refresh();
    }
    if s().ql {
        s().ql_opened_at = 0;
    }
    if args.iter().any(|a| a == "--gfx") {
        // o caminho da Composição (render_gfx: canto contínuo, painel e bordas de rolagem do Tahoe) num contexto sem
        // janela; onde o vidro da janela apareceria, a foto fica transparente
        return unsafe { foto_gfx(out, fw, fh) };
    }
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bmp = wic.CreateBitmap((fw * 2.0) as u32, (fh * 2.0) as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 192.0, dpiY: 192.0, ..Default::default() };
        let rt = app2d::d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
        rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        // algumas passadas: as miniaturas pedidas numa passada entram na seguinte
        for _ in 0..4 {
            rt.BeginDraw();
            render(&rt);
            rt.EndDraw(None, None)?;
            let pend: Vec<thumbs::Resultado> = std::mem::take(FOTO_THUMBS.get());
            if pend.is_empty() {
                break;
            }
            for r in pend {
                take_thumb(&rt, r);
            }
        }
        rt.BeginDraw();
        render(&rt);
        rt.EndDraw(None, None)?;
        app2d::salvar_png(&bmp, out)
    }
}
unsafe fn foto_gfx(out: &str, fw: f32, fh: f32) -> Result<()> {
    let (w_, h_) = ((fw * 2.0) as u32, (fh * 2.0) as u32);
    let off = comum::tahoe::Offscreen::new(w_, h_, 192.0).ok_or_else(|| Error::from(E_FAIL))?;
    let rt: ID2D1RenderTarget = off.dc.cast()?;
    for passo in 0..5 {
        off.dc.BeginDraw();
        let alvo = comum::tema::um_bit_comeca(&off.dc); // System 1: o mesmo filtro da janela (na GPU)
        let desenho = render_gfx(&off.dc);
        if let Some(v) = alvo {
            comum::tema::um_bit_termina(&off.dc, v);
        }
        off.dc.EndDraw(None, None)?;
        desenho?;
        let pend: Vec<thumbs::Resultado> = std::mem::take(FOTO_THUMBS.get());
        if pend.is_empty() && passo > 0 {
            break;
        }
        for r in pend {
            take_thumb(&rt, r);
        }
    }
    let px = off.ler().ok_or_else(|| Error::from(E_FAIL))?;
    if system1_theme() {
        // conferência do filtro da GPU: no System 1 todo pixel opaco tem de sair preto ou branco
        let fora = px.chunks_exact(4).filter(|p| p[3] >= 128 && !(p[0] == p[1] && p[1] == p[2] && (p[0] == 0 || p[0] == p[3]))).count();
        println!("1 bit (GPU): {fora} pixels fora do preto e branco");
    }
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let bmp = wic.CreateBitmapFromMemory(w_, h_, &GUID_WICPixelFormat32bppPBGRA, w_ * 4, &px)?;
    app2d::salvar_png(&bmp, out)
}
fn instala_panico() {
    std::panic::set_hook(Box::new(|info| {
        use std::io::Write;
        let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
        let quando = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let pilha = std::backtrace::Backtrace::force_capture();
        let versao = std::env::current_exe().ok().and_then(|e| std::fs::read_to_string(e.with_file_name("versao.txt")).ok()).unwrap_or_default();
        let base = unsafe { GetModuleHandleW(None).map(|m| m.0 as usize).unwrap_or(0) };
        let txt = format!("=== {quando} pânico na thread {thread}\n{info}\nversão: {}\nbase do WacOSFinder.exe: {base:#x}\n{pilha}\n\n", versao.trim().replace('\n', " / "));
        let write_log = |p: &std::path::Path| -> bool {
            if std::fs::metadata(p).map(|m| m.len() > 1024 * 1024).unwrap_or(false) {
                let _ = std::fs::remove_file(p);
            }
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
                let _ = f.write_all(txt.as_bytes());
                let _ = f.flush();
                return true;
            }
            false
        };
        let wrote_exe = std::env::current_exe().ok().map(|e| write_log(&e.with_file_name("finder-panico.log"))).unwrap_or(false);
        if !wrote_exe {
            if let Ok(ap) = std::env::var("APPDATA") {
                let d = std::path::PathBuf::from(ap).join("Arquivos");
                let _ = std::fs::create_dir_all(&d);
                let _ = write_log(&d.join("finder-panico.log"));
            }
        }
        eprintln!("PÂNICO: {info}");
    }));
}
fn main() {
    instala_panico();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let standalone = args.iter().any(|arg| arg == "--new-instance");
    STANDALONE.store(standalone, Ordering::Relaxed);
    if !standalone {
        if let Some(code) = forward_to_reserve() {
            std::process::exit(code); // a reserva assumiu
        }
    }
    let val = |k: &str| args.iter().find_map(|x| x.strip_prefix(k).map(|v| v.to_string()));
    let tem = |k: &str| args.iter().any(|x| x == k);
    RESERVA.store(tem("--reserva"), Ordering::Relaxed);
    comum::novoarq::preparar(); // a lista do Novo Arquivo (issue #454), fora da interface
    if !app2d::init() {
        std::process::exit(1);
    }
    let ole_iniciado = unsafe { OleInitialize(None).is_ok() };
    // comandos que fazem uma coisa e saem
    if let Some(i) = args.iter().position(|a| a == "--info-admin") {
        // Obter Informações como administrador (cadeado das permissões): só essa janela
        let path = args.get(i + 1).cloned().unwrap_or_default();
        let x = args.get(i + 2).and_then(|v| v.parse().ok()).unwrap_or(i32::MIN);
        let y = args.get(i + 3).and_then(|v| v.parse().ok()).unwrap_or(0);
        let fam = pick_family(&["SF Pro Text", "Inter", "Segoe UI Variable Text", "Segoe UI"]);
        info::show(&path, HWND::default(), &fam, app2d::dark(), true, x, y);
        app2d::run();
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--info-arquivos") {
        // vários itens (as Propriedades do Windows de uma seleção, propriedades.rs do Shell): uma janela por item, em
        // cascata a partir do lugar da folha, como o Cmd+I do Finder com vários selecionados
        let lista: Vec<String> = args.get(i + 1).map(|v| v.split('|').filter(|p| !p.is_empty()).map(|p| p.to_string()).collect()).unwrap_or_default();
        let x = args.get(i + 2).and_then(|v| v.parse::<i32>().ok()).unwrap_or(i32::MIN);
        let y = args.get(i + 3).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
        let fam = pick_family(&["SF Pro Text", "Inter", "Segoe UI Variable Text", "Segoe UI"]);
        info::avulsa();
        for (k, p) in lista.iter().take(10).enumerate() {
            let d = 24 * k as i32;
            info::show(p, HWND::default(), &fam, app2d::dark(), false, if x == i32::MIN { x } else { x + d }, y + d);
        }
        app2d::run();
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--info-arquivo") {
        // só o Obter Informações de um item (o Shell, no lugar da folha Propriedades do Windows: propriedades_mac=1);
        // o processo sai quando a janela fecha
        let path = args.get(i + 1).cloned().unwrap_or_default();
        let x = args.get(i + 2).and_then(|v| v.parse().ok()).unwrap_or(i32::MIN);
        let y = args.get(i + 3).and_then(|v| v.parse().ok()).unwrap_or(0);
        let fam = pick_family(&["SF Pro Text", "Inter", "Segoe UI Variable Text", "Segoe UI"]);
        info::avulsa();
        info::show(&path, HWND::default(), &fam, app2d::dark(), false, x, y);
        app2d::run();
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--marcar") {
        let (p, c) = (args.get(i + 1).cloned().unwrap_or_default(), args.get(i + 2).and_then(|v| v.parse::<usize>().ok()).unwrap_or(0));
        let ok = tags::write(&p, tags::read(&p) | 1 << (c % tags::COUNT));
        std::process::exit(if ok { 0 } else { 1 });
    }
    if let Some(i) = args.iter().position(|a| a == "--padrao") {
        // on | off | status
        let m = args.get(i + 1).cloned().unwrap_or_default();
        let mut log = Vec::new();
        let ok = match m.as_str() {
            "on" => padrao::enable(&mut log),
            "off" => padrao::disable(&mut log),
            _ => true,
        };
        let st = tr(if padrao::enabled() { "O Finder é o padrão para abrir pastas." } else { "O Explorador do Windows abre as pastas." });
        if !tem("--quieto") {
            app2d::message_box(&st, "Finder", MB_ICONINFORMATION);
        }
        std::process::exit(if ok { 0 } else { 1 });
    }
    if let Some(i) = args.iter().position(|a| a == "--teste-comprimir") {
        // teste do zipar.rs (GitLab #11): --teste-comprimir <saida.zip> <itens...>; depois expande numa pasta ao lado
        let zip = args.get(i + 1).cloned().unwrap_or_default();
        let itens: Vec<String> = args.iter().skip(i + 2).cloned().collect();
        let r = zipar::comprime(&itens, &zip);
        println!("comprimir: {r:?}");
        let dest = format!("{zip}.expandido");
        let _ = std::fs::create_dir_all(&dest);
        println!("expandir: {:?}", zipar::extrai(&zip, &dest));
        return;
    }
    // modo foto
    if let Some(q) = val("--teste-busca=") {
        // teste: a consulta ao índice do Windows (só leitura), os 10 primeiros resultados e o "Buscar por" Hoje
        let n = search::index(&q, "", 10, &mut |p: &str| {
            println!("  {p}");
            true
        });
        println!("índice: {n} resultados para {q:?}");
        let m = search::smart(0, 5, &mut |p: &str| {
            println!("  hoje: {p}");
            true
        });
        println!("buscar por Hoje: {m}");
        return;
    }
    let foto_out = val("--foto=");
    if foto_out.is_some() {
        FOTO.store(true, Ordering::Relaxed);
        FOTO_ESCURO.store(tem("--escuro"), Ordering::Relaxed);
        FOTO_EXEMPLO.store(tem("--exemplo"), Ordering::Relaxed);
        // o tema da foto fica na memória (nada do ajustes.txt é gravado)
        let mut m = ajustes::ler_padrao();
        if let Some(t) = val("--tema=") {
            let (lg, gg, leo) = match t.as_str() {
                "golden" => ("1", "1", "0"),
                "tahoe" => ("1", "0", "0"),
                "leopard" => ("0", "0", "1"),
                _ => ("0", "0", "0"),
            };
            m.insert("liquid_glass".into(), lg.into());
            m.insert("golden_gate".into(), gg.into());
            m.insert("leopard".into(), leo.into());
            m.insert("system1".into(), if t == "system1" { "1" } else { "0" }.into());
        }
        let t = ler_tema(&m);
        semaforo::forcar(semaforo::Estado { grafite: t.accent.starts_with("grafite"), aqua: t.golden, liquid: t.liquid, leopard: t.leopard, system1: t.system1 });
        *TEMA.get() = Some(t);
    }
    if let Some(p) = val("--info-foto=") {
        let out = foto_out.clone().unwrap_or_else(|| "info.png".into());
        let fam = pick_family(&["SF Pro Text", "Inter", "Segoe UI Variable Text", "Segoe UI"]);
        let r = info::foto(&p, &fam, foto_escuro().unwrap_or(false), &out);
        println!("foto: {out} {r:?}");
        return;
    }
    let (fonts, ui, icons, body) = create_formats();
    estado::init(fonts, ui, icons, body);
    opcoes::load_options(); // as opções da pessoa (só lidas, na foto)
    s().dark = is_dark_mode();
    s().tahoe = liquid_on();
    LEO_ANTES.store(leopard_theme(), Ordering::Relaxed);
    make_body_formats();
    let mut l = parse_launch(&args);
    let mut st = l.start.clone();
    escolher::picker_recall(&mut st);
    l.start = st;
    apply_window_theme();
    if let Some(out) = foto_out {
        let r = foto(&out, &args, &mut l);
        println!("foto: {out} {r:?}");
        return;
    }
    if !em_reserva() && !resolve_start(&mut l) {
        return;
    }
    picker_layout();
    unsafe {
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hi,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(hi, PCWSTR(1 as *const u16)).unwrap_or_else(|_| LoadIconW(None, IDI_APPLICATION).unwrap_or_default()),
            lpszClassName: w!("ArquivosJanela"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let r = arrange();
        // como no C++: sem bitmap de redirecionamento; o desenho vai pela Composição (gfx), com alfa real
        let Ok(h) = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, w!("ArquivosJanela"), w!("Finder"), WS_OVERLAPPEDWINDOW, r.left, r.top, r.right - r.left, r.bottom - r.top, None, None, hi, None) else { std::process::exit(1) };
        comum::tahoe::set_log(|t| eprintln!("{t}"));
        match comum::tahoe::Gfx::init(h) {
            Some(g) => *GFX.get() = Some(g),
            None => {
                eprintln!("erro: Direct2D/DirectComposition falhou");
                MessageBoxW(None, &HSTRING::from(tr("Não foi possível iniciar o Direct2D/DirectComposition. Veja arquivos.log.")), &HSTRING::from(tr("Finder")), MB_ICONERROR);
                std::process::exit(1);
            }
        }
        *SOMBRA.get() = Some(comum::tahoe::Shadow::create(h));
        s().hwnd = h;
        app2d::s().wnd = h;
        ampliacao::janela_com_cantos(h);
        s().scale = GetDpiForWindow(h) as f32 / 96.0;
        let mg = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 }; // o "vidro" do DWM ocupa a janela inteira
        let _ = DwmExtendFrameIntoClientArea(h, &mg);
        apply_window_theme();
        SetTimer(h, T_TAHOE, 1500, None);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let workers = thumbs::start(h, WM_APP_THUMB);
        media::init(h, WM_APP_MEDIA);
        lateral::build_sidebar();
        let drop = drop::DropTarget::new(h);
        let _ = RegisterDragDrop(h, &drop);
        if em_reserva() {
            // Don't enumerate the profile, watch it or decode thumbnails before the first request.
            let _ = SetWindowTextW(h, pc(&wz(RESERVA_TITLE)));
            let _ = PostMessageW(h, WM_APP_WARMUP, WPARAM(0), LPARAM(0));
            eprintln!("reserva pronta");
        } else {
            apply_launch(&l);
            let _ = ShowWindow(h, SW_SHOWNORMAL);
            garante_aberta(h);
            bring_to_front(h);
            let _ = UpdateWindow(h);
            marcar_pedido(&args);
            soltar_trava(); // a janela já está na tela e responde: o próximo pedido igual vem para ela
            if !s().pick.on {
                s().frente_input = false;
                s().frente_ate = GetTickCount() + 3000;
                SetTimer(h, T_FRENTE, 100, None);
            }
            SetTimer(h, T_WARMUP, 300, None); // menus pré-carregados logo depois de abrir (em outra thread)
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if archive_browser::translate_message(&msg) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        // Open/Save picker: the result file is already written and the window is gone, and the app that asked is
        // waiting for this process to end. The normal teardown (thumbnail threads still inside a shell extension or
        // Media Foundation, OLE, DLL detach) sometimes spun for 12+ s or crashed in WerFault, so the browser froze or
        // got "cancelled" (Discord build-74; issues #1540, #1285). Nothing left to save: end right here with the code.
        if s().pick.on {
            use comum::windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
            let _ = TerminateProcess(GetCurrentProcess(), s().exit_code as u32);
        }
        // Shell can also post WM_QUIT directly to the unused reserve.
        if em_reserva() {
            retire_spare(h);
        }
        workers.shutdown();
        pasta::release_images();
        s().pack_bmps.clear();
        std::mem::drop(GFX.get().take());
        drop_ole(drop);
        comum::modernos::encerrar();
        if ole_iniciado {
            OleUninitialize();
        }
    }
    let code = if s().pick.on { s().exit_code } else { 0 };
    use std::io::Write;
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    // Windows.Data.Pdf.dll (loaded for PDF thumbnails / Quick Look) releases a cached D3D11/DXGI
    // device inside DllMain(DLL_PROCESS_DETACH), raising 0x0000087a (DXGI_ERROR_INVALID_CALL) during
    // ExitProcess on some GPU drivers. That turned a successful --escolher Save (exit code 0) into a
    // crash/cancel and triggered WER. All Finder state, options, and --resultado files are already
    // flushed above, so exit cleanly via TerminateProcess (matching shell/src/principal.rs).
    unsafe {
        let _ = comum::windows::Win32::System::Threading::TerminateProcess(
            comum::windows::Win32::System::Threading::GetCurrentProcess(),
            code as u32,
        );
    }
    std::process::exit(code);
}
fn drop_ole(_d: IDropTarget) {}
fn _uso(_: &COPYDATASTRUCT) {}

/// o nome do botão da barra para a dica (vazio = sem dica)
fn dica_ferramenta(k: i32) -> String {
    use crate::pasta::*;
    let t = match k {
        k if k == TB_BACK as i32 => "Voltar",
        k if k == TB_FWD as i32 => "Avançar",
        k if k == TB_V_ICONS as i32 => "Ícones",
        k if k == TB_V_LIST as i32 => "Lista",
        k if k == TB_V_COLS as i32 => "Colunas",
        k if k == TB_V_GALLERY as i32 => "Galeria",
        k if k == TB_SHARE as i32 => "Compartilhar",
        k if k == TB_TRASH as i32 => "Mover para o Lixo",
        k if k == TB_TAG as i32 => "Etiquetas",
        k if k == TB_ACTION as i32 => "Ações",
        k if k == TB_SEARCH as i32 => "Buscar",
        k if k == TB_GROUP as i32 => "Agrupar",
        _ => return String::new(),
    };
    comum::tr(t)
}

#[cfg(test)]
mod band_autoscroll_tests {
    use super::band_autoscroll_delta;

    #[test]
    fn autoscroll_accelerates_toward_both_edges_and_stops_in_the_middle() {
        assert_eq!(band_autoscroll_delta(300.0, 100.0, 500.0), 0.0);
        assert_eq!(band_autoscroll_delta(152.0, 100.0, 500.0), 0.0);
        assert_eq!(band_autoscroll_delta(100.0, 100.0, 500.0), -14.0);
        assert_eq!(band_autoscroll_delta(500.0, 100.0, 500.0), 14.0);
        let slow_up = band_autoscroll_delta(128.0, 100.0, 500.0);
        let fast_up = band_autoscroll_delta(112.0, 100.0, 500.0);
        let slow_down = band_autoscroll_delta(472.0, 100.0, 500.0);
        let fast_down = band_autoscroll_delta(488.0, 100.0, 500.0);
        assert!(slow_up < 0.0 && fast_up < slow_up);
        assert!(slow_down > 0.0 && fast_down > slow_down);
        assert_eq!(fast_up.abs(), fast_down.abs());
    }
}
