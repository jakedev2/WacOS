//! QuickTime Player (src\quicktime\main.cpp): o vídeo no Media Foundation (MFPlay) e a barra de controles flutuante
//! (janela em camadas). Teste: --foto-barra saida.png desenha só a barra de controles fora da tela (nada abre).
#![windows_subsystem = "windows"]

use std::ffi::c_void;

use comum::app2d::{self, *};
use comum::barravideo;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Media::MediaFoundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const WM_MFEVENT: u32 = WM_APP + 5;
const BAR_W: f32 = 520.0;
const BAR_H: f32 = 76.0;
const GG_TOP: f32 = 32.0;
const MF_VERSION: u32 = 0x0002_0070;

#[derive(Default)]
struct St {
    video: HWND,
    bar: HWND,
    top: HWND,
    mp: Option<IMFPMediaPlayer>,
    cb: Option<IMFPMediaPlayerCallback>,
    path: String,
    full: bool,
    ended: bool,
    ready: bool,
    no_video: bool,
    place: WINDOWPLACEMENT,
    volume: f32,
    volume_ini: f32,
    last_move: u32,
    bar_shown: bool,
    scrubbing: bool,
    hits: Vec<barravideo::Hit>,
    tf: std::collections::HashMap<&'static str, IDWriteTextFormat>,
    last_l: isize,
    cursor_t: u32,
}
static A: Global<Option<St>> = Global::new(None);
fn a() -> &'static mut St {
    A.get().as_mut().unwrap()
}
fn tf(n: &str) -> &'static IDWriteTextFormat {
    &a().tf[n]
}
/// Tahoe e Golden Gate: barra unificada e a barra de vídeo nova
fn unified() -> bool {
    comum::tema::vidro() && !a().full
}
fn tick() -> u32 {
    unsafe { GetTickCount() }
}

#[implement(IMFPMediaPlayerCallback)]
struct Cb {
    h: usize,
}
impl IMFPMediaPlayerCallback_Impl for Cb_Impl {
    fn OnMediaPlayerEvent(&self, e: *const MFP_EVENT_HEADER) {
        unsafe {
            let Some(e) = e.as_ref() else { return };
            let h = HWND(self.h as *mut c_void);
            let (w_, l) = if e.eEventType == MFP_EVENT_TYPE_MEDIAITEM_SET {
                (1, e.hrEvent.is_err() as isize)
            } else if e.eEventType == MFP_EVENT_TYPE_PLAYBACK_ENDED {
                (2, 0)
            } else if e.eEventType == MFP_EVENT_TYPE_ERROR {
                (3, e.hrEvent.0 as isize)
            } else {
                return;
            };
            let _ = PostMessageW(h, WM_MFEVENT, WPARAM(w_), LPARAM(l));
        }
    }
}

const POS100NS: GUID = GUID::zeroed(); // MFP_POSITIONTYPE_100NS (GUID_NULL)

fn pos() -> f64 {
    a().mp.as_ref().and_then(|m| unsafe { m.GetPosition(&POS100NS).ok() }).and_then(|v| i64::try_from(&v).ok()).map(|v| v as f64 / 1e7).unwrap_or(0.0)
}
fn len() -> f64 {
    a().mp.as_ref().and_then(|m| unsafe { m.GetDuration(&POS100NS).ok() }).and_then(|v| u64::try_from(&v).ok()).map(|v| v as f64 / 1e7).unwrap_or(0.0)
}
fn seek(s: f64) {
    let Some(m) = a().mp.clone() else { return };
    let l = len();
    let s = comum::media_seek_position(s, l);
    let v = PROPVARIANT::from((s * 1e7) as i64);
    unsafe {
        let _ = m.SetPosition(&POS100NS, &v);
    }
    a().ended = false;
}
fn playing() -> bool {
    a().mp.as_ref().and_then(|m| unsafe { m.GetState().ok() }).map(|s| s == MFP_MEDIAPLAYER_STATE_PLAYING).unwrap_or(false)
}
fn toggle() {
    let Some(m) = a().mp.clone() else { return };
    unsafe {
        if playing() {
            let _ = m.Pause();
        } else {
            if a().ended {
                seek(0.0);
            }
            let _ = m.Play();
        }
    }
}
fn hms(s: f64) -> String {
    let t = s.max(0.0) as i64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}
fn set_vol(v: f32) {
    a().volume = v.clamp(0.0, 1.0);
    if let Some(m) = &a().mp {
        unsafe {
            let _ = m.SetVolume(a().volume);
        }
    }
}

/// desenha num DIB e manda para a janela em camadas
unsafe fn layered(janela: HWND, x: i32, y: i32, w_: i32, h: i32, s: f32, desenho: impl FnOnce(&ID2D1RenderTarget, &ID2D1SolidColorBrush, f32, f32)) {
    let screen = GetDC(None);
    let mem = CreateCompatibleDC(screen);
    let mut bi = BITMAPINFO::default();
    bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
    let mut bits = std::ptr::null_mut();
    let Ok(bmp) = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        return;
    };
    let old = SelectObject(mem, bmp);
    let props = D2D1_RENDER_TARGET_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0 * s,
        dpiY: 96.0 * s,
        ..Default::default()
    };
    if let Ok(rt2) = d2d().CreateDCRenderTarget(&props) {
        let rb = RECT { left: 0, top: 0, right: w_, bottom: h };
        if rt2.BindDC(mem, &rb).is_ok() {
            rt2.BeginDraw();
            rt2.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
            if let Ok(b) = rt2.CreateSolidColorBrush(&col(0.12, 0.12, 0.13, 0.78), None) {
                desenho(&rt2.cast().unwrap(), &b, w_ as f32 / s, h as f32 / s);
            }
            let _ = rt2.EndDraw(None, None);
        }
    }
    let dst = POINT { x, y };
    let src = POINT { x: 0, y: 0 };
    let sz = SIZE { cx: w_, cy: h };
    let alfa = if janela == a().bar { (barra_presenca() * 255.0).round().clamp(0.0, 255.0) as u8 } else { 255 };
    let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: alfa, AlphaFormat: 1 };
    let _ = UpdateLayeredWindow(janela, screen, Some(&dst), Some(&sz), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
    SelectObject(mem, old);
    let _ = DeleteObject(bmp);
    let _ = DeleteDC(mem);
    ReleaseDC(None, screen);
}

fn paint_bar() {
    if a().bar.0.is_null() {
        return;
    }
    unsafe {
        let s = GetDpiForWindow(wnd()) as f32 / 96.0;
        let mut cr = RECT::default();
        let _ = GetClientRect(wnd(), &mut cr);
        let mut org = POINT::default();
        let _ = ClientToScreen(wnd(), &mut org);
        let gg = comum::tema::vidro();
        let w_ = ((if gg { barravideo::LARGURA } else { BAR_W }).min(cr.right as f32 / s - 40.0) * s).round() as i32;
        let h = ((if gg { barravideo::ALTURA } else { BAR_H }) * s).round() as i32;
        if w_ < 200 {
            let _ = ShowWindow(a().bar, SW_HIDE);
            return;
        }
        let x = org.x + (cr.right - w_) / 2;
        // "Animações líquidas": a barra sobe 14 pt e aparece na mola de presença do popup do rust-glass
        let y = org.y + cr.bottom - h - ((if gg { 20.0 } else { 24.0 }) * s).round() as i32 + ((1.0 - barra_presenca()) * 14.0 * s).round() as i32;
        let (vol, play, p, l) = (a().volume, playing(), pos(), len());
        let (video, full) = (a().video, a().full);
        let mut hits = Vec::new();
        layered(a().bar, x, y, w_, h, s, |rt2, b, ww, hh| {
            if gg {
                barravideo::fundo_borrado(rt2, video, RECT { left: x, top: y, right: x + w_, bottom: y + h }, s, rf(0.0, 0.0, ww, hh), 22.0, 18.0);
                hits = barravideo::desenha(rt2, b, ww, hh, vol, play, p, l, tf("timel"), tf("timer"));
                return;
            }
            rt2.FillRoundedRectangle(&rr(rf(0.5, 0.5, ww - 0.5, hh - 0.5), 14.0, 14.0), b);
            b.SetColor(&col(1.0, 1.0, 1.0, 0.14));
            rt2.DrawRoundedRectangle(&rr(rf(0.5, 0.5, ww - 0.5, hh - 0.5), 14.0, 14.0), b, 1.0, None);
            let txt = |t: &str, f: &str, r: RectF, al: f32| {
                b.SetColor(&col(1.0, 1.0, 1.0, al));
                // os ícones da barra (Segoe) viram os SF Symbols do macOS ou o desenho próprio
                if comum::simbolo::texto_icone(&rt2.cast().unwrap(), t, tf(f), r, &b.cast().unwrap()) {
                    return;
                }
                rt2.DrawText(&w(t), tf(f), &r, b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            };
            let (cy, cx) = (24.0, ww / 2.0);
            txt(if vol <= 0.01 { "\u{E74F}" } else { "\u{E767}" }, "icon", rf(10.0, cy - 12.0, 34.0, cy + 12.0), 0.85);
            let vr = rf(38.0, cy - 2.0, 108.0, cy + 2.0);
            b.SetColor(&col(1.0, 1.0, 1.0, 0.25));
            rt2.FillRoundedRectangle(&rr(vr, 2.0, 2.0), b);
            b.SetColor(&col(1.0, 1.0, 1.0, 0.9));
            rt2.FillRoundedRectangle(&rr(rf(vr.left, vr.top, vr.left + (vr.right - vr.left) * vol, vr.bottom), 2.0, 2.0), b);
            hits.push(barravideo::Hit { id: barravideo::VOL, r: rf(vr.left - 4.0, cy - 10.0, vr.right + 4.0, cy + 10.0) });
            let rb = rf(cx - 70.0, cy - 14.0, cx - 38.0, cy + 14.0);
            let rp = rf(cx - 18.0, cy - 16.0, cx + 18.0, cy + 16.0);
            let rff = rf(cx + 38.0, cy - 14.0, cx + 70.0, cy + 14.0);
            let rfull = rf(ww - 40.0, cy - 12.0, ww - 12.0, cy + 12.0);
            txt("\u{ED3C}", "icon", rb, 0.9);
            txt(if play { "\u{E769}" } else { "\u{E768}" }, "iconbig", rp, 1.0);
            txt("\u{ED3D}", "icon", rff, 0.9);
            txt(if full { "\u{E73F}" } else { "\u{E740}" }, "icon", rfull, 0.85);
            for (id, r) in [(barravideo::BACK, rb), (barravideo::PLAY, rp), (barravideo::FWD, rff), (barravideo::FULL, rfull)] {
                hits.push(barravideo::Hit { id, r });
            }
            let by = 56.0;
            txt(&hms(p), "time", rf(10.0, by - 9.0, 60.0, by + 9.0), 0.8);
            txt(&format!("-{}", hms(l - p)), "time", rf(ww - 64.0, by - 9.0, ww - 10.0, by + 9.0), 0.8);
            let bar_r = rf(64.0, by - 2.0, ww - 68.0, by + 2.0);
            b.SetColor(&col(1.0, 1.0, 1.0, 0.25));
            rt2.FillRoundedRectangle(&rr(bar_r, 2.0, 2.0), b);
            let f = if l > 0.0 { (p / l).clamp(0.0, 1.0) as f32 } else { 0.0 };
            b.SetColor(&col(1.0, 1.0, 1.0, 0.9));
            rt2.FillRoundedRectangle(&rr(rf(bar_r.left, bar_r.top, bar_r.left + (bar_r.right - bar_r.left) * f, bar_r.bottom), 2.0, 2.0), b);
            hits.push(barravideo::Hit { id: barravideo::SCRUB, r: rf(bar_r.left, by - 10.0, bar_r.right, by + 10.0) });
        });
        a().hits = hits;
    }
}

fn paint_top() {
    let top = a().top;
    if top.0.is_null() {
        return;
    }
    unsafe {
        let on = unified() && IsWindowVisible(wnd()).as_bool() && !IsIconic(wnd()).as_bool();
        if !on {
            let _ = ShowWindow(top, SW_HIDE);
            return;
        }
        let s = GetDpiForWindow(wnd()) as f32 / 96.0;
        let mut cr = RECT::default();
        let _ = GetClientRect(wnd(), &mut cr);
        let mut org = POINT::default();
        let _ = ClientToScreen(wnd(), &mut org);
        let (w_, h) = (cr.right, (GG_TOP * s).round() as i32);
        if w_ <= 0 {
            return;
        }
        let video = a().video;
        let zoom = IsZoomed(wnd()).as_bool();
        let mut ttl = [0u16; 512];
        GetWindowTextW(wnd(), &mut ttl);
        let mut name = from_w(&ttl);
        if let Some(d) = name.rfind('.') {
            if d > 0 {
                name.truncate(d);
            }
        }
        layered(top, org.x, org.y, w_, h, s, |rt2, b, ww, _| {
            let r = if zoom { 0.0 } else { 16.0 };
            rt2.PushAxisAlignedClip(&rf(0.0, 0.0, ww, GG_TOP), D2D1_ANTIALIAS_MODE_ALIASED);
            barravideo::fundo_borrado(rt2, video, RECT { left: org.x, top: org.y, right: org.x + w_, bottom: org.y + h }, s, rf(0.0, 0.0, ww, GG_TOP + r + 2.0), r, 18.0);
            b.SetColor(&col(0.235, 0.24, 0.25, 0.62));
            rt2.FillRoundedRectangle(&rr(rf(0.0, 0.0, ww, GG_TOP + r + 2.0), r, r), b);
            rt2.PopAxisAlignedClip();
            b.SetColor(&col(0.0, 0.0, 0.0, 0.18));
            rt2.FillRectangle(&rf(0.0, GG_TOP - 0.5, ww, GG_TOP), b);
            let cy = GG_TOP / 2.0;
            // o ícone e o nome começam depois da faixa dos três botões (79 pt) e dos 5 de margem; com
            // semaforos_direita=1 os botões estão à direita e o espaço à esquerda deixa de existir
            let x0 = comum::semaforo::faixa_esq() + 5.0;
            b.SetColor(&col(0.93, 0.93, 0.94, 1.0));
            rt2.FillRoundedRectangle(&rr(rf(x0, cy - 6.5, x0 + 10.0, cy + 6.5), 1.2, 1.2), b);
            b.SetColor(&col(0.6, 0.6, 0.62, 1.0));
            rt2.FillRectangle(&rf(x0 + 6.5, cy - 6.5, x0 + 10.0, cy - 3.0), b);
            b.SetColor(&col(1.0, 1.0, 1.0, 0.92));
            rt2.DrawText(&w(&name), tf("top"), &rf(x0 + 17.5, 0.0, ww - 12.0, GG_TOP), b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        });
        let mut above = GetWindow(wnd(), GW_HWNDPREV).unwrap_or_default();
        if above == top {
            above = GetWindow(above, GW_HWNDPREV).unwrap_or_default();
        }
        let _ = SetWindowPos(top, if above.0.is_null() { HWND_TOP } else { above }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
    }
}

thread_local! {
    /// a presença da barra de controles: mola, relógio, alvo
    static BARRA_MOLA: std::cell::RefCell<(comum::liquido::Spring, comum::liquido::Relogio, f32)> = std::cell::RefCell::new((comum::liquido::Spring::new(1.0), Default::default(), 1.0));
}
const T_BARRA_MOLA: usize = 7;
fn barra_liquida() -> bool {
    comum::liquido::em_tudo() && !comum::liquido::reduzir_movimento()
}
fn barra_presenca() -> f32 {
    if !barra_liquida() {
        return 1.0;
    }
    BARRA_MOLA.with(|m| m.borrow().0.value.clamp(0.0, 1.05))
}
/// um passo da mola (pelo timer): devolve se ainda anda
fn barra_passo() -> bool {
    BARRA_MOLA.with(|m| {
        let mut m = m.borrow_mut();
        let dt = m.1.dt();
        let alvo = m.2;
        let (tr, dp) = if alvo > 0.5 { (0.30, 1.0) } else { (0.24, 1.0) };
        let anda = m.0.step_within(alvo, comum::liquido::tuning(comum::liquido::Tuning::new(tr, dp)), dt, 0.002);
        if !anda {
            m.1.parar();
        }
        anda
    })
}
fn show_bar(on: bool) {
    let b = a().bar;
    if b.0.is_null() {
        return;
    }
    if barra_liquida() {
        let mudou = BARRA_MOLA.with(|m| {
            let mut m = m.borrow_mut();
            let alvo = if on && a().ready { 1.0 } else { 0.0 };
            let mudou = m.2 != alvo;
            if mudou && alvo > 0.5 && !a().bar_shown {
                m.0 = comum::liquido::Spring::new(0.0); // entra de baixo, do zero
            }
            m.2 = alvo;
            mudou
        });
        if mudou {
            unsafe { SetTimer(wnd(), T_BARRA_MOLA, 15, None) };
        }
        if !(on && a().ready) && a().bar_shown {
            return; // some pela mola; o timer esconde a janela no fim
        }
    }
    unsafe {
        if on && a().ready {
            paint_bar();
            if !a().bar_shown {
                let _ = SetWindowPos(b, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                a().bar_shown = true;
            }
        } else if !on && a().bar_shown {
            let _ = ShowWindow(b, SW_HIDE);
            a().bar_shown = false;
        }
    }
}
fn poke() {
    a().last_move = tick();
    show_bar(true);
}
fn scrub_to(x: f32) {
    if let Some(h) = a().hits.iter().find(|h| h.id == barravideo::SCRUB).copied() {
        let f = if comum::tema::vidro() { barravideo::posicao_em(&h.r, x) } else { ((x - h.r.left) / (h.r.right - h.r.left)).clamp(0.0, 1.0) };
        seek(f as f64 * len());
    }
}
fn bar_action(id: i32, x: f32) {
    match id {
        barravideo::VOL => {
            if let Some(h) = a().hits.iter().find(|h| h.id == barravideo::VOL).copied() {
                set_vol(if comum::tema::vidro() { barravideo::volume_em(&h.r, x) } else { (x - h.r.left - 4.0) / (h.r.right - h.r.left - 8.0) });
            }
        }
        barravideo::BACK => seek(pos() - 15.0),
        barravideo::FWD => seek(pos() + 15.0),
        barravideo::PLAY => toggle(),
        barravideo::FULL => post(wnd(), WM_KEYDOWN, 'F' as usize, 1),
        barravideo::SCRUB => {
            a().scrubbing = true;
            unsafe {
                SetCapture(a().bar);
            }
            scrub_to(x);
        }
        _ => {}
    }
    paint_bar();
}
extern "system" fn bar_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s = GetDpiForWindow(h) as f32 / 96.0;
        match m {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                a().last_move = tick();
                if a().scrubbing {
                    scrub_to(get_x_lparam(l) as f32 / s);
                    paint_bar();
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (get_x_lparam(l) as f32 / s, get_y_lparam(l) as f32 / s);
                if let Some(ht) = a().hits.iter().find(|ht| in_rect(&ht.r, x, y)).copied() {
                    bar_action(ht.id, x);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if a().scrubbing {
                    a().scrubbing = false;
                    let _ = ReleaseCapture();
                }
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => LRESULT(0),
            _ => DefWindowProcW(h, m, w_, l),
        }
    }
}

fn fit_window_to_video() {
    let Some(mp) = a().mp.clone() else { return };
    if a().full {
        return;
    }
    unsafe {
        let (mut vs, mut ar) = (SIZE::default(), SIZE::default());
        if mp.GetNativeVideoSize(Some(&mut vs), Some(&mut ar)).is_err() || vs.cx == 0 || vs.cy == 0 {
            return;
        }
        if ar.cx > 0 && ar.cy > 0 {
            vs.cy = ((vs.cx as f64 * ar.cy as f64 / ar.cx as f64).round() as i32).max(1);
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(wnd(), MONITOR_DEFAULTTONEAREST), &mut mi);
        let max_w = (mi.rcWork.right - mi.rcWork.left) as f32 * 0.72;
        let max_h = (mi.rcWork.bottom - mi.rcWork.top) as f32 * 0.78;
        let k = 1.0f32.min(max_w / vs.cx as f32).min(max_h / vs.cy as f32);
        let mut r = RECT { left: 0, top: 0, right: (vs.cx as f32 * k) as i32, bottom: (vs.cy as f32 * k) as i32 };
        if unified() {
            let _ = AdjustWindowRectExForDpi(&mut r, WS_THICKFRAME, false, WINDOW_EX_STYLE(0), GetDpiForWindow(wnd()));
            r.top = 0;
        } else {
            let _ = AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0), GetDpiForWindow(wnd()));
        }
        let (ww, hh) = (r.right - r.left, r.bottom - r.top);
        let _ = SetWindowPos(wnd(), None, mi.rcWork.left + (mi.rcWork.right - mi.rcWork.left - ww) / 2, mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top - hh) / 2, ww, hh, SWP_NOZORDER);
    }
}
fn open(path: &str) {
    unsafe {
        if let Some(m) = a().mp.take() {
            let _ = m.Shutdown();
        }
        a().path = path.to_string();
        a().ready = false;
        a().ended = false;
        let nome = wz(path.rsplit(['\\', '/']).next().unwrap_or(path));
        let _ = SetWindowTextW(wnd(), pc(&nome));
        if a().cb.is_none() {
            a().cb = Some(Cb { h: wnd().0 as usize }.into());
        }
        let p = wz(path);
        let mut mp: Option<IMFPMediaPlayer> = None;
        let r = MFPCreateMediaPlayer(pc(&p), true, MFP_CREATION_OPTIONS(0), a().cb.as_ref(), a().video, Some(&mut mp));
        let Some(mp) = mp.filter(|_| r.is_ok()) else {
            message_box(&tr("Não foi possível abrir este vídeo."), "QuickTime Player", MB_OK | MB_ICONERROR);
            return;
        };
        let _ = mp.SetVolume(a().volume);
        let _ = mp.SetBorderColor(COLORREF(0));
        a().mp = Some(mp);
        SHAddToRecentDocs(SHARD_PATHW.0 as u32, Some(p.as_ptr() as *const c_void));
    }
}
fn open_dialog() {
    let (f, t) = (tr("Filmes"), tr("Todos"));
    let Some(p) = pick_file(false, &[(&f, "*.mp4;*.mov;*.m4v;*.mkv;*.avi;*.wmv;*.webm;*.mp3;*.m4a;*.wav"), (&t, "*.*")], None, None) else { return };
    if a().path.is_empty() {
        open(&p);
    } else {
        shell_open(&exe_dir().join("WacOSQuickTime.exe").to_string_lossy(), Some(&format!("\"{p}\"")));
    }
}
fn set_full(on: bool) {
    if on == a().full {
        return;
    }
    unsafe {
        let st = GetWindowLongW(wnd(), GWL_STYLE) as u32;
        if on {
            a().place.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            let _ = GetWindowPlacement(wnd(), &mut a().place);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(wnd(), MONITOR_DEFAULTTONEAREST), &mut mi);
            SetWindowLongW(wnd(), GWL_STYLE, (st & !WS_OVERLAPPEDWINDOW.0) as i32);
            let r = mi.rcMonitor;
            let _ = SetWindowPos(wnd(), HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED);
        } else {
            SetWindowLongW(wnd(), GWL_STYLE, (st | WS_OVERLAPPEDWINDOW.0) as i32);
            let _ = SetWindowPlacement(wnd(), &a().place);
            let _ = SetWindowPos(wnd(), None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        }
    }
    a().full = on;
    if comum::tema::vidro() {
        app2d::s().bar = if on { 0.0 } else { GG_TOP };
        paint_top();
    }
    poke();
}

extern "system" fn video_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let mp = a().mp.clone();
                if let (Some(mp), true, false) = (mp, a().ready, a().no_video) {
                    let _ = mp.UpdateVideo();
                } else {
                    FillRect(dc, &ps.rcPaint, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                    if a().no_video {
                        let mut r = RECT::default();
                        let _ = GetClientRect(h, &mut r);
                        SetBkMode(dc, TRANSPARENT);
                        SetTextColor(dc, colorref(200, 200, 200));
                        let mut t = w(&tr("Só o som deste vídeo pode ser tocado: o Windows não tem o codec da imagem (por exemplo HEVC). Instale as Extensões de Vídeo HEVC da Microsoft Store."));
                        DrawTextW(dc, &mut t, &mut r, DT_CENTER | DT_VCENTER | DT_WORDBREAK);
                    }
                }
                let _ = EndPaint(h, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST if unified() => {
                let p = screen_to_client(h, l);
                if (p.y as f32) < GG_TOP * GetDpiForWindow(h) as f32 / 96.0 {
                    LRESULT(HTTRANSPARENT as isize)
                } else {
                    DefWindowProcW(h, m, w_, l)
                }
            }
            WM_MOUSEMOVE => {
                if l.0 != a().last_l {
                    a().last_l = l.0;
                    poke();
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let _ = SetFocus(wnd());
                LRESULT(0)
            }
            WM_LBUTTONDBLCLK => {
                set_full(!a().full);
                LRESULT(0)
            }
            WM_DROPFILES => SendMessageW(wnd(), m, w_, l),
            _ => DefWindowProcW(h, m, w_, l),
        }
    }
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_SIZE => {
                if !a().video.0.is_null() {
                    let _ = SetWindowPos(a().video, None, 0, 0, loword(l.0 as usize) as i32, hiword(l.0 as usize) as i32, SWP_NOZORDER);
                    if let Some(mp) = &a().mp {
                        let _ = mp.UpdateVideo();
                    }
                }
                paint_top();
                if a().bar_shown {
                    paint_bar();
                }
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(h, &mut ps);
                let _ = EndPaint(h, &ps);
            }
            WM_MOVE => {
                paint_top();
                if a().bar_shown {
                    paint_bar();
                }
            }
            WM_SHOWWINDOW => {
                let r = DefWindowProcW(h, m, w_, l);
                post(h, WM_APP + 9, 0, 0);
                return r;
            }
            x if x == WM_APP + 9 => paint_top(),
            WM_ERASEBKGND => {
                let mut r = RECT::default();
                let _ = GetClientRect(h, &mut r);
                FillRect(HDC(w_.0 as *mut c_void), &r, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                return LRESULT(1);
            }
            WM_SETTEXT => {
                let r = DefWindowProcW(h, m, w_, l);
                paint_top();
                return r;
            }
            WM_MFEVENT => {
                if w_.0 == 1 {
                    if l.0 != 0 {
                        message_box(&tr("Não foi possível abrir este vídeo."), "QuickTime Player", MB_OK | MB_ICONERROR);
                        return LRESULT(0);
                    }
                    a().ready = true;
                    let (mut vs, mut ar) = (SIZE::default(), SIZE::default());
                    a().no_video = a().mp.as_ref().map(|mp| mp.GetNativeVideoSize(Some(&mut vs), Some(&mut ar)).is_err() || vs.cx == 0).unwrap_or(true);
                    fit_window_to_video();
                    if let Some(mp) = &a().mp {
                        let _ = mp.Play();
                    }
                    poke();
                    let _ = InvalidateRect(a().video, None, TRUE);
                } else if w_.0 == 2 {
                    a().ended = true;
                    show_bar(true);
                }
            }
            WM_TIMER if w_.0 == T_BARRA_MOLA => {
                let anda = barra_passo();
                if a().bar_shown {
                    paint_bar();
                }
                if !anda {
                    let _ = KillTimer(h, T_BARRA_MOLA);
                    if BARRA_MOLA.with(|m| m.borrow().2) < 0.5 && a().bar_shown {
                        let _ = ShowWindow(a().bar, SW_HIDE);
                        a().bar_shown = false;
                    }
                }
            }
            WM_TIMER => {
                if !a().top.0.is_null() && (IsWindowVisible(a().top).as_bool() || unified()) {
                    paint_top();
                }
                if a().bar_shown {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let mut br_ = RECT::default();
                    let _ = GetWindowRect(a().bar, &mut br_);
                    let over = PtInRect(&br_, p).as_bool();
                    if playing() && !over && !a().scrubbing && tick().wrapping_sub(a().last_move) > 2500 {
                        show_bar(false);
                    } else {
                        paint_bar();
                    }
                }
                if a().full && !a().bar_shown && tick().wrapping_sub(a().last_move) > 2500 && tick().wrapping_sub(a().cursor_t) > 1000 {
                    a().cursor_t = tick();
                    SetCursor(None);
                }
            }
            WM_ACTIVATE => {
                if loword(w_.0) == WA_INACTIVE {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let mut br_ = RECT::default();
                    if !a().bar.0.is_null() {
                        let _ = GetWindowRect(a().bar, &mut br_);
                    }
                    if !PtInRect(&br_, p).as_bool() {
                        show_bar(false);
                    }
                } else {
                    poke();
                }
            }
            WM_KEYDOWN => {
                let ctrl = key_down(VK_CONTROL.0);
                let k = w_.0 as u16;
                if k == VK_SPACE.0 || k == 'K' as u16 {
                    toggle();
                } else if k == VK_LEFT.0 {
                    seek(pos() - 5.0);
                } else if k == VK_RIGHT.0 {
                    seek(pos() + 5.0);
                } else if k == 'J' as u16 {
                    seek(pos() - 10.0);
                } else if k == 'L' as u16 {
                    seek(pos() + 10.0);
                } else if k == VK_UP.0 {
                    set_vol(a().volume + 0.1);
                } else if k == VK_DOWN.0 {
                    set_vol(a().volume - 0.1);
                } else if (ctrl && k == 'F' as u16) || (k == 'F' as u16 && l.0 == 1) {
                    set_full(!a().full);
                } else if k == VK_ESCAPE.0 && a().full {
                    set_full(false);
                } else if ctrl && k == 'O' as u16 {
                    open_dialog();
                } else if ctrl && k == 'W' as u16 {
                    let _ = DestroyWindow(h);
                } else if k == VK_HOME.0 {
                    seek(0.0);
                }
                poke();
            }
            WM_DROPFILES => {
                let hd = HDROP(w_.0 as *mut c_void);
                let mut p = [0u16; 1040];
                if DragQueryFileW(hd, 0, Some(&mut p)) > 0 {
                    open(&from_w(&p));
                }
                DragFinish(hd);
            }
            WM_DESTROY => {
                if (a().volume - a().volume_ini).abs() > 0.004 {
                    set_app_setting("quicktime_volume", &format!("{:.2}", a().volume));
                }
                if let Some(mp) = a().mp.take() {
                    let _ = mp.Shutdown();
                }
                for j in [a().bar, a().top] {
                    if !j.0.is_null() {
                        let _ = DestroyWindow(j);
                    }
                }
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}

/// --foto-barra: a barra de controles do macOS 27 num bitmap (sem janela), sobre um fundo escuro
fn foto_barra(caminho: &str) -> Result<()> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let s = 2.0;
        let (pw, ph) = ((barravideo::LARGURA + 40.0) * s, (barravideo::ALTURA + 40.0) * s);
        let bmp = wic.CreateBitmap(pw as u32, ph as u32, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0 * s,
            dpiY: 96.0 * s,
            ..Default::default()
        };
        let rt = d2d().CreateWicBitmapRenderTarget(&bmp, &props)?;
        let b = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None)?;
        rt.BeginDraw();
        rt.Clear(Some(&rgb(40, 52, 70, 1.0)));
        rt.SetTransform(&mat::trans(20.0, 20.0));
        barravideo::desenha(&rt, &b, barravideo::LARGURA, barravideo::ALTURA, 0.7, false, 83.4, 312.0, tf("timel"), tf("timer"));
        rt.EndDraw(None, None)?;
        salvar_png(&bmp, caminho)
    }
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    let mut vol = 1.0f32;
    if let Some(v) = ajustes::ler_padrao().get("quicktime_volume").and_then(|v| v.parse::<f32>().ok()) {
        if (0.0..=1.0).contains(&v) {
            vol = v;
        }
    }
    *A.get() = Some(St { volume: vol, volume_ini: vol, ..Default::default() });
    use DWRITE_TEXT_ALIGNMENT_CENTER as C;
    let ic = icon_family();
    let f = |s: f32, w_: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, fam: Option<&str>| fmt_full(s, w_, al, false, fam);
    let t = &mut a().tf;
    for (k, v) in [
        ("time", f(11.0, DWRITE_FONT_WEIGHT_MEDIUM, C, None)),
        ("icon", f(16.0, DWRITE_FONT_WEIGHT_NORMAL, C, Some(&ic))),
        ("iconbig", f(24.0, DWRITE_FONT_WEIGHT_NORMAL, C, Some(&ic))),
        ("timel", f(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, None)),
        ("timer", f(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING, None)),
        ("top", f(13.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, None)),
    ] {
        t.insert(k, v);
    }
    // --foto também cai aqui: o modo foto comum esperava um vídeo que nunca abre e não saía (a foto é da barra)
    if let Some(p) = arg_valor("--foto-barra").or_else(|| arg_valor("--foto")) {
        let r = foto_barra(&p);
        println!("foto da barra: {p} {r:?}");
        return;
    }
    unsafe {
        let _ = MFStartup(MF_VERSION, 0);
        let hi: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let cur = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        for (cls, pr, fundo) in [
            (w!("QuickTimeJanela"), proc_ as extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT, true),
            (w!("QuickTimeVideo"), video_proc, false),
            (w!("QuickTimeBarra"), bar_proc, false),
        ] {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(std::mem::transmute::<extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT, unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>(pr)),
                hInstance: hi,
                lpszClassName: cls,
                hCursor: cur,
                hbrBackground: if fundo { HBRUSH(GetStockObject(BLACK_BRUSH).0) } else { HBRUSH::default() },
                ..Default::default()
            };
            RegisterClassExW(&wc);
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let _ = GetMonitorInfoW(MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let k = GetDpiForSystem() as f32 / 96.0;
        let (ww, hh) = ((800.0 * k) as i32, (480.0 * k) as i32);
        let mac = barramac::ligar();
        let Ok(h) = CreateWindowExW(WS_EX_ACCEPTFILES, w!("QuickTimeJanela"), w!("QuickTime Player"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, mi.rcWork.left + (mi.rcWork.right - mi.rcWork.left - ww) / 2, mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top - hh) / 2, ww, hh, None, None, hi, None) else {
            std::process::exit(1)
        };
        app2d::s().wnd = h;
        comum::ampliacao::maximizar_animado_na_thread(); // sem a WacOSWindow.dll (o gancho dela já anima)
        let d = BOOL(1);
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &d as *const _ as *const c_void, 4);
        a().video = CreateWindowExW(WS_EX_ACCEPTFILES, w!("QuickTimeVideo"), w!(""), WS_CHILD | WS_VISIBLE, 0, 0, ww, hh, h, None, hi, None).unwrap_or_default();
        a().bar = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("QuickTimeBarra"), w!(""), WS_POPUP, 0, 0, 10, 10, h, None, hi, None).unwrap_or_default();
        if mac && comum::tema::vidro() {
            let p = wz("WacOSBarraUnificada");
            let _ = SetPropW(h, pc(&p), HANDLE(GG_TOP as isize as *mut c_void));
            app2d::s().bar = GG_TOP;
            let _ = SetWindowSubclass(h, Some(app2d::unified_sub), 0x55A1, 0);
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            a().top = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("QuickTimeBarra"), w!(""), WS_POPUP, 0, 0, 10, 10, h, None, hi, None).unwrap_or_default();
        }
        SetTimer(h, 1, if comum::tema::vidro() { 66 } else { 250 }, None);
        let _ = ShowWindow(h, SW_SHOWNORMAL);
        match std::env::args().nth(1).filter(|x| !x.starts_with("--")) {
            Some(p) => open(&p),
            None => open_dialog(),
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = MFShutdown();
    }
}
