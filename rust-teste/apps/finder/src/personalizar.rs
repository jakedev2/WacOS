//! Personalizar Pasta como no macOS 26/27: um painel pequeno ao lado do clique (não um submenu) com a prévia da pasta,
//! a fileira de cores, os emojis e "Limpar". A escolha vale na hora para todas as pastas selecionadas; Esc, Enter ou um
//! clique fora fecha.
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::Controls::MARGINS;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::pastacor;

const W: f32 = 292.0;
const PAD: f32 = 16.0;
const PREV: f32 = 84.0;
const DOT: f32 = 22.0;
const DOT_GAP: f32 = 7.0;
const CELL: f32 = 36.0;
const COLS: usize = 7;
const BTN_W: f32 = 84.0;
const BTN_H: f32 = 28.0;
const H_CLEAR: i32 = 200;
const H_EMOJI0: i32 = 100;

struct Pop {
    hwnd: HWND,
    rt: Option<ID2D1HwndRenderTarget>,
    paths: Vec<String>,
    dark: bool,
    tahoe: bool,
    family: String,
    hover: i32,
}
static POP: Global<Option<Box<Pop>>> = Global::new(None);

fn dots_y() -> f32 {
    PAD + PREV + 14.0
}
fn sep_y() -> f32 {
    dots_y() + DOT + 14.0
}
fn grid_y() -> f32 {
    sep_y() + 10.0
}
fn rows() -> usize {
    pastacor::EMOJIS.len().div_ceil(COLS)
}
fn btn_y() -> f32 {
    grid_y() + rows() as f32 * CELL + 10.0
}
fn height() -> f32 {
    btn_y() + BTN_H + PAD
}
fn preview_rect() -> RectF {
    let x = (W - PREV) / 2.0;
    rf(x, PAD, x + PREV, PAD + PREV)
}
fn dot_rect(i: usize) -> RectF {
    let total = pastacor::COUNT as f32 * DOT + (pastacor::COUNT as f32 - 1.0) * DOT_GAP;
    let x = (W - total) / 2.0 + i as f32 * (DOT + DOT_GAP);
    rf(x, dots_y(), x + DOT, dots_y() + DOT)
}
fn cell_rect(i: usize) -> RectF {
    let x0 = (W - COLS as f32 * CELL) / 2.0;
    let (c, r) = (i % COLS, i / COLS);
    let (x, y) = (x0 + c as f32 * CELL, grid_y() + r as f32 * CELL);
    rf(x, y, x + CELL, y + CELL)
}
fn btn_rect() -> RectF {
    let x = (W - BTN_W) / 2.0;
    rf(x, btn_y(), x + BTN_W, btn_y() + BTN_H)
}
fn inr(r: &RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn hit(p: Ponto) -> i32 {
    for i in 0..pastacor::COUNT {
        let r = dot_rect(i);
        if inr(&rf(r.left - DOT_GAP / 2.0, r.top - 4.0, r.right + DOT_GAP / 2.0, r.bottom + 4.0), p) {
            return i as i32;
        }
    }
    for i in 0..pastacor::EMOJIS.len() {
        if inr(&cell_rect(i), p) {
            return H_EMOJI0 + i as i32;
        }
    }
    if inr(&btn_rect(), p) {
        return H_CLEAR;
    }
    -1
}
fn current(pop: &Pop) -> Option<pastacor::Info> {
    pop.paths.first().and_then(|p| pastacor::get(p))
}
/// a mesma regra do submenu antigo: a cor clicada de novo volta ao normal; um emoji sem cor fica na pasta azul
fn apply(pop: &Pop, id: i32) {
    for p in &pop.paths {
        let mut cur = pastacor::get(p).unwrap_or(pastacor::Info { color: -1, emoji: String::new() });
        if id == H_CLEAR {
            cur.color = -1;
            cur.emoji.clear();
        } else if id >= H_EMOJI0 {
            let e = pastacor::EMOJIS[(id - H_EMOJI0) as usize];
            cur.emoji = if cur.emoji == e { String::new() } else { e.to_string() };
            if cur.color < 0 && !cur.emoji.is_empty() {
                cur.color = 5;
            }
        } else {
            cur.color = if cur.color == id { -1 } else { id };
        }
        pastacor::set(p, cur.color, &cur.emoji, pop.tahoe);
    }
    crate::invalidate();
}
fn scale(h: HWND) -> f32 {
    unsafe { GetDpiForWindow(h) as f32 / 96.0 }
}
fn text_format(family: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> Option<IDWriteTextFormat> {
    let f = cjk::format(app2d::dw(), family, weight, DWRITE_FONT_STYLE_NORMAL, size, "pt-br")?;
    unsafe {
        let _ = comum::cjk::alinhar(&f, DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    }
    Some(f)
}
unsafe fn paint(pop: &mut Pop) {
    if pop.rt.is_none() {
        let mut rc = RECT::default();
        let _ = GetClientRect(pop.hwnd, &mut rc);
        let dpi = GetDpiForWindow(pop.hwnd) as f32;
        let p = D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: dpi, dpiY: dpi, ..Default::default() };
        let hp = D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: pop.hwnd, pixelSize: D2D_SIZE_U { width: rc.right as u32, height: rc.bottom as u32 }, presentOptions: D2D1_PRESENT_OPTIONS_NONE };
        pop.rt = app2d::d2d().CreateHwndRenderTarget(&p, &hp).ok();
    }
    let Some(hrt) = pop.rt.clone() else { return };
    let rt: ID2D1RenderTarget = hrt.cast().unwrap();
    let dark = pop.dark;
    let cur = current(pop);
    rt.BeginDraw();
    rt.Clear(Some(&if dark { col(0.17, 0.17, 0.18, 1.0) } else { col(0.965, 0.965, 0.97, 1.0) }));
    let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else {
        let _ = rt.EndDraw(None, None);
        return;
    };
    // prévia: a pasta como vai ficar (sem personalização, a pasta normal do tema)
    let inf = cur.clone().unwrap_or(pastacor::Info { color: -1, emoji: String::new() });
    pastacor::draw_info(&rt, &inf, preview_rect(), pop.tahoe);
    // cores; a escolhida com um anel em volta
    for i in 0..pastacor::COUNT {
        let r = dot_rect(i);
        let (cr, cg, cb) = pastacor::COLORS[i];
        let c = pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        br.SetColor(&col(cr as f32 / 255.0, cg as f32 / 255.0, cb as f32 / 255.0, 1.0));
        rt.FillEllipse(&ell(c, DOT / 2.0, DOT / 2.0), &br);
        let escolhida = cur.as_ref().is_some_and(|x| x.color == i as i32);
        if escolhida || pop.hover == i as i32 {
            let a = if escolhida { 0.55 } else { 0.25 };
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, a) } else { col(0.0, 0.0, 0.0, a) });
            rt.DrawEllipse(&ell(c, DOT / 2.0 + 3.0, DOT / 2.0 + 3.0), &br, 1.5, None);
        }
    }
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.10) });
    rt.FillRectangle(&rf(PAD, sep_y(), W - PAD, sep_y() + 1.0), &br);
    // emojis
    let ef = pastacor::emoji_format(20.0);
    for (i, e) in pastacor::EMOJIS.iter().enumerate() {
        let r = cell_rect(i);
        let inner = rf(r.left + 2.0, r.top + 2.0, r.right - 2.0, r.bottom - 2.0);
        let escolhido = cur.as_ref().is_some_and(|x| x.emoji == *e);
        if escolhido {
            br.SetColor(&col(0.04, 0.52, 1.0, if dark { 0.45 } else { 0.25 }));
            rt.FillRoundedRectangle(&rr(inner, 8.0, 8.0), &br);
        } else if pop.hover == H_EMOJI0 + i as i32 {
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) });
            rt.FillRoundedRectangle(&rr(inner, 8.0, 8.0), &br);
        }
        if let Some(f) = &ef {
            br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            rt.DrawText(&w(e), f, &r, &br, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
    // Limpar (apagado sem personalização)
    let b = btn_rect();
    let ativo = cur.is_some();
    let fundo = if pop.hover == H_CLEAR && ativo { 0.16 } else { 0.09 };
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, fundo + 0.02) } else { col(0.0, 0.0, 0.0, fundo - 0.03) });
    rt.FillRoundedRectangle(&rr(b, BTN_H / 2.0, BTN_H / 2.0), &br);
    if let Some(f) = text_format(&pop.family, 13.0, DWRITE_FONT_WEIGHT_NORMAL) {
        let a = if ativo { 0.88 } else { 0.35 };
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, a) } else { col(0.0, 0.0, 0.0, a) });
        rt.DrawText(&w(&tr("Limpar")), &f, &b, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
    if rt.EndDraw(None, None).is_err() {
        pop.rt = None;
    }
}
fn pop_of(h: HWND) -> Option<&'static mut Pop> {
    POP.get().as_mut().filter(|p| p.hwnd == h).map(|b| &mut **b)
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCCALCSIZE if w_.0 != 0 => return LRESULT(0),
        WM_NCHITTEST => return LRESULT(HTCLIENT as isize),
        WM_ACTIVATE => {
            if loword(w_.0) == WA_INACTIVE {
                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0)); // clicou fora: fecha, como um popover
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if w_.0 as u16 == VK_ESCAPE.0 || w_.0 as u16 == VK_RETURN.0 {
                let _ = DestroyWindow(h);
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if let Some(pop) = pop_of(h) {
                let sc = scale(h);
                let nh = hit(pt(get_x_lparam(l) as f32 / sc, get_y_lparam(l) as f32 / sc));
                if nh != pop.hover {
                    pop.hover = nh;
                    let _ = InvalidateRect(h, None, false);
                }
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
            }
            return LRESULT(0);
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            if let Some(pop) = pop_of(h) {
                pop.hover = -1;
                let _ = InvalidateRect(h, None, false);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some(pop) = pop_of(h) {
                let sc = scale(h);
                let id = hit(pt(get_x_lparam(l) as f32 / sc, get_y_lparam(l) as f32 / sc));
                if id >= 0 && (id != H_CLEAR || current(pop).is_some()) {
                    apply(pop, id);
                    let _ = InvalidateRect(h, None, false);
                }
            }
            return LRESULT(0);
        }
        WM_SIZE => {
            if let Some(rt) = pop_of(h).and_then(|p| p.rt.clone()) {
                let _ = rt.Resize(&D2D_SIZE_U { width: loword(l.0 as usize), height: hiword(l.0 as usize) });
            }
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            if let Some(pop) = pop_of(h) {
                paint(pop);
            }
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_DESTROY => {
            if POP.get().as_ref().is_some_and(|p| p.hwnd == h) {
                *POP.get() = None;
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w_, l)
}
/// abre o painel perto de `at` (tela, onde o menu foi aberto), dentro da área livre do monitor
pub fn show(owner: HWND, at: POINT, paths: Vec<String>, dark: bool, tahoe: bool, family: &str) {
    if paths.is_empty() {
        return;
    }
    static REG: Global<bool> = Global::new(false);
    unsafe {
        if let Some(old) = POP.get().as_ref().map(|p| p.hwnd) {
            let _ = DestroyWindow(old);
        }
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        if !*REG.get() {
            let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ArquivosPersonalizarPasta"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
            RegisterClassW(&wc);
            *REG.get() = true;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut mi);
        let sc = if owner.0.is_null() { 1.0 } else { scale(owner) };
        let (wpx, hpx) = ((W * sc).round() as i32, (height() * sc).round() as i32);
        let wk = mi.rcWork;
        let x = (at.x + (8.0 * sc) as i32).min(wk.right - wpx).max(wk.left);
        let y = (at.y - (24.0 * sc) as i32).min(wk.bottom - hpx).max(wk.top);
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, w!("ArquivosPersonalizarPasta"), w!("Personalizar Pasta"), WS_POPUP | WS_CAPTION, x, y, wpx, hpx, owner, None, hi, None) else { return };
        *POP.get() = Some(Box::new(Pop { hwnd: h, rt: None, paths, dark, tahoe, family: family.into(), hover: -1 }));
        let dm = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &dm as *const _ as *const core::ffi::c_void, 4);
        let corner = 2u32; // cantos redondos do sistema
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const core::ffi::c_void, 4);
        let border = if dark { app2d::colorref(78, 78, 82) } else { app2d::colorref(206, 206, 210) };
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &border as *const _ as *const core::ffi::c_void, 4);
        let mg = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 }; // mantém a sombra
        let _ = DwmExtendFrameIntoClientArea(h, &mg);
        let _ = SetWindowPos(h, HWND_TOP, x, y, wpx, hpx, SWP_FRAMECHANGED);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
    }
}
