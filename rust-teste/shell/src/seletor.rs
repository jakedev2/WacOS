//! seletor.cpp: o seletor de apps (Cmd+Tab do Mac) no Alt+Tab: um ícone por app, na ordem de uso, num painel de vidro
//! no meio da tela; o escolhido num quadrado com o nome embaixo. Segurando o Alt: Tab avança, Shift+Tab volta, setas
//! andam, Q encerra o escolhido, H oculta, Esc cancela; soltar o Alt troca. Sequoia (medidas das capturas), Tahoe (guia
//! seção 37 a ~78%), Leopard (painel preto translúcido do 10.5, ícones grandes).
#![allow(dead_code)]

use std::collections::HashMap;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, HMONITOR, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT};
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, fotojanela, liquid, log, shell, ui};

const RADIUS: f32 = 15.0;
// a linha das janelas do app escolhido (↓), embaixo dos ícones: uma miniatura da janela com o título embaixo
const WIN_W: f32 = 160.0;
const PREV_H: f32 = 86.0;
const WIN_H: f32 = 112.0;
const WIN_GAP: f32 = 8.0;
const WIN_TOP: f32 = 8.0;
const WIN_BOTTOM: f32 = 10.0;
/// no máximo esta quantidade de janelas ganha miniatura (as outras ficam com o ícone do app)
const MAX_PREVIAS: usize = 8;
const T_SHOW: usize = 1;
const T_SHOWNOW: usize = 2;
const WM_SHOWNOW: u32 = WM_APP + 31; // o vidro já está na tela: mostra as janelas
const WM_SEL_LIQ: u32 = WM_APP + 32; // um quadro da bolha do escolhido (ui::frame_clock)
const MAX_RECENT_WINDOWS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WindowFocus {
    hwnd: HWND,
    pid: u32,
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)); }
    pid
}

fn record_focus(history: &mut Vec<WindowFocus>, focus: WindowFocus) {
    history.retain(|entry| entry.hwnd != focus.hwnd);
    history.insert(0, focus);
    history.truncate(MAX_RECENT_WINDOWS);
}

#[derive(Clone, Copy)]
struct M {
    icon: f32,
    pitch: f32,
    tile: f32,
    pad_x: f32,
    pad_top: f32,
    panel_h: f32,
    label_cy: f32,
}
fn metricas() -> M {
    if liquid::on() {
        // o usuário achou grande (16/11/2026): o guia em ~78%
        M { icon: 100.0 * 0.805, pitch: 105.0, tile: 100.0, pad_x: 19.0, pad_top: 19.0, panel_h: 138.0, label_cy: 129.0 }
    } else if liquid::leopard() {
        M { icon: 96.0, pitch: 118.0, tile: 114.0, pad_x: 16.0, pad_top: 14.0, panel_h: 160.0, label_cy: 143.0 }
    } else {
        M { icon: 78.0, pitch: 101.5, tile: 103.0, pad_x: 13.5, pad_top: 18.5, panel_h: 141.0, label_cy: 132.5 }
    }
}
struct Entry {
    id: String,
    name: String,
    bmp: Option<ID2D1Bitmap>,
    mac: bool,
    /// quantas janelas o app tem (com mais de uma, o ícone aparece empilhado)
    n: usize,
}
struct S {
    wnd: HWND,
    back: HWND,
    glass: bool,
    s: ui::GpuSurface,
    list: Vec<Entry>,
    recent_windows: Vec<WindowFocus>,
    sel: usize,
    /// ↓ abriu a linha das janelas do app escolhido
    janelas: bool,
    /// janelas do app escolhido, a mais recente primeiro
    win_list: Vec<apps::AppWin>,
    win_sel: usize,
    /// miniatura de cada janela (BGRA) por HWND: a captura é cara, fica guardada enquanto o seletor está aberto
    prev: HashMap<isize, Option<(Vec<u8>, u32, u32)>>,
    /// a mesma miniatura já virada em bitmap do alvo atual
    prev_bmp: HashMap<isize, Option<ID2D1Bitmap>>,
    prev_rt: usize,
    frente_na_lista: bool,
    active: bool,
    visible: bool,
    k: f32,
    m: M,
    /// ícone de cada app, guardado entre uma abertura e outra
    cache: HashMap<String, Option<ID2D1Bitmap>>,
    cache_rt: usize,
    foto: Option<(f32, f32)>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { wnd: HWND::default(), back: HWND::default(), glass: false, s: ui::GpuSurface::default(), list: Vec::new(), recent_windows: Vec::new(), sel: 0, janelas: false, win_list: Vec::new(), win_sel: 0, prev: HashMap::new(), prev_bmp: HashMap::new(), prev_rt: 0, frente_na_lista: false, active: false, visible: false, k: 1.0, m: metricas(), cache: HashMap::new(), cache_rt: 0, foto: None })
}
fn sc() -> f32 {
    if s().foto.is_some() {
        ui::foto_scale()
    } else {
        ui::scale(s().wnd)
    }
}
fn panel_r() -> f32 {
    if liquid::on() {
        s().m.panel_h * 0.4 // Tahoe: cantos de ~40% da altura
    } else {
        RADIUS
    }
}
fn panel_w() -> f32 {
    let st = s();
    let m = &st.m;
    let apps_w = m.pad_x * 2.0 + st.list.len() as f32 * m.pitch + (m.tile - m.pitch);
    if st.janelas && !st.win_list.is_empty() {
        let wins_w = m.pad_x * 2.0 + st.win_list.len() as f32 * (WIN_W + WIN_GAP) - WIN_GAP;
        apps_w.max(wins_w)
    } else {
        apps_w
    }
}
fn panel_h() -> f32 {
    let st = s();
    st.m.panel_h + if st.janelas && !st.win_list.is_empty() { WIN_TOP + WIN_H + WIN_BOTTOM } else { 0.0 }
}
pub fn foreground(h: HWND) {
    if apps::is_app_window(h) {
        let pid = window_pid(h);
        if pid != 0 {
            record_focus(&mut s().recent_windows, WindowFocus { hwnd: h, pid });
        }
    }
}

/// List recently focused windows first, then windows without focus history and minimized apps.
fn collect() {
    if apps::refresh() {
        crate::dock::update();
    }
    let fg = unsafe { GetForegroundWindow() };
    foreground(fg);
    let st = s();
    st.list.clear();
    st.recent_windows.retain(|j| window_pid(j.hwnd) == j.pid);
    let mut order: Vec<String> = Vec::new();
    let mut add = |id: &str| {
        if !order.iter().any(|x| x == id) {
            order.push(id.to_string());
        }
    };
    // Minimizing a fullscreen game changes its Z order.
    for window in &st.recent_windows {
        if let Some(a) = apps::of_window(window.hwnd) {
            if a.wins.iter().any(|w| w.hwnd == window.hwnd) {
                add(&a.id);
            }
        }
    }
    unsafe {
        let me = comum::windows::Win32::System::Threading::GetCurrentProcessId();
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && pid != me {
                if let Some(a) = apps::of_window(h) {
                    if !a.wins.is_empty() {
                        add(&a.id);
                    }
                }
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    for a in apps::list().iter().filter(|a| !a.wins.is_empty()) {
        add(&a.id); // minimizados
    }
    // seletor_finder=1: o Finder está sempre na lista, como no Mac; padrão (0): só com janela aberta (issue #4)
    if shell::setting("seletor_finder", "0") == "1" {
        for a in apps::list().iter().filter(|a| a.finder) {
            add(&a.id);
        }
    }
    // fechou a janela da frente: ninguém está "na frente" e o 1º da lista já é o app anterior (issue #4)
    st.frente_na_lista = !order.is_empty() && apps::of_window(fg).is_some_and(|a| a.id == order[0]);
    fill(order);
}
fn fill(order: Vec<String>) {
    let st = s();
    for id in order {
        let Some(a) = apps::find_by_id(&id) else { continue };
        apps::ensure_icon(a, 128);
        st.list.push(Entry { id: a.id.clone(), name: a.name.clone(), bmp: None, mac: a.mac, n: a.wins.len() });
    }
}
fn bmp_of(rt: &ID2D1RenderTarget, i: usize) -> Option<ID2D1Bitmap> {
    let st = s();
    let k = rt.as_raw() as usize;
    if st.cache_rt != k {
        st.cache.clear();
        st.cache_rt = k;
    }
    let id = st.list[i].id.clone();
    if let Some(b) = st.cache.get(&id) {
        return b.clone();
    }
    let a = apps::find_by_id(&id)?;
    let b = if a.icon.is_empty() { None } else { ui::bitmap(rt, a.iw, a.ih, &a.icon) };
    st.cache.insert(id, b.clone());
    b
}
unsafe fn draw_icon(dc: &ID2D1DeviceContext, i: usize, tile: RectF, div: f32) {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let Some(b) = bmp_of(&rt, i) else { return };
    let m = s().m;
    let k_ = if s().list[i].mac { m.icon / div } else { m.icon };
    let (cx, cy) = ((tile.left + tile.right) / 2.0, (tile.top + tile.bottom) / 2.0);
    let sz = b.GetSize();
    let k = (k_ / sz.width).min(k_ / sz.height);
    dc.DrawBitmap(&b, Some(&rf(cx - sz.width * k / 2.0, cy - sz.height * k / 2.0, cx + sz.width * k / 2.0, cy + sz.height * k / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
}
/// o ícone do app em `sz` pt, centrado em (cx, cy)
unsafe fn draw_icon_sz(dc: &ID2D1DeviceContext, i: usize, cx: f32, cy: f32, sz: f32) {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let Some(b) = bmp_of(&rt, i) else { return };
    let bs = b.GetSize();
    let k = (sz / bs.width).min(sz / bs.height);
    dc.DrawBitmap(&b, Some(&rf(cx - bs.width * k / 2.0, cy - bs.height * k / 2.0, cx + bs.width * k / 2.0, cy + bs.height * k / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
}
/// x do começo da linha de janelas: centrada no painel (a linha de apps pode ser mais larga)
fn win_row_left() -> f32 {
    let st = s();
    let linha = st.win_list.len() as f32 * (WIN_W + WIN_GAP) - WIN_GAP;
    ((panel_w() - linha) / 2.0).max(st.m.pad_x)
}
/// o app com várias janelas ganha uma cópia do próprio ícone atrás, menor e mais apagada: a leitura de
/// "tem mais escondido" sem número nem texto
unsafe fn pilha(dc: &ID2D1DeviceContext, i: usize, tile: RectF) {
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let Some(b) = bmp_of(&rt, i) else { return };
    let bs = b.GetSize();
    if bs.width <= 0.0 || bs.height <= 0.0 {
        return;
    }
    let (cx, cy) = ((tile.left + tile.right) / 2.0, (tile.top + tile.bottom) / 2.0);
    let base = (tile.right - tile.left).min(tile.bottom - tile.top) / 2.0 * 0.82;
    // uma cópia só, 88% da largura, 16 pt acima e 55% de opacidade: lê como "tem mais atrás"
    let lado = base * 2.0 * 0.88;
    let k = lado / bs.width.max(bs.height);
    let (dw, dh) = (bs.width * k, bs.height * k);
    dc.DrawBitmap(&b, Some(&rf(cx - dw / 2.0, cy - dh / 2.0 - 16.0, cx + dw / 2.0, cy + dh / 2.0 - 16.0)), 0.55, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
}
/// a dica do ↓: um chevron pequeno na parte de baixo do ícone escolhido (para cima quando a linha de janelas está aberta)
unsafe fn chevron(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, tile: RectF, para_cima: bool, dark: bool) {
    let cx = (tile.left + tile.right) / 2.0;
    let cy = tile.bottom - 6.5;
    let (w_, h_) = (4.0, 2.0);
    let s = if para_cima { -1.0 } else { 1.0 };
    // sombra leve embaixo: o ícone do app pode ser claro
    for (cor, dy) in [(col(0.0, 0.0, 0.0, 0.30), 1.0), (if dark { col(1.0, 1.0, 1.0, 0.60) } else { col(0.0, 0.0, 0.0, 0.45) }, 0.0)] {
        br.SetColor(&cor);
        dc.DrawLine(pt(cx - w_, cy - h_ * s + dy), pt(cx, cy + h_ * s + dy), br, 1.4, None);
        dc.DrawLine(pt(cx, cy + h_ * s + dy), pt(cx + w_, cy - h_ * s + dy), br, 1.4, None);
    }
}
/// o retângulo de uma janela na linha de baixo (em pt)
fn win_rect(i: usize) -> RectF {
    let st = s();
    let x = win_row_left() + i as f32 * (WIN_W + WIN_GAP);
    let y = st.m.panel_h + WIN_TOP;
    rf(x, y, x + WIN_W, y + WIN_H)
}
/// x do começo da linha de ícones de apps: centrada no painel (quando a linha de janelas é mais larga)
fn apps_row_left() -> f32 {
    let st = s();
    let m = &st.m;
    let linha = st.list.len() as f32 * m.pitch + (m.tile - m.pitch);
    ((panel_w() - linha) / 2.0).max(0.0)
}
/// camada recortada num retângulo de cantos arredondados (a miniatura tem cantos)
unsafe fn push_round(rt: &ID2D1RenderTarget, r: RectF, rad: f32) -> bool {
    let Ok(fac) = rt.GetFactory() else { return false };
    let Ok(g) = fac.CreateRoundedRectangleGeometry(&comum::rr(r, rad, rad)) else { return false };
    let lp = D2D1_LAYER_PARAMETERS {
        contentBounds: rf(-1e7, -1e7, 1e7, 1e7),
        geometricMask: std::mem::ManuallyDrop::new(Some(g.cast().unwrap())),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: comum::mat::ident(),
        opacity: 1.0,
        opacityBrush: std::mem::ManuallyDrop::new(None),
        layerOptions: D2D1_LAYER_OPTIONS_NONE,
    };
    rt.PushLayer(&lp, None);
    let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
    true
}
/// a miniatura da janela i como bitmap do alvo atual (guardada por HWND; refeita quando o alvo muda)
fn prev_bmp_of(rt: &ID2D1RenderTarget, i: usize) -> Option<ID2D1Bitmap> {
    let st = s();
    let alvo = rt.as_raw() as usize;
    if st.prev_rt != alvo {
        st.prev_bmp.clear();
        st.prev_rt = alvo;
    }
    let h = st.win_list.get(i)?.hwnd;
    let chave = h.0 as isize;
    if let Some(b) = st.prev_bmp.get(&chave) {
        return b.clone();
    }
    let px = st.prev.get(&chave).cloned().flatten();
    let b = px.and_then(|(px, w, h)| ui::bitmap(rt, w, h, &px));
    st.prev_bmp.insert(chave, b.clone());
    b
}
/// a linha das janelas do app escolhido: miniatura de cada uma com o título cortado com "…"; a escolhida
/// fica com o aro claro grosso
unsafe fn draw_win_row(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, dark: bool, tahoe: bool) {
    let st = s();
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let tf = ui::format(10.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
    // título que não cabe vira "…" em vez de passar do quadro
    let dots = ui::dw().CreateEllipsisTrimmingSign(&tf).ok();
    let tr = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
    let _ = tf.SetTrimming(&tr, dots.as_ref());
    for i in 0..st.win_list.len() {
        let r = win_rect(i);
        let prev = rf(r.left, r.top, r.right, r.top + PREV_H);
        let tit = rf(r.left + 2.0, r.top + PREV_H + 3.0, r.right - 2.0, r.bottom);
        let bmp = prev_bmp_of(&rt, i);
        if push_round(&rt, prev, 6.0) {
            // fundo escuro: a miniatura de um app escuro não some no vidro
            br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
            dc.FillRectangle(&prev, br);
            if let Some(b) = &bmp {
                let bs = b.GetSize();
                let k = ((prev.right - prev.left) / bs.width).min((prev.bottom - prev.top) / bs.height);
                let (dw, dh) = (bs.width * k, bs.height * k);
                let (cx, cy) = ((prev.left + prev.right) / 2.0, (prev.top + prev.bottom) / 2.0);
                dc.DrawBitmap(b, Some(&rf(cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            } else {
                // sem a miniatura (captura falhou): o ícone do app no lugar
                draw_icon_sz(dc, st.sel, (prev.left + prev.right) / 2.0, (prev.top + prev.bottom) / 2.0, PREV_H * 0.5);
            }
            rt.PopLayer();
        }
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.18) } else { col(0.0, 0.0, 0.0, 0.10) });
        dc.DrawRoundedRectangle(&comum::rr(prev, 6.0, 6.0), br, 1.0, None);
        if i == st.win_sel {
            br.SetColor(&col(1.0, 1.0, 1.0, if tahoe && !dark { 0.95 } else { 0.85 }));
            dc.DrawRoundedRectangle(&comum::rr(rf(prev.left - 2.0, prev.top - 2.0, prev.right + 2.0, prev.bottom + 2.0), 8.0, 8.0), br, 2.5, None);
        }
        let titulo = st.win_list.get(i).map(|w| w.title.clone()).unwrap_or_default();
        let titulo = if titulo.is_empty() { st.list.get(st.sel).map(|e| e.name.clone()).unwrap_or_default() } else { titulo };
        br.SetColor(&if i == st.win_sel {
            if dark { col(1.0, 1.0, 1.0, 0.98) } else { col(0.0, 0.0, 0.0, 0.95) }
        } else if dark {
            col(1.0, 1.0, 1.0, 0.70)
        } else {
            col(0.0, 0.0, 0.0, 0.60)
        });
        dc.DrawText(&w(&titulo), &tf, &tit, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
}
fn begin() -> Option<(ID2D1DeviceContext, f32, f32, i32, i32)> {
    let st = s();
    let (w, h) = (panel_w(), panel_h());
    let k = sc();
    let (wpx, hpx) = ((w * st.k * k).round() as i32, (h * st.k * k).round() as i32);
    if let Some(fp) = st.foto {
        st.s.foto_pos = fp;
    }
    let dc = ui::gpu_begin(&mut st.s, wpx, hpx, k * st.k)?;
    Some((dc, w, h, wpx, hpx))
}
/// Leopard: o seletor do 10.5 — painel preto translúcido de cantos 18 com o fio claro, o escolhido num quadrado cinza
fn paint_leopard() {
    let st = s();
    unsafe {
        if !st.back.0.is_null() && IsWindowVisible(st.back).as_bool() {
            let _ = ShowWindow(st.back, SW_HIDE); // sem o vidro desfocado: o 10.5 não desfocava
        }
    }
    let Some((dc, pw, ph, _, _)) = begin() else { return };
    let m = st.m;
    unsafe {
        let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else {
            ui::gpu_end(&mut st.s);
            return;
        };
        let r = 18.0;
        if st.foto.is_some() {
            backdrop::foto_vidro(&dc, rf(0.0, 0.0, pw, ph), r, col(0.06, 0.06, 0.07, 0.0));
        }
        br.SetColor(&col(0.06, 0.06, 0.07, 0.66));
        dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, pw, ph), r, r), &br);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.22));
        dc.DrawRoundedRectangle(&comum::rr(rf(0.5, 0.5, pw - 0.5, ph - 0.5), r - 0.5, r - 0.5), &br, 1.0, None);
        // "Animações líquidas": o quadrado cinza do escolhido anda e estica na mola BLOB do rust-glass (sem o vidro)
        let liq = comum::liquido::ligado() && !anim::reduce_motion() && st.sel < st.list.len();
        if liq {
            let (t, _) = sel_liquida(st.sel, m.pitch, m.tile, m.pad_top);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.20));
            dc.FillRoundedRectangle(&comum::rr(t, 10.0, 10.0), &br);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.30));
            dc.DrawRoundedRectangle(&comum::rr(rf(t.left + 0.5, t.top + 0.5, t.right - 0.5, t.bottom - 0.5), 9.5, 9.5), &br, 1.0, None);
        }
        for i in 0..st.list.len() {
            let x = apps_row_left() + i as f32 * m.pitch;
            let tile = rf(x, m.pad_top, x + m.tile, m.pad_top + m.tile);
            if i == st.sel && !liq {
                br.SetColor(&col(1.0, 1.0, 1.0, 0.20));
                dc.FillRoundedRectangle(&comum::rr(tile, 10.0, 10.0), &br);
                br.SetColor(&col(1.0, 1.0, 1.0, 0.30));
                dc.DrawRoundedRectangle(&comum::rr(rf(tile.left + 0.5, tile.top + 0.5, tile.right - 0.5, tile.bottom - 0.5), 9.5, 9.5), &br, 1.0, None);
            }
            if st.list[i].n > 1 {
                pilha(&dc, i, tile);
            }
            draw_icon(&dc, i, tile, 0.8);
            if i == st.sel && st.list[i].n > 1 {
                chevron(&dc, &br, tile, st.janelas, true);
            }
        }
        if let Some(e) = st.list.get(st.sel) {
            thread_local!(static TF: IDWriteTextFormat = {
                let f = ui::format_face("Lucida Sans Unicode", 13.0, DWRITE_FONT_WEIGHT_BOLD);
                unsafe { let _ = comum::cjk::alinhar(&f, DWRITE_TEXT_ALIGNMENT_CENTER); }
                f
            });
            let cx = apps_row_left() + st.sel as f32 * m.pitch + m.tile / 2.0;
            br.SetColor(&col(1.0, 1.0, 1.0, 0.97));
            dc.DrawText(&w(&e.name), &TF.with(|t| t.clone()), &rf(cx - 140.0, m.label_cy - 10.0, cx + 140.0, m.label_cy + 10.0), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        if st.janelas {
            draw_win_row(&dc, &br, true, false);
        }
    }
    ui::gpu_end(&mut st.s);
}
thread_local! {
    static SEL_LIQ: std::cell::RefCell<(comum::liquido::Thumb, comum::liquido::Relogio, Option<usize>)> = std::cell::RefCell::new(Default::default());
}
const T_LIQ: usize = 0x5E1;
/// a bolha do escolhido agora (retângulo e o quadro do Thumb) e o relógio dos quadros enquanto ela anda
fn sel_liquida(sel: usize, pitch: f32, tile: f32, top: f32) -> (RectF, comum::liquido::ThumbFrame) {
    let x0 = apps_row_left();
    let alvo = x0 + sel as f32 * pitch + tile / 2.0;
    let (pos, f) = SEL_LIQ.with(|e| {
        let mut e = e.borrow_mut();
        let dt = e.1.dt();
        if e.2.is_none() {
            e.0.pos.set(alvo - x0);
        } else if e.2 != Some(sel) && e.0.lift.value < 0.3 {
            e.0.lift.value = 0.31;
        }
        e.2 = Some(sel);
        let flex = comum::liquido::ThumbFlex::BLOB.liquid(comum::liquido::Material::BLOB.liquidity);
        let k = tile / 54.0;
        let f = e.0.step_flex(dt, alvo - x0, comum::liquido::Tuning::new(0.30, 0.90), false, comum::liquido::v2(tile, tile), comum::liquido::v2(tile * 1.07 + 4.0 * k, tile * 1.07 + 4.0 * k), flex);
        if !f.movendo {
            e.1.parar();
        }
        (e.0.pos.value, f)
    });
    unsafe {
        // no ritmo da tela (o timer de 16 ms caía em 31 ms: a bolha andava aos trancos)
        crate::ui::frame_clock(s().wnd, WM_SEL_LIQ, f.movendo);
    }
    // a bolha levantada (1,07 × o quadrado + 4) e esticada pela mola (até ~16 % mais larga ao sair, mais alta ao frear)
    // passava da borda do painel no primeiro e no último app (margem de 13,5 a 19 pt) e era cortada pela janela; fica
    // dentro do painel, a 3 pt da borda (embaixo não: ali vem o nome e, às vezes, a fileira de janelas)
    let r = comum::liquido::thumb_rect(comum::liquido::v2(x0 + pos, top + tile / 2.0), &f, 1.0);
    let lim = rf(3.0f32.min(x0), 3.0f32.min(top), (panel_w() - 3.0).max(x0 + pitch * (sel as f32) + tile), 1e6);
    (comum::liquido::caber_em(r, lim), f)
}
/// o seletor fechou: a bolha começa de novo no lugar na próxima vez
fn sel_liquida_zera() {
    crate::ui::frame_clock(s().wnd, WM_SEL_LIQ, false);
    SEL_LIQ.with(|e| *e.borrow_mut() = Default::default());
}
fn paint() {
    let st = s();
    if !st.visible {
        return;
    }
    if liquid::leopard() {
        paint_leopard();
        return;
    }
    let Some((dc, pw, ph, wpx, hpx)) = begin() else { return };
    let m = st.m;
    let dark = ui::dark();
    let tahoe = liquid::on();
    let r = panel_r();
    let tint = if dark { col(0.15, 0.15, 0.16, if tahoe { 0.45 } else { 0.62 }) } else { col(0.96, 0.96, 0.95, if tahoe { 0.30 } else { 0.42 }) };
    unsafe {
        let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else {
            ui::gpu_end(&mut st.s);
            return;
        };
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        if st.foto.is_some() {
            backdrop::foto_vidro(&dc, rf(0.0, 0.0, pw, ph), r, tint);
        } else if !st.glass {
            br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.96) } else { col(0.93, 0.93, 0.93, 0.96) });
            dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, pw, ph), r, r), &br);
        }
        if tahoe {
            if !backdrop::liquid() || st.foto.is_some() {
                liquid::rim0(&rt, rf(0.0, 0.0, pw, ph), r, dark); // com o Liquid Glass o vidro já tem o contorno
            }
        } else {
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.35) });
            dc.DrawRoundedRectangle(&comum::rr(rf(0.5, 0.5, pw - 0.5, ph - 0.5), r - 0.5, r - 0.5), &br, 1.0, None);
        }
        // "Animações líquidas": o escolhido anda como a bolha da TabBar do rust-glass (pula para a lente na troca, estica
        // na viagem e assenta sem tremer); a lente BLOB vem depois dos ícones, dobrando-os
        // (o movimento em todos os temas; o vidro da lente só no Tahoe/Golden Gate)
        let liq = comum::liquido::ligado() && !anim::reduce_motion();
        let bolha = if liq && st.sel < st.list.len() { Some(sel_liquida(st.sel, m.pitch, m.tile, m.pad_top)) } else { None };
        if let Some((r_, _)) = bolha {
            if tahoe {
                let tr_ = (r_.bottom - r_.top).min(r_.right - r_.left) * 0.26;
                br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.34) } else { col(0.0, 0.0, 0.0, 0.14) });
                dc.FillRoundedRectangle(&comum::rr(r_, tr_, tr_), &br);
            } else {
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.22) });
                dc.FillRoundedRectangle(&comum::rr(r_, 5.0, 5.0), &br);
            }
        }
        for i in 0..st.list.len() {
            let x = apps_row_left() + i as f32 * m.pitch;
            let tile = rf(x, m.pad_top, x + m.tile, m.pad_top + m.tile);
            if liq {
            } else if i == st.sel && tahoe {
                // Tahoe: o escolhido num quadrado MAIS ESCURO e translúcido, cantos de ~26% e um fio claro
                let tr_ = (tile.right - tile.left) * 0.26;
                br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.34) } else { col(0.0, 0.0, 0.0, 0.14) });
                dc.FillRoundedRectangle(&comum::rr(tile, tr_, tr_), &br);
                br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.18 } else { 0.40 }));
                dc.DrawRoundedRectangle(&comum::rr(rf(tile.left + 0.5, tile.top + 0.5, tile.right - 0.5, tile.bottom - 0.5), tr_, tr_), &br, 1.0, None);
            } else if i == st.sel {
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.22) });
                dc.FillRoundedRectangle(&comum::rr(tile, 5.0, 5.0), &br);
            }
            if st.list[i].n > 1 {
                pilha(&dc, i, tile);
            }
            // o desenho visível do ícone tem 78: os do Mac têm margem transparente (corpo = 80,5% da imagem)
            draw_icon(&dc, i, tile, 0.805);
            if i == st.sel && st.list[i].n > 1 {
                chevron(&dc, &br, tile, st.janelas, dark);
            }
        }
        if let Some((r_, f)) = bolha.filter(|_| tahoe) {
            let lift = f.lift.clamp(0.0, 1.0);
            if lift > 0.003 {
                let round = comum::liquido::Corner::Stretched { base: f.base, power: comum::liquido::lerp(2.18, 2.3, lift) };
                let mut g = comum::liquido::Vidro::new(r_, round, comum::liquido::Material::BLOB).presence(lift).darkness(dark as u32 as f32);
                g.light_bend = f.bend;
                let _ = comum::liquido_gpu::desenhar(&dc, &g, comum::liquido_gpu::Fundo::Alvo, 0);
            }
        }
        if let Some(e) = st.list.get(st.sel) {
            let tf = ui::format(12.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
            let cx = apps_row_left() + st.sel as f32 * m.pitch + m.tile / 2.0;
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.80) } else { col(0.0, 0.0, 0.0, 0.70) });
            dc.DrawText(&w(&e.name), &tf, &rf(cx - 120.0, m.label_cy - 10.0, cx + 120.0, m.label_cy + 10.0), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
        if st.janelas {
            draw_win_row(&dc, &br, dark, tahoe);
        }
    }
    ui::gpu_end(&mut st.s);
    if st.glass && st.foto.is_none() {
        backdrop::set(st.back, wpx as f32, hpx as f32, r * st.k * sc(), tint);
    }
}
thread_local! {
    /// quando o Alt+Tab começou (anim::now), para medir o 1º quadro
    static ABERTO_EM: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
}
fn show_now() {
    let st = s();
    unsafe {
        let _ = KillTimer(st.wnd, T_SHOWNOW);
        if !st.visible || IsWindowVisible(st.wnd).as_bool() {
            return;
        }
        if !liquid::leopard() {
            let _ = SetWindowPos(st.back, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        // o 1º quadro na tela: a próxima atualização do compositor depois de mostrar (medido numa thread, sem segurar
        // a interface)
        let t0 = ABERTO_EM.with(|a| a.replace(0.0));
        if t0 > 0.0 {
            let mostrou = anim::now();
            std::thread::spawn(move || {
                let _ = comum::windows::Win32::Graphics::Dwm::DwmFlush();
                let fim = anim::now();
                log!("alt-tab: 1º quadro {:.0} ms (mostrado em {:.0} ms, +{:.0} ms até a tela)", fim - t0, mostrou - t0, fim - mostrou);
            });
        }
    }
}
static CURSOR_REF: Global<POINT> = Global::new(POINT { x: 0, y: 0 });
/// a tela onde o seletor abre: a do ponteiro, ou a principal quando travado nos ajustes
fn selector_monitor() -> HMONITOR {
    unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        // Ajustes > Teclado > "Alt+Tab: seletor só na tela principal" (seletor_tela_principal=1): o seletor abre sempre
        // no meio da tela principal, mesmo com o ponteiro em outra tela. Desligado, abre na tela do ponteiro
        let travado = shell::setting("seletor_tela_principal", "0") == "1";
        if travado {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY)
        }
    }
}
fn show() {
    let st = s();
    if st.visible || !st.active {
        return;
    }
    st.m = metricas();
    unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        *CURSOR_REF.get() = c; // issue #324: só mexer o mouse muda a seleção
        let tela = selector_monitor();
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(tela, &mut mi);
        let mon = mi.rcMonitor;
        let k = ui::scale_mon(tela); // a da janela ainda é a do monitor onde abriu da última vez
        st.k = 1f32.min((mon.right - mon.left) as f32 * 0.94 / k / panel_w()); // encolhe quando não cabe
        let (wpx, hpx) = ((panel_w() * st.k * k).round() as i32, (panel_h() * st.k * k).round() as i32);
        let (x, y) = ((mon.left + mon.right - wpx) / 2, (mon.top + mon.bottom - hpx) / 2);
        // desenha antes de aparecer: o primeiro quadro já vem com os ícones
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        if st.glass {
            // o fundo atrás do seletor montado agora, antes do primeiro quadro do vidro: antes ele saía com o fundo da
            // última abertura (a janela da frente de antes) e só depois atualizava (o atraso do Alt+Tab, 18/12)
            crate::backdrop::rg::montar_area_agora(RECT { left: x, top: y, right: x + wpx, bottom: y + hpx });
        }
        st.visible = true;
        paint();
        let _ = SetWindowPos(st.back, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        if st.glass {
            // a área reservada passa a ser a deste monitor/tamanho (a próxima abertura já acha tudo capturado)
            crate::backdrop::rg::manter_area(st.back.0 as isize, Some(RECT { left: x, top: y, right: x + wpx, bottom: y + hpx }));
        }
        // O fundo já foi montado agora (montar_area_agora) e o vidro desenhado neste mesmo passo: mostra já, no mesmo
        // quadro do compositor em que o vidro novo entra (a Composição confirma tudo no fim deste passo da thread).
        // Antes esperava a confirmação assíncrona (1 a 3 quadros, até 50 ms) e o Alt+Tab abria com um tranco
        show_now();
    }
}
/// o painel mudou de tamanho (a linha de janelas abriu/fechou): recentra e redesenha
fn reposition() {
    let st = s();
    if !st.visible {
        return;
    }
    unsafe {
        let tela = selector_monitor();
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(tela, &mut mi);
        let mon = mi.rcMonitor;
        let k = ui::scale_mon(tela);
        st.k = 1f32.min((mon.right - mon.left) as f32 * 0.94 / k / panel_w());
        let (wpx, hpx) = ((panel_w() * st.k * k).round() as i32, (panel_h() * st.k * k).round() as i32);
        let (x, y) = ((mon.left + mon.right - wpx) / 2, (mon.top + mon.bottom - hpx) / 2);
        // o vidro primeiro e o conteúdo depois: o conteúdo tem de ficar por cima (como no show_now)
        let _ = SetWindowPos(st.back, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
    }
    paint(); // o paint() reajusta o vidro do fundo ao tamanho novo
}
fn hide() {
    sel_liquida_zera();
    let st = s();
    unsafe {
        let _ = KillTimer(st.wnd, T_SHOW);
        let _ = KillTimer(st.wnd, T_SHOWNOW);
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    st.visible = false;
    st.active = false;
    st.janelas = false;
    st.win_list.clear();
    st.win_sel = 0;
    st.prev.clear(); // a próxima abertura fotografa de novo (as janelas mudam)
    st.prev_bmp.clear();
}
/// a ordem da linha de janelas: a mais recente primeiro; as sem histórico ficam na ordem da pilha
fn ordem_recente(ws: &mut [apps::AppWin], rec: &[WindowFocus]) {
    ws.sort_by_key(|w| rec.iter().position(|r| r.hwnd == w.hwnd).unwrap_or(usize::MAX));
}
/// as janelas do app escolhido, a mais recente primeiro (o histórico de foco do seletor)
fn janelas_do_app(id: &str) -> Vec<apps::AppWin> {
    let Some(a) = apps::find_by_id(id) else { return Vec::new() };
    let mut ws = a.wins.clone();
    ordem_recente(&mut ws, &s().recent_windows);
    ws
}
/// a parte visível da janela (sem a borda invisível do DWM), no espaço da janela inteira: é o que a miniatura do
/// DWM espera em rcSource (a origem dela fica no canto da janela inteira)
fn fonte_visivel(h: HWND) -> Option<RECT> {
    unsafe {
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_err() {
            return None;
        }
        let (ww, wh) = (wr.right - wr.left, wr.bottom - wr.top);
        if ww < 8 || wh < 8 {
            return None;
        }
        let mut efb = RECT::default();
        let ok = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut efb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_ok()
            && efb.right - efb.left >= 8
            && efb.bottom - efb.top >= 8;
        let (l, t, r, b) = if ok {
            (efb.left - wr.left, efb.top - wr.top, efb.right - wr.left, efb.bottom - wr.top)
        } else {
            (0, 0, ww, wh)
        };
        Some(RECT { left: l.max(0), top: t.max(0), right: r.min(ww), bottom: b.min(wh) })
    }
}
/// a miniatura de uma janela, já no tamanho do quadro (o DWM escala: não custa o tamanho real)
fn previa_de(h: HWND) -> Option<(Vec<u8>, u32, u32)> {
    let src = fonte_visivel(h)?;
    let (sw, sh) = (src.right - src.left, src.bottom - src.top);
    if sw < 8 || sh < 8 {
        return None;
    }
    let k = sc();
    let caixa_w = ((WIN_W - 4.0) * k).round() as i32;
    let caixa_h = (PREV_H * k).round() as i32;
    let f = (caixa_w as f32 / sw as f32).min(caixa_h as f32 / sh as f32);
    let ow = ((sw as f32 * f).round() as u32).max(4);
    let oh = ((sh as f32 * f).round() as u32).max(4);
    fotojanela::window_escalado(h, src, ow, oh, 0.0)
}
/// ↓: abre a linha das janelas do app escolhido (com a miniatura de cada uma)
fn abrir_janelas() {
    let Some(id) = selected_id() else { return };
    let ws = janelas_do_app(&id);
    let st = s();
    st.win_list = ws;
    st.win_sel = 0;
    // uma janela só não tem o que escolher: a linha não abre (↓ e as setas não fazem nada)
    st.janelas = st.win_list.len() > 1;
    if !st.janelas {
        return;
    }
    let t0 = anim::now();
    let mut novas = 0;
    let hs: Vec<HWND> = st.win_list.iter().take(MAX_PREVIAS).map(|w| w.hwnd).collect();
    for h in hs {
        if st.prev.contains_key(&(h.0 as isize)) {
            continue;
        }
        // minimizada ou oculta atrás de outras: a captura sai vazia, fica o ícone do app
        let p = if unsafe { IsIconic(h).as_bool() } || apps::is_hidden(h) { None } else { previa_de(h) };
        if p.is_some() {
            novas += 1;
        }
        st.prev.insert(h.0 as isize, p);
    }
    if novas > 0 {
        log!("seletor: {novas} miniatura(s) em {:.1} ms", anim::now() - t0);
    }
}
fn fechar_janelas() {
    let st = s();
    st.janelas = false;
    st.win_list.clear();
    st.win_sel = 0;
}
fn move_janela(dir: i32) {
    let st = s();
    let n = st.win_list.len() as i32;
    if n == 0 {
        return;
    }
    st.win_sel = (((st.win_sel as i32 + dir) % n + n) % n) as usize;
    paint();
}
fn selected_id() -> Option<String> {
    s().list.get(s().sel).map(|e| e.id.clone())
}
fn hit_icon(l: LPARAM) -> Option<usize> {
    let st = s();
    let k = sc() * st.k;
    let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    if y < st.m.pad_top || y > st.m.pad_top + st.m.tile {
        return None;
    }
    let i = ((x - apps_row_left()) / st.m.pitch).floor();
    (i >= 0.0 && (i as usize) < st.list.len()).then_some(i as usize)
}
fn hit_window(l: LPARAM) -> Option<usize> {
    let st = s();
    if !st.janelas {
        return None;
    }
    let k = sc() * st.k;
    let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    for i in 0..st.win_list.len() {
        let r = win_rect(i);
        if x >= r.left && x <= r.right && y >= r.top && y <= r.bottom {
            return Some(i);
        }
    }
    None
}
fn commit() {
    // a linha das janelas aberta: vai para a janela escolhida, não só para o app
    let id = selected_id();
    let win = if s().janelas { s().win_list.get(s().win_sel).map(|w| w.hwnd) } else { None };
    hide();
    if let Some(h) = win {
        if let Some(a) = apps::of_window(h) {
            log!("seletor: janela de {}", a.name);
            apps::activate_window(a, h);
            return;
        }
        // a janela sumiu com o seletor aberto: cai para o app
    }
    let Some(a) = id.and_then(|i| apps::find_by_id(&i)) else { return };
    log!("seletor: {}", a.name);
    if a.wins.is_empty() {
        apps::launch(a, ""); // o Finder sem janela: abre uma
    } else {
        apps::activate(a);
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            return LRESULT(0);
        }
        WM_SEL_LIQ => {
            if !s().visible {
                // fechado no meio da corrida: o relógio ficava ligado (o log viu "msg 32800 ligado há 7 s") e mandava
                // um quadro por atualização da tela para nada
                crate::ui::frame_clock(h, WM_SEL_LIQ, false);
                return LRESULT(0);
            }
            paint(); // a bolha do escolhido andando
            return LRESULT(0);
        }
        WM_TIMER => {
            if w_.0 == T_LIQ {
                paint(); // a bolha do escolhido andando
                return LRESULT(0);
            }
            if w_.0 == T_SHOW {
                let _ = KillTimer(h, T_SHOW);
                show();
            } else if w_.0 == T_SHOWNOW {
                show_now(); // segurança: o aviso não veio
            }
            return LRESULT(0);
        }
        WM_SHOWNOW => {
            show_now();
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize), // o app de baixo continua com o teclado
        WM_CLOSE => {
            if st.active {
                hide(); // nunca destrói
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            // issue #324: o Windows manda WM_MOUSEMOVE para a janela que aparece debaixo de um cursor parado (jogo que
            // prende o mouse no centro): sem mexer o mouse, a seleção do teclado não é trocada pelo ícone embaixo dele
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let r = CURSOR_REF.get();
            if p.x == r.x && p.y == r.y {
                return LRESULT(0);
            }
            *r = p;
            if let Some(i) = hit_window(l) {
                if i != st.win_sel {
                    st.win_sel = i;
                    paint();
                }
                return LRESULT(0);
            }
            if let Some(i) = hit_icon(l) {
                if i != st.sel {
                    st.sel = i;
                    if st.janelas {
                        // o ponteiro trocou de app: a linha mostra as janelas do novo
                        abrir_janelas();
                        reposition();
                    } else {
                        paint();
                    }
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(i) = hit_window(l) {
                st.win_sel = i;
                commit();
            } else if let Some(i) = hit_icon(l) {
                st.sel = i;
                fechar_janelas(); // clicar no ícone abre o app, não uma janela escolhida
                commit();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w_, l)
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}
pub fn icons_changed() {
    let st = s();
    st.cache.clear();
    for e in st.list.iter_mut() {
        e.bmp = None;
    }
}
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellSeletorFundo"), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellSeletor"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        st.back = CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP, w!("ShellSeletorFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.wnd = CreateWindowExW(ex | WS_EX_NOREDIRECTIONBITMAP, w!("ShellSeletor"), w!("Seletor de Apps"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let corner: u32 = if st.glass { 1 } else { 2 };
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(ex, w!("ShellSeletorFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            ui::acrylic(st.back, if ui::dark() { 0xC020_1E1E } else { 0xC0F6_F6F6 });
        }
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
    }
    apps::ours().push(st.wnd);
    apps::ours().push(st.back);
    st.s.hwnd = st.wnd;
    if st.glass {
        // o vidro real já monta e captura o meio da tela principal (onde o seletor abre): antes, no Alt+Tab, o vidro
        // aparecia com o papel de parede e só depois mostrava a janela da frente (Discord, 16/12)
        unsafe {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY), &mut mi);
            let m = mi.rcMonitor;
            let (w, h) = (m.right - m.left, m.bottom - m.top);
            let faixa = RECT { left: m.left + w * 3 / 100, top: m.top + h * 35 / 100, right: m.right - w * 3 / 100, bottom: m.top + h * 65 / 100 };
            crate::backdrop::rg::manter_area(st.back.0 as isize, Some(faixa));
        }
    }
    true
}
pub fn is_active() -> bool {
    s().active
}
/// Tab/Shift+Tab com o Alt seguro (vem do gancho de teclado)
pub fn step(dir: i32) {
    if !s().active {
        let t0 = anim::now();
        ABERTO_EM.with(|a| a.set(t0));
        collect();
        log!("seletor: lista em {:.1} ms", anim::now() - t0);
        let st = s();
        if st.list.is_empty() {
            return;
        }
        st.active = true;
        let n = st.list.len();
        st.sel = if n > 1 {
            if dir > 0 {
                st.frente_na_lista as usize // o app anterior
            } else {
                n - 1
            }
        } else {
            0
        };
        show(); // aparece junto com o Tab, como o Cmd+Tab do Mac
        return;
    }
    let st = s();
    let n = st.list.len() as i32;
    st.sel = (((st.sel as i32 + dir) % n + n) % n) as usize;
    if st.janelas {
        // a linha aberta acompanha o app: mostra as janelas do novo escolhido
        abrir_janelas();
        reposition();
    } else if !st.visible {
        unsafe {
            let _ = KillTimer(st.wnd, T_SHOW);
        }
        show();
    } else {
        paint();
    }
}
pub fn key(vk: u32) {
    let st = s();
    if !st.active {
        return;
    }
    match vk {
        x if x == VK_ESCAPE.0 as u32 => hide(),
        x if x == VK_LEFT.0 as u32 => {
            if st.janelas {
                move_janela(-1)
            } else {
                step(-1)
            }
        }
        x if x == VK_RIGHT.0 as u32 => {
            if st.janelas {
                move_janela(1)
            } else {
                step(1)
            }
        }
        // ↓ abre as janelas do app escolhido, ↑ fecha (como no Mac)
        x if x == VK_DOWN.0 as u32 => {
            if !st.janelas {
                abrir_janelas();
                if st.janelas {
                    reposition();
                }
            }
        }
        x if x == VK_UP.0 as u32 => {
            if st.janelas {
                fechar_janelas();
                reposition();
            }
        }
        x if x == 'Q' as u32 => {
            // encerra o escolhido e continua no seletor (como no Mac)
            let Some(a) = selected_id().and_then(|i| apps::find_by_id(&i)) else { return };
            apps::quit(a);
            st.list.remove(st.sel);
            if st.list.is_empty() {
                hide();
                return;
            }
            st.sel = st.sel.min(st.list.len() - 1);
            fechar_janelas();
            st.visible = false; // o painel encolhe: mostra de novo, recentrado
            show();
        }
        x if x == 'H' as u32 => {
            if let Some(a) = selected_id().and_then(|i| apps::find_by_id(&i)) {
                apps::hide(a);
            }
        }
        _ => {}
    }
}
pub fn release() {
    if s().active {
        commit();
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;

    #[test]
    fn previous_window_comes_before_less_recent_apps() {
        let window = |id: usize| WindowFocus { hwnd: HWND(id as *mut _), pid: id as u32 };
        let discord = window(1);
        let game = window(2);
        let blitz = window(3);
        let mut history = Vec::new();
        for focus in [discord, game, blitz] {
            record_focus(&mut history, focus);
        }
        assert_eq!(history, [blitz, game, discord]);
        record_focus(&mut history, game);
        assert_eq!(history, [game, blitz, discord]);
    }

    #[test]
    fn app_windows_follow_recent_focus() {
        let w = |id: usize, title: &str| apps::AppWin { hwnd: HWND(id as *mut _), title: title.into(), minimized: false };
        let mut ws = [w(1, "a"), w(2, "b"), w(3, "c")];
        let rec = [WindowFocus { hwnd: HWND(3 as *mut _), pid: 3 }, WindowFocus { hwnd: HWND(1 as *mut _), pid: 1 }];
        ordem_recente(&mut ws, &rec);
        // c foi a última usada, depois a; b (sem histórico) fica na ordem antiga
        assert_eq!(ws.iter().map(|w| w.title.as_str()).collect::<Vec<_>>(), ["c", "a", "b"]);
    }
}
/// modo foto: o seletor no meio da tela com os apps fixos do Dock (o 2º escolhido, como num Alt+Tab)
pub fn foto(tela_w: f32, tela_h: f32) {
    let st = s();
    st.m = metricas();
    let order: Vec<String> = apps::list().iter().filter(|a| a.pinned || a.finder).take(8).map(|a| a.id.clone()).collect();
    fill(order);
    st.sel = 1.min(st.list.len().saturating_sub(1));
    st.active = true;
    st.visible = true;
    st.k = 1f32.min(tela_w * 0.94 / panel_w());
    let k = ui::foto_scale();
    st.foto = Some(((tela_w - panel_w() * st.k) / 2.0 * k, (tela_h - st.m.panel_h * st.k) / 2.0 * k));
    paint();
}
