//! macOS-style mouse button shortcuts (Middle / X1 / X2) and optional smooth inertial
//! wheel scrolling in legacy Win32 windows.

#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::ScreenToClient;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{apps, jogo, launchpad, log, mesa, missioncontrol, shell};

const WM_MOUSE_ACT: u32 = WM_APP + 196;
const WM_MOUSE_WHEEL: u32 = WM_APP + 197;
const T_WHEEL_SMOOTH: usize = 0x4757;

#[derive(Default)]
pub struct WheelAccumulator {
    pub pending: f32,
}

impl WheelAccumulator {
    pub fn push(&mut self, delta: i32) {
        self.pending += delta as f32;
    }

    pub fn take_step(&mut self) -> i32 {
        if self.pending.abs() < 1.0 {
            self.pending = 0.0;
            return 0;
        }
        let step = (self.pending * 0.32).round() as i32;
        let step = if step == 0 {
            if self.pending > 0.0 { 1 } else { -1 }
        } else {
            step
        };
        self.pending -= step as f32;
        if self.pending.abs() < 0.5 {
            self.pending = 0.0;
        }
        step
    }
}

static WND: AtomicIsize = AtomicIsize::new(0);
static HOOK: AtomicIsize = AtomicIsize::new(0);
static HOOK_TID: AtomicU32 = AtomicU32::new(0);
static HOOK_WANT: AtomicBool = AtomicBool::new(false);
static HOOK_STARTING: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static WHEEL_SMOOTH_ON: AtomicBool = AtomicBool::new(false);
/// dock_meio_fecha: o botão do meio no ícone do Dock fecha o app
static DOCK_QUIT: AtomicBool = AtomicBool::new(false);
/// a janela do Dock em que desceu um botão do meio que o Windows não entregaria (ver `repassa_meio`)
static MEIO_EM: AtomicIsize = AtomicIsize::new(0);
/// o wParam do WM_MBUTTONUP repassado por `repassa_meio`
pub const MEIO_REPASSADO: usize = 0x4D45_494F;
static MOUSE_ACT_MEIO: AtomicU32 = AtomicU32::new(0);
static MOUSE_ACT_X1: AtomicU32 = AtomicU32::new(0);
static MOUSE_ACT_X2: AtomicU32 = AtomicU32::new(0);
static EAT_MASK: AtomicU32 = AtomicU32::new(0);

static WHEEL_ACC: Mutex<WheelAccumulator> = Mutex::new(WheelAccumulator { pending: 0.0 });

fn act_code(s: &str) -> u32 {
    match s.trim() {
        "mission" => 1,
        "janelas" => 2,
        "mesa" => 3,
        "launchpad" => 4,
        _ => 0,
    }
}

fn run_action(code: u32) {
    match code {
        1 => missioncontrol::toggle(),
        2 => missioncontrol::toggle_front_app(),
        3 => mesa::win_key('D' as u16),
        4 => launchpad::toggle(),
        _ => {}
    }
}

fn is_modern_scroll_window(pt: POINT) -> bool {
    unsafe {
        let h = WindowFromPoint(pt);
        if h.0.is_null() {
            return true;
        }
        let root = GetAncestor(h, GA_ROOT);
        let cls_h = shell::class_name(h);
        let cls_r = shell::class_name(root);
        for c in [&cls_h, &cls_r] {
            if c.starts_with("Shell")
                || c.starts_with("WacOS")
                || c.starts_with("Chrome_WidgetWin")
                || c == "MozillaWindowClass"
                || c == "ApplicationFrameWindow"
                || c == "Windows.UI.Core.CoreWindow"
            {
                return true;
            }
        }
        false
    }
}

/// Com o Shell como administrador, o Windows não entrega às janelas dele o clique que um programa sem administrador
/// injeta (o Logi Options+ manda assim o botão do meio). O gancho ainda o vê, marcado com LLMHF_LOWER_IL_INJECTED.
fn bloqueado_pelo_windows(flags: u32, msg: u32) -> bool {
    flags & LLMHF_LOWER_IL_INJECTED != 0 && matches!(msg, WM_MBUTTONDOWN | WM_MBUTTONUP)
}

/// repassa esse clique ao Dock, só com "Fechar o app com o botão do meio" ligado. true = tratado aqui
unsafe fn repassa_meio(msg: u32, pt: POINT) -> bool {
    let h = WindowFromPoint(pt);
    let no_dock = DOCK_QUIT.load(Ordering::Relaxed) && !h.0.is_null() && shell::class_name(h) == "ShellDock";
    if msg == WM_MBUTTONDOWN {
        MEIO_EM.store(if no_dock { h.0 as isize } else { 0 }, Ordering::Relaxed);
        return no_dock;
    }
    if MEIO_EM.swap(0, Ordering::Relaxed) != h.0 as isize || !no_dock {
        return false;
    }
    let mut p = pt;
    let _ = ScreenToClient(h, &mut p);
    let _ = PostMessageW(h, WM_MBUTTONUP, WPARAM(MEIO_REPASSADO), LPARAM(((p.y as u16 as u32) << 16 | p.x as u16 as u32) as isize));
    true
}

unsafe extern "system" fn mouse_hook(code: i32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let hk = HHOOK(HOOK.load(Ordering::Relaxed) as *mut _);
    if code != HC_ACTION as i32 || PAUSED.load(Ordering::Relaxed) {
        return CallNextHookEx(hk, code, w_, l);
    }
    let ms = &*(l.0 as *const MSLLHOOKSTRUCT);
    if bloqueado_pelo_windows(ms.flags, w_.0 as u32) && repassa_meio(w_.0 as u32, ms.pt) {
        return LRESULT(1);
    }
    if (ms.flags & LLMHF_INJECTED) != 0 || ms.dwExtraInfo == shell::KEY_MARK {
        return CallNextHookEx(hk, code, w_, l);
    }
    if jogo::ativo() || jogo::na_frente() {
        return CallNextHookEx(hk, code, w_, l);
    }
    let msg = w_.0 as u32;
    let wnd = HWND(WND.load(Ordering::Relaxed) as *mut _);

    match msg {
        WM_MBUTTONDOWN => {
            let act = MOUSE_ACT_MEIO.load(Ordering::Relaxed);
            if act != 0 && !wnd.0.is_null() {
                EAT_MASK.fetch_or(1, Ordering::Relaxed);
                let _ = PostMessageW(wnd, WM_MOUSE_ACT, WPARAM(act as usize), LPARAM(0));
                return LRESULT(1);
            }
        }
        WM_MBUTTONUP => {
            if (EAT_MASK.fetch_and(!1, Ordering::Relaxed) & 1) != 0 {
                return LRESULT(1);
            }
        }
        WM_XBUTTONDOWN => {
            let btn = (ms.mouseData >> 16) as u16;
            let (act, bit) = if btn == 1 {
                (MOUSE_ACT_X1.load(Ordering::Relaxed), 2u32)
            } else if btn == 2 {
                (MOUSE_ACT_X2.load(Ordering::Relaxed), 4u32)
            } else {
                (0, 0)
            };
            if act != 0 && !wnd.0.is_null() {
                EAT_MASK.fetch_or(bit, Ordering::Relaxed);
                let _ = PostMessageW(wnd, WM_MOUSE_ACT, WPARAM(act as usize), LPARAM(0));
                return LRESULT(1);
            }
        }
        WM_XBUTTONUP => {
            let btn = (ms.mouseData >> 16) as u16;
            let bit = if btn == 1 { 2u32 } else if btn == 2 { 4u32 } else { 0 };
            if bit != 0 && (EAT_MASK.fetch_and(!bit, Ordering::Relaxed) & bit) != 0 {
                return LRESULT(1);
            }
        }
        WM_MOUSEWHEEL if WHEEL_SMOOTH_ON.load(Ordering::Relaxed) => {
            if !is_modern_scroll_window(ms.pt) && !wnd.0.is_null() {
                let delta = (ms.mouseData >> 16) as i16 as isize;
                if PostMessageW(wnd, WM_MOUSE_WHEEL, WPARAM(delta as usize), LPARAM(0)).is_ok() {
                    return LRESULT(1);
                }
            }
        }
        _ => {}
    }

    CallNextHookEx(hk, code, w_, l)
}

fn ensure_hook(need: bool) {
    HOOK_WANT.store(need, Ordering::Release);
    let running = HOOK_TID.load(Ordering::Acquire) != 0;
    if need && !running && HOOK_STARTING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
        std::thread::spawn(|| unsafe {
            let tid = comum::windows::Win32::System::Threading::GetCurrentThreadId();
            HOOK_TID.store(tid, Ordering::Release);
            HOOK_STARTING.store(false, Ordering::Release);
            shell::thread_de_gancho();
            let hmod = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
            loop {
                if !HOOK_WANT.load(Ordering::Acquire) {
                    break;
                }
                let hk = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), hmod, 0).unwrap_or_default();
                HOOK.store(hk.0 as isize, Ordering::Release);
                let mut msg = MSG::default();
                while HOOK_WANT.load(Ordering::Acquire) && GetMessageW(&mut msg, None, 0, 0).as_bool() {}
                let old = HHOOK(HOOK.swap(0, Ordering::AcqRel) as *mut _);
                if !old.is_invalid() {
                    let _ = UnhookWindowsHookEx(old);
                }
                if !HOOK_WANT.load(Ordering::Acquire) {
                    break;
                }
            }
            HOOK_TID.store(0, Ordering::Release);
        });
    } else if !need && running {
        let tid = HOOK_TID.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_MOUSE_ACT => {
            run_action(w_.0 as u32);
            LRESULT(0)
        }
        WM_MOUSE_WHEEL => {
            let delta = w_.0 as isize as i32;
            let mut acc = WHEEL_ACC.lock().unwrap();
            // restarting the running timer on every notch postpones the scroll until the wheel stops
            if acc.pending == 0.0 && SetTimer(h, T_WHEEL_SMOOTH, 8, None) == 0 {
                drop(acc);
                inject_wheel(delta);
            } else {
                acc.push(delta);
            }
            LRESULT(0)
        }
        WM_TIMER if w_.0 == T_WHEEL_SMOOTH => {
            let step = WHEEL_ACC.lock().unwrap().take_step();
            if step == 0 {
                let _ = KillTimer(h, T_WHEEL_SMOOTH);
            } else {
                inject_wheel(step);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}

unsafe fn inject_wheel(step: i32) {
    let inp = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                mouseData: step as u32,
                dwFlags: MOUSEEVENTF_WHEEL,
                dwExtraInfo: shell::KEY_MARK,
                ..Default::default()
            },
        },
    };
    let _ = SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
}

pub fn reload() {
    let m_meio = act_code(&shell::setting("mouse_botao_meio", "nada"));
    let m_x1 = act_code(&shell::setting("mouse_botao_x1", "nada"));
    let m_x2 = act_code(&shell::setting("mouse_botao_x2", "nada"));
    let smooth = shell::setting("rolagem_suave_win32", "0") == "1";

    MOUSE_ACT_MEIO.store(m_meio, Ordering::Relaxed);
    MOUSE_ACT_X1.store(m_x1, Ordering::Relaxed);
    MOUSE_ACT_X2.store(m_x2, Ordering::Relaxed);
    WHEEL_SMOOTH_ON.store(smooth, Ordering::Relaxed);

    let quit = shell::setting("dock_meio_fecha", "0") == "1";
    DOCK_QUIT.store(quit, Ordering::Relaxed);

    ensure_hook(m_meio != 0 || m_x1 != 0 || m_x2 != 0 || smooth || (quit && crate::principal::esta_elevado()));
}

pub fn pausar(on: bool) {
    PAUSED.store(on, Ordering::Relaxed);
}

pub fn start(hi: HINSTANCE) {
    if WND.load(Ordering::Relaxed) != 0 {
        reload();
        return;
    }
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: hi,
            lpszClassName: w!("ShellMouseAtalhos"),
            ..Default::default()
        });
        let wnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("ShellMouseAtalhos"),
            w!(""),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            hi,
            None,
        )
        .unwrap_or_default();
        if !wnd.0.is_null() {
            WND.store(wnd.0 as isize, Ordering::Relaxed);
            apps::ours().push(wnd);
        }
    }
    reload();
    log!("mouse_atalhos: pronto (smooth_wheel={})", WHEEL_SMOOTH_ON.load(Ordering::Relaxed));
}

pub fn stop() {
    ensure_hook(false);
    let wnd = HWND(WND.swap(0, Ordering::Relaxed) as *mut _);
    if !wnd.0.is_null() {
        unsafe {
            let _ = DestroyWindow(wnd);
        }
    }
}

#[cfg(test)]
mod mouse_atalhos_tests {
    use super::*;

    #[test]
    fn smooth_wheel_accumulator_conserves_exact_delta() {
        let mut acc = WheelAccumulator::default();
        acc.push(120);
        acc.push(120);
        let mut sum = 0;
        for _ in 0..40 {
            let s = acc.take_step();
            if s == 0 {
                break;
            }
            sum += s;
        }
        assert_eq!(sum, 240);
    }

    /// só o botão do meio que o Windows barraria (de um programa sem administrador); o do mouse chega sozinho à janela
    #[test]
    fn so_repassa_o_clique_barrado() {
        assert!(bloqueado_pelo_windows(LLMHF_LOWER_IL_INJECTED | LLMHF_INJECTED, WM_MBUTTONUP));
        assert!(bloqueado_pelo_windows(LLMHF_LOWER_IL_INJECTED | LLMHF_INJECTED, WM_MBUTTONDOWN));
        assert!(!bloqueado_pelo_windows(LLMHF_INJECTED, WM_MBUTTONUP));
        assert!(!bloqueado_pelo_windows(0, WM_MBUTTONUP));
        assert!(!bloqueado_pelo_windows(LLMHF_LOWER_IL_INJECTED | LLMHF_INJECTED, WM_LBUTTONUP));
    }
}
