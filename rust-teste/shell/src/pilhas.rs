//! pilhas.cpp: as Pilhas do Dock, como no Mac: clicar na pasta Downloads mostra os arquivos dela em Leque (os ícones
//! sobem em arco a partir do ícone, com o nome numa etiqueta à esquerda: o "Automático" do Mac), em Grade (painel de
//! vidro com as miniaturas) ou em Lista (menu). O botão direito escolhe a ordem e o jeito de ver (pilha_ordem /
//! pilha_ver). Clicar num arquivo abre; Esc ou clique fora fecha. No Leopard há também a pilha Aplicativos (Grade).
#![allow(dead_code)]

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::Mutex;

use comum::ctxmenu::{self, Item as MItem};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Threading::{AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId};
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::quicklook;
use crate::{anim, apps, backdrop, dock, liquid, log, menubar, shell, ui};

const WM_PL_ICON: u32 = WM_APP + 81;
const WM_PL_FRAME: u32 = WM_APP + 82;
const WM_PL_REFOCO: u32 = WM_APP + 83;
const COLS: usize = 6;
const CELL_W: f32 = 78.0;
const CELL_H: f32 = 86.0;
const HEAD: f32 = 30.0;
const FOOT: f32 = 30.0;
const ICON: f32 = 52.0;
const ARROW: f32 = 9.0;
const FAN_MAX: usize = 10;
/// Leque: x (DIP) do ícone no Dock dentro da janela; à esquerda ficam as etiquetas, à direita o arco (fan_right)
const FAN_LEFT: f32 = 390.0;
/// a pasta muda com o leque aberto (download terminando, arquivo apagado): relê a cada segundo
const TIMER_PASTA: usize = 7;
/// enquanto aberta: um clique fora ou outra janela na frente fecha a pilha, como no Mac. O WM_ACTIVATE sozinho não
/// basta: quando o Windows recusa o foco à pilha, ela nunca fica ativa e por isso nunca recebe o "perdeu o foco"
const TIMER_FORA: usize = 8;
/// a janela da frente logo depois de abrir (a pilha, ou o app que o Windows deixou na frente)
static FRENTE_AO_ABRIR: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// botão do mouse apertado na última olhada (para contar só o clique novo)
static BOTAO_ANTES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// arquivos de download ainda em andamento: some quando terminam e o nome definitivo aparece
const PARCIAIS: [&str; 7] = [".crdownload", ".part", ".partial", ".download", ".opdownload", ".tmp", ".!ut"];
const FAN_ITEM: f32 = 56.0;
const FAN_ICON: f32 = 46.0;
const FAN_BOTTOM: f32 = 18.0;
/// -1 = botão do rodapé / "Abrir no Finder"; -2 = nada
const H_BTN: i32 = -1;
const H_NONE: i32 = -2;

#[derive(Default)]
struct File {
    path: String,
    name: String,
    app: String,
    img: Option<ui::Img>,
    bmp: Option<ID2D1Bitmap>,
    dir: bool,
}
/// miniaturas já lidas (caminho|px|tema -> tamanho, data, imagem): reabrir a pilha mostra os ícones na hora, sem o
/// quadrado azul de espera de cada um (o vídeo da pilha piscando em azul ao reabrir)
struct Cache {
    len: u64,
    modi: std::time::SystemTime,
    img: ui::Img,
    app: String,
    when: std::time::Instant,
}
static CACHE: Mutex<Option<std::collections::HashMap<String, Cache>>> = Mutex::new(None);
fn copia(i: &ui::Img) -> ui::Img {
    ui::Img { w: i.w, h: i.h, px: i.px.clone() }
}
fn assinatura(p: &str) -> (u64, std::time::SystemTime) {
    std::fs::metadata(p).map(|m| (m.len(), m.modified().unwrap_or(std::time::UNIX_EPOCH))).unwrap_or((0, std::time::UNIX_EPOCH))
}
fn cache_get(k: &str, p: &str) -> Option<(ui::Img, String)> {
    let (len, modi) = assinatura(p);
    let c = CACHE.lock().unwrap();
    c.as_ref()?.get(k).filter(|e| e.len == len && e.modi == modi && e.when.elapsed().as_secs() < 60)
        .map(|e| (copia(&e.img), e.app.clone()))
}
fn cache_put(k: String, p: &str, img: &ui::Img, app: &str, generation: i32) {
    let (len, modi) = assinatura(p);
    let mut c = CACHE.lock().unwrap();
    if generation != GEN.load(Ordering::Relaxed) {
        return;
    }
    let m = c.get_or_insert_with(Default::default);
    if m.len() > 300 {
        m.clear();
    }
    m.insert(k, Cache { len, modi, img: copia(img), app: app.into(), when: std::time::Instant::now() });
}

/// Drop closed stack previews on game entry. Keep the current Dock icons warm.
pub(crate) fn release_hidden_thumbnails() {
    if s().open {
        return;
    }
    GEN.fetch_add(1, Ordering::Relaxed);
    FILES.lock().unwrap().clear();
    COUNT.store(0, Ordering::Relaxed);
    CACHE.lock().unwrap().take();
}

#[cfg(test)]
#[test]
fn game_mode_only_releases_closed_stacks_and_rejects_late_thumbnails() {
    let image = ui::Img { w: 1, h: 1, px: vec![255; 4] };
    let generation = GEN.load(Ordering::Relaxed);
    let path = "missing-test-thumbnail";
    cache_put("preview".into(), path, &image, "", generation);
    s().open = true;
    release_hidden_thumbnails();
    assert!(cache_get("preview", path).is_some());

    s().open = false;
    release_hidden_thumbnails();
    assert!(cache_get("preview", path).is_none());
    cache_put("late".into(), path, &image, "", generation);
    assert!(cache_get("late", path).is_none());
    cache_put("current".into(), path, &image, "", GEN.load(Ordering::Relaxed));
    assert!(cache_get("current", path).is_some());
    release_hidden_thumbnails();
}

#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    prev_fg: HWND,
    s: ui::GpuSurface,
    glass: bool,
    open: bool,
    open_at: f64,
    closing: bool,
    close_at: f64,
    hover: i32,
    in_glass: bool,
    arrow_x: f32,
    /// Dock à esquerda (1) ou à direita (2): a Grade abre ao lado, sem setinha
    side: i32,
    fan: bool,
    /// Leopard: a pasta Aplicativos como Pilha em Grade (os atalhos do Menu Iniciar)
    apps: bool,
    maxn: usize,
    tf: Option<[IDWriteTextFormat; 4]>,
    foto: bool,
    /// Leque: quanto o arco vai para a direita (menos perto da borda da tela, para o de cima não sair dela)
    curve: f32,
    /// onde a pilha abriu (para pôr no lugar de novo quando a pasta muda com ela aberta)
    anchor: POINT,
    /// quantos itens a lista pediu ao abrir (o Leque cabe na altura da tela)
    pedidos: usize,
    /// a pasta como estava na última leitura (caminho, tamanho, data)
    sig: Vec<(String, u64, std::time::SystemTime)>,
    /// modo foto: a largura da tela em px (a borda direita)
    foto_w: i32,
}
static FILES: Mutex<Vec<File>> = Mutex::new(Vec::new());
static GEN: AtomicI32 = AtomicI32::new(0);
/// quantos itens há em FILES (lido sem travar: o desenho já segura a trava)
static COUNT: AtomicUsize = AtomicUsize::new(0);
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { hover: H_NONE, maxn: 18, curve: 0.9, ..Default::default() })
}
fn sc() -> f32 {
    if s().foto {
        ui::foto_scale()
    } else {
        ui::scale(s().wnd)
    }
}
fn r_() -> f32 {
    if liquid::on() {
        20.0 // a pilha em grade é um popover: no Tahoe raio 20 e 13 de margem
    } else {
        12.0
    }
}
fn pad() -> f32 {
    if liquid::on() {
        13.0
    } else {
        12.0
    }
}
fn n_files() -> usize {
    COUNT.load(Ordering::Relaxed)
}
fn rows() -> usize {
    n_files().div_ceil(COLS).max(1)
}
fn pw() -> f32 {
    pad() * 2.0 + COLS as f32 * CELL_W
}
fn ph() -> f32 {
    HEAD + rows() as f32 * CELL_H + FOOT + ARROW // com a setinha embaixo (fora do vidro)
}
fn cell_rect(i: usize) -> RectF {
    let (x, y) = (pad() + (i % COLS) as f32 * CELL_W, HEAD + (i / COLS) as f32 * CELL_H);
    rf(x, y, x + CELL_W, y + CELL_H)
}
fn btn_rect() -> RectF {
    let y = HEAD + rows() as f32 * CELL_H;
    rf(pw() / 2.0 - 70.0, y + 2.0, pw() / 2.0 + 70.0, y + 26.0)
}
/// o ponto (px no painel) de onde o painel cresce e para onde volta: o ícone no Dock
fn grow_x(wpx: i32, k: f32) -> f32 {
    match s().side {
        1 => 0.0,
        2 => wpx as f32,
        _ => s().arrow_x * k,
    }
}
fn grow_y(hpx: i32) -> f32 {
    if s().side != 0 {
        hpx as f32 / 2.0
    } else {
        hpx as f32
    }
}
fn fan_h() -> f32 {
    FAN_BOTTOM + (n_files() + 1) as f32 * FAN_ITEM + 24.0
}
/// o arco à direita do ícone no Dock: cabe o de cima inteiro ("Abrir no Finder"; antes ele saía da janela e só a
/// etiqueta aparecia)
fn fan_right() -> f32 {
    let n = n_files() as f32;
    (s().curve * n * n + FAN_ICON / 2.0 + 10.0).max(70.0)
}
fn fan_w() -> f32 {
    FAN_LEFT + fan_right()
}
/// posição final do item i (0 = o de baixo, mais perto do Dock; n = "Abrir no Finder"), em DIP
fn fan_pos(i: usize) -> Ponto {
    let fi = i as f32;
    pt(FAN_LEFT + s().curve * fi * fi, fan_h() - FAN_BOTTOM - (fi + 0.5) * FAN_ITEM) // o arco: sobe e vai para a direita
}
fn tfs() -> &'static [IDWriteTextFormat; 4] {
    s().tf.get_or_insert_with(|| {
        let c = DWRITE_TEXT_ALIGNMENT_CENTER;
        let title = ui::format(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, c);
        let name = ui::format(10.0, DWRITE_FONT_WEIGHT_NORMAL, false, c);
        let btn = ui::format(11.5, DWRITE_FONT_WEIGHT_NORMAL, false, c);
        // etiqueta do Leque: uma linha só, com "…" no nome comprido (antes quebrava em duas e a caixa de 22 px mostrava
        // só o meio do nome, "serves a Great Space — Find Yours in These Fre")
        let label = ui::format(11.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_LEADING);
        unsafe {
            let _ = label.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = comum::cjk::quebrar(&label, DWRITE_WORD_WRAPPING_NO_WRAP);
            let dots = ui::dw().CreateEllipsisTrimmingSign(&label).ok();
            let _ = label.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, dots.as_ref());
        }
        unsafe {
            let _ = title.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = name.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            // a célula só tem uma linha: quebrar mostrava só as primeiras palavras ("Outro nome"); agora com "…"
            let _ = comum::cjk::quebrar(&name, DWRITE_WORD_WRAPPING_NO_WRAP);
            let dots = ui::dw().CreateEllipsisTrimmingSign(&name).ok();
            let _ = name.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, dots.as_ref());
        }
        [title, name, btn, label]
    })
}
fn hide(restore: bool) {
    let st = s();
    if !st.open || st.closing {
        return;
    }
    unsafe {
        if restore && !st.prev_fg.0.is_null() && IsWindow(st.prev_fg).as_bool() {
            let _ = SetForegroundWindow(st.prev_fg);
        }
    }
    st.closing = true; // some na mola de volta para o ícone; o relógio de quadros esconde no fim
    st.close_at = anim::now();
    ui::frame_clock(st.wnd, WM_PL_FRAME, true);
}
fn hide_now() {
    let st = s();
    st.open = false;
    st.closing = false;
    ui::frame_clock(st.wnd, WM_PL_FRAME, false);
    unsafe {
        let _ = KillTimer(st.wnd, TIMER_PASTA);
        let _ = KillTimer(st.wnd, TIMER_FORA);
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    if crate::jogo::vidro_pausado() {
        release_hidden_thumbnails();
    }
}
/// a mola de abrir (crescendo a partir do ícone): só escala e opacidade, sem redesenhar
fn motion() {
    let st = s();
    if st.foto {
        return;
    }
    if st.fan {
        paint_fan();
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((pw() * k).round() as i32, (ph() * k).round() as i32);
    let mo = anim::painel(!st.closing, st.open_at, st.close_at, anim::now());
    let (cx, cy) = (grow_x(wpx, k), grow_y(hpx));
    if st.in_glass {
        backdrop::fade(st.back, mo.fade, mo.scale, cx, cy); // o desenho está dentro do vidro: vão juntos
    } else {
        ui::gpu_motion(&st.s, mo.scale, cx, cy, mo.fade);
        if st.glass {
            backdrop::fade(st.back, mo.fade, mo.scale, cx, cy);
        }
    }
}
unsafe fn draw_icon(dc: &ID2D1DeviceContext, f: &mut File, cx: f32, cy: f32, size: f32, ir: RectF) {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    if f.bmp.is_none() {
        if let Some(img) = f.img.take() {
            f.bmp = ui::bitmap(&rt, img.w, img.h, &img.px);
        }
    }
    if let Some(b) = &f.bmp {
        let sz = b.GetSize();
        let kk = (size / sz.width).min(size / sz.height);
        let (w_, hh) = (sz.width * kk, sz.height * kk);
        dc.DrawBitmap(b, Some(&rf(cx - w_ / 2.0, cy - hh / 2.0, cx + w_ / 2.0, cy + hh / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
    } else if f.dir {
        ui::draw_folder(&rt, ir, 0);
    } else {
        // enquanto a miniatura não chega: uma folha clara (antes todo arquivo virava uma pasta azul)
        let (pw_, ph_) = (size * 0.70, size * 0.90);
        let pg = rf(cx - pw_ / 2.0, cy - ph_ / 2.0, cx + pw_ / 2.0, cy + ph_ / 2.0);
        if let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 0.92), None) {
            dc.FillRoundedRectangle(&rr(pg, size * 0.05, size * 0.05), &br);
            br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
            dc.DrawRoundedRectangle(&rr(pg, size * 0.05, size * 0.05), &br, 1.0, None);
        }
    }
}
unsafe fn txt(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, tf: &IDWriteTextFormat, r: RectF) {
    dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
/// o corpo e a setinha numa peça só (Leopard) ou só a setinha
unsafe fn arrow_shape(body: f32, rr_: f32, with_body: bool) -> Option<ID2D1PathGeometry> {
    let g = ui::d2d().CreatePathGeometry().ok()?;
    let sk = g.Open().ok()?;
    let ax = s().arrow_x.clamp(rr_ + ARROW, pw() - rr_ - ARROW);
    let arc = |p: Ponto| D2D1_ARC_SEGMENT { point: p, size: D2D_SIZE_F { width: rr_, height: rr_ }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL };
    if with_body {
        let w_ = pw();
        sk.BeginFigure(pt(rr_, 0.0), D2D1_FIGURE_BEGIN_FILLED);
        sk.AddLine(pt(w_ - rr_, 0.0));
        sk.AddArc(&arc(pt(w_, rr_)));
        sk.AddLine(pt(w_, body - rr_));
        sk.AddArc(&arc(pt(w_ - rr_, body)));
        sk.AddLine(pt(ax + ARROW, body));
        sk.AddLine(pt(ax, body + ARROW - 1.0));
        sk.AddLine(pt(ax - ARROW, body));
        sk.AddLine(pt(rr_, body));
        sk.AddArc(&arc(pt(0.0, body - rr_)));
        sk.AddLine(pt(0.0, rr_));
        sk.AddArc(&arc(pt(rr_, 0.0)));
    } else {
        sk.BeginFigure(pt(ax - ARROW, body - 0.5), D2D1_FIGURE_BEGIN_FILLED);
        sk.AddLine(pt(ax, body + ARROW - 1.0));
        sk.AddLine(pt(ax + ARROW, body - 0.5));
    }
    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
    sk.Close().ok()?;
    Some(g)
}
/// Mac OS X Leopard: a Pilha em Grade do 10.5 — painel preto translúcido (sem desfoque) de cantos redondos com o fio
/// claro em volta, o nome da pasta em branco, ícones com o nome em branco e o botão escuro "Abrir no Finder ›"
fn grid_title() -> String {
    let st = s();
    if st.apps { return tr("Aplicativos"); }
    if st.hover >= 0 {
        let files = FILES.lock().unwrap();
        if let Some(f) = files.get(st.hover as usize).filter(|f| !f.app.is_empty()) {
            return format!("{}{}", tr("Abrir com "), f.app);
        }
    }
    "Downloads".into()
}

unsafe fn paint_leopard_on(dc: &ID2D1DeviceContext) {
    let st = s();
    let tf = tfs();
    let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
    let body = ph() - ARROW;
    if let Some(shape) = arrow_shape(body, 12.0, true) {
        br.SetColor(&col(0.11, 0.11, 0.12, 0.92)); // a grade do 10.5 quase não deixava ver o fundo
        dc.FillGeometry(&shape, &br, None);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.28));
        dc.DrawGeometry(&shape, &br, 1.2, None);
    }
    br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
    txt(dc, &br, &grid_title(), &tf[0], rf(0.0, 7.0, pw(), HEAD));
    let mut files = FILES.lock().unwrap();
    if files.is_empty() {
        br.SetColor(&col(1.0, 1.0, 1.0, 0.6));
        txt(dc, &br, &tr("Nenhum item"), &tf[1], rf(0.0, HEAD + 30.0, pw(), HEAD + 60.0));
    }
    for (i, f) in files.iter_mut().enumerate() {
        let c = cell_rect(i);
        let cx = (c.left + c.right) / 2.0;
        let ir = rf(cx - ICON / 2.0, c.top + 8.0, cx + ICON / 2.0, c.top + 8.0 + ICON);
        if i as i32 == st.hover {
            // o item embaixo do ponteiro: quadro claro translúcido
            br.SetColor(&col(1.0, 1.0, 1.0, 0.16));
            dc.FillRoundedRectangle(&rr(rf(ir.left - 6.0, ir.top - 6.0, ir.right + 6.0, ir.bottom + 6.0), 6.0, 6.0), &br);
        }
        draw_icon(dc, f, cx, (ir.top + ir.bottom) / 2.0, ICON, ir);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
        txt(dc, &br, &f.name, &tf[1], rf(c.left + 4.0, ir.bottom + 4.0, c.right - 4.0, c.bottom - 2.0));
    }
    drop(files);
    // "Abrir no Finder ›" numa pílula escura com fio claro
    let b = btn_rect();
    let btn = format!("{}  ›", tr("Abrir no Finder"));
    let tw = ui::text_width(&tf[2], &btn) + 24.0;
    let bc = (b.left + b.right) / 2.0;
    let pill = rf(bc - tw / 2.0, (b.top + b.bottom) / 2.0 - 10.0, bc + tw / 2.0, (b.top + b.bottom) / 2.0 + 10.0);
    br.SetColor(&col(1.0, 1.0, 1.0, if st.hover == H_BTN { 0.22 } else { 0.10 }));
    dc.FillRoundedRectangle(&rr(pill, 10.0, 10.0), &br);
    br.SetColor(&col(1.0, 1.0, 1.0, 0.35));
    dc.DrawRoundedRectangle(&rr(pill, 10.0, 10.0), &br, 1.0, None);
    br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
    let _ = tf[2].SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    txt(dc, &br, &btn, &tf[2], pill);
}
unsafe fn paint_grid_on(dc: &ID2D1DeviceContext) {
    let st = s();
    let tf = tfs();
    let dark = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let (body, rad) = (ph() - ARROW, r_());
    let tint = if dark { col(0.13, 0.13, 0.14, 0.55) } else { col(0.96, 0.96, 0.97, 0.50) };
    if st.foto {
        backdrop::foto_vidro(dc, rf(0.0, 0.0, pw(), body), rad, tint);
    } else if !st.glass {
        br.SetColor(&if dark { col(0.16, 0.16, 0.17, 0.92) } else { col(0.95, 0.95, 0.96, 0.92) });
        dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, pw(), body), rad, rad), &br);
    }
    if liquid::on() {
        liquid::rim0(&rt, rf(0.0, 0.0, pw(), body), rad, dark);
    } else {
        // contorno fino, como os painéis do Sequoia
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, pw() - 0.5, body - 0.5), rad, rad), &br, 1.0, None);
    }
    if st.side == 0 {
        // setinha apontando para o ícone no Dock (na cor do vidro); com o Dock do lado não há
        if let Some(tri) = arrow_shape(body, rad, false) {
            br.SetColor(&if dark { col(0.20, 0.20, 0.21, 0.92) } else { col(0.90, 0.90, 0.91, 0.95) });
            dc.FillGeometry(&tri, &br, None);
        }
    }
    let text = if dark { col(1.0, 1.0, 1.0, 0.92) } else { col(0.0, 0.0, 0.0, 0.85) };
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.5) }); // título pequeno, cinza, no meio
    txt(dc, &br, &grid_title(), &tf[0], rf(0.0, 7.0, pw(), HEAD));
    let mut files = FILES.lock().unwrap();
    if files.is_empty() {
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.5) } else { col(0.0, 0.0, 0.0, 0.45) });
        txt(dc, &br, &tr("Nenhum item"), &tf[1], rf(0.0, HEAD + 30.0, pw(), HEAD + 60.0));
    }
    for (i, f) in files.iter_mut().enumerate() {
        let c = cell_rect(i);
        if i as i32 == st.hover {
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.08) });
            dc.FillRoundedRectangle(&rr(rf(c.left + 4.0, c.top + 2.0, c.right - 4.0, c.bottom - 2.0), 10.0, 10.0), &br);
        }
        let cx = (c.left + c.right) / 2.0;
        let ir = rf(cx - ICON / 2.0, c.top + 8.0, cx + ICON / 2.0, c.top + 8.0 + ICON);
        draw_icon(dc, f, cx, (ir.top + ir.bottom) / 2.0, ICON, ir); // miniatura no quadrado, sem esticar
        br.SetColor(&text);
        txt(dc, &br, &f.name, &tf[1], rf(c.left + 4.0, ir.bottom + 4.0, c.right - 4.0, c.bottom - 2.0));
    }
    drop(files);
    // rodapé: "Abrir no Finder", um link discreto como no Mac (azul com o mouse em cima)
    br.SetColor(&if st.hover == H_BTN {
        col(0.25, 0.56, 1.0, 1.0)
    } else if dark {
        col(1.0, 1.0, 1.0, 0.62)
    } else {
        col(0.0, 0.0, 0.0, 0.55)
    });
    let _ = tf[2].SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    txt(dc, &br, &format!("{}  \u{203A}", tr("Abrir no Finder")), &tf[2], btn_rect());
}
fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    if st.fan {
        paint_fan();
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((pw() * k).round() as i32, (ph() * k).round() as i32);
    if liquid::leopard() {
        unsafe {
            if !st.back.0.is_null() && IsWindowVisible(st.back).as_bool() {
                let _ = ShowWindow(st.back, SW_HIDE);
            }
        }
        st.in_glass = false;
        let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
        unsafe { paint_leopard_on(&dc) };
        ui::gpu_end(&mut st.s);
        motion();
        return;
    }
    let dark = ui::dark();
    // o vidro primeiro, já no tamanho certo
    let body_px = ((ph() - ARROW) * k).round();
    if st.glass && !st.foto {
        backdrop::set_pieces(st.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, body_px), radius: r_() * k, ..Default::default() }], if dark { col(0.13, 0.13, 0.14, 0.55) } else { col(0.96, 0.96, 0.97, 0.50) }, 24.0);
    }
    let gdc = if st.glass && !st.foto { backdrop::content_begin(st.back, wpx, hpx, k) } else { None };
    st.in_glass = gdc.is_some();
    let dc = match gdc {
        Some(d) => d,
        None => {
            let Some(d) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
            d
        }
    };
    unsafe { paint_grid_on(&dc) };
    if st.in_glass {
        backdrop::content_end(st.back);
    } else {
        ui::gpu_end(&mut st.s);
    }
    motion();
}
/// Leque: cada item sobe do ícone no Dock com a sua mola, um pouco depois do de baixo; fechando, voltam todos juntos
fn fan_progress(i: usize) -> f32 {
    let st = s();
    if st.foto {
        return 1.0;
    }
    if anim::reduce_motion() {
        return if st.closing { 0.0 } else { 1.0 }; // Reduzir movimento: o leque aparece e some sem subir
    }
    if st.closing {
        let u = (((anim::now() - st.close_at) / 160.0) as f32).min(1.0);
        return 1.0 - u * u;
    }
    let t = ((anim::now() - st.open_at) / 1000.0) as f32 - i as f32 * 0.022;
    if t <= 0.0 {
        0.0
    } else {
        anim::spring(t, 0.34, 0.82)
    }
}
fn fan_done() -> bool {
    let st = s();
    if st.closing {
        anim::now() - st.close_at > 170.0
    } else {
        anim::now() - st.open_at > 380.0 + n_files() as f64 * 22.0
    }
}
fn fan_name(file: &File, hot: bool) -> String {
    if hot && !file.app.is_empty() {
        format!("{} · {}", file.app, file.name)
    } else {
        file.name.clone()
    }
}
fn fan_label(t: &str, c: Ponto) -> RectF {
    let tw = (ui::text_width(&tfs()[3], t) + 22.0).min(260.0);
    rf(c.x - FAN_ICON / 2.0 - 10.0 - tw, c.y - 11.0, c.x - FAN_ICON / 2.0 - 10.0, c.y + 11.0)
}
unsafe fn paint_fan_on(dc: &ID2D1DeviceContext) {
    let st = s();
    let tf = tfs();
    let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
    let dark = ui::dark();
    let from = pt(st.arrow_x, fan_h() + 10.0); // o ícone no Dock, logo abaixo
    let mut base = mat::ident();
    dc.GetTransform(&mut base);
    let _ = tf[2].SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let mut files = FILES.lock().unwrap();
    let n = files.len();
    for i in (0..=n).rev() {
        // de cima para baixo: o de baixo fica por cima (como no Mac)
        let pr = fan_progress(i);
        if pr <= 0.001 {
            continue;
        }
        let to = fan_pos(i);
        let c = pt(from.x + (to.x - from.x) * pr, from.y + (to.y - from.y) * pr);
        let (k, a) = (0.35 + 0.65 * pr.min(1.0), (pr * 1.4).clamp(0.0, 1.0));
        dc.SetTransform(&mat::mul(&mat::scale(k, k, c.x, c.y), &base));
        let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: a, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
        dc.PushLayer(&lp, None);
        let ir = rf(c.x - FAN_ICON / 2.0, c.y - FAN_ICON / 2.0, c.x + FAN_ICON / 2.0, c.y + FAN_ICON / 2.0);
        let hot = i as i32 == st.hover || (i == n && st.hover == H_BTN);
        let name = if i == n {
            // topo: "Abrir no Finder" (círculo com a seta)
            br.SetColor(&if dark { col(0.30, 0.30, 0.32, 0.95) } else { col(0.96, 0.96, 0.97, 0.98) });
            dc.FillEllipse(&ell(c, 17.0, 17.0), &br);
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.9) } else { col(0.0, 0.0, 0.0, 0.75) });
            draw_strokes(dc, &br, &[(pt(c.x - 5.0, c.y + 5.0), pt(c.x + 5.0, c.y - 5.0)), (pt(c.x - 2.0, c.y - 5.0), pt(c.x + 5.0, c.y - 5.0)), (pt(c.x + 5.0, c.y - 5.0), pt(c.x + 5.0, c.y + 2.0))], 2.0, None);
            tr("Abrir no Finder")
        } else {
            let f = &mut files[i];
            draw_icon(dc, f, c.x, c.y, FAN_ICON, ir);
            fan_name(f, hot)
        };
        // etiqueta com o nome, à esquerda (escura e arredondada, como no Mac; azul com o mouse em cima)
        let lr = fan_label(&name, c);
        br.SetColor(&if hot { col(0.04, 0.48, 1.0, 0.95) } else { col(0.12, 0.12, 0.13, 0.82) });
        dc.FillRoundedRectangle(&rr(lr, 11.0, 11.0), &br);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
        txt(dc, &br, &name, &tf[3], rf(lr.left + 11.0, lr.top, lr.right - 9.0, lr.bottom));
        dc.PopLayer();
        dc.SetTransform(&base);
    }
}
fn paint_fan() {
    let st = s();
    let k = sc();
    let (wpx, hpx) = ((fan_w() * k).round() as i32, (fan_h() * k).round() as i32);
    let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
    unsafe { paint_fan_on(&dc) };
    ui::gpu_end(&mut st.s);
}
fn hit_at(l: LPARAM) -> i32 {
    let st = s();
    let k = sc();
    let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    let files = FILES.lock().unwrap();
    if st.fan {
        // ícone ou etiqueta de cada item; o de cima é o "Abrir no Finder"
        let n = files.len();
        for i in 0..=n {
            let c = fan_pos(i);
            let name = if i == n { tr("Abrir no Finder") } else { fan_name(&files[i], st.hover == i as i32) };
            let lr = fan_label(&name, c);
            if y >= c.y - FAN_ITEM / 2.0 && y < c.y + FAN_ITEM / 2.0 && x >= lr.left && x < c.x + FAN_ICON / 2.0 {
                return if i == n { H_BTN } else { i as i32 };
            }
        }
        return H_NONE;
    }
    if in_rect(&btn_rect(), x, y) {
        return H_BTN;
    }
    (0..files.len()).find(|&i| in_rect(&cell_rect(i), x, y)).map(|i| i as i32).unwrap_or(H_NONE)
}
fn open_in_finder() {
    let finder = format!("{}\\{}", shell::dir(), comum::nomes::EXE_FINDER);
    shell::abrir(Some("open"), &finder, if s().apps { "shell:Programs" } else { "shell:Downloads" }, "", SW_SHOWNORMAL);
}
fn open_file(p: &str) {
    if !p.is_empty() && !std::path::Path::new(p).exists() {
        log!("pilha: {p} não existe mais (apagado ou renomeado com a pilha aberta)");
        return;
    }
    if p.is_empty() || shell::foto() { return; }
    if std::path::Path::new(p).is_dir() || ui::doc_is_app(p) {
        shell::abrir(Some("open"), p, "", "", SW_SHOWNORMAL);
        return;
    }
    // A escolha do Finder tem precedência. Consultar e invocar o handler
    // pode demorar, por isso fazemos ambos na mesma thread COM de fundo.
    let path = p.to_owned();
    std::thread::spawn(move || {
        let ci = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let ext = format!(".{}", ui::doc_ext(&path));
        if !comum::abrircom::abrir(HWND::default(), &path, &ext) && !comum::nomes::abrir_no_app_mac(&path) {
            shell::abrir(None, &path, "", "", SW_SHOWNORMAL);
        }
        if ci.is_ok() { unsafe { CoUninitialize() }; }
    });
}
fn path_at(i: i32) -> String {
    FILES.lock().unwrap().get(i.max(0) as usize).map(|f| f.path.clone()).filter(|_| i >= 0).unwrap_or_default()
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            LRESULT(0)
        }
        WM_PL_ICON => {
            if w_.0 as i32 == GEN.load(Ordering::Relaxed) {
                paint();
            }
            LRESULT(0)
        }
        WM_TIMER if w_.0 == TIMER_PASTA => {
            rele_pasta();
            LRESULT(0)
        }
        WM_TIMER if w_.0 == TIMER_FORA => {
            if fora_fecha() {
                hide(false);
            }
            LRESULT(0)
        }
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => match ctxmenu::forward_owner_msg(m, w_, l) {
            Some(r) => r,
            None => DefWindowProcW(h, m, w_, l),
        },
        WM_PL_FRAME => {
            ui::frame_ack(h, WM_PL_FRAME);
            motion(); // Grade: só a mola; Leque: cada item na sua mola
            if st.fan {
                if fan_done() {
                    if st.closing {
                        hide_now();
                    } else {
                        ui::frame_clock(h, WM_PL_FRAME, false);
                    }
                }
            } else if st.closing {
                if anim::panel_out(anim::now() - st.close_at).done {
                    hide_now();
                }
            } else if anim::panel_in(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_PL_FRAME, false);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let hv = hit_at(l);
            if hv != st.hover {
                st.hover = hv;
                paint();
            }
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover != H_NONE {
                st.hover = H_NONE;
                paint();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            match hit_at(l) {
                H_BTN => {
                    hide(false);
                    open_in_finder();
                }
                H_NONE => hide(true), // clique no vazio do painel: fecha e volta para a janela de antes
                i => {
                    let p = path_at(i);
                    hide(false);
                    open_file(&p);
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w_.0 as u16);
            if vk == VK_ESCAPE {
                hide(true);
            }
            if vk == VK_SPACE && st.hover >= 0 {
                // Quick Look do arquivo sob o mouse, como no Mac
                let p = path_at(st.hover);
                hide(false);
                quicklook::toggle(&p);
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if loword(w_.0) == WA_INACTIVE {
                // issue #314: logo depois de abrir, o clique no Dock às vezes ativava o Dock e a pilha fechava na hora.
                // Perdeu o foco para uma janela nossa sem clique novo: pega de volta em vez de fechar
                let st = s();
                let to = if l.0 != 0 { HWND(l.0 as *mut _) } else { GetForegroundWindow() };
                let clicou = GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0;
                // o mesmo com o app que estava na frente antes do clique no Dock (clicar num app e logo na pasta
                // Downloads): o Windows devolvia o foco a ele e a pilha abria e fechava sozinha
                if st.open && !st.closing && !clicou && anim::now() - st.open_at < GRACA_FOCO {
                    log!("pilha: o foco foi para outra janela ({}) logo depois de abrir; pegando de volta", if to.0.is_null() { String::new() } else { shell::class_name(to) });
                    let _ = PostMessageW(h, WM_PL_REFOCO, WPARAM(0), LPARAM(0));
                    return LRESULT(0);
                }
                hide(false);
            }
            LRESULT(0)
        }
        WM_PL_REFOCO => {
            let st = s();
            if st.open && !st.closing {
                let _ = SetForegroundWindow(h);
                let _ = SetFocus(h);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            hide(true); // nunca destruir: a janela é reaproveitada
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
fn ready() -> bool {
    let st = s();
    unsafe {
        if !st.wnd.0.is_null() && IsWindow(st.wnd).as_bool() {
            return true;
        }
        if !st.wnd.0.is_null() {
            // alguém destruiu: refaz
            if IsWindow(st.back).as_bool() {
                let _ = DestroyWindow(st.back);
            }
            st.open = false;
            st.closing = false;
        }
        let hi = shell::inst();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellPilha"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellPilhaFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellPilha"), w!("Downloads"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellPilhaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            log!("pilha: janela não criada ({:?})", GetLastError());
            return false;
        }
        st.glass = backdrop::attach(st.back);
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellPilhaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        }
        let corner: u32 = 1;
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
    }
    apps::ours().push(st.wnd);
    apps::ours().push(st.back);
    st.s.hwnd = st.wnd;
    true
}
/// Leopard, pilha Aplicativos: os atalhos dos apps do Menu Iniciar (do usuário e de todos), sem desinstaladores e
/// manuais, em ordem alfabética
fn list_apps(max: usize) -> Vec<String> {
    let mut v: Vec<(String, String)> = Vec::new(); // nome, caminho
    for id in [FOLDERID_Programs, FOLDERID_CommonPrograms] {
        let root = menubar::known_folder(&id);
        if root.is_empty() {
            continue;
        }
        let mut dirs = vec![root];
        let mut k = 0;
        while k < dirs.len() && k < 200 {
            let Ok(rd) = std::fs::read_dir(&dirs[k]) else {
                k += 1;
                continue;
            };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with('.') {
                    continue;
                }
                let full = format!("{}\\{n}", dirs[k]);
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    if k == 0 {
                        dirs.push(full); // um nível de pastas
                    }
                    continue;
                }
                let Some(name) = n.strip_suffix(".lnk").or_else(|| n.strip_suffix(".LNK")) else { continue };
                let low = name.to_lowercase();
                if ["uninstall", "desinstal", "readme", "leia-me", "help", "ajuda", "manual", "website", "license"].iter().any(|w_| low.contains(w_)) {
                    continue;
                }
                if !v.iter().any(|x| x.0.eq_ignore_ascii_case(name)) {
                    v.push((name.to_string(), full));
                }
            }
            k += 1;
        }
    }
    v.sort_by_key(|a| a.0.to_lowercase());
    v.into_iter().take(max).map(|x| x.1).collect()
}
/// os arquivos de Downloads na ordem do botão direito (Data de Adição: o mais novo primeiro, como no Mac)
fn list(max: usize) -> Vec<String> {
    if s().apps {
        return list_apps(max);
    }
    let teste = if shell::foto() { shell::setting("pilha_pasta_teste", "") } else { String::new() };
    listar_downloads(max, &shell::setting("pilha_ordem", "adicao"), &teste)
}

/// Sem acesso ao estado da interface: a prévia do Dock roda na thread dos ícones.
pub fn listar_downloads(max: usize, order: &str, pasta: &str) -> Vec<String> {
    let d = if pasta.is_empty() { menubar::known_folder(&FOLDERID_Downloads) } else { pasta.to_string() };
    struct E {
        path: String,
        name: String,
        ext: String,
        made: std::time::SystemTime,
        modi: std::time::SystemTime,
    }
    let mut v: Vec<E> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&d) {
        use std::os::windows::fs::MetadataExt;
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(md) = e.metadata() else { continue };
            if name.starts_with('.') || md.file_attributes() & 0x6 != 0 {
                continue; // escondidos e do sistema
            }
            let low = name.to_lowercase();
            if !md.is_dir() && PARCIAIS.iter().any(|x| low.ends_with(x)) {
                continue; // ainda baixando: entra quando terminar (a pilha relê a pasta)
            }
            let ext = if md.is_dir() { String::new() } else { name.rfind('.').map(|i| name[i..].to_lowercase()).unwrap_or_default() };
            let made = md.created().unwrap_or(std::time::UNIX_EPOCH);
            let modi = md.modified().unwrap_or(std::time::UNIX_EPOCH);
            v.push(E { path: format!("{d}\\{name}"), name, ext, made, modi });
        }
    }
    match order {
        "nome" => v.sort_by_key(|a| a.name.to_lowercase()),
        "modificacao" => v.sort_by(|a, b| b.modi.cmp(&a.modi)),
        "tipo" => v.sort_by(|a, b| a.ext.cmp(&b.ext).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))),
        _ => v.sort_by(|a, b| b.made.cmp(&a.made)), // adição / criação
    }
    v.into_iter().take(max).map(|e| e.path).collect()
}
/// onde abrir um menu que sai do ícone no Dock: embaixo, para cima dele; com o Dock do lado, ao lado, na altura do ícone
fn menu_pt(anchor: POINT, hpx: i32) -> POINT {
    if dock::posicao() == 0 {
        POINT { x: anchor.x - (60.0 * sc()).round() as i32, y: anchor.y - hpx }
    } else {
        POINT { x: anchor.x, y: anchor.y - hpx / 2 }
    }
}
/// Lista: um menu com os nomes (como o "Lista" do Mac)
fn show_list(anchor: POINT) {
    let files = list(14);
    let mut m: Vec<MItem> = files.iter().enumerate().map(|(k, f)| MItem::new(f.rsplit('\\').next().unwrap_or(""), 5000 + k as i32)).collect();
    if m.is_empty() {
        m.push(MItem::new(tr("Nenhum item"), 0).disabled(true));
    }
    m.push(MItem::sep());
    m.push(MItem::new(tr("Abrir no Finder"), 30));
    ctxmenu::plain_next();
    unsafe {
        let _ = SetForegroundWindow(s().wnd);
    }
    let pt_ = menu_pt(anchor, ((m.len() as f32 * 22.0 + 14.0) * sc()).round() as i32);
    let id = ctxmenu::show_items(s().wnd, pt_, &m);
    if id == 30 {
        open_in_finder();
    } else if id >= 5000 && ((id - 5000) as usize) < files.len() {
        open_file(&files[(id - 5000) as usize]);
    }
}
/// botão direito em Downloads (como no Mac): ordenar, como ver o conteúdo e abrir a pasta
/// o menu da pasta Downloads no Dock; devolve 1 (Alterar Ícone…) ou 2 (Restaurar Ícone Original) para o Dock
/// cuidar, 0 no resto
pub fn menu(anchor: POINT) -> i32 {
    if !ready() {
        return 0;
    }
    let ord = shell::setting("pilha_ordem", "adicao");
    let ver = shell::setting("pilha_ver", "auto");
    let ex = shell::setting("pilha_exibir", "pilha");
    let ord_k = ["nome", "adicao", "modificacao", "criacao", "tipo"];
    let ord_n = ["Nome", "Data de Adição", "Data de Modificação", "Data de Criação", "Tipo"];
    let ver_k = ["leque", "grade", "lista", "auto"];
    let ver_n = ["Leque", "Grade", "Lista", "Automático"];
    let sort_by = MItem::new(tr("Ordenar por"), 0).sub((0..5).map(|i| MItem::new(tr(ord_n[i]), 100 + i as i32).checked(ord == ord_k[i])).collect());
    let view = MItem::new(tr("Ver conteúdo como"), 0).sub((0..4).map(|i| MItem::new(tr(ver_n[i]), 200 + i as i32).checked(ver == ver_k[i])).collect());
    // Exibir como: Pasta (o ícone da pasta) ou Pilha (os arquivos mais novos empilhados, o padrão do Mac)
    let show = MItem::new(tr("Exibir como"), 0).sub(vec![MItem::new(tr("Pasta"), 400).checked(ex == "pasta"), MItem::new(tr("Pilha"), 401).checked(ex != "pasta")]);
    // Opções > Alterar Ícone… (pedido no Discord, como o do Launchpad); vale no ícone de Pasta
    let mut opts = MItem::new(tr("Opções"), 0).sub(vec![MItem::new(tr("Alterar Ícone…"), 500)]);
    if !crate::apps::custom_icon("Downloads", "").is_empty() {
        opts.sub.push(MItem::new(tr("Restaurar Ícone Original"), 501));
    }
    let m = vec![sort_by, show, view, MItem::sep(), opts, MItem::sep(), MItem::new(tr("Abrir \u{201C}Downloads\u{201D}"), 300)];
    ctxmenu::plain_next();
    unsafe {
        let _ = SetForegroundWindow(s().wnd);
    }
    let pt_ = menu_pt(anchor, (120.0 * sc()).round() as i32);
    let id = ctxmenu::show_items(s().wnd, pt_, &m);
    match id {
        100..=104 => shell::set_setting("pilha_ordem", ord_k[(id - 100) as usize]),
        200..=203 => shell::set_setting("pilha_ver", ver_k[(id - 200) as usize]),
        300 => open_in_finder(),
        400 | 401 => shell::set_setting("pilha_exibir", if id == 400 { "pasta" } else { "pilha" }),
        500 => return 1,
        501 => return 2,
        _ => {}
    }
    0
}
#[test]
fn previa_downloads_respeita_ordem_e_limite() {
    let dir = std::env::temp_dir().join(format!("wacos-stack-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    for nome in ["b.txt", "a.tmp", "c.jpg", "a.jpg", ".oculto"] {
        std::fs::write(dir.join(nome), []).unwrap();
    }
    let pasta = dir.to_str().unwrap();
    let nomes = listar_downloads(2, "nome", pasta);
    let tipos = listar_downloads(2, "tipo", pasta);
    for nome in ["b.txt", "a.tmp", "c.jpg", "a.jpg", ".oculto"] {
        std::fs::remove_file(dir.join(nome)).unwrap();
    }
    std::fs::remove_dir(&dir).unwrap();
    assert_eq!(nomes, [format!("{pasta}\\a.jpg"), format!("{pasta}\\b.txt")]);
    assert_eq!(tipos, [format!("{pasta}\\a.jpg"), format!("{pasta}\\c.jpg")]);
}
pub fn show(anchor: POINT) {
    show_stack(anchor, false);
}
pub fn show_apps(anchor: POINT) {
    show_stack(anchor, true);
}
pub fn is_open() -> bool {
    s().open && !s().closing
}
/// carrega os arquivos e manda as miniaturas numa thread (as que já vierem aparecem enquanto o painel abre)
fn load_files(files: &[String], px: i32, manter: bool) {
    let st = s();
    let gen = GEN.fetch_add(1, Ordering::Relaxed) + 1;
    let apps_icons = st.apps;
    let leo = liquid::leopard();
    let version = comum::abrircom::versao();
    let chave = move |p: &str| format!("{p}|{px}|{version:?}|{}{}", leo as u8, apps_icons as u8);
    let mut falta: Vec<(usize, String)> = Vec::new();
    {
        let mut v = FILES.lock().unwrap();
        // a pasta mudou com a pilha aberta: os ícones que já estavam desenhados continuam (sem piscar)
        // (só com ela aberta: outra abertura pode desenhar em outra superfície, vidro ou não)
        let mut velhos: Vec<File> = std::mem::take(&mut *v);
        if !manter {
            velhos.clear();
        }
        for (i, p) in files.iter().take(st.maxn).enumerate() {
            let mut name = p.rsplit('\\').next().unwrap_or("").to_string();
            if st.apps && name.to_lowercase().ends_with(".lnk") {
                name.truncate(name.len() - 4); // Aplicativos: sem o ".lnk"
            }
            let dir = std::path::Path::new(p).is_dir();
            let mut f = File { path: p.clone(), name, dir, ..Default::default() };
            match cache_get(&chave(p), p) {
                Some((img, app)) => {
                    f.app = app;
                    // o mesmo arquivo, sem mudança: reaproveita o bitmap pronto; senão a imagem guardada
                    match velhos.iter().position(|o| o.path == *p && o.app == f.app && o.bmp.is_some()) {
                        Some(j) => f.bmp = velhos.swap_remove(j).bmp,
                        None => f.img = Some(img),
                    }
                }
                None => falta.push((i, p.clone())),
            }
            v.push(f);
        }
        COUNT.store(v.len(), Ordering::Relaxed);
    }
    if falta.is_empty() {
        return;
    }
    let job = move || {
        for (i, p) in falta.iter() {
            if gen != GEN.load(Ordering::Relaxed) {
                break;
            }
            let (i, p) = (*i, p);
            let mut img = None;
            if apps_icons {
                // Aplicativos: o ícone do tema quando o pacote conhece o app
                let nm = p.rsplit('\\').next().unwrap_or("");
                let nm = &nm[..nm.len().saturating_sub(4)];
                let png = apps::pack_icon_by_name(nm, "");
                if !png.is_empty() {
                    img = ui::load_png(&png);
                }
            }
            let mut app = String::new();
            if img.is_none() && !leo {
                // issue #189: pastas da pilha com a pasta do tema, como na mesa (a do Windows tinha borda escura); a
                // pasta com ícone próprio (desktop.ini) fica com ele. O Leopard tem a pasta azul logo abaixo
                img = ui::mac_folder_image(p, px);
            }
            if img.is_none() {
                if let Some((icon, name)) = ui::file_image_info(p, px) {
                    app = name;
                    img = Some(icon);
                }
            }
            if !apps_icons && leo && app.is_empty() {
                // Leopard: pasta azul ou documento do Aqua sem app associado.
                let nm = if std::path::Path::new(p).is_dir() { "folder default" } else { comum::leopard::doc_icon(p) };
                if !nm.is_empty() {
                    img = ui::load_png(&ui::pack_icon(nm)).or(img);
                }
            }
            let Some(img) = img else { continue };
            cache_put(chave(p), p, &img, &app, gen);
            {
                let mut v = FILES.lock().unwrap();
                if gen != GEN.load(Ordering::Relaxed) || i >= v.len() || v[i].path != *p {
                    break;
                }
                v[i].app = app;
                v[i].img = Some(img);
                v[i].bmp = None;
            }
            if !s().foto {
                unsafe {
                    let _ = PostMessageW(s().wnd, WM_PL_ICON, WPARAM(gen as usize), LPARAM(0));
                }
            }
        }
    };
    if st.foto {
        job(); // modo foto: as miniaturas antes da foto
    } else {
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            job();
            unsafe { CoUninitialize() };
        });
    }
}
fn show_stack(anchor: POINT, apps_: bool) {
    let st = s();
    log!("pilha: abrir {} (aberta={} fechando={})", if apps_ { "Aplicativos" } else { "Downloads" }, st.open as i32, st.closing as i32);
    let agora = anim::now();
    if st.open && !st.closing {
        let same = st.apps == apps_;
        if same && agora - st.open_at < 350.0 {
            // o segundo clique de um duplo clique no ícone: antes fechava o leque logo depois de abrir
            log!("pilha: clique duplo no ícone; continua aberta");
            return;
        }
        hide(true);
        if same {
            return;
        }
        hide_now();
    }
    if st.closing && st.apps == apps_ && agora - st.close_at < 500.0 {
        // o clique no ícone já fechou a pilha ao apertar (a janela perdeu o foco): soltar não pode abrir de novo,
        // senão ela some e volta (o log mostrava "aberta=1 fechando=1" e a pilha reaparecendo)
        if st.close_at - st.open_at < 350.0 {
            // ...a menos que seja o segundo clique de um duplo clique: aí ela fica aberta
            log!("pilha: clique duplo fechou a pilha ao perder o foco; abrindo de volta");
            st.closing = false;
            pega_foco();
            ui::frame_clock(st.wnd, WM_PL_FRAME, true);
        } else {
            log!("pilha: o clique no ícone fechou a pilha; não abre de novo");
        }
        return;
    }
    if st.closing {
        hide_now();
    }
    if !ready() {
        return;
    }
    st.apps = apps_;
    st.maxn = if apps_ { 42 } else { 18 };
    let ver = if apps_ { "grade".to_string() } else { shell::setting("pilha_ver", "auto") }; // Aplicativos: sempre a Grade
    if ver == "lista" {
        show_list(anchor);
        return;
    }
    st.fan = ver != "grade" && dock::posicao() == 0; // Automático: o Leque; Dock do lado: a Grade (no Mac também)
    st.pedidos = if st.fan { fan_cabe(anchor) } else { st.maxn };
    let files = list(st.pedidos);
    unsafe {
        // quem estava na frente (não o Shell): volta para ela ao fechar sem abrir nada
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, Some(&mut pid));
        }
        st.prev_fg = if !fg.0.is_null() && pid != GetCurrentProcessId() { fg } else { HWND::default() };
    }
    let k = sc();
    load_files(&files, (ICON * k).round() as i32, false);
    st.sig = assinaturas(&files);
    st.anchor = anchor;
    place(anchor);
    let (wpx, hpx) = (((if st.fan { fan_w() } else { pw() }) * k).round() as i32, ((if st.fan { fan_h() } else { ph() }) * k).round() as i32);
    st.open = true;
    st.hover = H_NONE;
    st.open_at = anim::now();
    if st.glass {
        backdrop::fade(st.back, 0.0, 0.96, grow_x(wpx, k), grow_y(hpx)); // a última abertura deixou em 100%: piscava
    }
    ui::gpu_motion(&st.s, if st.fan { 1.0 } else { 0.96 }, grow_x(wpx, k), grow_y(hpx), if st.fan { 1.0 } else { 0.0 });
    paint(); // vidro e conteúdo prontos (e invisíveis: a mola começa em 0) antes de mostrar
    unsafe {
        let _ = ShowWindow(st.back, if st.fan { SW_HIDE } else { SW_SHOWNOACTIVATE });
        let _ = ShowWindow(st.wnd, SW_SHOW);
    }
    pega_foco();
    unsafe {
        FRENTE_AO_ABRIR.store(GetForegroundWindow().0 as isize, Ordering::Relaxed);
        BOTAO_ANTES.store(GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0, Ordering::Relaxed);
        let _ = SetTimer(st.wnd, TIMER_FORA, 50, None);
    }
    ui::frame_clock(st.wnd, WM_PL_FRAME, true);
    if !st.apps {
        unsafe {
            let _ = SetTimer(st.wnd, TIMER_PASTA, 1000, None);
        }
    }
}
/// a pilha deve fechar? Um clique novo fora dela e fora do Dock (o clique no ícone do Dock já abre e fecha), ou outra
/// janela que não é nossa veio para a frente depois de abrir. Os primeiros 300 ms não contam (o próprio clique de abrir)
fn fora_fecha() -> bool {
    let st = s();
    if !st.open || st.closing || anim::now() - st.open_at < 300.0 {
        return false;
    }
    unsafe {
        let botao = GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0;
        let novo = botao && !BOTAO_ANTES.swap(botao, Ordering::Relaxed);
        if !botao {
            BOTAO_ANTES.store(false, Ordering::Relaxed);
        }
        let nossa = |w: HWND| {
            if w.0.is_null() {
                return true;
            }
            let r = GetAncestor(w, GA_ROOT);
            let r = if r.0.is_null() { w } else { r };
            let c = shell::class_name(r);
            r == st.wnd || r == st.back || c == "ShellDock" || c == "ShellDockFundo" || c == "#32768"
        };
        if novo {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            if !nossa(WindowFromPoint(p)) {
                return true;
            }
        }
        // issue #13: o Windows às vezes devolve o foco ao app de antes um pouco depois do clique no Dock (mais de
        // 300 ms); sem clique novo, isso não é o usuário saindo da pilha: nos primeiros 1,5 s o WM_ACTIVATE pega de volta
        if anim::now() - st.open_at < GRACA_FOCO {
            return false;
        }
        let fg = GetForegroundWindow();
        !fg.0.is_null() && fg.0 as isize != FRENTE_AO_ABRIR.load(Ordering::Relaxed) && !nossa(fg)
    }
}
/// quanto tempo depois de abrir uma troca de foco sem clique novo não fecha a pilha (issue #13)
const GRACA_FOCO: f64 = 1500.0;
fn pega_foco() {
    let st = s();
    unsafe {
        let fg = GetForegroundWindow();
        let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let att = ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
        if att {
            let _ = AttachThreadInput(me, ft, false);
        }
    }
}
fn assinaturas(files: &[String]) -> Vec<(String, u64, std::time::SystemTime)> {
    files.iter().map(|p| {
        let (l, m) = assinatura(p);
        (p.clone(), l, m)
    }).collect()
}
/// a área de trabalho do monitor do ícone (no modo foto, a tela da foto)
fn area(anchor: POINT) -> RECT {
    if s().foto {
        return RECT { left: 0, top: 0, right: if s().foto_w > 0 { s().foto_w } else { i32::MAX / 4 }, bottom: anchor.y };
    }
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(anchor, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    }
    mi.rcWork
}
/// quantos arquivos o Leque mostra sem passar do alto da tela (o de cima é o "Abrir no Finder")
fn fan_cabe(anchor: POINT) -> usize {
    if s().foto {
        return FAN_MAX;
    }
    let k = sc();
    let alto = (anchor.y - area(anchor).top) as f32 / k - FAN_BOTTOM - 24.0 - 6.0;
    ((alto / FAN_ITEM).floor() as i64 - 1).clamp(1, FAN_MAX as i64) as usize
}
/// a pasta mudou com a pilha aberta (download terminou, arquivo apagado ou trocado): relê e redesenha sem animar
/// de novo; os ícones que não mudaram continuam
fn rele_pasta() {
    let st = s();
    if !st.open || st.closing || st.apps {
        return;
    }
    let files = list(st.pedidos);
    let sig = assinaturas(&files);
    if sig == st.sig {
        return;
    }
    log!("pilha: a pasta mudou com a pilha aberta ({} -> {} itens); relendo", st.sig.len(), sig.len());
    st.sig = sig;
    let k = sc();
    load_files(&files, (ICON * k).round() as i32, true);
    st.hover = H_NONE;
    place(st.anchor);
    paint();
}
/// põe o painel no lugar (px de tela; no modo foto, a posição da foto)
fn place(anchor: POINT) {
    let st = s();
    let k = sc();
    let work = area(anchor);
    if st.fan {
        // o arco vai para a direita; perto da borda da tela ele fecha para o de cima caber inteiro
        let n = n_files() as f32;
        let cabe = (work.right - anchor.x) as f32 / k - FAN_ICON / 2.0 - 6.0;
        st.curve = if n < 1.0 { 0.9 } else { (cabe / (n * n)).clamp(0.0, 0.9) };
    }
    let (wpx, hpx) = (((if st.fan { fan_w() } else { pw() }) * k).round() as i32, ((if st.fan { fan_h() } else { ph() }) * k).round() as i32);
    st.side = 0;
    let (x, y);
    if st.fan {
        // o arco sai do ícone: o ícone fica embaixo, a FAN_LEFT da borda esquerda da janela
        x = anchor.x - (FAN_LEFT * k).round() as i32;
        y = anchor.y - hpx;
        st.arrow_x = FAN_LEFT;
    } else if !st.foto && dock::posicao() != 0 {
        // Dock à esquerda ou à direita: a Grade abre ao lado do ícone, na altura dele (sem a setinha de baixo)
        let pos = dock::posicao();
        x = if pos == 1 { anchor.x + (4.0 * k).round() as i32 } else { anchor.x - wpx - (4.0 * k).round() as i32 };
        y = (anchor.y - hpx / 2).clamp(work.top + 8, (work.top + 8).max(work.bottom - hpx - 8));
        st.arrow_x = 0.0;
        st.side = pos;
    } else {
        let right = work.right; // no modo foto, a borda da tela da foto
        x = (anchor.x - wpx / 2).clamp(work.left + 8, (work.left + 8).max(right - wpx - 8));
        y = anchor.y - hpx - (2.0 * k).round() as i32;
        st.arrow_x = (anchor.x - x) as f32 / k;
    }
    if st.foto {
        st.s.foto_pos = (x as f32, y as f32);
        return;
    }
    unsafe {
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.back, st.wnd, x, y, wpx, hpx, SWP_NOACTIVATE);
    }
}
/// modo foto: a pilha aberta sobre o ícone de Downloads (`modo`: "grade", "apps" ou o Leque); lê a pasta, nada muda
pub fn foto(tela_w: f32, tela_h: f32, modo: &str) {
    let st = s();
    st.foto = true;
    st.apps = modo == "apps";
    st.maxn = if st.apps { 42 } else { 18 };
    st.fan = modo != "grade" && !st.apps;
    let k = ui::foto_scale();
    st.foto_w = (tela_w * k) as i32;
    // o ícone de Downloads fica perto da ponta direita do Dock, antes da Lixeira
    let anchor = POINT { x: (tela_w * 0.86 * k) as i32, y: ((tela_h - 78.0) * k) as i32 };
    st.pedidos = if st.fan { FAN_MAX } else { st.maxn };
    let files = list(st.pedidos);
    st.hover = shell::setting("pilha_hover_foto", "").parse().unwrap_or(H_NONE);
    load_files(&files, (ICON * k).round() as i32, false);
    // --ajuste=pilha_foto_x=0.97: o ícone perto da borda direita da tela (o arco fecha para caber)
    let fx = shell::setting("pilha_foto_x", "").parse::<f32>().ok();
    let anchor = match fx {
        Some(f) => POINT { x: (tela_w * f * k) as i32, y: anchor.y },
        None => anchor,
    };
    st.anchor = anchor;
    place(anchor);
    st.open = true;
    paint();
}
