//! limites.cpp: janelas comuns podem cobrir a barra de menus e o Dock ao serem movidas pelo usuário; só saem dos
//! limites físicos do monitor. A área de trabalho reservada continua sendo usada pela maximização. Janelas novas que
//! aparecem fora do monitor voltam direto, e as maximizadas que ignoram a área reservada voltam para ela (issue #24).
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{ClientToScreen, CreateRectRgn, GetMonitorInfoW, GetWindowRgnBox, MonitorFromRect, MonitorFromWindow, SetWindowRgn, HRGN, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::palco;
use crate::{anim, apps, log, principal, shell};

use std::sync::atomic::{AtomicUsize, Ordering};

// Odd generations are active. Workers from a previous start cannot resume.
static EPOCH: AtomicUsize = AtomicUsize::new(0);
static SLIDING: Mutex<Vec<(isize, usize)>> = Mutex::new(Vec::new());
/// maximizadas de moldura própria recortadas na área de trabalho (janela, recorte relativo à janela)
static RECORTADAS: Mutex<Vec<(isize, RECT)>> = Mutex::new(Vec::new());
/// tira o recorte posto por nós (a janela saiu de maximizada ou voltou a caber)
unsafe fn tira_recorte(h: HWND) {
    let k = h.0 as isize;
    let mut l = RECORTADAS.lock().unwrap();
    if l.iter().any(|(x, _)| *x == k) {
        l.retain(|(x, _)| *x != k);
        let _ = SetWindowRgn(h, HRGN::default(), true);
    }
}
struct S {
    hook_move: HWINEVENTHOOK,
    hook_show: HWINEVENTHOOK,
    rechecks: Vec<(isize, u32, u32)>,
    timer: usize,
    feitas: Vec<isize>,
    antes: HashMap<isize, (RECT, i32, u32)>,
    antes_wa: HashMap<isize, RECT>,
    era_max: Vec<isize>,
    // acabou de sair de maximizada: com barra de título e do tamanho do monitor não é tela cheia (é o tamanho "normal" que o
    // app guardou), então volta para a área de trabalho mesmo cobrindo o monitor inteiro. Vale até o tique guardado.
    saiu_max: HashMap<isize, u32>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { hook_move: HWINEVENTHOOK::default(), hook_show: HWINEVENTHOOK::default(), rechecks: Vec::new(), timer: 0, feitas: Vec::new(), antes: HashMap::new(), antes_wa: HashMap::new(), era_max: Vec::new(), saiu_max: HashMap::new() })
}
/// jogo em "tela cheia sem borda" (Discord, build 69: Rocket League e quase todo jogo sem borda, em um ou mais monitores):
/// sem barra de título e cobrindo o monitor inteiro, pela janela ou pela área do app. Quem guarda o WS_THICKFRAME sem
/// moldura (SDL, Unreal) tem a borda invisível no retângulo do DWM, que ficava menor que o monitor: o clamp achava que
/// não era tela cheia e descia o jogo para baixo da barra de menus (fresta em cima, o pé do jogo cortado). Nunca mexe nela.
fn sem_borda_cobrindo(h: HWND) -> bool {
    unsafe {
        let st = GetWindowLongW(h, GWL_STYLE) as u32;
        if st & WS_CAPTION.0 == WS_CAPTION.0 || st & WS_CHILD.0 != 0 {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        let cobre = |r: &RECT, folga: i32| r.left <= m.left + folga && r.top <= m.top + folga && r.right >= m.right - folga && r.bottom >= m.bottom - folga;
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_ok() && cobre(&wr, 0) {
            return true;
        }
        // a área do app (o "border in fullscreen" de 1 px do Qt e afins: até 2 px de folga)
        let mut cr = RECT::default();
        let mut o = POINT::default();
        if GetClientRect(h, &mut cr).is_ok() && ClientToScreen(h, &mut o).as_bool() {
            let cr = RECT { left: cr.left + o.x, top: cr.top + o.y, right: cr.right + o.x, bottom: cr.bottom + o.y };
            return cobre(&cr, 2);
        }
        false
    }
}
/// janela de jogo do tamanho do monitor, ainda com a barra de título: muitos jogos abrem a janela comum já do tamanho da
/// tela e só depois tiram a barra para a tela cheia sem borda, às vezes sem mover de novo (SWP_NOMOVE). O clamp na hora
/// de aparecer descia a janela para baixo da barra de menus e ela ficava assim depois de virar tela cheia
fn jogo_do_tamanho_do_monitor(h: HWND) -> bool {
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut wr = RECT::default();
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() || GetWindowRect(h, &mut wr).is_err() {
            return false;
        }
        let m = mi.rcMonitor;
        wr.right - wr.left >= m.right - m.left && wr.bottom - wr.top >= m.bottom - m.top && crate::menubar::janela_de_jogo(h)
    }
}
/// A cópia que o Windows mostra no lugar de uma janela que parou de responder. Ela nasce onde a janela está; com a janela
/// estacionada fora da tela pelo Organizador, trazer a cópia para dentro punha na tela um programa que não estava lá.
fn copia_de_travada(h: HWND) -> bool {
    shell::class_name(h) == "Ghost"
}
fn candidate(h: HWND) -> bool {
    unsafe {
        if !IsWindow(h).as_bool() || GetAncestor(h, GA_ROOT) != h || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || IsZoomed(h).as_bool() {
            return false;
        }
        if sem_borda_cobrindo(h) || jogo_do_tamanho_do_monitor(h) {
            return false; // tela cheia sem borda (jogo): fica onde o programa pôs
        }
        if copia_de_travada(h) || crate::janelas::fora_de_tudo(h) {
            return false; // pedido de 02/12/2026: o WacOS não toca nesses programas
        }
        let st = GetWindowLongW(h, GWL_STYLE) as u32;
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if st & WS_CHILD.0 != 0 || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOPMOST.0) != 0 {
            return false;
        }
        if st & WS_CAPTION.0 == 0 && st & WS_THICKFRAME.0 == 0 {
            return false; // popups sem moldura (menus, avisos, splash)
        }
        // o Organizador Visual a deixou fora da tela; ampliada pelo botão verde já ocupa a área certa
        !shell::nossa(h) && !palco::estacionada(h) && GetPropW(h, w!("MacJanelaAmpliada")).is_invalid()
    }
}
fn can_move(h: HWND, tid: u32, epoch: usize) -> bool {
    unsafe {
        epoch & 1 != 0 && EPOCH.load(Ordering::Acquire) == epoch && tid != 0
            && GetWindowThreadProcessId(h, None) == tid && IsWindowVisible(h).as_bool()
            && !IsZoomed(h).as_bool() && !IsIconic(h).as_bool() && !in_move_size(h)
    }
}
fn slide_thread(h: isize, from: RECT, to: RECT, tid: u32, epoch: usize) {
    let hw = HWND(h as *mut _);
    let t0 = anim::now();
    loop {
        unsafe {
            if DwmFlush().is_err() {
                std::thread::sleep(std::time::Duration::from_millis(16));
            }
            let u = ((anim::now() - t0) / 180.0).min(1.0);
            let e = 1.0 - (1.0 - u).powi(3); // desacelera no fim
            let lerp = |a: i32, b: i32| (a as f64 + (b as f64 - a as f64) * e).round() as i32;
            // virou tela cheia sem borda no meio do caminho (o jogo tirou a barra e foi para o monitor inteiro): para
            if !can_move(hw, tid, epoch) || sem_borda_cobrindo(hw) {
                break;
            }
            let (l, t, r, b) = (lerp(from.left, to.left), lerp(from.top, to.top), lerp(from.right, to.right), lerp(from.bottom, to.bottom));
            let _ = SetWindowPos(hw, None, l, t, r - l, b - t, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            if u >= 1.0 {
                break;
            }
        }
    }
}
/// o usuário está arrastando/redimensionando esta janela agora; não reposicione até o gesto terminar
fn in_move_size(h: HWND) -> bool {
    unsafe {
        let mut gi = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(GetWindowThreadProcessId(h, None), &mut gi).is_ok() && gi.flags.0 & GUI_INMOVESIZE.0 != 0 && gi.hwndMoveSize == h
    }
}
/// na_hora = janela que acabou de aparecer: vai direto para o lugar (issue #29)
fn clamp(h: HWND, na_hora: bool) {
    let epoch = EPOCH.load(Ordering::Acquire);
    if epoch & 1 == 0 || !candidate(h) || crate::revelar::parked(h) || in_move_size(h) {
        return;
    }
    unsafe {
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_err() { return; }
        let mut vis = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            vis = wr;
        }
        // fora da tela de propósito (o alerta do Mac esconde a caixa original em -32000)
        if wr.left <= -30000 || wr.top <= -30000 {
            return;
        }
        let mac = !GetPropW(h, w!("MacJanela")).is_invalid();
        let mut bx = RECT::default();
        if mac && GetWindowRgnBox(h, &mut bx).0 != 0 && bx.right > bx.left {
            vis = RECT { left: wr.left + bx.left, top: wr.top + bx.top, right: wr.left + bx.right, bottom: wr.top + bx.bottom };
        }
        let hm = MonitorFromRect(&vis, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return;
        }
        let mon = mi.rcMonitor;
        if principal::work_area_for(hm) == mon {
            return; // nenhum Dock ou barra de menus reservando espaço
        }
        // só com barra de título: o jogo que sai de maximizado e logo tira a barra para a tela cheia sem borda não desce
        let com_titulo = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        let saiu_max = com_titulo && s().saiu_max.get(&(h.0 as isize)).is_some_and(|t| (GetTickCount().wrapping_sub(*t) as i32) < 0);
        if !saiu_max && vis.left <= mon.left && vis.top <= mon.top && vis.right >= mon.right && vis.bottom >= mon.bottom {
            return; // tela cheia
        }
        let (w_, hh) = (vis.right - vis.left, vis.bottom - vis.top);
        if w_ < 120 || hh < 80 {
            return;
        }
        // Uma janela arrastada pode ficar parcialmente fora da tela. Enquanto o título continuar
        // acessível em qualquer monitor, preserve exatamente a posição escolhida pelo usuário.
        let title = RECT { bottom: vis.top + GetSystemMetricsForDpi(SM_CYCAPTION, GetDpiForWindow(h)).max(32), ..vis };
        let mut title_monitor = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let hm_titulo = MonitorFromRect(&title, MONITOR_DEFAULTTONULL);
        // Discord, build 74: apps que voltam para o lugar guardado (Discord, Senhas do iCloud) abriam com a barra de
        // título debaixo da barra de menus, que fica por cima: sem fechar, minimizar nem arrastar. O arraste pela barra
        // não deixa a janela subir ali (clamp_top_drag na DLL das janelas); a que aparece ou é posta ali desce para baixo dela
        let dy_barra = if hm_titulo == hm { desce_da_barra(&vis, &principal::work_area_for(hm), &mon) } else { 0 };
        if dy_barra == 0
            && GetMonitorInfoW(hm_titulo, &mut title_monitor).as_bool()
            && title_reachable(&title, &title_monitor.rcMonitor)
        {
            return;
        }
        // O Dock e a barra de menus ficam sobre a tela como superfícies próprias. Eles definem a
        // área de maximização, mas não devem puxar nem redimensionar uma janela que o usuário moveu.
        // Só recuamos quando o quadro sai do monitor físico, mantendo a janela inteira e seu tamanho.
        let (dx, dy) = (
            keep_inside_monitor(vis.left, vis.right, mon.left, mon.right),
            if dy_barra != 0 { dy_barra } else { keep_inside_monitor(vis.top, vis.bottom, mon.top, mon.bottom) },
        );
        if dy == 0 && dx == 0 {
            return;
        }
        let key = (h.0 as isize, epoch);
        let immediate = {
            let mut sl = SLIDING.lock().unwrap();
            if sl.contains(&key) { return; }
            if na_hora || sl.len() >= 8 {
                true
            } else {
                sl.push(key);
                false
            }
        };
        let to = RECT { left: wr.left + dx, top: wr.top + dy, right: wr.right + dx, bottom: wr.bottom + dy };
        let msg_move = RegisterWindowMessageW(w!("MacJanelaMover"));
        if immediate {
            let _ = SetWindowPos(h, None, to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            SLIDING.lock().unwrap().retain(|x| *x != key);
        } else {
            let hv = h.0 as isize;
            let native = dx == 0 && mac;
            let tid = GetWindowThreadProcessId(h, None);
            // A slow owner must not block the WinEvent thread or other displays.
            if std::thread::Builder::new().spawn(move || {
                let target = HWND(hv as *mut _);
                let mut ok = 0usize;
                let current = || {
                    let mut rect = RECT::default();
                    can_move(target, tid, epoch) && GetWindowRect(target, &mut rect).is_ok() && rect == wr
                };
                let accepted = current() && native && SendMessageTimeoutW(target, msg_move, WPARAM(dy as isize as usize),
                    LPARAM((to.bottom - to.top) as isize), SMTO_ABORTIFHUNG, 300, Some(&mut ok)).0 != 0 && ok != 0;
                if !accepted && current() {
                    slide_thread(hv, wr, to, tid, epoch);
                }
                SLIDING.lock().unwrap().retain(|x| *x != key);
            }).is_err() {
                SLIDING.lock().unwrap().retain(|x| *x != key);
            }
        }
        log!("limites: {} voltando para dentro do monitor{} (dx {dx}, dy {dy})", shell::class_name(h), if na_hora { " na hora" } else { "" });
    }
}
/// quanto a janela desce para o topo dela sair de baixo da barra de menus (0 = não está debaixo dela, ou não há barra
/// reservando espaço em cima)
fn desce_da_barra(vis: &RECT, wa: &RECT, mon: &RECT) -> i32 {
    if wa.top > mon.top && vis.top < wa.top && vis.bottom > wa.top && vis.right > mon.left && vis.left < mon.right {
        wa.top - vis.top
    } else {
        0
    }
}
fn title_reachable(title: &RECT, monitor: &RECT) -> bool {
    title.right.min(monitor.right) - title.left.max(monitor.left) >= 64
        && title.bottom.min(monitor.bottom) - title.top.max(monitor.top) >= 24
}
/// Deslocamento mínimo para manter um quadro dentro dos limites físicos do monitor. Quando a janela
/// é maior que o monitor, alinha o início ao limite para manter acessível a barra de título.
fn keep_inside_monitor(start: i32, end: i32, min: i32, max: i32) -> i32 {
    if end - start >= max - min {
        min - start
    } else if start < min {
        min - start
    } else if end > max {
        max - end
    } else {
        0
    }
}
#[cfg(test)]
mod tests {
    use super::{keep_inside_monitor, title_reachable, RECT};

    #[test]
    fn stand_in_for_a_hung_window_is_recognized() {
        use super::*;
        use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
        unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            DefWindowProcW(h, m, w, l)
        }
        unsafe {
            let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: GetModuleHandleW(None).unwrap().into(), lpszClassName: w!("Ghost"), ..Default::default() };
            assert_ne!(RegisterClassW(&wc), 0);
            let janela = |classe| CreateWindowExW(WINDOW_EX_STYLE(0), classe, w!("teste"), WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, None, None, wc.hInstance, None).unwrap();
            let (copia, comum_) = (janela(w!("Ghost")), janela(w!("STATIC")));
            assert!(copia_de_travada(copia));
            assert!(!copia_de_travada(comum_));
            for h in [copia, comum_] {
                let _ = DestroyWindow(h);
            }
        }
    }

    #[test]
    fn partially_offscreen_windows_keep_the_user_position() {
        let monitor = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(title_reachable(&RECT { left: 500, top: 990, right: 1300, bottom: 1022 }, &monitor));
        assert!(!title_reachable(&RECT { left: 500, top: 1070, right: 1300, bottom: 1102 }, &monitor));
        assert!(title_reachable(&RECT { left: -100, top: 60, right: 700, bottom: 92 }, &monitor));
    }

    #[test]
    fn window_with_title_under_the_menu_bar_moves_below_it() {
        use super::desce_da_barra;
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let wa = RECT { left: 0, top: 28, right: 1920, bottom: 1008 };
        assert_eq!(desce_da_barra(&RECT { left: 200, top: 0, right: 1200, bottom: 700 }, &wa, &mon), 28);
        assert_eq!(desce_da_barra(&RECT { left: 200, top: 10, right: 1200, bottom: 700 }, &wa, &mon), 18);
        assert_eq!(desce_da_barra(&RECT { left: 200, top: 28, right: 1200, bottom: 700 }, &wa, &mon), 0);
        // barra de menus escondida: nada reservado em cima
        assert_eq!(desce_da_barra(&RECT { left: 200, top: 0, right: 1200, bottom: 700 }, &RECT { top: 0, ..wa }, &mon), 0);
    }

    #[test]
    fn dock_overlap_inside_monitor_does_not_move_window() {
        assert_eq!(keep_inside_monitor(700, 950, 0, 1000), 0);
    }

    #[test]
    fn window_below_monitor_moves_without_changing_its_size() {
        let offset = keep_inside_monitor(950, 1150, 0, 1000);
        assert_eq!((950 + offset, 1150 + offset), (800, 1000));
    }

    #[test]
    fn oversized_window_keeps_its_leading_edge_reachable() {
        assert_eq!(keep_inside_monitor(80, 1080, 100, 900), 20);
    }

    #[test]
    fn qt_maximized_window_over_menu_bar_moves_to_work_area() {
        let mon = super::RECT { left: 2560, top: 155, right: 5120, bottom: 1595 };
        let wa = super::RECT { left: 2560, top: 193, right: 5120, bottom: 1511 };
        assert_eq!(super::decide_maximized_action(false, super::RECT { left: 2560, top: 146, right: 5120, bottom: 1530 }, mon, wa, mon, 10), super::MaxAction::MoveToWorkArea);
    }

    #[test]
    fn borderless_fullscreen_window_clears_clip() {
        let mon = super::RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let wa = super::RECT { left: 0, top: 28, right: 1920, bottom: 1008 };
        assert_eq!(super::decide_maximized_action(true, mon, mon, wa, mon, 10), super::MaxAction::ClearClip);
    }

    #[test]
    fn frameless_maximized_extending_past_work_area_clips_to_work_area() {
        let mon = super::RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let wa = super::RECT { left: 0, top: 28, right: 1920, bottom: 1008 };
        let fb = super::RECT { left: 0, top: 20, right: 1920, bottom: 1016 };
        assert_eq!(super::decide_maximized_action(true, fb, fb, wa, mon, 10), super::MaxAction::ClipToWorkArea);
    }

    #[test]
    fn captioned_custom_chrome_inside_work_area_clips_to_work_area() {
        let mon = super::RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let wa = super::RECT { left: 0, top: 28, right: 1920, bottom: 1008 };
        assert_eq!(super::decide_maximized_action(false, super::RECT { top: 20, ..wa }, wa, wa, mon, 10), super::MaxAction::ClipToWorkArea);
    }

    #[test]
    fn aside_maximized_client_flush_with_frame_over_menu_bar_clips() {
        // GitHub #1621: Aside (Chromium) rect -8,22,2568,1448 with work area 0,30,2560,1440 and borda=10
        let mon = super::RECT { left: 0, top: 0, right: 2560, bottom: 1440 };
        let wa = super::RECT { left: 0, top: 30, right: 2560, bottom: 1440 };
        let fb = super::RECT { left: -8, top: 22, right: 2568, bottom: 1448 };
        assert_eq!(super::decide_maximized_action(false, fb, fb, wa, mon, 10), super::MaxAction::ClipToWorkArea);
    }

    #[test]
    fn normal_maximized_inside_work_area_and_unreserved_monitor_ignore() {
        let mon = super::RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let wa = super::RECT { left: 0, top: 28, right: 1920, bottom: 1008 };
        assert_eq!(super::decide_maximized_action(false, super::RECT { top: 60, ..wa }, wa, wa, mon, 10), super::MaxAction::Ignore);
        assert_eq!(super::decide_maximized_action(false, super::RECT { top: 23, ..mon }, mon, mon, mon, 10), super::MaxAction::Ignore);
    }

    #[test]
    fn captioned_maximized_with_bottom_gap_moves_to_work_area() {
        let mon = super::RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let wa = super::RECT { left: 0, top: 28, right: 1920, bottom: 1008 };
        let short = super::RECT { left: 0, top: 28, right: 1920, bottom: 960 };
        // Plain bottom gap (e.g. window sized to a smaller prior work area)
        assert_eq!(super::decide_maximized_action(false, short, short, wa, mon, 10), super::MaxAction::MoveToWorkArea);
        // Bottom gap paired with custom-chrome top overhang moves instead of clipping
        let short_top = super::RECT { top: 20, ..short };
        assert_eq!(super::decide_maximized_action(false, short_top, short, wa, mon, 10), super::MaxAction::MoveToWorkArea);
    }

    #[test]
    fn maximized_window_left_on_the_old_work_area_is_recognized() {
        // medido: Edge maximizado depois de o Shell reiniciar, num monitor à esquerda do principal
        let mon = super::RECT { left: -1080, top: -759, right: 0, bottom: 1161 };
        let wa = super::RECT { top: -735, ..mon };
        let presa = super::RECT { left: -1088, top: -767, right: 8, bottom: 1169 };
        assert!(super::ficou_na_area_antiga(false, presa, wa, mon));
        assert!(!super::ficou_na_area_antiga(false, super::RECT { top: -743, ..presa }, wa, mon)); // já encaixada
        assert!(!super::ficou_na_area_antiga(false, presa, mon, mon)); // nada reservado
        assert!(!super::ficou_na_area_antiga(true, presa, wa, mon)); // sem barra de título: tela cheia
        assert!(!super::ficou_na_area_antiga(false, mon, wa, mon)); // jogo sem borda
    }

    #[test]
    fn max_retry_preserves_attempts_for_same_work_area_and_reapplies_once() {
        assert_eq!(super::decide_max_retry(0, false, 0, false), super::MaxRetry::SetPos);
        assert_eq!(super::decide_max_retry(1, true, 100, false), super::MaxRetry::Wait);
        assert_eq!(super::decide_max_retry(1, true, 400, false), super::MaxRetry::ReapplyWorkArea);
        assert_eq!(super::decide_max_retry(2, true, 400, false), super::MaxRetry::GiveUp);
        assert_eq!(super::decide_max_retry(1, true, 400, true), super::MaxRetry::GiveUp);
        assert_eq!(super::decide_max_retry(3, false, 400, false), super::MaxRetry::GiveUp);

        let mut antes = std::collections::HashMap::new();
        let mut antes_wa = std::collections::HashMap::new();
        let mut feitas = vec![42isize];
        let wa1 = super::RECT { left: 0, top: 24, right: 1920, bottom: 1080 };
        let wa2 = super::RECT { left: 0, top: 28, right: 1920, bottom: 1080 };
        antes.insert(42, (wa1, 1, 100));
        antes_wa.insert(42, wa1);
        super::sync_work_area_tracking(&mut antes, &mut antes_wa, &mut feitas, 42, wa1);
        assert_eq!(antes.get(&42).map(|x| x.1), Some(1));
        assert!(feitas.contains(&42));
        super::sync_work_area_tracking(&mut antes, &mut antes_wa, &mut feitas, 42, wa2);
        assert!(!antes.contains_key(&42));
        assert!(!feitas.contains(&42));
    }

    #[test]
    fn captioned_borderless_fullscreen_game_is_never_moved() {
        // Discord: jogo sem borda com WS_CAPTION e a moldura tirada pelo próprio jogo, maximizado no monitor inteiro
        let mon = super::RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let wa = super::RECT { left: 0, top: 28, right: 1920, bottom: 1008 };
        assert_eq!(super::decide_maximized_action(false, mon, mon, wa, mon, 10), super::MaxAction::ClearClip);
        // segundo monitor acima do principal
        let m2 = super::RECT { left: 0, top: -1440, right: 2560, bottom: 0 };
        let wa2 = super::RECT { top: -1412, ..m2 };
        assert_eq!(super::decide_maximized_action(false, m2, m2, wa2, m2, 10), super::MaxAction::ClearClip);
    }
}
unsafe extern "system" fn on_move_end(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 && child == CHILDID_SELF as i32 && !crate::encaixe::vai_encaixar(h) {
        clamp(h, false);
    }
}
unsafe extern "system" fn enum_clamp(h: HWND, _: LPARAM) -> BOOL {
    if IsZoomed(h).as_bool() {
        // a maximizada que não se mexeu quando a área de trabalho mudou (o Zen, ao trocar do Windows para o WacOS) não gera
        // aviso de posição: ficava com o topo debaixo da barra de menus até ser restaurada à mão
        maximizada(h);
    } else if candidate(h) {
        clamp(h, false);
    }
    TRUE
}
/// confere de novo um pouco depois: apps como o Ableton aparecem pequenos e só depois crescem
fn take_due(queue: &mut Vec<(isize, u32, u32)>, now: u32) -> Vec<(isize, u32)> {
    let mut due = Vec::new();
    queue.retain(|&(h, tid, at)| {
        if now.wrapping_sub(at) as i32 >= 0 {
            due.push((h, tid));
            false
        } else {
            true
        }
    });
    due.sort_unstable();
    due.dedup();
    if due.first() == Some(&(0, 0)) { due.truncate(1); }
    due
}

#[test]
fn delayed_checks_merge_across_tick_wrap_and_preserve_future_checks() {
    let mut q = vec![(1, 2, u32::MAX), (1, 2, 1), (1, 3, 1), (2, 4, 5)];
    assert_eq!(take_due(&mut q, 1), [(1, 2), (1, 3)]);
    assert_eq!(q, [(2, 4, 5)]);
    q.push((0, 0, 4));
    assert_eq!(take_due(&mut q, 5), [(0, 0)]);
    assert!(q.is_empty());
}

unsafe extern "system" fn recheck_tick(_: HWND, _: u32, id: usize, _: u32) {
    let st = s();
    if id == 0 || id != st.timer || EPOCH.load(Ordering::Acquire) & 1 == 0 { return; }
    let due = take_due(&mut st.rechecks, GetTickCount());
    if st.rechecks.is_empty() && st.timer != 0 {
        let _ = KillTimer(None, st.timer);
        st.timer = 0;
    }
    for (h, tid) in due {
        if h != 0 {
            let hwnd = HWND(h as *mut _);
            if GetWindowThreadProcessId(hwnd, None) == tid { clamp(hwnd, false); }
        } else {
            clamp_agora();
        }
    }
}
fn later(h: isize, delays: &[u32]) {
    if EPOCH.load(Ordering::Acquire) & 1 == 0 { return; }
    let tid = if h == 0 { 0 } else { unsafe { GetWindowThreadProcessId(HWND(h as *mut _), None) } };
    if h != 0 && tid == 0 { return; }
    let st = s();
    let now = unsafe { GetTickCount() };
    for d in delays {
        let at = now.wrapping_add(*d);
        if st.rechecks.iter().any(|&(hw, owner, t)| hw == h && owner == tid && (at.wrapping_sub(t) as i32).unsigned_abs() < 150) {
            continue;
        }
        if st.rechecks.len() >= 512 {
            // A single full enumeration replaces a burst of window events.
            st.rechecks.clear();
            st.rechecks.push((0, 0, now));
        }
        st.rechecks.push((h, tid, at));
    }
    if st.timer == 0 {
        st.timer = unsafe { SetTimer(None, 0, 150, Some(recheck_tick)) };
        if st.timer == 0 { st.rechecks.clear(); }
    }
}
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if EPOCH.load(Ordering::Acquire) & 1 == 0 || obj != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || !candidate(h) {
        return;
    }
    if !GetPropW(h, w!("ShellLimiteVisto")).is_invalid() {
        return; // só na primeira vez (depois o usuário manda)
    }
    let _ = SetPropW(h, w!("ShellLimiteVisto"), HANDLE(1 as *mut _));
    clamp(h, true);
    later(h.0 as isize, &[600, 1800, 4500]);
}
unsafe extern "system" fn enum_inicio(h: HWND, _: LPARAM) -> BOOL {
    if candidate(h) {
        let _ = SetPropW(h, w!("ShellLimiteVisto"), HANDLE(1 as *mut _));
        clamp(h, false);
    }
    TRUE
}
pub fn clamp_agora() {
    if shell::foto() || shell::setting("limitar_janelas", "1") != "1" {
        return;
    }
    // Keep st.antes / st.feitas when a window's monitor work area hasn't changed (#1605), so scheduled rechecks
    // don't reset the retry counter after Win+L unlock. maximizada() resets entries when wa changes or unmaximizes.
    unsafe extern "system" fn enum_snap(h: HWND, _: LPARAM) -> BOOL {
        if IsZoomed(h).as_bool() {
            maximizada(h);
        } else if candidate(h) {
            clamp(h, true);
        }
        TRUE
    }
    // a conferência geral passa também pelas que têm a barra do Mac (ver TODAS)
    TODAS.store(true, std::sync::atomic::Ordering::Relaxed);
    unsafe {
        let _ = EnumWindows(Some(enum_snap), LPARAM(0));
    }
    TODAS.store(false, std::sync::atomic::Ordering::Relaxed);
}
/// Chrome/Claude/Discord maximizados antes de o WacOS abrir ficavam no tamanho da área do Windows (até a barra de
/// tarefas, por baixo da barra de menus e do Dock): as com a barra do Mac só eram ajustadas pelo ampliar, ao maximizar.
/// Na conferência geral (arranque, área de trabalho mudou) elas também voltam para a área do WacOS.
static TODAS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// confere todas as janelas de novo daqui a pouco (ao acordar e quando a área de trabalho volta a ter a barra de menus):
/// o Windows reposiciona as janelas contra a tela inteira nessa hora e elas ficavam debaixo da barra (Huli_Reece, #Discord)
pub fn reconferir_todas() {
    if shell::foto() || shell::setting("limitar_janelas", "1") != "1" {
        return;
    }
    clamp_agora();
    let st = s();
    if st.rechecks.iter().filter(|(h, ..)| *h == 0).count() >= 6 {
        return; // já há conferências marcadas
    }
    later(0, &[80, 300, 1200]);
}
pub fn start() {
    if shell::foto() || shell::setting("limitar_janelas", "1") != "1" {
        return;
    }
    EPOCH.fetch_or(1, Ordering::Release);
    let st = s();
    unsafe {
        let f = WINEVENT_OUTOFCONTEXT | shell::sem_proprio();
        if st.hook_move.is_invalid() {
            st.hook_move = SetWinEventHook(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND, None, Some(on_move_end), 0, 0, f);
        }
        if st.hook_show.is_invalid() {
            st.hook_show = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, f);
        }
        // as que já estavam abertas (Shell reiniciado)
        let _ = EnumWindows(Some(enum_inicio), LPARAM(0));
    }
    later(0, &[2500, 8000, 20000]); // ao ligar o PC os apps ainda estão abrindo e se ajeitando
}
pub fn stop() {
    if EPOCH.load(Ordering::Acquire) & 1 != 0 { EPOCH.fetch_add(1, Ordering::AcqRel); }
    let st = s();
    unsafe {
        if !st.hook_move.is_invalid() {
            let _ = UnhookWinEvent(st.hook_move);
            st.hook_move = HWINEVENTHOOK::default();
        }
        if !st.hook_show.is_invalid() {
            let _ = UnhookWinEvent(st.hook_show);
            st.hook_show = HWINEVENTHOOK::default();
        }
        if st.timer != 0 {
            let _ = KillTimer(None, st.timer);
            st.timer = 0;
        }
    }
    st.rechecks.clear();
    st.antes.clear();
    st.antes_wa.clear();
    st.saiu_max.clear();
    st.era_max.clear();
    st.feitas.clear();
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaxAction {
    Ignore,
    ClearClip,
    ClipToWorkArea,
    MoveToWorkArea,
}

/// maximizada pelo Windows no monitor inteiro (as bordas de redimensionar para fora dos quatro lados) com a área de
/// trabalho já menor. Sem barra de título é tela cheia (F11), e exatamente do tamanho do monitor é jogo sem borda
fn ficou_na_area_antiga(sem_titulo: bool, wr: RECT, wa: RECT, m: RECT) -> bool {
    !sem_titulo && wa != m && wr.left < m.left && wr.top < m.top && wr.right > m.right && wr.bottom > m.bottom
}
/// No arranque o Explorador devolve a área dos outros monitores por um instante e as maximizadas crescem até o monitor
/// inteiro. O aviso do apply_work_area não as encolhe de volta (o Windows só reencaixa quando a janela é ativada): ficavam
/// por cima da barra de menus, as com moldura própria (Chromium, Electron) contavam como tela cheia e a barra e o Dock
/// sumiam daquele monitor. Vão para a área nova sem ativar; só logo depois de a área mudar, e até 3 vezes. Devolve true
/// se mexeu
unsafe fn reencaixa_area_antiga(h: HWND) -> bool {
    if !principal::area_mudou_ha_pouco() {
        return false;
    }
    let hm = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    let mut wr = RECT::default();
    if !GetMonitorInfoW(hm, &mut mi).as_bool() || GetWindowRect(h, &mut wr).is_err() {
        return false;
    }
    let sem_titulo = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0;
    if !ficou_na_area_antiga(sem_titulo, wr, mi.rcWork, mi.rcMonitor) {
        return false;
    }
    let st = s();
    if st.antes.len() > 64 {
        st.antes.clear();
    }
    let now = GetTickCount();
    let a = st.antes.entry(h.0 as isize).or_insert((RECT::default(), 0, 0));
    if a.1 >= 3 {
        return false;
    }
    if a.1 > 0 && now.wrapping_sub(a.2) < 300 {
        return true; // a correção ainda não chegou
    }
    *a = (wr, a.1 + 1, now);
    let (wa, m) = (mi.rcWork, mi.rcMonitor);
    let (l, t) = (wa.left + wr.left - m.left, wa.top + wr.top - m.top);
    let (d, b) = (wa.right + wr.right - m.right, wa.bottom + wr.bottom - m.bottom);
    let _ = SetWindowPos(h, None, l, t, d - l, b - t, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
    log!("limites: maximizada '{}' ficou na área antiga: volta para a área de trabalho", shell::class_name(h));
    true
}

/// `cliente`: a área do app na tela. Cobrindo o monitor inteiro é tela cheia (como no principal::is_fullscreen, que
/// esconde a barra de menus por cima dela), com ou sem o estilo da barra de título: nunca mexe
fn decide_maximized_action(sem_titulo: bool, cliente: RECT, fb: RECT, wa: RECT, m: RECT, borda: i32) -> MaxAction {
    let topo_cliente = cliente.top;
    let dentro = fb.top >= wa.top && fb.bottom <= wa.bottom && fb.left >= wa.left && fb.right <= wa.right;
    let cobre_monitor = fb.top <= m.top && fb.bottom >= m.bottom;
    // jogo em tela cheia sem borda que guarda o WS_CAPTION e tira a moldura sozinho (SDL, Unreal e afins; Discord, Rocket
    // League): maximizado e cobrindo o monitor, ele descia para a área de trabalho (fresta embaixo da barra de menus, o pé
    // do jogo cortado) e a barra continuava por cima, porque a janela movida deixava de ser tela cheia
    let cliente_cobre = cliente.left <= m.left && cliente.top <= m.top && cliente.right >= m.right && cliente.bottom >= m.bottom;
    if cliente_cobre {
        return MaxAction::ClearClip;
    }
    if sem_titulo {
        if cobre_monitor || dentro {
            return MaxAction::ClearClip;
        }
        return MaxAction::ClipToWorkArea;
    }
    if wa == m {
        return MaxAction::Ignore;
    }
    // Captioned maximized window whose DWM frame protrudes outside the work area
    // (e.g. Qt window reset to full monitor rect on Win+L unlock, #641) or stops
    // short of wa.bottom leaving a bottom gap: move it back to wa via SetWindowPos.
    if fb.top < wa.top - borda || fb.bottom > wa.bottom + borda || fb.bottom < wa.bottom - borda {
        return MaxAction::MoveToWorkArea;
    }
    // Frame fits wa, but client area still paints above wa.top / fb.top (custom-chrome meeting bar, #1621): clip.
    if topo_cliente < wa.top && topo_cliente <= fb.top {
        return MaxAction::ClipToWorkArea;
    }
    MaxAction::Ignore
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaxRetry {
    Wait,
    SetPos,
    ReapplyWorkArea,
    GiveUp,
}

fn decide_max_retry(attempts: i32, same_rect: bool, elapsed_ms: u32, sem_titulo: bool) -> MaxRetry {
    if attempts > 0 && same_rect && elapsed_ms < 300 {
        return MaxRetry::Wait;
    }
    if attempts >= 3 || (attempts >= 2 && same_rect) || (attempts >= 1 && same_rect && sem_titulo) {
        return MaxRetry::GiveUp;
    }
    if attempts == 1 && same_rect && !sem_titulo {
        return MaxRetry::ReapplyWorkArea;
    }
    MaxRetry::SetPos
}

fn sync_work_area_tracking(antes: &mut HashMap<isize, (RECT, i32, u32)>, antes_wa: &mut HashMap<isize, RECT>, feitas: &mut Vec<isize>, k: isize, wa: RECT) {
    if antes_wa.get(&k) != Some(&wa) {
        feitas.retain(|x| *x != k);
        antes.remove(&k);
        if antes_wa.len() > 64 {
            antes_wa.clear();
        }
        antes_wa.insert(k, wa);
    }
}

/// maximizada por cima da barra de menus e do Dock (issue #24): volta para a área de trabalho, com as bordas invisíveis
/// para fora; até 3 vezes a cada maximizar, e quem volta exatamente para onde estava insiste no lugar dele
pub fn maximizada(h: HWND) {
    if EPOCH.load(Ordering::Acquire) & 1 == 0 { return; }
    let st = s();
    let k = h.0 as isize;
    unsafe {
        if h.0.is_null() {
            return;
        }
        // Saindo de maximizada (duplo clique na barra, botão de restaurar): a janela volta para o tamanho "normal" que o app
        // guardou, e esse tamanho pode ser o monitor inteiro (o Chrome guardava 0,0-2560x1440: restaurada, ficava atrás da
        // barra de menus como se estivesse maximizada). O clamp só olhava ao soltar um arraste e ao aparecer; agora olha aqui também.
        if IsZoomed(h).as_bool() && !IsIconic(h).as_bool() {
            if !st.era_max.contains(&k) {
                if st.era_max.len() > 64 {
                    st.era_max.clear();
                }
                st.era_max.push(k);
            }
        } else if !IsIconic(h).as_bool() && st.era_max.contains(&k) {
            st.era_max.retain(|x| *x != k);
            if GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 {
                if st.saiu_max.len() > 64 {
                    st.saiu_max.clear();
                }
                st.saiu_max.insert(k, GetTickCount().wrapping_add(1500));
                later(k, &[150, 700]);
            }
        }
        if !IsZoomed(h).as_bool() || IsIconic(h).as_bool() {
            tira_recorte(h);
            st.feitas.retain(|x| *x != k);
            st.antes.remove(&k);
            st.antes_wa.remove(&k);
            return;
        }
        if !IsWindowVisible(h).as_bool() || apps::is_shell_window(h) {
            return;
        }
        // como no clamp: o que o Organizador estacionou fora da tela e os programas em que o WacOS não toca (#550)
        if palco::estacionada(h) || crate::janelas::fora_de_tudo(h) || crate::jogo::e_do_jogo(h) {
            return;
        }
        if reencaixa_area_antiga(h) {
            return;
        }
        if !GetPropW(h, w!("MacJanela")).is_invalid() && !TODAS.load(std::sync::atomic::Ordering::Relaxed) {
            return; // a da DLL usa o ampliar (menos na conferência geral, ver TODAS)
        }
        // moldura própria (Electron sem moldura e afins): maximizada, ela pinta também a borda de 8 px que o Windows deixa
        // para fora da área de trabalho, e essa faixa escura aparecia através da barra de menus (a barra parecia cortada)
        let sem_titulo = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0;
        let hm = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let wa = principal::work_area_for(hm);
        sync_work_area_tracking(&mut st.antes, &mut st.antes_wa, &mut st.feitas, k, wa);
        if st.feitas.contains(&k) {
            return;
        }
        let mut wr = RECT::default();
        // fora da tela de propósito (o alerta do Mac esconde a caixa original em -32000)
        if GetWindowRect(h, &mut wr).is_err() || wr.left <= -30000 || wr.top <= -30000 {
            return;
        }
        let mut fb = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            fb = wr;
        }
        // a borda invisível de redimensionar fica para fora numa maximizada comum: só corrige quem passa dela
        let dpi = GetDpiForWindow(h);
        let borda = GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) + 2;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return;
        }
        let mut co = POINT::default();
        let mut cr = RECT::default();
        let cliente = if ClientToScreen(h, &mut co).as_bool() && GetClientRect(h, &mut cr).is_ok() {
            RECT { left: co.x, top: co.y, right: co.x + cr.right, bottom: co.y + cr.bottom }
        } else {
            RECT { left: fb.left, top: fb.top, right: fb.left, bottom: fb.top } // sem área do app: só o topo conta
        };
        match decide_maximized_action(sem_titulo, cliente, fb, wa, mi.rcMonitor, borda) {
            MaxAction::Ignore => return,
            MaxAction::ClearClip => {
                tira_recorte(h);
                return;
            }
            MaxAction::ClipToWorkArea => {
                // o Chromium ignora o SetWindowPos numa maximizada: em vez de mover, recorta a janela na área de trabalho (a faixa
                // de fora deixa de ser desenhada; o conteúdo continua igual)
                let rel = RECT { left: (wa.left - wr.left).max(0), top: (wa.top - wr.top).max(0), right: (wa.right - wr.left).min(wr.right - wr.left), bottom: (wa.bottom - wr.top).min(wr.bottom - wr.top) };
                let mut l = RECORTADAS.lock().unwrap();
                if l.iter().any(|(x, r)| *x == k && *r == rel) {
                    return;
                }
                let nossa = l.iter().any(|(x, _)| *x == k);
                let mut bx = RECT::default();
                if !nossa && GetWindowRgnBox(h, &mut bx).0 != 0 {
                    return; // a janela já tem uma região do próprio app
                }
                if l.len() > 64 {
                    l.clear();
                }
                l.retain(|(x, _)| *x != k);
                l.push((k, rel));
                drop(l);
                let _ = SetWindowRgn(h, CreateRectRgn(rel.left, rel.top, rel.right, rel.bottom), true);
                log!("limites: maximizada '{}' pintava fora da área de trabalho: recortada nela", shell::class_name(h));
                return;
            }
            MaxAction::MoveToWorkArea => {
                tira_recorte(h);
            }
        }
        if st.feitas.len() > 64 {
            st.feitas.clear();
        }
        if st.antes.len() > 64 {
            st.antes.clear();
        }
        let now = GetTickCount();
        let a = st.antes.entry(k).or_insert((RECT::default(), 0, 0));
        let (dl, dt, dr, db) = (fb.left - wr.left, fb.top - wr.top, wr.right - fb.right, wr.bottom - fb.bottom);
        match decide_max_retry(a.1, a.0 == wr, now.wrapping_sub(a.2), sem_titulo) {
            MaxRetry::Wait => return,
            MaxRetry::GiveUp => {
                st.feitas.push(k);
                log!("limites: maximizada '{}' fica onde o programa quer (insistiu)", shell::class_name(h));
                return;
            }
            MaxRetry::ReapplyWorkArea => {
                *a = (wr, a.1 + 1, now);
                let _ = PostMessageW(h, WM_SETTINGCHANGE, WPARAM(SPI_SETWORKAREA.0 as usize), LPARAM(0));
                let _ = SetWindowPos(h, None, wa.left - dl, wa.top - dt, (wa.right - wa.left) + dl + dr, (wa.bottom - wa.top) + dt + db, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_FRAMECHANGED | SWP_ASYNCWINDOWPOS);
                log!("limites: maximizada '{}' não moveu; reaplicando área de trabalho", shell::class_name(h));
            }
            MaxRetry::SetPos => {
                *a = (wr, a.1 + 1, now);
                let _ = SetWindowPos(h, None, wa.left - dl, wa.top - dt, (wa.right - wa.left) + dl + dr, (wa.bottom - wa.top) + dt + db, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
                log!("limites: maximizada '{}' por cima da barra/do Dock: volta para a área de trabalho", shell::class_name(h));
            }
        }
    }
}
