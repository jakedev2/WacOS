//! main.cpp (a parte que roda o Shell de verdade): o gancho do teclado (tecla Windows = Launchpad, Win+Espaço,
//! Alt+Tab, Win+Q/H/W, teclas de volume e mídia...), a barra de tarefas do Windows escondida enquanto o Shell roda,
//! a área de trabalho de cada monitor (barra em cima, Dock na borda dele), a janela de mensagens (ShellMensagens:
//! ajustes mudaram, reiniciar, painéis de fora, WM_COPYDATA dos apps), tela cheia, saída e queda (tudo devolvido).
//! O modo nativo (o Shell dentro do explorer.exe) não foi portado.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use comum::windows::Win32::System::Diagnostics::Debug::*;
use comum::windows::Win32::System::LibraryLoader::*;
use comum::windows::Win32::System::Ole::OleInitialize;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::RemoteDesktop::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Input::{GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEKEYBOARD};
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::sobre;
use crate::revelar;
use crate::ponteiro;
use crate::jogo;
use crate::seletor;
use crate::{abrir, alertas, atalhos, barras, bloqueio, missioncontrol, quicklook, widgets, atualizacao, boot, brilho, cantos, dashboard, dialogs, encaixe, espacos, genio, gestos, indice, instalados, janelas, palco, limites, menus, migrar, notarapida, pastas, progresso, siri, som, sombras, memoria, tempo};
use crate::{anim, apps, backdrop, central, dock, ilha, launchpad, leve, liquid, log, menubar, mesa, notificacoes, sentinela, shell, spotlight, tray, ui};

const KEY_MARK: usize = 0x5348_4C4C; // teclas que nós mesmos injetamos
const WM_APP_LAUNCHPAD: u32 = WM_APP + 30;
const WM_APP_SETTINGS: u32 = WM_APP + 31;
const WM_APP_MISSION: u32 = WM_APP + 32;
const WM_WORKSPACE_ARROW: u32 = WM_APP + 0x478;
const WM_APP_SNAP: u32 = WM_APP + 33;
const WM_APP_SPOTLIGHT: u32 = WM_APP + 34;
const WM_APP_MONITOR: u32 = WM_APP + 35;
const WM_APP_SWITCH: u32 = WM_APP + 36;
const WM_APP_SWITCH_KEY: u32 = WM_APP + 37;
const WM_APP_SWITCH_END: u32 = WM_APP + 38;
const WM_APP_LOCK: u32 = WM_APP + 39;
const WM_APP_WINKEY: u32 = WM_APP + 40;
const WM_APP_CAPTURA: u32 = WM_APP + 41;
const WM_APP_VOLUME: u32 = WM_APP + 42;
const WM_APP_MACKEY: u32 = WM_APP + 43;
const WM_APP_EXPOSE: u32 = WM_APP + 44;
const WM_APP_SIRI: u32 = WM_APP + 45;
const WM_APP_ESTANTE: u32 = WM_APP + 49; // a Estante da borda (prateleira.rs), pelo atalho "estante"
const WM_APP_CICLA: u32 = WM_APP + 47; // GitLab #12: Alt+` (wParam 1 = para trás)
const WM_APP_PROPRIO: u32 = WM_APP + 48; // atalho próprio de Ajustes > Teclado (wParam: o índice)
/// do processo vigia do teclado (--teclado-vigia) para a janela ShellVigiaTeclado: uma tecla vista pelo Raw Input
const WM_APP_TECLA_CRUA: u32 = WM_APP + 101;
/// alternar_janelas_app (padrão ligado), lido com os ajustes
static ALT_CRASE: AtomicBool = AtomicBool::new(true);
/// monitor_padrao (GitHub #14, padrão ligado): Ctrl+Shift+Esc abre o nosso Monitor de Atividade; desligado, o Windows
/// abre o Gerenciador de Tarefas dele
static MONITOR_PADRAO: AtomicBool = AtomicBool::new(true);
const MM_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

static MSG_WND: AtomicIsize = AtomicIsize::new(0);
static QUITTING: AtomicBool = AtomicBool::new(false);
static CRASHED: AtomicBool = AtomicBool::new(false);
static SESSION_ENDING: AtomicBool = AtomicBool::new(false);
static ORIG_WORK: Mutex<RECT> = Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });
/// Última área de trabalho estável por monitor. Ao bloquear/desbloquear, o MyDockFinder remove e
/// registra o AppBar de novo e passa valores de animação (ex.: 1422) antes do rc final (1493).
/// Manter a área já estável evita que esse valor temporário abra um espaço entre a janela e o Dock.
static LAST_WORK: Global<Vec<(isize, RECT)>> = Global::new(Vec::new());
/// Até quando GetTickCount() + 15000 os AppBars estão em re-registro depois da sessão/acordar.
static SESSION_REFRESH_UNTIL: AtomicU32 = AtomicU32::new(0);
static HIDDEN_BARS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
static WM_SHELLHOOK: AtomicU32 = AtomicU32::new(0);
// estado do gancho do teclado (só a thread do gancho mexe)
static ALT_TAB: AtomicBool = AtomicBool::new(false);
/// o Alt+Tab deste aperto do Alt ficou com o seletor do Windows
static ALT_TAB_WIN: AtomicBool = AtomicBool::new(false);
static ALT_TAB_RAW_AT: AtomicU32 = AtomicU32::new(0);
static KB_HOOK: AtomicIsize = AtomicIsize::new(0);
static MAC_KEYS: AtomicBool = AtomicBool::new(true);
static WIN_H_VOZ: AtomicBool = AtomicBool::new(false);
/// issue #91: Ajustes > Teclado > "Alt+Tab: seletor de apps do Mac" (seletor_mac=0 deixa o Alt+Tab para o Windows)
static SELETOR_MAC: AtomicBool = AtomicBool::new(true);
/// Prefer the Mac switcher for games. Exclusive fullscreen always uses the Windows switcher.
static SELETOR_JOGO: AtomicBool = AtomicBool::new(true);
fn alt_tab_do_windows_no_jogo() -> bool {
    crate::jogo::use_windows_switcher(SELETOR_JOGO.load(Ordering::Relaxed))
}
static SPOT_ATALHO: AtomicI32 = AtomicI32::new(0);
static FULL_HOOK: AtomicBool = AtomicBool::new(true);
static VOLUME_KEYS: AtomicBool = AtomicBool::new(true);
static CAPTURA_EXE: AtomicBool = AtomicBool::new(false);
// PR #339: mapeamento do teclado ao estilo Mac (Alt e Ctrl esquerdos trocados, atalhos de Espaço)
static SWAP_LEFT_MODS: AtomicBool = AtomicBool::new(false);
static MAC_SPACE_KEYS: AtomicBool = AtomicBool::new(false);
static STOP_OTHER_MAPS: AtomicBool = AtomicBool::new(false);
static REMAP_BLOCKED: AtomicBool = AtomicBool::new(false);
static KBM_PAUSED_BY_US: AtomicBool = AtomicBool::new(false);
static KBM_EXE_PATH: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
const KBM_TERMINATE_EVENT: PCWSTR = w!("Local\\TerminateKBMSharedEvent-a787c967-55b6-47de-94d9-56f39fed839e");
static SWAPPED_ALT: AtomicBool = AtomicBool::new(false);
static SWAPPED_CTRL: AtomicBool = AtomicBool::new(false);
static REMAP_SPACE_HELD: AtomicBool = AtomicBool::new(false);
static REMAP_CTRL_TAB: AtomicBool = AtomicBool::new(false);
static REMAP_CMD_TAB_WIN: AtomicBool = AtomicBool::new(false);
static ALT_TAB_CMD: AtomicBool = AtomicBool::new(false);
static KEY_THREAD_ON: AtomicBool = AtomicBool::new(false);
/// Alt+Tab do Mac mesmo com a tecla Windows deixada para o Windows (tecla_windows_launchpad=0); fora do modo só Dock
static ALT_TAB_SEMPRE: AtomicBool = AtomicBool::new(true);
/// Win+S: a Siri pronta (lido fora do gancho: shell::setting espera a releitura dos ajustes e a chave é um arquivo)
static SIRI_PRONTA: AtomicBool = AtomicBool::new(false);
/// último aviso que o gancho do teclado recebeu (GetTickCount): o vigia compara com o Raw Input
static GANCHO_VISTO: AtomicU32 = AtomicU32::new(0);
/// a tecla Windows física chega como F13 (Scancode Map ligado em Ajustes > Teclado)
static TECLA_F13: AtomicBool = AtomicBool::new(false);
fn process_image_path(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if ok && len > 0 {
            Some(String::from_utf16_lossy(&buf[..len as usize]))
        } else {
            None
        }
    }
}
fn restore_powertoys_kbm() {
    if !KBM_PAUSED_BY_US.swap(false, Ordering::Relaxed) {
        return;
    }
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{OpenEventW, ResetEvent, EVENT_MODIFY_STATE};
    unsafe {
        let mut minha = 0u32;
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut minha).is_err() {
            return;
        }
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return;
        };
        let mut kbm_running = false;
        let mut powertoys_pid = 0u32;
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let n = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
                if n == "powertoys.keyboardmanagerengine.exe" || n == "powertoys.exe" {
                    let mut outra = 0u32;
                    if ProcessIdToSessionId(e.th32ProcessID, &mut outra).is_ok() && outra == minha {
                        if n == "powertoys.keyboardmanagerengine.exe" {
                            kbm_running = true;
                        } else if powertoys_pid == 0 {
                            powertoys_pid = e.th32ProcessID;
                        }
                    }
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        if kbm_running || powertoys_pid == 0 {
            return;
        }
        if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, KBM_TERMINATE_EVENT) {
            let _ = ResetEvent(ev);
            let _ = CloseHandle(ev);
        }
        let pt_dir = process_image_path(powertoys_pid).and_then(|p| Path::new(&p).parent().map(Path::to_path_buf));
        let saved = KBM_EXE_PATH.lock().ok().and_then(|g| g.clone());
        let mut exe: Option<PathBuf> = saved.map(PathBuf::from).filter(|p| p.exists());
        if exe.is_none() {
            if let Some(ref dir) = pt_dir {
                for rel in [
                    "KeyboardManagerEngine\\PowerToys.KeyboardManagerEngine.exe",
                    "modules\\KeyboardManager\\KeyboardManagerEngine\\PowerToys.KeyboardManagerEngine.exe",
                ] {
                    let cand = dir.join(rel);
                    if cand.exists() {
                        exe = Some(cand);
                        break;
                    }
                }
            }
        }
        let Some(exe) = exe else {
            return;
        };
        let work_dir = pt_dir
            .or_else(|| exe.parent().and_then(|p| p.parent()).map(Path::to_path_buf))
            .or_else(|| exe.parent().map(Path::to_path_buf));
        let mut cmd = std::process::Command::new(&exe);
        cmd.arg(powertoys_pid.to_string()).creation_flags(0x0800_0000);
        if let Some(dir) = work_dir {
            cmd.current_dir(dir);
        }
        match cmd.spawn() {
            Ok(_) => log!("PowerToys Keyboard Manager restaurado (PowerToys PID {})", powertoys_pid),
            Err(err) => log!("falha ao restaurar PowerToys Keyboard Manager: {}", err),
        }
    }
}
fn update_keyboard_remap() {
    crate::teclas::recarregar(); // issue #568: os atalhos escolhidos em Ajustes > Teclado
    TECLA_F13.store(shell::setting("tecla_win_f13", "0") == "1", Ordering::Relaxed);
    let swap = shell::setting("trocar_alt_ctrl_esquerdos", "0") == "1";
    let space = shell::setting("atalhos_espaco_mac", "0") == "1";
    SWAP_LEFT_MODS.store(swap, Ordering::Relaxed);
    MAC_SPACE_KEYS.store(space, Ordering::Relaxed);
    let stop = shell::setting("parar_mapeamentos_externos", "0") == "1";
    STOP_OTHER_MAPS.store(stop, Ordering::Relaxed);
    if !stop || (!swap && !space) {
        REMAP_BLOCKED.store(false, Ordering::Relaxed);
        restore_powertoys_kbm();
        return;
    }
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    unsafe {
        let mut minha = 0u32;
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut minha).is_err() {
            REMAP_BLOCKED.store(true, Ordering::Relaxed);
            return;
        }
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            REMAP_BLOCKED.store(true, Ordering::Relaxed);
            return;
        };
        let mut bloqueado = false;
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let n = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
                let kbm = n == "powertoys.keyboardmanagerengine.exe";
                if kbm || n.starts_with("autohotkey") {
                    let mut outra = 0u32;
                    if ProcessIdToSessionId(e.th32ProcessID, &mut outra).is_ok() && outra == minha {
                        bloqueado = true;
                        if kbm {
                            if let Some(path) = process_image_path(e.th32ProcessID) {
                                if let Ok(mut g) = KBM_EXE_PATH.lock() {
                                    *g = Some(path);
                                }
                            }
                            // o evento de saída do próprio módulo: os outros PowerToys continuam
                            use windows::Win32::System::Threading::{OpenEventW, SetEvent, EVENT_MODIFY_STATE};
                            if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, KBM_TERMINATE_EVENT) {
                                if SetEvent(ev).is_ok() {
                                    KBM_PAUSED_BY_US.store(true, Ordering::Relaxed);
                                }
                                let _ = CloseHandle(ev);
                            }
                        }
                    }
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        REMAP_BLOCKED.store(bloqueado, Ordering::Relaxed);
    }
}
/// true = a tecla foi trocada aqui (o gancho engole a original)
fn remap_mac_keyboard(k: &KBDLLHOOKSTRUCT, down: bool) -> bool {
    if (k.flags.0 & LLKHF_INJECTED.0) != 0 || k.dwExtraInfo == KEY_MARK {
        return false;
    }
    let active = !REMAP_BLOCKED.load(Ordering::Relaxed) && !bloqueio::active();
    if k.vkCode == VK_SPACE.0 as u32 {
        if REMAP_SPACE_HELD.load(Ordering::Relaxed) {
            if !down {
                REMAP_SPACE_HELD.store(false, Ordering::Relaxed);
            }
            return true;
        }
        if !down || !active || !MAC_SPACE_KEYS.load(Ordering::Relaxed) || down_now(VK_SHIFT) || down_now(VK_RMENU) || down_now(VK_RCONTROL) || down_now(VK_LWIN) || down_now(VK_RWIN) {
            return false;
        }
        let held_ctrl = down_now(VK_LCONTROL);
        let held_alt = down_now(VK_LMENU);
        let (sa, sc) = (SWAPPED_ALT.load(Ordering::Relaxed), SWAPPED_CTRL.load(Ordering::Relaxed));
        let physical_ctrl = sc || (held_ctrl && !sa);
        let physical_alt = sa || (held_alt && !sc);
        if physical_ctrl == physical_alt {
            return false;
        }
        REMAP_SPACE_HELD.store(true, Ordering::Relaxed);
        if physical_alt {
            if held_alt {
                inject(0xE8, false);
                inject(0xE8, true);
            }
            post(WM_APP_SPOTLIGHT, 0, 0);
        } else {
            let modk = if sc { VK_LMENU.0 as u32 } else { VK_LCONTROL.0 as u32 };
            inject(modk, true);
            inject(VK_LWIN.0 as u32, false);
            inject(VK_SPACE.0 as u32, false);
            inject(VK_SPACE.0 as u32, true);
            inject(VK_LWIN.0 as u32, true);
            inject(modk, false);
        }
        return true;
    }
    if k.vkCode == VK_TAB.0 as u32 {
        if !down {
            if REMAP_CTRL_TAB.load(Ordering::Relaxed) || REMAP_CMD_TAB_WIN.load(Ordering::Relaxed) {
                inject(VK_TAB.0 as u32, true);
                return true;
            }
            return false;
        }
        if !active || down_now(VK_RMENU) || down_now(VK_RCONTROL) || down_now(VK_LWIN) || down_now(VK_RWIN) {
            return false;
        }
        let (sa, sc) = (SWAPPED_ALT.load(Ordering::Relaxed), SWAPPED_CTRL.load(Ordering::Relaxed));
        if sc && !sa {
            if !REMAP_CTRL_TAB.swap(true, Ordering::Relaxed) {
                inject(0xE8, false);
                inject(0xE8, true);
                inject(VK_LMENU.0 as u32, true);
                inject(VK_LCONTROL.0 as u32, false);
            }
            inject(VK_TAB.0 as u32, false);
            return true;
        }
        if sa && !sc
            && (REMAP_CMD_TAB_WIN.load(Ordering::Relaxed)
                || !SELETOR_MAC.load(Ordering::Relaxed)
                || (!ALT_TAB.load(Ordering::Relaxed) && alt_tab_do_windows_no_jogo()))
        {
            if !REMAP_CMD_TAB_WIN.swap(true, Ordering::Relaxed) {
                inject(VK_LCONTROL.0 as u32, true);
                inject(VK_LMENU.0 as u32, false);
            }
            inject(VK_TAB.0 as u32, false);
            return true;
        }
        return false;
    }
    if k.vkCode != VK_LMENU.0 as u32 && k.vkCode != VK_LCONTROL.0 as u32 {
        return false;
    }
    let is_alt = k.vkCode == VK_LMENU.0 as u32;
    let swapped = if is_alt { &SWAPPED_ALT } else { &SWAPPED_CTRL };
    if !swapped.load(Ordering::Relaxed) && (!down || !active || !SWAP_LEFT_MODS.load(Ordering::Relaxed)) {
        return false;
    }
    if !down {
        if is_alt {
            if ALT_TAB_CMD.swap(false, Ordering::Relaxed) && ALT_TAB.swap(false, Ordering::Relaxed) {
                post(WM_APP_SWITCH_END, 0, 0);
            }
            if REMAP_CMD_TAB_WIN.swap(false, Ordering::Relaxed) {
                inject(VK_LMENU.0 as u32, true);
                swapped.store(false, Ordering::Relaxed);
                return true;
            }
        } else if REMAP_CTRL_TAB.swap(false, Ordering::Relaxed) {
            inject(VK_LCONTROL.0 as u32, true);
            swapped.store(false, Ordering::Relaxed);
            return true;
        }
    }
    inject(if is_alt { VK_LCONTROL.0 as u32 } else { VK_LMENU.0 as u32 }, !down);
    swapped.store(down, Ordering::Relaxed);
    true
}
fn ensure_key_thread(needed: bool) {
    if needed && !KEY_THREAD_ON.swap(true, Ordering::Relaxed) {
        std::thread::spawn(key_thread);
    }
}
#[derive(Default)]
struct Kb {
    win_down: bool,
    win_combo: bool,
    win_eaten: bool,
    space_held: bool,
    tab_held: bool,
    finder_held: bool,
    win_vk: u32,
    win_at: u32,
    win_passed: bool,
    spot_segura: bool,
    mac_key_vk: u32,
    cap_key: u32,
    /// o Win desceu com o Launchpad/Spotlight aberto: nem o descer nem o soltar foram para o Windows
    win_engolido: bool,
    /// pedido de 02/12/2026: o Win desceu e o Windows ainda não o viu (o Shell segura a tecla; só a repassa se vier uma
    /// combinação do Windows). Sem o Win descendo no Windows, não há Iniciar para abrir no soltar
    win_segurado: bool,
    /// o I deste Win: 1 = o 1º Win+I (o nosso Ajustes), 2 = solto depois dele, 3 = o 2º Win+I foi para o Windows
    ajustes_i: u8,
}
/// issue #1395: no modo "Só Dock e barra de menus" o gancho deixa as combinações do Windows passarem, mas o
/// Win+Espaço continua sendo o Spotlight (é o atalho padrão mostrado nos Ajustes). O Win desce para o Windows
/// (o Iniciar sozinho continua dele), o Espaço é engolido e, no soltar do Win, a tecla muda vai antes do Win
/// injetado para o Windows não ver um toque sozinho no Iniciar.
#[derive(Default)]
struct DockSpot {
    win_down: bool,
    win_vk: u32,
    used: bool,
    space_held: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DockSpotPasso {
    Passa,
    Dispara,
    Engole,
    SoltaWin(u32),
}
impl DockSpot {
    fn tecla(&mut self, vk: u32, down: bool, alt: bool, ctrl: bool, shift: bool) -> DockSpotPasso {
        if vk == VK_LWIN.0 as u32 || vk == VK_RWIN.0 as u32 {
            if down {
                if !self.win_down {
                    *self = DockSpot { win_down: true, win_vk: vk, ..Default::default() };
                }
                return DockSpotPasso::Passa;
            }
            if self.win_down {
                self.win_down = false;
                if self.used {
                    self.used = false;
                    return DockSpotPasso::SoltaWin(self.win_vk);
                }
            }
            return DockSpotPasso::Passa;
        }
        if vk == VK_SPACE.0 as u32 {
            if down && self.win_down && !alt && !ctrl && !shift {
                if !self.space_held {
                    self.space_held = true;
                    self.used = true;
                    return DockSpotPasso::Dispara;
                }
                return DockSpotPasso::Engole;
            }
            if !down && self.space_held {
                self.space_held = false;
                return DockSpotPasso::Engole;
            }
        }
        DockSpotPasso::Passa
    }
}
static DOCK_SPOT: Global<DockSpot> = Global::new(DockSpot { win_down: false, win_vk: 0, used: false, space_held: false });
static KB: Global<Option<Kb>> = Global::new(None);
static REINICIO_PENDENTE: AtomicBool = AtomicBool::new(false);
fn kb() -> &'static mut Kb {
    KB.get().get_or_insert_with(Kb::default)
}
fn msg() -> HWND {
    HWND(MSG_WND.load(Ordering::Relaxed) as *mut _)
}
/// Esvaziar Lixeira pela fila de mensagens: o alerta só abre depois que quem pediu (o menu do Dock) terminou de fechar
pub fn esvaziar_lixeira_depois() {
    post(WM_APP + 176, 0, 0);
}
fn post(m: u32, w: usize, l: isize) {
    unsafe {
        let _ = PostMessageW(msg(), m, WPARAM(w), LPARAM(l));
    }
}
fn inject(vk: u32, up: bool) {
    let mut i = INPUT { r#type: INPUT_KEYBOARD, ..Default::default() };
    let ext = vk == VK_LWIN.0 as u32 || vk == VK_RWIN.0 as u32;
    i.Anonymous.ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk as u16), dwFlags: KEYBD_EVENT_FLAGS((if up { KEYEVENTF_KEYUP.0 } else { 0 }) | if ext { KEYEVENTF_EXTENDEDKEY.0 } else { 0 }), dwExtraInfo: KEY_MARK, ..Default::default() };
    unsafe { SendInput(&[i], std::mem::size_of::<INPUT>() as i32) };
}
fn down_now(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}
fn le_atalho_spot() -> i32 {
    match shell::setting("atalho_spotlight", "win").as_str() {
        "alt" => 1,
        "ctrl" => 2,
        _ => 0,
    }
}
#[derive(Debug, PartialEq, Eq)]
enum PassoWinI {
    Fica(u8),
    /// o 2º Win+I do mesmo Win, que vai ao Windows: o Configurações dele é pedido do usuário
    ConfiguracoesDoWindows,
}
fn passo_win_i(estado: u8, down: bool, win_combo: bool, modificador: bool) -> PassoWinI {
    match (estado, down) {
        (0, true) if !win_combo => PassoWinI::Fica(1),
        (1, false) => PassoWinI::Fica(2),
        (2, true) if !modificador => PassoWinI::ConfiguracoesDoWindows,
        _ => PassoWinI::Fica(estado),
    }
}
/// issue #350: o Win+U só é nosso com "Abrir o Ajustes do WacOS no lugar das Configurações do Windows" ligado
fn win_u_nosso(vk: u32, modificador: bool, ligado: impl Fn() -> bool) -> bool {
    vk == 'U' as u32 && !modificador && ligado()
}
unsafe extern "system" fn key_hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    GANCHO_VISTO.store(GetTickCount(), Ordering::Relaxed);
    let next = || CallNextHookEx(HHOOK(KB_HOOK.load(Ordering::Relaxed) as *mut _), code, w, l);
    if code != HC_ACTION as i32 {
        return next();
    }
    let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
    // pedido de 02/12/2026: com a tecla Windows trocada por F13 no registro (Scancode Map), o F13 físico é o Win do WacOS
    // e o Windows nunca recebe um Win de verdade (sem Iniciar); combinações do Windows ganham um Win injetado
    let vk = if k.vkCode == 0x7C && TECLA_F13.load(Ordering::Relaxed) { VK_LWIN.0 as u32 } else { k.vkCode };
    let down = w.0 == WM_KEYDOWN as usize || w.0 == WM_SYSKEYDOWN as usize;
    if k.dwExtraInfo == crate::espaco_slide::KEY_MARK { return next(); }
    let ours = k.dwExtraInfo == KEY_MARK;
    if down && !ours && vk == VK_TAB.0 as u32 {
        let alt = k.flags.0 & LLKHF_ALTDOWN.0 != 0 || down_now(VK_MENU);
        let cmd = SWAPPED_ALT.load(Ordering::Relaxed)
            && !SWAPPED_CTRL.load(Ordering::Relaxed)
            && !down_now(VK_RMENU)
            && !down_now(VK_RCONTROL);
        if (alt && !down_now(VK_CONTROL) && !SWAPPED_CTRL.load(Ordering::Relaxed)) || cmd {
            apps::cancel_launch_focus();
        }
    }
    if remap_mac_keyboard(k, down) {
        return LRESULT(1); // PR #339
    }
    let st = kb();
    // The low-level hook sees the initial key-down before the async state changes.
    if down && vk == VK_CAPITAL.0 as u32 && !down_now(VK_CAPITAL) {
        ilha::caps_lock();
    }
    let locked = bloqueio::active();
    if VOLUME_KEYS.load(Ordering::Relaxed) && !locked && !ours {
        // F14/F15: as teclas de brilho do teclado do Mac (sem tela com brilho, passam: são teclas de macro comuns)
        if (vk == VK_F14.0 as u32 || vk == VK_F15.0 as u32) && !central::sem_brilho() {
            if down {
                post(WM_APP_VOLUME, vk as usize, 0);
            }
            return LRESULT(1);
        }
        if vk == VK_VOLUME_MUTE.0 as u32 && explorador_trata_teclas() {
            // GitHub #26: a luz laranja do mudo dos notebooks é acesa pelo programa do fabricante, que reage à tecla;
            // engolida aqui, o som mutava (pelo Shell) e a luz não acendia. Com o Explorador rodando (é ele quem muta pela
            // tecla), o mudo passa para o Windows; o aviso do Mac aparece pelo volume mudado por fora (som.rs, issue #172)
            // e o do Windows é escondido. Sem o Explorador fica como antes: o Shell muta.
            if down && shell::setting("aviso_volume_fora", "1") != "0" {
                crate::som::esconde_osd_windows();
            }
        } else if vk == VK_VOLUME_MUTE.0 as u32 {
            if down {
                post(WM_APP_VOLUME, vk as usize, 0);
            }
            return LRESULT(1);
        } else if vk == VK_VOLUME_UP.0 as u32 || vk == VK_VOLUME_DOWN.0 as u32 {
            if down {
                let fino = down_now(VK_SHIFT) && down_now(VK_MENU);
                post(WM_APP_VOLUME, vk as usize, fino as isize);
            }
            return LRESULT(1);
        }
    }
    if !locked {
        // issue #50: Alt+Espaço ou Ctrl+Espaço abrem o Spotlight (quando escolhidos em Ajustes > Spotlight)
        let sa = SPOT_ATALHO.load(Ordering::Relaxed);
        if sa != 0 && !ours && vk == VK_SPACE.0 as u32 {
            let alt = k.flags.0 & LLKHF_ALTDOWN.0 != 0;
            let (ctrl, shift) = (down_now(VK_CONTROL), down_now(VK_SHIFT));
            let win = down_now(VK_LWIN) || down_now(VK_RWIN);
            let combina = !shift && !win && if sa == 1 { alt && !ctrl } else { ctrl && !alt };
            if down && combina {
                if !st.spot_segura {
                    if alt {
                        inject(0xE8, false); // a tecla muda: o Alt solto não vira um "Alt sozinho"
                        inject(0xE8, true);
                    }
                    post(WM_APP_SPOTLIGHT, 0, 0);
                }
                st.spot_segura = true;
                return LRESULT(1);
            }
            if !down && st.spot_segura {
                st.spot_segura = false;
                return LRESULT(1);
            }
        }
        // teclas de mídia (issue #37): o comando vai à sessão de mídia atual
        if !ours && [VK_MEDIA_PLAY_PAUSE, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP].iter().any(|v| v.0 as u32 == vk) {
            if down {
                post(WM_APP_VOLUME, vk as usize, 0);
            }
            return LRESULT(1);
        }
    }
    if locked {
        // tela travada: nada de Iniciar, Alt+Tab, Ctrl+Esc, Alt+Esc, Alt+F4
        let alt = k.flags.0 & LLKHF_ALTDOWN.0 != 0;
        let ctrl = down_now(VK_CONTROL);
        if vk == VK_LWIN.0 as u32 || vk == VK_RWIN.0 as u32 || vk == VK_APPS.0 as u32 {
            st.win_down = false;
            return LRESULT(1);
        }
        if (alt && [VK_TAB, VK_ESCAPE, VK_F4, VK_SPACE].iter().any(|v| v.0 as u32 == vk)) || (ctrl && vk == VK_ESCAPE.0 as u32) {
            return LRESULT(1);
        }
        ALT_TAB.store(false, Ordering::Relaxed);
        return next();
    }
    let full = FULL_HOOK.load(Ordering::Relaxed);
    // issue #1395: no modo "Só Dock e barra de menus" o gancho deixa o Windows tratar as combinações dele, mas o
    // Win+Espaço do Spotlight continua nosso (o Ajustes mostra Win+Espaço como o atalho padrão também nesse modo).
    if !ours
        && !full
        && !TECLA_F13.load(Ordering::Relaxed)
        && shell::so_dock()
        && SPOT_ATALHO.load(Ordering::Relaxed) == 0
        && !crate::teclas::trocada("spotlight")
    {
        let st = DOCK_SPOT.get();
        let tecla_win = |v: u32| v == VK_LWIN.0 as u32 || v == VK_RWIN.0 as u32;
        if st.win_down && !tecla_win(vk) && !down_now(VK_LWIN) && !down_now(VK_RWIN) {
            st.win_down = false; // o soltar do Win não chegou (UAC, Ctrl+Alt+Del)
            st.used = false;
        }
        let alt = k.flags.0 & LLKHF_ALTDOWN.0 != 0 || down_now(VK_MENU);
        match st.tecla(vk, down, alt, down_now(VK_CONTROL), down_now(VK_SHIFT)) {
            DockSpotPasso::Dispara => {
                post(WM_APP_SPOTLIGHT, 0, 0);
                return LRESULT(1);
            }
            DockSpotPasso::Engole => return LRESULT(1),
            DockSpotPasso::SoltaWin(w) => {
                inject(0xE8, false);
                inject(0xE8, true);
                inject(w, true);
                return LRESULT(1);
            }
            DockSpotPasso::Passa => {}
        }
    }
    // Substituições de Texto (text_replacement=1): o separador que fecha um atalho é engolido e volta depois do texto
    if crate::substituir::ligado() && crate::substituir::tecla(k, vk, down, st.win_down) {
        return LRESULT(1);
    }
    // a tecla Windows deixada para o Windows (tecla_windows_launchpad=0) não leva junto o Alt+Tab do Mac (o seletor do
    // Windows aparecia e parecia o WacOS falhando)
    if ours || (!full && !ALT_TAB_SEMPRE.load(Ordering::Relaxed)) {
        return next();
    }
    let is = |v: VIRTUAL_KEY| vk == v.0 as u32;
    let win = full && (is(VK_LWIN) || is(VK_RWIN));
    // o Win que desceu numa janela nossa em foco (a Central de Notificações) sem passar por aqui: o gancho passa a
    // tratá-lo como se o tivesse visto descer (Win+Shift+S/3/4 vão para a nossa Captura, o soltar abre a ação do Win)
    let pend = WIN_JANELA.swap(0, Ordering::Relaxed);
    if pend != 0 && full && !st.win_down && GetTickCount().wrapping_sub(WIN_JANELA_AT.load(Ordering::Relaxed)) < 1500 && (down_now(VK_LWIN) || down_now(VK_RWIN)) {
        *st = Kb { win_down: true, win_combo: mods_agora(), win_vk: pend, win_at: WIN_JANELA_AT.load(Ordering::Relaxed), cap_key: st.cap_key, mac_key_vk: st.mac_key_vk, spot_segura: st.spot_segura, finder_held: st.finder_held, ..Default::default() };
    }
    // issue #60: o "soltar" do Win às vezes não passa por aqui (UAC, Ctrl+Alt+Del): vale o estado real
    // (o Win engolido com o Spotlight/Launchpad na frente também: o Windows nunca o viu descer, então para ele a tecla
    // está solta, e o Win+Espaço que devia fechar o Spotlight perdia o Win no meio)
    if !win && st.win_down && !st.win_segurado && !(st.win_engolido && (crate::launchpad::is_open() || crate::spotlight::is_open())) && !down_now(VK_LWIN) && !down_now(VK_RWIN) {
        st.win_down = false;
        st.cap_key = 0;
        st.mac_key_vk = 0;
    }
    // !27: o Alt também pelo LLKHF_ALTDOWN (o Alt solto às vezes não aparece no GetAsyncKeyState)
    let alt = k.flags.0 & LLKHF_ALTDOWN.0 != 0 || down_now(VK_MENU);
    let alt_tab_held = if ALT_TAB_CMD.load(Ordering::Relaxed) {
        SWAPPED_ALT.load(Ordering::Relaxed) && down_now(VK_LCONTROL)
    } else {
        alt
    };
    if ALT_TAB.load(Ordering::Relaxed) && !is(VK_LMENU) && !is(VK_RMENU) && !is(VK_MENU) && !alt_tab_held {
        ALT_TAB.store(false, Ordering::Relaxed);
        ALT_TAB_CMD.store(false, Ordering::Relaxed);
        post(WM_APP_SWITCH_END, 0, 0);
    }
    let mods = || down_now(VK_CONTROL) || down_now(VK_SHIFT) || down_now(VK_MENU);
    let (ctrl, shift) = (down_now(VK_CONTROL), down_now(VK_SHIFT));
    if vk == 'E' as u32 && st.finder_held {
        if !down {
            st.finder_held = false;
        }
        return LRESULT(1);
    }
    // issue #568: os atalhos escolhidos pelo usuário valem antes dos fixos
    let tecla_mod = [VK_LWIN, VK_RWIN, VK_LCONTROL, VK_RCONTROL, VK_CONTROL, VK_LMENU, VK_RMENU, VK_MENU, VK_LSHIFT, VK_RSHIFT, VK_SHIFT].iter().any(|v| v.0 as u32 == vk);
    if !tecla_mod {
        if !down && TECLA_PROPRIA.load(Ordering::Relaxed) == vk {
            TECLA_PROPRIA.store(0, Ordering::Relaxed);
            return LRESULT(1);
        }
        if down {
            let m = (ctrl as u8 * crate::teclas::CTRL) | (alt as u8 * crate::teclas::ALT) | (shift as u8 * crate::teclas::SHIFT) | ((st.win_down || down_now(VK_LWIN) || down_now(VK_RWIN)) as u8 * crate::teclas::WIN);
            if let Some(a) = crate::teclas::procura(m, vk) {
                if TECLA_PROPRIA.swap(vk, Ordering::Relaxed) != vk {
                    if alt && m & crate::teclas::WIN == 0 {
                        inject(0xE8, false); // a tecla muda: o Alt solto não vira um "Alt sozinho" no app da frente
                        inject(0xE8, true);
                    }
                    dispara_acao(a);
                }
                if st.win_down {
                    st.win_combo = true;
                    st.win_eaten = true; // o Iniciar não abre ao soltar o Win
                }
                return LRESULT(1);
            }
        }
    }
    if win {
        // a tecla segue para o Windows desde que desce (AltSnap e afins a veem segurada); ao soltar, a tecla muda (0xE8)
        // antes do Win: o Windows não vê um Win "sozinho" e o Iniciar não abre
        if down {
            GANCHO_WIN_AT.store(GetTickCount().max(1), Ordering::Relaxed);
            if !st.win_down {
                // o 2º toque do Win, o que fecha o Launchpad/Spotlight (build-65): o Win que descia para o Windows com o
                // nosso painel na frente e o painel fechando no soltar abria também o Iniciar. Com o painel aberto, o Win
                // inteiro fica com o Shell (o Windows não o vê, então não tem Iniciar para abrir)
                win_marca_desceu();
                let painel = crate::launchpad::is_open() || crate::spotlight::is_open();
                *st = Kb { win_down: true, win_combo: mods(), win_vk: vk, win_at: k.time, cap_key: st.cap_key, mac_key_vk: st.mac_key_vk, spot_segura: st.spot_segura, finder_held: st.finder_held, win_engolido: painel, win_segurado: !painel && mesa::is_desk_window(GetForegroundWindow()), ..Default::default() };
            }
            if st.win_engolido {
                return LRESULT(1);
            }
            if k.vkCode == 0x7C || st.win_segurado {
                st.win_segurado = true;
                return LRESULT(1);
            }
            return next();
        }
        if st.win_down {
            st.win_down = false;
            if st.win_engolido || st.win_segurado {
                // o Windows nunca viu este Win: basta engolir o soltar (sem Iniciar, sem a tecla muda)
                st.win_segurado = false;
                let ja_fechou = GetTickCount().wrapping_sub(crate::shell::FECHADO_PELO_WIN.load(Ordering::Relaxed)) < 700;
                let toque = k.time.wrapping_sub(st.win_at) <= 1000 || mesa::is_desk_window(GetForegroundWindow());
                if !ja_fechou && !st.win_combo && toque {
                    dispara_win_sozinha();
                }
                return LRESULT(1);
            }
            if !st.win_combo && k.time.wrapping_sub(st.win_at) <= 1000 {
                // sozinha: a ação escolhida em Ajustes > Teclado (padrão: Launchpad; issue #568 pediu o Spotlight)
                dispara_win_sozinha();
            }
            // combinação que foi para o Windows (Win+V, Win+.): ele mesmo não abre o Iniciar (issue #27)
            if st.win_passed && !st.win_eaten {
                if k.vkCode == 0x7C {
                    inject(VK_LWIN.0 as u32, true); // o Win injetado na combinação sobe; o F13 não vai ao Windows
                    return LRESULT(1);
                }
                return next();
            }
            inject(0xE8, false);
            inject(0xE8, true);
            inject(vk, true);
            return LRESULT(1);
        }
        return next();
    }
    let sa = SPOT_ATALHO.load(Ordering::Relaxed);
    let eat = |st: &mut Kb| {
        st.win_combo = true;
        st.win_eaten = true;
    };
    // issue #360: com um jogo na frente (modo jogo), o Alt+Tab fica com o Windows, que sabe tirar o jogo da tela cheia.
    // issue #474: e fica com ele até soltar o Alt. O seletor do Windows vira a janela da frente, o jogo "sai da frente" e,
    // no Tab seguinte, o nosso abria também (os dois juntos)
    // o Alt solto, ou um Alt novo apertado (o soltar pode ter ido para outra área de trabalho, como a do UAC): de novo nosso
    static ALT_SEGURO: AtomicBool = AtomicBool::new(false);
    if is(VK_LMENU) || is(VK_RMENU) || is(VK_MENU) {
        if !down || !ALT_SEGURO.load(Ordering::Relaxed) {
            ALT_TAB_WIN.store(false, Ordering::Relaxed);
        }
        ALT_SEGURO.store(down, Ordering::Relaxed);
    }
    // seletor do Mac desligado: todo Alt+Tab é do Windows, e a janela dele não é a Visão de Tarefas
    if !SELETOR_MAC.load(Ordering::Relaxed) && is(VK_TAB) && down && alt {
        ALT_TAB_WIN.store(true, Ordering::Relaxed);
    }
    if SELETOR_MAC.load(Ordering::Relaxed) && is(VK_TAB) && down && !st.win_down && alt && !ctrl && !ALT_TAB.load(Ordering::Relaxed) && (ALT_TAB_WIN.load(Ordering::Relaxed) || alt_tab_do_windows_no_jogo()) {
        if !ALT_TAB_WIN.swap(true, Ordering::Relaxed) {
            log_fora("Alt+Tab routed to the Windows game switcher".into());
        }
        return next();
    }
    let cmd_tab = SWAPPED_ALT.load(Ordering::Relaxed) && !SWAPPED_CTRL.load(Ordering::Relaxed) && !down_now(VK_RMENU) && !down_now(VK_RCONTROL);
    if SELETOR_MAC.load(Ordering::Relaxed) && is(VK_TAB) && down && !st.win_down && ((alt && !ctrl) || cmd_tab) && (ALT_TAB.load(Ordering::Relaxed) || !alt_tab_do_windows_no_jogo()) {
        // Alt+Tab: o seletor de apps do Mac. A tecla muda evita que o app da frente veja um Alt sozinho ao soltar
        if !ALT_TAB.load(Ordering::Relaxed) && !cmd_tab {
            inject(0xE8, false);
            inject(0xE8, true);
        }
        ALT_TAB.store(true, Ordering::Relaxed);
        ALT_TAB_CMD.store(cmd_tab, Ordering::Relaxed);
        post(WM_APP_SWITCH, if shift { usize::MAX } else { 1 }, 0);
        return LRESULT(1);
    }
    // Q segurado: a repetição da tecla encerrava um app atrás do outro. Um aperto, um app
    static Q_PRESA: AtomicBool = AtomicBool::new(false);
    if vk == 'Q' as u32 {
        if !down {
            Q_PRESA.store(false, Ordering::Relaxed);
        } else if ALT_TAB.load(Ordering::Relaxed) && Q_PRESA.swap(true, Ordering::Relaxed) {
            return LRESULT(1);
        }
    }
    if ALT_TAB.load(Ordering::Relaxed) && down && ['Q' as u32, 'H' as u32, VK_ESCAPE.0 as u32, VK_LEFT.0 as u32, VK_RIGHT.0 as u32, VK_UP.0 as u32, VK_DOWN.0 as u32].contains(&vk) {
        if is(VK_ESCAPE) {
            ALT_TAB.store(false, Ordering::Relaxed);
            ALT_TAB_CMD.store(false, Ordering::Relaxed);
        }
        post(WM_APP_SWITCH_KEY, vk as usize, 0);
        return LRESULT(1);
    }
    if ALT_TAB.load(Ordering::Relaxed) && !down && (is(VK_LMENU) || is(VK_RMENU) || is(VK_MENU)) {
        ALT_TAB.store(false, Ordering::Relaxed);
        ALT_TAB_CMD.store(false, Ordering::Relaxed);
        post(WM_APP_SWITCH_END, 0, 0); // o Alt solto segue para o Windows normalmente
        return next();
    }
    if !full {
        return next(); // só o Alt+Tab: o resto (tecla Windows e atalhos) fica com o Windows
    }
    // GitLab #12: Alt+` (a tecla acima do Tab, scan code 0x29 em qualquer layout) passa pelas janelas do app da frente,
    // como o Cmd+` do Mac; com Shift, para trás. Desliga com alternar_janelas_app=0; fica com o Windows nos teclados
    // japonês, coreano e chinês, onde Alt+` liga o IME
    if k.scanCode == 0x29 && alt && !ctrl && !st.win_down && !ALT_TAB.load(Ordering::Relaxed) && ALT_CRASE.load(Ordering::Relaxed) && !ime_usa_alt_crase() {
        if down {
            // a tecla muda, como no Alt+Tab: o app não vê um Alt sozinho ao soltar (abriria o menu dele)
            inject(0xE8, false);
            inject(0xE8, true);
            post(WM_APP_CICLA, shift as usize, 0);
        }
        return LRESULT(1);
    }
    if is(VK_ESCAPE) && down && ctrl && shift && !alt && MONITOR_PADRAO.load(Ordering::Relaxed) && !crate::teclas::trocada("monitor") {
        post(WM_APP_MONITOR, 0, 0); // Ctrl+Shift+Esc: o nosso Monitor de Atividade (monitor_padrao=0: o do Windows)
        return LRESULT(1);
    }
    if is(VK_ESCAPE) && down && ctrl && alt && !shift {
        post(WM_APP_MONITOR, 1, 0); // Ctrl+Alt+Esc: Forçar Encerrar
        return LRESULT(1);
    }
    // issue #1147: com outro atalho escolhido nos Ajustes (teclas::trocada), o padrão da ação passa para o Windows
    if is(VK_SPACE) && st.win_down && (!st.win_combo || st.win_eaten) && sa == 0 && !crate::teclas::trocada("spotlight") {
        // Win+Espaço: o Spotlight (Cmd+Espaço no Mac)
        if down && !st.space_held {
            post(WM_APP_SPOTLIGHT, 0, 0);
        }
        st.space_held = down;
        eat(st);
        return LRESULT(1);
    }
    if is(VK_TAB) && st.win_down && down && crate::teclas::trocada("mission") {
        VISAO_DO_WINDOWS_AT.store(GetTickCount().max(1), Ordering::Relaxed); // iniciar_evento deixa esta Visão de Tarefas aberta
    }
    if is(VK_TAB) && st.win_down && (!st.win_combo || st.win_eaten) && !crate::teclas::trocada("mission") {
        // Win+Tab: o Mission Control
        if down && !st.tab_held {
            post(WM_APP_MISSION, 0, 0);
        }
        st.tab_held = down;
        eat(st);
        return LRESULT(1);
    }
    if st.win_down && down && (is(VK_F12) || is(VK_F8)) && liquid::leopard() {
        // Leopard: Win+F12 = Dashboard, Win+F8 = Spaces
        let open_panel = RegisterWindowMessageW(w!("ShellAbrirPainel"));
        post(open_panel, if is(VK_F12) { 16 } else { 17 }, 0);
        eat(st);
        return LRESULT(1);
    }
    if st.win_down && down && !st.win_combo && vk == 'S' as u32 && !shift && !ctrl && !alt && SIRI_PRONTA.load(Ordering::Relaxed) && !crate::teclas::trocada("siri") {
        eat(st);
        post(WM_APP_SIRI, 0, 0); // Win+S: a Siri
        return LRESULT(1);
    }
    if st.win_down && vk == VK_F23.0 as u32 && (SIRI_PRONTA.load(Ordering::Relaxed) || crate::sem_windows::esconder()) {
        // a tecla Copilot (o teclado manda Win+Shift+F23): a Siri; sem a Siri, com as telas do Windows escondidas, nada
        if down && st.mac_key_vk != vk && SIRI_PRONTA.load(Ordering::Relaxed) {
            post(WM_APP_SIRI, 0, 0);
        }
        st.mac_key_vk = if down { vk } else { 0 };
        eat(st);
        return LRESULT(1);
    }
    if st.win_down && down && vk == 'G' as u32 && !shift && !ctrl && !alt && crate::sem_windows::esconder() {
        // Win+G: a Game Bar do Windows fica escondida (esconder_telas_windows); não há um painel nosso no lugar
        st.mac_key_vk = vk;
        eat(st);
        return LRESULT(1);
    }
    if st.win_down && down && !ctrl && !alt && (vk == VK_OEM_PERIOD.0 as u32 || vk == VK_OEM_1.0 as u32) && crate::emoji_ponte::nosso() {
        // Win+. / Win+;: o nosso painel de emojis (emoji_ponte.rs; até ele existir, a tecla segue e o Windows abre o dele)
        if st.mac_key_vk != vk {
            crate::shell::na_interface(Box::new(crate::emoji_ponte::abrir));
        }
        st.mac_key_vk = vk;
        eat(st);
        return LRESULT(1);
    }
    if st.win_down && down && !st.win_combo && vk == 'J' as u32 && !shift && !ctrl && !alt && crate::ilha::ia_on() && !crate::teclas::trocada("ilha_ia") {
        eat(st);
        crate::ilha::assistente(); // Win+J: a IA da Ilha ouve (pedido de 01/12/2026, "estilo Jarvis"); de novo enquanto ouve, desiste
        return LRESULT(1);
    }
    if st.win_down && down && vk == 'V' as u32 && !shift && !ctrl && !alt && crate::copiados::ligado() {
        // Win+V: o histórico da área de transferência do WacOS (pedido do Discord; historico_copiar=1). A repetição da
        // tecla segurada também fica aqui: passando, abriria o histórico do Windows junto
        if !st.win_combo {
            crate::copiados::pedir();
        }
        eat(st);
        return LRESULT(1);
    }
    if st.win_down && vk == 'I' as u32 && !crate::teclas::trocada("ajustes") {
        // Discord, build 74: o I apertado de novo com o mesmo Win segue para o Windows e abre o Configurações de verdade,
        // mas o "Ajustes no lugar do Configurações" o fechava logo (abria e sumia). Esse 2º Win+I é de propósito: fica
        match passo_win_i(st.ajustes_i, down, st.win_combo, shift || ctrl || alt) {
            PassoWinI::Fica(n) => st.ajustes_i = n,
            PassoWinI::ConfiguracoesDoWindows => {
                st.ajustes_i = 3;
                crate::configuracoes::permitir();
            }
        }
    }
    if st.win_down && down && !st.win_combo && vk == 'I' as u32 && !crate::teclas::trocada("ajustes") {
        eat(st);
        post(WM_APP_SETTINGS, 0, 0); // Win+I: o nosso Ajustes do Sistema
        return LRESULT(1);
    }
    if st.win_down && down && win_u_nosso(vk, shift || ctrl || alt, crate::configuracoes::ligado) {
        // issue #350: com o Ajustes no lugar do Configurações, o Win+U ainda abria o do Windows, que piscava até ser
        // trocado. A repetição da tecla segurada também fica aqui
        if !st.win_combo {
            post(WM_APP_SETTINGS, 1, 0);
        }
        eat(st);
        return LRESULT(1);
    }
    if st.win_down && down && (vk == 'A' as u32 || vk == 'N' as u32) && !shift && !ctrl && !alt && !crate::teclas::trocada(if vk == 'A' as u32 { "central" } else { "notificacoes" }) {
        // issue #173: Win+A abre a nossa Central de Controle e Win+N a Central de Notificações (no lugar das
        // Configurações Rápidas e da central do Windows 11). A repetição da tecla segurada também é engolida: com o
        // "!win_combo" do C++ ela passava para o Windows e abria a central dele junto (teste ao vivo, 27/11/2026)
        if !st.win_combo {
            let open_panel = RegisterWindowMessageW(w!("ShellAbrirPainel"));
            post(open_panel, if vk == 'A' as u32 { 9 } else { 10 }, 0);
        }
        eat(st);
        return LRESULT(1);
    }
    if (anim::workspace_anims() || missioncontrol::is_open()) && st.win_down && ctrl && !shift && !alt && (is(VK_LEFT) || is(VK_RIGHT)) {
        if down && st.mac_key_vk != vk {
            post(WM_WORKSPACE_ARROW, usize::from(is(VK_RIGHT)), 0);
        }
        st.mac_key_vk = if down { vk } else { 0 };
        eat(st);
        return LRESULT(1);
    }
    if st.win_down && down && (is(VK_LEFT) || is(VK_RIGHT)) && !ctrl && !shift && !alt {
        // Win+←/→: metade da tela (o encaixe do Windows fica desligado enquanto o Shell roda)
        if !st.win_combo {
            eat(st);
        }
        post(WM_APP_SNAP, vk as usize, 0);
        return LRESULT(1);
    }
    if st.win_down && down && !st.win_combo && !ctrl && !alt && !shift && (is(VK_UP) || is(VK_DOWN)) {
        let fg = GetForegroundWindow();
        if [w!("MacJanela"), w!("MacJanelaLeve"), w!("WacOSZoomWindow")].into_iter().any(|p| !GetPropW(fg, p).is_invalid()) {
            eat(st);
            post(WM_APP_SNAP, vk as usize, 0);
            return LRESULT(1);
        }
    }
    if st.win_down && down && vk == 'Q' as u32 && ctrl && !alt && !crate::teclas::trocada("bloquear") {
        // Ctrl+Win+Q: bloquear (Control+Command+Q do Mac)
        if !st.win_combo {
            eat(st);
        }
        post(WM_APP_LOCK, 0, 0);
        return LRESULT(1);
    }
    if st.win_down && (is(VK_UP) || is(VK_DOWN)) && ctrl && !alt && !shift {
        // Ctrl+Win+↑ / ↓: Mission Control / Exposé do app da frente
        if down && st.mac_key_vk != vk {
            post(if is(VK_UP) { WM_APP_MISSION } else { WM_APP_EXPOSE }, 0, 0);
        }
        st.mac_key_vk = if down { vk } else { 0 };
        if !st.win_combo {
            eat(st);
        }
        return LRESULT(1);
    }
    if st.mac_key_vk != 0 && vk == st.mac_key_vk && !down {
        st.mac_key_vk = 0;
        return LRESULT(1);
    }
    if MAC_KEYS.load(Ordering::Relaxed) && st.win_down && down && (!st.win_combo || st.win_eaten) && (vk == 'Q' as u32 || (vk == 'H' as u32 && !WIN_H_VOZ.load(Ordering::Relaxed)) || vk == 'W' as u32) && !ctrl && !shift && !alt {
        // Win+Q encerra o app da frente, Win+H oculta, Win+W fecha a janela (como Cmd no Mac)
        if st.mac_key_vk != vk {
            post(WM_APP_MACKEY, vk as usize, 0);
        }
        st.mac_key_vk = vk;
        eat(st);
        return LRESULT(1);
    }
    if MAC_KEYS.load(Ordering::Relaxed) && st.win_down && down && k.scanCode == 0x29 && !ctrl && !alt {
        // Win+` (Cmd+` do Mac): a próxima janela do mesmo app, pelo mesmo ciclo do Alt+` (a tecla acima do Tab, scan code
        // 0x29 em qualquer layout; com Shift, para trás). Repetindo a tecla segurada não anda de novo
        if st.mac_key_vk != vk {
            post(WM_APP_CICLA, shift as usize, 0);
        }
        st.mac_key_vk = vk;
        eat(st);
        return LRESULT(1);
    }
    if MAC_KEYS.load(Ordering::Relaxed) && st.win_down && down && vk == 'F' as u32 && !shift && !alt && {
        let mut c = [0u16; 32];
        let f = GetForegroundWindow();
        let n = if f.0.is_null() { 0 } else { GetClassNameW(f, &mut c).max(0) as usize };
        n > 0 && comum::from_w(&c[..n]) == "QuickTimeJanela"
    } {
        // issue #155: Cmd+F e Ctrl+Cmd+F (Win+F e Ctrl+Win+F) põem o QuickTime em tela cheia; antes o Windows ficava
        // com o Win+F (Hub de Comentários) e nada acontecia. O mesmo aviso que o botão de tela cheia manda.
        if st.mac_key_vk != vk {
            let _ = PostMessageW(GetForegroundWindow(), WM_KEYDOWN, WPARAM('F' as usize), LPARAM(1));
        }
        st.mac_key_vk = vk;
        st.win_combo = true;
        st.win_eaten = true;
        return LRESULT(1);
    }
    if st.cap_key != 0 && vk == st.cap_key && !down {
        st.cap_key = 0; // fim do atalho da Captura de Tela: a tecla solta também é nossa
        return LRESULT(1);
    }
    if is(VK_SNAPSHOT) && down && !st.win_down && !alt && !ctrl && CAPTURA_EXE.load(Ordering::Relaxed) && crate::sem_windows::esconder() {
        // Print Screen: a nossa Captura de Tela (os controles, como Shift+Cmd+5) no lugar da Ferramenta de Captura do
        // Windows (esconder_telas_windows; o PrintScreenKeyForSnippingEnabled fica 0). Com Shift: a tela inteira.
        // Alt+PrtSc (só a janela, na área de transferência) segue para o Windows
        if st.cap_key != vk {
            st.cap_key = vk;
            post(WM_APP_CAPTURA, if shift { 3 } else { 5 }, 0);
        }
        return LRESULT(1);
    }
    if st.win_down && down && shift && !alt && ['3' as u32, '4' as u32, '5' as u32, 'S' as u32].contains(&vk) && CAPTURA_EXE.load(Ordering::Relaxed) && !(vk == '5' as u32 && crate::teclas::trocada("captura")) {
        // Win+Shift+3/4/5 e Win+Shift+S: a nossa Captura de Tela; com Ctrl, só área de transferência
        if st.cap_key != vk {
            st.cap_key = vk;
            inject(0xE8, false);
            inject(0xE8, true);
            let kind = if vk == 'S' as u32 { 4 } else { vk - '0' as u32 };
            post(WM_APP_CAPTURA, kind as usize, ctrl as isize);
        }
        return LRESULT(1);
    }
    if st.win_down && down && vk == 'S' as u32 && shift && !ctrl && mesa::standalone() {
        post(WM_APP_WINKEY, 'S' as usize, 0); // Win+Shift+S sem a nossa Captura e sem o Explorador
        return LRESULT(1);
    }
    // Win+E (Finder) e Win+D (mostrar a mesa) são nossos (menos com outro atalho escolhido)
    if st.win_down && down && vk == 'E' as u32 && !shift && !ctrl && !alt && !crate::teclas::trocada("finder") {
        st.finder_held = true;
        eat(st);
        post(WM_APP_WINKEY, vk as usize, 0);
        return LRESULT(1);
    }
    if st.win_down && down && !st.win_combo && vk == 'D' as u32 && !shift && !ctrl && !crate::teclas::trocada("mesa") {
        eat(st);
        post(WM_APP_WINKEY, vk as usize, 0);
        return LRESULT(1);
    }
    if st.win_down && down && !shift && !ctrl && !alt {
        // Win+X: o menu do Mac (winx.rs, winx_mac=1); Win+P: projetar no menu do Mac (projetar.rs, projetar_mac=1)
        match menu_do_win(vk, st.win_combo, crate::winx::ligado, crate::projetar::ligado) {
            MenuDoWin::Abre => {
                eat(st);
                post(WM_APP_WINKEY, vk as usize, 0);
                return LRESULT(1);
            }
            MenuDoWin::Engole => {
                eat(st);
                return LRESULT(1);
            }
            MenuDoWin::Passa => {}
        }
    }
    if st.win_down && down && !st.win_combo && mesa::standalone() && vk == 'R' as u32 {
        eat(st);
        post(WM_APP_WINKEY, vk as usize, 0); // sem o Explorador ninguém trata o Win+R
        return LRESULT(1);
    }
    let falta_win = win_falta_ao_windows(st.win_segurado, st.win_engolido, st.win_eaten);
    if st.win_down && down && (!st.win_combo || falta_win) {
        // combinação do Windows: a tecla Win já foi para ele; esta segue também
        st.win_combo = true;
        st.win_passed = true;
        if falta_win {
            // o Win segurado vai agora ao Windows, antes desta tecla (Win+V, Win+L, Win+.), na ordem certa
            st.win_segurado = false;
            st.win_engolido = false; // o soltar também vai para ele
            inject(st.win_vk, false);
            inject(vk, false);
            return LRESULT(1);
        }
    }
    next()
}
/// O Windows ainda não viu este Win descer e a combinação é dele: o Win segurado na mesa, ou o engolido com o
/// Launchpad/Spotlight aberto (issue #1327: o Win+Shift+S chegava lá só como "S" e era digitado na busca). Se um atalho
/// nosso já usou este Win, ele continua só nosso
fn win_falta_ao_windows(segurado: bool, engolido: bool, usado_por_nos: bool) -> bool {
    segurado || (engolido && !usado_por_nos)
}
#[derive(Debug, PartialEq, Eq)]
enum MenuDoWin {
    Abre,
    Engole,
    Passa,
}
/// issues #162 e #118: Win+X e Win+P com o nosso menu ligado. A repetição da tecla, e o segundo toque com o Win ainda
/// segurado, são engolidos: passando, o Windows abria o menu dele por cima do nosso
fn menu_do_win(vk: u32, win_combo: bool, winx: impl Fn() -> bool, projetar: impl Fn() -> bool) -> MenuDoWin {
    let nosso = (vk == 'X' as u32 && winx()) || (vk == 'P' as u32 && projetar());
    match (nosso, win_combo) {
        (false, _) => MenuDoWin::Passa,
        (true, false) => MenuDoWin::Abre,
        (true, true) => MenuDoWin::Engole,
    }
}
/// issue #568: a ação de um atalho escolhido pelo usuário (código = índice em teclas::ACOES + 1). Só avisos postados:
/// o gancho não pode demorar
fn dispara_acao(a: u8) {
    unsafe {
        let painel = || RegisterWindowMessageW(w!("ShellAbrirPainel"));
        match a {
            a if a >= crate::teclas::PROPRIO => post(WM_APP_PROPRIO, (a - crate::teclas::PROPRIO) as usize, 0),
            1 => post(WM_APP_LAUNCHPAD, 0, 0),
            2 => post(WM_APP_SPOTLIGHT, 0, 0),
            3 => post(WM_APP_MISSION, 0, 0),
            4 => post(WM_APP_SIRI, 0, 0),
            5 => crate::ilha::assistente(),
            6 => post(painel(), 9, 0),
            7 => post(painel(), 10, 0),
            8 => post(WM_APP_SETTINGS, 0, 0),
            9 => post(WM_APP_WINKEY, 'E' as usize, 0),
            10 => post(WM_APP_WINKEY, 'D' as usize, 0),
            11 => post(WM_APP_CAPTURA, 5, 0),
            12 => post(WM_APP_MONITOR, 0, 0),
            13 => post(WM_APP_LOCK, 0, 0),
            14 => post(WM_APP_ESTANTE, 0, 0),
            _ => {}
        }
    }
}
/// a ação do Win sozinho já foi pedida neste aperto? (zera quando o Win desce: o gancho e o vigia do Raw Input marcam)
static WIN_ACAO_FEITA: AtomicBool = AtomicBool::new(false);
fn win_marca_desceu() {
    WIN_ACAO_FEITA.store(false, Ordering::Relaxed);
}
/// a ação do Win sozinho, no máximo UMA vez por aperto. O gancho (soltar do Win), o vigia do Raw Input e o vigia do
/// Iniciar (iniciar_evento) podem ver o mesmo aperto; launchpad::is_open() só vira true quando a thread da interface
/// roda o toggle, então o teste dele não basta e a segunda chamada fechava o que a primeira abriu (ou abria os dois)
fn dispara_win_sozinha() {
    if WIN_ACAO_FEITA.swap(true, Ordering::Relaxed) {
        log_fora("teclado: a ação do Win já foi feita neste aperto; ignorada".into());
        return;
    }
    dispara_acao(crate::teclas::win_sozinha());
}
fn mods_agora() -> bool {
    down_now(VK_CONTROL) || down_now(VK_SHIFT) || down_now(VK_MENU)
}
/// Win que chegou como WM_KEYDOWN a uma janela nossa em foco, sem passar pelo gancho (o vk; 0 = nenhum) e quando
static WIN_JANELA: AtomicU32 = AtomicU32::new(0);
static WIN_JANELA_AT: AtomicU32 = AtomicU32::new(0);
/// quando o gancho viu o Win descer por último (GetTickCount; 0 = nunca)
static GANCHO_WIN_AT: AtomicU32 = AtomicU32::new(0);
/// pedido de 07/12/2026: com a Central de Notificações aberta (janela nossa em primeiro plano), a tecla Windows e a
/// Captura (Win+Shift+S/3/4) iam para o Windows: o gancho do teclado não recebe as teclas enquanto uma janela do Shell
/// está em foco (o mesmo do Spotlight/Launchpad, ver shell::win_no_painel; o log mostra "o gancho do teclado parou de
/// receber as teclas" e "o Iniciar/Pesquisa do Windows abriu com o Win" com a Central aberta). A janela chama isto no
/// WM_KEYDOWN: a tecla muda (0xE8) com o Win apertado (o Windows não abre o Iniciar no soltar) e o aviso ao gancho,
/// que trata as próximas teclas como se tivesse visto o Win descer. A janela tem de sair da frente logo em seguida
/// (as próximas teclas só passam pelo gancho com ela fora). Devolve true se a tecla era o Win e foi tratada.
pub fn win_na_janela(vk: u16) -> bool {
    if vk != VK_LWIN.0 && vk != VK_RWIN.0 {
        return false;
    }
    if !FULL_HOOK.load(Ordering::Relaxed) || bloqueio::active() {
        return false; // a tecla Windows deixada para o Windows (tecla_windows_launchpad=0): como com a janela fechada
    }
    // GitHub #85 (PR #102): com o Raw Input fora do Shell, o gancho vê as teclas com uma janela nossa na frente; se ele
    // já viu este Win descer (o WM_KEYDOWN chega à janela logo depois do gancho, e a repetição da tecla também passa
    // por ele), o Win é dele: nada de tecla muda a mais nem de tirar a janela da frente
    let visto = GANCHO_WIN_AT.load(Ordering::Relaxed);
    if visto != 0 && unsafe { GetTickCount() }.wrapping_sub(visto) < 500 {
        return false;
    }
    inject(0xE8, false);
    inject(0xE8, true);
    WIN_JANELA_AT.store(unsafe { GetTickCount() }, Ordering::Relaxed);
    WIN_JANELA.store(vk as u32, Ordering::Relaxed);
    log_fora("teclado: Win numa janela do Shell em foco (o gancho não a viu); repassado ao gancho".into());
    true
}
/// a tecla do atalho próprio apertada: o soltar dela também é nosso (o app da frente não vê só a metade)
static TECLA_PROPRIA: AtomicU32 = AtomicU32::new(0);
/// log de fora do gancho (escrever no disco dentro dele pode estourar o LowLevelHooksTimeout)
fn log_fora(t: String) {
    std::thread::spawn(move || log!("{t}"));
}
fn poe_gancho() {
    unsafe {
        let velho = KB_HOOK.load(Ordering::Relaxed);
        let h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default(), 0).unwrap_or_default();
        KB_HOOK.store(h.0 as isize, Ordering::Relaxed);
        if velho != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(velho as *mut _)); // já tirado pelo Windows: só falha
        }
    }
}
/// a janela da frente é de um processo elevado (o gancho de um Shell sem elevação não recebe as teclas dela: UIPI)
fn frente_elevada() -> core::result::Result<Option<String>, i32> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
        if pid == 0 {
            return Ok(None);
        }
        // Err: o processo da frente não abriu (o log diz o código; antes isso sumia em silêncio)
        let ph = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => h,
            Err(e) => return Err(e.code().0),
        };
        let mut nome = [0u16; 260];
        let mut n = nome.len() as u32;
        let _ = QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, PWSTR(nome.as_mut_ptr()), &mut n);
        let exe = String::from_utf16_lossy(&nome[..n as usize]).rsplit('\\').next().unwrap_or("").to_string();
        let mut tok = HANDLE::default();
        let mut elevado = false;
        if comum::windows::Win32::System::Threading::OpenProcessToken(ph, comum::windows::Win32::Security::TOKEN_QUERY, &mut tok).is_ok() {
            let mut e = comum::windows::Win32::Security::TOKEN_ELEVATION::default();
            let mut got = 0u32;
            elevado = comum::windows::Win32::Security::GetTokenInformation(tok, comum::windows::Win32::Security::TokenElevation, Some(&mut e as *mut _ as *mut _), 4, &mut got).is_ok() && e.TokenIsElevated != 0;
            let _ = CloseHandle(tok);
        } else {
            elevado = GetLastError() == ERROR_ACCESS_DENIED; // a ficha de um elevado não abre daqui
        }
        let _ = CloseHandle(ph);
        Ok(elevado.then_some(exe))
    }
}
/// Vigia do gancho (pedido de 02/12/2026: o Alt+Tab do Windows aparecia às vezes). O Windows tira um gancho de teclado
/// que demora mais que o LowLevelHooksTimeout UMA vez, sem avisar, e daí em diante o Alt+Tab e a tecla Windows eram dele
/// até reiniciar o Shell. A mesma thread recebe o Raw Input do teclado (chega mesmo com outro app na frente): tecla
/// apertada que chega aqui sem ter passado pelo gancho = gancho fora; ele é posto de novo e o log diz o porquê.
static WIN_SOZINHO: AtomicBool = AtomicBool::new(false);
static ULTIMO_WIN: AtomicU32 = AtomicU32::new(0);
/// issue #1147: quando o Win+Tab foi para o Windows (o Mission Control tem outro atalho); 0 = nunca
static VISAO_DO_WINDOWS_AT: AtomicU32 = AtomicU32::new(0);
/// a Visão de Tarefas que abre em `agora` veio desse Win+Tab (e não do gesto do touchpad)?
fn visao_pedida(pedida_em: u32, agora: u32) -> bool {
    pedida_em != 0 && agora.wrapping_sub(pedida_em) <= 1500
}
/// o Launchpad/Spotlight estava aberto quando o Win desceu: esse Win era para fechar, não para abrir de novo
static PAINEL_NO_WIN: AtomicBool = AtomicBool::new(false);
/// pedido de 02/12/2026 ("remova o atalho do próprio Windows para abrir o Iniciar"): com a tecla Windows do WacOS, o
/// Iniciar/Pesquisa do Windows que vier à frente até 1,5 s depois de um Win sozinho é fechado na hora; se nem o
/// Launchpad nem o Spotlight abriu (o gancho não viu a tecla), a ação do Win é feita aqui
/// pedido de 02/12/2026: no modo escuro de apps do Windows, o Painel de Controle NVIDIA marca o diálogo da lista "Select a
/// Task" (filho #32770) como janela em camadas e nunca lhe dá opacidade, e ele sai todo preto. Dar opacidade total a esses
/// filhos em camadas faz a lista aparecer (testado: SetLayeredWindowAttributes de fora funciona)
unsafe fn conserta_nvidia(top: HWND) {
    unsafe extern "system" fn filho(h: HWND, _: LPARAM) -> BOOL {
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let st = GetWindowLongW(h, GWL_STYLE) as u32;
        if ex & WS_EX_LAYERED.0 != 0 && st & WS_CHILD.0 != 0 {
            let (mut k, mut a, mut f) = (COLORREF(0), 0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            if GetLayeredWindowAttributes(h, Some(&mut k), Some(&mut a), Some(&mut f)).is_err() || (f.0 & LWA_ALPHA.0 != 0 && a == 0) {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
                let _ = RedrawWindow(h, None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME);
            }
        }
        TRUE
    }
    let _ = EnumChildWindows(top, Some(filho), LPARAM(0));
}
fn e_alt_tab_windows(alt_tab_win: bool, alt_down: bool, alt_tab_raw_at: u32, now: u32) -> bool {
    alt_tab_win || alt_down || (alt_tab_raw_at != 0 && now.wrapping_sub(alt_tab_raw_at) < 1500)
}
#[cfg(test)]
#[test]
fn e_alt_tab_windows_reconhece_flag_alt_e_raw_input() {
    assert!(e_alt_tab_windows(true, false, 0, 100));
    assert!(e_alt_tab_windows(false, true, 0, 100));
    assert!(e_alt_tab_windows(false, false, 100, 1599));
    assert!(!e_alt_tab_windows(false, false, 100, 1600));
    assert!(!e_alt_tab_windows(false, false, 0, 100));
    // tick wraparound
    assert!(e_alt_tab_windows(false, false, u32::MAX - 500, 200));
    assert!(!e_alt_tab_windows(false, false, u32::MAX - 500, 1500));
}
unsafe extern "system" fn iniciar_evento(_: HWINEVENTHOOK, _ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != 0 || h.0.is_null() {
        return;
    }
    {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if crate::apps::exe_of_pid(pid).to_lowercase().ends_with("nvcplui.exe") {
            conserta_nvidia(h);
            let hh = h.0 as isize;
            std::thread::spawn(move || {
                for _ in 0..3 {
                    std::thread::sleep(std::time::Duration::from_millis(700)); // a lista é criada um pouco depois
                    conserta_nvidia(HWND(hh as *mut _));
                }
            });
            return;
        }
    }
    if !FULL_HOOK.load(Ordering::Relaxed) {
        return;
    }
    // Visão de Tarefas do Windows (Win+Tab / gesto de 3 dedos para cima): XamlExplorerHostIslandWindow em tela inteira.
    // Fecha ela imediatamente e abre o Mission Control do WacOS (evita sobreposição e engasgo do fundo)
    // O Alt+Tab do Windows usa a mesma janela: com ele em uso (voltando para um jogo) não é a Visão de Tarefas
    if shell::class_name(h) == "XamlExplorerHostIslandWindow" && !crate::jogo::na_frente() && !e_alt_tab_windows(ALT_TAB_WIN.load(Ordering::Relaxed), down_now(VK_MENU), ALT_TAB_RAW_AT.load(Ordering::Relaxed), GetTickCount()) && !visao_pedida(VISAO_DO_WINDOWS_AT.load(Ordering::Relaxed), GetTickCount()) {
        let mut wr = RECT::default();
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowRect(h, &mut wr).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool()
            && wr.right - wr.left >= (mi.rcMonitor.right - mi.rcMonitor.left) - 20
            && wr.bottom - wr.top >= (mi.rcMonitor.bottom - mi.rcMonitor.top) - 20
        {
            static TASKVIEW_AT: AtomicU32 = AtomicU32::new(0);
            let agora = GetTickCount();
            if agora.wrapping_sub(TASKVIEW_AT.load(Ordering::Relaxed)) > 700 {
                TASKVIEW_AT.store(agora, Ordering::Relaxed);
                log_fora("teclado: Visão de Tarefas do Windows substituída pelo Mission Control".into());
                inject(VK_ESCAPE.0 as u32, false);
                inject(VK_ESCAPE.0 as u32, true);
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_millis(45));
                    post(WM_APP_MISSION, 0, 0);
                });
            }
            return;
        }
    }
    if GetTickCount().wrapping_sub(ULTIMO_WIN.load(Ordering::Relaxed)) > 1500 {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    let exe = crate::apps::exe_of_pid(pid).to_lowercase();
    if !crate::spotlight::e_iniciar_windows(&exe) {
        return;
    }
    ULTIMO_WIN.store(0, Ordering::Relaxed);
    log_fora("teclado: o Iniciar/Pesquisa do Windows abriu com o Win; fechado".into());
    if !PAINEL_NO_WIN.load(Ordering::Relaxed) && !crate::launchpad::is_open() && !crate::spotlight::is_open() {
        // uma vez por aperto (#122), e só depois que o Iniciar do Windows saiu da frente (#183): a vez é marcada já,
        // para outro vigia do mesmo aperto não disparar enquanto o Iniciar fecha
        if !WIN_ACAO_FEITA.swap(true, Ordering::Relaxed) {
            let acao = crate::teclas::win_sozinha();
            crate::spotlight::fecha_iniciar_windows_e(move || dispara_acao(acao));
        } else {
            log_fora("teclado: a ação do Win já foi feita neste aperto; ignorada".into());
            crate::spotlight::fecha_iniciar_windows();
        }
    } else {
        crate::spotlight::fecha_iniciar_windows();
    }
}
/// GitHub #85 (PR #102, qivarnq3g): uma tecla vista pelo Raw Input do processo vigia (--teclado-vigia), repassada à
/// janela ShellVigiaTeclado da thread do gancho. `t` é o GetMessageTime do WM_INPUT lá
unsafe fn trata_tecla_crua(vkey: u16, solta: bool, dispositivo_real: bool, t: u32) {
    // pedido de 02/12/2026: o Win sozinho (desceu e subiu sem outra tecla), visto pelo Raw Input mesmo quando o gancho não
    // o viu. O vigia do Iniciar (iniciar_evento) fecha o Iniciar/Pesquisa do Windows que abrir logo depois dele
    if vkey != 0xFF && vkey != 0xE8 {
        let e_win = vkey == VK_LWIN.0 || vkey == VK_RWIN.0;
        if e_win && !solta {
            if !WIN_SOZINHO.swap(true, Ordering::Relaxed) {
                win_marca_desceu();
                PAINEL_NO_WIN.store(crate::launchpad::is_open() || crate::spotlight::is_open(), Ordering::Relaxed);
            }
        } else if e_win && solta {
            if WIN_SOZINHO.swap(false, Ordering::Relaxed) {
                ULTIMO_WIN.store(GetTickCount(), Ordering::Relaxed);
                // o Win que desceu numa janela nossa (win_na_janela) e nem o soltar passou pelo gancho (o gancho roda
                // antes do Raw Input da mesma tecla e teria tirado o aviso): a ação do Win sozinho é feita daqui
                if WIN_JANELA.swap(0, Ordering::Relaxed) != 0 && GetTickCount().wrapping_sub(WIN_JANELA_AT.load(Ordering::Relaxed)) <= 1500 {
                    dispara_win_sozinha();
                }
            }
        } else if !solta {
            WIN_SOZINHO.store(false, Ordering::Relaxed);
        }
    }
    if solta && (vkey == VK_LMENU.0 || vkey == VK_RMENU.0 || vkey == VK_MENU.0) {
        ALT_TAB_WIN.store(false, Ordering::Relaxed);
    }
    // teclas falsas (0xFF) e as nossas injetadas (a tecla muda 0xE8) não contam
    if solta || vkey == 0xFF || vkey == 0xE8 || !dispositivo_real {
        return;
    }
    let alt_tab = vkey == VK_TAB.0 && GetAsyncKeyState(VK_MENU.0 as i32) < 0;
    let agora = GetTickCount();
    if alt_tab {
        ALT_TAB_RAW_AT.store(agora.max(1), Ordering::Relaxed);
        // só com o seletor do Mac desligado o Alt+Tab é do Windows: marcar sempre mandava o 2º Tab (Alt ainda segurado)
        // para o seletor do Windows em vez do nosso
        if !SELETOR_MAC.load(Ordering::Relaxed) && !ALT_TAB.load(Ordering::Relaxed) {
            ALT_TAB_WIN.store(true, Ordering::Relaxed);
        }
    }
    let visto = GANCHO_VISTO.load(Ordering::Relaxed);
    // o gancho roda antes do Raw Input desta mesma tecla (o Windows só segue com a tecla depois dos ganchos): visto há
    // mais de 300 ms = não passou por ele
    if (t.wrapping_sub(visto) as i32) <= 300 {
        return;
    }
    // build-63 (#539 #530 #535): repor o gancho a cada duas teclas perdidas punha o WacOS na frente de outras
    // ferramentas com gancho próprio (ExplorerPatcher, PowerToys, AutoHotkey), que comem algumas teclas antes dele, e a
    // tecla Windows virava Launchpad + Iniciar. Agora só um gancho morto de verdade é reposto: 8+ teclas físicas seguidas,
    // ao longo de 2 s ou mais, sem o gancho ver nenhuma tecla nesse tempo
    static FALTAS: AtomicU32 = AtomicU32::new(0);
    static FALTA_DESDE: AtomicU32 = AtomicU32::new(0);
    static VISTO_NA_1A: AtomicU32 = AtomicU32::new(0);
    static ULT_LOG: AtomicU32 = AtomicU32::new(0);
    static ULT_POS: AtomicU32 = AtomicU32::new(0);
    let elevada = frente_elevada();
    if let Err(codigo) = elevada {
        if alt_tab && agora.wrapping_sub(ULT_LOG.load(Ordering::Relaxed)) > 10000 {
            ULT_LOG.store(agora, Ordering::Relaxed);
            log_fora(format!("teclado: não consegui abrir o processo da janela da frente (erro {codigo:#010X}); o Alt+Tab pode ser o do Windows"));
        }
    }
    if let Ok(Some(exe)) = elevada {
        FALTAS.store(0, Ordering::Relaxed);
        if alt_tab && agora.wrapping_sub(ULT_LOG.load(Ordering::Relaxed)) > 10000 {
            ULT_LOG.store(agora, Ordering::Relaxed);
            log_fora(format!("teclado: {exe} (de administrador) na frente: o Windows não passa as teclas dela ao Shell; o Alt+Tab foi o do Windows"));
        }
        return;
    }
    // a sequência recomeça se o gancho viu qualquer tecla desde a primeira falta (então ele está vivo)
    if FALTAS.load(Ordering::Relaxed) == 0 || VISTO_NA_1A.load(Ordering::Relaxed) != visto {
        FALTAS.store(0, Ordering::Relaxed);
        FALTA_DESDE.store(t, Ordering::Relaxed);
        VISTO_NA_1A.store(visto, Ordering::Relaxed);
    }
    let f = FALTAS.fetch_add(1, Ordering::Relaxed) + 1;
    // build-65: o Win físico que não passou pelo gancho vai inteiro para o Windows e abre o Iniciar junto com o
    // Launchpad/Spotlight; quem só aperta o Win nunca chegava às 8 teclas: um Win perdido já repõe (a cada 10 s no máximo)
    let win = vkey == VK_LWIN.0 || vkey == VK_RWIN.0;
    let morto = (f >= 8 && t.wrapping_sub(FALTA_DESDE.load(Ordering::Relaxed)) >= 2000 && agora.wrapping_sub(ULT_POS.load(Ordering::Relaxed)) > 30000)
        || (win && agora.wrapping_sub(ULT_POS.load(Ordering::Relaxed)) > 10000)
        || (alt_tab && SELETOR_MAC.load(Ordering::Relaxed) && agora.wrapping_sub(ULT_POS.load(Ordering::Relaxed)) > 10000);
    if morto {
        ULT_POS.store(agora, Ordering::Relaxed);
        FALTAS.store(0, Ordering::Relaxed);
        poe_gancho();
        GANCHO_VISTO.store(agora, Ordering::Relaxed);
        log_fora(format!("teclado: o gancho do teclado parou de receber as teclas ({f} seguidas sem ele): posto de novo"));
    }
}
/// a tecla crua no wParam do WM_APP_TECLA_CRUA: vk nos 16 bits de baixo, bit 16 = soltou, bit 17 = teclado de verdade
fn empacota_tecla(vkey: u16, solta: bool, real: bool) -> usize {
    (vkey as usize) | ((solta as usize) << 16) | ((real as usize) << 17)
}
fn desempacota_tecla(w: usize) -> (u16, bool, bool) {
    ((w & 0xFFFF) as u16, w & (1 << 16) != 0, w & (1 << 17) != 0)
}
/// a janela ShellVigiaTeclado (thread do gancho) recebe do processo vigia as teclas vistas pelo Raw Input
unsafe extern "system" fn vigia_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_APP_TECLA_CRUA {
        let (vkey, solta, real) = desempacota_tecla(w_.0);
        trata_tecla_crua(vkey, solta, real, l.0 as u32);
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w_, l)
}
/// o evento que manda o processo vigia do teclado sair (sinalizado no restore e no fim da thread do gancho)
static VIGIA_TECLADO_FIM: AtomicIsize = AtomicIsize::new(0);
fn para_vigia_teclado() {
    let ev = VIGIA_TECLADO_FIM.swap(0, Ordering::Relaxed);
    if ev != 0 {
        unsafe {
            let h = HANDLE(ev as *mut _);
            let _ = SetEvent(h);
            let _ = CloseHandle(h);
        }
    }
}
/// GitHub #85 (PR #102, qivarnq3g): no Windows 11, um processo que registra o Raw Input do teclado e tem o
/// WH_KEYBOARD_LL deixa de receber as teclas no gancho enquanto uma janela dele está na frente (a mesa, o Spotlight, o
/// Launchpad, as Centrais): os atalhos iam para o Windows. O Raw Input (o vigia do gancho, acima) fica num outro
/// WacOSShell.exe (--teclado-vigia <pid> <janela>), sem janela que possa ir à frente e sem gancho, que repassa cada
/// tecla para a janela ShellVigiaTeclado deste processo
unsafe fn abre_vigia_teclado(v: HWND) {
    let pid = GetCurrentProcessId();
    let nome = wz(&format!("ShellTecladoVigiaFim-{pid}"));
    match CreateEventW(None, true, false, pc(&nome)) {
        Ok(ev) => {
            let velho = VIGIA_TECLADO_FIM.swap(ev.0 as isize, Ordering::Relaxed);
            if velho != 0 {
                let _ = CloseHandle(HANDLE(velho as *mut _));
            }
        }
        Err(_) => log_fora("teclado: sem o evento de fim do vigia do teclado (ele sai com o Shell)".into()),
    }
    let Ok(exe) = std::env::current_exe() else { return };
    use std::os::windows::process::CommandExt;
    if let Err(e) = std::process::Command::new(&exe).arg("--teclado-vigia").arg(pid.to_string()).arg((v.0 as usize).to_string()).creation_flags(0x0800_0000).spawn() {
        log_fora(format!("teclado: sem o vigia do gancho (--teclado-vigia não abriu: {e})"));
    }
}
fn args_vigia_teclado(args: &[String]) -> Option<(u32, usize)> {
    let i = args.iter().position(|a| a == "--teclado-vigia")?;
    let pid: u32 = args.get(i + 1)?.parse().ok()?;
    let janela: usize = args.get(i + 2)?.parse().ok()?;
    (pid != 0 && janela != 0).then_some((pid, janela))
}
static VIGIA_TECLADO_ALVO: AtomicIsize = AtomicIsize::new(0);
/// no processo vigia: o WM_INPUT do teclado vai, empacotado, para a janela ShellVigiaTeclado do Shell
unsafe extern "system" fn vigia_teclado_filho_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m != WM_INPUT {
        return DefWindowProcW(h, m, w_, l);
    }
    let mut buf = [0u64; 8];
    let mut n = std::mem::size_of_val(&buf) as u32;
    let hdr = std::mem::size_of::<RAWINPUTHEADER>() as u32;
    let need_kb = hdr + std::mem::size_of::<comum::windows::Win32::UI::Input::RAWKEYBOARD>() as u32;
    if GetRawInputData(HRAWINPUT(l.0 as *mut _), RID_INPUT, Some(buf.as_mut_ptr() as *mut _), &mut n, hdr) != u32::MAX && n >= hdr {
        let ri = std::ptr::read_unaligned(buf.as_ptr() as *const RAWINPUT);
        if ri.header.dwType == RIM_TYPEKEYBOARD.0 && n >= need_kb {
            let kb = ri.data.keyboard;
            if kb.VKey != 0xFF && kb.VKey != 0xE8 {
                let solta = kb.Flags as u32 & RI_KEY_BREAK != 0;
                let alvo = HWND(VIGIA_TECLADO_ALVO.load(Ordering::Relaxed) as *mut _);
                let t = GetMessageTime() as u32;
                if PostMessageW(alvo, WM_APP_TECLA_CRUA, WPARAM(empacota_tecla(kb.VKey, solta, !ri.header.hDevice.0.is_null())), LPARAM(t as isize)).is_err() && !IsWindow(alvo).as_bool() {
                    PostQuitMessage(0); // a janela do Shell sumiu
                }
            }
        }
    }
    DefWindowProcW(h, m, w_, l) // o WM_INPUT precisa do DefWindowProc para o sistema limpar
}
/// WacOSShell.exe --teclado-vigia <pid> <janela>: o Raw Input do teclado fora do processo do Shell (ver abre_vigia_teclado).
/// Sai quando o Shell avisa (evento), quando o processo dele termina (até caído) ou quando a janela dele some
pub fn vigia_teclado(args: &[String]) -> bool {
    if !args.iter().any(|a| a == "--teclado-vigia") {
        return false;
    }
    let Some((pid, alvo_raw)) = args_vigia_teclado(args) else { return true };
    unsafe {
        let Ok(proc_) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let alvo = HWND(alvo_raw as *mut _);
        // a janela tem de ser do Shell que abriu este vigia (o número de uma janela pode ser reaproveitado)
        let alvo_vale = || {
            let mut dono = 0u32;
            IsWindow(alvo).as_bool() && {
                GetWindowThreadProcessId(alvo, Some(&mut dono));
                dono == pid
            }
        };
        if !alvo_vale() {
            let _ = CloseHandle(proc_);
            return true;
        }
        let nome = wz(&format!("ShellTecladoVigiaFim-{pid}"));
        let ev = OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, pc(&nome)).ok();
        let hi = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(vigia_teclado_filho_proc), hInstance: hi, lpszClassName: w!("ShellVigiaTecladoFilho"), ..Default::default() });
        if let Ok(hw) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("ShellVigiaTecladoFilho"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hi, None) {
            VIGIA_TECLADO_ALVO.store(alvo.0 as isize, Ordering::Relaxed);
            let d = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_INPUTSINK, hwndTarget: hw };
            if RegisterRawInputDevices(&[d], std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_ok() {
                let mut hs = vec![proc_];
                if let Some(e) = ev {
                    hs.push(e);
                }
                let n = hs.len() as u32;
                'vigia: loop {
                    let r = MsgWaitForMultipleObjects(Some(&hs), false, 1000, QS_ALLINPUT);
                    if r == WAIT_TIMEOUT {
                        if !alvo_vale() {
                            break;
                        }
                        continue;
                    }
                    if r.0 != WAIT_OBJECT_0.0 + n {
                        break; // o Shell saiu, avisou o fim, ou a espera falhou
                    }
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        if m.message == WM_QUIT {
                            break 'vigia;
                        }
                        DispatchMessageW(&m);
                    }
                }
                let tira = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_REMOVE, hwndTarget: HWND::default() };
                let _ = RegisterRawInputDevices(&[tira], std::mem::size_of::<RAWINPUTDEVICE>() as u32);
            }
            let _ = DestroyWindow(hw);
        }
        if let Some(e) = ev {
            let _ = CloseHandle(e);
        }
        let _ = CloseHandle(proc_);
    }
    true
}
fn key_thread() {
    shell::thread_de_gancho();
    poe_gancho();
    unsafe {
        // o vigia do Iniciar do Windows (pedido de 02/12/2026) numa thread só dele: a cada troca de janela da frente ele
        // pergunta o programa dela, e isso na thread do gancho do teclado o atrasava (o Windows pulava a tecla seguinte)
        std::thread::spawn(|| {
            let _ = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(iniciar_evento), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        });
        let hi = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(vigia_proc), hInstance: hi, lpszClassName: w!("ShellVigiaTeclado"), ..Default::default() });
        // GitHub #85: o Raw Input do teclado NÃO é registrado neste processo (com ele, o gancho não recebe as teclas com
        // uma janela do Shell na frente); quem o lê é o processo vigia, que repassa as teclas a esta janela
        if let Ok(v) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("ShellVigiaTeclado"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hi, None) {
            if !QUITTING.load(Ordering::Relaxed) {
                abre_vigia_teclado(v);
            }
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
        para_vigia_teclado();
        let h = KB_HOOK.load(Ordering::Relaxed);
        if h != 0 {
            let _ = UnhookWindowsHookEx(HHOOK(h as *mut _));
        }
    }
}
/// a barra do Explorador existe (escondida ou não): é ela quem recebe as teclas de som (WM_APPCOMMAND) e muta
fn explorador_trata_teclas() -> bool {
    unsafe {
        let me = GetCurrentProcessId();
        let mut h = HWND::default();
        loop {
            h = FindWindowExW(None, h, w!("Shell_TrayWnd"), PCWSTR::null()).unwrap_or_default();
            if h.0.is_null() {
                return false;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != me {
                return true;
            }
        }
    }
}
// ---- barra de tarefas do Windows: escondida enquanto o Shell roda
fn is_win_bar(h: HWND) -> bool {
    let c = shell::class_name(h);
    (c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd") && !apps::is_shell_window(h)
}
/// GitHub #14: barra_windows_secundaria (padrão desligado): as barras do Windows dos outros monitores ficam à vista (a
/// principal continua escondida) e o Dock fica só no monitor principal
pub fn barra_secundaria() -> bool {
    shell::setting("barra_windows_secundaria", "0") == "1"
}
/// a barra do Windows que o Shell esconde (a principal sempre; as dos outros monitores, menos com barra_secundaria)
fn esconder_barra(h: HWND) -> bool {
    is_win_bar(h) && !(barra_secundaria() && shell::class_name(h) == "Shell_SecondaryTrayWnd")
}
/// GitHub #14: a barra do Windows visível neste monitor (não o principal), para a área de trabalho respeitar
fn barra_windows_em(hm: HMONITOR) -> Option<RECT> {
    if !barra_secundaria() {
        return None;
    }
    unsafe {
        let mut h = FindWindowExW(None, None, w!("Shell_SecondaryTrayWnd"), None).unwrap_or_default();
        while !h.0.is_null() {
            let mut r = RECT::default();
            if IsWindowVisible(h).as_bool() && !apps::is_shell_window(h) && MonitorFromWindow(h, MONITOR_DEFAULTTONULL) == hm && GetWindowRect(h, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
                return Some(r);
            }
            h = FindWindowExW(None, h, w!("Shell_SecondaryTrayWnd"), None).unwrap_or_default();
        }
    }
    None
}
/// GitHub #14: barra_windows_secundaria mudou no Ajustes: as barras dos outros monitores aparecem ou somem na hora
fn sync_barra_secundaria() {
    static ULT: Mutex<Option<bool>> = Mutex::new(None);
    let agora = barra_secundaria();
    let antes = ULT.lock().unwrap().replace(agora);
    if antes.is_none() || antes == Some(agora) || shell::foto() {
        return;
    }
    if agora {
        secondary_taskbars_on();
        let mut v = HIDDEN_BARS.lock().unwrap();
        v.retain(|&x| {
            let h = HWND(x as *mut _);
            if unsafe { IsWindow(h).as_bool() } && shell::class_name(h) == "Shell_SecondaryTrayWnd" {
                unsafe {
                    let _ = ShowWindowAsync(h, SW_SHOWNOACTIVATE);
                }
                return false;
            }
            true
        });
    } else {
        secondary_taskbars_off();
        hide_taskbars();
    }
    log!("barra do Windows nos outros monitores: {} pelo Ajustes", if agora { "à vista" } else { "escondida" });
}
/// as barras do Windows abertas, pela classe. O EnumWindows lia a classe de todas as janelas (centenas) a cada segundo
fn barras_do_windows() -> Vec<HWND> {
    let mut v = Vec::new();
    for classe in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut h = HWND::default();
        while let Ok(x) = unsafe { FindWindowExW(None, h, classe, None) } {
            if x.0.is_null() || v.contains(&x) {
                break;
            }
            v.push(x);
            h = x;
        }
    }
    v
}
#[cfg(test)]
#[test]
fn finds_the_same_taskbars_as_a_full_window_scan() {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let c = shell::class_name(h);
        if c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd" {
            (*(l.0 as *mut Vec<isize>)).push(h.0 as isize);
        }
        TRUE
    }
    let mut todas: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut todas as *mut _ as isize));
    }
    let mut achadas: Vec<isize> = barras_do_windows().iter().map(|h| h.0 as isize).collect();
    todas.sort();
    achadas.sort();
    assert_eq!(achadas, todas);
}
fn hide_taskbars() {
    for h in barras_do_windows() {
        if esconder_barra(h) {
            // sem esperar o Explorador: travado ou subindo, ele segurava o Shell aqui
            unsafe {
                if IsWindowVisible(h).as_bool() {
                    let _ = ShowWindowAsync(h, SW_HIDE);
                }
            }
            let mut v = HIDDEN_BARS.lock().unwrap();
            if !v.contains(&(h.0 as isize)) {
                v.push(h.0 as isize);
            }
        }
    }
}
/// a barra que o Explorador mostra de novo some na hora (issue #40)
unsafe extern "system" fn on_barra_windows(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || QUITTING.load(Ordering::Relaxed) || h.0.is_null() {
        return;
    }
    if !esconder_barra(h) {
        som::osd_mostrado(h);
        return;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid == GetCurrentProcessId() {
        return;
    }
    let _ = ShowWindowAsync(h, SW_HIDE);
    let mut v = HIDDEN_BARS.lock().unwrap();
    if !v.contains(&(h.0 as isize)) {
        v.push(h.0 as isize);
    }
}
// #1380: o Explorer decide a ordem da barra em relação à janela em tela cheia.
// Só devolva a visibilidade, sem ativar, levantar ou redimensionar a barra.
fn mostrar_barra_flags(pid: u32, nosso: u32, classe: &str) -> Option<SET_WINDOW_POS_FLAGS> {
    if pid == 0 || pid == nosso || !matches!(classe, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
        return None;
    }
    Some(SWP_SHOWWINDOW | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS)
}

unsafe fn mostrar_barra_windows(h: HWND) {
    // O Explorer pode ter reiniciado e o antigo HWND agora ser de outro app.
    let mut pid = 0;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if let Some(flags) = mostrar_barra_flags(pid, GetCurrentProcessId(), &shell::class_name(h)) {
        if SetWindowPos(h, None, 0, 0, 0, 0, flags).is_err() {
            let _ = ShowWindowAsync(h, SW_SHOWNA);
        }
    }
}

#[test]
fn devolver_barra_sem_mudar_ordem_ou_foco() {
    for classe in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let flags = mostrar_barra_flags(1, 2, classe).unwrap();
        assert!(flags.contains(SWP_SHOWWINDOW | SWP_NOZORDER | SWP_NOACTIVATE));
        assert!(flags.contains(SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS));
        assert!(mostrar_barra_flags(2, 2, classe).is_none());
        assert!(mostrar_barra_flags(0, 2, classe).is_none());
    }
    assert!(mostrar_barra_flags(1, 2, "Notepad").is_none());
}

fn show_taskbars() {
    unsafe {
        for h in HIDDEN_BARS.lock().unwrap().drain(..) {
            mostrar_barra_windows(HWND(h as *mut _));
        }
        // issue #37: o Explorador que reiniciou com o Shell aberto cria uma barra nova: toda barra escondida volta
        unsafe extern "system" fn cb(h: HWND, _: LPARAM) -> BOOL {
            if !IsWindowVisible(h).as_bool() {
                mostrar_barra_windows(h);
            }
            TRUE
        }
        let _ = EnumWindows(Some(cb), LPARAM(0));
    }
}
fn tell_explorer_tray() {
    std::thread::spawn(|| unsafe {
        unsafe extern "system" fn cb(h: HWND, _: LPARAM) -> BOOL {
            if shell::class_name(h) == "Shell_TrayWnd" && !apps::is_shell_window(h) {
                let _ = SendMessageTimeoutW(h, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("TraySettings").0 as isize), SMTO_ABORTIFHUNG, 1000, None);
            }
            TRUE
        }
        let _ = EnumWindows(Some(cb), LPARAM(0));
    });
}
fn estado_da_barra(set: bool, estado: usize) -> usize {
    let mut d = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, lParam: LPARAM(estado as isize), ..Default::default() };
    unsafe { SHAppBarMessage(if set { ABM_SETSTATE } else { ABM_GETSTATE }, &mut d) }
}
/// issue #37: barra do Windows em "ocultar automaticamente" brigava pela área de trabalho: desligado enquanto o Shell roda
fn ocultar_automatico_off() {
    if shell::foto() {
        return;
    }
    let st = estado_da_barra(false, 0);
    if st & ABS_AUTOHIDE as usize == 0 {
        return;
    }
    if shell::setting("barra_windows_ocultar_antes", "").is_empty() {
        shell::set_setting("barra_windows_ocultar_antes", &st.to_string());
    }
    estado_da_barra(true, st & !(ABS_AUTOHIDE as usize));
    log!("barra do Windows: ocultar automaticamente desligado enquanto o Shell roda (estado {st})");
}
fn ocultar_automatico_restore() {
    let before = shell::setting("barra_windows_ocultar_antes", "");
    if before.is_empty() {
        return;
    }
    estado_da_barra(true, before.parse().unwrap_or(0));
    shell::set_setting("barra_windows_ocultar_antes", "");
    log!("barra do Windows: ocultar automaticamente devolvido (estado {before})");
}
fn reg_dword(key: &str, name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut cb = 4u32;
    let (k, n) = (wz(key), wz(name));
    unsafe { RegGetValueW(HKEY_CURRENT_USER, pc(&k), pc(&n), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut cb)).ok().ok()? };
    Some(v)
}
fn set_reg_dword(key: &str, name: &str, v: u32) -> bool {
    let (k, n) = (wz(key), wz(name));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, pc(&k), pc(&n), REG_DWORD.0, Some(&v as *const _ as *const _), 4).is_ok() }
}
/// barra do Windows nos outros monitores: desliga "Mostrar a barra de tarefas em todos os monitores" enquanto o Shell
/// roda (MMTaskbarEnabled); o valor de antes fica em ajustes.txt e volta ao sair
fn secondary_taskbars_off() {
    ocultar_automatico_off();
    let had = reg_dword(MM_KEY, "MMTaskbarEnabled");
    if had == Some(0) {
        return;
    }
    if shell::setting("barra_windows_monitores_antes", "").is_empty() {
        shell::set_setting("barra_windows_monitores_antes", &had.map(|v| v.to_string()).unwrap_or_else(|| "x".into()));
    }
    if set_reg_dword(MM_KEY, "MMTaskbarEnabled", 0) {
        log!("registro: MMTaskbarEnabled = 0 (antes: {:?}) - barra do Windows só no monitor principal", had);
        tell_explorer_tray();
    }
}
/// GitHub #14: com barra_windows_secundaria, "Mostrar a barra de tarefas em todos os monitores" fica ligado enquanto o
/// Shell roda (o valor de antes fica guardado como no secondary_taskbars_off e volta ao sair)
fn secondary_taskbars_on() {
    ocultar_automatico_off();
    let had = reg_dword(MM_KEY, "MMTaskbarEnabled");
    if had == Some(1) {
        return;
    }
    if shell::setting("barra_windows_monitores_antes", "").is_empty() {
        shell::set_setting("barra_windows_monitores_antes", &had.map(|v| v.to_string()).unwrap_or_else(|| "x".into()));
    }
    if set_reg_dword(MM_KEY, "MMTaskbarEnabled", 1) {
        log!("registro: MMTaskbarEnabled = 1 (antes: {:?}) - barra do Windows nos outros monitores (GitHub #14)", had);
        tell_explorer_tray();
    }
}
fn secondary_taskbars_restore() {
    ocultar_automatico_restore();
    let before = shell::setting("barra_windows_monitores_antes", "");
    if before.is_empty() {
        return;
    }
    if before == "x" {
        let (k, n) = (wz(MM_KEY), wz("MMTaskbarEnabled"));
        unsafe {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, pc(&k), pc(&n));
        }
    } else {
        set_reg_dword(MM_KEY, "MMTaskbarEnabled", before.parse().unwrap_or(1));
    }
    shell::set_setting("barra_windows_monitores_antes", "");
    log!("registro: MMTaskbarEnabled devolvido ({before})");
    tell_explorer_tray();
}
fn session_refresh_active() -> bool {
    refresh_pending(SESSION_REFRESH_UNTIL.load(Ordering::Relaxed), unsafe { GetTickCount() })
}
fn refresh_pending(until: u32, now: u32) -> bool {
    until != 0 && until.wrapping_sub(now) as i32 > 0
}

fn remember_work(hm: HMONITOR, r: RECT) {
    let v = LAST_WORK.get();
    if let Some(i) = v.iter().position(|a| a.0 == hm.0 as isize) {
        v[i].1 = r;
    } else {
        v.push((hm.0 as isize, r));
    }
}

/// Chamado nas notificações WTS_SESSION_LOCK/UNLOCK e ao acordar. O Dock pode levar alguns segundos
/// para se registrar novamente; durante esse intervalo a última área estável vale mais que o rc de animação.
pub fn refresh_after_session_change() {
    SESSION_REFRESH_UNTIL.store(unsafe { GetTickCount().wrapping_add(15_000) }, Ordering::Relaxed);
    log!("área de trabalho: aguardando o Dock se registrar de novo (15 s)");
    apply_work_area();
    unsafe extern "system" fn fim(h: HWND, _: u32, id: usize, _: u32) {
        let _ = KillTimer(h, id);
        if session_refresh_active() {
            SetTimer(h, id, 500, Some(fim));
        } else {
            // O Dock já teve tempo para terminar o registro e a animação. Recalcular agora aplica
            // a última faixa recebida e evita deixar a posição anterior presa indefinidamente.
            log!("área de trabalho: fim da espera do Dock; aplicando a faixa atual");
            apply_work_area();
        }
    }
    let h = msg();
    if !h.0.is_null() {
        unsafe { SetTimer(h, 0x181, 500, Some(fim)); }
    }
}

/// a área de trabalho de um monitor: a barra de menus em cima e o Dock na borda dele
pub fn work_area_for(hm: HMONITOR) -> RECT {
    unsafe {
        let mydock = crate::mydockfinder::running();
        if session_refresh_active() && !mydock {
            if let Some((_, r)) = LAST_WORK.get().iter().find(|a| a.0 == hm.0 as isize) {
                return *r;
            }
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return RECT::default();
        }
        let mut want = mi.rcMonitor;
        want.top += menubar::reserved_on(hm);
        if dock::on_monitor(hm) {
            let r = dock::reserved_on(hm); // PR #355: o Dock de cada monitor
            match dock::posicao() {
                1 => want.left += r,
                2 => want.right -= r,
                _ => want.bottom -= r.max(menubar::reserved_bottom(hm)),
            }
        }
        // GitHub #14: a barra do Windows que fica à vista num monitor secundário guarda a borda dela
        if mi.dwFlags & MONITORINFOF_PRIMARY == 0 {
            if let Some(r) = barra_windows_em(hm) {
                let m = mi.rcMonitor;
                if r.right - r.left >= r.bottom - r.top {
                    if r.top - m.top < m.bottom - r.bottom {
                        want.top = want.top.max(r.bottom);
                    } else {
                        want.bottom = want.bottom.min(r.top);
                    }
                } else if r.left - m.left < m.right - r.right {
                    want.left = want.left.max(r.right);
                } else {
                    want.right = want.right.min(r.left);
                }
            }
        }
        // issue #384: a borda que outro programa reservou (AppBar, como o SideDesk) continua dele
        for (hw, edge, pedido) in crate::tray::app_bars() {
            if shell::class_name(hw) == "MyDockAPP" {
                // O pacote é o pedido ANTES de o Explorador negociar o AppBar. Durante o reinício
                // contém faixas vazias ou de animação. Reaplicá-las impede o Dock de concluir a troca.
                // A reserva efetiva dele já está em mi.rcWork, atualizada pelo próprio Windows.
                continue;
            }
            let mut r = RECT::default();
            if !IsWindowVisible(hw).as_bool() || GetWindowRect(hw, &mut r).is_err() || MonitorFromWindow(hw, MONITOR_DEFAULTTONULL) != hm {
                continue;
            }
            let m = mi.rcMonitor;
            // issue #319: o MyDockFinder usa uma janela bem maior que a faixa visível do Dock (espaço
            // transparente para ampliação/sombra). O que o Windows reserva é o rc pedido no ABM_SETPOS,
            // não o GetWindowRect inteiro: usar a janela inteira deixava ~165 px de desktop entre a
            // janela maximizada e o Dock. Usa o rc pedido quando ele é uma faixa plausível nesta borda;
            // senão cai para o retângulo da janela, como antes.
            // O rc NÃO precisa encostar no fim do monitor: num monitor de 2560x1600 o MyDockFinder pede
            // 0,1493-2560,1528 (faixa do Dock, com a barra do Windows logo abaixo). Exigir
            // pedido.bottom >= m.bottom fazia cair para o GetWindowRect (topo 1324), o que reabria o
            // espaço de ~165 px. O Windows, por isso, calculava a área de trabalho até 1493 enquanto o
            // WacOS punha 1324.
            let (mw, mh) = (m.right - m.left, m.bottom - m.top);
            let na_borda = match edge {
                0 => pedido.left <= m.left + 2 && pedido.right > pedido.left
                    && pedido.right - pedido.left < mw / 2
                    && pedido.top >= m.top - 2 && pedido.bottom <= m.bottom + 2,
                1 => pedido.top <= m.top + 2 && pedido.bottom > pedido.top
                    && pedido.bottom - pedido.top < mh / 2
                    && pedido.left >= m.left - 2 && pedido.right <= m.right + 2,
                2 => pedido.right >= m.right - 2 && pedido.right > pedido.left
                    && pedido.right - pedido.left < mw / 2
                    && pedido.top >= m.top - 2 && pedido.bottom <= m.bottom + 2,
                3 => pedido.bottom <= m.bottom + 2 && pedido.top > m.top
                    && pedido.top >= m.top + mh / 2
                    && pedido.right - pedido.left >= mw / 2
                    && pedido.left <= m.left + 2 && pedido.right >= m.right - 2,
                _ => false,
            };
            let ped = if na_borda
                && pedido.right > pedido.left
                && pedido.bottom > pedido.top
                && pedido.left >= m.left - 2
                && pedido.right <= m.right + 2
                && pedido.top >= m.top - 2
                && pedido.bottom <= m.bottom + 2
            {
                pedido
            } else {
                r
            };
            match edge {
                0 if r.left <= m.left + 2 => want.left = want.left.max(ped.right),
                2 if r.right >= m.right - 2 => want.right = want.right.min(ped.left),
                1 if r.top <= m.top + 2 => want.top = want.top.max(ped.bottom),
                3 if r.bottom >= m.bottom - 2 => want.bottom = want.bottom.min(ped.top),
                _ => {}
            }
        }
        // issue #319 (boot): o MyDockFinder registra o AppBar antes de o Shell começar, então a
        // primeira mensagem ABM_SETPOS já passou quando o WacOS arranca e APPBARS ainda está vazio.
        // O Windows já tinha calculado a área de trabalho correta (mi.rcWork, ex.: bottom 1493),
        // mas o WacOS recalculava a partir do monitor inteiro (1600) e maximizava a janela por cima
        // do Dock; quando a mensagem do Dock chegava, a janela saltava. Só vale com o MyDockFinder
        // rodando: sem ele, com APPBARS vazio, a reserva anterior (barra do Windows escondida, Dock
        // antes de ocultar) ficava travada e a área nunca voltava a crescer (issues #654 #662 #663).
        // Só se aplica quando a diferença é uma reserva de borda plausível (não uma área inválida).
        if mydock {
            let cur = mi.rcWork;
            let m = mi.rcMonitor;
            if cur.bottom < m.bottom && cur.bottom > m.top + 200 {
                want.bottom = want.bottom.min(cur.bottom);
            }
            if cur.top > m.top && cur.top < m.bottom - 200 {
                want.top = want.top.max(cur.top);
            }
            if cur.right < m.right && cur.right > m.left + 200 {
                want.right = want.right.min(cur.right);
            }
            if cur.left > m.left && cur.left < m.right - 200 {
                want.left = want.left.max(cur.left);
            }
        }
        if want.right - want.left < 200 || want.bottom - want.top < 200 {
            want = mi.rcMonitor; // conta errada: como antes
            want.top += menubar::reserved_on(hm);
        }
        want
    }
}
/// GetTickCount da última vez que apply_work_area mudou a área de algum monitor (0 = nunca)
static AREA_MUDOU: AtomicU32 = AtomicU32::new(0);
/// a área de trabalho mudou há pouco? (o arranque confere as janelas até 20 s depois)
pub fn area_mudou_ha_pouco() -> bool {
    let t = AREA_MUDOU.load(Ordering::Relaxed);
    t != 0 && unsafe { GetTickCount() }.wrapping_sub(t) < 25_000
}

/// MyDockFinder não registra AppBar de topo para a barra de menus: depois de cada SPI_SETWORKAREA
/// do WacOS, o Explorador renegocia o Dock e devolve top=0, disparando outro WM_SETTINGCHANGE.
/// Só com o MyDockFinder rodando: uma vez escrita esta área, se o Explorador apenas devolver a borda
/// de cima, não reescrevemos — o limites continua mantendo as janelas maximizadas abaixo da barra.
/// Sem MyDockFinder nada muda (issues #1, #62, #654, #662, #663).
static MDF_AREA_ESCRITA: Global<Vec<(isize, RECT)>> = Global::new(Vec::new());
fn mdf_top_reversion(last: Option<&RECT>, cur: RECT, want: RECT) -> bool {
    last == Some(&want)
        && cur.top < want.top
        && cur.left == want.left
        && cur.right == want.right
        && cur.bottom == want.bottom
}

pub fn apply_work_area() {
    if QUITTING.load(Ordering::Relaxed) || shell::foto() {
        return;
    }
    let mydock = crate::mydockfinder::running();
    if !mydock && !MDF_AREA_ESCRITA.get().is_empty() {
        MDF_AREA_ESCRITA.get().clear();
    }
    let mut changed = false;
    unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return TRUE;
        }
        let mut want = work_area_for(hm);
        let cur = mi.rcWork;
        let stable = !session_refresh_active();
        if want == cur {
            if stable {
                remember_work(hm, want);
            }
            return TRUE;
        }
        if crate::mydockfinder::running() {
            let last = MDF_AREA_ESCRITA.get().iter().find(|a| a.0 == hm.0 as isize).map(|a| a.1);
            if mdf_top_reversion(last.as_ref(), cur, want) {
                log!("área de trabalho: oscilação do topo com MyDockFinder (estava {},{}-{},{}; quer {},{}-{},{}; sem reescrever)", cur.left, cur.top, cur.right, cur.bottom, want.left, want.top, want.right, want.bottom);
                return TRUE;
            }
        }
        log!("área de trabalho estava {},{}-{},{}; agora {},{}-{},{}", cur.left, cur.top, cur.right, cur.bottom, want.left, want.top, want.right, want.bottom);
        // sem SPIF_SENDCHANGE: o aviso geral fazia o Explorador recalcular e desfazer
        let ok = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut want as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        if ok.is_ok() {
            if crate::mydockfinder::running() {
                let v = MDF_AREA_ESCRITA.get();
                if let Some(e) = v.iter_mut().find(|a| a.0 == hm.0 as isize) {
                    e.1 = want;
                } else {
                    v.push((hm.0 as isize, want));
                }
            }
            if stable {
                remember_work(hm, want);
            }
            *(l.0 as *mut bool) = true;
        }
        TRUE
    }
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut changed as *mut _ as isize));
    }
    if !changed {
        return;
    }
    AREA_MUDOU.store(unsafe { GetTickCount() }.max(1), Ordering::Relaxed);
    // avisa só as janelas dos apps: o DefWindowProc reencaixa as maximizadas na área nova
    unsafe extern "system" fn cb2(h: HWND, _: LPARAM) -> BOOL {
        if !IsWindowVisible(h).as_bool() || apps::is_shell_window(h) {
            return TRUE;
        }
        let c = shell::class_name(h);
        if c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd" || mesa::is_desk_class(&c) {
            return TRUE;
        }
        if IsZoomed(h).as_bool() && !palco::estacionada(h) {
            let _ = PostMessageW(h, WM_SETTINGCHANGE, WPARAM(SPI_SETWORKAREA.0 as usize), LPARAM(0));
        }
        TRUE
    }
    unsafe {
        let _ = EnumWindows(Some(cb2), LPARAM(0));
    }
    mesa::atualizar_area_explorador();
}
fn restore() {
    if QUITTING.swap(true, Ordering::Relaxed) {
        return;
    }
    para_vigia_teclado();
    tray::stop();
    menus::stop();
    dialogs::stop();
    janelas::stop();
    encaixe::stop();
    memoria::stop();
    barras::stop();
    sombras::stop();
    alertas::stop();
    crate::executar::stop();
    crate::paineis::stop();
    progresso::stop();
    bloqueio::stop();
    // numa queda o trinco da ponte de mídia pode estar preso (ou a queda foi na thread dela): esperar por ela aqui
    // travava o tratador de queda, e a barra do Windows não voltava
    if !CRASHED.load(Ordering::Relaxed) {
        crate::bloqueio_midia::stop();
    }
    mesa::stop(!CRASHED.load(Ordering::Relaxed) && !SESSION_ENDING.load(Ordering::Relaxed)); // sem Explorador: ele volta
    revelar::stop();
    ponteiro::stop();
    palco::stop();
    genio::stop();
    notificacoes::stop();
    if !SESSION_ENDING.load(Ordering::Relaxed) {
        restore_powertoys_kbm();
    }
    show_taskbars();
    secondary_taskbars_restore();
    unsafe {
        // os outros monitores voltam inteiros
        unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, _: LPARAM) -> BOOL {
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(hm, &mut mi).as_bool() && mi.dwFlags & MONITORINFOF_PRIMARY == 0 {
                let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut mi.rcMonitor as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            }
            TRUE
        }
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(0));
        let mut ow = *ORIG_WORK.lock().unwrap();
        let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut ow as *mut _ as *mut _), SPIF_SENDCHANGE);
    }
    log!("saindo: barra do Windows e área de trabalho devolvidas");
}
/// saindo de verdade (não o reiniciar): a Captura residente e o Finder reserva fecham; as pastas voltam ao Explorador
fn sai_por_inteiro() {
    unsafe {
        let cap_msg = RegisterWindowMessageW(w!("SequoiaCaptura"));
        if let Ok(w_) = FindWindowW(w!("SequoiaCapturaMsg"), None) {
            let _ = PostMessageW(w_, cap_msg, WPARAM(0), LPARAM(0));
        }
        if let Ok(w_) = FindWindowW(w!("ArquivosJanela"), w!("\u{200B}ArquivosReserva")) {
            let _ = PostThreadMessageW(GetWindowThreadProcessId(w_, None), WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    let finder = format!("{}\\{}", shell::dir(), nomes::EXE_FINDER);
    if shell::setting("finder_padrao", "1") == "1" && std::path::Path::new(&finder).exists() {
        shell::set_setting("finder_volta", "1");
        use std::os::windows::process::CommandExt;
        if let Ok(mut c) = std::process::Command::new(&finder).args(["--padrao", "off", "--quieto"]).current_dir(shell::dir()).creation_flags(0x0800_0000).spawn() {
            let t0 = std::time::Instant::now();
            while t0.elapsed().as_millis() < 3000 && matches!(c.try_wait(), Ok(None)) {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            log!("saindo: pastas e Win+E de volta ao Explorador (o Finder volta ao abrir o WacOS)");
        }
    }
}
pub fn quit(why: &str) {
    log!("pedido para sair: {why}");
    if shell::foto() {
        return;
    }
    // Avise o vigia antes da limpeza, mesmo quando outra instância vai assumir a mesa.
    mesa::sinalizar_saida();
    let reiniciando = why == "reiniciar";
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        if !reiniciando {
            log!("saída demorou mais de 3 s: encerrando agora");
            // Só restaure o Explorer na saída normal.
            std::thread::spawn(|| {
                show_taskbars();
                mesa::explorer_na_saida_forcada();
            });
            std::thread::sleep(std::time::Duration::from_millis(800));
        }
        unsafe {
            let _ = TerminateProcess(GetCurrentProcess(), 0);
        }
    });
    if !reiniciando {
        comum::cantos_dwm::pedir_parada(0); // o WacOSCantos devolve o raio do Windows e sai (sem esperar)
        sai_por_inteiro();
        crate::sem_windows::devolver_tudo(); // os valores do registro de antes (telas do Windows, DontShowUI)
        gestos::sair(); // o touchpad volta a ter o gesto do Windows
        crate::mouse_atalhos::stop();
    }
    pastas::stop();
    limites::stop();
    bloqueio::fallback(); // saiu com a tela travada: o Windows bloqueia
    restore();
    unsafe { PostQuitMessage(0) };
}
unsafe extern "system" fn on_crash(ep: *const EXCEPTION_POINTERS) -> i32 {
    let rec = &*(*ep).ExceptionRecord;
    let at = rec.ExceptionAddress;
    let mut m = HMODULE::default();
    let _ = GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(at as *const u16), &mut m);
    let mut name = [0u16; 260];
    GetModuleFileNameW(m, &mut name);
    log!("ERRO 0x{:08X} em {}+0x{:X}", rec.ExceptionCode.0, from_w(&name), at as usize - m.0 as usize);
    bloqueio::fallback();
    CRASHED.store(true, Ordering::Relaxed);
    restore(); // nunca deixar o usuário sem barra de tarefas
    EXCEPTION_CONTINUE_SEARCH
}
/// a Captura de Tela sempre aberta e escondida: a mira do Win+Shift+4 aparece na hora
fn ensure_screenshot() {
    static LAST: AtomicU32 = AtomicU32::new(0);
    unsafe {
        if QUITTING.load(Ordering::Relaxed) || !CAPTURA_EXE.load(Ordering::Relaxed) || FindWindowW(w!("SequoiaCapturaMsg"), None).is_ok() {
            return;
        }
        let now = GetTickCount();
        let l = LAST.load(Ordering::Relaxed);
        if l != 0 && now.wrapping_sub(l) < 10000 {
            return;
        }
        LAST.store(now, Ordering::Relaxed);
    }
    let exe = format!("{}\\{}", shell::dir(), nomes::EXE_SCREENSHOT);
    std::thread::spawn(move || {
        if std::process::Command::new(&exe).arg("/residente").spawn().is_ok() {
            log!("Captura de Tela residente aberta");
        }
    });
}
/// 3 tela inteira, 4 região/janela, 5 barra de ferramentas; clip = Ctrl seguro
fn screenshot(kind: i32, clip: bool) {
    unsafe {
        let m = RegisterWindowMessageW(w!("SequoiaCaptura"));
        if let Ok(w_) = FindWindowW(w!("SequoiaCapturaMsg"), None) {
            let mut pid = 0;
            GetWindowThreadProcessId(w_, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            let _ = PostMessageW(w_, m, WPARAM(kind as usize), LPARAM(clip as isize));
            return;
        }
    }
    let args = format!("/{kind}{}", if clip { " /c" } else { "" });
    shell::abrir(Some("open"), &format!("{}\\{}", shell::dir(), nomes::EXE_SCREENSHOT), &args, "", SW_SHOWNORMAL);
    log!("Captura de Tela aberta agora ({args})");
}
mod finder_exit;

/// o Finder reserva: um Finder já inicializado e escondido (abrir uma pasta aparece na hora)
fn ensure_reserve() {
    static LAST: AtomicU32 = AtomicU32::new(0);
    unsafe {
        if QUITTING.load(Ordering::Relaxed) || FindWindowW(w!("ArquivosJanela"), w!("\u{200B}ArquivosReserva")).is_ok() {
            return;
        }
        let now = GetTickCount();
        let l = LAST.load(Ordering::Relaxed);
        if l != 0 && now.wrapping_sub(l) < 4000 {
            return;
        }
        LAST.store(now, Ordering::Relaxed);
    }
    let exe = format!("{}\\{}", shell::dir(), nomes::EXE_FINDER);
    std::thread::spawn(move || {
        use std::os::windows::process::CommandExt;
        if let Ok(child) = std::process::Command::new(&exe).arg("--reserva").creation_flags(0x0800_0000).spawn() {
            finder_exit::track(child);
            log!("Finder reserva preparado");
        }
    });
}
unsafe extern "system" fn warm_panels(_: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(None, id);
    missioncontrol::warm();
    launchpad::warm();
    spotlight::warm();
}
/// pré-carga: os .exe dos outros apps vão para o cache de arquivos do Windows (o primeiro clique abre rápido)
fn preload_apps() {
    unsafe { SetTimer(None, 0, 4000, Some(warm_panels)) };
    std::thread::spawn(|| {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
        let mut total = 0usize;
        for f in [nomes::EXE_SETTINGS, nomes::EXE_NOTES, nomes::EXE_CALCULATOR, nomes::EXE_TERMINAL, nomes::EXE_MONITOR] {
            if let Ok(b) = std::fs::read(format!("{}\\{f}", shell::dir())) {
                total += b.len();
            }
        }
        log!("pré-carga: {} KB dos apps no cache", total / 1024);
    });
}
// #1413: jogos em janela sem borda podem conservar WS_CAPTION. Aceite a pequena
// diferença de escala só para o jogo detectado, com a janela e o cliente do tamanho da tela.
fn jogo_cobre_monitor(janela: RECT, cliente: RECT, monitor: RECT) -> bool {
    let perto = |r: RECT| {
        r.left.abs_diff(monitor.left) <= 2 && r.top.abs_diff(monitor.top) <= 2
            && r.right.abs_diff(monitor.right) <= 2 && r.bottom.abs_diff(monitor.bottom) <= 2
    };
    perto(janela) && perto(cliente)
}

#[test]
fn jogo_com_titulo_sem_perder_a_area_da_barra() {
    let m = RECT { left: -3840, top: 80, right: 0, bottom: 2240 };
    let cliente = RECT { top: 81, right: -2, ..m };
    assert!(jogo_cobre_monitor(m, cliente, m));
    assert!(!jogo_cobre_monitor(m, RECT { top: 125, ..cliente }, m));
    assert!(!jogo_cobre_monitor(RECT { left: -3852, ..m }, cliente, m));
}

/// app da frente cobrindo o monitor inteiro (vídeo, jogo, F11): Dock e barra de menus somem, como no Mac
pub(crate) fn is_fullscreen(mut fg: HWND) -> bool {
    unsafe {
        if fg.0.is_null() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() || apps::is_shell_window(fg) {
            return false;
        }
        // janela filha (animação de papel de parede dentro da mesa, YASB/Lively): conta pela de topo
        let root = GetAncestor(fg, GA_ROOT);
        if !root.0.is_null() && root != fg {
            if mesa::is_desk_class(&shell::class_name(root)) {
                return false;
            }
            fg = root;
            if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() || apps::is_shell_window(fg) {
                return false;
            }
        }
        let c = shell::class_name(fg);
        if mesa::is_desk_class(&c) || c == "Shell_TrayWnd" {
            return false;
        }
        // PR #355: janela escondida (outra Mesa) ou "ampliada" pela nossa barra não é tela cheia; conta a área de
        // conteúdo (a borda invisível de uma maximizada passa da tela), e uma maximizada só conta se o Windows não
        // deixou espaço para a nossa barra e o Dock
        let mut cloak = 0u32;
        use comum::windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
        if DwmGetWindowAttribute(fg, DWMWA_CLOAKED, &mut cloak as *mut _ as *mut _, 4).is_ok() && cloak != 0 {
            return false;
        }
        // ampliada pela nossa barra só enquanto tem barra de título: o mpv ampliado pelo botão verde e depois posto em
        // tela cheia (tira a barra de título, a marca fica) deixava a barra de menus por cima do vídeo (Discord)
        let com_titulo = (GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION.0) == WS_CAPTION.0;
        if com_titulo && (!GetPropW(fg, w!("MacJanelaAmpliada")).0.is_null() || !GetPropW(fg, w!("WacOSZoomComCantos")).0.is_null()) {
            return false;
        }
        let hm = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return false;
        }
        let mut r = RECT::default();
        let mut o = POINT::default();
        if GetClientRect(fg, &mut r).is_err() || !ClientToScreen(fg, &mut o).as_bool() {
            return false;
        }
        r = RECT { left: r.left + o.x, top: r.top + o.y, right: r.right + o.x, bottom: r.bottom + o.y };
        let m = mi.rcMonitor;
        if !(r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom) {
            // Discord (Mike, 06/12, Stremio): apps Qt em tela cheia ficam com uma borda de 1 px (o "border in fullscreen"
            // do Qt, para o Windows não tratar como tela cheia exclusiva) e a área de conteúdo não cobria o monitor:
            // o Dock continuava por cima do vídeo. Sem barra de título, a janela inteira cobrindo o monitor e o conteúdo
            // a até 2 px de cada borda também é tela cheia
            // Jogo sem borda que guarda o WS_THICKFRAME (SDL, Unreal; Discord, build 69): a janela cobre o monitor e a
            // moldura de redimensionar come a borda da área de conteúdo; também é tela cheia
            let mut w = RECT::default();
            let tem_w = GetWindowRect(fg, &mut w).is_ok();
            // Jogo em tela cheia sem borda que o Windows/Unreal pôs no topo da área de trabalho (debaixo da barra de
            // menus) em vez do topo do monitor (Rocket League em Borderless, build 74): tem o tamanho do monitor, mas
            // o topo ficou em rcWork.top e o pé fora da tela. Já conta como tela cheia para a barra sumir na hora;
            // `encaixar_jogo_sem_borda`, chamado por `check_fullscreen`, leva a janela para o monitor inteiro.
            if tem_w && jogo_deslocado_pela_barra(w, mi.rcWork, m) && jogo_conhecido(fg, &c) {
                return true;
            }
            let folga = |a: i32, b: i32| (a - b).abs() <= 2;
            let moldura = GetWindowLongW(fg, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
            let quase = !com_titulo
                && tem_w
                // 2 px de folga: com a escala em 150% o jogo sem borda sem noção de DPI (Terraria) fica com 2559x1599 numa tela
                // 2560x1600, e a barra de menus, o Dock e a Ilha ficavam por cima dele
                && w.left <= m.left + 2
                && w.top <= m.top + 2
                && w.right >= m.right - 2
                && w.bottom >= m.bottom - 2
                && (moldura || (folga(r.left, m.left) && folga(r.top, m.top) && folga(r.right, m.right) && folga(r.bottom, m.bottom)));
            let jogo_sem_borda = com_titulo && jogo::e_do_jogo(fg) && GetWindowRect(fg, &mut w).is_ok() && jogo_cobre_monitor(w, r, m);
            if !quase && !jogo_sem_borda && (com_titulo || !comum::ampliacao::tela_cheia_com_menu(fg, m, r)) {
                return false;
            }
        }
        if !IsZoomed(fg).as_bool() {
            return true;
        }
        let u = work_area_for(hm);
        u.right > u.left && u.bottom > u.top && u != m
    }
}
/// Jogo em tela cheia sem borda que o Windows/Unreal posicionou abaixo do topo do monitor (debaixo da barra de menus)
/// em vez do topo do monitor: mesmo tamanho do monitor, mas o topo ficou abaixo de `rcMonitor.top` e o pé passou do
/// monitor. Acontece com o Rocket League em Borderless na build 74: a janela nasce em (0,90)-(2560,1690) (ou
/// (0,45)-(2560,1645) ao ser reativada), numa tela (0,0)-(2560,1600). Qualquer deslocamento vertical para baixo
/// com o tamanho do monitor é o mesmo caso.
fn jogo_deslocado_pela_barra(janela: RECT, wa: RECT, m: RECT) -> bool {
    let largura = m.right - m.left;
    let altura = m.bottom - m.top;
    largura > 0
        && altura > 0
        && wa.top > m.top + 2
        && janela.top > m.top + 2
        && janela.left <= m.left + 2
        && janela.right >= m.right - 2
        && janela.right - janela.left >= largura - 2
        && janela.bottom > m.bottom + 2
        && janela.bottom - janela.top >= altura - 2
}
/// O jogo de verdade: classe de motor, jogo do Modo Jogo ou .exe em pasta de jogo (com caminho legível). Diferente de
/// `menubar::janela_de_jogo`, não trata qualquer janela sem caminho como jogo: aqui vamos mexer na posição dela.
fn jogo_conhecido(h: HWND, classe: &str) -> bool {
    if jogo::e_do_jogo(h) || crate::jogos::classe_de_jogo(classe) {
        return true;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let path = apps::exe_of_pid(pid);
    !path.is_empty() && crate::jogos::programa_de_jogo(&path)
}
/// Tira o jogo em tela cheia sem borda do topo da área de trabalho (debaixo da barra de menus) e o põe no monitor
/// inteiro. O `SetWindowPos` é assíncrono para não travar a interface se o jogo estiver ocupado; o aviso de posição
/// que ele gera chama `check_fullscreen` de novo, que aí vê a janela cobrindo o monitor e esconde a barra.
fn encaixar_jogo_sem_borda(fg: HWND) {
    unsafe {
        if fg.0.is_null() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() || apps::is_shell_window(fg) {
            return;
        }
        let c = shell::class_name(fg);
        if mesa::is_desk_class(&c) || c == "Shell_TrayWnd" {
            return;
        }
        let hm = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return;
        }
        let mut wr = RECT::default();
        let m = mi.rcMonitor;
        if GetWindowRect(fg, &mut wr).is_err() || !jogo_deslocado_pela_barra(wr, mi.rcWork, m) || !jogo_conhecido(fg, &c) {
            return;
        }
        let _ = SetWindowPos(
            fg,
            None,
            m.left,
            m.top,
            m.right - m.left,
            m.bottom - m.top,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        );
        log!(
            "jogo: '{}' estava em {},{}-{},{} (topo da área de trabalho); volta para a tela inteira {},{}-{},{}",
            c, wr.left, wr.top, wr.right, wr.bottom, m.left, m.top, m.right, m.bottom
        );
    }
}
/// jogo/vídeo em tela cheia no monitor `mon` (ou o Windows em "não incomodar"): os banners não aparecem
pub fn nao_incomodar(mon: HMONITOR) -> bool {
    if shell::foto() {
        return false;
    }
    unsafe {
        if let Ok(q) = SHQueryUserNotificationState() {
            if q == QUNS_RUNNING_D3D_FULL_SCREEN || q == QUNS_PRESENTATION_MODE || q == QUNS_BUSY {
                return true;
            }
        }
        let fg = GetForegroundWindow();
        is_fullscreen(fg) && (mon.is_invalid() || MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) == mon)
    }
}
/// com mais de um monitor, só some o que está no monitor do app em tela cheia; tela travada: tudo some
/// issue #126 (PR #177): a janela em tela cheia continua em tela cheia quando o usuário clica num app de outro
/// monitor; o monitor dela fica sem a barra (e sem o Dock, se ele estiver lá) até algo nele vir para a frente
static FS_JANELA: AtomicIsize = AtomicIsize::new(0);
/// uma tela cheia lembrada por monitor, a mais recente no fim: entrar em tela cheia num monitor não devolve a barra
/// ao app que continua em tela cheia no outro
static FS_JANELAS: Mutex<Vec<isize>> = Mutex::new(Vec::new());
fn telas_cheias_lembradas() -> Vec<isize> {
    FS_JANELAS.lock().map(|l| l.clone()).unwrap_or_default()
}
/// atualiza a lista com a janela da frente (`fg`, 0 = nenhuma). Sai quem deixou a tela cheia e quem tinha a tela cheia
/// no monitor onde outra janela de app veio para a frente. Janelas do próprio Shell (Dock, barra) não derrubam a tela
/// cheia do monitor onde receberam o foco (#1246)
fn telas_cheias(lista: &mut Vec<isize>, fg: isize, cheia: impl Fn(isize) -> bool, mon: impl Fn(isize) -> isize, eh_shell: impl Fn(isize) -> bool) {
    let fg_app = fg != 0 && !eh_shell(fg);
    let mut ocupados: Vec<isize> = if fg_app { vec![mon(fg)] } else { Vec::new() };
    let mut fica = Vec::new();
    for &h in lista.iter().rev() {
        if h != fg && cheia(h) && !ocupados.contains(&mon(h)) {
            ocupados.push(mon(h));
            fica.push(h);
        }
    }
    fica.reverse();
    if fg_app && cheia(fg) {
        fica.push(fg);
    }
    *lista = fica;
}
fn janela(h: isize) -> HWND {
    HWND(h as *mut _)
}
fn monitor_de(h: isize) -> isize {
    unsafe { MonitorFromWindow(janela(h), MONITOR_DEFAULTTONEAREST).0 as isize }
}
fn ainda_cheia(h: isize) -> bool {
    unsafe { IsWindow(janela(h)).as_bool() && is_fullscreen(janela(h)) }
}
fn eh_shell(h: isize) -> bool {
    apps::is_shell_window(janela(h))
}
/// um app em tela cheia na frente (em algum monitor)
pub fn tela_cheia() -> bool {
    FS_JANELA.load(Ordering::Relaxed) != 0
}
/// a janela em tela cheia no monitor `mon`, conferida de novo (a Ilha pergunta também fora dos eventos de janela)
pub fn janela_cheia(mon: HMONITOR) -> Option<HWND> {
    telas_cheias_lembradas().into_iter().rev().find(|&h| monitor_de(h) == mon.0 as isize && ainda_cheia(h)).map(janela)
}
pub(crate) fn check_fullscreen() {
    static VISTO: AtomicIsize = AtomicIsize::new(0);
    unsafe {
        let fg = GetForegroundWindow();
        let locked = bloqueio::active();
        if !locked {
            encaixar_jogo_sem_borda(fg);
        }
        let mut lista = telas_cheias_lembradas();
        if locked {
            lista.clear(); // a lista guardada fica: a do outro monitor continua lembrada depois de destravar
        } else {
            telas_cheias(&mut lista, fg.0 as isize, ainda_cheia, monitor_de, eh_shell);
            if let Ok(mut l) = FS_JANELAS.lock() {
                l.clone_from(&lista);
            }
        }
        // a ativa é a última da lista: a da frente, ou a que continua em outro monitor
        let ativa = janela(lista.last().copied().unwrap_or(0));
        let fs = !ativa.0.is_null();
        FS_JANELA.store(ativa.0 as isize, Ordering::Relaxed);
        let fm = if fs { MonitorFromWindow(ativa, MONITOR_DEFAULTTONEAREST) } else { HMONITOR::default() };
        if fs && VISTO.load(Ordering::Relaxed) != ativa.0 as isize {
            log!("tela cheia: janela {:?} classe '{}' título '{}'", ativa.0, shell::class_name(ativa), shell::window_text(ativa));
        }
        VISTO.store(ativa.0 as isize, Ordering::Relaxed);
        let cheios: Vec<HMONITOR> = lista.iter().map(|&h| HMONITOR(monitor_de(h) as *mut _)).collect();
        dock::set_fullscreen_mon(locked, &cheios); // PR #355: some só o Dock dos monitores com tela cheia
        menubar::set_outras_cheias(lista.iter().zip(&cheios).filter(|(_, &m)| m != fm).map(|(&h, &m)| (m, janela(h))).collect());
        menubar::set_fullscreen(locked || fs, fm, ativa);
        menubar::set_maximizada(if locked { HWND::default() } else { GetForegroundWindow() }); // modo imersivo (Discord)
        ilha::set_fullscreen(locked);
    }
}
unsafe extern "system" fn on_win_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    // maximizada por cima da barra/do Dock (issue #24)
    if ev == EVENT_OBJECT_LOCATIONCHANGE && obj == OBJID_WINDOW.0 && !h.0.is_null() && GetAncestor(h, GA_ROOT) == h {
        limites::maximizada(h);
    }
    if ev == EVENT_OBJECT_LOCATIONCHANGE && (obj != OBJID_WINDOW.0 || (h != GetForegroundWindow() && !telas_cheias_lembradas().contains(&(h.0 as isize)))) {
        return;
    }
    if ev == EVENT_SYSTEM_FOREGROUND {
        seletor::foreground(h);
        revelar::foreground(h);
        jogo::foreground(h);
    }
    check_fullscreen();
}
fn changed() {
    apps::refresh();
    menubar::update();
}

fn app_refresh_due(tick: u32, fullscreen_game: bool, monitors: i32) -> bool {
    !fullscreen_game || monitors != 1 || tick % 5 == 0
}
/// Aparência "Automático": claro das 7h às 19h, escuro no resto do dia
// papel de parede dinâmico: par claro|escuro escolhido na página Papel de Parede; segue o tema Claro/Escuro
pub(crate) fn dynamic_wallpaper() {
    let din = shell::setting("fundo_dinamico", "");
    let Some((l, d)) = din.split_once('|') else { return };
    let key = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    let claro = reg_dword(key, "AppsUseLightTheme").unwrap_or(1).to_string();
    if shell::setting("fundo_dyn_tema", "") == claro {
        return;
    }
    let f = if claro == "1" { l } else { d };
    if std::path::Path::new(f).exists() {
        let w = wz(f);
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(w.as_ptr() as *mut _), SPIF_UPDATEINIFILE);
        }
        mesa::wallpaper_now(f);
        shell::set_setting("fundo_dyn_tema", &claro);
    }
}
/// apresentação de slides: pasta escolhida na página Papel de Parede; troca a cada `fundo_slide_min` minutos
pub(crate) fn slideshow_wallpaper() {
    let dir = shell::setting("fundo_slideshow", "");
    let dir = dir.trim().trim_end_matches(['\\', '/']);
    if dir.is_empty() || !std::path::Path::new(dir).is_dir() {
        return;
    }
    let mins: u64 = shell::setting("fundo_slide_min", "30").trim().parse::<u64>().unwrap_or(30).max(1);
    let last: u64 = shell::setting("fundo_slide_at", "0").trim().parse().unwrap_or(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if now == 0 || (last > 0 && now.saturating_sub(last) < mins.saturating_mul(60)) {
        return;
    }
    let mut imgs: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_file())
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| ["jpg", "jpeg", "png", "bmp", "webp"].contains(&x.to_string_lossy().to_lowercase().as_str())).unwrap_or(false))
                .map(|p| p.to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    if imgs.is_empty() {
        return;
    }
    imgs.sort();
    let mut cur_buf = [0u16; 520];
    let mut cur_cb = (cur_buf.len() * 2) as u32;
    let cur = unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, w!("Control Panel\\Desktop"), w!("WallPaper"), RRF_RT_REG_SZ, None, Some(cur_buf.as_mut_ptr() as *mut _), Some(&mut cur_cb)) == ERROR_SUCCESS {
            from_w(&cur_buf)
        } else {
            String::new()
        }
    };
    let cur_idx = imgs.iter().position(|p| p.eq_ignore_ascii_case(&cur));
    let rand = shell::setting("fundo_slide_rand", "1") != "0";
    let next_idx = if imgs.len() == 1 {
        0
    } else if rand {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
        let seed = now.wrapping_mul(6364136223846793005).wrapping_add(nanos ^ (unsafe { GetTickCount() } as u64));
        let mut idx = (seed as usize) % imgs.len();
        if Some(idx) == cur_idx {
            idx = (idx + 1) % imgs.len();
        }
        idx
    } else {
        match cur_idx {
            Some(i) => (i + 1) % imgs.len(),
            None => 0,
        }
    };
    let next = &imgs[next_idx];
    if std::path::Path::new(next).exists() {
        let w = wz(next);
        unsafe {
            let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(w.as_ptr() as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE);
        }
        mesa::wallpaper_now(next);
        shell::set_setting("fundo_slide_at", &now.to_string());
    }
}
fn auto_appearance() {
    if shell::setting("aparencia_auto", "0") != "1" {
        return;
    }
    let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
    let want = (st.wHour >= 7 && st.wHour < 19) as u32;
    let key = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
    if reg_dword(key, "AppsUseLightTheme").unwrap_or(1) == want {
        return;
    }
    set_reg_dword(key, "AppsUseLightTheme", want);
    set_reg_dword(key, "SystemUsesLightTheme", want);
    log!("aparência automática: {}", if want == 1 { "clara" } else { "escura" });
    std::thread::spawn(|| unsafe {
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("ImmersiveColorSet").0 as isize), SMTO_ABORTIFHUNG, 200, None);
    });
}
fn reg_msg(n: &str) -> u32 {
    unsafe { RegisterWindowMessageW(pc(&wz(n))) }
}
/// Alt+` no teclado japonês/coreano/chinês liga e desliga o IME: lá fica com o Windows
fn ime_usa_alt_crase() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        let tid = GetWindowThreadProcessId(fg, None);
        let lang = GetKeyboardLayout(tid).0 as usize & 0x3FF;
        matches!(lang, 0x11 | 0x12 | 0x04)
    }
}
fn alvo_do_ciclo(pilha: &[HWND], para_tras: bool) -> Option<HWND> {
    let [frente, proxima, ..] = pilha else { return None };
    let ultima = *pilha.last()?;
    if para_tras {
        return Some(ultima);
    }
    // A janela da frente pode estar travada. A mudança de ordem vai para a
    // fila do app sem prender o laço de mensagens da mesa, da barra e do Dock.
    unsafe {
        let _ = SetWindowPos(*frente, ultima, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
    Some(*proxima)
}
/// GitLab #12: a próxima janela do app da frente (Alt+`), como o Cmd+` do Mac. Para a frente, a de cima vai para baixo
/// das outras do app e a seguinte sobe; para trás, a de baixo sobe. Uma janela só: nada.
fn cicla_janelas_do_app(para_tras: bool) {
    unsafe {
        let fg = GetAncestor(GetForegroundWindow(), GA_ROOTOWNER);
        if fg.0.is_null() {
            return;
        }
        let Some(app) = apps::list().iter().find(|a| a.wins.iter().any(|w| w.hwnd == fg)) else { return };
        let minhas: Vec<HWND> = app.wins.iter().filter(|w| !w.minimized && IsWindowVisible(w.hwnd).as_bool()).map(|w| w.hwnd).collect();
        // na ordem da pilha (de cima para baixo)
        let mut pilha = Vec::new();
        let mut w = GetTopWindow(None).unwrap_or_default();
        while !w.0.is_null() && pilha.len() < minhas.len() {
            if minhas.contains(&w) {
                pilha.push(w);
            }
            w = GetWindow(w, GW_HWNDNEXT).unwrap_or_default();
        }
        let Some(alvo) = alvo_do_ciclo(&pilha, para_tras) else { return };
        shell::traz_pra_frente(alvo);
        log!("Alt+`: {} janelas do app, {}", pilha.len(), if para_tras { "para trás" } else { "para a frente" });
    }
}
/// ajustes que mudam o que a IA pode fazer ou de onde vem a atualização (GitLab #4, item D)
fn ajuste_sensivel(k: &str) -> bool {
    let k = k.trim().to_ascii_lowercase();
    matches!(k.as_str(), "ilha_ia_agente" | "ilha_ia_agente_api" | "siri_provedor" | "siri_web" | "siri_modelo") || k.starts_with("atualiza")
}
/// o WM_COPYDATA veio de uma janela de um exe da pasta do WacOS (o wParam é a janela de quem mandou: Ajustes, app2d)
unsafe fn remetente_wacos(w_: WPARAM) -> bool {
    let hw = HWND(w_.0 as *mut _);
    if hw.0.is_null() || !IsWindow(hw).as_bool() {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hw, Some(&mut pid));
    if pid == 0 {
        return false;
    }
    if pid == GetCurrentProcessId() {
        return true;
    }
    let Ok(ph) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
    let mut nome = [0u16; 1024];
    let mut n = nome.len() as u32;
    let ok = QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, PWSTR(nome.as_mut_ptr()), &mut n).is_ok();
    let _ = CloseHandle(ph);
    if !ok {
        return false;
    }
    let exe = String::from_utf16_lossy(&nome[..n as usize]);
    let Some((pasta, _)) = exe.rsplit_once('\\') else { return false };
    let pasta = pasta.to_lowercase();
    let minha = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_string_lossy().to_lowercase())).unwrap_or_default();
    pasta == minha || pasta == shell::dir().to_lowercase()
}
fn copydata_text(cd: &COPYDATASTRUCT, max: u32) -> Option<String> {
    if cd.lpData.is_null() || cd.cbData < 2 || cd.cbData > max {
        return None;
    }
    let s = unsafe { std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2) };
    Some(String::from_utf16_lossy(s).trim_end_matches('\0').to_string())
}
fn theme_now() -> i32 {
    if liquid::system1() {
        4
    } else if liquid::leopard() {
        3
    } else if liquid::golden() {
        2
    } else {
        liquid::on() as i32
    }
}
struct Ultimos {
    liquid: i32,
    theme: i32,
    all: String,
    baixo: String,
    ocultar: String,
    altura: String,
    logo: String,
    lang: i32,
}
static ULT: Global<Option<Ultimos>> = Global::new(None);
/// o Ajustes do Sistema gravou ajustes.txt
#[allow(clippy::too_many_arguments)]
fn key_thread_needed(so_dock: bool, seletor_mac: bool, full_hook: bool, volume_keys: bool, swap_left_mods: bool, mac_space_keys: bool, spot_atalho: i32, custom_shortcuts: bool, bloqueio_on: bool, substituicoes: bool) -> bool {
    // issue #1395: no modo só Dock o gancho precisa ficar de pé para o Win+Espaço do Spotlight (o resto passa ao Windows)
    (!so_dock && seletor_mac) || full_hook || so_dock || volume_keys || swap_left_mods || mac_space_keys || spot_atalho != 0 || custom_shortcuts || (!so_dock && bloqueio_on) || substituicoes
}
fn refresh_keyboard_flags(so_dock: bool) {
    FULL_HOOK.store(!so_dock && shell::setting("tecla_windows_launchpad", "1") == "1", Ordering::Relaxed);
    ALT_TAB_SEMPRE.store(!so_dock, Ordering::Relaxed);
    SIRI_PRONTA.store(siri::pronta(), Ordering::Relaxed);
    MAC_KEYS.store(!so_dock && shell::setting("atalhos_mac", "1") == "1", Ordering::Relaxed);
    WIN_H_VOZ.store(shell::setting("atalho_win_h", "ocultar") == "voz", Ordering::Relaxed);
    SELETOR_MAC.store(shell::setting("seletor_mac", "1") != "0", Ordering::Relaxed);
    SELETOR_JOGO.store(shell::setting("seletor_jogo", "1") != "0", Ordering::Relaxed);
    ALT_CRASE.store(shell::setting("alternar_janelas_app", "1") != "0", Ordering::Relaxed);
    MONITOR_PADRAO.store(shell::setting("monitor_padrao", "1") != "0", Ordering::Relaxed);
    SPOT_ATALHO.store(le_atalho_spot(), Ordering::Relaxed);
    VOLUME_KEYS.store(shell::setting("volume_mac", "1") == "1", Ordering::Relaxed);
    update_keyboard_remap();
    crate::substituir::sync();
    ensure_key_thread(key_thread_needed(
        so_dock,
        SELETOR_MAC.load(Ordering::Relaxed),
        FULL_HOOK.load(Ordering::Relaxed),
        VOLUME_KEYS.load(Ordering::Relaxed),
        SWAP_LEFT_MODS.load(Ordering::Relaxed),
        MAC_SPACE_KEYS.load(Ordering::Relaxed),
        SPOT_ATALHO.load(Ordering::Relaxed),
        crate::teclas::tem_atalhos(),
        shell::setting("bloqueio", "1") != "0",
        crate::substituir::ligado(),
    ));
}
const WM_SETTINGS_READ: u32 = WM_APP + 102;

#[derive(Default)]
struct ReloadQueue<T> {
    reading: Option<std::sync::mpsc::Receiver<T>>,
    again: bool,
    full: bool,
}

impl<T: Send + 'static> ReloadQueue<T> {
    fn request(&mut self, full: bool, read: impl FnOnce() -> T + Send + 'static, wake: fn()) {
        self.full |= full;
        if self.reading.is_some() {
            self.again = true;
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.reading = Some(rx);
        let _ = std::thread::Builder::new().name("settings-read".into()).spawn(move || {
            if tx.send(read()).is_ok() {
                wake();
            }
        });
    }
    fn take(&mut self) -> Option<(Option<T>, bool, bool)> {
        use std::sync::mpsc::TryRecvError;
        let result = match self.reading.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            result => result.ok(),
        };
        self.reading = None;
        Some((result, std::mem::take(&mut self.full), std::mem::take(&mut self.again)))
    }
}

static RELOADS: Mutex<ReloadQueue<Option<shell::SettingsRead>>> =
    Mutex::new(ReloadQueue { reading: None, again: false, full: false });

fn request_reload(full: bool) {
    RELOADS.lock().unwrap().request(full, shell::read_settings, || post(WM_SETTINGS_READ, 0, 0));
}

fn finish_reload() {
    let ready = RELOADS.lock().unwrap().take();
    let Some((result, full, again)) = ready else { return };
    if again {
        request_reload(full);
        return;
    }
    if let Some(read) = result.flatten() {
        if !shell::apply_settings(read) {
            request_reload(full);
            return;
        }
    } else {
        // Settings may have already delivered a local key through WM_COPYDATA.
        // Notify listeners using memory even when the file cannot be read.
        log!("ajustes: leitura falhou, mantidos os ajustes atuais");
    }
    if full {
        ajustes_mudaram();
    } else {
        backdrop::reload();
        anim::REDUCE_MOTION.store(shell::setting("reduzir_movimento", "0") == "1", Ordering::Relaxed);
    }
}

#[test]
fn slow_settings_read_coalesces_and_preserves_full_reload() {
    use std::sync::mpsc::channel;
    use std::time::Duration;
    let mut queue = ReloadQueue::default();
    let (release, wait) = channel();
    queue.request(false, move || wait.recv_timeout(Duration::from_secs(3)).unwrap(), || {});
    for i in 0..100 {
        queue.request(i == 1, || 99, || {});
    }
    assert!(queue.take().is_none());
    release.send(1).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(result) = queue.take() {
            assert_eq!(result, (Some(1), true, true));
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(queue.take().is_none());
}

fn ajustes_mudaram() {
    let u = ULT.get().get_or_insert_with(|| Ultimos { liquid: theme_now(), theme: theme_now(), all: "?".into(), baixo: "?".into(), ocultar: "?".into(), altura: "?".into(), logo: "?".into(), lang: idioma::current() as i32 });
    crate::barraicones::icons_changed(); // PR #358: estilo dos ícones da barra de menus
    refresh_keyboard_flags(shell::so_dock());
    janelas::sincronizar_zen();
    backdrop::reload();
    anim::REDUCE_MOTION.store(shell::setting("reduzir_movimento", "0") == "1" || liquid::system1_ajuste(), Ordering::Relaxed); // System 1: sem animação
    anim::WORKSPACE_ANIMS.store(shell::setting("animar_espacos", "1").trim() != "0", Ordering::Relaxed);
    ilha::reload();
    crate::bloqueio_midia::reload();
    crate::prateleira::sync();
    {
        // efeito gênio ligado/desligado no Ajustes: vale na hora (antes só depois de reiniciar o Shell, #404 #448)
        static ULT_GENIO: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
        let agora = shell::setting("genio", "1");
        let mut ult = ULT_GENIO.lock().unwrap();
        if let Some(antes) = ult.as_ref() {
            if *antes != agora {
                if agora == "1" {
                    let hi: HINSTANCE = unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() };
                    genio::create(hi);
                } else {
                    genio::stop();
                }
                log!("gênio: {} pelo Ajustes", if agora == "1" { "ligado" } else { "desligado" });
            }
        }
        *ult = Some(agora);
    }
    {
        // issue #452: "as janelas não passam da barra de menus e do Dock" liga e desliga na hora, pelo Ajustes
        static ULT_LIMITE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
        let agora = shell::setting("limitar_janelas", "1");
        let mut ult = ULT_LIMITE.lock().unwrap();
        if ult.as_ref().is_some_and(|a| *a != agora) {
            if agora == "1" {
                crate::limites::start();
            } else {
                crate::limites::stop();
            }
            log!("limites: {} pelo Ajustes", if agora == "1" { "ligados" } else { "desligados" });
        }
        *ult = Some(agora);
    }
    // barra em todos os monitores, embaixo (issue #29) ou ocultando sozinha (issue #40): refaz as barras e o Dock
    let all = format!("{}:{}:{}", shell::setting("barra_todos_monitores", "1"), shell::setting("barra_omit", ""), shell::setting("dock_omit", ""));
    let baixo = shell::setting("barra_embaixo", "0");
    let ocultar = shell::setting("barra_ocultar", "0") + &shell::setting("barra_ocultar_maximizada", "0"); // e o modo imersivo
    if (u.all != "?" && all != u.all) || baixo != u.baixo || (u.ocultar != "?" && ocultar != u.ocultar) {
        menubar::displays();
        dock::reload_settings();
    }
    (u.all, u.baixo, u.ocultar) = (all, baixo, ocultar);
    // altura da barra de menus (issue #68): a área de trabalho muda junto
    let altura = shell::setting("barra_altura", "padrao");
    if u.altura != "?" && altura != u.altura {
        menubar::displays();
        dock::reload_settings();
        apply_work_area();
    }
    u.altura = altura;
    // logo da barra (issue #150): maçã ou o do Windows
    let logo = shell::setting("logo_barra", "apple");
    if u.logo != "?" && logo != u.logo {
        menubar::displays();
    }
    u.logo = logo;
    let lang = idioma::from_code(&shell::setting("idioma", "en")) as i32;
    if lang != u.lang {
        u.lang = lang;
        idioma::set(lang as usize);
        apps::relabel();
        dock::icons_changed();
        log!("idioma: {}", idioma::code());
    }
    if theme_now() != u.liquid {
        // tema trocado: outro pacote de ícones
        u.liquid = theme_now();
        // reload_icons também esquece os ícones já tentados: sem isso o Dock não relia os ícones dos exes (Chrome,
        // Unreal) depois da troca de tema e ficavam espaços vazios
        apps::reload_icons();
        log!("tema mudou: ícones do Dock e do seletor recarregados");
    }
    if theme_now() != u.theme {
        // as janelas com a barra do Mac (WacOSWindow.dll) redesenham já
        u.theme = theme_now();
        unsafe extern "system" fn cb(w_: HWND, l: LPARAM) -> BOOL {
            if !GetPropW(w_, w!("MacJanela")).is_invalid() {
                let _ = PostMessageW(w_, l.0 as u32, WPARAM(0), LPARAM(0));
            }
            TRUE
        }
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(reg_msg("ShellAjustesMudaram") as isize));
        }
        log!("tema: {} (janelas avisadas)", u.theme);
        ponteiro::tema_leopard(u.theme == 3);
    }
    if !shell::foto() {
        comum::cursor::sync();
    }
    dock::reload_settings();
    dock::apply_theme();
    menubar::apply_theme();
    menubar::update();
    sync_barra_secundaria();
    apply_work_area();
    mesa::settings_changed();
    widgets::settings_changed();
    jogo::reload();
    palco::sync();
    gestos::sync();
    crate::cantos_tela::sync();
    crate::copiados::sync();
    crate::sem_windows::sync();
    crate::falhas::sync();
    crate::mouse_atalhos::reload();
    if !shell::so_dock() && !jogo::ativo() {
        revelar::start();
    }
}
unsafe extern "system" fn msg_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == shell::WM_NA_INTERFACE {
        shell::roda_na_interface(l);
        return LRESULT(0);
    }
    if let Some(r) = menus::vidro_msg(m, w_, l) {
        return r; // menu de contexto de um app nosso pedindo o vidro
    }
    if m == crate::paineis::msg_pedido() {
        // um app nosso pediu o Painel de Cores (no lugar do ChooseColor do Windows)
        crate::paineis::abrir_direto(HWND(w_.0 as *mut _), l.0 as u32);
        return LRESULT(0);
    }
    if m == WM_WTSSESSION_CHANGE && matches!(w_.0 as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) {
        if w_.0 as u32 == WTS_SESSION_LOCK {
            ilha::media_wake_lock(); // a tela de bloqueio recebe a música tocando (#570)
        }
        refresh_after_session_change(); // #509
        if w_.0 as u32 == WTS_SESSION_UNLOCK {
            // as janelas voltam para dentro da área da barra de menus na hora (#569)
            hide_taskbars();
            crate::limites::reconferir_todas();
        }
        return LRESULT(0);
    }
    // PBT_APMRESUMEAUTOMATIC (0x12) e PBT_APMRESUMESUSPEND (7)
    if m == WM_POWERBROADCAST && w_.0 == 0xA {
        crate::alerta_bateria::conferir(); // PBT_APMPOWERSTATUSCHANGE
    }
    if m == WM_POWERBROADCAST && (w_.0 == 0x12 || w_.0 == 0x7) {
        // acordou: o Windows reposiciona as janelas contra a tela inteira antes da barra de menus voltar a reservar o
        // espaço dela; elas sobem para debaixo da barra (Huli_Reece). A área volta e as janelas são conferidas
        refresh_after_session_change();
        crate::limites::reconferir_todas();
    }
    if m == WM_SETTINGCHANGE && w_.0 == SPI_SETWORKAREA.0 as usize && !QUITTING.load(Ordering::Relaxed) {
        if crate::mydockfinder::running() {
            // MyDockFinder negocia o AppBar em rajada: reaplicar na hora (8/s + ocultar automático)
            // realimentava a oscilação do topo. Só uma conferência depois da negociação assentar.
            // O MyDockFinder cuida do estado da barra do Windows; não a alteramos aqui.
            unsafe extern "system" fn settled(h: HWND, _: u32, id: usize, _: u32) {
                let _ = KillTimer(h, id);
                if !QUITTING.load(Ordering::Relaxed) {
                    apply_work_area();
                    crate::limites::reconferir_todas();
                }
            }
            unsafe { SetTimer(h, 0x182, 150, Some(settled)); }
        } else {
            // outro programa devolveu a área de trabalho para a tela inteira: reaplica a nossa NA HORA (issue #1), no
            // máximo 8 por segundo; a briga (3 ou mais em 1 s) desliga o ocultar automático da barra do Windows (issue #62)
            static WIN: AtomicU32 = AtomicU32::new(0);
            static N: AtomicI32 = AtomicI32::new(0);
            let now = GetTickCount();
            if now.wrapping_sub(WIN.load(Ordering::Relaxed)) > 1000 {
                WIN.store(now, Ordering::Relaxed);
                N.store(0, Ordering::Relaxed);
            }
            let n = N.fetch_add(1, Ordering::Relaxed) + 1;
            if n <= 8 {
                apply_work_area();
                crate::limites::reconferir_todas(); // as janelas que o Windows pôs debaixo da barra nessa hora voltam
            }
            if n == 3 {
                ocultar_automatico_off();
            }
        }
    }
    let reload = reg_msg("ShellAjustesMudaram");
    if m == reg_msg("ShellReiniciar") {
        if REINICIO_PENDENTE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_err() {
            return LRESULT(0);
        }
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                REINICIO_PENDENTE.store(false, Ordering::Release);
                log!("reiniciar: não encontrou o executável atual ({e})");
                return LRESULT(0);
            }
        };
        // A nova instância avisa quando abre o processo antigo. Mantenha os 2 s para versões sem aviso.
        match std::process::Command::new(&exe).arg("--depois-de").arg(GetCurrentProcessId().to_string()).current_dir(shell::dir()).spawn() {
            Ok(mut child) => {
                let janela = h.0 as isize;
                let pronto = reg_msg("ShellReiniciarConfirmado");
                std::thread::spawn(move || {
                    let inicio = std::time::Instant::now();
                    while REINICIO_PENDENTE.load(Ordering::Acquire) {
                        match child.try_wait() {
                            // Ex.: SequoiaShell.exe migrando para WacOSShell.exe e saindo com código 0 logo em seguida.
                            Ok(Some(status)) if status.success() => break,
                            Ok(Some(status)) => {
                                REINICIO_PENDENTE.store(false, Ordering::Release);
                                log!("reiniciar: o Shell novo terminou antes da troca (código {})", status.code().unwrap_or(-1));
                                return;
                            }
                            Err(e) => {
                                REINICIO_PENDENTE.store(false, Ordering::Release);
                                log!("reiniciar: não foi possível verificar o Shell novo ({e})");
                                return;
                            }
                            Ok(None) if inicio.elapsed() >= std::time::Duration::from_secs(2) => break,
                            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                        }
                    }
                    if REINICIO_PENDENTE.load(Ordering::Acquire) && unsafe { PostMessageW(HWND(janela as *mut _), pronto, WPARAM(0), LPARAM(0)) }.is_err() {
                        REINICIO_PENDENTE.store(false, Ordering::Release);
                        log!("reiniciar: não foi possível confirmar a troca; o Shell atual continua aberto");
                    }
                });
            }
            Err(e) => {
                REINICIO_PENDENTE.store(false, Ordering::Release);
                log!("reiniciar: não abriu o Shell novo ({e}); mantendo o Shell atual");
            }
        }
        return LRESULT(0);
    }
    if m == reg_msg("ShellReiniciarConfirmado") {
        if !REINICIO_PENDENTE.swap(false, Ordering::AcqRel) {
            return LRESULT(0);
        }
        mesa::no_explorer_on_exit();
        tray::sem_aviso_ao_sair();
        janelas::manter_ao_reiniciar();
        quit("reiniciar");
        return LRESULT(0);
    }
    if m == reg_msg("WacOSConfiguracoesDoWindows") {
        crate::configuracoes::permitir(); // o Ajustes vai abrir o Configurações do Windows de propósito
        return LRESULT(0);
    }
    if m == reg_msg("ShellAbrirCentral") {
        central::toggle();
        return LRESULT(0);
    }
    if m == reg_msg("ShellAbrirNotificacoes") {
        notificacoes::toggle();
        return LRESULT(0);
    }
    if m == reg_msg("ShellAbrirSpotlight") {
        post(WM_APP_SPOTLIGHT, 0, 0);
        return LRESULT(0);
    }
    if m == reg_msg("ShellAbrirPainel") {
        // pedido de fora: entra na fila de entrada da janela da frente enquanto abre (senão não vem para a frente)
        let fg = GetForegroundWindow();
        let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let att = ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        match w_.0 {
            1 => launchpad::toggle(),
            2 => missioncontrol::toggle(),
            3..=6 => spotlight::open_mode(w_.0 as i32 - 2),
            7 => spotlight::toggle(),
            8 => sobre::show(),
            9 => central::toggle(),
            10 => notificacoes::toggle(),
            12 => dock::open_apps_stack(),
            13 => seletor::step(1),
            14 => seletor::key(VK_ESCAPE.0 as u32),
            15 => dock::open_downloads_stack(),
            16 => dashboard::toggle(),
            17 => espacos::toggle(),
            18 => tempo::enter(),
            19 => crate::novidades::show(), // Ajustes > Geral > Novidades desta versão
            _ => {}
        }
        if att {
            let _ = AttachThreadInput(me, ft, false);
        }
        return LRESULT(0);
    }
    if atualizacao::handle(m) {
        return LRESULT(0);
    }
    // o Wi-Fi ligado/desligado no Ajustes: wParam 0 = acabou de pedir, 1 = o Windows terminou; lParam bit 0 = o pedido,
    // bit 1 = como o rádio ficou
    if m == reg_msg("ShellWifiMudou") {
        if w_.0 == 0 {
            menubar::wifi_pedido(l.0 & 1 != 0);
        } else {
            menubar::wifi_pronto(l.0 & 1 != 0, l.0 & 2 != 0);
        }
        return LRESULT(0);
    }
    if m == reg_msg("ShellReiniciarVidro") {
        backdrop::restart();
        return LRESULT(1);
    }
    if m == reg_msg("ShellCapturaVisivel") {
        backdrop::capture_visible(w_.0 != 0);
        return LRESULT(1);
    }
    if m == reg_msg("ShellCapturaFeita") {
        ilha::captura(w_.0 != 0);
        return LRESULT(0);
    }
    if m == reg_msg("ShellJanelaAbrir") {
        // WacOSWindow.dll: janela nova, escondida e pintada
        abrir::open(HWND(w_.0 as *mut _), HWND(l.0 as *mut _));
        return LRESULT(0);
    }
    if m == reg_msg("ShellAmpliarFoto") {
        // WacOSWindow.dll: a janela já mudou de tamanho
        crate::ampliar::second_photo(HWND(w_.0 as *mut _));
        return LRESULT(0);
    }
    if m == reg_msg("ShellAmpliarPronto") {
        // a janela já reapareceu
        crate::ampliar::shown(HWND(w_.0 as *mut _));
        return LRESULT(0);
    }
    if m == reg_msg("ShellMenuVerde") {
        // ponteiro parado no botão verde (DLL ou app nosso)
        crate::verde::show(HWND(w_.0 as *mut _), POINT { x: (l.0 & 0xFFFF) as i16 as i32, y: ((l.0 >> 16) & 0xFFFF) as i16 as i32 });
        return LRESULT(0);
    }
    if m == reg_msg("ShellJanelaFechar") {
        // WacOSWindow.dll: a janela vai sumir agora
        return LRESULT(crate::ampliar::fechar(HWND(w_.0 as *mut _), l.0) as isize);
    }
    if m == reg_msg("ShellJanelaMinimizar") {
        // WacOSWindow.dll: a janela vai minimizar agora (cobre o caso em que o explorer segura o HSHELL_GETMINRECT)
        let mut r = RECT::default();
        return LRESULT(genio::on_min_rect(HWND(w_.0 as *mut _), &mut r) as isize);
    }
    if m == reg_msg("ShellDockPastas") {
        // o Finder fixou pastas no Dock (issue #469): relê o dock-pastas.txt
        dock::reload_settings();
        log!("dock: pastas fixadas pelo Finder");
        return LRESULT(0);
    }
    if m == reg_msg("ShellLaunchpadExtras") {
        let n = w_.0;
        if n > 0 {
            launchpad::recarregar_extras();
            log!("launchpad: {n} itens adicionados");
        }
        ilha::aviso(&comum::tr(if n > 0 { "Adicionado ao Launchpad" } else { "Já está no Launchpad" }));
        return LRESULT(0);
    }
    if m == reg_msg("ShellJanelasExcluidas") {
        // Ajustes mudou a lista dos programas sem a barra do Mac (janelas-excluidas.txt)
        crate::janelas::lista_mudou();
        return LRESULT(0);
    }
    if m == reg_msg("ShellIconeMudou") {
        apps::reload_icons();
        crate::barraicones::icons_changed();
        log!("ícone próprio: Dock, Alt+Tab, Launchpad e barra de menus recarregados");
        return LRESULT(0);
    }
    if m == WM_COPYDATA && l.0 != 0 {
        let cd = &*(l.0 as *const COPYDATASTRUCT);
        match cd.dwData {
            0x4143_4944 => {
                // 'DICA': a dica de um controle dentro de um app nosso (vazio = esconde); a do rust-glass em vidro
                if !remetente_wacos(w_) {
                    return LRESULT(0);
                }
                let t = copydata_text(cd, 1024).unwrap_or_default();
                if t.trim().is_empty() {
                    crate::dica::esconde();
                } else {
                    crate::dica::quer(h, &t, ui::dark());
                }
                return LRESULT(1);
            }
            0x474F_4C4A => {
                // 'JLOG': a WacOSWindow.dll conta uma mudança da barra do Mac numa janela (aceita/recusa, lado, motivo)
                if let Some(t) = copydata_text(cd, 1024) {
                    log!("barra: {}", t.chars().filter(|c| !c.is_control()).collect::<String>());
                }
                return LRESULT(1);
            }
            0x4C50_4150 => {
                // 'PAPL': o Ajustes escolheu o papel de parede
                return match copydata_text(cd, 4096) {
                    Some(p) => {
                        mesa::wallpaper_now(&p);
                        LRESULT(1)
                    }
                    None => LRESULT(0),
                };
            }
            0x514C_4F4B => {
                // 'QLOK': Quick Look pedido pelo Finder (vazio = fechar); responde já e abre logo depois
                let p = copydata_text(cd, 8192).unwrap_or_default();
                post(WM_APP + 77, 0, Box::into_raw(Box::new(p)) as isize);
                return LRESULT(1);
            }
            0x4952_4953 | 0x5452_4953 | 0x4152_4953 | 0x4C49_5242 => {
                // 'SIRI'/'SIRT' pergunta, 'SIRA' abre o campo, 'BRIL' mostra o brilho n na Ilha
                let Some(t) = copydata_text(cd, 16384) else { return LRESULT(0) };
                match cd.dwData {
                    0x4C49_5242 => ilha::brilho(t.trim().parse().unwrap_or(0)),
                    0x4152_4953 => post(WM_APP + 79, 0, 0),
                    _ => post(WM_APP + 78, (cd.dwData == 0x5452_4953) as usize, Box::into_raw(Box::new(t)) as isize),
                }
                return LRESULT(1);
            }
            0x4F58_494C => {
                // 'LIXO': o Finder pede Esvaziar Lixeira; o alerta abre fora do SendMessage dele
                post(WM_APP + 176, 0, 0);
                return LRESULT(1);
            }
            0x4B43_4F44 => {
                // 'DOCK': um app do WacOS pede para fixar um atalho no Dock (o Safari, em Arquivo > Adicionar ao Dock),
                // pelo mesmo caminho de um programa solto no Dock. Só de quem é da pasta do WacOS
                if !remetente_wacos(w_) {
                    log!("DOCK: recusado (quem mandou não é um app do WacOS)");
                    return LRESULT(0);
                }
                let Some(p) = copydata_text(cd, 4096) else { return LRESULT(0) };
                let ok = crate::apps::is_program_file(&p) && std::path::Path::new(&p).exists() && crate::apps::pin_path(&p, -1);
                log!("DOCK: {} {}", p.rsplit('\\').next().unwrap_or(""), if ok { "fixado" } else { "não pôde ser fixado" });
                if ok {
                    crate::dock::update();
                }
                return LRESULT(ok as isize);
            }
            0x4149_4C49 => {
                // 'ILIA': uma frase para a IA da Ilha como se tivesse sido falada (scripts e testes sem microfone)
                let Some(t) = copydata_text(cd, 16384) else { return LRESULT(0) };
                ilha::assistente_texto(&t);
                return LRESULT(1);
            }
            0x534A_5354 => {
                // 'SJST': o Ajustes manda "chave=valor" (ele pode estar num contêiner com outro %APPDATA%)
                if let Some(kv) = copydata_text(cd, 65536) {
                    if let Some((k, v)) = kv.split_once('=') {
                        if !k.is_empty() && k.len() < 128 && k == k.trim() && !kv.contains(['\n', '\r', '\0']) {
                            if ajuste_sensivel(k) && !remetente_wacos(w_) {
                                // GitLab #4 (D): o modo agente, o serviço da IA e as atualizações só pelos apps do WacOS
                                log!("SJST: {k} recusado (quem mandou não é um app do WacOS)");
                                return LRESULT(0);
                            }
                            shell::set_setting(k, v);
                            let _ = PostMessageW(h, reload, WPARAM(0), LPARAM(0));
                        }
                    }
                }
                return LRESULT(1);
            }
            0x414D_504C => {
                // 'AMPL': WacOSWindow.dll pede o ampliar animado
                #[repr(C)]
                struct Msg {
                    hwnd: u64,
                    from: RECT,
                    to: RECT,
                    flags: i32,
                    cap: u32,
                }
                if cd.cbData as usize != std::mem::size_of::<Msg>() || cd.lpData.is_null() {
                    return LRESULT(0);
                }
                let mm = &*(cd.lpData as *const Msg);
                return LRESULT(crate::ampliar::start(HWND(mm.hwnd as usize as *mut _), mm.from, mm.to, mm.flags, mm.cap) as isize);
            }
            _ => {
                return LRESULT(0);
            }
        }
    }
    if m == WM_APP + 79 {
        siri::abrir(true);
        return LRESULT(0);
    }
    if m == WM_APP + 78 && l.0 != 0 {
        let q = Box::from_raw(l.0 as *mut String);
        siri::perguntar_com(&q, w_.0 != 0);
        return LRESULT(0);
    }
    if m == WM_APP + 176 {
        dock::esvaziar_lixeira();
        return LRESULT(0);
    }
    if m == WM_APP + 77 && l.0 != 0 {
        let p = Box::from_raw(l.0 as *mut String);
        if p.is_empty() {
            quicklook::close();
        } else {
            // o Finder fica com o foco: as setas dele trocam o arquivo e o espaço fecha (issue #174)
            quicklook::toggle_with(&p, false);
        }
        return LRESULT(0);
    }
    if m == WM_SETTINGS_READ {
        finish_reload();
        return LRESULT(0);
    }
    if m == reload {
        request_reload(true);
        return LRESULT(0);
    }
    let shk = WM_SHELLHOOK.load(Ordering::Relaxed);
    if shk != 0 && m == shk {
        match w_.0 as u32 & 0x7FFF {
            HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED | HSHELL_WINDOWACTIVATED | HSHELL_REDRAW => {
                if w_.0 as u32 & 0x7FFF == HSHELL_WINDOWACTIVATED && shell::setting(comum::ampliacao::CANTOS_AO_MAXIMIZAR, "0") == "1" {
                    janelas::foreground(HWND(l.0 as *mut _));
                }
                changed();
                if w_.0 as u32 & 0x7FFF == HSHELL_REDRAW && w_.0 & 0x8000 != 0 {
                    let janela = HWND(l.0 as *mut _);
                    // "Pular quando chega uma notificação" desligado: o pisca da janela também não vai para os três
                    // botões dela (a WacOSWindow.dll deixa os botões como estavam)
                    if shell::setting("pulo_notificacao", "1") != "1" {
                        let _ = PostMessageW(janela, reg_msg("ShellJanelaPiscou"), WPARAM(0), LPARAM(0));
                    }
                    if let Some(a) = apps::of_window(janela) {
                        let agora = anim::now();
                        // dock_pulo_mac: o pedido dura até o app ir para a frente; um novo HSHELL_FLASH não recomeça a contagem
                        let pulo_mac = shell::setting("dock_pulo_mac", "0") == "1";
                        if shell::setting("pulo_notificacao", "1") == "1" && apps::comeca_atencao(a.attention_at, agora, pulo_mac, apps::em_uso(&a.id)) {
                            a.attention_at = agora;
                            dock::start_bounce();
                        }
                    }
                }
            }
            HSHELL_GETMINRECT => {
                // para onde a janela encolhe ao minimizar: o Dock
                let shi = l.0 as *mut SHELLHOOKINFO;
                if !shi.is_null() {
                    let mut r = RECT::default();
                    if genio::on_min_rect((*shi).hwnd, &mut r) {
                        (*shi).rc = r;
                        return LRESULT(1);
                    }
                    r = dock::minimize_target((*shi).hwnd);
                    if r.right > r.left {
                        (*shi).rc = r;
                        SetTimer(msg(), 7, 450, None);
                        return LRESULT(1);
                    }
                }
            }
            _ => {}
        }
        return LRESULT(0);
    }
    match m {
        WM_TIMER => {
            match w_.0 {
                7 => {
                    let _ = KillTimer(msg(), 7);
                    changed();
                }
                1 => {
                    finish_reload(); // recover if posting the worker notification failed
                    {
                        // issue #335: a Economia de energia liga e desliga sem aviso nos ajustes: o vidro é refeito
                        static SEM_T: AtomicI32 = AtomicI32::new(-1);
                        let st_ = crate::backdrop::sem_transparencia() as i32;
                        let antes = SEM_T.swap(st_, Ordering::Relaxed);
                        if antes >= 0 && antes != st_ {
                            crate::backdrop::reload();
                        }
                    }
                    if STOP_OTHER_MAPS.load(Ordering::Relaxed) && (SWAP_LEFT_MODS.load(Ordering::Relaxed) || MAC_SPACE_KEYS.load(Ordering::Relaxed)) {
                        update_keyboard_remap();
                    }
                    static TICKS: AtomicU32 = AtomicU32::new(0);
                    let tick = TICKS.fetch_add(1, Ordering::Relaxed);
                    janelas::recolher32();
                    if tick % 60 == 0 {
                        auto_appearance();
                        dynamic_wallpaper();
                    }
                    if tick % 15 == 0 {
                        janelas::recolher_processos();
                        slideshow_wallpaper();
                    }
                    let t = crate::anim::now();
                    check_fullscreen();
                    crate::anim::lento("tique: check_fullscreen", t);
                    // Window events still refresh immediately. Only slow the fallback scan
                    // while a foreground game covers the only display.
                    let gaming = tela_cheia() && jogo::vidro_pausado() && jogo::na_frente();
                    if app_refresh_due(tick, gaming, GetSystemMetrics(SM_CMONITORS)) {
                        let t = crate::anim::now();
                        changed();
                        crate::anim::lento("tique: changed (apps)", t);
                    }
                    let t = crate::anim::now();
                    hide_taskbars();
                    crate::anim::lento("tique: hide_taskbars", t);
                    let t = crate::anim::now();
                    apply_work_area();
                    crate::anim::lento("tique: apply_work_area", t);
                    let t = crate::anim::now();
                    // a reserva do Finder e a Captura residente conferidas numa thread (procurar as janelas e abrir os
                    // processos não passam pela thread da interface); uma de cada vez
                    static CONFERINDO: AtomicBool = AtomicBool::new(false);
                    if !CONFERINDO.swap(true, Ordering::SeqCst) {
                        let reserva = shell::setting("finder_reserva", "1") == "1";
                        std::thread::spawn(move || {
                            finder_exit::check();
                            if reserva {
                                ensure_reserve();
                            } else if let Ok(spare) = FindWindowW(w!("ArquivosJanela"), w!("\u{200B}ArquivosReserva")) {
                                // Finder checks its state again when it handles this message.
                                let _ = PostMessageW(spare, WM_APP + 8, WPARAM(0), LPARAM(0));
                            }
                            ensure_screenshot();
                            CONFERINDO.store(false, Ordering::SeqCst);
                        });
                    }
                    crate::anim::lento("tique: reserva do Finder e Captura", t);
                }
                2 => tray::keepalive(),
                _ => {}
            }
            return LRESULT(0);
        }
        WM_HOTKEY => {
            quit("atalho Ctrl+Alt+Shift+F12");
            return LRESULT(0);
        }
        WM_APP_SETTINGS => {
            // 1 = Win+U: a Acessibilidade (issue #350)
            shell::open_settings(if w_.0 == 1 { "ms-settings:easeofaccess" } else { "" });
            return LRESULT(0);
        }
        WM_WORKSPACE_ARROW => {
            let dir = if w_.0 == 0 { -1 } else { 1 };
            if missioncontrol::is_open() {
                missioncontrol::switch_desk_delta(dir);
            } else {
                crate::espaco_slide::keyboard_switch(dir);
            }
            return LRESULT(0);
        }
        WM_APP_SNAP => {
            let fg = GetForegroundWindow();
            if fg.0.is_null() {
                return LRESULT(0);
            }
            if w_.0 == VK_LEFT.0 as usize || w_.0 == VK_RIGHT.0 as usize {
                let root = GetAncestor(fg, GA_ROOT);
                if !root.0.is_null() && !apps::is_shell_window(root) && GetWindowLongW(root, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 {
                    encaixe::half(root, w_.0 == VK_RIGHT.0 as usize);
                }
                return LRESULT(0);
            }
            // o "ampliar" do Mac (MacJanela.dll): ocupa a área de trabalho e mantém cantos e sombra
            let zoom = reg_msg("MacJanelaAmpliar");
            let ampliada = !GetPropW(fg, w!("MacJanelaAmpliada")).is_invalid();
            let subir = w_.0 == VK_UP.0 as usize;
            if [w!("MacJanelaLeve"), w!("WacOSZoomWindow")].into_iter().any(|p| !GetPropW(fg, p).is_invalid()) {
                let _ = PostMessageW(fg, comum::ampliacao::mensagem_cantos(), WPARAM(usize::from(!subir)), LPARAM(0));
                return LRESULT(0);
            }
            if subir {
                if !ampliada && !IsZoomed(fg).as_bool() {
                    let _ = PostMessageW(fg, zoom, WPARAM(0), LPARAM(0));
                }
            } else if ampliada {
                let _ = PostMessageW(fg, zoom, WPARAM(0), LPARAM(0));
            } else {
                if IsZoomed(fg).as_bool() {
                    let _ = ShowWindowAsync(fg, SW_RESTORE);
                } else {
                    let mut r = RECT::default();
                    genio::on_min_rect(fg, &mut r);
                    let _ = ShowWindowAsync(fg, SW_MINIMIZE);
                }
            }
            return LRESULT(0);
        }
        WM_APP_MISSION => {
            if launchpad::is_open() {
                launchpad::toggle();
            }
            shell::libera_frente();
            missioncontrol::toggle();
            return LRESULT(0);
        }
        WM_APP_EXPOSE => {
            let fg = GetForegroundWindow();
            let root = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOTOWNER) };
            if apps::refresh() {
                dock::update();
            }
            let a = if !root.0.is_null() && !apps::is_shell_window(root) { apps::of_window(root) } else { None };
            match a {
                Some(a) => {
                    let (id, name) = (apps::expose_id_of(&a.id, &a.exe), a.name.clone());
                    if launchpad::is_open() {
                        launchpad::toggle();
                    }
                    shell::libera_frente();
                    missioncontrol::toggle_app(&id, &name);
                }
                None => log!("Exposé do app: a janela da frente não é de um app do Dock"),
            }
            return LRESULT(0);
        }
        WM_APP_MACKEY => {
            let fg = GetForegroundWindow();
            let root = if fg.0.is_null() { HWND::default() } else { GetAncestor(fg, GA_ROOT) };
            if root.0.is_null() || apps::is_shell_window(root) || apps::is_shell_window(GetAncestor(root, GA_ROOTOWNER)) {
                return LRESULT(0);
            }
            if w_.0 == 'W' as usize {
                log!("atalho Win+W: fechando a janela {:?}", root.0);
                let _ = PostMessageW(root, WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
                return LRESULT(0);
            }
            let mudou = apps::refresh();
            let a = apps::of_window(GetAncestor(root, GA_ROOTOWNER)).or_else(|| apps::of_window(root));
            let Some(a) = a else {
                if mudou {
                    dock::update();
                }
                log!("atalho Win+{}: janela da frente sem app no Dock", w_.0 as u8 as char);
                return LRESULT(0);
            };
            if w_.0 == 'Q' as usize {
                if a.finder {
                    if mudou {
                        dock::update();
                    }
                    return LRESULT(0); // como no Mac: o Finder não se encerra
                }
                log!("atalho Win+Q: encerrando {}", a.name);
                apps::quit(a);
            } else {
                log!("atalho Win+H: ocultando {}", a.name);
                apps::hide(a);
            }
            dock::update();
            return LRESULT(0);
        }
        WM_APP_LOCK => {
            bloqueio::lock();
            return LRESULT(0);
        }
        WM_APP_MONITOR => {
            crate::apps::espera_abrir(); // a tecla foi engolida pelo gancho: o app aberto não ganhava a frente (issue #268)
            if w_.0 == 1 {
                shell::open_force_quit(false);
            } else {
                shell::open_monitor();
            }
            return LRESULT(0);
        }
        WM_APP_PROPRIO => {
            crate::teclas::executa_proprio(w_.0);
            return LRESULT(0);
        }
        WM_APP_SWITCH => {
            seletor::step(w_.0 as isize as i32);
            return LRESULT(0);
        }
        WM_APP_ESTANTE => {
            crate::prateleira::alterna();
            return LRESULT(0);
        }
        WM_APP_CICLA => {
            cicla_janelas_do_app(w_.0 != 0);
            return LRESULT(0);
        }
        WM_APP_SWITCH_KEY => {
            seletor::key(w_.0 as u32);
            return LRESULT(0);
        }
        WM_APP_SWITCH_END => {
            seletor::release();
            return LRESULT(0);
        }
        WM_APP_SIRI => {
            if launchpad::is_open() {
                launchpad::toggle();
            }
            if spotlight::is_open() {
                spotlight::toggle();
            }
            shell::libera_frente();
            siri::abrir(false);
            return LRESULT(0);
        }
        WM_APP_SPOTLIGHT => {
            if launchpad::is_open() {
                launchpad::toggle();
            }
            shell::libera_frente();
            spotlight::toggle();
            return LRESULT(0);
        }
        WM_APP_LAUNCHPAD => {
            shell::libera_frente();
            launchpad::toggle();
            return LRESULT(0);
        }
        WM_APP_WINKEY => {
            if w_.0 == 'X' as usize {
                crate::winx::abrir();
                return LRESULT(0);
            }
            if w_.0 == 'P' as usize {
                crate::projetar::abrir();
                return LRESULT(0);
            }
            mesa::win_key(w_.0 as u16);
            return LRESULT(0);
        }
        WM_APP_CAPTURA => {
            screenshot(w_.0 as i32, l.0 != 0);
            return LRESULT(0);
        }
        WM_APP_VOLUME => {
            let vk = w_.0 as u32;
            if vk == VK_F14.0 as u32 || vk == VK_F15.0 as u32 {
                central::brilho_passo(if vk == VK_F15.0 as u32 { 1 } else { -1 }); // brilho (issue #38)
            } else if [VK_MEDIA_PLAY_PAUSE, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP].iter().any(|v| v.0 as u32 == vk) {
                let c = if vk == VK_MEDIA_NEXT_TRACK.0 as u32 {
                    1
                } else if vk == VK_MEDIA_PREV_TRACK.0 as u32 {
                    2
                } else if vk == VK_MEDIA_STOP.0 as u32 {
                    3
                } else {
                    0
                };
                atalhos::media_command("", "", c); // issue #37
            } else {
                som::key(vk, l.0 != 0);
            }
            return LRESULT(0);
        }
        WM_SYSCOMMAND if w_.0 & 0xFFF0 == SC_TASKLIST as usize => {
            // Ctrl+Esc com o Shell como Taskman (sem Explorador): Launchpad
            shell::libera_frente();
            launchpad::toggle();
            return LRESULT(0);
        }
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_ENDSESSION => {
            if w_.0 != 0 {
                log!("fim da sessão do Windows");
                SESSION_ENDING.store(true, Ordering::Relaxed);
                restore();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w_, l)
}
/// o processo roda com direitos de administrador (ficha elevada)?
pub(crate) fn esta_elevado() -> bool {
    use comum::windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return false;
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0u32;
        let ok = GetTokenInformation(tok, TokenElevation, Some(&mut e as *mut _ as *mut std::ffi::c_void), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut n).is_ok();
        let _ = CloseHandle(tok);
        ok && e.TokenIsElevated != 0
    }
}
/// executar_admin=1 (docs\executar-como-admin.ps1): o Windows abre o Shell sem administrador e, com ele, os jogos e apps
/// elevados ficavam sem o Alt+Tab e os atalhos do WacOS (o Windows não entrega as teclas de uma janela elevada a um
/// gancho comum). O Shell pede à tarefa "WacOS-Admin" (nível mais alto) para abrir uma cópia elevada e espera ela
/// aparecer; sem a tarefa, sem a resposta em 20 s ou com --sem-admin, esta cópia segue como está.
fn relancar_como_admin(args: &[String]) -> bool {
    use std::os::windows::process::CommandExt;
    if args.iter().any(|a| a == "--sem-admin") || comum::ajustes::setting("executar_admin", "0") != "1" || esta_elevado() {
        return false;
    }
    let dir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let ok = std::process::Command::new(format!("{dir}\\System32\\schtasks.exe")).args(["/Run", "/TN", "WacOS-Admin"]).creation_flags(0x0800_0000).status().is_ok_and(|s| s.success());
    if !ok {
        return false;
    }
    for _ in 0..80 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        if unsafe { FindWindowW(w!("ShellMensagens"), None) }.is_ok_and(|h| !h.0.is_null()) {
            return true;
        }
    }
    false
}
unsafe fn confirmar_reinicio(janela: HWND, pid: u32) {
    let mut dono = 0;
    if GetWindowThreadProcessId(janela, Some(&mut dono)) != 0 && dono == pid {
        let _ = PostMessageW(janela, reg_msg("ShellReiniciarConfirmado"), WPARAM(0), LPARAM(0));
    }
}

#[test]
fn confirma_reinicio_so_para_a_janela_do_processo_esperado() {
    unsafe {
        let hi = HINSTANCE(GetModuleHandleW(None).unwrap().0);
        let janela = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hi, None).unwrap();
        let pronto = reg_msg("ShellReiniciarConfirmado");
        let mut msg = MSG::default();
        let pid = GetCurrentProcessId();
        confirmar_reinicio(janela, pid.wrapping_add(1));
        let errado = PeekMessageW(&mut msg, janela, pronto, pronto, PM_REMOVE).as_bool();
        confirmar_reinicio(janela, pid);
        let certo = PeekMessageW(&mut msg, janela, pronto, pronto, PM_REMOVE).as_bool();
        DestroyWindow(janela).unwrap();
        assert!(!errado && certo);
    }
}

/// o Shell de verdade: janelas, ganchos, barra do Windows escondida e o laço de mensagens. Nunca roda no modo foto.
pub fn rodar(args: &[String]) -> i32 {
    if migrar::trocar_pelo_novo() {
        return 0;
    }
    unsafe {
        if let Some(i) = args.iter().position(|a| a == "--depois-de") {
            // reinício: espera o Shell antigo sair (até 20 s)
            if let Some(pid) = args.get(i + 1).and_then(|p| p.parse().ok()) {
                if let Ok(old) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                    // Confirme apenas ao Shell cujo processo vamos aguardar.
                    if let Ok(janela) = FindWindowW(w!("ShellMensagens"), None) {
                        confirmar_reinicio(janela, pid);
                    }
                    WaitForSingleObject(old, 20000);
                    let _ = CloseHandle(old);
                }
            }
        }
        if bloqueio::watchdog(args) || mesa::watchdog(args) || mesa::vigia_partida(args) || vigia_teclado(args) {
            return 0;
        }
        if relancar_como_admin(args) {
            return 0; // a cópia elevada assumiu
        }
        let single = CreateMutexW(None, true, w!("ShellProprioUmaInstancia")).unwrap_or_default();
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // reinício: o Shell antigo ainda não largou: espera ele sair (até 60 s)
            let r = if args.iter().any(|a| a == "--depois-de") { WaitForSingleObject(single, 60000) } else { WAIT_TIMEOUT };
            if r != WAIT_OBJECT_0 && r != WAIT_ABANDONED {
                return 0;
            }
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hi: HINSTANCE = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        shell::set_inst(hi);
        let dir = shell::dir();
        // o log da sessão anterior fica em shell-anterior.log
        let _ = std::fs::rename(format!("{dir}\\shell.log"), format!("{dir}\\shell-anterior.log"));
        shell::log_abrir(&format!("{dir}\\shell.log"));
        log!("Shell iniciando (porte em Rust)");
        mesa::vigia_partida_inicia(); // tela preta se a partida falhar antes do vigia da mesa
        let _ = OleInitialize(None);
        if !ui::init() {
            log!("erro: Direct2D/DirectWrite");
            return 1;
        }
        shell::load_settings();
        // só no Shell de verdade, nunca nos processos vigias: no main() cada um deles subia estas threads também, contando o
        // Tempo de Uso de novo por cima do mesmo arquivo. E baixar_simbolos=0 só vale com os ajustes já lidos
        crate::tempo_tela::iniciar();
        crate::semwin::agendar();
        crate::sf_baixar::iniciar();
        backdrop::reload();
        anim::REDUCE_MOTION.store(shell::setting("reduzir_movimento", "0") == "1" || liquid::system1_ajuste(), Ordering::Relaxed); // System 1: sem animação
        anim::WORKSPACE_ANIMS.store(shell::setting("animar_espacos", "1").trim() != "0", Ordering::Relaxed);
        migrar::registro();
        if shell::setting("finder_volta", "") == "1" {
            // voltando depois de "Desligar o WacOS": as pastas e o Win+E voltam ao Finder (issue #1)
            shell::set_setting("finder_volta", "");
            let finder = format!("{dir}\\{}", nomes::EXE_FINDER);
            if std::path::Path::new(&finder).exists() {
                shell::set_setting("finder_padrao", "1");
                shell::abrir(Some("open"), &finder, "--quieto --padrao on", "", SW_HIDE);
                log!("finder: de volta depois do Desligar (finder_padrao=1, --padrao on)");
            }
        }
        boot::show(hi);
        SetUnhandledExceptionFilter(Some(on_crash));
        let mut ow = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut ow as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        *ORIG_WORK.lock().unwrap() = ow;
        apps::load(&format!("{dir}\\{}", nomes::EXE_FINDER));
        apps::refresh();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(msg_proc), hInstance: hi, lpszClassName: w!("ShellMensagens"), ..Default::default() });
        let g_msg = CreateWindowExW(WS_EX_TOOLWINDOW, w!("ShellMensagens"), w!(""), WS_POPUP, 0, 0, 0, 0, None, None, hi, None).unwrap_or_default();
        MSG_WND.store(g_msg.0 as isize, Ordering::Relaxed);
        shell::set_msg_wnd(g_msg);
        apps::ours().push(g_msg);
        let _ = WTSRegisterSessionNotification(g_msg, NOTIFY_FOR_THIS_SESSION);
        let _ = ChangeWindowMessageFilterEx(g_msg, RegisterWindowMessageW(w!("WacOSMenuVidro")), MSGFLT_ALLOW, None);
        let _ = comum::windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(g_msg, comum::windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION);
        crate::bloqueio_midia::start();
        atualizacao::start(g_msg);
        // cantos do Mac pelo DWM (cantos_dwm=1): o ajudante elevado desta versão ainda não instalado pede o UAC uma vez,
        // depois que o Shell subiu; recusado, o ajuste volta a desligado
        if shell::setting("cantos_dwm", "0") == "1" && !comum::cantos_dwm::instalado() {
            let _ = std::thread::Builder::new().name("cantos_dwm".into()).spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(8));
                if !comum::cantos_dwm::instalar_se_preciso() {
                    log!("cantos_dwm: ajudante não instalado (UAC recusado?): ajuste desligado");
                    shell::set_setting("cantos_dwm", "0");
                }
            });
        } else if shell::setting("cantos_dwm", "0") == "1" {
            // o vigia sai junto com o Shell: abre de novo pela tarefa (sem UAC); já rodando, não faz nada
            let _ = std::thread::Builder::new().name("cantos_dwm".into()).spawn(comum::cantos_dwm::iniciar);
        }
        hide_taskbars();
        SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_barra_windows), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        boot::progress(0.2);
        let ok = menubar::create(hi) && dock::create(hi) && launchpad::create(hi) && missioncontrol::create(hi) && central::create(hi) && spotlight::create(hi) && alertas::create(hi) && sobre::create(hi) && seletor::create(hi) && som::create(hi);
        // o deslize entre Mesas (opcional, desligado por padrão, GitHub #76) não impede o Shell de subir
        if !crate::espaco_slide::create(hi) {
            log!("espaço: janela do deslize não criada; o deslize fica desligado");
        }
        if !ok {
            log!("erro criando as janelas");
            restore();
            return 1;
        }
        if !crate::executar::create(hi) {
            log!("executar: janela não criada");
        }
        if !crate::paineis::create(hi) {
            log!("paineis: janela não criada");
        }
        crate::alerta_bateria::conferir(); // a carga de agora, para comparar depois
        if !crate::bateria_barra::create(hi) {
            log!("bateria_barra: janela não criada");
        }
        if !crate::clima_barra::create(hi) {
            log!("clima_barra: janela não criada");
        }
        if !crate::foco_barra::create(hi) {
            log!("foco_barra: janela não criada");
        }
        if !crate::wifi_barra::create(hi) {
            log!("wifi_barra: janela não criada");
        }
        if !crate::novidades::create(hi) {
            log!("novidades: janela não criada");
        }
        if !crate::iconpicker::create(hi) {
            log!("iconpicker: janela não criada");
        }
        // "Só Dock e barra de menus": o que não é a barra nem o Dock fica de fora
        let so_dock = shell::so_dock();
        if so_dock {
            log!("modo: só Dock e barra de menus");
        }
        instalados::start();
        indice::start();
        if !so_dock {
            revelar::start();
            ponteiro::start();
        }
        ponteiro::tema_leopard(liquid::leopard());
        if !shell::foto() {
            comum::cursor::sync();
        }
        genio::create(hi);
        palco::recupera();
        if !so_dock {
            palco::sync();
            widgets::create(hi);
        }
        notificacoes::create(hi);
        ilha::create(hi);
        crate::copiados::create(hi);
        if !so_dock {
            notarapida::create(hi);
            crate::prateleira::create(hi);
            progresso::create(hi);
            cantos::start();
            crate::cantos_tela::sync(); // cantos arredondados na tela (cantos_tela)
        }
        jogo::start();
        leve::start();
        crate::neve::start(); // a thread confere o ajuste sozinha; desligado, a janela fica escondida
        brilho::start();
        gestos::sync();
        crate::mouse_atalhos::start(hi);
        boot::progress(0.7);
        tray::start(Box::new(menubar::bandeja_mudou));
        mesa::start(hi, g_msg);
        mesa::vigia_partida_pronta();
        menus::start();
        if !so_dock {
            dialogs::start();
            janelas::start();
            encaixe::start();
            crate::desempenho::iniciar();
            memoria::start();
            pastas::start();
        }
        limites::start();
        if !so_dock {
            sombras::start();
        }
        crate::fixas::start();
        hide_taskbars();
        if barra_secundaria() {
            secondary_taskbars_on(); // GitHub #14
        } else {
            secondary_taskbars_off();
        }
        sync_barra_secundaria(); // guarda o valor de agora (as mudanças depois vêm pelo Ajustes)
        apply_work_area();
        WM_SHELLHOOK.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        let _ = RegisterShellHookWindow(g_msg);
        let _ = RegisterHotKey(g_msg, 1, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_F12.0 as u32);
        // só Dock: a tecla Windows, o Alt+Tab e a captura de tela ficam com o Windows
        refresh_keyboard_flags(so_dock);
        // captura_mac=0: Win+Shift+S/3/4/5 ficam com a ferramenta do Windows e a Captura residente fecha
        let captura_mac = shell::setting("captura_mac", "1") != "0";
        CAPTURA_EXE.store(!so_dock && captura_mac && std::path::Path::new(&format!("{dir}\\{}", nomes::EXE_SCREENSHOT)).exists(), Ordering::Relaxed);
        if CAPTURA_EXE.load(Ordering::Relaxed) {
            ensure_screenshot();
        } else {
            unsafe {
                if let Ok(w_) = FindWindowW(w!("SequoiaCapturaMsg"), None) {
                    let _ = PostMessageW(w_, RegisterWindowMessageW(w!("SequoiaCaptura")), WPARAM(0), LPARAM(0));
                    log!("Captura de Tela do WacOS desligada (captura_mac=0): residente fechada");
                }
            }
        }
        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_win_event), 0, 0, WINEVENT_OUTOFCONTEXT);
        crate::mydockfinder::start();
        jogo::gancho_posicao(on_win_event, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        crate::configuracoes::iniciar();
        crate::sem_windows::iniciar(); // telas do Windows escondidas e o DontShowUI (crash_mac)
        crate::falhas::sync();
        SetTimer(g_msg, 1, 1000, None);
        SetTimer(g_msg, 2, 200, None);
        log!("pronto: {} apps no Dock", apps::list().len());
        // BETA-TEST (WacOSTroca --iniciar): o aviso de "subiu bem"; sem ele em 90 s o vigia volta para o C++
        if !shell::foto() {
            let _ = std::fs::write(std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Shell").join("beta-ok.txt"), std::process::id().to_string());
        }
        boot::done();
        crate::novidades::ao_iniciar(); // uma vez por versão, alguns segundos depois de subir
        mesa::run_startup_apps();
        preload_apps();
        sentinela::start(g_msg);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            mesa::pulse(); // o vigia vê o pulso também com a fila sempre cheia
            sentinela::ULTIMA_MSG.store(m.message, Ordering::Relaxed);
            sentinela::ULTIMA_JANELA.store(m.hwnd.0 as isize, Ordering::Relaxed);
            let _ = TranslateMessage(&m);
            let t0 = crate::anim::now();
            DispatchMessageW(&m);
            // o que segura a thread da interface (os trancos da Ilha e da Central, 18/12): toda mensagem que levou
            // mais de 25 ms, com a janela e o timer, no log (as 60 primeiras e depois uma a cada 20)
            let ms = crate::anim::now() - t0;
            if ms > 25.0 {
                static LENTAS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = LENTAS.fetch_add(1, Ordering::Relaxed);
                if n < 60 || n % 20 == 0 {
                    let mut c = [0u16; 64];
                    let k = GetClassNameW(m.hwnd, &mut c).max(0) as usize;
                    log!(
                        "interface: mensagem 0x{:04X} (w {}) em {} levou {ms:.0} ms",
                        m.message,
                        if m.message == WM_TIMER { m.wParam.0 } else { 0 },
                        if m.hwnd.0.is_null() { "(thread)".to_string() } else { String::from_utf16_lossy(&c[..k]) }
                    );
                }
            }
        }
        let _ = WTSUnRegisterSessionNotification(g_msg);
        restore();
        let _ = DeregisterShellHookWindow(g_msg);
        // sai direto, com tudo já devolvido ao Windows (as threads de fundo ainda rodando escreviam no log fechado)
        shell::log_descarrega();
        let _ = ReleaseMutex(single);
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::{key_thread_needed, visao_pedida};

    #[test]
    fn dock_mode_win_space_opens_spotlight_and_keeps_windows_shortcuts() {
        use super::{DockSpot, DockSpotPasso};
        let (win, space, e) = (0x5Bu32, 0x20u32, 'E' as u32);
        let mut d = DockSpot::default();
        // Win+Espaço: dispara no aperto, engole a repetição e o soltar do Espaço; no soltar do Win, a tecla muda
        // antes do Win injetado (para o Iniciar não abrir)
        assert_eq!(d.tecla(win, true, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(space, true, false, false, false), DockSpotPasso::Dispara);
        assert_eq!(d.tecla(space, true, false, false, false), DockSpotPasso::Engole);
        assert_eq!(d.tecla(space, false, false, false, false), DockSpotPasso::Engole);
        assert_eq!(d.tecla(win, false, false, false, false), DockSpotPasso::SoltaWin(win));
        // depois do combo, um Espaço normal e o Win sozinho continuam do Windows
        assert_eq!(d.tecla(space, true, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(space, false, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(win, true, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(win, false, false, false, false), DockSpotPasso::Passa);
        // combinações do Windows (Win+E) passam inteiras, sem tecla muda no soltar
        assert_eq!(d.tecla(win, true, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(e, true, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(e, false, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(win, false, false, false, false), DockSpotPasso::Passa);
        // Win+Ctrl+Espaço não é o atalho do Spotlight e passa inteiro para o Windows
        assert_eq!(d.tecla(win, true, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(space, true, false, true, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(space, false, false, true, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(win, false, false, false, false), DockSpotPasso::Passa);
        // soltar o Win antes do Espaço continua engolindo o soltar do Espaço (o combo usou o Win)
        assert_eq!(d.tecla(win, true, false, false, false), DockSpotPasso::Passa);
        assert_eq!(d.tecla(space, true, false, false, false), DockSpotPasso::Dispara);
        assert_eq!(d.tecla(win, false, false, false, false), DockSpotPasso::SoltaWin(win));
        assert_eq!(d.tecla(space, false, false, false, false), DockSpotPasso::Engole);
    }

    #[test]
    fn win_tab_devolvido_ao_windows_deixa_a_visao_de_tarefas_aberta() {
        assert!(!visao_pedida(0, 500)); // nunca pedida: o gesto continua abrindo o Mission Control
        assert!(visao_pedida(10_000, 10_300));
        assert!(!visao_pedida(10_000, 12_000));
        assert!(visao_pedida(u32::MAX - 100, 200)); // o GetTickCount deu a volta
    }

    #[test]
    fn held_win_x_and_win_p_never_reach_windows() {
        use super::{menu_do_win, MenuDoWin};
        let (sim, nao) = (|| true, || false);
        for vk in ['X' as u32, 'P' as u32] {
            assert_eq!(menu_do_win(vk, false, sim, sim), MenuDoWin::Abre);
            assert_eq!(menu_do_win(vk, true, sim, sim), MenuDoWin::Engole);
            assert_eq!(menu_do_win(vk, true, nao, nao), MenuDoWin::Passa);
        }
        assert_eq!(menu_do_win('P' as u32, false, sim, nao), MenuDoWin::Passa);
        assert_eq!(menu_do_win('L' as u32, false, sim, sim), MenuDoWin::Passa);
    }

    #[test]
    fn only_single_display_fullscreen_games_defer_the_fallback_scan() {
        for tick in 1..=10 {
            assert!(super::app_refresh_due(tick, false, 1));
            assert!(super::app_refresh_due(tick, true, 2));
            assert_eq!(super::app_refresh_due(tick, true, 1), tick % 5 == 0);
        }
    }

    #[test]
    fn refresh_deadline_covers_the_first_tick_and_wraparound() {
        assert!(super::refresh_pending(25_000, 10_000));
        assert!(super::refresh_pending(25_000, 24_999));
        assert!(!super::refresh_pending(25_000, 25_000));
        assert!(!super::refresh_pending(25_000, 25_001));
        assert!(super::refresh_pending(10_000, u32::MAX - 4_999));
        assert!(!super::refresh_pending(0, u32::MAX - 1));
    }

    #[test]
    fn key_thread_stays_needed_for_custom_shortcuts_and_spotlight_hotkey() {
        assert!(!key_thread_needed(false, false, false, false, false, false, 0, false, false, false));
        assert!(key_thread_needed(true, false, false, false, false, false, 0, false, false, false)); // Win+Espaço no modo só Dock
        assert!(key_thread_needed(true, false, false, false, false, false, 1, false, false, false));
        assert!(key_thread_needed(true, false, false, false, false, false, 0, true, false, false));
        assert!(key_thread_needed(false, false, true, false, false, false, 0, false, false, false));
        assert!(key_thread_needed(true, false, false, false, false, false, 0, false, false, true));
    }

    #[test]
    fn tecla_crua_empacotada_volta_igual() {
        for vk in [0u16, 0x20, 0x5B, 0xE8, 0xFFFF] {
            for solta in [false, true] {
                for real in [false, true] {
                    assert_eq!(super::desempacota_tecla(super::empacota_tecla(vk, solta, real)), (vk, solta, real));
                }
            }
        }
    }

    #[test]
    fn second_win_i_in_the_same_win_press_keeps_windows_settings() {
        use super::{passo_win_i, PassoWinI};
        assert_eq!(passo_win_i(0, true, false, false), PassoWinI::Fica(1)); // 1º Win+I: o nosso Ajustes
        assert_eq!(passo_win_i(1, true, true, false), PassoWinI::Fica(1)); // repetição da tecla segurada
        assert_eq!(passo_win_i(1, false, true, false), PassoWinI::Fica(2));
        assert_eq!(passo_win_i(2, true, true, false), PassoWinI::ConfiguracoesDoWindows);
        assert_eq!(passo_win_i(2, true, true, true), PassoWinI::Fica(2));
        assert_eq!(passo_win_i(0, true, true, false), PassoWinI::Fica(0)); // Win+I depois de outro atalho
    }

    #[test]
    fn windows_gets_the_win_key_it_never_saw() {
        use super::win_falta_ao_windows;
        assert!(win_falta_ao_windows(true, false, false)); // segurado na mesa
        assert!(win_falta_ao_windows(false, true, false)); // Win+Shift+S com o Spotlight aberto
        assert!(!win_falta_ao_windows(false, true, true)); // depois de um atalho nosso (Win+E)
        assert!(!win_falta_ao_windows(false, false, false)); // o Windows já o viu descer
    }

    #[test]
    fn args_do_vigia_do_teclado() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(super::args_vigia_teclado(&a(&["--teclado-vigia", "1234", "5678"])), Some((1234, 5678)));
        assert_eq!(super::args_vigia_teclado(&a(&["--teclado-vigia", "0", "5678"])), None);
        assert_eq!(super::args_vigia_teclado(&a(&["--teclado-vigia", "1234"])), None);
        assert_eq!(super::args_vigia_teclado(&a(&["--mesa-vigia", "1234", "5678"])), None);
        assert!(!super::vigia_teclado(&a(&["--mesa-vigia", "1234"])));
        // argumentos ruins: o modo é reconhecido e sai na hora, sem virar um Shell
        assert!(super::vigia_teclado(&a(&["--teclado-vigia", "x"])));
    }

    #[test]
    fn win_u_is_ours_only_when_replacing_windows_settings() {
        use super::win_u_nosso;
        assert!(win_u_nosso('U' as u32, false, || true));
        assert!(!win_u_nosso('U' as u32, false, || false)); // ajuste desligado: o Windows trata
        assert!(!win_u_nosso('U' as u32, true, || true)); // Win+Ctrl+U etc.
        assert!(!win_u_nosso('I' as u32, false, || true));
    }
}

#[cfg(test)]
mod testes_tela_cheia {
    use super::*;
    use comum::windows::core::w;

    #[test]
    fn sem_borda_um_pixel_menor_que_a_tela_e_tela_cheia() {
        unsafe {
            let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let cheia = |largura: i32, altura: i32| {
                let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!("fullscreen test"), WS_POPUP | WS_VISIBLE, 0, 0, largura, altura, None, None, None, None).unwrap();
                let r = is_fullscreen(h);
                let _ = DestroyWindow(h);
                r
            };
            assert!(cheia(cx, cy));
            assert!(cheia(cx - 1, cy - 1)); // 150% de escala: 2559x1599 numa tela 2560x1600
            assert!(!cheia(cx - 3, cy));
            assert!(!cheia(cx, cy - 3));
        }
    }

    #[test]
    fn jogo_no_topo_da_area_de_trabalho_e_reconhecido_para_voltar_ao_monitor() {
        let m = RECT { left: 0, top: 0, right: 2560, bottom: 1600 };
        let wa = RECT { left: 0, top: 45, right: 2560, bottom: 1600 };
        // Rocket League em Borderless: 2560x1600 em (0,45), o pé em 1645
        assert!(jogo_deslocado_pela_barra(RECT { left: 0, top: 45, right: 2560, bottom: 1645 }, wa, m));
        // No lançamento o Unreal põe a mesma janela em (0,90), dois traços da barra abaixo do topo
        assert!(jogo_deslocado_pela_barra(RECT { left: 0, top: 90, right: 2560, bottom: 1690 }, wa, m));
        // 150% de escala: 2559x1599 ainda é o mesmo caso
        assert!(jogo_deslocado_pela_barra(RECT { left: 0, top: 45, right: 2559, bottom: 1644 }, wa, m));
        assert!(jogo_deslocado_pela_barra(RECT { left: 0, top: 90, right: 2559, bottom: 1689 }, wa, m));
        // janela do tamanho da área de trabalho (não passaria do monitor) não é tela cheia sem borda
        assert!(!jogo_deslocado_pela_barra(RECT { left: 0, top: 45, right: 2560, bottom: 1600 }, wa, m));
        // já na tela inteira, ou sem barra reservando o topo
        assert!(!jogo_deslocado_pela_barra(m, wa, m));
        assert!(!jogo_deslocado_pela_barra(RECT { left: 0, top: 45, right: 2560, bottom: 1645 }, m, m));
        // segundo monitor acima do principal: coordenadas negativas
        let m2 = RECT { left: 0, top: -1600, right: 2560, bottom: 0 };
        let wa2 = RECT { left: 0, top: -1555, right: 2560, bottom: 0 };
        assert!(jogo_deslocado_pela_barra(RECT { left: 0, top: -1555, right: 2560, bottom: 45 }, wa2, m2));
    }

    #[test]
    fn f11_com_menu_nativo_mas_sem_titulo() {
        unsafe {
            let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
            let menu = CreateMenu().unwrap();
            AppendMenuW(menu, MF_STRING, 1, w!("Menu")).unwrap();
            let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!(""),
                WS_POPUP | WS_VISIBLE, 0, 0, cx, cy, None, menu, None, None).unwrap();
            let mut origem = POINT::default();
            let mediu = ClientToScreen(h, &mut origem).as_bool();
            let cheia = is_fullscreen(h);
            let _ = DestroyWindow(h);
            assert!(mediu && origem.y > 0);
            assert!(cheia);
        }
    }

    // janelas 1 e 2 no monitor 10, janela 3 no monitor 20
    fn rodar(lista: &mut Vec<isize>, fg: isize, cheias: &[isize]) {
        telas_cheias(lista, fg, |h| cheias.contains(&h), |h| if h == 3 { 20 } else { 10 }, |_| false);
    }

    #[test]
    fn segunda_tela_cheia_nao_esquece_a_do_outro_monitor() {
        let mut l = Vec::new();
        rodar(&mut l, 3, &[3]);
        rodar(&mut l, 1, &[1, 3]);
        assert_eq!(l, [3, 1]);
        rodar(&mut l, 0, &[3]); // a do monitor 10 fechou
        assert_eq!(l, [3]);
    }

    #[test]
    fn outra_janela_no_mesmo_monitor_tira_so_a_dele() {
        let mut l = vec![3, 1];
        rodar(&mut l, 2, &[1, 3]); // janela comum na frente, no monitor 10
        assert_eq!(l, [3]);
    }

    #[test]
    fn foco_em_outro_monitor_mantem_a_tela_cheia() {
        let mut l = vec![3];
        rodar(&mut l, 2, &[3]);
        assert_eq!(l, [3]);
        rodar(&mut l, 3, &[]); // saiu da tela cheia
        assert!(l.is_empty());
    }

    #[test]
    fn foco_no_shell_mantem_a_tela_cheia_no_mesmo_monitor() {
        let mut l = vec![3, 1];
        // janela 99 é do próprio Shell (ex.: Dock) no monitor 10
        telas_cheias(&mut l, 99, |h| h == 1 || h == 3 || h == 99, |h| if h == 3 { 20 } else { 10 }, |h| h == 99);
        assert_eq!(l, [3, 1]);
    }

    #[test]
    fn ajuste_sensivel_trims_and_ignores_case() {
        assert!(ajuste_sensivel(" ilha_ia_agente "));
        assert!(ajuste_sensivel("Atualiza_Url"));
        assert!(!ajuste_sensivel("tema"));
    }

    #[test]
    fn mydockfinder_top_reversion_stops_the_work_area_loop() {
        let want = RECT { left: 0, top: 45, right: 2560, bottom: 1493 };
        let reverted = RECT { top: 0, ..want };
        assert!(mdf_top_reversion(Some(&want), reverted, want));
        assert!(!mdf_top_reversion(None, reverted, want));
        // mudança real na borda inferior do Dock ainda deve ser aplicada
        let dock_changed = RECT { bottom: 1528, ..reverted };
        assert!(!mdf_top_reversion(Some(&want), dock_changed, want));
    }
}

#[cfg(test)]
#[test]
fn cycle_does_not_wait_for_the_front_window() {
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    // Três janelas irmãs: testa a ordem sem mexer na pilha dos outros apps.
    let (ready, windows) = channel();
    let (resume, wait) = channel();
    let owner = std::thread::spawn(move || unsafe {
        let p = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), None, WS_POPUP, 0, 0, 8, 8, None, None, None, None).unwrap();
        let child = || CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_CHILD, 0, 0, 8, 8, p, None, None, None).unwrap();
        let children = [child(), child(), child()];
        let order = || {
            let a = GetWindow(p, GW_CHILD).unwrap();
            let b = GetWindow(a, GW_HWNDNEXT).unwrap();
            [a, b, GetWindow(b, GW_HWNDNEXT).unwrap()]
        };
        let [a, b, c] = order();
        assert!(children.contains(&a));
        ready.send([a, b, c].map(|h| h.0 as usize)).unwrap();
        let mut returned = wait.recv_timeout(Duration::from_secs(2)).is_ok();
        let blocked = !returned;
        let start = Instant::now();
        while !returned || order() != [b, c, a] {
            assert!(start.elapsed() < Duration::from_secs(3), "wrong stacking order");
            returned |= wait.try_recv().is_ok();
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            std::thread::yield_now();
        }
        DestroyWindow(p).unwrap();
        blocked
    });
    let stack = windows.recv().unwrap().map(|h| HWND(h as _));
    assert_eq!(alvo_do_ciclo(&stack[..1], false), None);
    assert_eq!(alvo_do_ciclo(&stack, true), Some(stack[2]));
    assert_eq!(alvo_do_ciclo(&stack, false), Some(stack[1]));
    resume.send(()).unwrap();
    assert!(!owner.join().unwrap(), "Shell waited for window reorder");
}
