//! apps.cpp: apps do Dock. Os fixos (dock.txt; na primeira vez, os fixados na barra de tarefas do Windows), os abertos
//! (janelas que apareceriam na barra de tarefas) e os recentes. Abrir, ativar, ocultar, encerrar, fixar, abrir ao iniciar.
#![allow(dead_code)]

mod dock_target;

use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Storage::EnhancedStorage::*;
use comum::windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use std::os::windows::process::CommandExt;
use comum::windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::{GetTickCount, GetTickCount64};
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Shell::PropertiesSystem::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::progresso;
use crate::genio;
use crate::seletor;
use crate::mesa;
use crate::launchpad;
use crate::{jogos, liquid, log, notificacoes, shell, ui};

#[derive(Clone, Default)]
pub struct AppWin {
    pub hwnd: HWND,
    pub title: String,
    pub minimized: bool,
}
unsafe impl Send for AppWin {}
#[derive(Clone, Default)]
pub struct App {
    /// "aumid:..." ou caminho do .exe em minúsculas
    pub id: String,
    /// .lnk, .exe ou shell:AppsFolder\AUMID
    pub launch: String,
    pub name: String,
    /// .exe de destino em minúsculas (casa janelas sem AUMID com o atalho fixo)
    pub exe: String,
    /// PR #355: o ícone composto que o Chrome fornece para o perfil (cada perfil é um app no Dock)
    pub chrome_icon: String,
    pub pinned: bool,
    /// o Finder (sempre o primeiro)
    pub finder: bool,
    pub recent: bool,
    /// app rodando só na bandeja (sem janela aberta): o Dock mantém o indicador aceso
    pub na_bandeja: bool,
    pub wins: Vec<AppWin>,
    pub iw: u32,
    pub ih: u32,
    /// BGRA pré-multiplicado
    pub icon: Vec<u8>,
    /// ícone do pacote do Mac (já tem a margem: desenha no tamanho cheio)
    pub mac: bool,
    pub launched_at: f64,
    pub aberto_em: u32,
    pub attention_at: f64,
    pub last_active: u32,
}
unsafe impl Send for App {}

struct St {
    list: Vec<App>,
    recent: Vec<String>,
    ours: Vec<HWND>,
    finder_exe: String,
    hidden: HashMap<isize, u32>,
    oculta_genio: HWND,
}
static ST: Global<Option<St>> = Global::new(None);
fn s() -> &'static mut St {
    ST.get().get_or_insert_with(|| St { list: Vec::new(), recent: Vec::new(), ours: Vec::new(), finder_exe: String::new(), hidden: HashMap::new(), oculta_genio: HWND::default() })
}
/// ordem do Dock: Finder, fixos, abertos/recentes (só da thread da interface)
pub fn list() -> &'static mut Vec<App> {
    &mut s().list
}
pub fn recent() -> &'static mut Vec<String> {
    &mut s().recent
}
/// nossas janelas (não entram no Dock nem na barra)
pub fn ours() -> &'static mut Vec<HWND> {
    &mut s().ours
}
fn lower(s: &str) -> String {
    s.to_lowercase()
}
fn base_name(p: &str) -> &str {
    p.rsplit(['\\', '/']).next().unwrap_or(p)
}
fn data_dir() -> String {
    let d = crate::menubar::known_folder(&FOLDERID_RoamingAppData) + "\\Shell";
    if !shell::foto() {
        let _ = std::fs::create_dir_all(&d);
    }
    d
}
/// um app nosso aberto antes de uma compilação roda do .exe antigo renomeado: para o Dock é o mesmo app do bin
fn our_canonical(path: &str) -> String {
    let file = base_name(path);
    let low = file.to_lowercase();
    if !low.starts_with("sequoia") || low.len() < 12 {
        return path.into();
    }
    // a posição vem do nome original (o to_lowercase muda o tamanho em bytes de letras como "İ")
    let Some(cut) = file.find(['-', '.']) else { return path.into() };
    if file[cut..].eq_ignore_ascii_case(".exe") {
        return path.into();
    }
    let canon = format!("{}\\{}.exe", shell::dir(), &file[..cut]);
    if std::path::Path::new(&canon).exists() {
        canon
    } else {
        path.into()
    }
}
/// pid -> (quando o processo nasceu, caminho do .exe)
type Caminhos = Mutex<HashMap<u32, (u64, String)>>;
static CAMINHOS: std::sync::LazyLock<Caminhos> = std::sync::LazyLock::new(Default::default);
/// O caminho já lido deste processo, ou `le`. O Windows reaproveita os pids: vale só com a mesma hora de criação (0 = não
/// deu para saber). `le` roda sem a trava, porque pode demorar.
fn caminho_guardado(cache: &Caminhos, pid: u32, nasc: u64, le: impl FnOnce() -> String) -> String {
    if let Some((_, c)) = cache.lock().unwrap().get(&pid).filter(|g| nasc != 0 && g.0 == nasc) {
        return c.clone();
    }
    let c = le();
    if nasc != 0 && !c.is_empty() {
        let mut g = cache.lock().unwrap();
        if g.len() >= 1024 {
            g.clear();
        }
        g.insert(pid, (nasc, c.clone()));
    }
    c
}
/// O modo jogo pergunta isto a cada 2 s, na thread da interface, sobre a janela da frente. O QueryFullProcessImageNameW às
/// vezes espera segundos (até 7 s no shell.log), então cada processo é perguntado uma vez só.
fn exe_of_process(pid: u32) -> String {
    let mut out = String::new();
    unsafe {
        if let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut t = [FILETIME::default(); 4];
            let [criado, saiu, nucleo, usuario] = &mut t;
            let nasc = if GetProcessTimes(hp, criado, saiu, nucleo, usuario).is_ok() { (t[0].dwHighDateTime as u64) << 32 | t[0].dwLowDateTime as u64 } else { 0 };
            out = caminho_guardado(&CAMINHOS, pid, nasc, || {
                let mut buf = [0u16; 520];
                let mut n = buf.len() as u32;
                let ok = QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
                if ok { String::from_utf16_lossy(&buf[..n as usize]) } else { String::new() }
            });
            let _ = CloseHandle(hp);
        }
    }
    our_canonical(&out)
}
#[cfg(test)]
#[test]
fn process_path_is_read_once_and_not_reused_for_another_process() {
    let cache = Caminhos::default();
    let le = |c: &str| { let c = c.to_string(); move || c };
    assert_eq!(caminho_guardado(&cache, 7, 100, le("a.exe")), "a.exe");
    assert_eq!(caminho_guardado(&cache, 7, 100, || panic!("lido de novo")), "a.exe");
    assert_eq!(caminho_guardado(&cache, 7, 200, le("b.exe")), "b.exe"); // o mesmo pid, outro processo
    assert_eq!(caminho_guardado(&cache, 8, 0, le("c.exe")), "c.exe"); // sem a hora de criação não guarda
    assert_eq!(caminho_guardado(&cache, 8, 0, le("d.exe")), "d.exe");
    assert_eq!(caminho_guardado(&cache, 9, 300, le("")), ""); // a falha não fica guardada
    assert_eq!(caminho_guardado(&cache, 9, 300, le("e.exe")), "e.exe");

    let eu = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
    for _ in 0..2 {
        assert_eq!(exe_of_process(std::process::id()).to_lowercase(), eu);
    }
}
/// o .exe de um processo (caminho completo)
pub fn exe_of_pid(pid: u32) -> String {
    exe_of_process(pid)
}
/// o que já se perguntou de cada janela (o programa de uma janela não muda; perguntar a cada tique travou a interface)
#[derive(Clone, Default)]
struct DaJanela {
    pid: u32,
    tid: u32,
    desde: u64,
    aumid_em: u64,
    exe: String,
    aumid: String,
    aumid_proc: String,
    tem_aumid_proc: bool,
    chrome_icon: String,
}
static JAN: Mutex<Option<HashMap<isize, DaJanela>>> = Mutex::new(None);
fn guardado(h: HWND) -> DaJanela {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let mut g = JAN.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 1024 {
        m.retain(|k, _| unsafe { IsWindow(HWND(*k as *mut c_void)).as_bool() });
    }
    let d = m.entry(h.0 as isize).or_default();
    if d.pid != pid || d.tid != tid {
        *d = DaJanela { pid, tid, desde: unsafe { GetTickCount64() }, ..Default::default() };
    }
    d.clone()
}
fn guarda(h: HWND, de: &DaJanela, muda: impl FnOnce(&mut DaJanela)) {
    let mut g = JAN.lock().unwrap();
    if let Some(d) = g.as_mut().and_then(|m| m.get_mut(&(h.0 as isize))) {
        if d.pid == de.pid && d.tid == de.tid {
            muda(d);
        }
    }
}
pub(super) fn exe_of_window(h: HWND) -> String {
    let d = guardado(h);
    if !d.exe.is_empty() || d.pid == 0 {
        return d.exe;
    }
    let mut exe = exe_of_process(d.pid);
    if let Some(s) = steam_de_helper(&exe) {
        exe = s;
    }
    if !exe.is_empty() {
        guarda(h, &d, |g| g.exe = exe.clone());
    }
    exe
}
/// Discord (Kappo, "Steam apps won't run from dock"): as janelas da Steam são do steamwebhelper.exe (Steam\bin\cef\...),
/// e o Dock guardava ele ("Steam Client WebHelper"), que aberto sozinho não faz nada. Conta como o steam.exe da pasta da Steam.
fn steam_de_helper(exe: &str) -> Option<String> {
    if !exe.to_lowercase().ends_with("\\steamwebhelper.exe") {
        return None;
    }
    let mut p = std::path::Path::new(exe).parent();
    while let Some(d) = p {
        let s = d.join("steam.exe");
        if s.is_file() {
            return Some(s.to_string_lossy().into_owned());
        }
        p = d.parent();
    }
    None
}
/// O AUMID da janela. Com um valor guardado que venceu (3 s), devolve o guardado e relê numa thread: a leitura
/// (SHGetPropertyStoreForWindow, outro processo) a cada 3 s por janela pesava na varredura dos apps na thread da
/// interface ("tique: changed (apps)" 20-50 ms). A primeira leitura de uma janela continua na hora (o ícone certo)
/// mede até sair do escopo (anim::lento)
struct Medida(&'static str, f64);
impl Drop for Medida {
    fn drop(&mut self) {
        crate::anim::lento(self.0, self.1);
    }
}
fn aumid_of_window(h: HWND) -> String {
    let d = guardado(h);
    let agora = unsafe { GetTickCount64() };
    if d.aumid_em != 0 && agora.saturating_sub(d.aumid_em) >= 3000 {
        static RELENDO: Mutex<Vec<isize>> = Mutex::new(Vec::new());
        let k = h.0 as isize;
        let mut r = RELENDO.lock().unwrap_or_else(|e| e.into_inner());
        if !r.contains(&k) {
            r.push(k);
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                }
                let _ = aumid_of_window_cru(HWND(k as *mut c_void));
                RELENDO.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| *x != k);
            });
        }
        return if !d.aumid.is_empty() { d.aumid } else { d.aumid_proc };
    }
    aumid_of_window_cru(h)
}
fn aumid_of_window_cru(h: HWND) -> String {
    let d = guardado(h);
    // vale por 3 s: o LibreOffice usa a mesma janela da Central Inicial para o Writer, o Calc ou o Impress e troca
    // o AUMID dela; guardado para sempre, o Impress ficava no ícone do Writer (#421)
    let agora = unsafe { GetTickCount64() };
    if d.aumid_em != 0 && agora.saturating_sub(d.aumid_em) < 3000 {
        return if !d.aumid.is_empty() { d.aumid } else { d.aumid_proc };
    }
    let mut out = String::new();
    unsafe {
        if let Ok(ps) = SHGetPropertyStoreForWindow::<_, IPropertyStore>(h) {
            out = prop_text(&ps, &PKEY_AppUserModel_ID);
        }
        if !out.is_empty() {
            if agora - d.desde > 10000 {
                guarda(h, &d, |g| {
                    g.aumid = out.clone();
                    g.aumid_em = agora;
                });
            }
            return out;
        }
        if d.tem_aumid_proc {
            if agora - d.desde > 10000 {
                guarda(h, &d, |g| {
                    g.aumid.clear();
                    g.aumid_em = agora;
                });
            }
            return d.aumid_proc;
        }
        if let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, d.pid) {
            let mut buf = [0u16; 130];
            let mut n = buf.len() as u32;
            if GetApplicationUserModelId(hp, &mut n, PWSTR(buf.as_mut_ptr())) == ERROR_SUCCESS {
                out = from_w(&buf);
            }
            let _ = CloseHandle(hp);
            guarda(h, &d, |g| {
                g.aumid_proc = out.clone();
                g.tem_aumid_proc = true;
                if agora - d.desde > 10000 {
                    g.aumid.clear();
                    g.aumid_em = agora;
                }
            });
        }
    }
    out
}
/// os nossos apps aparecem só com o nome do app (como no Mac), na língua escolhida. Vazio: não é um dos nossos
/// todos os apps do pacote (PR #272: antes só os 7 primeiros, e os outros apareciam na barra de menus com a descrição
/// em inglês do .exe em qualquer idioma)
pub fn our_name(exe: &str) -> String {
    let f = base_name(exe).to_lowercase();
    const NAMES: &[(&str, &str, &str)] = &[
        ("wacosfinder.exe", "Finder", "Finder"),
        ("wacossettings.exe", "Ajustes do Sistema", "System Settings"),
        ("wacosactivitymonitor.exe", "Monitor de Atividade", "Activity Monitor"),
        ("wacosterminal.exe", "Terminal", "Terminal"),
        ("wacoscalculator.exe", "Calculadora", "Calculator"),
        ("wacosnotes.exe", "Notas", "Notes"),
        ("wacosscreenshot.exe", "Captura de Tela", "Screenshot"),
        ("wacospreview.exe", "Pré-Visualização", "Preview"),
        ("wacosreminders.exe", "Lembretes", "Reminders"),
        ("wacoscalendar.exe", "Calendário", "Calendar"),
        ("wacostextedit.exe", "TextEdit", "TextEdit"),
        ("wacosclock.exe", "Relógio", "Clock"),
        ("wacosweather.exe", "Clima", "Weather"),
        ("wacosmaps.exe", "Mapas", "Maps"),
        ("wacosappstore.exe", "App Store", "App Store"),
        ("wacossafari.exe", "Safari", "Safari"),
        ("wacoscontacts.exe", "Contatos", "Contacts"),
        ("wacosphotos.exe", "Fotos", "Photos"),
        ("wacosphotobooth.exe", "Photo Booth", "Photo Booth"),
        ("wacostimemachine.exe", "Time Machine", "Time Machine"),
        ("wacosmusic.exe", "Música", "Music"),
        ("wacosquicktime.exe", "QuickTime Player", "QuickTime Player"),
        ("wacosforcequit.exe", "Forçar Encerrar Aplicativos", "Force Quit Applications"),
        ("wacosarchiveutility.exe", "Utilitário de Arquivamento", "Archive Utility"),
    ];
    NAMES.iter().find(|n| n.0 == f).map(|n| tr_pick(n.1, n.2)).unwrap_or_default()
}
/// o nome de um dos nossos apps pelo nome em inglês do atalho do Menu Iniciar (o WacOSSetup cria "Activity Monitor" e
/// assim por diante): no Launchpad ele aparecia em inglês em qualquer idioma. Vazio: não é um dos nossos
pub fn our_name_label(nome: &str) -> String {
    const EXES: &[(&str, &str)] = &[
        ("System Settings", "WacOSSettings.exe"), ("Activity Monitor", "WacOSActivityMonitor.exe"), ("Calculator", "WacOSCalculator.exe"),
        ("Notes", "WacOSNotes.exe"), ("Screenshot", "WacOSScreenshot.exe"), ("Preview", "WacOSPreview.exe"), ("Reminders", "WacOSReminders.exe"),
        ("Archive Utility", "WacOSArchiveUtility.exe"), ("Calendar", "WacOSCalendar.exe"), ("Clock", "WacOSClock.exe"), ("Weather", "WacOSWeather.exe"),
        ("Maps", "WacOSMaps.exe"), ("Contacts", "WacOSContacts.exe"), ("Photos", "WacOSPhotos.exe"), ("Photo Booth", "WacOSPhotoBooth.exe"), ("Music", "WacOSMusic.exe"),
        ("Force Quit Applications", "WacOSForceQuit.exe"),
    ];
    EXES.iter().find(|e| e.0.eq_ignore_ascii_case(nome.trim())).map(|e| our_name(e.1)).unwrap_or_default()
}
/// nomes dos nossos apps no idioma escolhido
pub fn relabel() {
    for a in list().iter_mut() {
        if a.finder {
            continue;
        }
        let o = our_name(if a.exe.is_empty() { &a.launch } else { &a.exe });
        if !o.is_empty() {
            a.name = o;
        }
    }
}
/// nome amigável do programa (descrição do arquivo), ou o nome do .exe
pub fn exe_name(exe: &str) -> String {
    let o = our_name(exe);
    if !o.is_empty() {
        return o;
    }
    let d = version_description(exe);
    // o Helium e outros Chromium (chrome.exe que não é o da Google): o nome da pasta, não "Chrome"
    if let Some(n) = comum::util::nome_chromium(exe, d.as_deref().unwrap_or("")) {
        return n;
    }
    if let Some(d) = d {
        return d;
    }
    let f = base_name(exe);
    if f.len() > 4 {
        f[..f.len() - 4].to_string()
    } else {
        f.to_string()
    }
}
fn version_description(exe: &str) -> Option<String> {
    version_field(exe, &["FileDescription"])
}
pub(super) fn exe_version(exe: &str) -> Option<String> {
    version_field(exe, &["ProductVersion", "FileVersion"])
}
fn version_field(exe: &str, fields: &[&str]) -> Option<String> {
    use comum::windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    unsafe {
        let ew = wz(exe);
        let n = GetFileVersionInfoSizeW(pc(&ew), None);
        if n == 0 {
            return None;
        }
        let mut buf = vec![0u8; n as usize];
        GetFileVersionInfoW(pc(&ew), 0, n, buf.as_mut_ptr() as *mut c_void).ok()?;
        let (mut tr_, mut len) = (std::ptr::null_mut::<c_void>(), 0u32);
        if !VerQueryValueW(buf.as_ptr() as *const c_void, w!("\\VarFileInfo\\Translation"), &mut tr_, &mut len).as_bool() || len < 4 {
            return None;
        }
        let langs = std::slice::from_raw_parts(tr_.cast::<u16>(), len as usize / 2);
        for field in fields {
            for lc in langs.chunks_exact(2) {
                let key = wz(&format!("\\StringFileInfo\\{:04x}{:04x}\\{field}", lc[0], lc[1]));
                let (mut value, mut size) = (std::ptr::null_mut::<c_void>(), 0u32);
                if VerQueryValueW(buf.as_ptr().cast(), pc(&key), &mut value, &mut size).as_bool() && size > 1 {
                    let s = from_w(std::slice::from_raw_parts(value.cast::<u16>(), size as usize));
                    if !s.trim().is_empty() {
                        return Some(s.trim().to_string());
                    }
                }
            }
        }
        None
    }
}
#[cfg(test)]
mod version_tests {
    use super::*;

    #[test]
    fn reads_windows_version_without_opening_the_program() {
        let exe = format!(r"{}\System32\cmd.exe", std::env::var("SystemRoot").unwrap());
        assert!(exe_version(&exe).is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit())));
        assert!(version_description(&exe).is_some());
        assert_eq!(exe_version(&format!("{exe}.missing")), None);
    }
}
fn display_name_of(parsing: &str) -> String {
    unsafe {
        let pw = wz(parsing);
        let Ok(si) = SHCreateItemFromParsingName::<_, _, IShellItem>(pc(&pw), None) else { return String::new() };
        match si.GetDisplayName(SIGDN_NORMALDISPLAY) {
            Ok(n) => {
                let r = from_w(n.as_wide());
                CoTaskMemFree(Some(n.0 as *const c_void));
                r
            }
            Err(_) => String::new(),
        }
    }
}
/// destino (.exe) e AUMID de um atalho
/// PR #355: o Chrome da Google (cada perfil vira um app próprio no Dock)
fn chrome_exe(exe: &str) -> bool {
    let e = exe.to_lowercase();
    e.ends_with("\\chrome.exe") && e.contains("\\google\\")
}
fn chrome_browser(id: &str, exe: &str) -> bool {
    chrome_exe(exe) && !id.contains("._crx_") && !id.contains("._app_")
}
const CHROME_STABLE: &str = r"\google\chrome\application\chrome.exe";
fn chrome_install(exe: &str) -> &str {
    if exe.ends_with(CHROME_STABLE) { CHROME_STABLE } else { exe }
}
/// a web app (PWA) installed by the browser: the window belongs to chrome.exe/msedge.exe, but it is another app, with its
/// own icon and name. Chrome and the like use "Chrome._crx_<id>"; Edge installs a package ("...!App")
fn app_da_web(id: &str, exe: &str) -> bool {
    let exe = lower(exe);
    if !id.starts_with("aumid:") || !is_shared_browser_exe(&exe) {
        return false;
    }
    browser_app_target(id, &exe)
}
/// the name is still the .exe's ("chrome"): the real one comes later, from a thread
fn nome_provisorio(a: &App) -> bool {
    let e = lower(base_name(&a.exe));
    a.name.is_empty() || lower(&a.name) == e.strip_suffix(".exe").unwrap_or(&e)
}
/// uma propriedade de texto da janela (AppUserModel)
fn window_property(h: HWND, key: &PROPERTYKEY) -> String {
    unsafe {
        let Ok(ps) = SHGetPropertyStoreForWindow::<_, IPropertyStore>(h) else { return String::new() };
        prop_text(&ps, key)
    }
}
/// o id para o App Exposé: as janelas do Chrome (todos os perfis) juntas
pub fn expose_id(h: HWND) -> String {
    let (id, exe) = (id_of_window(h), lower(&exe_of_window(h)));
    if chrome_browser(&id, &exe) {
        return chrome_install(&exe).to_string();
    }
    list().iter().find(|a| a.wins.iter().any(|w| w.hwnd == h)).map(|a| a.id.clone()).unwrap_or(id)
}
pub fn expose_id_of(id: &str, exe: &str) -> String {
    if chrome_browser(id, exe) { chrome_install(&lower(exe)).to_string() } else { id.to_string() }
}
/// o "Google Profile.ico" que o Chrome põe em cada janela de perfil
fn chrome_window_icon(h: HWND) -> String {
    let cached = guardado(h);
    if !cached.chrome_icon.is_empty() {
        return cached.chrome_icon;
    }
    let mut icon = window_property(h, &PKEY_AppUserModel_RelaunchIconResource);
    if icon.is_empty() {
        return String::new();
    }
    if let Some(i) = icon.rfind(',') {
        icon.truncate(i);
    }
    let icon = icon.trim_matches('"').to_string();
    if !is_chrome_profile_icon(&icon) {
        return String::new();
    }
    guarda(h, &cached, |window| window.chrome_icon = icon.clone());
    icon
}
fn is_chrome_profile_icon(icon: &str) -> bool {
    lower(icon).ends_with("\\google profile.ico")
}
fn chrome_pin_matches(pin: &App, window_id: &str, exe: &str, profile_icon: &str) -> bool {
    if !pin.pinned || !chrome_browser(&pin.id, &pin.exe) || !chrome_browser(window_id, exe) {
        return false;
    }
    let pinned_exe = lower(&pin.exe);
    if is_chrome_profile_icon(&pin.chrome_icon) && is_chrome_profile_icon(profile_icon) {
        return chrome_install(&pinned_exe) == chrome_install(exe) && lower(&pin.chrome_icon) == lower(profile_icon);
    }
    pinned_exe == exe && pin.id == exe && window_id == "aumid:chrome"
}
fn chrome_pin_for_window(h: HWND, id: &str, exe: &str) -> Option<usize> {
    if !chrome_browser(id, exe) {
        return None;
    }
    let icon = chrome_window_icon(h);
    list().iter().position(|a| chrome_pin_matches(a, id, exe, &icon))
}
/// issue #368: o ícone do perfil do Chrome ("Google Profile.ico", o do Windows) só vale com dois perfis ou mais no
/// Dock, para dar para diferenciar. Com um só, o Chrome usa o ícone do tema, como os outros apps
fn chrome_perfis() -> usize {
    list().iter().filter(|x| chrome_browser(&x.id, &x.exe)).count()
}
fn chrome_profile_icon(a: &App) -> String {
    if !chrome_browser(&a.id, &a.exe) || chrome_perfis() < 2 {
        return String::new();
    }
    if !a.chrome_icon.is_empty() {
        return a.chrome_icon.clone();
    }
    chrome_link_icon(&a.launch)
}
fn chrome_link_icon(path: &str) -> String {
    if !lower(path).ends_with(".lnk") {
        return String::new();
    }
    let (_, _, icon) = read_link_icon(path);
    if is_chrome_profile_icon(&icon) { icon } else { String::new() }
}
fn read_link_icon(lnk: &str) -> (String, String, String) {
    let (t, a) = read_link(lnk);
    let mut icon = String::new();
    unsafe {
        if let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) {
            if let Ok(pf) = sl.cast::<IPersistFile>() {
                let lw = wz(lnk);
                if pf.Load(pc(&lw), STGM_READ).is_ok() {
                    let mut p = [0u16; 260];
                    let mut idx = 0i32;
                    if sl.GetIconLocation(&mut p, &mut idx).is_ok() {
                        icon = from_w(&p);
                    }
                }
            }
        }
    }
    (t, a, icon)
}
fn read_link(lnk: &str) -> (String, String) {
    let (mut target, mut aumid) = (String::new(), String::new());
    unsafe {
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return (target, aumid) };
        let Ok(pf) = sl.cast::<IPersistFile>() else { return (target, aumid) };
        let lw = wz(lnk);
        if pf.Load(pc(&lw), STGM_READ).is_ok() {
            let mut p = [0u16; 260];
            if sl.GetPath(&mut p, std::ptr::null_mut(), 0).is_ok() {
                target = from_w(&p);
            }
            if let Ok(ps) = sl.cast::<IPropertyStore>() {
                aumid = prop_text(&ps, &PKEY_AppUserModel_ID);
            }
        }
    }
    (target, aumid)
}
pub fn is_shell_window(h: HWND) -> bool {
    s().ours.contains(&h)
}
pub fn id_of_window(h: HWND) -> String {
    let exe = lower(&exe_of_window(h));
    let fe = lower(&s().finder_exe);
    if !fe.is_empty() && exe == fe {
        return fe;
    }
    let cls = shell::class_name(h);
    // "Só o Dock e a barra de menus" ou Finder desligado (finder_padrao=0, #1083): o Explorador continua sendo o
    // gerenciador de arquivos e aparece como ele mesmo; só as janelas do próprio Finder contam para o ícone do Finder
    if (cls == "ArquivosJanela" || (cls == "CabinetWClass" && !shell::so_dock() && shell::setting("finder_padrao", "1") == "1")) && !fe.is_empty() {
        return fe; // janela do Explorador conta como do Finder
    }
    let a = aumid_of_window(h);
    if !a.is_empty() {
        return format!("aumid:{}", lower(sem_perfil_de_sistema(&a)));
    }
    exe
}
pub fn find_by_id(id: &str) -> Option<&'static mut App> {
    list().iter_mut().find(|a| a.id == id)
}
/// janela com dona que fica sozinha (a dona está escondida): conta como janela do app
pub fn lone_owned(h: HWND) -> bool {
    unsafe {
        let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
        if owner.0.is_null() || !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let st = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 || (st & WS_CAPTION.0 != WS_CAPTION.0 && GetPropW(h, w!("MacJanela")).0.is_null()) {
            return false;
        }
        let root = GetAncestor(h, GA_ROOTOWNER);
        if root.0.is_null() || root == h {
            return false;
        }
        let mut o = owner;
        while !o.0.is_null() {
            if IsWindowVisible(o).as_bool() {
                let mut cl = 0u32;
                let _ = DwmGetWindowAttribute(o, DWMWA_CLOAKED, &mut cl as *mut _ as *mut c_void, 4);
                if cl == 0 {
                    let oex = GetWindowLongPtrW(o, GWL_EXSTYLE) as u32;
                    if oex & WS_EX_APPWINDOW.0 != 0 || (oex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0 && GetWindow(o, GW_OWNER).unwrap_or_default().0.is_null() && GetWindowTextLengthW(o) > 0) {
                        return false; // a dona já aparece como app
                    }
                }
            }
            o = GetWindow(o, GW_OWNER).unwrap_or_default();
        }
        true
    }
}
/// janela que o Windows mostraria na barra de tarefas (as regras do Alt+Tab)
fn is_taskbar_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || is_shell_window(h) || shell::nossa(h) {
            return false;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let owner = GetWindow(h, GW_OWNER).unwrap_or_default();
        let mut lone = false;
        if ex & WS_EX_APPWINDOW.0 != 0 {
        } else if !owner.0.is_null() && lone_owned(h) {
            lone = true;
        } else if !owner.0.is_null() || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, 4);
        if cloaked != 0 {
            return false;
        }
        let cls = shell::class_name(h);
        if mesa::is_desk_class(&cls) || cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
            return false;
        }
        if cls == "OperationStatusWindow" && progresso::owns(h) {
            return false;
        }
        GetWindowTextLengthW(h) > 0 || lone
    }
}
pub fn is_app_window(h: HWND) -> bool {
    is_taskbar_window(h)
}
/// a janela em uso agora é deste app?
pub fn em_uso(id: &str) -> bool {
    let h = unsafe { GetForegroundWindow() };
    !h.0.is_null() && of_window(h).is_some_and(|a| a.id == id)
}
/// um pedido de atenção (HSHELL_FLASH) começa a pular? Não com o app já em uso, como no Mac: o pedido só terminava quando
/// o app ia para a frente, e ele já estava lá, então o ícone pulava sem parar. dock_pulo_mac: um novo pedido não recomeça a
/// contagem; sem ele, no máximo um a cada 30 s
pub fn comeca_atencao(attention_at: f64, agora: f64, pulo_mac: bool, em_uso: bool) -> bool {
    !em_uso && (attention_at == 0.0 || (!pulo_mac && agora - attention_at > 30000.0))
}
#[cfg(test)]
#[test]
fn attention_never_starts_for_the_app_in_use() {
    for mac in [false, true] {
        assert!(comeca_atencao(0.0, 50_000.0, mac, false));
        assert!(!comeca_atencao(0.0, 50_000.0, mac, true));
    }
    assert!(comeca_atencao(1.0, 50_000.0, false, false));
    assert!(!comeca_atencao(1.0, 50_000.0, false, true));
    assert!(!comeca_atencao(1.0, 50_000.0, true, false)); // já está pulando
}
pub fn of_window(h: HWND) -> Option<&'static mut App> {
    if let Some(i) = list().iter().position(|a| a.wins.iter().any(|w| w.hwnd == h)) {
        return list().get_mut(i);
    }
    let id = id_of_window(h);
    if list().iter().any(|a| a.id == id) {
        return find_by_id(&id);
    }
    let exe = lower(&exe_of_window(h));
    if chrome_exe(&exe) {
        return chrome_pin_for_window(h, &id, &exe).and_then(|i| list().get_mut(i));
    }
    list().iter_mut().find(|a| !a.exe.is_empty() && same_app_exe(&lower(&a.exe), &exe))
}
/// grava atômica (.tmp + troca); nunca no modo foto
fn gravar_texto(path: &str, s: &str) {
    if shell::foto() {
        return;
    }
    let tmp = format!("{path}.tmp");
    let mut b = vec![0xEF, 0xBB, 0xBF];
    b.extend_from_slice(s.as_bytes());
    if std::fs::write(&tmp, b).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}
pub fn save() {
    let mut s_ = String::new();
    for a in list().iter().filter(|a| a.pinned && !a.finder) {
        s_ += &format!("{}\t{}\t{}\t{}{}\n", a.id, a.launch, a.name, a.exe, if a.chrome_icon.is_empty() { String::new() } else { format!("\t{}", a.chrome_icon) });
    }
    gravar_texto(&(data_dir() + "\\dock.txt"), &s_);
}
fn ler_texto(path: &str) -> Option<String> {
    let b = std::fs::read(path).ok()?;
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
    Some(String::from_utf8_lossy(b).into_owned())
}
pub fn load(finder_exe: &str) {
    s().finder_exe = finder_exe.into();
    let l = list();
    l.clear();
    l.push(App { id: lower(finder_exe), exe: lower(finder_exe), launch: finder_exe.into(), name: "Finder".into(), pinned: true, finder: true, ..Default::default() });
    // foto --exemplo: um Dock de exemplo só com apps do Mac (os nossos e os ícones do tema pelo nome), nunca o dock.txt
    // da pessoa, para prints públicos sem os apps dela
    if crate::foto::exemplo() {
        const EXEMPLO: &[(&str, &str)] = &[
            (nomes::EXE_SAFARI, ""), ("", "Messages"), ("", "Mail"), (nomes::EXE_MAPS, ""), (nomes::EXE_PHOTOS, ""), ("", "FaceTime"),
            (nomes::EXE_CALENDAR, ""), (nomes::EXE_CONTACTS, ""), (nomes::EXE_REMINDERS, ""), (nomes::EXE_NOTES, ""), (nomes::EXE_WEATHER, ""),
            (nomes::EXE_MUSIC, ""), ("", "Podcasts"), ("", "News"), ("", "Keynote"), (nomes::EXE_PREVIEW, ""), (nomes::EXE_APPSTORE, ""),
            (nomes::EXE_SETTINGS, ""),
        ];
        let dir = shell::dir();
        for (exe, nome) in EXEMPLO {
            let x = if exe.is_empty() {
                App { id: format!("exemplo:{}", lower(nome)), name: (*nome).into(), pinned: true, ..Default::default() }
            } else {
                let p = format!("{dir}\\{exe}");
                App { id: lower(&p), exe: lower(&p), launch: p.clone(), name: our_name(exe), pinned: true, ..Default::default() }
            };
            l.push(x);
        }
        return;
    }
    if let Some(t) = ler_texto(&(data_dir() + "\\dock.txt")) {
        for line in t.lines() {
            let p: Vec<&str> = line.trim_end_matches(['\r', '\n']).split('\t').collect();
            if p.len() < 3 || p[0] == "aumid:microsoft.windows.explorer" {
                continue;
            }
            let mut x = App { id: p[0].into(), launch: p[1].into(), name: p[2].into(), exe: p.get(3).copied().unwrap_or("").into(), pinned: true, ..Default::default() };
            if chrome_exe(&x.exe) {
                x.chrome_icon = p.get(4).copied().filter(|icon| is_chrome_profile_icon(icon))
                    .map(str::to_string).unwrap_or_else(|| chrome_link_icon(&x.launch));
            }
            let o = our_name(if x.exe.is_empty() { &x.launch } else { &x.exe });
            if !o.is_empty() {
                x.name = o;
            }
            l.push(x);
        }
        log!("dock: {} apps fixos", l.len() - 1);
        let mut healed = false;
        for a in l.iter_mut() {
            let (id, launch) = (sem_perfil_de_sistema(&a.id).to_string(), sem_perfil_de_sistema(&a.launch).to_string());
            if id != a.id || launch != a.launch {
                log!("dock: {} estava fixado pela janela de escolha de perfil; corrigido", a.name);
                (a.id, a.launch) = (id, launch);
                healed = true;
            }
            healed |= heal(a);
        }
        if mapas_no_dock() {
            healed = true;
        }
        if healed {
            save();
        }
        return;
    }
    // primeira vez: o que está fixado na barra de tarefas do Windows
    let pins = crate::menubar::known_folder(&FOLDERID_RoamingAppData) + "\\Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar";
    if let Ok(rd) = std::fs::read_dir(&pins) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.to_lowercase().ends_with(".lnk") {
                continue;
            }
            let lnk = format!("{pins}\\{name}");
            let (target, aumid) = read_link(&lnk);
            let t = lower(&target);
            if t.ends_with("explorer.exe") || lower(&aumid) == "microsoft.windows.explorer" {
                continue;
            }
            let chrome_icon = if chrome_exe(&t) { chrome_link_icon(&lnk) } else { String::new() };
            l.push(App { id: if aumid.is_empty() { t.clone() } else { format!("aumid:{}", lower(&aumid)) }, exe: t, launch: lnk, name: name[..name.len() - 4].into(), chrome_icon, pinned: true, ..Default::default() });
        }
    }
    log!("dock: importados {} apps fixos da barra de tarefas", l.len() - 1);
    mapas_no_dock();
    save();
}
/// O Mapas entra no Dock por padrão: numa instalação nova junto com o que veio da barra de tarefas, e num Dock que já
/// existia uma vez só, no fim (dock_mapas=1 no ajustes.txt); se a pessoa tirar, não volta. true: entrou agora
fn mapas_no_dock() -> bool {
    if shell::foto() || shell::setting("dock_mapas", "0") == "1" {
        return false;
    }
    let exe = format!("{}\\{}", shell::dir(), comum::nomes::EXE_MAPS);
    if !std::path::Path::new(&exe).exists() {
        return false;
    }
    shell::set_setting("dock_mapas", "1");
    let low = lower(&exe);
    if list().iter().any(|a| a.id == low || lower(&a.exe) == low) {
        return false;
    }
    list().push(App { id: low.clone(), exe: low, launch: exe.clone(), name: our_name(&exe), pinned: true, ..Default::default() });
    log!("dock: Mapas fixado (padrão)");
    true
}
/// browsers and browser PWA hosts that share one .exe across multiple apps or profiles
fn is_shared_browser_exe(exe_lower: &str) -> bool {
    let b = base_name(exe_lower);
    matches!(
        b,
        "chrome.exe"
            | "chrome_proxy.exe"
            | "msedge.exe"
            | "msedge_proxy.exe"
            | "brave.exe"
            | "brave_proxy.exe"
            | "vivaldi.exe"
            | "opera.exe"
            | "opera_gx.exe"
            | "chromium.exe"
            | "thorium.exe"
            | "arc.exe"
            | "yandex.exe"
            | "browser.exe"
            | "firefox.exe"
            | "zen.exe"
            | "floorp.exe"
            | "waterfox.exe"
    )
}
/// strip a trailing versioned app folder (`...\app-1.2.3\foo.exe` -> `...\foo.exe`)
fn strip_app_version_dir(exe_lower: &str) -> String {
    let Some(slash) = exe_lower.rfind('\\') else { return exe_lower.to_string() };
    let parent = &exe_lower[..slash];
    let Some(prev) = parent.rfind('\\') else { return exe_lower.to_string() };
    let seg = &parent[prev + 1..];
    let is_ver_seg = seg.strip_prefix("app-").is_some_and(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
        || (seg.contains('.') && seg.chars().all(|c| c.is_ascii_digit() || c == '.'));
    if is_ver_seg {
        format!("{}\\{}", &parent[..prev], &exe_lower[slash + 1..])
    } else {
        exe_lower.to_string()
    }
}
/// true when two .exe paths belong to the same single-app install (exact, stub <-> app-x.y.z, or Squirrel Update.exe)
pub(super) fn same_app_exe(pinned_lower: &str, win_lower: &str) -> bool {
    if pinned_lower.is_empty() || win_lower.is_empty() {
        return false;
    }
    if pinned_lower == win_lower {
        return true;
    }
    if is_shared_browser_exe(pinned_lower) || is_shared_browser_exe(win_lower) {
        return false;
    }
    if strip_app_version_dir(pinned_lower) == strip_app_version_dir(win_lower) {
        return true;
    }
    // Squirrel Update.exe stub (`...\discord\update.exe`) <-> `...\discord\app-1.0.9270\discord.exe`
    let (ps, ws) = (pinned_lower.rfind('\\'), win_lower.rfind('\\'));
    if let (Some(pi), Some(wi)) = (ps, ws) {
        if &pinned_lower[pi + 1..] == "update.exe" {
            let pdir = &pinned_lower[..pi];
            let wnorm = strip_app_version_dir(win_lower);
            if let Some(wni) = wnorm.rfind('\\') {
                return &wnorm[..wni] == pdir;
            }
        }
        if &win_lower[wi + 1..] == "update.exe" {
            let wdir = &win_lower[..wi];
            let pnorm = strip_app_version_dir(pinned_lower);
            if let Some(pni) = pnorm.rfind('\\') {
                return &pnorm[..pni] == wdir;
            }
        }
    }
    false
}
/// issue #49: um .exe que é um app só (não navegador Chromium, não app da Loja nem o hospedeiro UWP)
/// "desinstalar" nos idiomas do WacOS: os instaladores dão o nome do atalho no idioma do Windows ("卸载微信"), e só com o
/// inglês e o português os desinstaladores dos apps chineses apareciam no Spotlight e no Launchpad
const DESINSTALAR: &[&str] = &[
    "uninst", "desinstal", "deinstall", "disinstalla", "désinstall", "odinstal", "odinštal", "kaldır", "gỡ cài đặt", "удалить", "удаление",
    "إلغاء التثبيت", "إلغاء تثبيت", "アンインストール", "제거", "卸载", "卸載", "解除安裝", "移除",
];
fn nome_de_desinstalador(nome: &str) -> bool {
    let l = nome.to_lowercase();
    DESINSTALAR.iter().any(|p| l.contains(p))
}
/// o .exe (só o nome, em minúsculas) de um atalho com nome de desinstalador desinstala mesmo alguma coisa? O que tem o
/// nome do próprio app é o app ("HiBit Uninstaller" -> hibituninstaller.exe); "Uninstall Go" chama o msiexec
fn alvo_desinstala(nome: &str, arq: &str) -> bool {
    let base = arq.strip_suffix(".exe").unwrap_or(arq);
    if arq == "msiexec.exe" || base.starts_with("unins") {
        return true;
    }
    base.contains("unins") && norm(nome) != norm(base)
}
/// o atalho é mesmo de um desinstalador? Pelo nome e pelo alvo: "Revo Uninstaller" é o app, não o desinstalador.
/// Chamado nas threads de leitura de apps, com COM inicializado.
pub fn atalho_desinstalador(nome: &str, parsing: &str) -> bool {
    if !nome_de_desinstalador(nome) || parsing.is_empty() || parsing.contains('!') {
        return false;
    }
    let full = wz(&format!("shell:AppsFolder\\{parsing}"));
    let target = unsafe {
        let Ok(si) = SHCreateItemFromParsingName::<_, _, IShellItem2>(pc(&full), None) else { return false };
        let Ok(p) = si.GetString(&PKEY_Link_TargetParsingPath) else { return false };
        let t = from_w(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const c_void));
        t
    };
    let alvo = expand_known_folder(&target).to_ascii_lowercase();
    let arq = alvo.rsplit(['\\', '/']).next().unwrap_or(&alvo);
    alvo_desinstala(nome, arq)
}
#[cfg(test)]
mod desinstalador_tests {
    use super::*;

    fn some(nome: &str, arq: &str) -> bool {
        nome_de_desinstalador(nome) && alvo_desinstala(nome, arq)
    }
    #[test]
    fn desinstaladores_somem_em_qualquer_idioma() {
        for (nome, arq) in [
            ("卸载微信", "uninstall.exe"),
            ("卸载微信输入法", "uninstall.exe"),
            ("卸载哔哩哔哩直播姬", "unins000.exe"),
            ("卸载HiBit Uninstaller", "unins000.exe"),
            ("解除安裝 LINE", "uninst.exe"),
            ("Uninstall Go", "msiexec.exe"),
            ("Uninstall Foo", "foouninstaller.exe"),
            ("Désinstaller VLC", "uninstall.exe"),
            ("Foo を アンインストール", "unins000.exe"),
            ("Удалить Foo", "unins000.exe"),
        ] {
            assert!(some(nome, arq), "{nome}");
        }
    }
    #[test]
    fn os_apps_ficam() {
        for (nome, arq) in [("HiBit Uninstaller", "hibituninstaller.exe"), ("Revo Uninstaller", "revounin.exe"), ("微信", "weixin.exe"), ("Go", "msiexec.exe"), ("卸载大师", "xiezai.exe")] {
            assert!(!some(nome, arq), "{nome}");
        }
    }
}

fn exe_de_um_app(exe_lower: &str) -> bool {
    !exe_lower.is_empty() && !exe_lower.contains("\\windowsapps\\") && !exe_lower.contains("applicationframehost.exe") && !is_shared_browser_exe(exe_lower)
}
fn assinatura() -> String {
    let mut s_ = String::new();
    for a in list().iter() {
        s_ += &format!("{}|{}{}{};", a.id, a.wins.len(), if a.recent { "r" } else { "" }, if a.na_bandeja { "b" } else { "" });
    }
    for a in list().iter() {
        for w_ in &a.wins {
            if w_.minimized {
                s_ += &format!("m{}", w_.hwnd.0 as usize);
            }
        }
    }
    s_
}
// O ScanSnap Home mantém janelas de serviço com título mesmo sem a interface aberta.
fn auxiliar_scansnap(exe_lower: &str) -> bool {
    let Some((dir, nome)) = exe_lower.rsplit_once('\\') else { return false };
    matches!(nome, "pfussmon.exe" | "pfusshimgmonitor.exe" | "pfusshimgproc.exe" | "sshcloudmonitor.exe")
        && dir.ends_with(r"\pfu\scansnap\home")
}

#[test]
fn dock_scansnap() {
    let dir = r"c:\program files (x86)\pfu\scansnap\home";
    for nome in ["pfussmon.exe", "pfusshimgmonitor.exe", "pfusshimgproc.exe", "sshcloudmonitor.exe"] {
        assert!(auxiliar_scansnap(&format!(r"{dir}\{nome}")));
        assert!(!auxiliar_scansnap(&format!(r"c:\outro\{nome}")));
    }
    assert!(!auxiliar_scansnap(&format!(r"{dir}\pfusshmain.exe")));
    assert!(!auxiliar_scansnap(&format!(r"{dir}\outro-pfussmon.exe")));
}

/// relê as janelas; true se algo mudou
pub fn refresh() -> bool {
    let mut found: BTreeMap<String, Vec<AppWin>> = BTreeMap::new();
    let mut exe_of: HashMap<String, String> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut hs: Vec<HWND> = Vec::new();
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        (*(l.0 as *mut Vec<HWND>)).push(h);
        TRUE
    }
    let t_var = crate::anim::now();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut hs as *mut _ as isize));
    }
    let _medir_varredura = Medida("apps: varredura das janelas", t_var);
    for h in hs {
        if !is_taskbar_window(h) {
            continue;
        }
        let exe = lower(&exe_of_window(h));
        if auxiliar_scansnap(&exe) {
            continue;
        }
        let mut id = id_of_window(h);
        let id_fixo = list().iter().any(|a| a.id == id && a.pinned);
        if !id_fixo {
            if chrome_exe(&exe) {
                if let Some(i) = chrome_pin_for_window(h, &id, &exe) {
                    id = list()[i].id.clone();
                }
            } else if let Some(a) = list().iter().find(|a| {
                a.id != id && !a.exe.is_empty() && same_app_exe(&lower(&a.exe), &exe)
                    && (!id.starts_with("aumid:") || !a.id.starts_with("aumid:") || (a.pinned && exe_de_um_app(&exe)))
            }) {
                id = a.id.clone();
            }
        }
        // app fixo que se atualizou enquanto o Shell rodava: é o mesmo ícone do Dock
        if !id.starts_with("aumid:") && exe.contains(|c: char| c.is_ascii_digit()) {
            let mut salvou = false;
            for a in list().iter_mut() {
                if a.pinned && !a.finder && a.id != id && !a.exe.is_empty() && lower(&a.exe) != exe && ver_key(&a.exe) == ver_key(&exe) && ver_nums(&exe) > ver_nums(&lower(&a.exe)) {
                    log!("dock: {} atualizou: {} -> {}", a.name, a.exe, exe);
                    let id_was_exe = a.id == lower(&a.exe);
                    if lower(&a.launch) == lower(&a.exe) {
                        a.launch = exe_of_window(h);
                    }
                    a.exe = exe.clone();
                    if id_was_exe {
                        a.id = exe.clone();
                    }
                    id = a.id.clone();
                    salvou = true;
                    break;
                }
            }
            if salvou {
                save();
            }
        }
        // o nosso Ajustes do Sistema fica no ícone do Ajustes do Windows fixado; a Calculadora idem
        if exe.ends_with("\\ajustes.exe") {
            if let Some(a) = list().iter().find(|a| a.pinned && lower(&a.launch).contains("immersivecontrolpanel")) {
                id = a.id.clone();
            }
        }
        if exe.ends_with("\\calculadora.exe") {
            if let Some(a) = list().iter().find(|a| a.pinned && lower(&(a.id.clone() + &a.launch)).contains("windowscalculator")) {
                id = a.id.clone();
            }
        }
        if !found.contains_key(&id) {
            order.push(id.clone());
        }
        found.entry(id.clone()).or_default().push(AppWin { hwnd: h, title: shell::window_text(h), minimized: unsafe { IsIconic(h).as_bool() } });
        exe_of.insert(id, exe);
    }
    drop(_medir_varredura);
    let _medir_resto = Medida("apps: aplicar a lista", crate::anim::now());
    let before = assinatura();
    let mut dirty_icons: Vec<String> = Vec::new();
    let mut salvar_perfis = false;
    let chrome_icone = |a: &mut App, dirty: &mut Vec<String>, salvar: &mut bool| {
        if a.wins.is_empty() || !a.chrome_icon.is_empty() || !chrome_browser(&a.id, &a.exe) {
            return;
        }
        let icon = chrome_window_icon(a.wins[0].hwnd);
        if !icon.is_empty() && icon != a.chrome_icon {
            a.chrome_icon = icon;
            invalidar_tentativas_icone(&a.id);
            a.icon.clear();
            a.mac = false;
            if !dirty.contains(&a.id) {
                dirty.push(a.id.clone());
            }
            *salvar |= a.pinned;
        }
    };
    // os donos dos ícones da bandeja, uma vez por releitura (não um OpenProcess por ícone para cada app do Dock)
    let na_bandeja = crate::tray::exes_com_icone();
    for a in list().iter_mut() {
        let new_windows = found.get(&a.id).map(Vec::as_slice).unwrap_or_default();
        let reler = !a.icon.is_empty()
            && !a.mac
            && (is_iphone_mirror(&a.exe, &a.wins) != is_iphone_mirror(&a.exe, new_windows)
                || new_windows.iter().any(|w| !a.wins.iter().any(|v| v.hwnd == w.hwnd)));
        a.wins = new_windows.to_vec();
        a.na_bandeja = a.wins.is_empty()
            && !a.finder
            && !a.exe.is_empty()
            && !navegador_chromium(&a.exe)
            && na_bandeja.contains(&a.exe.trim().trim_matches('"').replace('/', "\\").to_lowercase());
        if reler {
            // a janela nova pode trazer outro ícone: lê de novo, com o atual na tela até o novo chegar (PR #1206)
            invalidar_tentativas_icone(&a.id);
            let px = a.iw.max(a.ih).max(32).next_power_of_two().min(512) as i32;
            ler_icone(a, px, format!("{}|{px}", a.id), true);
        }
        if !a.wins.is_empty() {
            a.launched_at = 0.0;
            a.recent = false;
            if a.pinned {
                if let Some(win_exe) = exe_of.get(&a.id).filter(|e| !e.is_empty()) {
                    let cur_exe = lower(&a.exe);
                    if cur_exe.is_empty() || (!is_shared_browser_exe(win_exe) && cur_exe != *win_exe && same_app_exe(&cur_exe, win_exe)) {
                        a.exe = win_exe.clone();
                        salvar_perfis = true;
                    }
                }
            }
        }
        chrome_icone(a, &mut dirty_icons, &mut salvar_perfis);
    }
    for id in &order {
        if list().iter().any(|a| &a.id == id) {
            continue;
        }
        let mut x = App { id: id.clone(), exe: exe_of.get(id).cloned().unwrap_or_default(), wins: found[id].clone(), ..Default::default() };
        chrome_icone(&mut x, &mut dirty_icons, &mut salvar_perfis);
        let pacote = id.starts_with("aumid:");
        x.launch = if pacote { format!("shell:AppsFolder\\{}", sem_perfil_de_sistema(&aumid_of_window(x.wins[0].hwnd))) } else { exe_of_window(x.wins[0].hwnd) };
        let mut arq = our_name(if pacote { &x.exe } else { &x.launch });
        if arq.is_empty() {
            arq = base_name(if pacote { &x.exe } else { &x.launch }).to_string();
            if arq.len() > 4 {
                arq.truncate(arq.len() - 4);
            }
        }
        x.name = arq;
        // o nome bonito (descrição do .exe, nome do pacote) vem de uma thread (issue #32)
        let (id2, launch, exe, provisorio) = (id.clone(), x.launch.clone(), x.exe.clone(), x.name.clone());
        let janela = x.wins[0].hwnd.0 as isize;
        if !shell::foto() {
            std::thread::spawn(move || unsafe {
                let ci = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
                let mut n = String::new();
                if chrome_browser(&id2, &exe) {
                    // PR #355: o nome do perfil do Chrome ("Pessoa 1 - Chrome")
                    n = window_property(HWND(janela as *mut _), &PKEY_AppUserModel_RelaunchDisplayNameResource);
                    if n.starts_with('@') {
                        let src = wz(&n);
                        let mut out = [0u16; 512];
                        n = if SHLoadIndirectString(pc(&src), &mut out, None).is_ok() { from_w(&out) } else { String::new() };
                    }
                }
                if n.is_empty() {
                    n = if pacote { display_name_of(&launch) } else { exe_name(&launch) };
                }
                if n.is_empty() {
                    n = exe_name(&exe);
                }
                if ci.is_ok() {
                    CoUninitialize();
                }
                if n.is_empty() || n == provisorio {
                    return;
                }
                shell::na_interface(Box::new(move || {
                    if let Some(a) = list().iter_mut().find(|a| a.id == id2 && a.name == provisorio) {
                        a.name = n;
                        if a.pinned {
                            save();
                        }
                        if app_da_web(&a.id, &a.exe) {
                            // with the right name, the icon chosen by the user or the theme's one can be found
                            invalidar_tentativas_icone(&id2);
                            a.icon.clear();
                            a.mac = false;
                            crate::dock::apps_changed(&[id2.clone()]);
                        }
                        crate::dock::update();
                    }
                }));
            });
        }
        log!("dock: aberto {} ({})", x.name, x.id);
        let new_id = x.id.clone();
        list().push(x);
        if !dirty_icons.contains(&new_id) {
            dirty_icons.push(new_id);
        }
    }
    recent().clear();
    let now_anim = crate::anim::now();
    reter_apps(list(), |a| a.pinned || !a.wins.is_empty() || (a.launched_at > 0.0 && now_anim - a.launched_at <= 20000.0));
    let (p, o): (Vec<App>, Vec<App>) = std::mem::take(list()).into_iter().partition(|a| a.pinned);
    *list() = p.into_iter().chain(o).collect();
    static PERFIS_ANTES: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    let perfis = chrome_perfis() as i32;
    let antes = PERFIS_ANTES.swap(perfis, Ordering::Relaxed);
    if antes >= 0 && (antes >= 2) != (perfis >= 2) {
        for a in list().iter_mut().filter(|a| chrome_browser(&a.id, &a.exe)) {
            invalidar_tentativas_icone(&a.id);
            a.icon.clear();
            a.mac = false;
            if !dirty_icons.contains(&a.id) {
                dirty_icons.push(a.id.clone());
            }
        }
    }
    if salvar_perfis {
        save();
    }
    let changed = !dirty_icons.is_empty() || before != assinatura();
    if changed {
        crate::dock::apps_changed(&dirty_icons);
    }
    changed
}
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(|c| c.to_lowercase()).collect()
}
// ---- ícone e nome próprios do app (%APPDATA%\Shell\icones-dock e nomes-apps.txt)
fn icon_key(s: &str) -> String {
    let r: String = s.chars().map(|c| if (c as u32) < 32 || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    r.trim_end_matches([' ', '.']).to_string()
}
pub fn custom_icon_dir() -> String {
    static D: Global<String> = Global::new(String::new());
    let d = D.get();
    if d.is_empty() {
        *d = crate::menubar::known_folder(&FOLDERID_RoamingAppData) + "\\Shell\\icones-dock\\";
    }
    d.clone()
}
fn custom_keys(name: &str, exe: &str) -> Vec<String> {
    let mut k = Vec::new();
    let e = base_name(exe);
    // Discord (ILYAS): os apps instalados pelo Chrome/Edge/Brave (Gmail, YouTube...) são todos chrome.exe; com a chave
    // do .exe, trocar o ícone (ou o nome) de um trocava o de todos. Num navegador que hospeda um app de nome próprio,
    // a chave é só o nome do app; o próprio navegador ("Google Chrome") continua pelo .exe
    let host = ["chrome.exe", "chrome_proxy.exe", "msedge.exe", "msedge_proxy.exe", "brave.exe", "brave_proxy.exe", "vivaldi.exe", "opera.exe"].iter().any(|h| e.eq_ignore_ascii_case(h));
    let do_navegador = ["chrome", "edge", "brave", "vivaldi", "opera"].iter().any(|b| name.to_lowercase().contains(b));
    if host && !name.trim().is_empty() && !do_navegador {
        let n = icon_key(name);
        if !n.is_empty() {
            return vec![n];
        }
    }
    // os apps da Loja dividem a moldura (ApplicationFrameHost.exe) e os da web antigos o WWAHost.exe: com a chave do .exe,
    // trocar o ícone de um trocava o de todos (#910)
    let store_host = e.eq_ignore_ascii_case("ApplicationFrameHost.exe") || e.eq_ignore_ascii_case("WWAHost.exe");
    if !store_host && e.len() > 4 && e.to_lowercase().ends_with(".exe") && !e.contains(':') {
        let e = icon_key(&e[..e.len() - 4]);
        if !e.is_empty() {
            k.push(e);
        }
    }
    let n = icon_key(name);
    if !n.is_empty() && (k.is_empty() || !n.eq_ignore_ascii_case(&k[0])) {
        k.push(n);
    }
    k
}
static NOMES: Mutex<(u64, u64, BTreeMap<String, String>)> = Mutex::new((0, 0, BTreeMap::new()));
fn arquivo_nomes() -> String {
    let d = custom_icon_dir();
    if d.len() < 13 {
        return String::new();
    }
    d[..d.len() - 12].to_string() + "nomes-apps.txt"
}
fn le_nomes() {
    // o disco (data e conteúdo do nomes-apps.txt) sem o lock: nome_visivel é chamado pela thread da interface (Dock,
    // barra de menus) e por threads (Launchpad); com o lock preso durante a leitura, um disco lento parava a interface
    let agora = unsafe { GetTickCount64() };
    {
        let mut g = NOMES.lock().unwrap();
        if g.0 != 0 && agora - g.0 < 1000 {
            return;
        }
        g.0 = agora;
    }
    let f = arquivo_nomes();
    let t = std::fs::metadata(&f).and_then(|m| m.modified()).map(|t| t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)).unwrap_or(0);
    if t == NOMES.lock().unwrap().1 {
        return;
    }
    let mut m = BTreeMap::new();
    if t != 0 {
        if let Some(txt) = ler_texto(&f) {
            for line in txt.lines() {
                let s_ = line.trim_start_matches('\u{FEFF}');
                if let Some(tab) = s_.find('\t') {
                    if tab > 0 && tab + 1 < s_.len() {
                        m.insert(s_[..tab].to_lowercase(), s_[tab + 1..].to_string());
                    }
                }
            }
        }
    }
    let mut g = NOMES.lock().unwrap();
    g.1 = t;
    g.2 = m;
}
/// nome próprio do app (Dock, Launchpad, barra de menus)
pub fn nome_visivel(name: &str, exe: &str) -> String {
    le_nomes();
    let g = NOMES.lock().unwrap();
    if g.2.is_empty() {
        return name.into();
    }
    for k in custom_keys(name, exe) {
        if let Some(v) = g.2.get(&k.to_lowercase()) {
            return v.clone();
        }
    }
    name.into()
}
pub fn renomear(name: &str, exe: &str) {
    let limpa = |s: String| s.replace(['|', '"'], " ");
    let mut pedido = format!("renomear:{}", limpa(nome_visivel(name, exe)));
    for k in custom_keys(name, exe) {
        pedido += &format!("|{}", limpa(k));
    }
    shell::abrir(Some("open"), &format!("{}\\{}", shell::dir(), nomes::EXE_SETTINGS), &format!("\"--pagina={pedido}\""), "", SW_SHOWNORMAL);
}
/// A identidade do ícone vem do executável do atalho, não do nome exibido pelo AppsFolder.
fn icon_exe_from_metadata(parsing: &str, target: &str) -> String {
    if parsing.to_ascii_lowercase().ends_with(".exe") {
        return parsing.into(); // caminho direto: mantém a identidade anterior
    }
    let low = target.to_ascii_lowercase();
    if !parsing.contains('!') && target.as_bytes().get(1..3) == Some(b":\\") && low.ends_with(".exe") && exe_de_um_app(&low) {
        return target.into();
    }
    String::new() // não mistura apps empacotados ou atalhos que compartilham um navegador
}

/// Resolve só o alvo registrado para esta entrada; nunca tenta adivinhar pelo nome do app.
/// Chamado nas threads de leitura de ícones, com COM inicializado.
pub(crate) fn apps_folder_icon_exe(parsing: &str) -> String {
    if parsing.to_ascii_lowercase().ends_with(".exe") || parsing.is_empty() || parsing.contains('!') {
        return icon_exe_from_metadata(parsing, "");
    }
    let full = wz(&format!("shell:AppsFolder\\{parsing}"));
    let target = unsafe {
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem2>(pc(&full), None) else { return String::new() };
        let Ok(raw) = item.GetString(&PKEY_Link_TargetParsingPath) else { return String::new() };
        let target = from_w(raw.as_wide());
        CoTaskMemFree(Some(raw.0 as *const c_void));
        target
    };
    icon_exe_from_metadata(parsing, &expand_known_folder(&target))
}

pub fn custom_icon(name: &str, exe: &str) -> String {
    let dir = custom_icon_dir();
    if dir.is_empty() {
        return String::new();
    }
    custom_keys(name, exe).into_iter().map(|k| format!("{dir}{k}.png")).find(|f| std::path::Path::new(f).exists()).unwrap_or_default()
}
pub fn has_custom_icon(name: &str, exe: &str) -> bool {
    !custom_icon(name, exe).is_empty()
}
/// "Usar Ícone do App" (Dock > Opções): o app fica com o ícone dele mesmo em vez do ícone do tema (icones\sequoia,
/// tahoe...). Antes não havia como: quem gostava do ícone do Spotify perdia ele para o Spotify.png do pacote, e
/// "Restaurar Ícone Original" só apagava o ícone escolhido. Desligado por padrão; ajuste icone_do_app = "|chave|chave|"
fn app_icon_key(name: &str, exe: &str) -> String {
    custom_keys(name, exe).first().map(|k| format!("|{}|", lower(k))).unwrap_or_default()
}
pub fn uses_app_icon(name: &str, exe: &str) -> bool {
    let k = app_icon_key(name, exe);
    !k.is_empty() && shell::setting("icone_do_app", "").contains(&k)
}
/// avisa "ShellIconeMudou" (todo mundo relê os ícones)
pub fn set_uses_app_icon(name: &str, exe: &str, on: bool) {
    let k = app_icon_key(name, exe);
    if k.is_empty() || uses_app_icon(name, exe) == on {
        return;
    }
    let mut v = shell::setting("icone_do_app", "");
    if on {
        if v.is_empty() {
            v.push('|');
        }
        v += &k[1..];
    } else if let Some(at) = v.find(&k) {
        v.replace_range(at..at + k.len() - 1, "");
    }
    if v == "|" {
        v.clear();
    }
    shell::set_setting("icone_do_app", &v);
    log!("ícone: {name} usa o ícone {}", if on { "do próprio app" } else { "do tema" });
    avisar_icone_mudou();
}
pub fn is_custom_icon_path(path: &str) -> bool {
    let dir = custom_icon_dir();
    !dir.is_empty() && path.len() >= dir.len() && path.as_bytes()[..dir.len()].eq_ignore_ascii_case(dir.as_bytes())
}
pub fn load_custom_icon(path: &str) -> Option<ui::Img> {
    let mut img = ui::load_png(path)?;
    ui::normalize_mac_icon(&mut img);
    Some(img)
}
/// PNG (BGRA pré-multiplicado na memória; o arquivo vai com alfa normal)
pub fn save_png(path: &str, w_: u32, h: u32, pbgra: &[u8]) -> bool {
    let mut px = pbgra.to_vec();
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in 0..3 {
                p[c] = (p[c] as u32 * 255 / a).min(255) as u8;
            }
        }
    }
    let tmp = format!("{path}.tmp");
    let ok = unsafe {
        (|| -> Result<()> {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let st = wic.CreateStream()?;
            let tw = wz(&tmp);
            st.InitializeFromFilename(pc(&tw), GENERIC_WRITE.0)?;
            let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            enc.Initialize(&st, WICBitmapEncoderNoCache)?;
            let mut fr = None;
            enc.CreateNewFrame(&mut fr, std::ptr::null_mut())?;
            let fr = fr.ok_or(Error::from(E_FAIL))?;
            fr.Initialize(None)?;
            fr.SetSize(w_, h)?;
            let mut f = GUID_WICPixelFormat32bppBGRA;
            fr.SetPixelFormat(&mut f)?;
            if f != GUID_WICPixelFormat32bppBGRA {
                return Err(E_FAIL.into());
            }
            fr.WritePixels(h, w_ * 4, &px)?;
            fr.Commit()?;
            enc.Commit()
        })()
        .is_ok()
    };
    let ok = ok && std::fs::rename(&tmp, path).is_ok();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
    ok
}
/// lê a imagem escolhida, deixa quadrada (centrada), no máximo 512 px, e grava nos nomes do app
pub(crate) fn save_custom_icon(name: &str, exe: &str, src: &str) -> bool {
    let ext = src.to_lowercase();
    let icon = [".ico", ".exe", ".dll", ".lnk"].iter().any(|e| ext.ends_with(e));
    let icns = ext.ends_with(".icns"); // ícone do macOS: a maior imagem de dentro (icns.rs)
    let mut img = if icns { crate::icns::load(src, 512) } else if icon { ui::shell_image(src, 256, true) } else { ui::load_photo(src, 512) };
    if img.is_none() && !icon && !icns {
        img = ui::shell_image(src, 256, true);
    }
    let Some(mut img) = img.filter(|i| i.w > 0 && i.h > 0 && i.px.len() >= (i.w * i.h * 4) as usize) else {
        log!("ícone próprio: não deu para ler {src}");
        return false;
    };
    if icon {
        ui::trim_to_square(&mut img);
    }
    ui::downscale(&mut img, 512);
    ui::normalize_mac_icon(&mut img);
    let dir = custom_icon_dir();
    if dir.is_empty() {
        return false;
    }
    let _ = std::fs::create_dir_all(&dir);
    let mut any = false;
    for k in custom_keys(name, exe) {
        any |= save_png(&format!("{dir}{k}.png"), img.w, img.h, &img.px);
    }
    log!("ícone próprio: {name} <- {src} ({}x{}, {})", img.w, img.h, if any { "gravado" } else { "ERRO ao gravar" });
    any
}
pub fn avisar_icone_mudou() {
    unsafe {
        let s_ = FindWindowW(w!("ShellMensagens"), PCWSTR::null()).unwrap_or_default();
        if !s_.0.is_null() {
            let _ = PostMessageW(s_, RegisterWindowMessageW(w!("ShellIconeMudou")), WPARAM(0), LPARAM(0));
        }
    }
}
/// escolhe um arquivo (para quem já está numa thread): o Finder em modo escolher, ou a janela de Abrir do Windows.
/// tipos: "Nome|*.a;*.b||Outro|*.c" (o formato do --tipos do Finder). PR #358: o ícone próprio da barra de menus
pub fn pick_file(name: &str, tipos: &str) -> Option<String> {
    unsafe {
        let finder = format!("{}\\{}", shell::dir(), nomes::EXE_FINDER);
        if std::path::Path::new(&finder).exists() {
            let res = std::env::temp_dir().join(format!("mbi{}.tmp", GetTickCount()));
            let res = res.to_string_lossy().into_owned();
            let start = crate::menubar::known_folder(&FOLDERID_Pictures);
            let q = |s: &str| format!("\"{s}\"");
            let args = format!("{} --escolher abrir --tipos {} --tipo 0 --ok {} --resultado {}", q(&start), q(tipos), q(&tr("Escolher")), q(&res));
            if let Ok(mut ch) = std::process::Command::new(&finder).raw_arg(args).spawn() {
                let _ = AllowSetForegroundWindow(ch.id());
                let code = ch.wait().ok().and_then(|s| s.code()).unwrap_or(1);
                let mut path = String::new();
                if code == 0 {
                    if let Some(t) = ler_texto(&res) {
                        path = t.lines().find(|l| !l.is_empty() && !l.starts_with("tipo=")).unwrap_or("").to_string();
                    }
                }
                let _ = std::fs::remove_file(&res);
                return (!path.is_empty()).then_some(path);
            }
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let mut out = None;
        if let Ok(dlg) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) {
            let partes: Vec<&str> = tipos.split("||").collect();
            let ws: Vec<(Vec<u16>, Vec<u16>)> = partes.iter().filter_map(|p| p.split_once('|')).map(|(n, sp)| (wz(n), wz(sp))).collect();
            let f: Vec<COMDLG_FILTERSPEC> = ws.iter().map(|(n, sp)| COMDLG_FILTERSPEC { pszName: pc(n), pszSpec: pc(sp) }).collect();
            let _ = dlg.SetFileTypes(&f);
            let t = wz(&tr("Escolha o novo ícone de “%ls”").replace("%ls", name));
            let _ = dlg.SetTitle(pc(&t));
            if let Ok(o) = dlg.GetOptions() {
                let _ = dlg.SetOptions(o | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST);
            }
            if dlg.Show(None).is_ok() {
                if let Ok(it) = dlg.GetResult() {
                    if let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                        out = Some(from_w(p.as_wide()));
                        CoTaskMemFree(Some(p.0 as *const c_void));
                    }
                }
            }
        }
        CoUninitialize();
        out
    }
}
/// Dock/Launchpad > Alterar Ícone…: abre o seletor nativo (local primeiro; catálogo online opcional).
pub fn choose_icon(name: &str, exe: &str) {
    if shell::foto() {
        return;
    }
    if crate::iconpicker::show(name, exe) {
        return;
    }
    let (name, exe) = (name.to_string(), exe.to_string());
    std::thread::spawn(move || pick_local_icon(name, exe));
}
pub(crate) fn pick_local_icon(name: String, exe: String) {
    unsafe {
        let finder = format!("{}\\{}", shell::dir(), nomes::EXE_FINDER);
        if std::path::Path::new(&finder).exists() {
            let res = std::env::temp_dir().join(format!("ico{}.tmp", GetTickCount()));
            let res = res.to_string_lossy().into_owned();
            let start = crate::menubar::known_folder(&FOLDERID_Pictures);
            let tipos = format!("{}|*.png;*.ico;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.icns||{}|*.icns;*.ico;*.exe;*.dll", tr("Imagens"), tr("Ícones e programas"));
            if let Ok(mut ch) = std::process::Command::new(&finder)
                .arg(&start)
                .args(["--escolher", "abrir", "--tipos", &tipos, "--tipo", "0"])
                .arg("--ok").arg(tr("Escolher"))
                .arg("--resultado").arg(&res)
                .spawn()
            {
                let _ = AllowSetForegroundWindow(ch.id());
                let code = ch.wait().ok().and_then(|s| s.code()).unwrap_or(1);
                let mut path = String::new();
                if code == 0 {
                    if let Some(t) = ler_texto(&res) {
                        path = t.lines().find(|l| !l.is_empty() && !l.starts_with("tipo=")).unwrap_or("").to_string();
                    }
                }
                let _ = std::fs::remove_file(&res);
                log!("ícone próprio: Finder escolher terminou ({code}){}", if path.is_empty() { "" } else { ", arquivo escolhido" });
                if !path.is_empty() && save_custom_icon(&name, &exe, &path) {
                    avisar_icone_mudou();
                }
                return;
            }
            log!("ícone próprio: Finder não abriu; janela do Windows");
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if let Ok(dlg) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) {
            let (imgs, icos) = (wz(&tr("Imagens")), wz(&tr("Ícones e programas")));
            let f = [COMDLG_FILTERSPEC { pszName: pc(&imgs), pszSpec: w!("*.png;*.ico;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.tif;*.tiff;*.heic;*.icns") }, COMDLG_FILTERSPEC { pszName: pc(&icos), pszSpec: w!("*.icns;*.ico;*.exe;*.dll") }];
            let _ = dlg.SetFileTypes(&f);
            let t = wz(&tr("Escolha o novo ícone de “%ls”").replace("%ls", &name));
            let _ = dlg.SetTitle(pc(&t));
            if let Ok(o) = dlg.GetOptions() {
                let _ = dlg.SetOptions(o | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST);
            }
            if dlg.Show(None).is_ok() {
                if let Ok(it) = dlg.GetResult() {
                    if let Ok(p) = it.GetDisplayName(SIGDN_FILESYSPATH) {
                        if save_custom_icon(&name, &exe, &from_w(p.as_wide())) {
                            avisar_icone_mudou();
                        }
                        CoTaskMemFree(Some(p.0 as *const c_void));
                    }
                }
            }
        }
        CoUninitialize();
    }
}
pub fn restore_icon(name: &str, exe: &str) {
    let dir = custom_icon_dir();
    if dir.is_empty() || shell::foto() {
        return;
    }
    let n = custom_keys(name, exe).iter().filter(|k| std::fs::remove_file(format!("{dir}{k}.png")).is_ok()).count();
    log!("ícone próprio: {name} volta ao original ({n} arquivo(s))");
    if n > 0 {
        avisar_icone_mudou();
    }
}
/// o ícone mudou: todo mundo relê
pub fn reload_icons() {
    ICONES_TENTADOS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    for a in list().iter_mut() {
        a.icon.clear();
        a.iw = 0;
        a.ih = 0;
        a.mac = false;
    }
    crate::dock::icons_changed();
    seletor::icons_changed();
    launchpad::icons_changed();
    crate::spotlight::icons_changed(); // o "Apps" do Tahoe/Golden Gate (#397)
    notificacoes::icons_changed();
}
fn pack_icon_for(a: &App) -> String {
    // PWA: the theme icon (or the user's) only by its own name; by the .exe they all became Google Chrome
    let web = app_da_web(&a.id, &a.exe);
    if web && nome_provisorio(a) {
        return String::new();
    }
    // ícone escolhido pelo usuário vem antes de tudo
    let own = custom_icon(if a.finder { "Finder" } else { &a.name }, if a.finder { "" } else if a.exe.is_empty() { &a.id } else { &a.exe });
    if !own.is_empty() {
        return own;
    }
    // "Usar Ícone do App": sem o ícone do tema, fica o do próprio programa (ensure_icon segue para o ícone do Windows)
    if !a.finder && uses_app_icon(&a.name, if a.exe.is_empty() { &a.id } else { &a.exe }) {
        return String::new();
    }
    static PACK: Global<(i32, Option<HashMap<String, String>>)> = Global::new((-1, None));
    let (loaded, pack) = PACK.get();
    let pack = pack.get_or_insert_with(HashMap::new);
    let tema = if liquid::leopard() {
        3
    } else if liquid::golden() {
        2
    } else if liquid::on() {
        1
    } else {
        0
    };
    if *loaded != tema {
        *loaded = tema;
        pack.clear();
        let dir = shell::dir();
        let root = dir[..dir.rfind('\\').unwrap_or(dir.len())].to_string() + "\\icones";
        // Leopard: icones\leopard ANTES do extra; Golden Gate usa goldengate antes do Tahoe
        let subs = [if tema == 3 { "\\leopard" } else { "" }, "\\extra", if tema == 2 { "\\goldengate" } else { "" }, if tema == 1 || tema == 2 { "\\tahoe" } else { "" }, "\\sequoia"];
        for sub in subs.iter().filter(|s| !s.is_empty()) {
            let mut d = root.clone() + sub;
            let custom = shell::setting("icones", "");
            if !custom.is_empty() && *sub == "\\sequoia" {
                d = custom;
            }
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.to_lowercase().ends_with(".png") {
                    pack.entry(norm(&n[..n.len() - 4])).or_insert(format!("{d}\\{n}")); // o primeiro vence
                }
            }
            // PR #333: no Golden Gate, o app Apple Music do Windows também usa o ícone do Música do macOS
            if *sub == "\\goldengate" {
                let music = format!("{d}\\Music.png");
                if std::path::Path::new(&music).is_file() {
                    pack.entry("applemusic".to_string()).or_insert(music);
                }
            }
        }
    }
    if pack.is_empty() {
        return String::new();
    }
    if a.finder {
        return pack.get("finder").cloned().unwrap_or_default();
    }
    const ALIAS: &[(&str, &str)] = &[
        ("msedge", "edge"), ("code", "vscode"), ("winword", "word"), ("powerpnt", "powerpoint"), ("chrome", "googlechrome"), ("notepad", "textedit"), ("mspaint", "paint"), ("calculatorapp", "calculator"),
        ("calculadora", "calculator"), ("windowsterminal", "terminal"), ("wt", "terminal"), ("taskmgr", "activitymonitor"), ("monitoratividade", "activitymonitor"), ("monitordeatividade", "activitymonitor"),
        ("notas", "notes"), ("sequoiacalculator", "calculator"), ("sequoiaterminal", "terminal"), ("sequoiaactivitymonitor", "activitymonitor"), ("sequoianotes", "notes"), ("sequoiasettings", "settings"),
        ("systemsettings", "settings"), ("ajustes", "settings"), ("ajustesdosistema", "settings"), ("mbam", "malwarebytes"), ("steamwebhelper", "steam"), ("ms-teams", "teams"), ("olk", "outlook"),
        ("sublime_text", "sublimetext"),
        ("quicktime", "quicktimeplayer"),
    ];
    let mut exe_base = base_name(&a.exe).to_string();
    if exe_base.len() > 4 {
        exe_base.truncate(exe_base.len() - 4);
    }
    // issue #84: navegadores feitos sobre o Chromium (Helium, Chromium, Ungoogled...) também se chamam chrome.exe e
    // ganhavam o ícone do Google Chrome. O chrome.exe só vale como Chrome dentro de uma pasta do Google.
    if web || (norm(&exe_base) == "chrome" && !lower(&a.exe).contains("\\google\\")) {
        exe_base.clear();
    }
    // PR #277: os nossos apps (WacOS<App>.exe) têm o nome na língua do WacOS ("Danh bạ", "Lembretes"), que não é o nome
    // do arquivo do ícone; sem o "WacOS" o nome do .exe é o nome em inglês (WacOSContacts -> Contacts.png)
    let nossa = norm(&exe_base).strip_prefix("wacos").map(|s| s.to_string()).unwrap_or_default();
    for k in [norm(&a.name), norm(&exe_base), nossa] {
        if k.is_empty() {
            continue;
        }
        if let Some(p) = pack.get(&k) {
            return p.clone();
        }
        if let Some((_, al)) = ALIAS.iter().find(|x| x.0 == k) {
            if let Some(p) = pack.get(*al) {
                return p.clone();
            }
        }
    }
    String::new()
}
/// ícone do pacote do Mac pelo nome (ou pelo .exe)
pub fn pack_icon_by_name(name: &str, exe: &str) -> String {
    pack_icon_for(&App { name: name.into(), exe: exe.into(), ..Default::default() })
}
/// Resolução extra só para a escolha do usuário; os fallbacks antigos do tema continuam iguais.
pub(crate) fn launcher_icon_path(name: &str, legacy_exe: &str, icon_exe: &str) -> String {
    if !icon_exe.is_empty() && icon_exe != legacy_exe {
        let own = custom_icon(name, icon_exe);
        if !own.is_empty() {
            return own;
        }
    }
    pack_icon_by_name(name, legacy_exe)
}
/// os ícones sendo lidos numa thread e os que já foram tentados (por id|px): sem achar nada, não tenta de novo a
/// cada quadro até os ícones serem recarregados
static ICONES_LENDO: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static ICONES_TENTADOS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// Um ícone pode ser invalidado quando uma janela abre (por exemplo, o Windows só publica o ícone correto depois da
/// criação da janela). Permite que ensure_icon tente novamente para os tamanhos já consultados.
fn invalidar_tentativas_icone(id: &str) {
    let prefixo = format!("{id}|");
    ICONES_TENTADOS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|k| !k.starts_with(&prefixo));
    ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| !x.0.starts_with(&prefixo));
}
/// tira da lista os apps que não passam em `fica`. O ícone lido sai junto com a entrada: esquece também as tentativas,
/// senão o app reaberto ficava sem ícone no Dock até reiniciar o WacOS
fn reter_apps(lista: &mut Vec<App>, fica: impl Fn(&App) -> bool) {
    lista.retain(|a| {
        let ok = fica(a);
        if !ok {
            invalidar_tentativas_icone(&a.id);
        }
        ok
    });
}
#[test]
fn app_fechado_e_reaberto_le_o_icone_de_novo() {
    let app = |id: &str, pinned: bool| App { id: id.into(), pinned, ..Default::default() };
    ICONES_TENTADOS.lock().unwrap().extend(["t-fechado|256".to_string(), "t-fixo|256".to_string()]);
    let mut lista = vec![app("t-fixo", true), app("t-fechado", false)];
    reter_apps(&mut lista, |a| a.pinned);
    let tentados = ICONES_TENTADOS.lock().unwrap();
    assert_eq!(lista.len(), 1);
    assert!(!tentados.contains(&"t-fechado|256".to_string()), "a entrada nova ficaria sem ícone");
    assert!(tentados.contains(&"t-fixo|256".to_string()));
}
/// issue #1089: as leituras que falharam (id|px, tentativas, quando pode tentar de novo). Antes a primeira falha ia
/// direto para ICONES_TENTADOS e o ícone ficava vazio a sessão inteira (o Weixin fixo e apps abertos no login, com o
/// disco ocupado logo depois da atualização). Agora tenta de novo com espera crescente e só desiste depois de
/// ICONES_MAX_TENTATIVAS
static ICONES_FALHAS: std::sync::Mutex<Vec<(String, u32, u32)>> = std::sync::Mutex::new(Vec::new());
const ICONES_MAX_TENTATIVAS: u32 = 6;
const ICONES_COOLDOWN_LONGO_MS: u32 = 60_000;
/// uma leitura do ícone `chave` não achou nada: agenda outra (1,5 s, 3 s, 6 s...) e, na hora, faz o Dock e os outros
/// pedirem o ícone de novo; depois de ICONES_MAX_TENTATIVAS mantém espera longa sem bloquear a sessão inteira
fn icone_falhou(chave: String, id: String) {
    let agora = unsafe { GetTickCount() };
    let mut f = ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner());
    let n = match f.iter_mut().find(|x| x.0 == chave) {
        Some(x) => {
            x.1 = x.1.saturating_add(1);
            x.1
        }
        None => {
            f.push((chave.clone(), 1, 0));
            1
        }
    };
    if n >= ICONES_MAX_TENTATIVAS {
        if let Some(x) = f.iter_mut().find(|x| x.0 == chave) {
            x.2 = agora.wrapping_add(ICONES_COOLDOWN_LONGO_MS);
        }
        return;
    }
    let espera = 1500u32 << (n - 1).min(5);
    if let Some(x) = f.iter_mut().find(|x| x.0 == chave) {
        x.2 = agora.wrapping_add(espera);
    }
    drop(f);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(espera as u64 + 50));
        shell::na_interface(Box::new(move || {
            crate::dock::icone_chegou(&id); // tira o vazio do cache e redesenha: o Dock chama ensure_icon de novo
            seletor::icons_changed();
            launchpad::icons_changed();
        }));
    });
}
/// a leitura de `chave` falhou há pouco e ainda está esperando a próxima tentativa
fn icone_esperando(chave: &str) -> bool {
    let agora = unsafe { GetTickCount() };
    ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|x| x.0 == chave && (x.2.wrapping_sub(agora) as i32) > 0)
}
/// O ícone do app com pelo menos `px`. A leitura (PNG do pacote, recurso do .exe por LoadLibraryEx/SHDefExtractIcon,
/// IShellItemImageFactory, a propriedade da janela) roda numa thread: com o disco do app ocupado ela levava segundos e
/// segurava a thread da interface (18/12: 2 s numa abertura, com uma cópia grande no F:). Enquanto isso fica o ícone
/// de antes (ou o quadrado vazio); quando o novo chega, o Dock, o Launchpad, o Alt+Tab e o resto se redesenham
pub fn ensure_icon(a: &mut App, px: i32) {
    if !a.icon.is_empty() && (a.mac || a.iw.max(a.ih) as i32 >= px) {
        return;
    }
    if shell::foto() {
        ensure_icon_agora(a, px); // a foto é desenhada de uma vez, sem esperar
        return;
    }
    // o ícone do tema (PNG do pacote, na pasta do WacOS) na hora, como antes: é rápido e é o dos apps do próprio
    // WacOS (o Ajustes do Sistema ficava vazio no Dock, 19/12)
    if !chrome_browser(&a.id, &a.exe) || !custom_icon(&a.name, &a.exe).is_empty() {
        let png = pack_icon_for(a);
        if !png.is_empty() {
            if let Some(mut i) = ui::load_png(&png) {
                if is_custom_icon_path(&png) {
                    ui::normalize_mac_icon(&mut i);
                }
                (a.iw, a.ih, a.icon, a.mac) = (i.w, i.h, i.px, true);
                return;
            }
        }
    }
    // os tamanhos em degraus (32, 64, 128, 256, 512): ampliando, o Dock pedia um tamanho novo a cada quadro, cada um
    // com a sua leitura e a sua troca de bitmap (o ícone piscava)
    let px = (px.max(32) as u32).next_power_of_two().min(512) as i32;
    if !a.icon.is_empty() && a.iw.max(a.ih) as i32 >= px {
        return;
    }
    let chave = format!("{}|{px}", a.id);
    if ICONES_TENTADOS.lock().unwrap_or_else(|e| e.into_inner()).contains(&chave) || icone_esperando(&chave) {
        return;
    }
    ler_icone(a, px, chave, false);
}
/// Lê o ícone numa thread. Com `trocar`, o novo substitui o atual mesmo sem ser maior (uma janela nova pode trazer outro
/// ícone); até ele chegar o atual continua na tela, e se a leitura não achar nada ele fica
fn ler_icone(a: &App, px: i32, chave: String, trocar: bool) {
    {
        let mut l = ICONES_LENDO.lock().unwrap_or_else(|e| e.into_inner());
        if l.contains(&chave) {
            return;
        }
        l.push(chave.clone());
    }
    let mut copia = a.clone();
    if trocar {
        copia.icon.clear();
        copia.mac = false;
    }
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        ensure_icon_agora(&mut copia, px);
        shell::na_interface(Box::new(move || {
            ICONES_LENDO.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| *k != chave);
            if trocar && copia.icon.is_empty() {
                return; // não achou outro: o atual fica
            }
            if copia.icon.is_empty() {
                // a thread não achou: tenta uma vez aqui, como antes (alguns ícones só saem na thread da interface:
                // a propriedade da janela, o ícone do app da Store)
                let mut achou = false;
                if let Some(x) = list().iter_mut().find(|x| x.id == copia.id && x.icon.is_empty()) {
                    ensure_icon_agora(x, px);
                    if !x.icon.is_empty() {
                        achou = true;
                        let id = x.id.clone();
                        crate::dock::icone_chegou(&id);
                        seletor::icons_changed();
                        launchpad::icons_changed();
                        notificacoes::icons_changed();
                    } else {
                        log!("ícone: {} falhou ({px} px, launch={}, exe={})", x.id, x.launch, x.exe);
                    }
                } else if list().iter().any(|x| x.id == copia.id && !x.icon.is_empty()) {
                    achou = true; // outro caminho já leu
                }
                if achou {
                    ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| x.0 != chave);
                    ICONES_TENTADOS.lock().unwrap_or_else(|e| e.into_inner()).push(chave);
                } else {
                    icone_falhou(chave, copia.id.clone());
                }
                return;
            }
            ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| x.0 != chave);
            ICONES_TENTADOS.lock().unwrap_or_else(|e| e.into_inner()).push(chave);
            let mut mudou = false;
            for x in list().iter_mut().filter(|x| x.id == copia.id) {
                if trocar && x.icon == copia.icon {
                    continue;
                }
                if trocar || x.icon.is_empty() || copia.mac || copia.iw.max(copia.ih) > x.iw.max(x.ih) {
                    (x.iw, x.ih, x.icon, x.mac) = (copia.iw, copia.ih, copia.icon.clone(), copia.mac);
                    mudou = true;
                }
            }
            if mudou {
                crate::dock::icone_chegou(&copia.id);
                seletor::icons_changed();
                launchpad::icons_changed();
                notificacoes::icons_changed();
            }
        }));
    });
}
/// Ignora bitmaps vazios ou totalmente transparentes para que o fallback continue em vez de gravar um slot invisível.
fn icone_visivel(img: &ui::Img) -> bool {
    let Some(expected) = (img.w as usize).checked_mul(img.h as usize).and_then(|p| p.checked_mul(4)) else {
        return false;
    };
    expected > 0 && img.px.len() == expected && img.px.chunks_exact(4).any(|p| p[3] > 24)
}
fn ensure_icon_agora(a: &mut App, px: i32) {
    if chrome_browser(&a.id, &a.exe) && custom_icon(&a.name, &a.exe).is_empty() {
        // PR #355: o ícone do perfil do Chrome (com a foto ou a letra da pessoa)
        let icon = chrome_profile_icon(a);
        if !icon.is_empty() {
            if let Some(mut i) = ui::load_png(&icon).or_else(|| ui::shell_image(&icon, px, false)) {
                ui::trim_to_square(&mut i);
                (a.iw, a.ih, a.icon, a.mac) = (i.w, i.h, i.px, false);
                return;
            }
        }
    }
    let png = pack_icon_for(a);
    if !png.is_empty() {
        if let Some(mut i) = ui::load_png(&png) {
            if is_custom_icon_path(&png) {
                ui::normalize_mac_icon(&mut i);
            }
            (a.iw, a.ih, a.icon, a.mac) = (i.w, i.h, i.px, true);
            return;
        }
    }
    if a.finder {
        return;
    }
    // PR #498 (shawn89890916): alguns apps publicam na janela o recurso exato que representa o grupo na barra de tarefas
    for w in &a.wins {
        let res = window_property(w.hwnd, &PKEY_AppUserModel_RelaunchIconResource);
        if let Some(mut i) = icone_do_recurso(&res, px).filter(icone_visivel) {
            ui::trim_to_square(&mut i);
            (a.iw, a.ih, a.icon) = (i.w, i.h, i.px);
            return;
        }
    }
    if let Some(mut i) = iphone_mirror_window_icon(a).filter(icone_visivel) {
        ui::trim_to_square(&mut i);
        (a.iw, a.ih, a.icon, a.mac) = (i.w, i.h, i.px, false);
        return;
    }
    let aumid_af = a.id.strip_prefix("aumid:").filter(|x| !x.is_empty()).map(|x| format!("shell:AppsFolder\\{x}"));
    let img = ui::shell_image(&a.launch, px, true)
        .filter(icone_visivel)
        .or_else(|| ui::shell_image(&a.launch, px, false).filter(icone_visivel))
        .or_else(|| {
            // issue #1271: atalho quebrado ou incompleto com id "aumid:" tenta shell:AppsFolder\<aumid>
            let af = aumid_af.as_deref().filter(|af| !a.launch.eq_ignore_ascii_case(af))?;
            ui::shell_image(af, px, true).filter(icone_visivel).or_else(|| ui::shell_image(af, px, false).filter(icone_visivel))
        })
        .or_else(|| if app_da_web(&a.id, &a.exe) { a.wins.iter().find_map(|w| crate::espacos::icon_px(w.hwnd).filter(icone_visivel)) } else { None })
        .or_else(|| {
            if a.exe.is_empty() {
                None
            } else {
                ui::shell_image(&a.exe, px, true)
                    .filter(icone_visivel)
                    .or_else(|| ui::shell_image(&a.exe, px, false).filter(icone_visivel))
            }
        })
        .or_else(|| a.wins.iter().find_map(|w| crate::espacos::icon_px(w.hwnd).filter(icone_visivel)));
    if let Some(mut i) = img {
        ui::trim_to_square(&mut i);
        if icone_visivel(&i) {
            (a.iw, a.ih, a.icon) = (i.w, i.h, i.px);
        }
    }
}
fn is_iphone_mirror(exe: &str, windows: &[AppWin]) -> bool {
    base_name(exe).eq_ignore_ascii_case("pythonw.exe")
        && !windows.is_empty()
        && windows.iter().all(|w| matches!(w.title.as_str(), "iPhone Mirror" | "iPhone Mirroring"))
}

fn iphone_mirror_window_icon(a: &App) -> Option<ui::Img> {
    if !is_iphone_mirror(&a.exe, &a.wins) {
        return None;
    }
    a.wins.iter().find_map(|w| unsafe {
        for size in [ICON_BIG, ICON_SMALL] {
            let mut result = 0;
            if SendMessageTimeoutW(w.hwnd, WM_GETICON, WPARAM(size as usize), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 50, Some(&mut result)).0 == 0 {
                return None;
            }
            if result != 0 {
                return image_from_hicon(HICON(result as *mut _));
            }
        }
        None
    })
}

unsafe fn image_from_hicon(icon: HICON) -> Option<ui::Img> {
    let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
    let bmp = wic.CreateBitmapFromHICON(icon).ok()?;
    let cv = wic.CreateFormatConverter().ok()?;
    cv.Initialize(&bmp, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
    let (mut w, mut h) = (0u32, 0u32);
    cv.GetSize(&mut w, &mut h).ok()?;
    let mut px = vec![0u8; (w * h * 4) as usize];
    cv.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
    Some(ui::Img { w, h, px })
}

/// PR #498: "caminho,índice" (RelaunchIconResource) -> pixels BGRA pré-multiplicados. Caminho de rede fica de fora
/// (ler um ícone de um compartilhamento lento travaria o Dock)
fn icone_do_recurso(res: &str, px: i32) -> Option<ui::Img> {
    let res = res.trim();
    if res.is_empty() {
        return None;
    }
    let (caminho, indice) = match res.rsplit_once(',') {
        Some((c, i)) if i.trim().parse::<i32>().is_ok() => (c.trim().trim_matches('"'), i.trim().parse::<i32>().unwrap_or(0)),
        _ => (res.trim_matches('"'), 0),
    };
    unsafe {
        let mut exp = vec![0u16; 1024];
        let n = comum::windows::Win32::System::Environment::ExpandEnvironmentStringsW(pc(&wz(caminho)), Some(&mut exp)) as usize;
        if n == 0 || n > exp.len() {
            return None;
        }
        let p = String::from_utf16_lossy(&exp[..n - 1]);
        let b = p.as_bytes();
        if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
            return None;
        }
        let raiz = format!("{}:\\", b[0] as char);
        if comum::windows::Win32::Storage::FileSystem::GetDriveTypeW(pc(&wz(&raiz))) == 4 {
            return None; // DRIVE_REMOTE
        }
        let mut ic = HICON::default();
        if SHDefExtractIconW(pc(&wz(&p)), indice, 0, Some(&mut ic), None, (px as u32) & 0xFFFF).is_err() || ic.is_invalid() {
            return None;
        }
        let r = image_from_hicon(ic);
        let _ = DestroyIcon(ic);
        r
    }
}
// ---- abrir
const NO_OCCLUSION: &str = "--disable-features=CalculateNativeWinOcclusion";
fn is_chromium(exe: &str) -> bool {
    let b = base_name(exe).to_lowercase();
    if ["chrome.exe", "msedge.exe", "brave.exe", "vivaldi.exe", "opera.exe", "arc.exe", "thorium.exe"].contains(&b.as_str()) {
        return true;
    }
    let dir = &exe[..exe.rfind('\\').unwrap_or(0)];
    std::path::Path::new(&format!("{dir}\\chrome_100_percent.pak")).exists() || std::path::Path::new(&format!("{dir}\\resources\\app.asar")).exists()
}
/// "{GUID-de-pasta-conhecida}\resto\app.exe" -> caminho real
fn expand_known_folder(p: &str) -> String {
    if p.len() < 40 || !p.starts_with('{') {
        return p.into();
    }
    let Some(close) = p.find('}') else { return p.into() };
    let gw = wz(&p[..=close]);
    unsafe {
        let Ok(g) = CLSIDFromString(pc(&gw)) else { return p.into() };
        let base = crate::menubar::known_folder(&g);
        if base.is_empty() {
            return p.into();
        }
        base + &p[close + 1..]
    }
}
/// app empacotado ("shell:AppsFolder\<AUMID com !>") pelo ativador do Windows, numa thread
pub fn activate_packaged(target: &str, args: &str) -> bool {
    activate_packaged_inner(target, args, true)
}

pub(crate) fn activate_packaged_retry(target: &str) -> bool {
    activate_packaged_inner(target, "", false)
}

// O item instalado pelo navegador guarda o perfil e o identificador do site.
// Deixe o Windows executar esse item com os parâmetros originais (#673).
/// a janela "Quem está usando o Chrome?" (e a do Edge, Brave…) se identifica como "Chrome.UserData.SystemProfile", que
/// não é um app instalado: guardado no Dock, o ícone não abria mais (ShellExecuteW: 2). Vale o ID do navegador
fn sem_perfil_de_sistema(id: &str) -> &str {
    const PERFIL: &str = ".userdata.systemprofile";
    match id.len().checked_sub(PERFIL.len()) {
        Some(n) if id.as_bytes()[n..].eq_ignore_ascii_case(PERFIL.as_bytes()) => &id[..n],
        _ => id,
    }
}

fn browser_app_target(id: &str, exe: &str) -> bool {
    let id = lower(id);
    id.contains("._crx_") || id.contains("._app_") || (matches!(lower(base_name(exe)).as_str(), "msedge.exe" | "msedge_proxy.exe") && id.contains('!') && !id.contains("microsoftedge"))
}

fn edge_app_shortcut(exe: &str, args: &str) -> bool {
    let name = base_name(exe);
    name.eq_ignore_ascii_case("msedge_proxy.exe") || (name.eq_ignore_ascii_case("msedge.exe") && args.contains("--app-id="))
}

fn retry_apps_folder(activated: bool, explorer_pending: bool, args: &str) -> bool {
    !activated && !explorer_pending && args.is_empty()
}

fn open_apps_folder_item(id: &str) {
    let target = wz(&format!("shell:AppsFolder\\{id}"));
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHParseDisplayName(pc(&target), None, &mut pidl, 0, None).is_err() {
            log!("AppsFolder: item não encontrado: {id}");
            return;
        }
        let mut se = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_IDLIST | SEE_MASK_NOASYNC,
            lpIDList: pidl as *mut c_void,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if let Err(e) = ShellExecuteExW(&mut se) {
            log!("AppsFolder: falha ao abrir {id} (0x{:08X})", e.code().0 as u32);
        }
        CoTaskMemFree(Some(pidl as *const c_void));
    }
}

fn activate_packaged_inner(target: &str, args: &str, allow_explorer: bool) -> bool {
    let Some(id) = target.strip_prefix("shell:AppsFolder\\") else { return false };
    if !id.contains('!') || id.contains(['\\', '/']) {
        return false;
    }
    let done = Arc::new(AtomicBool::new(false));
    let retry = allow_explorer && args.is_empty() && mesa::standalone();
    if retry {
        let (id, done) = (id.to_string(), done.clone());
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(2500));
            if !done.load(Ordering::Relaxed) && mesa::standalone() {
                shell::na_interface(Box::new(move || mesa::need_explorer(&id)));
            }
        });
    }
    let (id, args) = (id.to_string(), args.to_string());
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let t0 = GetTickCount();
        let r = CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER).and_then(|am| {
            let (iw, aw) = (wz(&id), wz(&args));
            am.ActivateApplication(pc(&iw), if args.is_empty() { PCWSTR::null() } else { pc(&aw) }, AO_NONE)
        });
        done.store(true, Ordering::Relaxed);
        match r {
            Ok(pid) => log!("app empacotado aberto em {} ms (pid {pid}): {id}", GetTickCount() - t0),
            Err(ref e) => log!("app empacotado não abriu pelo ativador (0x{:08X}, {} ms): {id}", e.code().0 as u32, GetTickCount() - t0),
        }
        if r.is_err() && retry {
            shell::na_interface(Box::new(move || mesa::need_explorer(&id)));
        } else if retry_apps_folder(r.is_ok(), retry, &args) {
            open_apps_folder_item(&id);
        }
        if ci.is_ok() {
            CoUninitialize();
        }
    });
    true
}
/// abre um item da pasta Aplicativos (Spotlight, Launchpad) numa thread, como o clique no Dock. O ShellExecute só volta
/// depois de o processo ser criado (o antivírus confere o .exe antes): na thread da interface, tudo parava por ~1 s
pub fn abrir_item(target: &str, admin: bool) {
    if shell::foto() || (!admin && shell::open_calculator(target)) {
        return;
    }
    // a lista de apps é da thread da interface: o .exe é procurado aqui
    let hint = list().iter().find(|a| a.launch == target && !a.exe.is_empty()).map(|a| a.exe.clone()).unwrap_or_default();
    let target = target.to_string();
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if admin || !(launch_no_occlusion(&target, "", &hint) || activate_packaged(&target, "")) {
            abrir_pelo_pidl(&target, admin);
        }
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
unsafe fn abrir_pelo_pidl(target: &str, admin: bool) {
    let tw = wz(target);
    let mut pidl = std::ptr::null_mut();
    if SHParseDisplayName(pc(&tw), None, &mut pidl, 0, None).is_err() {
        log!("abrir: {target} não achado na pasta Aplicativos");
        return;
    }
    let pasta = wz(&shell::pasta_do_app(target)); // jogos que só abrem a partir da pasta deles (issue #38)
    let mut se = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_IDLIST | SEE_MASK_NOASYNC, // a thread acaba logo depois
        lpIDList: pidl as *mut c_void,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if admin {
        se.lpVerb = w!("runas");
    }
    if pasta.len() > 1 {
        se.lpDirectory = pc(&pasta);
    }
    if let Err(e) = ShellExecuteExW(&mut se) {
        log!("abrir: não abriu {target} (0x{:08X})", e.code().0 as u32);
    }
    CoTaskMemFree(Some(pidl as *const c_void));
}
/// apps Chromium/Electron: abre sem a "oclusão" (a miniatura do Mission Control fica viva)
pub fn launch_no_occlusion(target: &str, args: &str, exe_hint: &str) -> bool {
    if shell::setting("chromium_sem_oclusao", "1") != "1" {
        return false;
    }
    let (mut exe, mut cmd_args, mut dir) = (String::new(), String::new(), String::new());
    let mut t = target.to_string();
    let hint = exe_hint.to_string();
    unsafe {
        if let Some(id) = target.strip_prefix("shell:AppsFolder\\") {
            if browser_app_target(id, &hint) {
                return false;
            }
            if id.contains('!') {
                if hint.is_empty() || !is_chromium(&hint) {
                    return false;
                }
                let Ok(am) = CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) else { return false };
                let all = wz(&(NO_OCCLUSION.to_string() + if args.is_empty() { "" } else { " " } + args));
                let iw = wz(id);
                let ok = am.ActivateApplication(pc(&iw), pc(&all), AO_NONE).is_ok();
                if ok {
                    log!("abrindo sem oclusão (miniatura viva no Mission Control): {id}");
                }
                return ok;
            }
            t = expand_known_folder(id);
            if !t.contains('\\') {
                let tw = wz(target);
                if let Ok(si) = SHCreateItemFromParsingName::<_, _, IShellItem2>(pc(&tw), None) {
                    if let Ok(p) = si.GetString(&PKEY_Link_TargetParsingPath) {
                        exe = from_w(p.as_wide());
                        CoTaskMemFree(Some(p.0 as *const c_void));
                    }
                    if let Ok(a) = si.GetString(&PKEY_Link_Arguments) {
                        cmd_args = from_w(a.as_wide());
                        CoTaskMemFree(Some(a.0 as *const c_void));
                    }
                }
            }
        }
        let low = t.to_lowercase();
        if low.ends_with(".lnk") {
            if let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) {
                let tw = wz(&t);
                if sl.cast::<IPersistFile>().and_then(|pf| pf.Load(pc(&tw), STGM_READ)).is_ok() {
                    let (mut p, mut a, mut w_) = ([0u16; 260], [0u16; 1024], [0u16; 260]);
                    let _ = sl.GetPath(&mut p, std::ptr::null_mut(), 0);
                    let _ = sl.GetArguments(&mut a);
                    let _ = sl.GetWorkingDirectory(&mut w_);
                    exe = from_w(&p);
                    cmd_args = from_w(&a);
                    dir = from_w(&w_);
                }
            }
        } else if low.ends_with(".exe") {
            exe = t.clone();
        } else if exe.is_empty() && !hint.is_empty() && !is_shared_browser_exe(&lower(&hint)) {
            // O exe sozinho abriria o perfil padrão no lugar de um perfil ou app da Web.
            exe = hint;
        }
    }
    if edge_app_shortcut(&exe, &cmd_args) || exe.is_empty() || !std::path::Path::new(&exe).exists() {
        return false;
    }
    let mut base = base_name(&exe).to_lowercase();
    if base != "update.exe" && !is_chromium(&exe) {
        // lançador do Squirrel (Discord, Slack...): o app de verdade está em app-x.y.z\ ao lado do Update.exe
        let dir2 = exe[..exe.rfind('\\').unwrap_or(0)].to_string();
        let file = base_name(&exe).to_string();
        let electron = std::fs::read_dir(&dir2).map(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().to_lowercase().starts_with("app-") && is_chromium(&format!("{dir2}\\{}\\{file}", e.file_name().to_string_lossy())))).unwrap_or(false);
        if electron && std::path::Path::new(&format!("{dir2}\\Update.exe")).exists() {
            cmd_args = format!("--processStart {file}");
            exe = format!("{dir2}\\Update.exe");
            base = "update.exe".into();
        }
    }
    let mut all = if base == "update.exe" && cmd_args.contains("--processStart") {
        format!("{cmd_args} --process-start-args \"{NO_OCCLUSION}\"")
    } else {
        if !is_chromium(&exe) {
            return false;
        }
        cmd_args.clone() + if cmd_args.is_empty() { "" } else { " " } + NO_OCCLUSION
    };
    if !args.is_empty() {
        all += &format!(" {args}");
    }
    let (ew, aw, dw_) = (wz(&exe), wz(&all), wz(&dir));
    let r = unsafe { ShellExecuteW(None, w!("open"), pc(&ew), pc(&aw), if dir.is_empty() { PCWSTR::null() } else { pc(&dw_) }, SW_SHOWNORMAL) };
    if r.0 as isize <= 32 {
        return false;
    }
    log!("abrindo sem oclusão (miniatura viva no Mission Control): {exe} {all}");
    true
}
/// app da Loja guardado pelo caminho do .exe dentro de WindowsApps: o AUMID pelo nome da pasta e o AppxManifest
pub(crate) fn packaged_aumid(path: &str) -> String {
    let low = path.to_lowercase();
    let Some(w_) = low.find("\\windowsapps\\") else { return String::new() };
    let f0 = w_ + 13;
    let Some(f1) = path[f0..].find('\\').map(|x| x + f0) else { return String::new() };
    let folder = &path[f0..f1];
    let (Some(u), Some(pubi)) = (folder.find('_'), folder.rfind("__")) else { return String::new() };
    if pubi <= u {
        return String::new();
    }
    let pfn = format!("{}_{}", &folder[..u], &folder[pubi + 2..]);
    let want = base_name(path).to_lowercase();
    let mut app_id = String::new();
    // a pasta gravada pode ser de uma versão que a atualização do app já apagou (Claude 8.x no Dock com o 18.x
    // instalado): o manifesto vem então da pasta instalada agora. Sem manifesto, nada de chutar "App": o id errado não
    // abre (0x80270254) e o Dock nem chegava a tentar o destino gravado, que estava certo
    let manifesto = std::fs::read(format!("{}\\AppxManifest.xml", &path[..f1]))
        .ok()
        .or_else(|| ui::pasta_do_pacote(&pfn).and_then(|d| std::fs::read(format!("{d}\\AppxManifest.xml")).ok()));
    let Some(x) = manifesto else { return String::new() };
    {
        if x.len() <= 16 * 1024 * 1024 {
            let x = String::from_utf8_lossy(&x).into_owned();
            let lx = x.to_lowercase();
            let mut at = 0;
            while let Some(p) = lx[at..].find("<application ") {
                let a0 = at + p;
                let end = lx[a0..].find('>').map(|e| a0 + e).unwrap_or(lx.len());
                let tag = &lx[a0..end];
                if let Some(i) = tag.find(" id=\"") {
                    let s0 = a0 + i + 5;
                    let id = &x[s0..s0 + x[s0..].find('"').unwrap_or(0)];
                    if app_id.is_empty() || tag.contains(&want) {
                        app_id = id.into();
                    }
                    if tag.contains(&want) {
                        break;
                    }
                }
                at = a0 + 1;
            }
        }
    }
    if app_id.is_empty() {
        app_id = "App".into();
    }
    format!("{pfn}!{app_id}")
}
/// o nome com a versão trocada por '#': "app-1.0.9268" -> "app-#"
fn ver_key(name: &str) -> String {
    let c: Vec<char> = name.chars().collect();
    let mut r = String::new();
    let mut i = 0;
    while i < c.len() {
        if c[i].is_ascii_digit() {
            let (mut j, mut dot) = (i, false);
            while j < c.len() && (c[j].is_ascii_digit() || (c[j] == '.' && j + 1 < c.len() && c[j + 1].is_ascii_digit())) {
                dot |= c[j] == '.';
                j += 1;
            }
            if dot {
                r.push('#');
            } else {
                r.extend(&c[i..j]);
            }
            i = j;
            continue;
        }
        r.extend(c[i].to_lowercase());
        i += 1;
    }
    r
}
fn ver_nums(name: &str) -> Vec<u32> {
    name.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse::<u32>().unwrap_or(u32::MAX)).collect()
}
fn exists(p: &str) -> bool {
    std::path::Path::new(p).exists()
}
/// o mesmo caminho na versão mais nova instalada
fn newest_version(path: &str) -> String {
    if path.len() < 4 || path.as_bytes()[1] != b':' {
        return path.into();
    }
    let mut parts: Vec<String> = path.split('\\').map(String::from).collect();
    let mut prefix = parts[0].clone();
    for i in 1..parts.len().saturating_sub(1) {
        let comp = parts[i].clone();
        let key = ver_key(&comp);
        if key.contains('#') {
            let rest: String = parts[i + 1..].iter().map(|p| format!("\\{p}")).collect();
            let mut best = comp.clone();
            let mut best_v = if exists(&format!("{prefix}\\{comp}{rest}")) { ver_nums(&comp) } else { Vec::new() };
            if let Ok(rd) = std::fs::read_dir(&prefix) {
                for e in rd.flatten() {
                    if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        continue;
                    }
                    let n = e.file_name().to_string_lossy().into_owned();
                    if n.starts_with('.') || ver_key(&n) != key {
                        continue;
                    }
                    let v = ver_nums(&n);
                    if v > best_v && exists(&format!("{prefix}\\{n}{rest}")) {
                        best = n;
                        best_v = v;
                    }
                }
            }
            parts[i] = best;
        }
        prefix += &format!("\\{}", parts[i]);
    }
    let r = format!("{prefix}\\{}", parts.last().unwrap());
    // stub launcher (`...\Gemini\Gemini.exe` or `...\Discord\Discord.exe`) -> newest `app-*\<file>` if present
    if let Some(slash) = r.rfind('\\') {
        let dir = &r[..slash];
        let file = &r[slash + 1..];
        let mut best_sub = String::new();
        let mut best_v = Vec::new();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    continue;
                }
                let n = e.file_name().to_string_lossy().into_owned();
                if !n.to_lowercase().starts_with("app-") {
                    continue;
                }
                let cand = format!("{dir}\\{n}\\{file}");
                if exists(&cand) {
                    let v = ver_nums(&n);
                    if v > best_v {
                        best_v = v;
                        best_sub = cand;
                    }
                }
            }
        }
        if !best_sub.is_empty() {
            return best_sub;
        }
    }
    if exists(&r) {
        r
    } else {
        path.into()
    }
}
/// os nossos apps fixados apontam para o programa da pasta de onde o Shell roda, com o nome de agora
fn our_app(path: &str) -> String {
    let base = base_name(path).to_lowercase();
    let n = if base.starts_with("sequoia") {
        7
    } else if base.starts_with("wacos") {
        5
    } else {
        0
    };
    if n == 0 || base.len() < 5 || !base.ends_with(".exe") {
        return path.into();
    }
    let mine = format!("{}\\WacOS{}", shell::dir(), &base[n..]);
    if !exists(&mine) || lower(&mine) == lower(path) {
        return path.into();
    }
    mine
}
/// app da Loja: WindowsApps\Nome_versão_arquitetura__editor muda a cada atualização e a pasta antiga some; a
/// WindowsApps não deixa listar (o newest_version não acha a nova), então a pasta de agora vem do pacote instalado
fn windowsapps_atual(path: &str) -> String {
    let low = path.to_lowercase();
    let Some(w_) = low.find("\\windowsapps\\") else { return path.into() };
    if exists(path) {
        return path.into();
    }
    let f0 = w_ + 13;
    let Some(f1) = path[f0..].find('\\').map(|x| x + f0) else { return path.into() };
    let folder = &path[f0..f1];
    let (Some(u), Some(pubi)) = (folder.find('_'), folder.rfind("__")) else { return path.into() };
    if pubi <= u {
        return path.into();
    }
    let Some(dir) = ui::pasta_do_pacote(&format!("{}_{}", &folder[..u], &folder[pubi + 2..])) else { return path.into() };
    let novo = format!("{dir}{}", &path[f1..]);
    if exists(&novo) {
        novo
    } else {
        path.into()
    }
}
fn heal(a: &mut App) -> bool {
    if a.finder {
        return false;
    }
    let exe = if a.exe.is_empty() { String::new() } else { our_app(&newest_version(&windowsapps_atual(&a.exe))) };
    let launch_is_path = a.launch.len() > 4 && a.launch.as_bytes()[1] == b':' && a.launch.to_lowercase().ends_with(".exe");
    let launch = if launch_is_path { our_app(&newest_version(&windowsapps_atual(&a.launch))) } else { a.launch.clone() };
    if lower(&exe) == lower(&a.exe) && launch == a.launch {
        return false;
    }
    log!("dock: {} atualizou: {} -> {}", a.name, if launch_is_path { &a.launch } else { &a.exe }, if launch_is_path { &launch } else { &exe });
    if !a.id.is_empty() && a.id == lower(&a.exe) {
        a.id = lower(&exe);
    }
    a.exe = lower(&exe);
    a.launch = launch;
    true
}
/// abrir mexe com o disco e com o ativador: tudo numa thread com uma cópia do app (issue #32)
// A recuperação do Spotlight só devolve a frente a uma janela que já a recebeu
// durante a abertura. Uma janela apenas mostrada em segundo plano não é candidata.
static ABRINDO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ABRINDO_EV: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static FOCUS_SWITCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static ENTRADA_ABRIR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[derive(Clone, Copy)]
struct VigiaAbertura {
    timer: usize,
    h: HWND,
    entrada: u32,
    inicio: u64,
    switches: u64,
}
impl VigiaAbertura {
    fn vigente(self, agora: u64, entrada: Option<u32>, switches: u64) -> bool {
        self.switches == switches && agora - self.inicio <= 3000 && entrada == Some(self.entrada)
    }
}
thread_local! {
    static VIGIA: std::cell::Cell<Option<VigiaAbertura>> = const { std::cell::Cell::new(None) };
}

#[test]
fn tray_click_counts_only_new_windows() {
    assert!(!respondeu_ao_clique(&[1, 2], &[2, 1]));
    assert!(!respondeu_ao_clique(&[1, 2], &[1]));
    assert!(respondeu_ao_clique(&[1, 2], &[1, 2, 3]));
    assert!(respondeu_ao_clique(&[], &[7]));
}

#[test]
fn launch_retry_stops_after_input_switch_or_timeout() {
    let v = VigiaAbertura { timer: 1, h: HWND::default(), entrada: 99, inicio: 100, switches: 2 };
    assert!(v.vigente(3100, Some(99), 2));
    assert!(!v.vigente(200, Some(100), 2));
    assert!(!v.vigente(200, None, 2));
    assert!(!v.vigente(200, Some(99), 3));
    assert!(!v.vigente(3101, Some(99), 2));
}

fn ultima_entrada() -> Option<u32> {
    use comum::windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, ..Default::default() };
    unsafe { GetLastInputInfo(&mut info) }.as_bool().then_some(info.dwTime)
}

unsafe extern "system" fn vigia_abriu(_: HWND, _: u32, id: usize, _: u32) {
    let Some(vigia) = VIGIA.get() else { return };
    if id != vigia.timer {
        return;
    }
    let h = vigia.h;
    let fg = GetForegroundWindow();
    let vigente = vigia.vigente(GetTickCount64(), ultima_entrada(), FOCUS_SWITCHES.load(Ordering::SeqCst))
        && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool();
    if vigente && fg == h {
        return;
    }
    let _ = KillTimer(None, id);
    VIGIA.set(None);
    if vigente && shell::nossa(fg) && shell::class_name(fg).starts_with("ShellSpotlight") {
        let _ = SetForegroundWindow(h);
    }
}
unsafe extern "system" fn abriu_janela(_: comum::windows::Win32::UI::Accessibility::HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, evento: u32) {
    let switches = FOCUS_SWITCHES.load(Ordering::SeqCst);
    let inicio = ABRINDO.load(Ordering::SeqCst);
    if inicio == 0 || h.0.is_null() || (evento.wrapping_sub(inicio as u32) as i32) < 0 {
        return;
    }
    let entrada = ENTRADA_ABRIR.load(Ordering::Relaxed);
    if GetTickCount64() - inicio > 8000 || ultima_entrada() != Some(entrada) {
        let _ = ABRINDO.compare_exchange(inicio, 0, Ordering::Relaxed, Ordering::Relaxed);
        return;
    }
    if GetForegroundWindow() != h || GetAncestor(h, GA_ROOT) != h || !is_taskbar_window(h) {
        return;
    }
    if ABRINDO.compare_exchange(inicio, 0, Ordering::Relaxed, Ordering::Relaxed).is_err() {
        return;
    }
    let timer = SetTimer(None, 0, 100, Some(vigia_abriu));
    if timer != 0 {
        VIGIA.set(Some(VigiaAbertura { timer, h, entrada, inicio: GetTickCount64(), switches }));
    }
}
pub fn espera_abrir() {
    use comum::windows::Win32::UI::Accessibility::SetWinEventHook;
    if let Some(vigia) = VIGIA.take() {
        unsafe { let _ = KillTimer(None, vigia.timer); }
    }
    cancel_launch_focus();
    let Some(entrada) = ultima_entrada() else { return };
    ENTRADA_ABRIR.store(entrada, Ordering::Relaxed);
    ABRINDO.store(unsafe { GetTickCount64() }, Ordering::SeqCst);
    if ABRINDO_EV.load(Ordering::Relaxed) == 0 {
        let ev = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(abriu_janela), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio()) };
        ABRINDO_EV.store(ev.0 as isize, Ordering::Relaxed);
        // A janela em primeiro plano ainda pode estar oculta durante a animação de abertura.
        unsafe { SetWinEventHook(EVENT_OBJECT_UNCLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(abriu_janela), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio()) };
    }
}
/// Cancel the launch focus request when the user explicitly switches apps.
pub fn cancel_launch_focus() {
    ABRINDO.store(0, Ordering::SeqCst);
    FOCUS_SWITCHES.fetch_add(1, Ordering::SeqCst);
}

pub fn launch(a: &mut App, args: &str) {
    if shell::foto() {
        return;
    }
    espera_abrir();
    a.launched_at = crate::anim::now();
    a.aberto_em = unsafe { GetTickCount() };
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let (c, args) = (a.clone(), args.to_string());
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        launch_now(c, &args);
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
fn registered_chrome() -> Option<String> {
    use comum::windows::Win32::System::Registry::*;
    let key = wz(r"Software\Microsoft\Windows\CurrentVersion\App Paths\chrome.exe");
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let mut buf = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buf) as u32;
        if unsafe { RegGetValueW(hive, pc(&key), PCWSTR::null(), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) }.is_ok() {
            let path = from_w(&buf).trim_matches('"').to_string();
            if lower(&path).ends_with(CHROME_STABLE) && std::path::Path::new(&path).is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn chrome_profile_args(exe: &str, icon: &str, local: &str, args: &str) -> Option<String> {
    use std::path::{Component, Path};
    if !is_chrome_profile_icon(icon) || icon.contains(['"', '/', '\0']) {
        return None;
    }
    let path = Path::new(icon);
    if !path.is_absolute() || icon.split('\\').any(|s| matches!(s, "." | "..")) {
        return None;
    }
    let dir = path.parent()?;
    let Component::Normal(name) = dir.components().next_back()? else { return None };
    let profile = name.to_str()?;
    let root = dir.parent()?;
    if !dir.join("Preferences").is_file() || !root.join("Local State").is_file() {
        return None;
    }
    let default = Path::new(local).join(r"Google\Chrome\User Data");
    let mut flags = String::new();
    if !lower(exe).ends_with(CHROME_STABLE) || lower(root.to_str()?) != lower(default.to_str()?) {
        flags.push_str(&format!("--user-data-dir=\"{}\" ", root.display()));
    }
    flags.push_str(&format!("--profile-directory=\"{profile}\""));
    if !args.is_empty() {
        flags.push(' ');
        flags.push_str(args);
    }
    Some(flags)
}

fn chrome_launch(a: &App, local: &str, args: &str) -> Option<(String, String)> {
    if !chrome_browser(&a.id, &a.exe) {
        return None;
    }
    let shortcut = lower(&a.launch).ends_with(".lnk");
    if shortcut && exists(&a.launch) {
        return None;
    }
    let exe = if std::path::Path::new(&a.exe).is_file() {
        a.exe.clone()
    } else if lower(&a.exe).ends_with(CHROME_STABLE) {
        registered_chrome()?
    } else {
        return None;
    };
    let flags = if a.chrome_icon.is_empty() && (shortcut || exe != a.exe) && (a.id == "aumid:chrome" || a.id == lower(&a.exe)) {
        args.to_string()
    } else {
        chrome_profile_args(&exe, &a.chrome_icon, local, args)?
    };
    Some((exe, flags))
}

fn launch_now(mut a: App, args: &str) {
    if a.pinned {
        let (id0, launch0, exe0) = (a.id.clone(), a.launch.clone(), a.exe.clone());
        if heal(&mut a) {
            let (id, exe, launch) = (a.id.clone(), a.exe.clone(), a.launch.clone());
            shell::na_interface(Box::new(move || {
                if let Some(x) = list().iter_mut().find(|x| x.pinned && x.id == id0 && x.launch == launch0 && x.exe == exe0) {
                    x.id = id;
                    x.exe = exe;
                    x.launch = launch;
                    save();
                }
            }));
        }
    }
    if chrome_browser(&a.id, &a.exe) {
        let local = crate::menubar::known_folder(&FOLDERID_LocalAppData);
        if let Some((exe, flags)) = chrome_launch(&a, &local, args) {
            if launch_no_occlusion(&exe, &flags, &exe) || shell_open(&exe, Some(&flags)) {
                return;
            }
        }
    }
    for c in [&a.launch, &a.exe] {
        // o AUMID já guardado em launch vale mais que o deduzido do caminho do exe: depois de uma atualização da Loja a
        // pasta antiga some, o AppxManifest não abre e packaged_aumid cai no "!App" (0x80270254 no ativador)
        let aumid = match c.strip_prefix("shell:AppsFolder\\") {
            Some(id) if id.contains('!') => id.to_string(),
            _ => packaged_aumid(c),
        };
        if aumid.is_empty() {
            continue;
        }
        let target = format!("shell:AppsFolder\\{aumid}");
        if launch_no_occlusion(&target, args, if a.exe.is_empty() { c } else { &a.exe }) || activate_packaged(&target, args) {
            log!("dock: abrindo {} (pacote {aumid})", a.name);
            return;
        }
    }
    if shell::open_calculator(&format!("{}|{}|{}", a.id, a.launch, a.exe)) {
        return;
    }
    let flags;
    let mut previous = None;
    let local = if a.id.starts_with("aumid:yandex.userdata.") {
        crate::menubar::known_folder(&FOLDERID_LocalAppData)
    } else {
        String::new()
    };
    let args = match dock_target::resolve(&a, &local) {
        Some(dock_target::Repair::Target(target)) => {
            previous = Some(std::mem::replace(&mut a.launch, target));
            args
        }
        Some(dock_target::Repair::Profile(profile)) => {
            // O perfil fica no ID da janela, inclusive depois de fechar o navegador.
            a.launch = a.exe.clone();
            flags = dock_target::with_profile(&profile, args);
            &flags
        }
        None => args,
    };
    let accepted = || {
        if let Some(old) = &previous {
            if a.pinned {
                dock_target::save_target(&a, old, &a.launch);
            }
        }
    };
    if launch_no_occlusion(&a.launch, args, &a.exe) {
        accepted();
        return;
    }
    let lw = format!("{}|{}", a.launch, a.exe).to_lowercase();
    if lw.contains("immersivecontrolpanel") || lw.contains("systemsettings.exe") {
        shell::open_settings("");
        return;
    }
    if activate_packaged(&a.launch, args) {
        log!("dock: abrindo {}", a.name);
        return;
    }
    // fixado antes desta build pelo steamwebhelper.exe: abre a Steam de verdade
    let alvo = steam_de_helper(&a.launch).unwrap_or_else(|| a.launch.clone());
    // Discord (Kappo): jogos fixados pelo .exe abriam com a pasta do Shell como pasta atual e muitos não iniciam
    // (procuram os arquivos ao lado). Um .exe abre na pasta dele, como o atalho do Windows faz.
    let pasta = if alvo.to_lowercase().ends_with(".exe") && alvo.contains('\\') {
        alvo[..alvo.rfind('\\').unwrap_or(0)].to_string()
    } else {
        String::new()
    };
    let (lw2, aw, dw) = (wz(&alvo), wz(args), wz(&pasta));
    let result = unsafe {
        ShellExecuteW(None, w!("open"), pc(&lw2), if args.is_empty() { PCWSTR::null() } else { pc(&aw) }, if pasta.is_empty() { PCWSTR::null() } else { pc(&dw) }, SW_SHOWNORMAL)
    };
    if result.0 as isize > 32 {
        accepted();
        log!("dock: abrindo {}", a.name);
    } else {
        log!("dock: falha ao abrir {} (ShellExecuteW: {})", a.name, result.0 as isize);
    }
}
/// h (ou uma janela dela, como um diálogo) é a da frente
fn na_frente(h: HWND) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        !fg.0.is_null() && (fg == h || GetAncestor(fg, GA_ROOTOWNER) == h)
    }
}
/// Traz h para a frente. O SetForegroundWindow às vezes volta "certo" e a janela continua atrás (outra janela na
/// frente, por cima dela: clicar no ícone do Dock de um app aberto atrás do Finder não fazia nada, só ocultando tudo
/// antes). Agora confere: o truque do Alt, e se o Windows ainda recusar, a fila de entrada junto com a do app da
/// frente (o mesmo do alertas.rs). O que sobrar é anotado no registro.
fn force_foreground(h: HWND) {
    unsafe {
        if SetForegroundWindow(h).as_bool() && na_frente(h) {
            return;
        }
        shell::libera_frente();
        if SetForegroundWindow(h).as_bool() && na_frente(h) {
            return;
        }
        let fg = GetForegroundWindow();
        let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let parada = IsHungAppWindow(h).as_bool() || (!fg.0.is_null() && IsHungAppWindow(fg).as_bool());
        let junto = !parada && ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        let _ = SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        let _ = SetForegroundWindow(h);
        if junto {
            let _ = AttachThreadInput(me, ft, false);
        }
        if !na_frente(h) {
            let atual = GetForegroundWindow();
            let c = if atual.0.is_null() { "-".into() } else { shell::class_name(atual) };
            log!("frente: o Windows recusou trazer {} para a frente (continua: {c})", shell::class_name(h));
        }
    }
}
/// janela oculta pelo Ocultar (minimizada por baixo, mas não aparece no Dock)
pub fn is_hidden(h: HWND) -> bool {
    let k = h.0 as isize;
    let Some(&t) = s().hidden.get(&k) else { return false };
    unsafe {
        if GetTickCount().wrapping_sub(t) < 1500 {
            return true; // ainda minimizando
        }
        if !IsWindow(h).as_bool() || !IsIconic(h).as_bool() {
            s().hidden.remove(&k);
            return false;
        }
    }
    true
}
/// traz todas as janelas para frente (ou abre)
/// apps de conversa que "fecham" para a bandeja e aceitam várias instâncias: sem janela visível, o .exe de novo abre um
/// segundo app ("já conectado"); a janela que já existe volta pelo ícone da bandeja (tray::abrir_pelo_icone)
const SO_NA_BANDEJA: &[&str] = &["weixin.exe", "wechat.exe", "wechatappex.exe", "qq.exe", "tim.exe", "wxwork.exe", "dingtalk.exe", "feishu.exe", "lark.exe", "cloudmusic.exe"];
fn vive_na_bandeja(exe: &str) -> bool {
    let e = exe.trim_matches('"').to_lowercase();
    let nome = e.rsplit(['\\', '/']).next().unwrap_or(&e);
    SO_NA_BANDEJA.contains(&nome)
}
/// o app de conversa que está só na bandeja volta pelo ícone dela. false = não é um deles ou não está aberto
pub fn abrir_da_bandeja(exe: &str) -> bool {
    if !vive_na_bandeja(exe) {
        return false;
    }
    crate::memoria::acordar_exe(exe, "volta da bandeja");
    crate::tray::abrir_pelo_icone(exe)
}
#[cfg(test)]
#[test]
fn only_chat_apps_come_back_from_the_tray() {
    for exe in ["D:\\QQ\\QQ.exe", "d:\\weixin\\weixin.exe", "\"C:/Program Files/Tencent/WXWork/WXWork.exe\"", "qq.exe"] {
        assert!(vive_na_bandeja(exe), "{exe}");
    }
    for exe in ["", "C:\\Windows\\notepad.exe", "C:\\QQ\\QQMusic.exe", "C:\\qq.exe\\outro.exe"] {
        assert!(!vive_na_bandeja(exe), "{exe}");
        assert!(!abrir_da_bandeja(exe), "{exe}");
    }
}
/// GitHub #1275 / #1619: qualquer app que roda só na bandeja (fechou a janela, o processo ficou) volta pelo ícone dele,
/// não só os da lista. Se o clique simples não abrir nenhuma janela em ESPERA_DUPLO_CLIQUE_MS, tenta um clique duplo
/// (apps Qt como o KakaoTalk); se continuar sem janela após ESPERA_APOS_DUPLO_MS, abre o app normalmente.
const ESPERA_DUPLO_CLIQUE_MS: u32 = 350;
const ESPERA_APOS_DUPLO_MS: u32 = 1200;
pub(crate) fn deve_mostrar_ponto_dock(tem_janela: bool, finder: bool, na_bandeja: bool) -> bool {
    tem_janela || finder || na_bandeja
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PassoBandeja {
    Feito,
    DuploClique,
    AbrirApp,
}
fn proximo_passo_bandeja(ja_tentou_duplo: bool, respondeu: bool) -> PassoBandeja {
    if respondeu {
        PassoBandeja::Feito
    } else if !ja_tentou_duplo {
        PassoBandeja::DuploClique
    } else {
        PassoBandeja::AbrirApp
    }
}
struct EsperaBandeja {
    timer: usize,
    exe: String,
    pid: u32,
    antes: Vec<isize>,
    duplo_tentado: bool,
}
thread_local! {
    static ESPERA_BANDEJA: std::cell::RefCell<Option<EsperaBandeja>> = const { std::cell::RefCell::new(None) };
}
/// as janelas visíveis de nível de cima de um processo (a janela, o menu ou o painel que o clique na bandeja trouxe)
fn janelas_visiveis(pid: u32) -> Vec<isize> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut (u32, Vec<isize>));
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p == v.0 && IsWindowVisible(h).as_bool() {
            v.1.push(h.0 as isize);
        }
        TRUE
    }
    let mut v = (pid, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v.1
}
fn respondeu_ao_clique(antes: &[isize], agora: &[isize]) -> bool {
    agora.iter().any(|h| !antes.contains(h))
}
fn agenda_espera_bandeja(exe: String, pid: u32, antes: Vec<isize>, duplo_tentado: bool, ms: u32) {
    let timer = unsafe { SetTimer(None, 0, ms, Some(espera_bandeja_fim)) };
    if timer != 0 {
        if let Some(v) = ESPERA_BANDEJA.with(|c| c.borrow_mut().replace(EsperaBandeja { timer, exe, pid, antes, duplo_tentado })) {
            unsafe {
                let _ = KillTimer(None, v.timer);
            }
        }
    }
}
unsafe extern "system" fn espera_bandeja_fim(_: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(None, id);
    let Some(e) = ESPERA_BANDEJA.with(|c| c.borrow_mut().take_if(|e| e.timer == id)) else { return };
    let respondeu = respondeu_ao_clique(&e.antes, &janelas_visiveis(e.pid));
    match proximo_passo_bandeja(e.duplo_tentado, respondeu) {
        PassoBandeja::Feito => return,
        PassoBandeja::DuploClique => {
            if crate::tray::duplo_clique_icone(&e.exe) {
                agenda_espera_bandeja(e.exe, e.pid, e.antes, true, ESPERA_APOS_DUPLO_MS);
                return;
            }
        }
        PassoBandeja::AbrirApp => {}
    }
    if let Some(a) = list().iter_mut().find(|a| a.exe == e.exe && a.wins.is_empty()) {
        log!("dock: {} não respondeu ao clique na bandeja; abrindo o app", a.name);
        launch(a, "");
    }
}
/// Chromium and Firefox-family browsers running in the background (for example with Lightning Reopen v3 or "continue
/// running background apps") expose a tray icon whose left click opens a popup menu rather than a browser window, so
/// clicking the Dock icon should launch/open a window directly. Electron apps are intentionally excluded here so apps
/// like Discord or Slack can still restore from the tray.
fn navegador_chromium(exe: &str) -> bool {
    let e = exe.trim().trim_matches('"').to_lowercase();
    let nome = e.rsplit(['\\', '/']).next().unwrap_or(&e);
    matches!(
        nome,
        "chrome.exe"
            | "msedge.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "opera.exe"
            | "opera_gx.exe"
            | "chromium.exe"
            | "thorium.exe"
            | "arc.exe"
            | "yandex.exe"
            | "browser.exe"
            | "aside.exe"
            | "zephium.exe"
            | "zen.exe"
            | "firefox.exe"
            | "floorp.exe"
            | "waterfox.exe"
            | "librewolf.exe"
    )
}
#[cfg(test)]
#[test]
fn navegador_chromium_pula_clique_na_bandeja() {
    for exe in [
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Users\u\AppData\Local\Programs\Aside\aside.exe",
        r"C:\Users\u\AppData\Local\Mozilla Firefox\firefox.exe",
        "\"C:/Program Files/Vivaldi/Application/vivaldi.exe\"",
        "zephium.exe",
        "zen.exe",
    ] {
        assert!(navegador_chromium(exe), "{exe}");
    }
    for exe in [
        "",
        r"C:\Program Files\NetEase\CloudMusic\cloudmusic.exe",
        r"C:\Users\u\AppData\Local\Discord\app-1.0\Discord.exe",
        r"C:\Program Files (x86)\Kakao\KakaoTalk\KakaoTalkUI.exe",
        r"C:\Program Files\Slack\slack.exe",
        r"C:\WeChat\WeChat.exe",
    ] {
        assert!(!navegador_chromium(exe), "{exe}");
    }
}
/// fora da lista: o app roda com um ícone na bandeja e nenhuma janela. O clique vai ao ícone e o temporizador confere se
/// alguma janela nova apareceu. true = clicado (o Dock não abre outra instância agora)
fn tenta_pela_bandeja(a: &App) -> bool {
    if a.finder || a.exe.is_empty() || vive_na_bandeja(&a.exe) || navegador_chromium(&a.exe) {
        return false;
    }
    let Some(pid) = crate::tray::icone_do_exe(&a.exe) else { return false };
    let antes = janelas_visiveis(pid);
    if !crate::tray::abrir_pelo_icone(&a.exe) {
        return false;
    }
    // já clicado: sem o temporizador, só não há a volta para o launch (melhor que uma segunda instância)
    agenda_espera_bandeja(a.exe.clone(), pid, antes, false, ESPERA_DUPLO_CLIQUE_MS);
    true
}
#[cfg(test)]
#[test]
fn bandeja_tenta_duplo_clique_antes_de_abrir_app_e_acende_ponto() {
    assert_eq!(proximo_passo_bandeja(false, true), PassoBandeja::Feito);
    assert_eq!(proximo_passo_bandeja(true, true), PassoBandeja::Feito);
    assert_eq!(proximo_passo_bandeja(false, false), PassoBandeja::DuploClique);
    assert_eq!(proximo_passo_bandeja(true, false), PassoBandeja::AbrirApp);
    assert!(deve_mostrar_ponto_dock(false, false, true));
    assert!(deve_mostrar_ponto_dock(true, false, false));
    assert!(deve_mostrar_ponto_dock(false, true, false));
    assert!(!deve_mostrar_ponto_dock(false, false, false));
}
pub fn activate(a: &mut App) {
    crate::memoria::acordar_exe(&a.exe, "clique no Dock");
    if shell::setting("dock_pulo_mac", "0") == "1" {
        a.attention_at = 0.0; // atendido: não espera a janela aparecer para parar de pular
    }
    if a.wins.is_empty() {
        if abrir_da_bandeja(&a.exe) {
            return;
        }
        if !tenta_pela_bandeja(a) {
            launch(a, "");
        }
        return;
    }
    cancel_launch_focus();
    unsafe {
        let windows = || a.wins.iter().map(|w| w.hwnd).filter(|&h| IsWindow(h).as_bool());
        if let Some(game) = crate::jogo::fullscreen_window_to_activate(windows()) {
            s().hidden.remove(&(game.0 as isize));
            if IsIconic(game).as_bool() {
                shell::restaurar(game);
            }
            force_foreground(game);
            return;
        }
        let back: Vec<HWND> = windows().filter(|&h| is_hidden(h)).collect();
        if !back.is_empty() {
            crate::jogo::minimizar_para(back[0]);
            for h in back.iter().skip(1).rev() {
                s().hidden.remove(&(h.0 as isize));
                let _ = ShowWindowAsync(*h, SW_SHOWNOACTIVATE);
            }
            s().hidden.remove(&(back[0].0 as isize));
            // a da frente sai do ícone do app pelo gênio, como entrou (issue #29)
            let de = crate::dock::app_icon_target(back[0]);
            if de.right > de.left && genio::restore(back[0], de) {
                log!("dock: {} volta pelo gênio ({} janelas)", a.name, back.len());
                return;
            }
            let _ = ShowWindowAsync(back[0], SW_SHOWNOACTIVATE);
            force_foreground(back[0]);
            log!("dock: {} volta ({} janelas)", a.name, back.len());
            return;
        }
        let open_windows = || windows().filter(|&h| !IsIconic(h).as_bool());
        if let Some(target) = open_windows().next() {
            crate::jogo::minimizar_para(target);
            for h in open_windows().rev() {
                let _ = SetWindowPos(h, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
            force_foreground(target);
        } else if let Some(target) = windows().next() {
            crate::jogo::minimizar_para(target);
            if !genio::restore_auto(target) {
                shell::restaurar(target);
                force_foreground(target);
            }
        }
    }
}
/// traz uma janela específica para frente (a escolhida na linha de janelas do seletor do Alt+Tab)
pub fn activate_window(a: &mut App, h: HWND) {
    if a.wins.is_empty() || !unsafe { IsWindow(h).as_bool() } {
        activate(a);
        return;
    }
    cancel_launch_focus();
    unsafe {
        s().hidden.remove(&(h.0 as isize)); // Ocultar: volta como no clique do Dock
        if IsIconic(h).as_bool() {
            shell::restaurar(h);
        } else if !IsWindowVisible(h).as_bool() {
            let _ = ShowWindowAsync(h, SW_SHOWNOACTIVATE);
        }
        crate::jogo::minimizar_para(h);
        force_foreground(h);
    }
}
/// a janela da frente que o clique no ícone do Dock está ocultando (vai pelo gênio)
pub fn oculta_com_genio(h: HWND) -> bool {
    !h.0.is_null() && h == s().oculta_genio
}
/// Ocultar do Mac: as janelas somem (sem gênio, sem ir para o Dock); clicar no ícone traz de volta
pub fn hide(a: &mut App) {
    unsafe {
        let now = GetTickCount();
        let mut hs = Vec::new();
        for w_ in &a.wins {
            if !w_.minimized && !IsIconic(w_.hwnd).as_bool() {
                s().hidden.insert(w_.hwnd.0 as isize, now);
                hs.push(w_.hwnd);
            }
        }
        s().oculta_genio = HWND::default();
        let mut z = GetTopWindow(None).unwrap_or_default();
        while !z.0.is_null() && s().oculta_genio.0.is_null() {
            if hs.contains(&z) {
                s().oculta_genio = z;
            }
            z = GetWindow(z, GW_HWNDNEXT).unwrap_or_default();
        }
        if !s().oculta_genio.0.is_null() {
            let mut r = RECT::default();
            crate::genio::on_min_rect(s().oculta_genio, &mut r);
        }
        for h in &hs {
            let _ = ShowWindowAsync(*h, SW_MINIMIZE);
        }
        // a frente passa para a janela de cima de outro app, como no Mac
        let mut all: Vec<HWND> = Vec::new();
        unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
            (*(l.0 as *mut Vec<HWND>)).push(h);
            TRUE
        }
        let _ = EnumWindows(Some(cb), LPARAM(&mut all as *mut _ as isize));
        if let Some(n) = all.into_iter().find(|h| !hs.contains(h) && !IsIconic(*h).as_bool() && is_taskbar_window(*h)) {
            let _ = SetForegroundWindow(n);
        }
        log!("dock: {} oculto ({} janelas)", a.name, hs.len());
    }
}
/// Encerrar, como no Mac: pede para fechar e o app pode perguntar se salva. Quem fecha as janelas mas continua na
/// bandeja é encerrado depois; com alguma janela ainda aberta (a pergunta de salvar), ninguém mexe nele
pub fn quit(a: &mut App) {
    let hs: Vec<isize> = a.wins.iter().map(|w| w.hwnd.0 as isize).collect();
    let pids = processos_do_app(a);
    for &h in &hs {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    log!("dock: pedido para encerrar {} ({} janelas)", a.name, hs.len());
    // abertos já aqui: um pid que o Windows desse depois a outro programa não seria confundido
    let procs: Vec<(u32, isize)> = pids.iter().filter_map(|&p| unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, p) }.ok().map(|h| (p, h.0 as isize))).collect();
    if procs.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let mut sem_janela = 0;
        // até 1 min para a pessoa responder; 5 s seguidos sem janela nenhuma: sobrou só o processo
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            // a janela de um app da Loja é do ApplicationFrameHost, não do processo dele: as próprias janelas contam também
            let aberta = hs.iter().any(|&h| unsafe { IsWindowVisible(HWND(h as *mut _)).as_bool() }) || procs.iter().any(|&(p, _)| tem_janela_visivel(p));
            sem_janela = if aberta { 0 } else { sem_janela + 1 };
            if sem_janela == 5 {
                break;
            }
        }
        for (p, h) in procs {
            unsafe {
                let h = HANDLE(h as *mut c_void);
                if sem_janela == 5 && !em_segundo_plano(p) && WaitForSingleObject(h, 0) == WAIT_TIMEOUT {
                    let _ = TerminateProcess(h, 0);
                }
                let _ = CloseHandle(h);
            }
        }
    });
}
/// um app nosso que fechou a janela mas ainda trabalha e pediu para ficar (o Relógio com um timer contando)
fn em_segundo_plano(pid: u32) -> bool {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let f = &mut *(l.0 as *mut (u32, bool));
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        if p == f.0 && !GetPropW(h, w!("WacOSSegundoPlano")).0.is_null() {
            f.1 = true;
            return FALSE;
        }
        TRUE
    }
    let mut f = (pid, false);
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut f as *mut _ as isize));
    }
    f.1
}
fn tem_janela_visivel(pid: u32) -> bool {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let f = &mut *(l.0 as *mut (u32, bool));
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        let mut r = RECT::default();
        if p == f.0 && IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && r.right > r.left && r.bottom > r.top {
            f.1 = true;
            return FALSE;
        }
        TRUE
    }
    let mut f = (pid, false);
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut f as *mut _ as isize));
    }
    f.1
}
/// Forçar Encerrar: mata os processos das janelas do app na hora, sem salvar nada
pub fn force_quit(a: &mut App) {
    let pids = processos_do_app(a);
    if pids.is_empty() {
        return quit(a); // Explorador, Finder e o próprio Shell só fecham as janelas
    }
    for &pid in &pids {
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }
    log!("dock: encerrado à força {} ({} processos)", a.name, pids.len());
}
/// os processos das janelas do app; ficam de fora o Finder, o Explorador e o próprio Shell
fn processos_do_app(a: &App) -> Vec<u32> {
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        for w_ in &a.wins {
            let mut pid = 0;
            GetWindowThreadProcessId(w_.hwnd, Some(&mut pid));
            let mut exe = base_name(&exe_of_window(w_.hwnd)).to_lowercase();
            if exe.ends_with(".exe") {
                exe.truncate(exe.len() - 4);
            }
            if exe == "applicationframehost" {
                // app da Loja: o processo da janela de dentro, nunca o hospedeiro
                let mut f = (pid, 0u32);
                unsafe extern "system" fn cb(c: HWND, l: LPARAM) -> BOOL {
                    let f = &mut *(l.0 as *mut (u32, u32));
                    let mut p = 0;
                    GetWindowThreadProcessId(c, Some(&mut p));
                    if p != 0 && p != f.0 {
                        f.1 = p;
                        return FALSE;
                    }
                    TRUE
                }
                let _ = EnumChildWindows(w_.hwnd, Some(cb), LPARAM(&mut f as *mut _ as isize));
                pid = f.1;
            }
            if a.finder || pid == 0 || pid == GetCurrentProcessId() || exe == "explorer" || exe == "shell" || exe == "sequoiashell" {
                continue;
            }
            if !pids.contains(&pid) {
                pids.push(pid);
            }
        }
    }
    pids
}
pub fn set_pinned(id: &str, pin: bool) {
    if let Some(a) = find_by_id(id) {
        if pin && !a.pinned {
            dock_target::on_pin(a);
        }
        a.pinned = pin;
        if !pin && a.wins.is_empty() {
            reter_apps(list(), |x| x.id != id);
        }
    }
    let (p, o): (Vec<App>, Vec<App>) = std::mem::take(list()).into_iter().partition(|a| a.pinned);
    *list() = p.into_iter().chain(o).collect();
    save();
}
pub fn is_program_file(path: &str) -> bool {
    let l = path.to_lowercase();
    [".lnk", ".exe", ".url", ".appref-ms"].iter().any(|e| l.len() > e.len() && l.ends_with(e))
}
/// programa ou atalho solto no Dock: fica fixo antes do app de índice `at` (-1 = no fim dos fixos)
pub fn pin_path(path: &str, at: i32) -> bool {
    if !is_program_file(path) {
        return false;
    }
    let low = path.to_lowercase();
    let (lnk, exe) = (low.ends_with(".lnk"), low.ends_with(".exe"));
    let (target, aumid) = if lnk {
        read_link(path)
    } else if exe {
        (path.to_string(), String::new())
    } else {
        (String::new(), String::new())
    };
    let t = lower(&target);
    if lnk && t.is_empty() && aumid.is_empty() {
        return false;
    }
    if lnk && !t.is_empty() && std::path::Path::new(&target).is_dir() {
        return false;
    }
    if t.ends_with("explorer.exe") {
        return false;
    }
    let id = if !aumid.is_empty() {
        format!("aumid:{}", lower(&aumid))
    } else if !t.is_empty() {
        t.clone()
    } else {
        low.clone()
    };
    if let Some(a) = list().iter_mut().find(|a| !a.finder && (a.id == id || (!t.is_empty() && !is_shared_browser_exe(&t) && same_app_exe(&lower(&a.exe), &t)))) {
        // Ao soltar um atalho, guarde o atalho escolhido, não o ID temporário da janela.
        let replace = lnk && (a.id == id || !a.pinned) && a.launch != path;
        if replace {
            a.launch = path.into();
            a.exe = t;
            a.chrome_icon = if chrome_exe(&a.exe) { chrome_link_icon(path) } else { String::new() };
        }
        if !a.pinned {
            let i = a.id.clone();
            fixa_em(&i, at);
        } else if replace {
            save();
        }
        return true;
    }
    let file = base_name(path);
    let name = if exe {
        exe_name(path)
    } else {
        file.rsplit_once('.').map(|x| x.0).unwrap_or(file).to_string()
    };
    let chrome_icon = if chrome_exe(&t) { chrome_link_icon(path) } else { String::new() };
    let x = App { id, exe: t, launch: path.into(), name, chrome_icon, pinned: true, ..Default::default() };
    let pinned_end = list().iter().rposition(|a| a.finder || a.pinned).map(|i| i + 1).unwrap_or(0) as i32;
    let pos = if at < 1 || at > pinned_end { pinned_end } else { at };
    list().insert(pos as usize, x);
    save();
    true
}
/// app aberto (ou recente) que passa a ficar fixo: vai para o fim dos fixos e, com `at` (índice em list(), -1 = no
/// fim), para antes do app desse índice. Quem já estava fixo não sai do lugar.
fn fixa_em(id: &str, at: i32) {
    set_pinned(id, true);
    if let Some(idx) = list().iter().position(|a| a.id == id) {
        if at >= 1 && (at as usize) < idx {
            move_app(idx, at as usize);
        }
    }
}
/// issue #556: um app do Launchpad (item de shell:AppsFolder) fica fixo no Dock sem precisar abrir. Programa com .exe
/// vai pelo pin_path; app da Loja/AUMID entra pelo id "aumid:" (o mesmo de um atalho com AUMID solto no Dock). `at`:
/// antes do app desse índice em list() (arrastado do Launchpad para o Dock); -1 = no fim dos fixos
pub fn pin_apps_folder(parsing: &str, name: &str, at: i32) -> bool {
    if parsing.to_lowercase().ends_with(".exe") && std::path::Path::new(parsing).exists() {
        return pin_path(parsing, at);
    }
    if parsing.is_empty() {
        return false;
    }
    let id = format!("aumid:{}", lower(parsing));
    let mut exe = String::new();
    let full = format!("shell:AppsFolder\\{parsing}");
    unsafe {
        let fw = wz(&full);
        if let Ok(si) = SHCreateItemFromParsingName::<_, _, IShellItem2>(pc(&fw), None) {
            if let Ok(p) = si.GetString(&PKEY_Link_TargetParsingPath) {
                let raw = from_w(p.as_wide());
                CoTaskMemFree(Some(p.0 as *const c_void));
                if raw.to_lowercase().ends_with(".exe") {
                    exe = lower(&newest_version(&raw));
                }
            }
        }
    }
    if let Some(a) = list().iter_mut().find(|a| !a.finder && a.id == id) {
        // Fixar de novo pelo Launchpad corrige o destino sem mudar a posição.
        a.launch = full;
        if !exe.is_empty() {
            a.exe = exe;
        }
        if !a.pinned {
            let i = a.id.clone();
            fixa_em(&i, at);
        } else {
            save();
        }
        return true;
    }
    let x = App { id, launch: full, exe, name: name.to_string(), pinned: true, ..Default::default() };
    let pinned_end = list().iter().rposition(|a| a.finder || a.pinned).map(|i| i + 1).unwrap_or(0);
    let pos = if at < 1 || at as usize > pinned_end { pinned_end } else { at as usize };
    list().insert(pos, x);
    save();
    true
}
pub fn forget_recent(id: &str) {
    recent().retain(|r| r != id);
    reter_apps(list(), |x| !(x.id == id && !x.pinned && x.wins.is_empty()));
}
pub fn move_app(from: usize, to: usize) {
    let n = list().len();
    if from == to || from == 0 || to == 0 || from >= n || to >= n {
        return; // o Finder não sai do lugar
    }
    let a = list().remove(from);
    list().insert(to, a);
    save();
}
fn startup_link(a: &App) -> String {
    let n: String = a.name.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    format!("{}\\{n}.lnk", crate::menubar::known_folder(&FOLDERID_Startup))
}
pub fn open_at_login(a: &App) -> bool {
    exists(&startup_link(a))
}
pub fn set_open_at_login(a: &App, on: bool) {
    if shell::foto() {
        return;
    }
    let lnk = startup_link(a);
    if !on {
        let _ = std::fs::remove_file(&lnk);
        return;
    }
    unsafe {
        let lw = wz(&a.launch);
        let mut pidl: *mut comum::windows::Win32::UI::Shell::Common::ITEMIDLIST = std::ptr::null_mut();
        if SHParseDisplayName(pc(&lw), None, &mut pidl, 0, None).is_err() {
            return;
        }
        if let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) {
            let _ = sl.SetIDList(pidl);
            if let Ok(pf) = sl.cast::<IPersistFile>() {
                let lk = wz(&lnk);
                let _ = pf.Save(pc(&lk), true);
            }
        }
        CoTaskMemFree(Some(pidl as *const c_void));
    }
}
pub fn show_in_finder(a: &App) {
    let mut target = a.exe.clone();
    if target.is_empty() && a.launch.to_lowercase().ends_with(".lnk") {
        target = read_link(&a.launch).0;
    }
    if target.is_empty() {
        target = a.launch.clone();
    }
    shell::abrir(Some("open"), &s().finder_exe.clone(), &format!("\"{target}\""), "", SW_SHOWNORMAL);
}

#[cfg(test)]
mod dock_match_tests {
    use super::*;

    #[test]
    fn iphone_mirror_icon_does_not_apply_to_other_python_windows() {
        let mirror = AppWin { title: "iPhone Mirror".into(), ..Default::default() };
        let other = AppWin { title: "IDLE Shell".into(), ..Default::default() };
        let python = r"C:\Python\pythonw.exe";
        assert!(is_iphone_mirror(python, std::slice::from_ref(&mirror)));
        assert!(!is_iphone_mirror(python, &[]));
        assert!(!is_iphone_mirror(python, std::slice::from_ref(&other)));
        assert!(!is_iphone_mirror("other.exe", std::slice::from_ref(&mirror)));
        assert!(!is_iphone_mirror(python, &[mirror, other]));
    }

    #[test]
    fn iphone_mirror_icon_comes_from_the_windows_icon_handle() {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let icon = LoadIconW(None, IDI_INFORMATION).unwrap();
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("iPhone Mirror"), WS_OVERLAPPED, 0, 0, 0, 0, None, None, None, None).unwrap();
            SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(icon.0 as isize));
            let app = App { exe: "pythonw.exe".into(), wins: vec![AppWin { hwnd, title: "iPhone Mirror".into(), ..Default::default() }], ..Default::default() };
            let actual = iphone_mirror_window_icon(&app);
            let expected = image_from_hicon(icon).unwrap();
            DestroyWindow(hwnd).unwrap();
            CoUninitialize();

            let actual = actual.unwrap();
            assert_eq!((actual.w, actual.h, actual.px), (expected.w, expected.h, expected.px));
        }
    }

    #[test]
    fn chrome_pin_matches_only_the_same_browser_profile() {
        let exe = r"c:\program files\google\chrome\application\chrome.exe";
        let profile = r"c:\users\example\chrome\default\google profile.ico";
        let mut pin = App {
            id: "aumid:chrome".into(),
            exe: exe.into(),
            chrome_icon: profile.to_uppercase(),
            pinned: true,
            ..Default::default()
        };
        assert!(chrome_pin_matches(&pin, "aumid:chrome.default-hash", exe, profile));
        assert!(!chrome_pin_matches(&pin, "aumid:chrome.default-hash", exe, ""));
        assert!(!chrome_pin_matches(&pin, "aumid:chrome.other-hash", exe,
            r"c:\users\example\chrome\profile 1\google profile.ico"));
        assert!(!chrome_pin_matches(&pin, "aumid:chrome.other-hash", exe,
            r"c:\users\example\other-data\default\google profile.ico"));
        assert!(!chrome_pin_matches(&pin, "aumid:chrome._crx_test", exe, profile));
        assert!(!chrome_pin_matches(&pin, "aumid:chrome._app_test", exe, profile));

        pin.id = exe.into();
        pin.chrome_icon.clear();
        assert!(chrome_pin_matches(&pin, "aumid:chrome", exe, ""));
    }

    #[test]
    fn chrome_install_roots_share_only_matching_profiles() {
        let machine = r"c:\program files\google\chrome\application\chrome.exe";
        let user = r"c:\users\u\appdata\local\google\chrome\application\chrome.exe";
        let beta = r"c:\program files\google\chrome beta\application\chrome.exe";
        let profile = r"c:\users\u\appdata\local\google\chrome\user data\default\google profile.ico";
        let pin = App {
            id: "aumid:chrome".into(), exe: machine.into(), chrome_icon: profile.into(),
            pinned: true, ..Default::default()
        };
        let id = "aumid:chrome.user-hash";
        assert!(chrome_pin_matches(&pin, id, user, &profile.to_uppercase()));
        assert!(!chrome_pin_matches(&pin, id, user, &profile.replace("default", "profile 2")));
        assert!(!chrome_pin_matches(&pin, id, user, ""));
        assert!(!chrome_pin_matches(&pin, id, beta, profile));
        assert!(!chrome_pin_matches(&pin, "aumid:chrome._crx_xyz", user, profile));
        assert_eq!(expose_id_of(id, user), expose_id_of(&pin.id, machine));
    }

    #[test]
    fn chrome_launch_preserves_profiles_when_shortcuts_disappear() {
        use std::fs;
        let local = std::env::temp_dir().join(format!("wacos-chrome-{}-{}", std::process::id(), unsafe { GetTickCount64() }));
        let exe = local.join(r"Google\Chrome\Application\chrome.exe");
        let root = local.join(r"Google\Chrome\User Data");
        let profile = root.join("Profile 2");
        let link = local.join("Browser.lnk");
        fs::create_dir(&local).unwrap();
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::create_dir_all(&profile).unwrap();
        for path in [&exe, &link, &root.join("Local State"), &profile.join("Preferences")] {
            fs::write(path, "{}").unwrap();
        }
        let mut app = App {
            id: "aumid:chrome.profile-2".into(),
            launch: link.to_str().unwrap().into(),
            exe: exe.to_str().unwrap().into(),
            chrome_icon: profile.join("Google Profile.ico").to_str().unwrap().into(),
            ..Default::default()
        };
        let base = local.to_str().unwrap();
        assert_eq!(chrome_launch(&app, base, ""), None);
        fs::remove_file(&link).unwrap();
        let flags = r#"--profile-directory="Profile 2" --new-window"#;
        assert_eq!(chrome_launch(&app, &base.to_uppercase(), "--new-window"), Some((app.exe.clone(), flags.into())));
        app.launch = app.exe.clone();
        let custom = format!("--user-data-dir=\"{}\" {flags}", root.display());
        assert_eq!(chrome_launch(&app, r"D:\Other", "--new-window"), Some((app.exe.clone(), custom)));
        app.id = "aumid:chrome._crx_webapp".into();
        assert_eq!(chrome_launch(&app, base, ""), None);
        app.id = "aumid:chrome".into();
        app.chrome_icon = profile.join(r"..\Profile 2\Google Profile.ico").to_str().unwrap().into();
        assert_eq!(chrome_launch(&app, base, ""), None);
        app.chrome_icon = profile.join("Google Profile.ico").to_str().unwrap().into();
        fs::remove_file(profile.join("Preferences")).unwrap();
        assert_eq!(chrome_launch(&app, base, ""), None);
        fs::remove_file(root.join("Local State")).unwrap();
        fs::remove_file(&exe).unwrap();
        for dir in [&profile, &root, exe.parent().unwrap(), root.parent().unwrap(), &local.join("Google"), &local] {
            fs::remove_dir(dir).unwrap();
        }
    }

    #[test]
    fn janela_de_escolha_de_perfil_vale_como_o_navegador() {
        assert_eq!(sem_perfil_de_sistema("aumid:chrome.userdata.systemprofile"), "aumid:chrome");
        assert_eq!(sem_perfil_de_sistema(r"shell:AppsFolder\Chrome.UserData.SystemProfile"), r"shell:AppsFolder\Chrome");
        assert_eq!(sem_perfil_de_sistema("MSEdge.UserData.SystemProfile"), "MSEdge");
        assert_eq!(sem_perfil_de_sistema("Chrome.UserData.Profile1"), "Chrome.UserData.Profile1");
        assert_eq!(sem_perfil_de_sistema("Chrome"), "Chrome");
    }

    #[test]
    fn browser_app_targets_keep_their_registered_launch_command() {
        assert!(browser_app_target("MSEdge._crx_example", ""));
        assert!(browser_app_target("Example_abc!App", r"C:\Edge\msedge.exe"));
        assert!(browser_app_target("Example_abc!App", r"C:\Edge\msedge_proxy.exe"));
        assert!(edge_app_shortcut(r"C:\Edge\msedge_proxy.exe", ""));
        assert!(edge_app_shortcut("MSEdge.exe", "--profile-directory=Default --app-id=example"));
        assert!(!edge_app_shortcut("msedge.exe", "--profile-directory=Default"));
        assert!(!browser_app_target("Microsoft.MicrosoftEdge_abc!App", r"C:\Edge\msedge.exe"));
        assert!(!browser_app_target("Example_abc!App", r"C:\Other\app.exe"));
    }

    #[test]
    fn apps_folder_retry_only_follows_failed_plain_activation() {
        assert!(retry_apps_folder(false, false, ""));
        assert!(!retry_apps_folder(true, false, ""));
        assert!(!retry_apps_folder(false, true, ""));
        assert!(!retry_apps_folder(false, false, "--open document"));
    }

    #[test]
    fn apps_folder_word_uses_the_dock_icon_key() {
        let target = r"C:\Program Files\Microsoft Office\root\Office16\WINWORD.EXE";
        let dock = custom_keys("Microsoft Word", target);
        let exe = icon_exe_from_metadata("Office.Word.Application", target);
        let launchpad = custom_keys("Word", &exe);
        assert_eq!(dock[0], "WINWORD");
        assert_eq!(launchpad[0], dock[0]);
        assert_eq!(launchpad[1], "Word"); // fallback para ícones salvos só pelo nome
        assert_eq!(icon_exe_from_metadata(target, ""), target);
    }

    #[test]
    fn store_apps_do_not_share_the_frame_host_icon() {
        let host = r"c:\windows\system32\applicationframehost.exe";
        assert_eq!(custom_keys("Photos", host), vec!["Photos"]);
        assert_eq!(custom_keys("Calculator", host), vec!["Calculator"]);
        assert_eq!(custom_keys("Netflix", r"C:\Windows\System32\WWAHost.exe"), vec!["Netflix"]);
        assert!(custom_keys("", host).is_empty());
        assert_eq!(custom_keys("Word", r"C:\Office\WINWORD.EXE"), vec!["WINWORD", "Word"]);
    }

    #[test]
    fn apps_folder_does_not_share_keys_for_packaged_or_browser_shortcuts() {
        assert!(icon_exe_from_metadata("Vendor.App_123!App", r"C:\Apps\Vendor.exe").is_empty());
        assert!(icon_exe_from_metadata("Browser.WebMail", r"C:\Browser\msedge_proxy.exe").is_empty());
        assert!(icon_exe_from_metadata("Broken.Shortcut", "not-a-path.exe").is_empty());
        assert_eq!(custom_keys("Word", &icon_exe_from_metadata("Unknown", "")), vec!["Word"]);
    }

    #[test]
    fn pwas_are_not_the_browser() {
        let chrome = r"c:\program files\google\chrome\application\chrome.exe";
        let edge = r"c:\program files (x86)\microsoft\edge\application\msedge.exe";
        assert!(app_da_web("aumid:chrome._crx_webapp", chrome));
        assert!(app_da_web("aumid:www.example.com-12345678_abcdefghjkmnp!app", edge));
        assert!(!app_da_web("aumid:chrome", chrome));
        assert!(!app_da_web("aumid:chrome.userdata.profile1", chrome));
        assert!(!app_da_web("aumid:msedge", edge));
        assert!(!app_da_web("aumid:microsoft.microsoftedge.stable_8wekyb3d8bbwe!app", edge));
        assert!(!app_da_web("aumid:mozilla.firefox_n80bbvh6b1yt2!app", r"c:\program files\windowsapps\firefox\firefox.exe"));
        let mut a = App { id: "aumid:chrome._crx_x".into(), exe: chrome.into(), name: "chrome".into(), ..Default::default() };
        assert!(nome_provisorio(&a));
        a.name = "Outlook (PWA)".into();
        assert!(!nome_provisorio(&a));
    }

    #[test]
    fn electron_apps_are_single_app_exes_while_browsers_are_not() {
        assert!(exe_de_um_app(r"c:\users\u\appdata\local\discord\app-1.0.9270\discord.exe"));
        assert!(exe_de_um_app(r"c:\users\u\appdata\local\google\gemini\app-1.24.1\gemini.exe"));
        assert!(exe_de_um_app(r"c:\program files\windhawk\ui\vscodium.exe"));
        assert!(!exe_de_um_app(r"c:\program files\google\chrome\application\chrome.exe"));
        assert!(!exe_de_um_app(r"c:\program files\google\chrome\application\chrome_proxy.exe"));
        assert!(!exe_de_um_app(r"c:\program files (x86)\microsoft\edge\application\msedge_proxy.exe"));
        assert!(!exe_de_um_app(r"c:\windows\system32\applicationframehost.exe"));
    }

    #[test]
    fn same_app_exe_matches_stubs_and_versions_without_false_positives() {
        assert!(same_app_exe(
            r"c:\users\u\appdata\local\discord\discord.exe",
            r"c:\users\u\appdata\local\discord\app-1.0.9270\discord.exe"
        ));
        assert!(same_app_exe(
            r"c:\users\u\appdata\local\discord\app-1.0.9271\discord.exe",
            r"c:\users\u\appdata\local\discord\app-1.0.9270\discord.exe"
        ));
        assert!(same_app_exe(
            r"c:\users\u\appdata\local\discord\update.exe",
            r"c:\users\u\appdata\local\discord\app-1.0.9270\discord.exe"
        ));
        assert!(same_app_exe(
            r"c:\users\u\appdata\local\google\gemini\gemini.exe",
            r"c:\users\u\appdata\local\google\gemini\app-1.24.1\gemini.exe"
        ));
        assert!(!same_app_exe(
            r"c:\program files\microsoft office\root\office16\winword.exe",
            r"c:\program files\microsoft office\root\office16\excel.exe"
        ));
        assert!(!same_app_exe(
            r"c:\program files\google\chrome\application\chrome.exe",
            r"c:\program files\google\chrome\application\130.0.0.0\chrome.exe"
        ));
    }

    #[test]
    fn icone_visivel_rejects_empty_and_transparent_images() {
        assert!(!icone_visivel(&ui::Img { w: 0, h: 0, px: vec![] }));
        assert!(!icone_visivel(&ui::Img { w: 2, h: 2, px: vec![0; 16] }));
        assert!(!icone_visivel(&ui::Img { w: 1, h: 1, px: vec![255, 255, 255, 24] }));
        assert!(!icone_visivel(&ui::Img { w: 2, h: 2, px: vec![255; 8] }));
        assert!(icone_visivel(&ui::Img { w: 1, h: 1, px: vec![10, 20, 30, 25] }));
    }

    #[test]
    fn icone_falhou_uses_long_cooldown_instead_of_permanent_blacklist() {
        let id = "__icone_falhou_test__".to_string();
        let key = format!("{id}|128");
        ICONES_TENTADOS.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| k != &key);
        ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| x.0 != key);
        // Prime to ICONES_MAX_TENTATIVAS - 1 so no wakeup threads are spawned by this unit test.
        ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner()).push((key.clone(), ICONES_MAX_TENTATIVAS - 1, 0));
        icone_falhou(key.clone(), id.clone());
        assert!(!ICONES_TENTADOS.lock().unwrap_or_else(|e| e.into_inner()).contains(&key));
        assert!(icone_esperando(&key));
        ICONES_FALHAS.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| x.0 != key);
    }
}
