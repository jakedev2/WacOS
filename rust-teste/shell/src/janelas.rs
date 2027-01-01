//! janelas.cpp: a barra de título do Mac nas janelas dos outros programas (a WacOSWindow.dll, src\janelas). O gancho é
//! posto só na thread de cada janela elegível de um programa permitido: jogos, launchers e anti-cheat nunca recebem a
//! DLL. Programas de 32 bits passam pelo hospedeiro de 32 bits (rundll32 com a WacOSWindow32.dll).
//! Desligar: janelas_mac=0. Excluir mais programas: %APPDATA%\Shell\janelas-excluidas.txt (e os jogos de jogos.txt).
//! Quem entra: janela com a barra de título do Windows, de programa sem NENHUMA marca de jogo; janela sem a barra do
//! Windows só de app Chromium/Electron; nada novo enquanto um app roda em tela cheia exclusiva; programa com janela sem
//! borda cobrindo o monitor fica fora de vez. A decisão é guardada por processo.
//! O gancho do Windows é a carregadora fixa (WacOSGancho.dll), que carrega a WacOSWindow.dll escrita no mapa
//! compartilhado: trocar de versão não gasta outro dos 32 lugares da tabela de ganchos (erro 126).
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Security::*;
use comum::windows::Win32::Storage::FileSystem::*;
use comum::windows::Win32::System::LibraryLoader::*;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::System::SystemInformation::GetSystemWow64DirectoryW;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{atualizacao, jogos, log, shell};

const HOST_HOOK: u32 = WM_APP + 1;
const HOST_QUIT: u32 = WM_APP + 2;
const DLL_WINDOW: &str = "WacOSWindow.dll";
const DLL_WINDOW32: &str = "WacOSWindow32.dll";
const DLL_GANCHO: &str = "WacOSGancho.dll";
const DLL_GANCHO32: &str = "WacOSGancho32.dll";

/// o mapa que diz à carregadora qual WacOSWindow.dll usar (gancho_mapa.h)
#[repr(C)]
struct GanchoMapa {
    tamanho: u32,
    gen: i32,
    real64: [u16; 520],
    real32: [u16; 520],
    gancho32: [u16; 520],
}

#[derive(Clone, Default)]
struct Permissao {
    ok: bool,
    /// Chromium/Electron: pode a barra própria
    chromium: bool,
    nasc: u64,
    exe: String,
    /// o caminho inteiro em minúsculas (a lista do usuário aceita parte do caminho)
    full: String,
}
#[derive(Default)]
struct S {
    dll: HMODULE,
    proc_: HOOKPROC,
    mapa_h: HANDLE,
    /// *mut GanchoMapa
    mapa: usize,
    /// as cópias que o antivírus já conferiu neste Shell (conferir), e se a conferência está em andamento
    conferidas: [String; 2],
    conferindo: bool,
    /// o Shell está saindo: a conferência que acabar agora não liga nada
    parado: bool,
    ev: HWINEVENTHOOK,
    ev_create: HWINEVENTHOOK,
    /// a janela que vem para a frente ou deixa de estar escondida pelo DWM (apps da bandeja que voltam sem um novo
    /// "mostrar": o Proton VPN ficava sem a barra até o app ser fechado e aberto de novo)
    ev_frente: [HWINEVENTHOOK; 2],
    /// thread -> gancho (64 bits)
    hooks: HashMap<u32, HHOOK>,
    /// threads entregues ao host de 32 bits
    hooks32: HashSet<u32>,
    /// thread -> quando nasceu (o Windows reaproveita os números de thread)
    nasc: HashMap<u32, u64>,
    proc_ok: HashMap<u32, Permissao>,
    ultima_limpeza_proc: Option<std::time::Instant>,
    extra: Vec<String>,
    cheio: bool,
    cheio32: bool,
    manter: bool,
    elevado: Option<bool>,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

/// jogos, launchers, anti-cheat e partes do próprio Windows: nunca recebem a DLL
/// pedido de 02/12/2026: programas que o WacOS não toca em NADA (barra do Mac, sombra, gênio, encaixe, limites da tela).
/// O Painel de Controle NVIDIA ficava com a lista da esquerda preta
const FORA_DE_TUDO: &[&str] = &["nvcplui.exe", "nvidia app.exe"];
pub fn fora_de_tudo(h: HWND) -> bool {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        nome_do_exe(pid).is_some_and(|nome| FORA_DE_TUDO.contains(&nome.as_str()))
    }
}
/// O nome do .exe de um processo, em minúsculas e sem a pasta (sem crate::apps: este arquivo também entra no
/// WacOSTitleBars). PROCESS_NAME_NATIVE lê o caminho que o kernel já guarda; o PROCESS_NAME_WIN32 ainda procura a letra da
/// unidade, e no login essa chamada, feita aqui para cada janela na thread da interface, a deixou parada por 5 s.
fn nome_do_exe(pid: u32) -> Option<String> {
    unsafe {
        let ph = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(ph, PROCESS_NAME_NATIVE, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(ph);
        if !ok {
            return None;
        }
        let exe = String::from_utf16_lossy(&buf[..n as usize]).to_lowercase();
        exe.rsplit('\\').next().map(str::to_string)
    }
}
#[cfg(test)]
#[test]
fn nome_do_exe_e_o_mesmo_do_caminho_completo() {
    let exe = std::env::current_exe().unwrap();
    let nome = exe.file_name().unwrap().to_string_lossy().to_lowercase();
    assert_eq!(nome_do_exe(std::process::id()), Some(nome));
    assert_eq!(nome_do_exe(0), None);
}
const EXCLUDED_EXE: &[&str] = &[
    // apps Qt e de jogo cuja janela a DLL quebra (PRs #224 e #225, 28/11/2026): Premiere Pro (issue #219: atalhos e o
    // fechar da barra paravam), VLC (issue #220: barra quebrada, duplo clique sem tela cheia), GeForce NOW (issues #195 e
    // #197: botões do Windows na barra e o jogo numa janela pequena)
    "adobe premiere pro.exe", "vlc.exe", "geforcenow.exe",
    // reconhecimento de fala do Windows (a escuta do nome da Ilha): sem janela de app; com a DLL ele quebrava
    // (0xc0000374) e a escuta recomeçava sem parar (10/12/2026)
    "speechruntime.exe",
    // InDesign e Illustrator (GitLab #13, 05/12/2026): com a DLL, as ferramentas da barra da esquerda não respondiam ao
    // clique (o mesmo quadro do Premiere e do SolidWorks)
    "indesign.exe", "illustrator.exe",
    // Adobe Acrobat e Photoshop (issues #1572 e #1574): botões da barra sumiam no Acrobat e barra/ferramentas em branco no Photoshop
    "acrobat.exe", "acrord32.exe", "photoshop.exe",
    // PeaZip (issue #281, Lazarus/LCL): fechava com a barra do Mac
    "peazip.exe", "pea.exe",
    // SolidWorks (issue #369): com a DLL, o painel de propriedades da esquerda não aparecia ao usar uma ferramenta
    "sldworks.exe",
    // Blender: com a barra do Mac, ocultar/restaurar pelo Dock pode travar a janela mesmo sem animações.
    "blender.exe",
    // Outlook clássico (issue #322): com a DLL, o cabeçalho da mensagem sumia do Painel de Leitura
    "outlook.exe",
    // Outlook novo (WebView2, Discord 06/12/2026): com a DLL a interface saía errada e aparecia "Access denied." no meio
    // da lista de e-mails; só nele
    "olk.exe",
    // Navicat (issue #1379): não abria com a barra do Mac injetada
    "navicat.exe",
    // KakaoTalk (Qt, issue #1622): a janela de Configurações fechava imediatamente com a barra do Mac injetada
    "kakaotalkui.exe",
    // Foxit PDF Reader/Editor (Discord 06/12/2026): a caixa da busca (Ctrl+F) não fechava mais; fechava com o WacOS parado.
    // A janela principal desenha a própria barra (sem os botões do Mac de qualquer jeito)
    "foxitpdfreader.exe", "foxitreader.exe", "foxitpdfeditor.exe", "foxitphantompdf.exe",
    // Paint do Windows (Discord 07/12/2026): a barra do Mac ficava por cima da linha Arquivo/Editar/Exibir dele, e a faixa
    // de ferramentas clara com o Windows escuro. Com a barra dele mesmo fica como no Windows puro
    "mspaint.exe",
    // NVIDIA App e Painel de Controle NVIDIA (issue #423): a janela travava sem mover e o painel ficava instável
    "nvidia app.exe", "nvcplui.exe",
    "explorer.exe", "dwm.exe", "shell.exe", "arquivos.exe", "ajustes.exe", "monitoratividade.exe", "terminal.exe", "calculadora.exe", "notas.exe",
    "wacosshell.exe", "wacosfinder.exe", "wacossettings.exe", "wacosactivitymonitor.exe", "wacosterminal.exe", "wacoscalculator.exe", "wacosnotes.exe", "wacoswindow32host.exe", "searchhost.exe", "searchapp.exe", "startmenuexperiencehost.exe",
    "snippingtool.exe", "screenclippinghost.exe", // Ferramenta de Captura (gravação de tela parava)
    "applicationframehost.exe", "textinputhost.exe", "lockapp.exe", "shellexperiencehost.exe", "systemsettings.exe", "taskmgr.exe",
    "steam.exe", "steamwebhelper.exe", "gameoverlayui.exe", "battle.net.exe", "agent.exe", "eadesktop.exe", "eabackgroundservice.exe",
    "origin.exe", "epicgameslauncher.exe", "epicwebhelper.exe", "riotclientservices.exe", "riotclientux.exe", "riotclientuxrender.exe",
    "leagueclient.exe", "leagueclientux.exe", "leagueclientuxrender.exe", "league of legends.exe", "valorant.exe", "valorant-win64-shipping.exe",
    "vgc.exe", "vgtray.exe", "faceit.exe", "faceitclient.exe", "easyanticheat.exe", "easyanticheat_eos.exe", "beservice.exe",
    "beservice_x64.exe", "ubisoftconnect.exe", "upc.exe", "galaxyclient.exe", "xboxpcapp.exe", "gamebar.exe", "robloxplayerbeta.exe",
    "minecraftlauncher.exe", "javaw.exe", "rockstarlauncher.exe", "socialclubhelper.exe", "overwolf.exe", "medal.exe",
];
const EXCLUDED_PATH: &[&str] = &[
    "\\steamapps\\", "\\riot games\\", "\\epic games\\", "\\ea games\\", "\\electronic arts\\", "\\battle.net\\", "\\blizzard",
    "\\ubisoft", "\\gog galaxy\\", "\\xboxgames\\", "\\rockstar games\\", "\\easyanticheat", "\\battleye",
];

/// identificador do login atual (muda a cada entrada no Windows): o aviso sai uma vez por login
fn login_id() -> String {
    unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() {
            return String::new();
        }
        let mut ts = TOKEN_STATISTICS::default();
        let mut got = 0u32;
        let ok = GetTokenInformation(t, TokenStatistics, Some(&mut ts as *mut _ as *mut _), std::mem::size_of::<TOKEN_STATISTICS>() as u32, &mut got).is_ok();
        let _ = CloseHandle(t);
        if ok {
            format!("{:08x}{:08x}", ts.AuthenticationId.HighPart as u32, ts.AuthenticationId.LowPart)
        } else {
            String::new()
        }
    }
}
/// tabela de DLLs de gancho do Windows cheia (erro 126: no máximo 32 DLLs diferentes por login): para de tentar e avisa
/// UMA vez por login. A de 32 bits tem a marca separada (os apps de 64 bits seguem ganhando a barra)
fn gancho_falhou(tid: u32, err: u32, onde: &str, b32: bool) {
    let st = s();
    let b = if b32 { " de 32 bits" } else { "" };
    if err != ERROR_MOD_NOT_FOUND.0 {
        log!("janelas: gancho{b} falhou {onde}, thread {tid} (erro {err})");
        return;
    }
    let cheio = if b32 { &mut st.cheio32 } else { &mut st.cheio };
    if *cheio {
        return;
    }
    *cheio = true;
    log!("janelas: tabela de DLLs de gancho do Windows cheia (erro 126, thread {tid}{}): sem novas barras{} até sair e entrar no Windows", if b32 { ", carregadora de 32 bits" } else { "" }, if b32 { " nos apps de 32 bits" } else { "" });
    let id = login_id();
    if !id.is_empty() && shell::setting("aviso_ganchos", "") == id {
        return; // já avisou neste login
    }
    shell::set_setting("aviso_ganchos", &id);
    atualizacao::avisar(&tr("Barras de título do Mac"), &tr("As barras de título do Mac precisam que você saia e entre de novo no Windows para voltar a aparecer nos apps."));
}
fn ft(f: &FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}
fn nasc_thread(tid: u32) -> u64 {
    unsafe {
        let Ok(th) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, tid) else { return 0 };
        let (mut c, mut e, mut k, mut u) = Default::default();
        let r = if GetThreadTimes(th, &mut c, &mut e, &mut k, &mut u).is_ok() { ft(&c) } else { 0 };
        let _ = CloseHandle(th);
        r
    }
}
/// a thread já recebeu o gancho? Só se ainda for a mesma: o número de uma thread que morreu volta em outra
fn ja_tem(tid: u32) -> bool {
    let st = s();
    if !st.hooks.contains_key(&tid) && !st.hooks32.contains(&tid) {
        return false;
    }
    let n = nasc_thread(tid);
    if st.nasc.get(&tid) == Some(&n) {
        return true;
    }
    if let Some(h) = st.hooks.remove(&tid) {
        unsafe {
            let _ = UnhookWindowsHookEx(h);
        }
    }
    st.hooks32.remove(&tid);
    st.nasc.remove(&tid);
    false
}
fn terminou32(tid: u32, nasc: u64) -> bool {
    unsafe {
        let th = match OpenThread(THREAD_QUERY_LIMITED_INFORMATION | THREAD_SYNCHRONIZE, false, tid) {
            Ok(th) => th,
            // Acesso negado não prova que a thread morreu.
            Err(e) => return e.code() == HRESULT::from_win32(ERROR_INVALID_PARAMETER.0),
        };
        let (mut c, mut e, mut k, mut u) = Default::default();
        let fim = WaitForSingleObject(th, 0) == WAIT_OBJECT_0
            || (nasc != 0 && GetThreadTimes(th, &mut c, &mut e, &mut k, &mut u).is_ok() && ft(&c) != nasc);
        let _ = CloseHandle(th);
        fim
    }
}

impl S {
    fn recolher32(&mut self) {
        // O host é dono dos ganchos. Aqui só retiramos os registros de 32 bits.
        self.hooks32.retain(|&tid| {
            if terminou32(tid, self.nasc.get(&tid).copied().unwrap_or_default()) {
                self.nasc.remove(&tid);
                false
            } else {
                true
            }
        });
        if self.hooks32.capacity() > 4 * self.hooks32.len().max(32) {
            self.hooks32.shrink_to_fit();
        }
        if self.nasc.capacity() > 4 * self.nasc.len().max(32) {
            self.nasc.shrink_to_fit();
        }
    }
}

/// Verifica só os registros confirmados, tanto no caminho direto quanto com fila.
pub fn recolher32() {
    let st = s();
    if !st.hooks32.is_empty() {
        st.recolher32();
    }
}

#[cfg(test)]
mod registros32_tests {
    use super::*;

    #[test]
    fn remove_threads_encerradas_e_preserva_os_outros_registros() {
        let mut st = S::default();
        let atual = unsafe { GetCurrentThreadId() };
        let inicio = nasc_thread(atual);
        assert_ne!(inicio, 0);
        st.nasc.insert(atual, inicio);
        let (tx, rx) = std::sync::mpsc::channel();
        let (sair, fim) = std::sync::mpsc::channel();
        let alvo = std::thread::spawn(move || {
            tx.send(unsafe { GetCurrentThreadId() }).unwrap();
            let _ = fim.recv();
        });
        let tid = rx.recv().unwrap();
        let nasc = nasc_thread(tid);
        assert_ne!(nasc, 0);
        st.hooks32.insert(tid);
        st.nasc.insert(tid, nasc);
        st.recolher32();
        assert_eq!(st.hooks32.len(), 1);
        assert_eq!(st.nasc[&tid], nasc);
        sair.send(()).unwrap();
        alvo.join().unwrap();
        st.recolher32();
        assert!(st.hooks32.is_empty());
        assert_eq!(st.nasc.len(), 1);
        assert_eq!(st.nasc[&atual], inicio);
    }

    #[test]
    fn distingue_tid_reutilizado() {
        let mut st = S::default();
        let tid = unsafe { GetCurrentThreadId() };
        let inicio = nasc_thread(tid);
        assert_ne!(inicio, 0);
        st.hooks32.insert(tid);
        st.nasc.insert(tid, inicio + 1);
        st.recolher32();
        assert!(st.hooks32.is_empty() && st.nasc.is_empty());
    }
}

fn load_list(f: &str, criar: bool) {
    match std::fs::read_to_string(f) {
        Ok(t) => {
            for l in t.lines() {
                let l = l.trim_start_matches('\u{feff}').trim_end();
                if !l.is_empty() && !l.starts_with('#') {
                    s().extra.push(l.to_lowercase());
                }
            }
        }
        Err(_) if criar => {
            // cria o arquivo com a explicação, para o usuário saber onde pôr os jogos dele
            let _ = std::fs::write(f, "# Um programa por linha (nome do .exe ou parte do caminho). Estes nunca recebem a barra de título do Mac.\n");
        }
        Err(_) => {}
    }
}
fn load_extra() {
    s().extra.clear();
    let base = format!("{}\\Shell\\", std::env::var("APPDATA").unwrap_or_default());
    load_list(&format!("{base}janelas-excluidas.txt"), true);
    load_list(&format!("{base}jogos.txt"), false); // a lista do Modo Jogo: jogo nunca recebe a DLL
}
/// um app está em tela cheia exclusiva (Direct3D) ou em modo apresentação/jogo: nenhum gancho novo agora
/// QUNS_BUSY vem também quando a janela da frente é a NOSSA mesa ou outra janela do Shell que cobre a tela: aí o
/// gancho nunca entrava nos apps abertos a partir da mesa (issue #248). Janela do próprio Shell na frente não conta.
/// Quando bloqueia, o log diz (uma vez por minuto) o estado e quem está na frente.
fn tela_cheia_exclusiva() -> bool {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ULTIMO: AtomicU64 = AtomicU64::new(0);
    unsafe {
        let Ok(q) = SHQueryUserNotificationState() else { return false };
        if !(q == QUNS_RUNNING_D3D_FULL_SCREEN || q == QUNS_BUSY || q == QUNS_PRESENTATION_MODE) {
            return false;
        }
        let fg = GetForegroundWindow();
        let mut fpid = 0u32;
        if !fg.is_invalid() {
            GetWindowThreadProcessId(fg, Some(&mut fpid));
        }
        if q == QUNS_BUSY && (fg.is_invalid() || fpid == GetCurrentProcessId()) {
            return false;
        }
        let agora = comum::windows::Win32::System::SystemInformation::GetTickCount64();
        if agora - ULTIMO.load(Ordering::Relaxed) > 60000 {
            ULTIMO.store(agora, Ordering::Relaxed);
            log!("janelas: nada novo agora: tela cheia/apresentação (estado {}, frente: {}, processo {fpid})", q.0, class_of(fg));
        }
        true
    }
}
fn cobre_monitor(h: HWND) -> bool {
    unsafe {
        let mut r = RECT::default();
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowRect(h, &mut r).is_err() || !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return false;
        }
        r.left <= mi.rcMonitor.left && r.top <= mi.rcMonitor.top && r.right >= mi.rcMonitor.right && r.bottom >= mi.rcMonitor.bottom
    }
}
fn token_elevado(t: HANDLE) -> Option<bool> {
    unsafe {
        let mut el = TOKEN_ELEVATION::default();
        let mut got = 0u32;
        GetTokenInformation(t, TokenElevation, Some(&mut el as *mut _ as *mut _), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut got).ok()?;
        Some(el.TokenIsElevated != 0)
    }
}
/// o próprio Shell roda como administrador? (aí o gancho entra também nos programas elevados)
fn elevado() -> bool {
    *s().elevado.get_or_insert_with(|| unsafe {
        let mut t = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() {
            return false;
        }
        let r = token_elevado(t).unwrap_or(false);
        let _ = CloseHandle(t);
        r
    })
}
fn class_of(h: HWND) -> String {
    let mut c = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}

/// Os PIDs de todos os processos, em ordem crescente, sem abrir nenhum (bem mais barato que um retrato do toolhelp).
/// Um buffer cheio pode estar truncado: nesse caso, e numa falha, None.
pub(crate) fn pids_abertos() -> Option<Vec<u32>> {
    use comum::windows::Win32::System::ProcessStatus::EnumProcesses;
    let mut pids = vec![0u32; 1024];
    loop {
        let mut usados = 0;
        let bytes = std::mem::size_of_val(pids.as_slice()) as u32;
        if unsafe { EnumProcesses(pids.as_mut_ptr(), bytes, &mut usados) }.is_err() || usados == 0 {
            return None;
        }
        if usados < bytes {
            pids.truncate(usados as usize / std::mem::size_of::<u32>());
            break;
        }
        if pids.len() >= 65536 {
            return None;
        }
        pids.resize(pids.len() * 2, 0);
    }
    pids.sort_unstable();
    Some(pids)
}

// Uma lista de PIDs evita abrir cada processo na thread da interface. Sem a lista
// inteira nunca descarte decisões com base nela.
fn limpar_permissoes(cache: &mut HashMap<u32, Permissao>) {
    let Some(pids) = pids_abertos() else { return };
    // Se o Windows reusou um PID, allowed ainda confere a hora de criação.
    cache.retain(|pid, _| pids.binary_search(pid).is_ok());
    if cache.capacity() > 4 * cache.len().max(32) {
        cache.shrink_to_fit();
    }
}

pub fn recolher_processos() {
    let st = s();
    if st.proc_ok.is_empty() || st.ultima_limpeza_proc.is_some_and(|t| t.elapsed().as_secs() < 60) {
        return;
    }
    st.ultima_limpeza_proc = Some(std::time::Instant::now());
    limpar_permissoes(&mut st.proc_ok);
}

#[test]
fn descarta_pids_encerrados_e_conserva_decisao_do_processo_vivo() {
    let atual = unsafe { GetCurrentProcessId() };
    let mut cache = HashMap::new();
    cache.insert(atual, Permissao { nasc: 42, ok: false, ..Default::default() });
    for i in 0..1024 {
        cache.insert(u32::MAX - i * 4, Permissao::default());
    }
    limpar_permissoes(&mut cache);
    assert_eq!(cache.len(), 1);
    assert_eq!(cache[&atual].nasc, 42);
    assert!(!cache[&atual].ok);
}

/// pode pôr o gancho na janela h (processo pid)? O resultado fica guardado (pelo pid + hora de criação, para um jogo
/// aberto depois com o mesmo número não herdar a permissão de outro programa)
fn allowed(h: HWND, pid: u32, is32: &mut bool) -> Permissao {
    let st = s();
    unsafe {
        let Ok(ph) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            // provavelmente elevado ou protegido: não dá para pôr o gancho
            if !st.proc_ok.contains_key(&pid) {
                st.proc_ok.insert(pid, Permissao::default());
                log!("janelas: processo {pid} fora (não deu para abrir: protegido ou de administrador)");
            }
            return Permissao::default();
        };
        let mut wow = BOOL(0);
        let _ = IsWow64Process(ph, &mut wow);
        *is32 = wow.as_bool();
        let (mut c, mut e, mut k, mut u) = Default::default();
        let nasc = if GetProcessTimes(ph, &mut c, &mut e, &mut k, &mut u).is_ok() { ft(&c) } else { 0 };
        if let Some(p) = st.proc_ok.get_mut(&pid).filter(|p| p.nasc == nasc) {
            let _ = CloseHandle(ph);
            // janela de motor de jogo aparecendo depois (launcher que vira o jogo): o programa sai de vez
            if p.ok && jogos::classe_de_jogo(&class_of(h)) {
                p.ok = false;
                log!("janelas: {} fora (janela de jogo)", p.exe);
                return Permissao::default();
            }
            return p.clone();
        }
        let mut path = [0u16; 1024];
        let mut n = path.len() as u32;
        let path = if QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut n).is_ok() {
            String::from_utf16_lossy(&path[..n as usize])
        } else {
            String::new()
        };
        // apps da Loja: só os de confiança total; os em contêiner (UWP) não carregam a DLL
        let (mut container, mut admin) = (false, false);
        let mut tok = HANDLE::default();
        if OpenProcessToken(ph, TOKEN_QUERY, &mut tok).is_ok() {
            let mut v = 0u32;
            let mut got = 0u32;
            if GetTokenInformation(tok, TokenIsAppContainer, Some(&mut v as *mut _ as *mut _), 4, &mut got).is_ok() {
                container = v != 0;
            }
            if token_elevado(tok) == Some(true) {
                admin = !elevado();
            }
            let _ = CloseHandle(tok);
        } else if GetLastError() == ERROR_ACCESS_DENIED && !elevado() {
            admin = true; // a ficha de um processo elevado não abre daqui
        }
        let _ = CloseHandle(ph);
        let full = path.to_lowercase();
        let exe = full.rsplit('\\').next().unwrap_or("").to_string();
        let mut r = Permissao { nasc, exe: exe.clone(), ok: !full.is_empty() && !container, chromium: false, full: full.clone() };
        let mut por = "";
        // Xbox/jogos da Loja continuam fora (anti-cheat)
        if full.contains("\\windowsapps\\") && (full.contains("microsoft.gaming") || full.contains("xbox")) {
            r.ok = false;
            por = "Xbox";
        }
        if EXCLUDED_EXE.contains(&exe.as_str()) {
            r.ok = false;
        }
        if jogos::barra_de_documentos(&exe) {
            r.ok = false;
            por = "barra de documentos do aplicativo";
        }
        // os apps do WacOS carregam a DLL eles mesmos (ou desenham a própria barra)
        if exe.contains("wacos") {
            r.ok = false;
        }
        // pastas de lojas de jogos: menos o OBS Studio, que também vem pela Steam
        if !jogos::programa_nao_jogo(&path) && EXCLUDED_PATH.iter().any(|e| full.contains(e)) {
            r.ok = false;
        }
        // programa aberto como administrador: o Windows não deixa um Shell sem elevação pôr gancho nele (UIPI)
        if r.ok && admin {
            r.ok = false;
            por = "aberto como administrador: o gancho de um Shell sem elevação não entra";
        }
        if st.extra.iter().any(|e| exe == *e || full.contains(e.as_str())) {
            r.ok = false;
            por = "lista do usuário";
        }
        // jogo, launcher ou anti-cheat (nome, pasta, arquivos ao lado do .exe): nunca
        if r.ok && jogos::programa_de_jogo(&path) {
            r.ok = false;
            por = "marca de jogo";
        }
        if r.ok && jogos::classe_de_jogo(&class_of(h)) {
            r.ok = false;
            por = "janela de motor de jogo";
        }
        r.chromium = r.ok && jogos::programa_chromium(&path);
        // janela sem borda cobrindo o monitor de um programa que não é navegador: jogo em "tela cheia sem borda"
        let sty = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        if r.ok && !r.chromium && IsWindowVisible(h).as_bool() && !sty.contains(WS_CAPTION) && cobre_monitor(h) {
            r.ok = false;
            por = "tela cheia sem borda";
        }
        st.proc_ok.insert(pid, r.clone());
        if r.ok {
            log!("janelas: barra do Mac em {exe}{}", if r.chromium { " (Chromium/Electron)" } else { "" });
        } else if !por.is_empty() {
            log!("janelas: {exe} fora ({por})");
        }
        r
    }
}
/// 1: barra de título do Windows; 2: barra própria (só vale para Chromium/Electron); 0: não
fn candidate(h: HWND) -> i32 {
    unsafe {
        if !IsWindow(h).as_bool() || GetAncestor(h, GA_ROOT) != h || !IsWindowVisible(h).as_bool() {
            return 0;
        }
        let st = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if st.contains(WS_CHILD) || ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) || ex.contains(WS_EX_TRANSPARENT) {
            return 0;
        }
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        let mut c = POINT::default();
        let _ = ClientToScreen(h, &mut c);
        let cls = class_of(h);
        // com o ajuste "botões do Mac em apps com barra própria" ligado, as famílias de jogos::classe_barra_propria
        // (Bloco de Notas, Office, Firefox, WinUI 3) contam como barra própria mesmo com WS_CAPTION: o atalho da
        // barra do Windows abaixo as pegava antes e o ajuste nunca as alcançava
        if st.contains(WS_CAPTION) && c.y - wr.top >= 18
            && !(shell::setting("barra_mac_propria", "0") == "1" && jogos::classe_barra_propria(&cls))
        {
            return 1; // barra de título do Windows (a DLL confere de novo, com o DPI do programa)
        }
        // barra própria (Chrome, Discord, Electron; e as famílias de jogos::classe_barra_propria: WinUI 3,
        // Bloco de Notas, Office, Firefox/Zen)
        if cls == "MozillaDialogClass" && !ex.contains(WS_EX_NOACTIVATE) && !ex.contains(WS_EX_TOPMOST) && wr.right - wr.left >= 400 && wr.bottom - wr.top >= 300 {
            return 2; // Zen Settings (dialogo com barra própria, resizable=no)
        }
        if cls != "Chrome_WidgetWin_1" && cls != jogos::CLASSE_GPUI && !jogos::classe_barra_propria(&cls) {
            return 0;
        }
        if st.contains(WS_THICKFRAME) && st.contains(WS_MAXIMIZEBOX) && !ex.contains(WS_EX_NOACTIVATE) && wr.right - wr.left >= 300 && wr.bottom - wr.top >= 200 {
            return 2;
        }
        0
    }
}
fn host32() -> Option<HWND> {
    unsafe { FindWindowExW(HWND_MESSAGE, None, w!("MacJanela32Host"), None).ok().filter(|h| !h.0.is_null()) }
}
/// põe o gancho na thread `tid` da janela `h` (64 bits direto; 32 bits pelo hospedeiro, esperando a resposta)
fn hook(h: HWND, tid: u32, is32: bool, onde: &str) {
    let st = s();
    unsafe {
        if is32 {
            let Some(host) = host32() else { return };
            if st.cheio32 {
                return;
            }
            let mut r = 0usize;
            if SendMessageTimeoutW(host, HOST_HOOK, WPARAM(tid as usize), LPARAM(h.0 as isize), SMTO_ABORTIFHUNG, 200, Some(&mut r)).0 == 0 {
                return;
            }
            if r != 0 {
                gancho_falhou(tid, r as u32, onde, true);
                return;
            }
            st.hooks32.insert(tid);
            st.nasc.insert(tid, nasc_thread(tid));
            return;
        }
        // Erro 126: o Windows guarda no máximo 32 DLLs de gancho diferentes. NUNCA cair para a DLL sem cópia: um programa
        // com uma versão antiga carregada pelo mesmo caminho recebe o endereço do gancho da versão nova e trava
        match SetWindowsHookExW(WH_GETMESSAGE, st.proc_, HINSTANCE(st.dll.0), tid) {
            Ok(hk) => {
                st.hooks.insert(tid, hk);
                st.nasc.insert(tid, nasc_thread(tid));
                let _ = PostMessageW(h, WM_NULL, WPARAM(0), LPARAM(0)); // a thread processa uma mensagem e a DLL entra
            }
            Err(e) => gancho_falhou(tid, (e.code().0 as u32) & 0xFFFF, onde, false),
        }
    }
}
fn consider(h: HWND) {
    if s().proc_.is_none() {
        return;
    }
    let tipo = candidate(h);
    let tem_barra = tem_barra_mac(h);
    if tipo == 0 && !tem_barra {
        return;
    }
    let mut pid = 0u32;
    let tid = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if tid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return;
    }
    let mut is32 = false;
    let permissao = if tem_barra {
        let pm = allowed(h, pid, &mut is32);
        if jogos::barra_de_documentos(&pm.exe) {
            unsafe {
                let undo = RegisterWindowMessageW(w!("MacJanelaDesfazer"));
                let _ = undo_cb(h, LPARAM(undo as isize));
            }
            return;
        }
        Some(pm)
    } else {
        None
    };
    if tipo == 0 {
        return;
    }
    if ja_tem(tid) {
        unsafe {
            let _ = PostMessageW(h, WM_NULL, WPARAM(0), LPARAM(0));
        }
        return;
    }
    if s().cheio {
        return; // tabela de ganchos cheia: nada novo agora
    }
    if tela_cheia_exclusiva() {
        // jogo/apresentação em tela cheia (ou o Windows dizendo "ocupado" por causa de uma janela sempre por cima): a
        // janela fica numa fila e é tentada de novo a cada 3 s. Antes ela só ganhava a barra quando recebia o foco: o
        // Shell reiniciado nessa hora deixava todos os apps sem a barra do Mac (a barra "sumia")
        adiar(h);
        return;
    }
    let pm = permissao.unwrap_or_else(|| allowed(h, pid, &mut is32));
    if !propria_ok(h, tipo, &pm) {
        return;
    }
    hook(h, tid, is32, "ao mostrar");
}
static ADIADAS: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());
static ADIADAS_TIMER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
fn adiar(h: HWND) {
    let mut v = ADIADAS.lock().unwrap_or_else(|e| e.into_inner());
    if !v.contains(&(h.0 as isize)) && v.len() < 256 {
        v.push(h.0 as isize);
    }
    if ADIADAS_TIMER.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        let t = unsafe { SetTimer(None, 0, 3000, Some(adiadas_tick)) };
        ADIADAS_TIMER.store(t, std::sync::atomic::Ordering::Relaxed);
    }
}
unsafe extern "system" fn adiadas_tick(_: HWND, _: u32, _: usize, _: u32) {
    if tela_cheia_exclusiva() {
        return; // ainda ocupado: a fila espera
    }
    let t = ADIADAS_TIMER.swap(0, std::sync::atomic::Ordering::Relaxed);
    if t != 0 {
        let _ = KillTimer(None, t);
    }
    let v = std::mem::take(&mut *ADIADAS.lock().unwrap_or_else(|e| e.into_inner()));
    for h in v {
        consider(HWND(h as *mut _));
    }
}
/// pode pôr o gancho: barra do Windows (tipo 1) no programa permitido; barra própria (tipo 2) no Chromium ou nas classes
/// de jogos::classe_barra_propria (com barra_mac_propria=1 ou cantos_ao_maximizar=1). O ApplicationFrameHost (quadro de
/// todos os apps UWP) fica fora da DLL (desde 07/12/2026 também com os botões Mac experimentais ligados, barra_mac_propria=1)
fn propria_ok(h: HWND, tipo: i32, pm: &Permissao) -> bool {
    if tipo != 2 {
        return pm.ok;
    }
    let cls = class_of(h);
    if cls == "Chrome_WidgetWin_1" {
        return pm.ok && pm.chromium;
    }
    if cls == jogos::CLASSE_GPUI {
        return pm.ok && jogos::discord_phoenix(&cls, &pm.exe) && shell::setting("barra_mac_propria", "0") == "1";
    }
    if cls == "MozillaDialogClass" {
        return pm.ok && pm.exe == "zen.exe" && shell::setting("barra_mac_propria", "0") == "1";
    }
    let precisa = shell::setting("barra_mac_propria", "0") == "1"
        || shell::setting(comum::ampliacao::CANTOS_AO_MAXIMIZAR, "0") == "1";
    if !jogos::classe_barra_propria(&cls) || !precisa {
        return false;
    }
    // UWP (Configurações do Windows, 07/12/2026): os botões do Windows são desenhados pelo ApplicationFrameHost na
    // ApplicationFrameTitleBarWindow, por cima da faixa filha (os dois conjuntos juntos, os do Mac em cima do título e
    // uma linha azul antes do minimizar). O quadro UWP fica com a barra do Windows
    if cls == "ApplicationFrameWindow" {
        return false;
    }
    pm.ok
}
unsafe extern "system" fn on_event(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj == OBJID_WINDOW.0 && !h.0.is_null() {
        consider(h);
    }
}
/// janela de app criada (ainda escondida): o gancho entra já, para a DLL estar lá quando ela aparecer (a primeira
/// janela de um app recém-aberto aparecia sem a animação de abrir)
unsafe extern "system" fn on_create(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    let st = s();
    if obj != OBJID_WINDOW.0 || h.0.is_null() || st.proc_.is_none() || GetAncestor(h, GA_ROOT) != h {
        return;
    }
    let sty = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
    let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
    if sty.contains(WS_CHILD) || (ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE)) || !(sty.contains(WS_CAPTION) || sty.contains(WS_THICKFRAME)) {
        return;
    }
    let mut pid = 0u32;
    let tid = GetWindowThreadProcessId(h, Some(&mut pid));
    if tid == 0 || pid == GetCurrentProcessId() || ja_tem(tid) || tela_cheia_exclusiva() || st.cheio {
        return;
    }
    // sem a barra do Windows: só a janela do Chromium/Electron (as outras barras próprias entram ao aparecer)
    let propria = !sty.contains(WS_CAPTION);
    if propria && class_of(h) != "Chrome_WidgetWin_1" {
        return;
    }
    let mut is32 = false;
    let pm = allowed(h, pid, &mut is32);
    if !pm.ok || (propria && !pm.chromium) {
        return;
    }
    hook(h, tid, is32, "na criação");
}
/// as cópias da WacOSWindow.dll ficam em bin\janelas. Até 01/12/2026 ficavam em bin\obj\mj com nome em hexadecimal, e
/// a carregadora também era copiada para lá com o hash do conteúdo no nome (WacOSGancho-<hash>.dll): DLL pequena, sem
/// assinatura, com nome aleatório, criada em tempo de execução numa pasta "obj" e posta em todos os programas: o
/// Microsoft Defender marcou uma delas como Trojan:Win32/Malgent (falso positivo). As cópias velhas saem daqui (as
/// presas em algum programa ficam até ele fechar).
fn copias_dir() -> String {
    let d = format!("{}\\janelas", shell::dir());
    let _ = std::fs::create_dir_all(&d);
    let velha = format!("{}\\obj\\mj", shell::dir());
    if let Ok(rd) = std::fs::read_dir(&velha) {
        for e in rd.flatten() {
            let _ = std::fs::remove_file(e.path());
        }
        let _ = std::fs::remove_dir(&velha);
        let _ = std::fs::remove_dir(format!("{}\\obj", shell::dir()));
    }
    d
}
/// a carregadora (WacOSGancho.dll) entra no gancho com o nome fixo de bin\, sem cópia: ela é a de rust-teste\gancho
/// (determinística, muda quase nunca) e só lê no mapa qual WacOSWindow usar, então o caminho no gancho é sempre o mesmo e não gasta
/// outro lugar da tabela de ganchos. Presa em algum programa, o WacOSSetup a renomeia para a pasta de antigos e copia a
/// nova (copy_one), e os programas que já têm a velha continuam com ela, que lê o mesmo mapa.
fn carregadora(file: &str) -> String {
    let p = format!("{}\\{file}", shell::dir());
    if std::path::Path::new(&p).exists() {
        p
    } else {
        String::new()
    }
}
/// cópia com nome próprio em bin\janelas (pela data do arquivo, legível: WacOSWindow-20261201-215518-123.dll): os apps
/// que já têm uma versão antiga presa carregam esta como outro módulo; reabrir o Shell reaproveita a mesma cópia
fn own_copy(file: &str, prefix: &str) -> String {
    let copies = copias_dir();
    let src = format!("{}\\{file}", shell::dir());
    let mut fa = WIN32_FILE_ATTRIBUTE_DATA::default();
    if unsafe { GetFileAttributesExW(pc(&wz(&src)), GetFileExInfoStandard, &mut fa as *mut _ as *mut _) }.is_err() {
        return String::new();
    }
    let mut t = comum::windows::Win32::Foundation::SYSTEMTIME::default();
    if unsafe { comum::windows::Win32::System::Time::FileTimeToSystemTime(&fa.ftLastWriteTime, &mut t) }.is_err() {
        return String::new();
    }
    let name = format!("{prefix}-{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}.dll", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
    if let Ok(rd) = std::fs::read_dir(&copies) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.to_lowercase().starts_with(&format!("{}-", prefix.to_lowercase())) && n.to_lowercase().ends_with(".dll") && !n.eq_ignore_ascii_case(&name) {
                let _ = std::fs::remove_file(e.path()); // as em uso ficam
            }
        }
    }
    let copy = format!("{copies}\\{name}");
    if !std::path::Path::new(&copy).exists() && std::fs::copy(&src, &copy).is_err() {
        return String::new();
    }
    copy
}
/// o SID (texto) do usuário deste processo, para o descritor do mapa do gancho
fn sid_do_usuario() -> Option<String> {
    use comum::windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        // TOKEN_USER tem um ponteiro: buffer alinhado, com lugar para o SID que vem depois da estrutura
        let mut buf = [0usize; 256 / std::mem::size_of::<usize>()];
        let mut got = 0u32;
        let ok = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as *mut _), std::mem::size_of_val(&buf) as u32, &mut got).is_ok();
        let _ = CloseHandle(tok);
        if !ok {
            return None;
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_w = PWSTR::null();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid_w).is_err() || sid_w.is_null() {
            return None;
        }
        let s_ = sid_w.to_string().ok();
        let _ = LocalFree(HLOCAL(sid_w.0 as *mut _));
        s_
    }
}
/// chama `f` com os atributos de segurança do SDDL (nulo se o SDDL não converter: o descritor padrão)
unsafe fn com_sddl<R>(sddl: &str, f: impl FnOnce(*const SECURITY_ATTRIBUTES) -> R) -> R {
    use comum::windows::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    let wide = wz(sddl);
    let mut psd = PSECURITY_DESCRIPTOR::default();
    if ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(wide.as_ptr()), SDDL_REVISION_1, &mut psd, None).is_ok() && !psd.0.is_null() {
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: psd.0, bInheritHandle: false.into() };
        let out = f(&sa);
        let _ = LocalFree(HLOCAL(psd.0));
        out
    } else {
        f(std::ptr::null())
    }
}
fn put(dst: &mut [u16; 520], s_: &str) {
    let v: Vec<u16> = s_.encode_utf16().take(519).collect();
    dst[..v.len()].copy_from_slice(&v);
    dst[v.len()] = 0;
}
fn tem_barra_mac(h: HWND) -> bool {
    unsafe { !GetPropW(h, w!("MacJanela")).is_invalid() || !GetPropW(h, w!("MacJanelaLeve")).is_invalid() }
}
unsafe extern "system" fn undo_cb(h: HWND, l: LPARAM) -> BOOL {
    if tem_barra_mac(h) || !GetPropW(h, w!("WacOSZoomWindow")).is_invalid() {
        let _ = PostMessageW(h, l.0 as u32, WPARAM(0), LPARAM(0));
    }
    TRUE
}
unsafe extern "system" fn undo_send_cb(h: HWND, l: LPARAM) -> BOOL {
    if tem_barra_mac(h) || !GetPropW(h, w!("WacOSZoomWindow")).is_invalid() {
        let r = SendMessageTimeoutW(h, l.0 as u32, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 300, None);
        // um programa ocupado não respondia a tempo e ficava com os botões do Mac depois de o WacOS fechar: o pedido fica
        // na fila dele (a DLL continua carregada lá) e é atendido quando ele voltar
        if r.0 == 0 {
            let _ = PostMessageW(h, l.0 as u32, WPARAM(0), LPARAM(0));
            log!("janelas: uma janela não respondeu ao desfazer a barra: pedido deixado na fila dela");
        }
    }
    TRUE
}
unsafe extern "system" fn consider_cb(h: HWND, _: LPARAM) -> BOOL {
    consider(h);
    TRUE
}
fn hook_proc(m: HMODULE) -> HOOKPROC {
    unsafe { GetProcAddress(m, s!("GetMsgProc")).map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT>(f)) }
}
fn load(path: &str) -> HMODULE {
    unsafe { LoadLibraryW(pc(&wz(path))).unwrap_or_default() }
}
/// abre a DLL como imagem executável, sem carregar (o código dela não roda): é nessa hora que o antivírus confere um
/// arquivo novo, e quem abre primeiro espera. O Microsoft Defender segura até ~10 s consultando a nuvem. Sem isto, quem
/// esperava era a thread da interface de cada app, dentro da carregadora: depois de uma versão nova o Helium e o Claude
/// pararam 10 s, e o Discord novo não voltou mais (provavelmente o vigia dele suspendeu a thread no meio da espera; 15/12/2026)
fn conferir(path: &str) -> bool {
    unsafe {
        let Ok(f) = CreateFileW(pc(&wz(path)), (FILE_GENERIC_READ | FILE_GENERIC_EXECUTE).0, FILE_SHARE_READ | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) else {
            return false;
        };
        let mut ok = false;
        if let Ok(m) = CreateFileMappingW(f, None, PAGE_EXECUTE_READ | SEC_IMAGE, 0, 0, PCWSTR::null()) {
            let v = MapViewOfFile(m, FILE_MAP_READ | FILE_MAP_EXECUTE, 0, 0, 0);
            if !v.Value.is_null() {
                ok = true;
                let _ = UnmapViewOfFile(v);
            }
            let _ = CloseHandle(m);
        }
        let _ = CloseHandle(f);
        ok
    }
}
pub fn start() {
    let st = s();
    if !st.dll.is_invalid() || st.conferindo || st.parado {
        return;
    }
    unsafe {
        // só as barras, sem o Shell (WacOSTitleBars.exe): o Shell assume. Fechar devolve as janelas ao Windows e o gancho
        // daqui entra logo depois (esperando ele sair: dois ganchos na mesma thread não)
        if let Ok(only) = FindWindowW(w!("WacOSBarrasDeTitulo"), None) {
            let mut pid = 0u32;
            GetWindowThreadProcessId(only, Some(&mut pid));
            if pid != GetCurrentProcessId() {
                let ph = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
                let _ = PostMessageW(only, WM_CLOSE, WPARAM(0), LPARAM(0));
                if let Ok(ph) = ph {
                    WaitForSingleObject(ph, 3000);
                    let _ = CloseHandle(ph);
                }
                log!("janelas: WacOSTitleBars fechado (o Shell assume as barras)");
            }
        }
        let undo = RegisterWindowMessageW(w!("MacJanelaDesfazer"));
        // --sem-janelas (teste da edição em Rust no PC): o Shell roda sem pôr a DLL nos programas dos outros
        if comum::tem_arg("--sem-janelas") {
            log!("janelas: --sem-janelas, nenhuma DLL nos programas");
            return;
        }
        if shell::setting("janelas_mac", "1") != "1" {
            // desligado: o Shell anterior pode ter saído reiniciando (sem desfazer): as janelas voltam ao Windows agora
            sincronizar_zen();
            let _ = EnumWindows(Some(undo_cb), LPARAM(undo as isize));
            return;
        }
        let copy = own_copy(DLL_WINDOW, "WacOSWindow");
        // sem cópia própria, nada de gancho: o mesmo caminho com outra versão trava os programas
        if copy.is_empty() {
            log!("janelas: não deu para copiar {DLL_WINDOW}");
            return;
        }
        let mut wow = [0u16; 260];
        let tem32 = GetSystemWow64DirectoryW(Some(&mut wow)) > 0;
        let wow = from_w(&wow);
        let copy32 = if tem32 { own_copy(DLL_WINDOW32, "WacOSWindow32") } else { String::new() };
        // a versão nova só vai para os apps depois de conferida pelo antivírus, numa thread daqui. Até lá eles continuam
        // com a que têm, e as janelas novas esperam (o EnumWindows do fim pega todas)
        let copias = [copy.clone(), copy32.clone()];
        if st.conferidas != copias {
            st.conferindo = true;
            std::thread::spawn(move || {
                let t = std::time::Instant::now();
                let mal: Vec<&String> = copias.iter().filter(|c| !c.is_empty() && !conferir(c)).collect();
                let ms = t.elapsed().as_millis();
                if ms > 500 || !mal.is_empty() {
                    log!("janelas: conferência das DLLs em {ms} ms{}", if mal.is_empty() { String::new() } else { format!(", sem abrir: {mal:?}") });
                }
                let copias = copias.clone();
                shell::na_interface(Box::new(move || {
                    let st = s();
                    st.conferindo = false;
                    st.conferidas = copias;
                    start();
                }));
            });
            return;
        }
        let gancho = carregadora(DLL_GANCHO);
        let gancho32 = if tem32 { carregadora(DLL_GANCHO32) } else { String::new() };
        if st.mapa_h.is_invalid() {
            // a secção é partilhada por todos os apps enganchados. Sem um descritor próprio, ela nasce com a DACL padrão
            // do token do Shell (controlo total para o utilizador) e SEM rótulo de integridade: qualquer processo do mesmo
            // utilizador — até de integridade Baixa / AppContainer — podia abri-la para escrita e reescrever o caminho da
            // DLL, e a carregadora dava-lhe LoadLibrary dentro dos outros apps. Aqui restringimos a escrita a SYSTEM e ao
            // próprio utilizador, com DACL protegida (sem herança) e rótulo obrigatório Médio com "no-write-up" (nada abaixo
            // de Médio escreve). O mesmo utilizador em integridade Média ainda alcança a secção — esse caso fecha-se na
            // conferência de caminho da WacOSGancho.dll (gancho/src/lib.rs::carrega_valido), que é a defesa principal.
            let sddl = match sid_do_usuario() {
                Some(sid) => format!("D:P(A;;GA;;;SY)(A;;GA;;;{sid})S:(ML;;NW;;;ME)"),
                None => "D:P(A;;GA;;;SY)(A;;GA;;;OW)S:(ML;;NW;;;ME)".to_string(),
            };
            let criada = com_sddl(&sddl, |sa| {
                let attrs = if sa.is_null() { None } else { Some(sa) };
                unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, attrs, PAGE_READWRITE, 0, std::mem::size_of::<GanchoMapa>() as u32, w!("Local\\WacOSGanchoMapa1")) }
            });
            if let Ok(m) = criada {
                st.mapa_h = m;
                st.mapa = MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, std::mem::size_of::<GanchoMapa>()).Value as usize;
            }
        }
        if st.mapa != 0 && !gancho.is_empty() {
            let mp = &mut *(st.mapa as *mut GanchoMapa);
            mp.tamanho = std::mem::size_of::<GanchoMapa>() as u32;
            put(&mut mp.real64, &copy);
            put(&mut mp.real32, &copy32);
            put(&mut mp.gancho32, &gancho32);
            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
            let gen_ = &*(std::ptr::addr_of_mut!(mp.gen) as *const std::sync::atomic::AtomicI32);
            let mut g = gen_.load(std::sync::atomic::Ordering::SeqCst).wrapping_add(1);
            if g == 0 {
                g = 1; // 0 = "ainda nada" para a carregadora
            }
            gen_.store(g, std::sync::atomic::Ordering::SeqCst);
            st.dll = load(&gancho);
            st.proc_ = if st.dll.is_invalid() { None } else { hook_proc(st.dll) };
            if st.proc_.is_some() {
                log!("janelas: gancho pela carregadora {} (barras: {})", gancho.rsplit('\\').next().unwrap_or(""), copy.rsplit('\\').next().unwrap_or(""));
            }
        }
        if st.proc_.is_none() {
            // sem a carregadora (instalação antiga): o jeito de antes, a própria WacOSWindow.dll no gancho
            st.dll = load(&copy);
            st.proc_ = if st.dll.is_invalid() { None } else { hook_proc(st.dll) };
            if st.mapa != 0 {
                let mp = &mut *(st.mapa as *mut GanchoMapa);
                mp.real64[0] = 0;
                mp.gancho32[0] = 0;
                let gen_ = &*(std::ptr::addr_of_mut!(mp.gen) as *const std::sync::atomic::AtomicI32);
                gen_.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            log!("janelas: sem a carregadora {DLL_GANCHO}: gancho direto (cada versão nova gasta um lugar da tabela)");
        }
        if st.proc_.is_none() {
            log!("janelas: {DLL_WINDOW} não encontrada");
            return;
        }
        load_extra();
        sincronizar_zen();
        // programas de 32 bits: a DLL de 32 bits fica no rundll32.exe de 32 bits do Windows (entrada WacOSHost), que recebe
        // os pedidos de gancho pela janela "MacJanela32Host". Numa thread: abrir o processo e esperar ele ficar pronto
        // parou a interface 2,9 s ao iniciar com o disco ocupado (issue #32)
        if tem32 && host32().is_none() && !copy32.is_empty() {
            let cmd = format!("\"{wow}\\rundll32.exe\" \"{copy32}\",WacOSHost");
            std::thread::spawn(move || {
                let mut c = wz(&cmd);
                let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
                let mut pi = PROCESS_INFORMATION::default();
                if CreateProcessW(None, PWSTR(c.as_mut_ptr()), None, None, false, PROCESS_CREATION_FLAGS(0), None, None, &si, &mut pi).is_err() {
                    return;
                }
                WaitForInputIdle(pi.hProcess, 5000);
                let _ = CloseHandle(pi.hProcess);
                let _ = CloseHandle(pi.hThread);
                shell::na_interface(Box::new(|| {
                    if s().proc_.is_some() {
                        let _ = EnumWindows(Some(consider_cb), LPARAM(0));
                    }
                }));
            });
        }
        st.ev = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        st.ev_create = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_CREATE, None, Some(on_create), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        st.ev_frente = [
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS),
            SetWinEventHook(EVENT_OBJECT_UNCLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS),
        ];
        let _ = EnumWindows(Some(consider_cb), LPARAM(0));
    }
}
/// Ajustes > "Sem os botões do Mac" mudou o janelas-excluidas.txt (mensagem ShellJanelasExcluidas): relê a lista.
/// Programa que entrou nela perde a barra já (MacJanelaDesfazer nas janelas dele; a DLL para de pegar janelas novas
/// naquele processo); programa que saiu volta a ser avaliado, mas a barra só aparece nas janelas que ele abrir
/// depois (reabrir o programa garante: a DLL que se desfez não volta sozinha)
pub fn lista_mudou() {
    let st = s();
    let velha = st.extra.clone();
    load_extra();
    sincronizar_zen();
    if st.proc_.is_none() {
        return;
    }
    let na = |l: &[String], p: &Permissao| l.iter().any(|e| p.exe == *e || p.full.contains(e.as_str()));
    let nova = st.extra.clone();
    let mut tirar: Vec<u32> = Vec::new();
    st.proc_ok.retain(|pid, p| {
        if p.ok && na(&nova, p) {
            log!("janelas: {} fora (lista do usuário, agora)", p.exe);
            tirar.push(*pid);
            p.ok = false;
            return true;
        }
        // saiu da lista: esquece a decisão, a próxima janela dele é avaliada de novo
        !(!p.ok && na(&velha, p) && !na(&nova, p))
    });
    if tirar.is_empty() {
        unsafe {
            let _ = EnumWindows(Some(consider_cb), LPARAM(0));
        }
        return;
    }
    unsafe extern "system" fn tirar_cb(h: HWND, l: LPARAM) -> BOOL {
        let (pids, undo) = &*(l.0 as *const (Vec<u32>, u32));
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if pids.contains(&pid) {
            let _ = undo_cb(h, LPARAM(*undo as isize));
        }
        TRUE
    }
    unsafe {
        let par = (tirar, RegisterWindowMessageW(w!("MacJanelaDesfazer")));
        let _ = EnumWindows(Some(tirar_cb), LPARAM(&par as *const _ as isize));
        let _ = EnumWindows(Some(consider_cb), LPARAM(0));
    }
}
pub fn foreground(h: HWND) {
    consider(h);
    recolher_processos(); // também no WacOSTitleBars, que não tem o timer do Shell
}
pub fn manter_ao_reiniciar() {
    s().manter = true;
}
fn soltar() {
    let st = s();
    for (_, hk) in st.hooks.drain() {
        unsafe {
            let _ = UnhookWindowsHookEx(hk);
        }
    }
    st.hooks32.clear();
    st.nasc.clear();
    st.proc_ok.clear();
    st.ultima_limpeza_proc = None;
    if let Some(host) = host32() {
        unsafe {
            let _ = PostMessageW(host, HOST_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    st.proc_ = None;
    st.dll = HMODULE::default(); // a DLL fica carregada (presa) no nosso processo também
}
pub fn stop() {
    let st = s();
    st.parado = true;
    if st.dll.is_invalid() {
        return;
    }
    unsafe {
        if !st.ev.is_invalid() {
            let _ = UnhookWinEvent(st.ev);
            st.ev = HWINEVENTHOOK::default();
        }
        if !st.ev_create.is_invalid() {
            let _ = UnhookWinEvent(st.ev_create);
            st.ev_create = HWINEVENTHOOK::default();
        }
        for e in st.ev_frente.iter_mut() {
            if !e.is_invalid() {
                let _ = UnhookWinEvent(*e);
                *e = HWINEVENTHOOK::default();
            }
        }
    }
    // Reiniciando (ShellReiniciar): a DLL fica carregada nos apps e continua cuidando das janelas; o Shell novo assume
    if st.manter {
        log!("janelas: reiniciando: as janelas ficam com a barra do Mac (o Shell novo assume)");
        soltar();
        return;
    }
    // devolve o visual do Windows a todas as janelas transformadas (a DLL desfaz na thread de cada uma)
    unsafe {
        let undo = RegisterWindowMessageW(w!("MacJanelaDesfazer"));
        let _ = EnumWindows(Some(undo_send_cb), LPARAM(undo as isize));
    }
    soltar();
}

// ---- Integração opcional do Zen Browser (userChrome.css + user.js): esconde os botões do Windows no topo direito
// (evitando que a faixa cubra a página web) e reserva espaço à esquerda para os semáforos do Mac na janela principal,
// no Compact Mode e na janela de Zen Settings. Só altera blocos delimitados por marcadores e reverte ao desligar.
const ZEN_JS_INI: &str = "// WACOS-ZEN-TITLEBAR-START";
const ZEN_JS_FIM: &str = "// WACOS-ZEN-TITLEBAR-END";
const ZEN_CSS_INI: &str = "/* WACOS-ZEN-TITLEBAR-START */";
const ZEN_CSS_FIM: &str = "/* WACOS-ZEN-TITLEBAR-END */";

const ZEN_USER_JS: &str = r#"// WACOS-ZEN-TITLEBAR-START
user_pref("zen.view.experimental-no-window-controls", false);
user_pref("toolkit.legacyUserProfileCustomizations.stylesheets", true);
// WACOS-ZEN-TITLEBAR-END"#;

const ZEN_USER_CHROME: &str = r#"/* WACOS-ZEN-TITLEBAR-START */
#main-window .titlebar-buttonbox-container,
#zen-settings-window .titlebar-buttonbox-container {
  display: none !important;
}

#main-window:not([inDOMFullscreen="true"]):not([zen-right-side="true"]) #zen-sidebar-top-buttons {
  box-sizing: border-box !important;
  max-width: 100% !important;
  overflow: hidden !important;
  padding-inline-start: 66px !important;
  -moz-window-dragging: drag !important;
  --toolbarbutton-inner-padding: 4px !important;
  --toolbarbutton-outer-padding: 1px !important;
}

#main-window[zen-compact-mode="true"]:not([customizing]):not([inDOMFullscreen="true"])
  #navigator-toolbox:not([zen-has-hover]):not([zen-user-show]):not([zen-has-empty-tab]):not([flash-popup]):not([has-popup-menu]):not([movingtab]):not([zen-compact-mode-active])
  #zen-sidebar-top-buttons {
  -moz-window-dragging: no-drag !important;
}

#main-window[zen-single-toolbar="true"]:not([inDOMFullscreen="true"]) #zen-sidebar-top-buttons {
  --zen-toolbar-height: 38px !important;
}

#main-window[zen-single-toolbar="true"]:not([inDOMFullscreen="true"]) #zen-sidebar-top-buttons .toolbarbutton-1 {
  padding: 0 1px !important;
  min-width: 24px !important;
}

#main-window:not([inDOMFullscreen="true"])[zen-right-side="true"] #zen-appcontent-navbar-wrapper {
  padding-inline-start: 66px !important;
  -moz-window-dragging: drag !important;
}

#main-window[zen-little-window]:not([zen-little-window-urlbar-only]):not([inDOMFullscreen="true"]) #nav-bar {
  box-sizing: border-box !important;
  padding-inline: 68px 8px !important;
  -moz-window-dragging: drag !important;
}

#main-window[zen-little-window]:not([zen-little-window-urlbar-only]):not([inDOMFullscreen="true"]) #zen-little-window-open-in-space,
#main-window[zen-little-window]:not([zen-little-window-urlbar-only]):not([inDOMFullscreen="true"]) #nav-bar toolbarbutton {
  -moz-window-dragging: no-drag !important;
}

#zen-settings-window #zen-settings-sidebar {
  padding-top: 44px !important;
  -moz-window-dragging: drag !important;
}
/* WACOS-ZEN-TITLEBAR-END */"#;

fn aplicar_bloco_marcado(orig: &str, ini: &str, fim: &str, bloco: Option<&str>) -> String {
    let norm = orig.replace("\r\n", "\n");
    let sem_bloco = if let Some(s) = norm.find(ini) {
        if let Some(rel_e) = norm[s..].find(fim) {
            let e = s + rel_e + fim.len();
            let antes = norm[..s].trim_end_matches('\n');
            let depois = norm[e..].trim_start_matches('\n');
            match (antes.is_empty(), depois.is_empty()) {
                (true, true) => String::new(),
                (true, false) => depois.to_string(),
                (false, true) => antes.to_string(),
                (false, false) => format!("{antes}\n\n{depois}"),
            }
        } else {
            norm.trim_end_matches('\n').to_string()
        }
    } else {
        norm.trim_end_matches('\n').to_string()
    };
    match bloco {
        Some(b) => {
            if sem_bloco.is_empty() {
                format!("{b}\n")
            } else {
                format!("{sem_bloco}\n\n{b}\n")
            }
        }
        None => {
            if sem_bloco.is_empty() {
                String::new()
            } else {
                format!("{sem_bloco}\n")
            }
        }
    }
}

fn atualizar_arquivo_zen(caminho: &std::path::Path, ini: &str, fim: &str, bloco: Option<&str>) {
    let existia = caminho.exists();
    if bloco.is_none() && !existia {
        return;
    }
    let orig = if existia { std::fs::read_to_string(caminho).unwrap_or_default() } else { String::new() };
    let novo = aplicar_bloco_marcado(&orig, ini, fim, bloco);
    if novo == orig.replace("\r\n", "\n") {
        return;
    }
    if novo.is_empty() {
        let _ = std::fs::remove_file(caminho);
        return;
    }
    if let Some(pai) = caminho.parent() {
        let _ = std::fs::create_dir_all(pai);
    }
    let _ = std::fs::write(caminho, novo);
}

pub fn sincronizar_zen() {
    let excluido = s().extra.iter().any(|e| e == "zen.exe" || e.contains("zen.exe"));
    let ativo = shell::setting("janelas_mac", "1") == "1" && shell::setting("barra_mac_propria", "0") == "1" && !excluido;
    let Some(appdata) = std::env::var_os("APPDATA") else { return };
    let profiles = std::path::PathBuf::from(appdata).join("zen").join("Profiles");
    let Ok(rd) = std::fs::read_dir(&profiles) else { return };
    for entry in rd.flatten() {
        let dir = entry.path();
        if !dir.is_dir() || !dir.join("prefs.js").exists() {
            continue;
        }
        atualizar_arquivo_zen(&dir.join("user.js"), ZEN_JS_INI, ZEN_JS_FIM, if ativo { Some(ZEN_USER_JS) } else { None });
        atualizar_arquivo_zen(&dir.join("chrome").join("userChrome.css"), ZEN_CSS_INI, ZEN_CSS_FIM, if ativo { Some(ZEN_USER_CHROME) } else { None });
    }
}

#[cfg(test)]
mod zen_tests {
    use super::*;

    #[test]
    fn navicat_esta_excluido_da_barra_do_mac() {
        assert!(EXCLUDED_EXE.contains(&"navicat.exe"));
    }

    #[test]
    fn kakaotalk_esta_excluido_da_barra_do_mac() {
        assert!(EXCLUDED_EXE.contains(&"kakaotalkui.exe"));
    }

    #[test]
    fn adobe_acrobat_e_photoshop_estao_excluidos_da_barra_do_mac() {
        for exe in ["acrobat.exe", "acrord32.exe", "photoshop.exe"] {
            assert!(EXCLUDED_EXE.contains(&exe), "{exe}");
        }
    }

    #[test]
    fn insere_atualiza_e_remove_preservando_conteudo_do_usuario() {
        let user_css = ".custom-rule { color: red; }\n";
        let com_bloco = aplicar_bloco_marcado(user_css, ZEN_CSS_INI, ZEN_CSS_FIM, Some(ZEN_USER_CHROME));
        assert!(com_bloco.contains(".custom-rule { color: red; }"));
        assert!(com_bloco.contains(ZEN_CSS_INI));
        assert!(com_bloco.contains("#zen-settings-window"));

        // idempotente ao aplicar de novo
        let de_novo = aplicar_bloco_marcado(&com_bloco, ZEN_CSS_INI, ZEN_CSS_FIM, Some(ZEN_USER_CHROME));
        assert_eq!(com_bloco, de_novo);

        // remover deixa intacto o CSS original do usuário
        let sem_bloco = aplicar_bloco_marcado(&com_bloco, ZEN_CSS_INI, ZEN_CSS_FIM, None);
        assert_eq!(sem_bloco, ".custom-rule { color: red; }\n");

        // arquivo só com o bloco do WacOS volta a vazio ao remover
        let so_bloco = aplicar_bloco_marcado("", ZEN_JS_INI, ZEN_JS_FIM, Some(ZEN_USER_JS));
        assert_eq!(aplicar_bloco_marcado(&so_bloco, ZEN_JS_INI, ZEN_JS_FIM, None), "");
    }
}
