//! jogo.cpp: Modo Jogo (como o Game Mode do macOS): um jogo na frente desliga o que mais pesa (vidro real, Raw Input do
//! "sacudir para localizar", gancho global do mouse, Cantos Ativos, os avisos de posição) e põe o Shell em prioridade
//! abaixo do normal e no EcoQoS; tudo volta quando o jogo fecha. Jogo = jogos.txt, motor (classe da janela), pasta de
//! loja ou Direct3D em tela cheia. Também é o dono do gancho único de EVENT_OBJECT_LOCATIONCHANGE: quem pede recebe só
//! os avisos de janela (o cursor e as barras de rolagem ficam de fora), e ele sai no modo jogo.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::revelar;
use crate::ponteiro;
use crate::{apps, backdrop, cantos, log, menubar, mesa, shell};

/// lido também por outras threads (índice)
static ON: AtomicBool = AtomicBool::new(false);
/// o jogo está na frente (o vidro real só sai enquanto ele estiver, issue #160)
static FRENTE: AtomicBool = AtomicBool::new(false);
/// The keyboard hook reads the game session without accessing Shell thread state.
static GAME_PID: AtomicU32 = AtomicU32::new(0);
static FULLSCREEN_WINDOW: AtomicIsize = AtomicIsize::new(0);
static EXCLUSIVE_WINDOW: AtomicIsize = AtomicIsize::new(0);
type PosFn = unsafe extern "system" fn(HWINEVENTHOOK, u32, HWND, i32, i32, u32, u32);
struct S {
    enabled: bool,
    gone: i32,
    name: String,
    extra: Vec<String>,
    ganchos: Vec<(PosFn, u32)>,
    posicao: HWINEVENTHOOK,
    posicao_flags: u32,
    ticks: u32,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { enabled: true, gone: 0, name: String::new(), extra: Vec::new(), ganchos: Vec::new(), posicao: HWINEVENTHOOK::default(), posicao_flags: 0, ticks: 0 })
}
static AVISOS: AtomicU32 = AtomicU32::new(0);
static DE_JANELA: AtomicU32 = AtomicU32::new(0);

/// motores e bibliotecas de jogos (classe da janela principal)
const CLASSES: &[&str] = &["UnrealWindow", "UnityWndClass", "SDL_app", "GLFW30", "Valve001", "CryENGINE", "RiotWindowClass", "LWJGL", "SFML_Window", "OgreD3D11Wnd", "TankWindowClass"];
/// pastas de jogos das lojas
const PATHS: &[&str] = &["\\steamapps\\common\\", "\\epic games\\", "\\riot games\\", "\\xboxgames\\", "\\ea games\\", "\\electronic arts\\", "\\ubisoft game launcher\\games\\", "\\gog galaxy\\games\\", "\\rockstar games\\", "\\call of duty\\", "\\overwatch\\"];
/// o que fica em tela cheia e não é jogo (vídeo, apresentação, navegador, os launchers: o Riot Client abre no login)
const NOT_GAMES: &[&str] = &[
    "chrome.exe", "msedge.exe", "firefox.exe", "opera.exe", "brave.exe", "vivaldi.exe", "vlc.exe", "mpc-hc64.exe", "mpc-be64.exe", "mpv.exe", "potplayermini64.exe", "powerpnt.exe", "obs64.exe", "steam.exe", "steamwebhelper.exe",
    "epicgameslauncher.exe", "explorer.exe", "applicationframehost.exe", "riot client.exe", "riotclientux.exe", "riotclientuxrender.exe", "riotclientservices.exe", "eadesktop.exe", "ealauncher.exe", "upc.exe", "ubisoftconnect.exe",
    "leagueclient.exe", "leagueclientux.exe", "leagueclientuxrender.exe",
    "battle.net.exe", "galaxyclient.exe", "rockstarlauncher.exe", "epicwebhelper.exe", "hoyoplay.exe",
    // MyDockFinder também é distribuído pelo Steam. Suas janelas e o Launchpad são parte da mesa.
    "dock_64.exe", "mydock.exe", "dockmod.exe", "dockmod64.exe",
    // o Wallpaper Engine fica em steamapps\common, mas é app de papel de parede: com a janela dele na frente o modo jogo
    // ligava e o vidro real ficava fosco (PR #262)
    "wallpaperui.exe", "wallpaper32.exe", "wallpaper64.exe", "webwallpaper32.exe", "webwallpaper64.exe",
];
fn load_extra() {
    let st = s();
    st.extra.clear();
    let f = menubar::known_folder(&FOLDERID_RoamingAppData) + "\\Shell\\jogos.txt";
    let Ok(b) = std::fs::read(f) else { return };
    let t = String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)).into_owned();
    st.extra = t.lines().map(|l| l.trim_end().to_lowercase()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
}
fn covers_monitor(h: HWND) -> bool {
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = RECT::default();
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() || GetWindowRect(h, &mut r).is_err() {
            return false;
        }
        let m = mi.rcMonitor;
        r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
    }
}
/// a janela da frente é de um jogo? (e por quê, para o log). Só lê o nome do .exe (anti-cheat)
fn is_game(fg: HWND, pid: u32) -> Option<(String, &'static str)> {
    if fg.0.is_null() || pid == 0 || pid == unsafe { GetCurrentProcessId() } || apps::is_shell_window(fg) {
        return None;
    }
    let cls = shell::class_name(fg);
    if mesa::is_desk_class(&cls) {
        return None;
    }
    let path = apps::exe_of_pid(pid).to_lowercase();
    let exe = path.rsplit('\\').next().unwrap_or("").to_string();
    if exe.is_empty() || exe.contains("wacos") || NOT_GAMES.contains(&exe.as_str()) {
        return None;
    }
    if s().extra.iter().any(|e| exe == *e || path.contains(e.as_str())) {
        return Some((exe, "jogos.txt"));
    }
    // o Roblox não fica em pasta de loja e a classe da janela dele (WINDOWSCLIENT) é genérica: vai pelo .exe
    if exe == "robloxplayerbeta.exe" {
        return Some((exe, "Roblox"));
    }
    if CLASSES.contains(&cls.as_str()) {
        return Some((exe, "motor de jogo"));
    }
    if PATHS.iter().any(|p| path.contains(p)) {
        return Some((exe, "pasta de jogos"));
    }
    // Direct3D em tela cheia exclusiva (o Windows sabe): jogo
    if unsafe { SHQueryUserNotificationState() }.is_ok_and(|q| q == QUNS_RUNNING_D3D_FULL_SCREEN) && covers_monitor(fg) {
        return Some((exe, "Direct3D em tela cheia"));
    }
    None
}
fn has_window(pid: u32) -> bool {
    let mut c = (pid, false);
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let c = &mut *(l.0 as *mut (u32, bool));
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p == c.0 && IsWindowVisible(h).as_bool() && janela_de_verdade(h) {
            c.1 = true;
            return FALSE;
        }
        TRUE
    }
    // issue #316: um jogo na bandeja (Tauri/Tao) deixa uma janela auxiliar de 15x15 visível ("Tao Thread Event
    // Target"); contada como janela do jogo, o modo jogo ficava ligado por horas (sombras paradas, clique no papel de
    // parede sem efeito). Só conta janela de app: sem WS_EX_TOOLWINDOW, não minúscula e não escondida (cloaked).
    unsafe fn janela_de_verdade(h: HWND) -> bool {
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 {
            return false;
        }
        if IsIconic(h).as_bool() {
            return true; // o jogo minimizado continua aberto (o retângulo dele é o ícone, 160x28)
        }
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() || r.right - r.left < 64 || r.bottom - r.top < 64 {
            return false;
        }
        let mut cloak = 0u32;
        let _ = comum::windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, comum::windows::Win32::Graphics::Dwm::DWMWA_CLOAKED, &mut cloak as *mut u32 as *mut _, 4);
        cloak == 0
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut c as *mut _ as isize));
    }
    c.1
}
/// o gancho único de posição: joga fora na hora o que não é janela e repassa o resto a cada um que pediu
unsafe extern "system" fn posicao(hk: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, tid: u32, t: u32) {
    AVISOS.fetch_add(1, Ordering::Relaxed);
    if obj != OBJID_WINDOW.0 || h.0.is_null() {
        return; // cursor, cursor de texto, barras de rolagem: ninguém usa
    }
    DE_JANELA.fetch_add(1, Ordering::Relaxed);
    let st = s();
    let mut proprio: Option<bool> = None;
    let lista = st.ganchos.clone(); // quem é chamado pode soltar o próprio gancho
    for (f, flags) in lista {
        if flags & WINEVENT_SKIPOWNPROCESS != 0 && st.posicao_flags & WINEVENT_SKIPOWNPROCESS == 0 {
            let eu = *proprio.get_or_insert_with(|| {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                pid == GetCurrentProcessId()
            });
            if eu {
                continue; // este não quer as do Shell
            }
        }
        f(hk, ev, h, obj, child, tid, t);
    }
}
/// Games can regain focus before restoring their fullscreen bounds. Hide the Dock and menu bar when those bounds return.
unsafe extern "system" fn on_game_location(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 && child == CHILDID_SELF as i32 && !h.0.is_null() && h == GetForegroundWindow() {
        remember_fullscreen_window(h, false);
        crate::principal::check_fullscreen();
    }
}

fn ganchos(on: bool) {
    let st = s();
    unsafe {
        if !st.posicao.is_invalid() {
            let _ = UnhookWinEvent(st.posicao);
            st.posicao = HWINEVENTHOOK::default();
        }
        if shell::foto() {
            return;
        }
        if !on {
            let pid = GAME_PID.load(Ordering::Relaxed);
            if pid != 0 {
                st.posicao = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_game_location), pid, 0, WINEVENT_OUTOFCONTEXT);
            }
            return;
        }
        if st.ganchos.is_empty() {
            return;
        }
        // todos dispensam as janelas do próprio Shell (o normal): o Windows já filtra
        let todos = st.ganchos.iter().all(|g| g.1 & WINEVENT_SKIPOWNPROCESS != 0);
        st.posicao_flags = WINEVENT_OUTOFCONTEXT | if todos { WINEVENT_SKIPOWNPROCESS } else { 0 };
        st.posicao = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(posicao), 0, 0, st.posicao_flags);
    }
}
fn eco(on: bool) {
    // o timer fica sempre no controle do Shell (issue #463, memoria::protege_shell): sair do jogo não o devolve ao Windows
    unsafe {
        // a thread da interface (quem chama) fica na prioridade normal mesmo com o Shell abaixo dela: com outro programa
        // usando todos os núcleos, ela não rodava, a interface parava e em 20 s o vigia reiniciava o Shell. As outras
        // threads continuam abaixo do jogo
        let _ = SetThreadPriority(GetCurrentThread(), if on { THREAD_PRIORITY_HIGHEST } else { THREAD_PRIORITY_NORMAL });
        let _ = SetPriorityClass(GetCurrentProcess(), if on { BELOW_NORMAL_PRIORITY_CLASS } else { ABOVE_NORMAL_PRIORITY_CLASS });
        let s_ = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 } };
        let _ = SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &s_ as *const _ as *const _, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32);
    }
}
fn apply(on: bool) {
    let st = s();
    ON.store(on, Ordering::Relaxed);
    FRENTE.store(on, Ordering::Relaxed);
    if on {
        log!("modo jogo: ligado ({}, pid {})", st.name, GAME_PID.load(Ordering::Relaxed));
    } else {
        log!("modo jogo: desligado ({} fechou)", st.name);
    }
    backdrop::reload(); // vidro real fora (o backdrop confere jogo::ativo)
    ponteiro::pausar(on); // sem Raw Input do mouse
    revelar::pausar(on); // sem gancho global do mouse
    cantos::pausar(on); // sem ler o ponteiro 20x/s
    crate::gestos::pausar(on);
    crate::mouse_atalhos::pausar(on);
    ganchos(!on); // During Game Mode, listen only for location changes from the game process.
    eco(on);
    if on {
        // Fortnite, 07/12/2026: com a placa de vídeo cheia (8 GB) o jogo jogava texturas na RAM e travava (HITCHHUNTER:
        // "Hitch in GPU" de 300 ms). O Shell guardava ~1 GB de vídeo e o Whisper da escuta do nome mais 1 GB: o jogo
        // fica com a placa (a escuta do nome pausa no modo jogo e volta sozinha depois)
        crate::aviso_jogo::mostrar(unsafe { GetForegroundWindow() });
        crate::pilhas::release_hidden_thumbnails();
        crate::ui::gpu_soltar_escondidas_agora();
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(800)); // a escuta do nome sai antes (vê o modo jogo)
            crate::voz::whisper_fecha_jogo();
        });
    } else {
        FULLSCREEN_WINDOW.store(0, Ordering::Relaxed);
        EXCLUSIVE_WINDOW.store(0, Ordering::Relaxed);
        GAME_PID.store(0, Ordering::Relaxed);
        crate::aviso_jogo::sumir();
        crate::principal::apply_work_area();
        mesa::depois_do_jogo(); // a troca de tela que ficou para depois
        mesa::atualizar_area_explorador();
    }
}
fn check(fg: HWND, periodic: bool) {
    let st = s();
    if !st.enabled {
        return;
    }
    if ativo() {
        // issue #160: com o jogo aberto mas outro app (ou a mesa) na frente, o vidro real volta; o vidro comum ficava
        // cinza no Dock e nos widgets com a mesa do WacOS no lugar da do Windows
        let pid = GAME_PID.load(Ordering::Relaxed);
        let frente = window_pid(fg) == pid;
        if frente {
            remember_fullscreen_window(fg, periodic);
        }
        if frente != FRENTE.load(Ordering::Relaxed) {
            FRENTE.store(frente, Ordering::Relaxed);
            backdrop::reload();
            // os avisos de posição só ficam desligados com o jogo na frente: com ele aberto atrás, as outras janelas
            // arrastadas deixavam a sombra (e o resto que segue a posição) no lugar antigo, como uma moldura fantasma
            ganchos(!frente);
            // a prioridade baixa e o EcoQoS seguem o vidro real: com o jogo atrás o vidro volta e captura a janela dele
            // (Moonlight, um stream que muda a cada quadro); no EcoQoS a interface ficava 15 s sem responder e o vigia
            // da mesa reiniciava o Shell
            eco(frente);
            if !frente {
                crate::sombras::refresca();
            }
        }
        if has_window(pid) {
            st.gone = 0;
            return;
        }
        st.gone += 1;
        if st.gone < 2 {
            return; // ~4 s sem janela nenhuma: o jogo fechou
        }
        apply(false);
        st.gone = 0;
        return;
    }
    let pid = window_pid(fg);
    let Some((exe, why)) = is_game(fg, pid) else { return };
    GAME_PID.store(pid, Ordering::Relaxed);
    remember_fullscreen_window(fg, false);
    st.name = exe;
    st.gone = 0;
    log!("modo jogo: {} detectado ({why})", st.name);
    apply(true);
}
unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
    check(GetForegroundWindow(), true);
    let st = s();
    st.ticks += 1;
    let av = AVISOS.load(Ordering::Relaxed);
    if st.ticks % 30 == 0 && av != 0 {
        // a cada minuto (diagnóstico de CPU): quantos avisos de posição chegaram
        log!("posição: {av} avisos em 60 s, {} de janela repassados a {}", DE_JANELA.load(Ordering::Relaxed), st.ganchos.len());
        AVISOS.store(0, Ordering::Relaxed);
        DE_JANELA.store(0, Ordering::Relaxed);
    }
}
pub fn start() {
    reload();
    if !shell::foto() {
        unsafe { SetTimer(None, 0, 2000, Some(tick)) };
    }
}
pub fn reload() {
    let st = s();
    let was = st.enabled;
    st.enabled = shell::setting("modo_jogo", "1") != "0";
    load_extra();
    if was && !st.enabled && ativo() {
        apply(false);
    }
}
pub fn foreground(h: HWND) {
    check(h, false);
}
/// no lugar de SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE...): o mesmo gancho, que sai durante o modo jogo
pub fn gancho_posicao(f: PosFn, flags: u32) {
    s().ganchos.push((f, flags));
    ganchos(!ativo());
}
pub fn soltar_posicao(f: PosFn) {
    let st = s();
    if let Some(i) = st.ganchos.iter().position(|g| g.0 as usize == f as usize) {
        st.ganchos.remove(i);
        ganchos(!ativo());
    }
}
pub fn ativo() -> bool {
    ON.load(Ordering::Relaxed)
}
/// jogo aberto E na frente: só então o vidro real sai (issue #160)
pub fn vidro_pausado() -> bool {
    ON.load(Ordering::Relaxed) && FRENTE.load(Ordering::Relaxed)
}
fn window_pid(h: HWND) -> u32 {
    let mut pid = 0;
    if !h.0.is_null() {
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    }
    pid
}

fn remember_fullscreen_window(h: HWND, periodic: bool) {
    let root = unsafe { GetAncestor(h, GA_ROOT) };
    let h = if root.0.is_null() { h } else { root };
    let handle = h.0 as isize;
    if crate::principal::is_fullscreen(h) {
        FULLSCREEN_WINDOW.store(handle, Ordering::Relaxed);
        if let Ok(state) = unsafe { SHQueryUserNotificationState() } {
            if state == QUNS_RUNNING_D3D_FULL_SCREEN {
                EXCLUSIVE_WINDOW.store(handle, Ordering::Relaxed);
            } else if periodic {
                let _ = EXCLUSIVE_WINDOW.compare_exchange(handle, 0, Ordering::Relaxed, Ordering::Relaxed);
            }
        }
    } else if periodic && unsafe { IsIconic(h).as_bool() } {
        // minimizado não está em tela cheia exclusiva: o Alt+Tab seguinte é do nosso seletor (antes ficava marcado e o
        // Alt+Tab alternava: um do WacOS, que minimizava o jogo, e o seguinte do Windows, que o trazia de volta)
        let _ = EXCLUSIVE_WINDOW.compare_exchange(handle, 0, Ordering::Relaxed, Ordering::Relaxed);
    } else if periodic {
        // Some games take time to restore their fullscreen bounds after Alt+Tab.
        let _ = FULLSCREEN_WINDOW.compare_exchange(handle, 0, Ordering::Relaxed, Ordering::Relaxed);
        let _ = EXCLUSIVE_WINDOW.compare_exchange(handle, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

fn last_fullscreen_window(pid: u32) -> Option<HWND> {
    let h = HWND(FULLSCREEN_WINDOW.load(Ordering::Relaxed) as *mut _);
    (pid != 0 && window_pid(h) == pid).then_some(h)
}

/// Prefer the fullscreen game over a launcher or panel that shares its app icon.
pub fn fullscreen_window_to_activate(windows: impl IntoIterator<Item = HWND>) -> Option<HWND> {
    let h = last_fullscreen_window(GAME_PID.load(Ordering::Relaxed))?;
    windows.into_iter().find(|&window| window == h)
}

fn fullscreen_window_on_monitor(pid: u32, monitor: HMONITOR) -> Option<HWND> {
    let mut search = (pid, monitor, None);
    unsafe extern "system" fn find_window(h: HWND, l: LPARAM) -> BOOL {
        let (pid, monitor, found) = &mut *(l.0 as *mut (u32, HMONITOR, Option<HWND>));
        if window_pid(h) == *pid
            && MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) == *monitor
            && crate::principal::is_fullscreen(h)
        {
            *found = Some(h);
            return FALSE;
        }
        TRUE
    }
    unsafe { let _ = EnumWindows(Some(find_window), LPARAM(&mut search as *mut _ as isize)); }
    search.2
}

/// Minimize the game on the destination monitor without giving focus to another window.
pub fn minimizar_para(alvo: HWND) {
    let pid = GAME_PID.load(Ordering::Relaxed);
    let target_pid = window_pid(alvo);
    if pid == 0 || target_pid == 0 || target_pid == pid {
        return;
    }
    let monitor = unsafe { MonitorFromWindow(alvo, MONITOR_DEFAULTTONEAREST) };
    let Some(game) = fullscreen_window_on_monitor(pid, monitor) else { return };
    // Tela cheia exclusiva (ou "sempre em cima") não larga a tela só com outro app ativado: minimiza, como sempre. O sem
    // borda comum fica: a outra janela o cobre, como no Alt+Tab do Windows. Minimizar fazia o jogo refazer a tela na volta
    // (às vezes do tamanho errado, ou sem voltar)
    let em_cima = unsafe { GetWindowLongW(game, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
    if !em_cima && EXCLUSIVE_WINDOW.load(Ordering::Relaxed) != game.0 as isize {
        return;
    }
    if unsafe { ShowWindowAsync(game, SW_SHOWMINNOACTIVE).as_bool() } {
        FULLSCREEN_WINDOW.store(game.0 as isize, Ordering::Relaxed);
        log!("game mode: requested minimizing {} to switch apps", s().name);
    }
}

/// a janela é do jogo do modo jogo
pub fn e_do_jogo(h: HWND) -> bool {
    let pid = GAME_PID.load(Ordering::Relaxed);
    pid != 0 && window_pid(h) == pid
}

pub fn na_frente() -> bool {
    let pid = GAME_PID.load(Ordering::Relaxed);
    pid != 0 && window_pid(unsafe { GetForegroundWindow() }) == pid
}

/// Let Windows handle both directions of an exclusive fullscreen switch.
pub fn use_windows_switcher(prefer_mac_for_games: bool) -> bool {
    let pid = GAME_PID.load(Ordering::Relaxed);
    let fullscreen = last_fullscreen_window(pid);
    if prefer_mac_for_games {
        // só o jogo em tela cheia exclusiva NA FRENTE (e não minimizado) fica com o Windows, que sabe tirá-lo da tela;
        // com ele atrás ou minimizado, o seletor do Mac (o activate traz o jogo de volta como qualquer janela)
        return fullscreen.is_some_and(|h| {
            h.0 as isize == EXCLUSIVE_WINDOW.load(Ordering::Relaxed) && unsafe { !IsIconic(h).as_bool() } && window_pid(unsafe { GetForegroundWindow() }) == pid
        });
    }
    pid != 0 && (window_pid(unsafe { GetForegroundWindow() }) == pid || fullscreen.is_some())
}

#[cfg(test)]
mod switching_tests {
    use super::*;
    use comum::windows::core::w;

    /// base 6 (abaixo do normal) + 2 = 8, a mesma de uma thread normal
    #[test]
    fn game_mode_keeps_the_interface_thread_at_normal_priority() {
        let agora = || unsafe { (GetPriorityClass(GetCurrentProcess()), GetThreadPriority(GetCurrentThread())) };
        eco(true);
        let jogo = agora();
        eco(false);
        let mesa = agora();
        unsafe {
            let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
        }
        assert_eq!(jogo, (BELOW_NORMAL_PRIORITY_CLASS.0, THREAD_PRIORITY_HIGHEST.0));
        assert_eq!(mesa, (ABOVE_NORMAL_PRIORITY_CLASS.0, THREAD_PRIORITY_NORMAL.0));
    }

    #[test]
    fn steam_desktop_dock_processes_are_excluded_from_game_detection() {
        for exe in ["dock_64.exe", "mydock.exe", "dockmod.exe", "dockmod64.exe"] {
            assert!(NOT_GAMES.contains(&exe));
        }
    }

    #[test]
    fn prefers_the_minimized_game_over_its_launcher() {
        struct TestWindow {
            hwnd: HWND,
        }
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe { let _ = DestroyWindow(self.hwnd); }
            }
        }
        let window = || TestWindow { hwnd: unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0), w!("STATIC"), w!("Game switch test"),
                WS_POPUP | WS_MINIMIZE, 0, 0, 320, 240, None, None, None, None,
            ).unwrap()
        } };
        let game = window();
        let launcher = window();
        let pid = window_pid(game.hwnd);
        assert_ne!(pid, 0);

        struct GameSession;
        impl Drop for GameSession {
            fn drop(&mut self) {
                GAME_PID.store(0, Ordering::Relaxed);
                FULLSCREEN_WINDOW.store(0, Ordering::Relaxed);
                EXCLUSIVE_WINDOW.store(0, Ordering::Relaxed);
            }
        }
        let _session = GameSession;
        GAME_PID.store(pid, Ordering::Relaxed);
        FULLSCREEN_WINDOW.store(game.hwnd.0 as isize, Ordering::Relaxed);

        assert!(unsafe { IsIconic(game.hwnd).as_bool() });
        assert_eq!(fullscreen_window_to_activate([launcher.hwnd, game.hwnd]), Some(game.hwnd));
        assert_eq!(fullscreen_window_to_activate([launcher.hwnd]), None);
        assert!(use_windows_switcher(false));
        assert!(!use_windows_switcher(true));
        EXCLUSIVE_WINDOW.store(game.hwnd.0 as isize, Ordering::Relaxed);
        // A foreground notification and a later periodic check can both see a minimized game.
        remember_fullscreen_window(game.hwnd, false);
        remember_fullscreen_window(game.hwnd, true);
        assert_eq!(fullscreen_window_to_activate([launcher.hwnd, game.hwnd]), Some(game.hwnd));
        // minimizado não está em tela cheia exclusiva: o seletor do Mac (o Alt+Tab não alterna mais WacOS/Windows)
        assert!(!use_windows_switcher(true));
        assert_eq!(EXCLUSIVE_WINDOW.load(Ordering::Relaxed), 0);
        assert_eq!(last_fullscreen_window(pid.wrapping_add(1)), None);
        let destroyed = game.hwnd;
        drop(game);
        assert_eq!(fullscreen_window_to_activate([launcher.hwnd, destroyed]), None);
        assert!(!use_windows_switcher(true));
    }
}
