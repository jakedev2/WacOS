//! main.cpp (namespace shell): ajustes (lidos de várias threads; gravados no disco numa thread, atômico), o shell.log
//! (também numa thread: o disco ocupado não segura a interface), abrir programas sem travar (ShellExecute numa thread),
//! rodar na thread da interface, e utilidades usadas por todas as peças.
//!
//! Modo foto: os ajustes ficam só na memória (nada é gravado) e o log não vai para o disco.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, RwLock};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Globalization::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTONULL};
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::*;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

/// o Shell no modo nativo (dentro do explorer.exe): não portado (sempre false)
pub const NATIVO: bool = false;
static INST: AtomicIsize = AtomicIsize::new(0);
static DIR: OnceLock<String> = OnceLock::new();
static FOTO: AtomicBool = AtomicBool::new(false);
pub fn inst() -> HINSTANCE {
    HINSTANCE(INST.load(Ordering::Relaxed) as *mut c_void)
}
pub fn set_inst(h: HINSTANCE) {
    INST.store(h.0 as isize, Ordering::Relaxed);
}
/// pasta do WacOSShell.exe
pub fn dir() -> String {
    // no teste (targetelease) os outros apps e os ícones não estão ao lado: usa o bin da instalação do WacOS
    DIR.get_or_init(|| {
        let d = exe_dir();
        let bin = install_dir().join("bin");
        if !d.join(nomes::EXE_FINDER).exists() && bin.join(nomes::EXE_FINDER).exists() { bin } else { d }.to_string_lossy().into_owned()
    })
    .clone()
}
pub fn set_foto() {
    FOTO.store(true, Ordering::Relaxed);
}
pub fn foto() -> bool {
    FOTO.load(Ordering::Relaxed)
}
// ---------------------------------------------------------------------------
// log: numa thread própria (gravando direto, a thread da interface ficava presa no WriteFile com o disco lento)
struct Log {
    fila: Mutex<String>,
    cv: Condvar,
    arq: Mutex<Option<std::fs::File>>,
}
static LOG: OnceLock<Log> = OnceLock::new();
/// o shell.log está aberto: log_linha olha só isto. Antes ele travava o `arq`, que a thread do log segura durante o
/// WriteFile + flush; com o disco lento (memória paginando) cada log! na thread da interface esperava o disco e a
/// interface parou 4,2 s num clique do seletor (27/11/2026). O `arq` agora só é usado pela thread do log.
static LOG_ABERTO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn log_() -> &'static Log {
    LOG.get_or_init(|| Log { fila: Mutex::new(String::new()), cv: Condvar::new(), arq: Mutex::new(None) })
}
/// abre o shell.log (o da sessão anterior vira shell-anterior.log)
pub fn log_abrir(caminho: &str) {
    let anterior = caminho.replace("shell.log", "shell-anterior.log");
    let _ = std::fs::rename(caminho, anterior);
    if let Ok(mut f) = std::fs::File::create(caminho) {
        let _ = f.write_all(&[0xEF, 0xBB, 0xBF]);
        *log_().arq.lock().unwrap() = Some(f);
        LOG_ABERTO.store(true, std::sync::atomic::Ordering::Release);
    }
    std::thread::spawn(|| loop {
        {
            let l = log_();
            let mut g = l.fila.lock().unwrap();
            while g.is_empty() {
                g = l.cv.wait(g).unwrap();
            }
        }
        log_grava();
    });
}
/// abre um log que vai crescendo entre as execuções (o motor do papel dinâmico abre e fecha muitas vezes); passou de
/// 1 MB, recomeça
pub fn log_anexar(caminho: &str) {
    if std::fs::metadata(caminho).map(|m| m.len() > 1024 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(caminho);
    }
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(caminho) {
        *log_().arq.lock().unwrap() = Some(f);
        LOG_ABERTO.store(true, std::sync::atomic::Ordering::Release);
    }
    std::thread::spawn(|| loop {
        {
            let l = log_();
            let mut g = l.fila.lock().unwrap();
            while g.is_empty() {
                g = l.cv.wait(g).unwrap();
            }
        }
        log_grava();
    });
}
fn log_grava() {
    let s = std::mem::take(&mut *log_().fila.lock().unwrap());
    if s.is_empty() {
        return;
    }
    if let Some(f) = log_().arq.lock().unwrap().as_mut() {
        let _ = f.write_all(s.as_bytes());
        let _ = f.flush();
    }
}
pub fn log_linha(linha: &str) {
    let l = log_();
    if !LOG_ABERTO.load(std::sync::atomic::Ordering::Acquire) {
        if foto() {
            eprintln!("{linha}");
        }
        return;
    }
    let st = unsafe { GetLocalTime() };
    let mut g = l.fila.lock().unwrap();
    if g.len() < 4 * 1024 * 1024 {
        g.push_str(&format!("{:02}:{:02}:{:02} {linha}\n", st.wHour, st.wMinute, st.wSecond)); // disco parado de vez: não cresce sem fim
    }
    drop(g);
    l.cv.notify_one();
}
/// fim do Shell: o que faltou vai junto (log e ajustes.txt)
pub fn log_descarrega() {
    espera_ajustes();
    log_grava();
}
#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::shell::log_linha(&format!($($t)*)) };
}
// ---------------------------------------------------------------------------
// ajustes: lidos de várias threads (vidro, índice, ilha, widgets...) enquanto a interface relê o arquivo
static SETTINGS: RwLock<BTreeMap<String, String>> = RwLock::new(BTreeMap::new());
struct Grav {
    mapa: Option<BTreeMap<String, String>>,
    writing: Option<BTreeMap<String, String>>,
}
impl Grav {
    // Merge failed writes behind edits queued during I/O, including same-key edits.
    fn finish_write(&mut self, succeeded: bool) {
        if let Some(mut failed) = self.writing.take().filter(|_| !succeeded) {
            if let Some(newer) = self.mapa.take() {
                failed.extend(newer);
            }
            self.mapa = Some(failed);
        }
    }

    fn pending_changes(&self) -> BTreeMap<String, String> {
        let mut changes = self.writing.clone().unwrap_or_default();
        if let Some(queued) = &self.mapa {
            changes.extend(queued.clone());
        }
        changes
    }
}

#[test]
fn reload_keeps_newest_local_changes() {
    let g = Grav {
        writing: Some(BTreeMap::from([("x".into(), "old".into()), ("y".into(), "keep".into())])),
        mapa: Some(BTreeMap::from([("x".into(), "latest".into())])),
    };
    let pending = g.pending_changes();
    assert_eq!(pending["x"], "latest");
    assert_eq!(pending["y"], "keep");
}

#[test]
fn failed_write_preserves_unsaved_keys_and_newer_edits() {
    let mut g = Grav {
        writing: Some(BTreeMap::from([("x".into(), "old".into()), ("y".into(), "keep".into())])),
        mapa: Some(BTreeMap::from([("x".into(), "latest".into())])),
    };
    g.finish_write(false);
    assert!(g.writing.is_none());
    let retry = g.mapa.take().unwrap();
    assert_eq!(retry["x"], "latest");
    assert_eq!(retry["y"], "keep");
    g.writing = Some(retry);
    g.mapa = Some(BTreeMap::from([("z".into(), "pending".into())]));
    g.finish_write(true);
    assert_eq!(g.pending_changes(), BTreeMap::from([("z".into(), "pending".into())]));
}

static GRAV: Mutex<Grav> = Mutex::new(Grav { mapa: None, writing: None });
static GRAV_CV: Condvar = Condvar::new();
/// muda a cada troca de ajuste (set_setting, releitura do arquivo, foto): para memorizar o que deriva dos ajustes
pub static GERACAO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
pub fn geracao() -> u64 {
    GERACAO.load(std::sync::atomic::Ordering::Relaxed)
}
fn display_allowed(omit: &str, name: &str) -> bool {
    name.is_empty() || !omit.split('|').any(|d| d.eq_ignore_ascii_case(name))
}
pub fn mirror_on(mon: HMONITOR, key: &str) -> bool {
    use comum::windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFOEXW};
    let omit = setting(key, "");
    if omit.is_empty() {
        return true;
    }
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(mon, &mut mi.monitorInfo) }.as_bool() {
        return true;
    }
    display_allowed(&omit, String::from_utf16_lossy(&mi.szDevice).trim_end_matches('\0'))
}
#[test]
fn display_filter_matches_only_whole_device_names() {
    let omit = r"\\.\DISPLAY2|\\.\DISPLAY12";
    assert!(display_allowed(omit, r"\\.\DISPLAY1"));
    assert!(!display_allowed(omit, r"\\.\display2"));
    assert!(display_allowed("", r"\\.\display2"));
    assert!(display_allowed(omit, ""));
}

pub fn setting(key: &str, def: &str) -> String {
    SETTINGS.read().unwrap().get(key).cloned().unwrap_or_else(|| def.to_string())
}
pub fn app_matches(list: &str, path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    !name.is_empty() && list.split('|').any(|item| item == name)
}
pub fn native_for(h: HWND, key: &str) -> bool {
    let list = setting(key, "");
    !list.is_empty() && app_matches(&list, &crate::apps::exe_of_window(h))
}
#[test]
fn compatibility_matches_executable_not_substrings() {
    let list = "editor.exe|áudio player.exe";
    assert!(app_matches(list, r"C:\Apps\Editor.EXE"));
    assert!(app_matches(list, "Áudio Player.exe"));
    assert!(!app_matches(list, "myeditor.exe"));
    assert!(!app_matches(list, r"C:\editor.exe\helper.exe"));
    assert!(!app_matches("", ""));
}

fn settings_path() -> std::path::PathBuf {
    data_path("ajustes.txt")
}
/// espera a gravação na fila (até 3 s)
pub fn espera_ajustes() {
    let g = GRAV.lock().unwrap();
    GRAV_CV.notify_all(); // interrupt retry backoff before a flush
    let _ = GRAV_CV.wait_timeout_while(g, std::time::Duration::from_secs(3), |g| g.mapa.is_some() || g.writing.is_some());
}
/// o valor vale na hora; o arquivo segue logo depois, numa thread (várias mudanças seguidas viram uma gravação só)
pub fn set_setting(key: &str, value: &str) {
    let mut settings = SETTINGS.write().unwrap();
    settings.insert(key.to_string(), value.to_string());
    GERACAO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if foto() {
        return; // a foto nunca grava o ajustes.txt da pessoa
    }
    // só as chaves mudadas aqui (issue #258): a gravação relê o arquivo e aplica as mudanças por cima. Gravar o mapa
    // inteiro da memória apagava as linhas postas no arquivo depois de o Shell ler (à mão, por outro app ou por uma
    // versão mais nova) e as que só a outra edição conhece
    GRAV.lock().unwrap().mapa.get_or_insert_with(BTreeMap::new).insert(key.to_string(), value.to_string());
    drop(settings);
    static UMA_VEZ: std::sync::Once = std::sync::Once::new();
    UMA_VEZ.call_once(|| {
        std::thread::spawn(|| {
            let mut delay_ms = 250;
            loop {
                let m = {
                    let mut g = GRAV.lock().unwrap();
                    while g.mapa.is_none() {
                        g = GRAV_CV.wait(g).unwrap();
                    }
                    let pending = g.mapa.take().unwrap();
                    g.writing = Some(pending.clone());
                    pending
                };
                let result = ajustes::atualizar(&settings_path(), |all| all.extend(m));
                let mut g = GRAV.lock().unwrap();
                g.finish_write(result.is_ok());
                if let Err(e) = result {
                    if delay_ms == 250 {
                        log!("ajustes: falha ao gravar ajustes.txt ({e}), tentando novamente");
                    }
                    // New edits and explicit flushes can wake the worker sooner.
                    let _wait = GRAV_CV.wait_timeout(g, std::time::Duration::from_millis(delay_ms)).unwrap();
                    delay_ms = (delay_ms * 2).min(30_000);
                } else {
                    delay_ms = 250;
                    GRAV_CV.notify_all();
                }
            }
        });
    });
    GRAV_CV.notify_all();
}
pub(crate) struct SettingsRead {
    generation: u64,
    values: BTreeMap<String, String>,
}

pub(crate) fn read_settings() -> Option<SettingsRead> {
    // Snapshot local edits before reading. A pending write may finish while
    // reading the old file, and the latest queued value must win either way.
    let generation = geracao();
    let pending = {
        let g = GRAV.lock().unwrap();
        g.pending_changes()
    };
    let mut values = ajustes::ler(&settings_path()).ok()?;
    values.extend(pending);
    Some(SettingsRead { generation, values })
}

pub(crate) fn apply_settings(read: SettingsRead) -> bool {
    let mut settings = SETTINGS.write().unwrap();
    if geracao() != read.generation { return false; }
    *settings = read.values;
    GERACAO.fetch_add(1, Ordering::Relaxed);
    true
}

pub fn load_settings() {
    if !read_settings().is_some_and(apply_settings) { return; }
    crate::backdrop::reload();
    crate::anim::REDUCE_MOTION.store(setting("reduzir_movimento", "0") == "1" || crate::liquid::system1_ajuste(), Ordering::Relaxed); // System 1: sem animação
}
/// modo foto: os ajustes da pessoa lidos uma vez, com trocas só na memória
pub fn settings_foto(trocas: &[(&str, &str)]) {
    let mut m = ajustes::ler(&settings_path()).unwrap_or_default();
    for (k, v) in trocas {
        m.insert(k.to_string(), v.to_string());
    }
    *SETTINGS.write().unwrap() = m;
    GERACAO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    crate::backdrop::reload();
}
// ---------------------------------------------------------------------------
/// Modo "Só Dock e barra de menus" (modo=dock): lido na partida do Shell
pub fn so_dock() -> bool {
    static V: OnceLock<bool> = OnceLock::new();
    *V.get_or_init(|| setting("modo", "completo") == "dock")
}
/// WINEVENT_SKIPOWNPROCESS fora do modo nativo
pub fn sem_proprio() -> u32 {
    if NATIVO {
        0
    } else {
        WINEVENT_SKIPOWNPROCESS
    }
}
/// a thread atual segura um gancho global de mouse/teclado: prioridade alta e fora do EcoQoS
pub fn thread_de_gancho() {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let s = THREAD_POWER_THROTTLING_STATE { Version: THREAD_POWER_THROTTLING_CURRENT_VERSION, ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED, StateMask: 0 };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &s as *const _ as *const c_void, std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32);
    }
}
/// janela do próprio Shell (fora do modo nativo: qualquer janela deste processo)
pub fn nossa(h: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid == unsafe { GetCurrentProcessId() }
}
/// tira a janela de minimizada (numa de administrador o ShowWindow de fora é recusado; o WM_SYSCOMMAND passa)
pub fn restaurar(h: HWND) {
    unsafe {
        // Uma janela minimizada pode estar sem bombear mensagens. Não prenda o
        // Dock e o seletor esperando por ela. Se o pedido entrou na fila, a janela
        // ainda pode estar minimizada agora: não mande um segundo comando.
        if !ShowWindowAsync(h, SW_RESTORE).as_bool() && IsIconic(h).as_bool() {
            let _ = PostMessageW(h, WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0));
        }
    }
}
/// marca das teclas que nós mesmos injetamos
pub const KEY_MARK: usize = 0x5348_4C4C;
/// pedido de 02/12/2026 (2º Win abrindo o Iniciar): com o Spotlight/Launchpad em foco, o Windows entrega a tecla à janela
/// deles e o gancho do teclado não a vê. A janela trata: uma tecla muda (0xE8) enquanto o Win está apertado faz o Windows
/// ver "Win + outra tecla" e não abrir o Iniciar ao soltar. Devolve true para o Win (e o F13 da tecla trocada)
/// quando a janela do painel fechou pelo Win: o gancho, se também viu a tecla, não abre o painel de novo
pub static FECHADO_PELO_WIN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn win_no_painel(vk: u16) -> bool {
    let f13 = vk == 0x7C && setting("tecla_win_f13", "0") == "1";
    if vk != 0x5B && vk != 0x5C && !f13 {
        return false;
    }
    FECHADO_PELO_WIN.store(unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() }, std::sync::atomic::Ordering::Relaxed);
    if !f13 {
        unsafe {
            keybd_event(0xE8, 0, KEYBD_EVENT_FLAGS(0), KEY_MARK);
            keybd_event(0xE8, 0, KEYEVENTF_KEYUP, KEY_MARK);
        }
    }
    true
}
/// libera o SetForegroundWindow: Alt apertado e solto com uma tecla sem função (vkE8) no meio (sem ligar o menu do app)
pub fn libera_frente() {
    if foto() {
        return;
    }
    unsafe {
        keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), KEY_MARK);
        keybd_event(0xE8, 0, KEYBD_EVENT_FLAGS(0), KEY_MARK);
        keybd_event(0xE8, 0, KEYEVENTF_KEYUP, KEY_MARK);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, KEY_MARK);
    }
}
/// traz h para a frente; o truque do Alt só se o Windows recusar. Issue #250: as teclas falsas chegavam ao app que
/// acabava de ganhar o foco (o Noctty escrevia um "@" a cada vez que voltava pelo Dock)
pub fn traz_pra_frente(h: HWND) {
    unsafe {
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h {
            return;
        }
    }
    libera_frente();
}
/// janelas "sempre por cima" de outros programas acima das nossas (issue #33): pegas antes de subir as nossas
pub fn alheias_no_topo() -> Vec<HWND> {
    let mut v = Vec::new();
    unsafe {
        let eu = GetCurrentProcessId();
        let mut w = GetTopWindow(None).unwrap_or_default();
        while !w.0.is_null() && v.len() < 32 {
            if GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 {
                break; // acabou a faixa das "sempre por cima"
            }
            let next = GetWindow(w, GW_HWNDNEXT).unwrap_or_default();
            if IsWindowVisible(w).as_bool() {
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                if pid == eu {
                    // os cantos arredondados da tela ficam acima de tudo: parar neles escondia a camada do
                    // Print Screen logo abaixo, e a barra de menus subia por cima dela (issue #560)
                    if crate::cantos_tela::eh_canto(w) {
                        w = next;
                        continue;
                    }
                    break; // daqui para baixo já estavam abaixo das nossas
                }
                let mut cloak = 0u32;
                let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, &mut cloak as *mut _ as *mut c_void, 4);
                let cls = class_name(w);
                let mut r = RECT::default();
                if cloak == 0 && !["tooltips_class32", "#32768", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&cls.as_str()) && GetWindowRect(w, &mut r).is_ok() && r.right - r.left >= 2 && r.bottom - r.top >= 2 {
                    v.push(w);
                }
            }
            w = next;
        }
    }
    v
}
/// põe as janelas do Shell abaixo das alheias sem mudar as janelas dos outros
pub fn devolve_alheias(v: &[HWND]) {
    if v.is_empty() {
        return;
    }
    unsafe {
        // Raising an always-on-top window on the game's monitor can interrupt exclusive fullscreen.
        let exclusive_monitor = if SHQueryUserNotificationState().is_ok_and(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN) {
            MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONULL)
        } else {
            HMONITOR::default()
        };
        let no_topo = |w| IsWindowVisible(w).as_bool() && GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        let Some(&ancora) = v.iter().rev().find(|&&w| no_topo(w) && !nossa(w)
            && (exclusive_monitor.is_invalid() || MonitorFromWindow(w, MONITOR_DEFAULTTONULL) != exclusive_monitor)) else { return };
        // Reposiciona apenas as camadas do Shell. Uma janela que deixou de ser
        // topmost entre a leitura e a atualização nunca deve ser fixada de novo.
        let mut nossas = Vec::new();
        let mut w = GetTopWindow(None).unwrap_or_default();
        // A ordem pode mudar durante a enumeração. Não siga um ciclo de janelas.
        let mut visitadas = std::collections::HashSet::new();
        while w != ancora {
            if w.0.is_null() || !visitadas.insert(w.0) || GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 {
                return;
            }
            // os cantos da tela continuam por cima de tudo
            if nossa(w) && IsWindowVisible(w).as_bool() && !crate::cantos_tela::eh_canto(w) {
                nossas.push(w);
            }
            w = GetWindow(w, GW_HWNDNEXT).unwrap_or_default();
        }
        for w in nossas.into_iter().rev() {
            if !no_topo(ancora) {
                break;
            }
            if !no_topo(w) || !nossa(w) {
                continue;
            }
            let _ = SetWindowPos(w, ancora, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
}
pub fn class_name(h: HWND) -> String {
    let mut c = [0u16; 80];
    let n = unsafe { GetClassNameW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}
pub fn window_text(h: HWND) -> String {
    let mut c = [0u16; 260];
    let n = unsafe { GetWindowTextW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}
// ---------------------------------------------------------------------------
/// relogio_formato: auto (o do Windows), 24 ou 12 (issue #43)
pub fn hora12() -> bool {
    match setting("relogio_formato", "auto").as_str() {
        "12" => true,
        "24" => false,
        _ => {
            static C: Global<(u64, bool)> = Global::new((0, false));
            let c = C.get();
            let agora = unsafe { GetTickCount64() };
            if c.0 == 0 || agora - c.0 > 60000 {
                let mut b = [0u16; 80];
                unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_STIMEFORMAT, Some(&mut b)) };
                *c = (agora, from_w(&b).contains('h'));
            }
            c.1
        }
    }
}
/// "14:05" ou "2:05 PM"; segundos: com os segundos; ampm: false tira o AM/PM
pub fn hora(st: &SYSTEMTIME, segundos: bool, ampm: bool) -> String {
    if !hora12() {
        return if segundos { format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond) } else { format!("{:02}:{:02}", st.wHour, st.wMinute) };
    }
    let h = match st.wHour % 12 {
        0 => 12,
        x => x,
    };
    let mut suf = [0u16; 16];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), if st.wHour < 12 { LOCALE_S1159 } else { LOCALE_S2359 }, Some(&mut suf)) };
    let sufixo = if n > 1 { from_w(&suf) } else if st.wHour < 12 { "AM".into() } else { "PM".into() };
    let r = if segundos { format!("{h}:{:02}:{:02}", st.wMinute, st.wSecond) } else { format!("{h}:{:02}", st.wMinute) };
    if !ampm {
        return r;
    }
    // em chinês o AM/PM vem antes da hora (下午 12:39, como no macOS de Taiwan)
    if matches!(comum::idioma::current(), comum::idioma::ZH | comum::idioma::ZHTW) {
        format!("{sufixo} {r}")
    } else {
        format!("{r} {sufixo}")
    }
}
/// O Launchpad e o Spotlight podem receber um caminho completo dentro de AppsFolder.
/// lpDirectory precisa da pasta real. Para atalhos e identificadores, consulte o Shell.
fn pasta_do_exe(alvo: &str) -> Option<&str> {
    let p = alvo.strip_prefix("shell:AppsFolder\\").unwrap_or(alvo);
    let p = if let Some(quoted) = p.strip_prefix('"') { quoted.split_once('"')?.0 } else { p };
    let path = std::path::Path::new(p);
    if !path.is_absolute() || !path.extension()?.eq_ignore_ascii_case("exe") {
        return None;
    }
    path.parent()?.to_str()
}
#[test]
fn apps_folder_uses_the_executable_directory() {
    let expected = Some(r"C:\Program Files\Example App");
    assert_eq!(pasta_do_exe(r"shell:AppsFolder\C:\Program Files\Example App\Example App.exe"), expected);
    assert_eq!(pasta_do_exe(r#""C:\Program Files\Example App\Example App.EXE" --start"#), expected);
    assert_eq!(pasta_do_exe(r"shell:AppsFolder\C:\Example.exe"), Some("C:\\"));
}
#[test]
fn apps_folder_keeps_shell_resolution_for_non_file_targets() {
    for target in [r"shell:AppsFolder\Example_abc!App", r"shell:AppsFolder\{folder}\App.exe", r"C:\App.lnk", r"C:App.exe", r"app.exe"] {
        assert_eq!(pasta_do_exe(target), None);
    }
}
/// a pasta do programa por trás de um item da pasta Aplicativos, de um atalho ou de um .exe (issue #38: DELTARUNE)
pub fn pasta_do_app(alvo: &str) -> String {
    if let Some(d) = pasta_do_exe(alvo) {
        return d.to_string();
    }
    unsafe {
        let wa = wz(alvo);
        if let Ok(it) = SHCreateItemFromParsingName::<_, _, IShellItem2>(pc(&wa), None) {
            if let Ok(t) = it.GetString(&PKEY_Link_TargetParsingPath) {
                let r = pasta_do_exe(&from_w(t.as_wide())).unwrap_or_default().to_string();
                CoTaskMemFree(Some(t.0 as *const c_void));
                return r;
            }
        }
    }
    String::new()
}
/// ShellExecute numa thread (com o disco ocupado ele segurou a interface 3,2 s; issue #32)
pub fn abrir(verb: Option<&str>, file: &str, args: &str, dir: &str, show: SHOW_WINDOW_CMD) {
    if foto() || file.is_empty() {
        return;
    }
    if crate::configuracoes::desvia(file) {
        return; // ms-settings: no nosso Ajustes (ajustes_no_lugar_windows)
    }
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let mut d = dir.to_string();
    if d.is_empty() && file.to_lowercase().ends_with(".exe") {
        d = pasta_do_app(file); // a pasta do programa (issue #38)
    }
    let (v, f, a) = (verb.map(|s| s.to_string()), file.to_string(), args.to_string());
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let (vw, fw, aw, dw) = (wz(v.as_deref().unwrap_or("")), wz(&f), wz(&a), wz(&d));
        let mut se = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC,
            lpVerb: if v.is_some() { pc(&vw) } else { PCWSTR::null() },
            lpFile: pc(&fw),
            lpParameters: if a.is_empty() { PCWSTR::null() } else { pc(&aw) },
            lpDirectory: if d.is_empty() { PCWSTR::null() } else { pc(&dw) },
            nShow: show.0,
            ..Default::default()
        };
        if ShellExecuteExW(&mut se).is_err() {
            crate::log!("abrir: não abriu {f} ({})", GetLastError().0);
        }
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
pub fn abrir_simples(file: &str, args: &str) {
    abrir(Some("open"), file, args, "", SW_SHOWNORMAL);
}
fn exe_nosso(nome: &str) -> String {
    format!("{}\\{nome}", dir())
}
/// alvo é a Calculadora do Windows: abre a nossa; sem ela (ou com calculadora_padrao=0, Apps Padrão), segue a do
/// Windows (false)
pub fn open_calculator(target: &str) -> bool {
    if setting("calculadora_padrao", "1") == "0" {
        return false;
    }
    let t = target.to_lowercase();
    let calc = t.contains("microsoft.windowscalculator") || t == "calc.exe" || t == "calc" || t.ends_with("\\calc.exe") || t.ends_with("calculatorapp.exe") || t.ends_with("\\calculadora.exe") || t.ends_with("\\wacoscalculator.exe");
    if !calc {
        return false;
    }
    let exe = exe_nosso(nomes::EXE_CALCULATOR);
    if !std::path::Path::new(&exe).exists() {
        return false;
    }
    abrir_simples(&exe, "");
    true
}
/// Monitor de Atividade; sem ele (ou com monitor_padrao=0, GitHub #14: Ajustes > Geral > Apps Padrão), o Gerenciador
/// de Tarefas
pub fn open_monitor() {
    let mut exe = exe_nosso(nomes::EXE_MONITOR);
    if setting("monitor_padrao", "1") == "0" || !std::path::Path::new(&exe).exists() {
        exe = "taskmgr.exe".into();
    }
    abrir_simples(&exe, "");
}
/// Forçar Encerrar Aplicativos; sem ele, o Monitor de Atividade
pub fn open_force_quit(memory: bool) {
    let exe = exe_nosso(nomes::EXE_FORCEQUIT);
    if !std::path::Path::new(&exe).exists() {
        open_monitor();
        return;
    }
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    abrir_simples(&exe, if memory { "--memoria" } else { "" });
}
/// issue #100 (pastas "Downloads" foram parar na Lixeira): pasta que o Shell nunca manda para a Lixeira: raiz de disco,
/// a pasta do usuário e as pastas especiais (Mesa, Documentos, Downloads, Imagens, Músicas, Vídeos, OneDrive, Público...)
pub fn pasta_protegida(path0: &str) -> bool {
    let p = path0.trim_end_matches(['\\', '/']);
    if p.chars().count() <= 3 {
        return true; // "C:\", "C:" ou vazio
    }
    let ids = [
        FOLDERID_Profile,
        FOLDERID_Desktop,
        FOLDERID_Documents,
        FOLDERID_Downloads,
        FOLDERID_Pictures,
        FOLDERID_Music,
        FOLDERID_Videos,
        FOLDERID_SkyDrive,
        FOLDERID_Public,
        FOLDERID_PublicDesktop,
        FOLDERID_PublicDocuments,
        FOLDERID_PublicDownloads,
        FOLDERID_RoamingAppData,
        FOLDERID_LocalAppData,
        FOLDERID_Windows,
        FOLDERID_ProgramFiles,
        FOLDERID_ProgramFilesX86,
        FOLDERID_UserProfiles,
    ];
    let pl = p.to_lowercase();
    ids.iter().any(|id| {
        let k = crate::menubar::known_folder(id);
        !k.is_empty() && k.to_lowercase() == pl
    })
}
/// toca sons\mac\<name>.wav, sem esperar
pub fn sound(name: &str) {
    if foto() {
        return;
    }
    // Ajustes > Som > Efeitos Sonoros: o estalo do volume ("Pop") e os sons da interface têm cada um a sua chave; o aviso
    // das notificações segue as Notificações
    if name == "Pop" {
        if setting("som_volume_feedback", "1") == "0" {
            return;
        }
    } else if name != "notificacao" && setting("sons_interface", "1") == "0" {
        return;
    }
    let p = install_dir().join("sons").join("mac").join(format!("{name}.wav"));
    let pw = wz(&p.to_string_lossy());
    unsafe {
        let _ = PlaySoundW(pc(&pw), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
    }
}
/// toca sons\siri\<name>.wav (ou sons\mac\<fallback>.wav) numa thread se siri_sons=1
pub fn siri_sound(name: &str, fallback: Option<&str>) {
    if foto() || setting("siri_sons", "0") != "1" {
        return;
    }
    let root = install_dir();
    let p = root.join("sons").join("siri").join(format!("{name}.wav"));
    let fb = fallback.map(|f| root.join("sons").join("mac").join(format!("{f}.wav")));
    std::thread::spawn(move || {
        let alvo = if p.is_file() {
            Some(p)
        } else {
            fb.filter(|f| f.is_file())
        };
        if let Some(a) = alvo {
            let pw = wz(&a.to_string_lossy());
            unsafe {
                let _ = PlaySoundW(pc(&pw), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
            }
        }
    });
}
/// abre o Ajustes do Sistema na página
pub fn open_settings(page: &str) {
    let args = if page.is_empty() {
        String::new()
    } else if page.starts_with("ms-settings:") {
        page.to_string()
    } else {
        format!("--pagina={page}")
    };
    abrir_simples(&exe_nosso(nomes::EXE_SETTINGS), &args);
}
/// abre o Finder com estes argumentos
pub fn abrir_finder(args: &str) {
    abrir_simples(&exe_nosso(nomes::EXE_FINDER), args);
}
// ---------------------------------------------------------------------------
// rodar na thread da interface (pela janela de mensagens): o resultado de um trabalho feito numa thread
pub const WM_NA_INTERFACE: u32 = WM_APP + 60;
static MSG_WND: AtomicIsize = AtomicIsize::new(0);
pub fn set_msg_wnd(h: HWND) {
    MSG_WND.store(h.0 as isize, Ordering::Relaxed);
}
pub fn msg_wnd() -> HWND {
    HWND(MSG_WND.load(Ordering::Relaxed) as *mut c_void)
}
pub type Tarefa = Box<dyn FnOnce() + Send>;
pub fn na_interface(f: Tarefa) {
    let h = msg_wnd();
    let p = Box::into_raw(Box::new(f));
    unsafe {
        if h.0.is_null() || PostMessageW(h, WM_NA_INTERFACE, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    }
}
/// a mensagem WM_NA_INTERFACE chegou: roda
pub fn roda_na_interface(l: LPARAM) {
    if l.0 != 0 {
        let f = unsafe { Box::from_raw(l.0 as *mut Tarefa) };
        f();
    }
}

#[cfg(test)]
mod testes_alheias {
    use super::*;
    use comum::windows::core::w;

    const TITULO: PCWSTR = w!("WacOS test 560");

    /// roda só no processo filho do teste de baixo: uma janela "sempre por cima" de outro programa
    #[test]
    #[ignore]
    fn filho_com_janela_no_topo() {
        unsafe {
            let _h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), TITULO, WS_POPUP | WS_VISIBLE, -9000, -9000, 8, 8, None, None, None, None).unwrap();
            let fim = std::time::Instant::now() + std::time::Duration::from_secs(20);
            let mut m = MSG::default();
            while std::time::Instant::now() < fim {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }

    // issue #560: com o canto arredondado por cima, a janela do outro programa continua sendo achada
    #[test]
    fn canto_da_tela_nao_esconde_a_janela_alheia() {
        unsafe extern "system" fn padrao(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let mut filho = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "shell::testes_alheias::filho_com_janela_no_topo", "--ignored"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut achou = false;
        unsafe {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(padrao), lpszClassName: w!("WacOSCantosTela"), ..Default::default() });
            let canto = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("WacOSCantosTela"), w!(""), WS_POPUP | WS_VISIBLE, -9000, -9000, 8, 8, None, None, None, None).unwrap();
            for _ in 0..200 {
                if let Ok(alheia) = FindWindowW(None, TITULO) {
                    let _ = SetWindowPos(alheia, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    let _ = SetWindowPos(canto, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    if alheias_no_topo().contains(&alheia) {
                        achou = true;
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            let _ = DestroyWindow(canto);
        }
        let _ = filho.kill();
        let _ = filho.wait();
        assert!(achou);
    }
}

#[cfg(test)]
#[test]
fn restore_does_not_wait_for_minimized_app() {
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    let (ready, window) = channel();
    let (resume, wait) = channel();
    let owner = std::thread::spawn(move || unsafe {
        let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), None, WS_POPUP | WS_MINIMIZE | WS_VISIBLE, -9000, -9000, 8, 8, None, None, None, None).unwrap();
        assert!(IsIconic(h).as_bool());
        ready.send(h.0 as usize).unwrap();
        // A fila do app só anda quando restaurar volta. O timeout solta a
        // chamada síncrona em caso de regressão, sem travar o teste.
        let blocked = wait.recv_timeout(Duration::from_secs(2)).is_err();
        let start = Instant::now();
        let mut returned = !blocked;
        while !returned || IsIconic(h).as_bool() {
            returned |= wait.try_recv().is_ok();
            assert!(start.elapsed() < Duration::from_secs(3), "window not restored");
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            std::thread::yield_now();
        }
        DestroyWindow(h).unwrap();
        blocked
    });
    restaurar(HWND(window.recv().unwrap() as _));
    resume.send(()).unwrap();
    assert!(!owner.join().unwrap(), "Shell waited for minimized app");
}
