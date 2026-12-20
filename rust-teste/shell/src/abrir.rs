//! abrir.cpp: janelas abrindo como no Mac: a janela nova aparece crescendo de ~94% para 100% (~0,18 s; Tahoe: mola de
//! 98,5% em 0,17 s). A WacOSWindow.dll esconde a janela (cloak) e avisa ("ShellJanelaAbrir") com o app já pintado; o
//! Shell anima uma miniatura viva do DWM numa camada logo abaixo do Dock, numa thread no ritmo da tela, e no fim manda a
//! DLL mostrar a janela ("MacJanelaAbriu"); a miniatura sai ~3 quadros depois. Uma segurança tira miniatura presa.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::progresso;
use crate::{anim, apps, dock, liquid, log, shell};

const DUR_SEQUOIA: f64 = 180.0;
const WM_AB_DONE: u32 = WM_APP + 1;
const T_REMOVE: usize = 1;
const T_SAFE: usize = 2;

#[derive(Clone, Copy)]
struct Item {
    h: isize,
    th: isize,
    bar: isize,
    bar_rect: RECT,
    vis: RECT,
    src: RECT,
    t0: f64,
    done: bool,
    remove_at: u32,
    /// "Animações líquidas": a janela cresce do ícone do Dock (ou de 94 % dela) num SpringRect do rust-glass
    /// (popup: centro 0,36 / 0,80, tamanho 0,40 / 0,72) com a presença subindo
    liq: bool,
    surgir: comum::liquido::Surgir,
    origem: RECT,
    ultimo: f64,
}
static ITEMS: Mutex<Vec<Item>> = Mutex::new(Vec::new());
static OV: AtomicIsize = AtomicIsize::new(0);
static ORG: Mutex<(i32, i32)> = Mutex::new((0, 0));
static TAHOE: AtomicBool = AtomicBool::new(false);
static THREAD: AtomicBool = AtomicBool::new(false);

/// ms, vezes a velocidade das animações (Ajustes > Mesa e Dock)
fn dur() -> f64 {
    (if TAHOE.load(Ordering::Relaxed) { 220.0 } else { 200.0 }) * anim::velocidade() as f64
}
fn ov() -> HWND {
    HWND(OV.load(Ordering::Relaxed) as *mut _)
}
fn frame(it: &Item, u: f32) {
    let t = u.clamp(0.0, 1.0);
    // curva ease-in-out suave na escala (93% -> 100%) e fade suave de entrada (macOS / Tahoe)
    let sc_e = anim::bezier(t, 0.22, 1.0, 0.36, 1.0);
    let s = if t >= 1.0 { 1.0 } else { 0.93 + 0.07 * sc_e };
    let ft = (t / 0.72).clamp(0.0, 1.0);
    let fade = ft * ft * (3.0 - 2.0 * ft);
    let org = *ORG.lock().unwrap();
    let (w, hh) = ((it.vis.right - it.vis.left) as f32, (it.vis.bottom - it.vis.top) as f32);
    let (cx, cy) = ((it.vis.left + it.vis.right) as f32 / 2.0 - org.0 as f32, (it.vis.top + it.vis.bottom) as f32 / 2.0 - org.1 as f32);
    let r = |v: f32| v.round() as i32;
    let mut p = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
        rcDestination: RECT { left: r(cx - w * s / 2.0), top: r(cy - hh * s / 2.0), right: r(cx + w * s / 2.0), bottom: r(cy + hh * s / 2.0) },
        rcSource: it.src,
        opacity: (255.0 * fade).round() as u8, // fade ease-in-out suave antes de assentar
        fVisible: true.into(),
        ..Default::default()
    };
    unsafe {
        let _ = DwmUpdateThumbnailProperties(it.th, &p);
        if it.bar != 0 {
            // a barra acompanha a mesma escala, em volta do mesmo centro
            let (c0x, c0y) = ((it.vis.left + it.vis.right) as f32 / 2.0, (it.vis.top + it.vis.bottom) as f32 / 2.0);
            let tx = |v: i32, c0: f32, c: f32| (c + (v as f32 - c0) * s).round() as i32;
            let b = it.bar_rect;
            p.rcDestination = RECT {
                left: tx(b.left, c0x, cx + org.0 as f32) - org.0,
                top: tx(b.top, c0y, cy + org.1 as f32) - org.1,
                right: tx(b.right, c0x, cx + org.0 as f32) - org.0,
                bottom: tx(b.bottom, c0y, cy + org.1 as f32) - org.1,
            };
            p.rcSource = RECT { left: 0, top: 0, right: b.right - b.left, bottom: b.bottom - b.top };
            let _ = DwmUpdateThumbnailProperties(it.bar, &p);
        }
    }
}
/// um quadro da janela crescendo na mola; false = chegou
fn frame_liq(it: &mut Item, dt: f32) -> bool {
    let f = |r: RECT| comum::rf(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
    let q = it.surgir.passo(true, f(it.origem), f(it.vis), 0.0, dt);
    let org = *ORG.lock().unwrap();
    let r = |v: f32| v.round() as i32;
    let sh = q.shape;
    let p = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_OPACITY | DWM_TNP_VISIBLE,
        rcDestination: RECT { left: r(sh.left) - org.0, top: r(sh.top) - org.1, right: r(sh.right) - org.0, bottom: r(sh.bottom) - org.1 },
        rcSource: it.src,
        opacity: (255.0 * q.presence).round() as u8,
        fVisible: true.into(),
        ..Default::default()
    };
    unsafe {
        let _ = DwmUpdateThumbnailProperties(it.th, &p);
        if it.bar != 0 {
            // a barra acompanha a mesma forma
            let (sx, sy) = ((sh.right - sh.left) / (it.vis.right - it.vis.left).max(1) as f32, (sh.bottom - sh.top) / (it.vis.bottom - it.vis.top).max(1) as f32);
            let b = it.bar_rect;
            let tx = |v: i32| r(sh.left + (v - it.vis.left) as f32 * sx) - org.0;
            let ty = |v: i32| r(sh.top + (v - it.vis.top) as f32 * sy) - org.1;
            let mut pb = p;
            pb.rcDestination = RECT { left: tx(b.left), top: ty(b.top), right: tx(b.right), bottom: ty(b.bottom) };
            pb.rcSource = RECT { left: 0, top: 0, right: b.right - b.left, bottom: b.bottom - b.top };
            let _ = DwmUpdateThumbnailProperties(it.bar, &pb);
        }
    }
    q.movendo || q.t < 0.99
}
/// um quadro por atualização da tela (DwmFlush), fora da thread principal: liso mesmo com o Shell ocupado
fn worker() {
    loop {
        unsafe {
            let _ = DwmFlush();
        }
        let mut items = ITEMS.lock().unwrap();
        let mut any = false;
        let now = anim::now();
        for it in items.iter_mut().filter(|i| !i.done) {
            any = true;
            if it.liq {
                let dt = (((now - it.ultimo) / 1000.0) as f32).clamp(1.0 / 480.0, 0.1);
                it.ultimo = now;
                if !frame_liq(it, dt) {
                    it.done = true;
                    unsafe {
                        let _ = PostMessageW(ov(), WM_AB_DONE, WPARAM(it.h as usize), LPARAM(0));
                    }
                }
                continue;
            }
            let u = ((now - it.t0) / dur()) as f32;
            frame(it, u);
            if u >= 1.0 {
                it.done = true;
                unsafe {
                    let _ = PostMessageW(ov(), WM_AB_DONE, WPARAM(it.h as usize), LPARAM(0));
                }
            }
        }
        if !any {
            THREAD.store(false, Ordering::Relaxed);
            return;
        }
    }
}
/// "Animações líquidas": a janela `h` fechou no meio da abertura. Tira a miniatura e devolve onde ela estava agora e
/// de onde tinha saído (o ícone do Dock), para o fechar voltar até lá
/// onde a janela `h` está crescendo agora e de onde saiu, sem mexer na miniatura
pub fn agora(h: HWND) -> Option<(RECT, RECT)> {
    let items = ITEMS.lock().unwrap();
    let it = items.iter().find(|it| it.h == h.0 as isize && it.liq && !it.done)?;
    let sh = it.surgir.shape.rect();
    Some((RECT { left: sh.left.round() as i32, top: sh.top.round() as i32, right: sh.right.round() as i32, bottom: sh.bottom.round() as i32 }, it.origem))
}
pub fn interromper(h: HWND) -> Option<(RECT, RECT)> {
    let mut items = ITEMS.lock().unwrap();
    let i = items.iter().position(|it| it.h == h.0 as isize && it.liq && !it.done)?;
    let it = items.remove(i);
    unreg(&it);
    let sh = it.surgir.shape.rect();
    Some((RECT { left: sh.left.round() as i32, top: sh.top.round() as i32, right: sh.right.round() as i32, bottom: sh.bottom.round() as i32 }, it.origem))
}
/// a janela de verdade aparece (a DLL tira o cloak)
fn show(h: HWND) {
    unsafe {
        if IsWindow(h).as_bool() {
            let _ = PostMessageW(h, RegisterWindowMessageW(w!("MacJanelaAbriu")), WPARAM(0), LPARAM(0));
        }
    }
}
fn unreg(it: &Item) {
    unsafe {
        let _ = DwmUnregisterThumbnail(it.th);
        if it.bar != 0 {
            let _ = DwmUnregisterThumbnail(it.bar);
        }
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_AB_DONE => {
            show(HWND(w_.0 as *mut _));
            for it in ITEMS.lock().unwrap().iter_mut().filter(|i| i.h == w_.0 as isize) {
                it.remove_at = GetTickCount().wrapping_add(50); // ~3 quadros: a janela já está na tela
            }
            SetTimer(h, T_REMOVE, 25, None);
            return LRESULT(0);
        }
        WM_TIMER => {
            let mut items = ITEMS.lock().unwrap();
            if w_.0 == T_REMOVE {
                let now = GetTickCount();
                items.retain(|it| {
                    let sai = it.remove_at != 0 && now.wrapping_sub(it.remove_at) as i32 >= 0;
                    if sai {
                        unreg(it);
                    }
                    !sai
                });
                if !items.iter().any(|i| i.remove_at != 0) {
                    let _ = KillTimer(h, T_REMOVE);
                }
            }
            if w_.0 == T_SAFE {
                // miniatura que não terminou (o aviso do fim se perdeu, a janela minimizou/fechou no meio): sai (19/11/2026)
                let now = anim::now();
                items.retain(|it| {
                    let hw = HWND(it.h as *mut _);
                    let gone = !IsWindow(hw).as_bool() || IsIconic(hw).as_bool() || !IsWindowVisible(hw).as_bool();
                    if gone || now - it.t0 > dur() + if it.liq { 1500.0 } else { 700.0 } {
                        log!("abrir: miniatura presa removida ({:.0} ms{})", now - it.t0, if gone { ", janela sumiu" } else { "" });
                        unreg(it);
                        if !gone {
                            show(hw);
                        }
                        return false;
                    }
                    true
                });
                if items.is_empty() {
                    let _ = KillTimer(h, T_SAFE);
                }
            }
            if items.is_empty() {
                let _ = ShowWindow(h, SW_HIDE);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w_, l)
}
fn ready() -> bool {
    if OV.load(Ordering::Relaxed) != 0 {
        return true;
    }
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: shell::inst(), lpszClassName: w!("ShellAbrir"), ..Default::default() });
        let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellAbrir"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, shell::inst(), None).unwrap_or_default();
        if h.0.is_null() {
            return false;
        }
        apps::ours().push(h);
        OV.store(h.0 as isize, Ordering::Relaxed);
    }
    true
}
/// a DLL avisou que a janela `h` (e a barra separada `bar`, se houver) está pronta e escondida
pub fn open(h: HWND, bar: HWND) {
    TAHOE.store(liquid::on(), Ordering::Relaxed);
    if anim::reduce_motion() || shell::setting("animar_janelas", "1") != "1" || progresso::owns(h) {
        show(h); // Reduzir Movimento: a janela aparece na hora
        return;
    }
    unsafe {
        let mut wr = RECT::default();
        if !IsWindow(h).as_bool() || !ready() || GetWindowRect(h, &mut wr).is_err() {
            show(h);
            return;
        }
        let mut vis = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            vis = wr;
        }
        if vis.right - vis.left < 120 || vis.bottom - vis.top < 80 {
            show(h);
            return;
        }
        if ITEMS.lock().unwrap().iter().any(|i| i.h == h.0 as isize) {
            return; // já animando
        }
        // a camada cobre a tela virtual inteira, logo abaixo do Dock (nada passa por cima dele)
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (cw, ch) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        *ORG.lock().unwrap() = (x, y);
        let f = dock::fundo();
        let under = if !f.0.is_null() && IsWindowVisible(f).as_bool() { f } else { HWND_TOPMOST };
        let _ = SetWindowPos(ov(), under, x, y, cw, ch, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let Ok(th) = DwmRegisterThumbnail(ov(), h) else {
            log!("abrir: sem miniatura");
            show(h);
            return;
        };
        let mut it = Item { h: h.0 as isize, th: th as isize, bar: 0, bar_rect: RECT::default(), vis, src: RECT { left: vis.left - wr.left, top: vis.top - wr.top, right: vis.right - wr.left, bottom: vis.bottom - wr.top }, t0: anim::now(), done: false, remove_at: 0, liq: false, surgir: Default::default(), origem: RECT::default(), ultimo: anim::now() };
        if comum::liquido::em_tudo() {
            // de onde a janela sai: o ícone do app no Dock; sem ele, 94 % dela mesma
            let ic = dock::app_icon_target(h);
            it.origem = if ic.right > ic.left && ic.bottom > ic.top {
                ic
            } else {
                let (dw, dh) = (((vis.right - vis.left) as f32 * 0.03) as i32, ((vis.bottom - vis.top) as f32 * 0.03) as i32);
                RECT { left: vis.left + dw, top: vis.top + dh, right: vis.right - dw, bottom: vis.bottom - dh }
            };
            it.liq = true;
        }
        if !bar.0.is_null() && IsWindow(bar).as_bool() && GetWindowRect(bar, &mut it.bar_rect).is_ok() {
            it.bar = DwmRegisterThumbnail(ov(), bar).map(|b| b as isize).unwrap_or(0);
        }
        if it.liq {
            frame_liq(&mut it, 0.0);
        } else {
            frame(&it, 0.0);
        }
        log!("abrir: {}x{}", vis.right - vis.left, vis.bottom - vis.top);
        ITEMS.lock().unwrap().push(it);
        if !THREAD.swap(true, Ordering::Relaxed) {
            std::thread::spawn(worker);
        }
        SetTimer(ov(), T_SAFE, 300, None);
    }
}
