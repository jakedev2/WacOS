//! revelar.cpp: "Clique no papel de parede para mostrar a mesa" (macOS Sonoma/Sequoia): um clique num lugar vazio da mesa
//! empurra as janelas para as bordas, deixando uma faixa de cada uma. Com Win+D, abrir outro app mantém as janelas
//! na borda. Animado por miniaturas do DWM numa camada por cima (mola suave do Mac); as janelas de verdade pulam para o lugar
//! final escondidas atrás dela. O gancho do mouse só anota o ponto (uma thread dela pergunta o que está embaixo).
//! Com revelar_motor=composicao (padrão), a camada é do compositor do Windows (DirectComposition): a mesa e as janelas
//! viram fotos (fotojanela.rs, pela GPU) e o deslize com a mola o DWM faz sozinho; senão (ou se alguma foto falhar),
//! miniaturas movidas quadro a quadro.
#![allow(dead_code)]

use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::DirectComposition::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::GetCurrentThreadId;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::missioncontrol;
use crate::{anim, apps, dock, ilha, log, menubar, mesa, notificacoes, shell, spotlight, ui};

const WM_RV_CLICK: u32 = WM_APP + 80;
const WM_RV_FRAME: u32 = WM_APP + 81;
const WM_RV_DOWN: u32 = WM_APP + 82;
const WM_RV_UP: u32 = WM_APP + 83;
const PEEK: i32 = 40; // px de cada janela que ficam à mostra na borda
const RESPONSE: f32 = 0.42;
const DAMPING: f32 = 0.95;
/// "Animações líquidas": as janelas saem e voltam na mola do rust-glass (SMOOTH, 0,86: passa um pouco e assenta)
fn amortecimento() -> f32 {
    if comum::liquido::em_tudo() {
        comum::liquido::Tuning::SMOOTH.damping
    } else {
        DAMPING
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Idle,
    Out,
    Back,
    SettleOut,
    SettleBack,
}
#[derive(Clone, Copy, Default)]
struct Moved {
    h: isize,
    from: RECT,
    to: RECT,
    failed: bool,
    at_edge: bool,
    /// parte visível da janela (sem a borda invisível)
    src: RECT,
}
struct S {
    wnd: HWND,
    ov: HWND,
    revealed: bool,
    via_atalho: bool,
    anim_at: u32,
    moved: Vec<Moved>,
    uia: Option<IUIAutomation>,
    phase: Phase,
    t0: f64,
    dur: f32,
    ov_rect: RECT,
    desk_thumbs: Vec<isize>,
    win_thumbs: Vec<isize>,
    from_k: f32,
    /// "Animações líquidas": a velocidade com que a volta começou (a ida interrompida passa a velocidade adiante)
    vel0: f32,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { wnd: HWND::default(), ov: HWND::default(), revealed: false, via_atalho: false, anim_at: 0, moved: Vec::new(), uia: None, phase: Phase::Idle, t0: 0.0, dur: 0.45, ov_rect: RECT::default(), desk_thumbs: Vec::new(), win_thumbs: Vec::new(), from_k: 0.0, vel0: 0.0 })
}
static HOOK: AtomicIsize = AtomicIsize::new(0);
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
static WORKER: AtomicU32 = AtomicU32::new(0);
static WND: AtomicIsize = AtomicIsize::new(0);

fn is_desktop_window(h: HWND) -> bool {
    mesa::is_desk_class(&shell::class_name(unsafe { GetAncestor(h, GA_ROOT) }))
}
/// o gancho só anota o ponto e passa adiante (WindowFromPoint aqui travava o mouse do PC com o app ocupado, 20/11/2026)
unsafe extern "system" fn mouse_hook(code: i32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if w_.0 == WM_LBUTTONDOWN as usize || w_.0 == WM_RBUTTONDOWN as usize || w_.0 == WM_MBUTTONDOWN as usize {
        crate::substituir::clique();
    }
    let wk = WORKER.load(Ordering::Relaxed);
    if code == HC_ACTION as i32 && wk != 0 && (w_.0 == WM_LBUTTONDOWN as usize || w_.0 == WM_LBUTTONUP as usize) {
        let m = &*(l.0 as *const MSLLHOOKSTRUCT);
        let lp = ((m.pt.y as u16 as u32) << 16 | m.pt.x as u16 as u32) as isize;
        let _ = PostThreadMessageW(wk, if w_.0 == WM_LBUTTONDOWN as usize { WM_RV_DOWN } else { WM_RV_UP }, WPARAM((m.flags & LLMHF_INJECTED != 0) as usize), LPARAM(lp));
    }
    CallNextHookEx(HHOOK(HOOK.load(Ordering::Relaxed) as *mut _), code, w_, l)
}
fn worker() {
    unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // cria a fila antes de o gancho postar
        let (mut down, mut down_on_desk) = (POINT::default(), false);
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let pt = POINT { x: get_x_lparam(msg.lParam), y: get_y_lparam(msg.lParam) };
            if msg.message == WM_RV_DOWN || msg.message == WM_RV_UP {
                ilha::botao_mouse(msg.message == WM_RV_DOWN, pt);
            }
            if msg.message == WM_RV_DOWN {
                if notificacoes::is_open() {
                    // diagnóstico: onde o clique cai com a Central aberta
                    log!("clique com a Central aberta: {},{} sobre {}{}", pt.x, pt.y, shell::class_name(GetAncestor(WindowFromPoint(pt), GA_ROOT)), if msg.wParam.0 != 0 { " (simulado)" } else { "" });
                }
                down = pt;
                down_on_desk = is_desktop_window(WindowFromPoint(pt));
                if down_on_desk && spotlight::is_open() {
                    spotlight::clicked_desktop();
                }
            } else if msg.message == WM_RV_UP && down_on_desk {
                down_on_desk = false;
                if (pt.x - down.x).abs() <= 4 && (pt.y - down.y).abs() <= 4 {
                    // clique, não arrasto de seleção
                    let _ = PostMessageW(HWND(WND.load(Ordering::Relaxed) as *mut _), WM_RV_CLICK, WPARAM(0), msg.lParam);
                }
            }
        }
    }
}
/// vazio = não há ícone da área de trabalho embaixo do clique
fn empty_spot(pt: POINT) -> bool {
    unsafe {
        if shell::class_name(GetAncestor(WindowFromPoint(pt), GA_ROOT)) == "SequoiaMesa" {
            return !mesa::icon_at(pt); // a nossa mesa não tem itens de UI Automation
        }
        let Some(uia) = s().uia.clone() else { return true };
        let Ok(e) = uia.ElementFromPoint(pt) else { return true };
        let tw = uia.ControlViewWalker().ok();
        let mut cur = Some(e);
        for _ in 0..3 {
            let Some(c) = cur.take() else { break };
            let t = c.CurrentControlType().unwrap_or_default();
            if t == UIA_ListItemControlTypeId {
                return false;
            }
            if t == UIA_ListControlTypeId || t == UIA_PaneControlTypeId {
                break;
            }
            cur = tw.as_ref().and_then(|w| w.GetParentElement(&c).ok());
        }
        true
    }
}
fn wanted(h: HWND, vdm: Option<&IVirtualDesktopManager>) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || apps::is_shell_window(h) {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0) || ex & WS_EX_TOPMOST.0 != 0 {
            return false;
        }
        if !GetWindow(h, GW_OWNER).unwrap_or_default().0.is_null() && ex & WS_EX_APPWINDOW.0 == 0 {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 || GetWindowTextLengthW(h) == 0 || is_desktop_window(h) {
            return false;
        }
        let c = shell::class_name(h);
        if c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd" {
            return false;
        }
        if let Some(v) = vdm {
            if let Ok(on) = v.IsWindowOnCurrentVirtualDesktop(h) {
                if !on.as_bool() {
                    return false;
                }
            }
        }
        true
    }
}
fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}
/// posição da janela (tela) para o avanço k (0 lugar, 1 borda)
fn at(m: &Moved, k: f32) -> RECT {
    let dx = lerp(0.0, (m.to.left - m.from.left) as f32, k).round() as i32;
    RECT { left: m.from.left + dx, top: m.from.top, right: m.from.right + dx, bottom: m.from.bottom }
}
fn clear_thumbs() {
    let st = s();
    unsafe {
        for t in st.desk_thumbs.drain(..).chain(st.win_thumbs.drain(..)).filter(|t| *t != 0) {
            let _ = DwmUnregisterThumbnail(t);
        }
    }
}
fn place_thumbs(k: f32) {
    if *COMP_ON.get() {
        return; // o compositor move as fotos
    }
    let st = s();
    let o = st.ov_rect;
    for (i, m) in st.moved.iter().enumerate() {
        let Some(&th) = st.win_thumbs.get(i) else { continue };
        if th == 0 {
            continue;
        }
        // só a parte visível: a borda invisível aparecia como uma linha clara acompanhando a janela
        let r = at(m, k);
        let p = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_RECTSOURCE | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcSource: m.src,
            rcDestination: RECT { left: r.left + m.src.left - o.left, top: r.top + m.src.top - o.top, right: r.left + m.src.right - o.left, bottom: r.top + m.src.bottom - o.top },
            fVisible: true.into(),
            opacity: 255,
            fSourceClientAreaOnly: false.into(),
        };
        unsafe {
            let _ = DwmUpdateThumbnailProperties(th, &p);
        }
    }
}
/// mostra a camada com a mesa e as janelas na posição k
// ---- compositor: fotos da mesa (paradas) e das janelas (deslizam)
struct Cp {
    ct: IDCompositionTarget,
    root: IDCompositionVisual,
    desk: Vec<IDCompositionVisual>,
    /// alinhado com `moved`
    win: Vec<Option<IDCompositionVisual>>,
}
static CP: Global<Option<Cp>> = Global::new(None);
/// a camada mostrada agora é a do compositor
static COMP_ON: Global<bool> = Global::new(false);
fn free_photos() {
    if let Some(cp) = CP.get().as_mut() {
        cp.desk.clear();
        cp.win.clear();
        unsafe {
            let _ = cp.root.RemoveAllVisuals();
            if let Some(c) = ui::comp() {
                let _ = c.Commit();
            }
        }
    }
}
fn comp_init() -> bool {
    if CP.get().is_some() {
        return true;
    }
    let Some(cd) = ui::comp() else { return false };
    let r = unsafe {
        (|| -> Result<Cp> {
            let ct = cd.CreateTargetForHwnd(s().ov, true)?;
            let root = cd.CreateVisual()?;
            root.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            ct.SetRoot(&root)?;
            Ok(Cp { ct, root, desk: Vec::new(), win: Vec::new() })
        })()
    };
    match r {
        Ok(c) => {
            *CP.get() = Some(c);
            true
        }
        Err(_) => {
            log!("revelar: sem compositor");
            false
        }
    }
}
fn photo_x(m: &Moved, k: f32) -> f32 {
    lerp(m.from.left as f32, m.to.left as f32, k) + m.src.left as f32 - s().ov_rect.left as f32
}
/// fotos da mesa (de baixo para cima) e das janelas (de baixo para cima), as janelas na posição k
fn comp_show(desk: &[HWND], k: f32) -> bool {
    free_photos();
    let (Some(cd), Some(cp)) = (ui::comp(), CP.get().as_mut()) else { return false };
    let st = s();
    let o = st.ov_rect;
    let mut hs: Vec<HWND> = Vec::new();
    let mut srcs: Vec<RECT> = Vec::new();
    for &h in desk {
        let mut wr = RECT::default();
        unsafe {
            let _ = GetWindowRect(h, &mut wr);
        }
        hs.push(h);
        srcs.push(RECT { left: 0, top: 0, right: wr.right - wr.left, bottom: wr.bottom - wr.top });
    }
    for m in &st.moved {
        hs.push(HWND(m.h as *mut _));
        srcs.push(m.src);
    }
    let t0 = anim::now();
    let got = crate::fotojanela::windows(&hs, &srcs, 150);
    if got.iter().any(|g| g.surf.is_none()) {
        log!("revelar: sem foto de uma janela; quadro a quadro");
        return false;
    }
    unsafe {
        let mut prev: Option<IDCompositionVisual> = None; // cada uma acima da anterior
        let mut add = |surf: &IDCompositionSurface, x: f32, y: f32| -> Option<IDCompositionVisual> {
            let v = cd.CreateVisual().ok()?;
            let _ = v.SetContent(surf);
            let _ = v.SetOffsetX2(x);
            let _ = v.SetOffsetY2(y);
            let _ = cp.root.AddVisual(&v, true, prev.as_ref());
            prev = Some(v.clone());
            Some(v)
        };
        for (i, &h) in desk.iter().enumerate() {
            let mut wr = RECT::default();
            let _ = GetWindowRect(h, &mut wr);
            if let Some(v) = add(got[i].surf.as_ref().unwrap(), (wr.left - o.left) as f32, (wr.top - o.top) as f32) {
                cp.desk.push(v);
            }
        }
        cp.win = vec![None; st.moved.len()];
        for i in (0..st.moved.len()).rev() {
            // moved está de cima para baixo
            let m = &st.moved[i];
            cp.win[i] = add(got[desk.len() + i].surf.as_ref().unwrap(), photo_x(m, k), (m.from.top + m.src.top - o.top) as f32);
        }
        let _ = cd.Commit();
    }
    log!("revelar: {} fotos em {:.1} ms", hs.len(), anim::now() - t0);
    true
}
/// as janelas deslizam de k0 a k1 pela mola, feito pelo compositor
fn comp_slide(k0: f32, k1: f32) {
    let Some(cp) = CP.get().as_ref() else { return };
    let st = s();
    const K: usize = 24;
    for (i, m) in st.moved.iter().enumerate() {
        let Some(Some(v)) = cp.win.get(i) else { continue };
        let x: Vec<f32> = (0..K)
            .map(|k| {
                if liq() {
                    return photo_x(m, if k == K - 1 { k1 } else { k_mola(st.dur * k as f32 / (K - 1) as f32).0 });
                }
                let sp = if k == K - 1 { 1.0 } else { anim::spring(st.dur * k as f32 / (K - 1) as f32, RESPONSE, amortecimento()).min(1.0) };
                photo_x(m, lerp(k0, k1, sp))
            })
            .collect();
        if let Some(a) = ui::comp_curve(&x, st.dur) {
            unsafe {
                let _ = v.SetOffsetX(&a);
            }
        }
    }
    if let Some(c) = ui::comp() {
        unsafe {
            let _ = c.Commit();
        }
    }
}
fn eh_widget(c: &str) -> bool {
    c == "ShellWidget" || c == "ShellWidgetFundo"
}
fn camada_da_mesa(c: &str, vivo: bool) -> bool {
    eh_widget(c) || (mesa::is_desk_class(c) && (!vivo || c == "SequoiaMesa" || crate::papel_din::e_classe(c)))
}
#[cfg(test)]
#[test]
fn camada_da_mesa_inclui_widgets_e_respeita_papel_vivo() {
    assert!(camada_da_mesa("ShellWidget", false));
    assert!(camada_da_mesa("ShellWidgetFundo", false));
    assert!(camada_da_mesa("ShellWidget", true));
    assert!(camada_da_mesa("ShellWidgetFundo", true));
    assert!(camada_da_mesa("SequoiaMesa", false));
    assert!(camada_da_mesa("SequoiaMesa", true));
    assert!(camada_da_mesa("Progman", false));
    assert!(!camada_da_mesa("Progman", true));
    assert!(!camada_da_mesa("Notepad", false));
}
fn show_overlay(k: f32) {
    let alheias = shell::alheias_no_topo(); // as "sempre por cima" de outros apps voltam por cima depois (issue #33)
    clear_thumbs();
    free_photos();
    let st = s();
    let o = st.ov_rect;
    unsafe {
        let _ = SetWindowPos(st.ov, HWND_TOPMOST, o.left, o.top, o.right - o.left, o.bottom - o.top, SWP_NOACTIVATE);
        // papel de parede dinâmico na tela (papel_din.rs): a mesa entra na camada pela miniatura do DWM, que continua
        // tocando, e só ele e a mesa transparente por cima. A foto parava o vídeo durante o deslize (engasgava e pulava
        // ao sumir) e saía sem o vídeo (a janela dele é uma swap chain), deixando à mostra o papel de parede antigo do
        // Explorador (Progman/WorkerW) que fica embaixo: o Win+D e o clique na mesa piscavam a imagem antiga
        let vivo = crate::papel_din::mostrando();
        // a mesa: as janelas da área de trabalho e os widgets, de baixo para cima
        let mut desk = Vec::new();
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            let c = shell::class_name(h);
            if camada_da_mesa(&c, vivo) && IsWindowVisible(h).as_bool() {
                desk.push(h);
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
        desk.reverse();
        *COMP_ON.get() = !vivo && shell::setting("revelar_motor", "composicao") == "composicao" && comp_init() && comp_show(&desk, k);
        if *COMP_ON.get() {
            let _ = ShowWindow(st.ov, SW_SHOWNOACTIVATE);
            dock::raise();
            let mb = menubar::hwnd();
            if !mb.0.is_null() {
                let _ = SetWindowPos(mb, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            ilha::raise();
            let _ = DwmFlush();
            shell::devolve_alheias(&alheias);
            return;
        }
        for d in desk {
            let Ok(th) = DwmRegisterThumbnail(st.ov, d) else { continue };
            let mut wr = RECT::default();
            let _ = GetWindowRect(d, &mut wr);
            let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY, rcDestination: RECT { left: wr.left - o.left, top: wr.top - o.top, right: wr.right - o.left, bottom: wr.bottom - o.top }, fVisible: true.into(), opacity: 255, ..Default::default() };
            let _ = DwmUpdateThumbnailProperties(th, &p);
            st.desk_thumbs.push(th as isize);
        }
        // as janelas, de baixo para cima (moved está de cima para baixo)
        st.win_thumbs = vec![0; st.moved.len()];
        for i in (0..st.moved.len()).rev() {
            if let Ok(th) = DwmRegisterThumbnail(st.ov, HWND(st.moved[i].h as *mut _)) {
                st.win_thumbs[i] = th as isize;
            }
        }
        place_thumbs(k);
        let _ = ShowWindow(st.ov, SW_SHOWNOACTIVATE);
        dock::raise(); // o Dock e a barra de menus continuam por cima, como no Mac
        let mb = menubar::hwnd();
        if !mb.0.is_null() {
            let _ = SetWindowPos(mb, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        ilha::raise();
        let _ = DwmFlush(); // a camada aparece antes das janelas de verdade se mexerem
    }
    shell::devolve_alheias(&alheias);
}
fn hide_overlay() {
    unsafe {
        let _ = ShowWindow(s().ov, SW_HIDE);
    }
    clear_thumbs();
    free_photos();
}
/// as janelas de verdade: uma por vez e sem esperar (uma travada não segura as outras)
fn move_real(k: f32) {
    for m in s().moved.iter_mut() {
        let h = HWND(m.h as *mut _);
        unsafe {
            if !IsWindow(h).as_bool() {
                continue;
            }
            let r = at(m, k);
            if IsIconic(h).as_bool() {
                // minimizada com as janelas na borda: muda o lugar de restaurar, a partir da borda
                let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                if m.at_edge && k < 0.5 && GetWindowPlacement(h, &mut wp).is_ok() {
                    m.at_edge = false;
                    let dx = r.left - m.to.left;
                    wp.rcNormalPosition.left += dx;
                    wp.rcNormalPosition.right += dx;
                    wp.flags = WINDOWPLACEMENT_FLAGS(0);
                    wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
                    let _ = SetWindowPlacement(h, &wp);
                }
                continue;
            }
            let ok = SetWindowPos(h, None, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS).is_ok();
            if ok {
                m.at_edge = k > 0.5;
            } else if !m.failed {
                m.failed = true;
                log!("revelar: o Windows não deixou mover \"{}\"", shell::window_text(h));
            }
        }
    }
}
/// "Animações líquidas": onde as janelas estão `t` s depois do começo, numa mola do rust-glass que parte de from_k com
/// a velocidade vel0 (e a velocidade agora)
fn k_mola(t: f32) -> (f32, f32) {
    let st = s();
    let alvo = if matches!(st.phase, Phase::Out) { 1.0 } else { 0.0 };
    let mut m = comum::liquido::Spring::new(st.from_k);
    m.velocity = st.vel0;
    m.step_within(alvo, comum::liquido::Tuning::new(RESPONSE, comum::liquido::Tuning::SMOOTH.damping), t.max(0.0), 0.0005);
    (m.value, m.velocity)
}
fn liq() -> bool {
    comum::liquido::em_tudo() && !anim::reduce_motion()
}
fn progress() -> f32 {
    anim::spring(((anim::now() - s().t0) / 1000.0) as f32, RESPONSE, amortecimento()).min(1.0)
}
fn step() {
    let st = s();
    let t = ((anim::now() - st.t0) / 1000.0) as f32;
    if matches!(st.phase, Phase::Out | Phase::Back) {
        let sp = progress();
        let k = if liq() {
            k_mola(t).0
        } else if st.phase == Phase::Out {
            lerp(st.from_k, 1.0, sp)
        } else {
            lerp(st.from_k, 0.0, sp)
        };
        place_thumbs(k);
        if t >= st.dur {
            if st.phase == Phase::Out {
                move_real(1.0); // atrás da camada: ninguém vê o pulo
            }
            st.phase = if st.phase == Phase::Out { Phase::SettleOut } else { Phase::SettleBack };
            st.t0 = anim::now();
        }
        return;
    }
    if matches!(st.phase, Phase::SettleOut | Phase::SettleBack) && anim::now() - st.t0 > 70.0 {
        // as janelas já redesenharam no lugar novo
        let back = st.phase == Phase::SettleBack;
        hide_overlay();
        st.phase = Phase::Idle;
        ui::frame_clock(st.wnd, WM_RV_FRAME, false);
        if back {
            st.revealed = false;
            mesa::settings_changed();
            if let Some(f) = st.moved.first() {
                let h = HWND(f.h as *mut _);
                if unsafe { IsWindow(h).as_bool() } {
                    shell::traz_pra_frente(h); // a que estava na frente volta a ter o foco
                    unsafe {
                        let _ = SetForegroundWindow(h);
                    }
                }
            }
            st.moved.clear();
        }
    }
}
fn reveal(via_atalho: bool) {
    let st = s();
    unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let mon = MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        st.ov_rect = mi.rcMonitor;
        let mb = menubar::hwnd();
        let dpi = GetDpiForWindow(if mb.0.is_null() { GetDesktopWindow() } else { mb });
        let peek = PEEK * if dpi == 0 { 96 } else { dpi as i32 } / 96;
        let vdm: Option<IVirtualDesktopManager> = if mesa::standalone() { None } else { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok() };
        st.moved.clear();
        let mid = (mi.rcWork.left + mi.rcWork.right) / 2;
        let mut h = GetTopWindow(None).unwrap_or_default();
        while !h.0.is_null() {
            if wanted(h, vdm.as_ref()) && MonitorFromWindow(h, MONITOR_DEFAULTTONULL) == mon {
                let mut m = Moved { h: h.0 as isize, ..Default::default() };
                let _ = GetWindowRect(h, &mut m.from);
                let mut vis = m.from;
                let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32);
                if IsZoomed(h).as_bool() {
                    let v = vis;
                    let _ = IntersectRect(&mut vis, &v, &mi.rcMonitor); // maximizada: só o que está na tela
                }
                m.src = RECT { left: vis.left - m.from.left, top: vis.top - m.from.top, right: vis.right - m.from.left, bottom: vis.bottom - m.from.top };
                let (left, w_, cx) = (vis.left - m.from.left, vis.right - vis.left, (vis.left + vis.right) / 2);
                // para a borda mais perto, deixando uma faixa (as maximizadas também, como no Mac)
                // com outro monitor colado naquele lado, a janela estacionada aparecia inteira nele
                // (issue #630): usa o lado sem vizinho; com vizinho dos dois lados, a borda externa da área
                // de trabalho virtual
                let vizinho = |x: i32| {
                    let p = POINT { x, y: (vis.top + vis.bottom) / 2 };
                    let o = MonitorFromPoint(p, MONITOR_DEFAULTTONULL);
                    !o.is_invalid() && o != mon
                };
                let (viz_e, viz_d) = (vizinho(mi.rcMonitor.left - 2), vizinho(mi.rcMonitor.right + 1));
                let a_esquerda = match (viz_e, viz_d) {
                    (false, true) => true,
                    (true, false) => false,
                    _ => cx < mid,
                };
                let nx = if !(viz_e && viz_d) {
                    if a_esquerda { mi.rcWork.left - w_ + peek } else { mi.rcWork.right - peek }
                } else {
                    let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
                    if a_esquerda { vx - w_ + peek } else { vx + GetSystemMetrics(SM_CXVIRTUALSCREEN) - peek }
                };
                let dx = nx - left - m.from.left;
                m.to = RECT { left: m.from.left + dx, top: m.from.top, right: m.from.right + dx, bottom: m.from.bottom };
                st.moved.push(m);
            }
            h = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
        }
    }
    if st.moved.is_empty() {
        return;
    }
    st.via_atalho = via_atalho;
    st.revealed = true;
    mesa::settings_changed();
    crate::papel_din::mesa_vai_aparecer(); // o papel dinâmico pausado (ou dormindo) volta a tocar já
    st.from_k = 0.0;
    st.vel0 = 0.0;
    show_overlay(0.0);
    st.phase = Phase::Out;
    st.t0 = anim::now();
    if *COMP_ON.get() {
        comp_slide(0.0, 1.0);
    }
    st.anim_at = unsafe { GetTickCount() };
    ui::frame_clock(st.wnd, WM_RV_FRAME, true);
    unsafe { SetTimer(st.wnd, 9, 500, None) }; // trava de segurança
    log!("revelar: {} janelas para as bordas", st.moved.len());
}
fn restore() {
    let st = s();
    if !st.revealed || matches!(st.phase, Phase::Back | Phase::SettleBack) {
        return;
    }
    let mut k = 1.0;
    st.vel0 = 0.0;
    if st.phase == Phase::Out && liq() {
        // ainda saindo: volta de onde está, com a velocidade que tinha (a mola do rust-glass leva adiante)
        let (kk, v) = k_mola(((anim::now() - st.t0) / 1000.0) as f32);
        k = kk;
        st.vel0 = v;
    } else if st.phase == Phase::Out {
        k = lerp(st.from_k, 1.0, progress()); // ainda saindo: volta de onde está
    } else if st.phase == Phase::Idle {
        show_overlay(1.0); // a camada aparece com elas na borda e as de verdade voltam escondidas
    }
    move_real(0.0);
    st.from_k = k;
    st.phase = Phase::Back;
    st.t0 = anim::now();
    if *COMP_ON.get() {
        comp_slide(k, 0.0);
    }
    st.anim_at = unsafe { GetTickCount() };
    ui::frame_clock(st.wnd, WM_RV_FRAME, true);
    unsafe { SetTimer(st.wnd, 9, 500, None) };
}
unsafe extern "system" fn overlay_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_RV_CLICK => {
            let pt = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
            if missioncontrol::is_open() {
                return LRESULT(0);
            }
            // em cima do Dock (o vidro dele): o clique passa pelos vãos entre os ícones (Reddit, 20/11/2026)
            if let Some(mut r) = dock::vidro() {
                let f = dock::fundo();
                let d = GetDpiForWindow(if f.0.is_null() { GetDesktopWindow() } else { f });
                let e = 12 * if d == 0 { 96 } else { d as i32 } / 96;
                r = RECT { left: r.left - e, top: r.top - e, right: r.right + e, bottom: r.bottom + e };
                if PtInRect(&r, pt).as_bool() {
                    return LRESULT(0);
                }
            }
            // "Clicar no papel de parede para mostrar a mesa" vem em "Só no Organizador Visual" (macOS 15/26); ao lado do
            // Dock (a faixa da borda dele) o clique sempre mostra a mesa
            if !st.revealed {
                let modo = shell::setting("clique_mostra_mesa", "palco");
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY), &mut mi);
                let mb = menubar::hwnd();
                let dpi = GetDpiForWindow(if mb.0.is_null() { GetDesktopWindow() } else { mb });
                let faixa = 100 * if dpi == 0 { 96 } else { dpi as i32 } / 96;
                let beside = match dock::posicao() {
                    1 => pt.x < mi.rcMonitor.left + faixa,
                    2 => pt.x >= mi.rcMonitor.right - faixa,
                    _ => pt.y >= mi.rcMonitor.bottom - faixa,
                };
                if modo == "0" || (modo == "palco" && shell::setting("organizador", "0") != "1" && !beside) {
                    return LRESULT(0);
                }
            }
            if !empty_spot(pt) {
                return LRESULT(0); // clicou num ícone: só seleciona, como no Mac
            }
            if st.revealed {
                restore();
            } else {
                reveal(false);
            }
            return LRESULT(0);
        }
        WM_RV_FRAME => {
            ui::frame_ack(h, WM_RV_FRAME);
            step();
            return LRESULT(0);
        }
        WM_TIMER if w_.0 == 9 => {
            // trava de segurança: a camada engole os cliques; se os quadros pararem, termina à força
            if st.phase == Phase::Idle {
                let _ = KillTimer(h, 9);
            } else if GetTickCount().wrapping_sub(st.anim_at) > 2500 {
                log!("revelar: animação parada há 2,5 s: terminando à força");
                if st.phase == Phase::Out {
                    move_real(1.0);
                    st.phase = Phase::SettleOut;
                } else if st.phase == Phase::Back {
                    st.phase = Phase::SettleBack;
                }
                st.t0 = anim::now() - 1000.0;
                step();
                if st.phase != Phase::Idle {
                    hide_overlay();
                    st.phase = Phase::Idle;
                    ui::frame_clock(st.wnd, WM_RV_FRAME, false);
                }
                let _ = KillTimer(h, 9);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w_, l)
}
fn hook_thread() {
    shell::thread_de_gancho();
    unsafe {
        HOOK_THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
        let hi = comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        let hk = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), hi, 0).unwrap_or_default();
        HOOK.store(hk.0 as isize, Ordering::Relaxed);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
        if !hk.is_invalid() {
            let _ = UnhookWindowsHookEx(hk);
        }
        HOOK.store(0, Ordering::Relaxed);
    }
}
pub fn start() {
    let st = s();
    if shell::foto() || !st.wnd.0.is_null() || shell::setting("clique_mostra_mesa", "palco") == "0" {
        return; // já ligado, ou "Nunca": nem o gancho do mouse
    }
    unsafe {
        let hi = shell::inst();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellRevelar"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOOLWINDOW, w!("ShellRevelar"), w!(""), WS_POPUP, 0, 0, 0, 0, HWND_MESSAGE, None, hi, None).unwrap_or_default();
        WND.store(st.wnd.0 as isize, Ordering::Relaxed);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(overlay_proc), hInstance: hi, lpszClassName: w!("ShellRevelarCamada"), ..Default::default() });
        st.ov = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("ShellRevelarCamada"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, hi, None).unwrap_or_default();
        apps::ours().push(st.ov);
        st.dur = anim::spring_duration(RESPONSE, amortecimento()).min(0.6);
        st.uia = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
    }
    std::thread::spawn(|| {
        WORKER.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
        worker();
    });
    std::thread::spawn(hook_thread);
}
/// modo jogo: sem o gancho global do mouse enquanto o jogo roda; volta numa thread nova quando o jogo fecha
pub fn pausar(p: bool) {
    if s().wnd.0.is_null() {
        return; // "clique mostra a mesa" desligado: não há gancho
    }
    if p {
        let t = HOOK_THREAD.swap(0, Ordering::Relaxed);
        if t != 0 {
            unsafe {
                let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    } else if HOOK_THREAD.load(Ordering::Relaxed) == 0 {
        std::thread::spawn(hook_thread);
    }
}
/// Win+D: mostra ou restaura a mesa deslizando as janelas para as bordas pelo compositor; false se o revelar não está ativo
pub fn toggle() -> bool {
    let st = s();
    if st.wnd.0.is_null() {
        return false;
    }
    if st.revealed {
        restore();
        return true;
    }
    reveal(true);
    st.revealed
}
/// Com Win+D, só a ativação de uma janela que foi para a borda traz as outras de volta (#764).
/// O clique no papel de parede continua temporário até qualquer app ganhar o foco.
fn restaura_ao_ativar(via_atalho: bool, windows: &[Moved], h: isize) -> bool {
    !via_atalho || windows.iter().any(|m| m.h == h)
}
#[test]
fn win_d_keeps_windows_parked_when_another_app_opens() {
    let windows = [Moved { h: 7, ..Default::default() }, Moved { h: 9, ..Default::default() }];
    assert!(!restaura_ao_ativar(true, &windows, 8));
    assert!(restaura_ao_ativar(true, &windows, 9));
    assert!(restaura_ao_ativar(false, &windows, 8));
}
pub fn foreground(h: HWND) {
    let st = s();
    if !st.revealed || h.0.is_null() || apps::is_shell_window(h) || is_desktop_window(h) {
        return;
    }
    if matches!(st.phase, Phase::Out | Phase::SettleOut) || unsafe { GetTickCount() }.wrapping_sub(st.anim_at) < 900 {
        return; // o foco pulando enquanto as janelas saem não conta
    }
    if restaura_ao_ativar(st.via_atalho, &st.moved, h.0 as isize) {
        restore();
    }
}
/// as maximizadas não são mais minimizadas neste porte (vão para a borda, como no Mac): nenhuma é "nossa"
pub fn owns(_h: HWND) -> bool {
    false
}
/// Só o Mostrar Mesa pode mover estas janelas até terminar a restauração.
pub fn parked(h: HWND) -> bool {
    let st = s();
    parked_during_reveal(st.revealed, &st.moved, h.0 as isize)
}
fn parked_during_reveal(revealed: bool, windows: &[Moved], h: isize) -> bool {
    revealed && windows.iter().any(|m| m.h == h)
}
#[test]
fn only_parked_windows_skip_the_work_area_check() {
    let windows = [Moved { h: 7, ..Default::default() }];
    assert!(parked_during_reveal(true, &windows, 7));
    assert!(!parked_during_reveal(true, &windows, 8));
    assert!(!parked_during_reveal(false, &windows, 7));
    assert!(!parked_during_reveal(true, &[], 7));
}
pub fn active() -> bool {
    s().revealed
}
pub fn stop() {
    let st = s();
    if !st.ov.0.is_null() {
        hide_overlay();
    }
    if st.revealed {
        // devolve as janelas na hora
        for m in &st.moved {
            let h = HWND(m.h as *mut _);
            unsafe {
                if IsWindow(h).as_bool() {
                    let _ = SetWindowPos(h, None, m.from.left, m.from.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
        st.moved.clear();
        st.revealed = false;
    }
    let t = HOOK_THREAD.load(Ordering::Relaxed);
    if t != 0 {
        unsafe {
            let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    st.uia = None;
}
