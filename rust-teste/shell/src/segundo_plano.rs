//! macOS 27: o app que saiu mas deixou um processo rodando fica com o ponto do Dock cinza-claro, e o menu do ícone tem
//! "Parar de Rodar em Segundo Plano". No Windows: o app fixado sem janelas cujo .exe continua aberto (os que ficam na
//! bandeja, como Discord e Steam).
//!
//! A pintura do Dock só lê um conjunto guardado (`rodando`): a lista de processos (Toolhelp) e o caminho de cada um
//! (OpenProcess) são lidos numa thread própria a cada 3 s, e quando o resultado muda o Dock é avisado para pintar de
//! novo. Assim a ampliação nunca espera pela lista de processos.
use std::collections::{HashMap, HashSet};
use std::sync::{Condvar, Mutex, Once};
use std::time::Duration;

use comum::windows::core::PWSTR;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Diagnostics::ToolHelp::*;
use comum::windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

/// avisa o Dock (dock::hwnd): wParam 0 = o conjunto mudou, pinte de novo; wParam 1 = o app não fechou com WM_CLOSE,
/// lParam é um Box<Teimoso> para perguntar se deve forçar
pub const WM_DOCK_FUNDO: u32 = WM_APP + 44;

pub struct Teimoso {
    pub nome: String,
    pub exe: String,
    pids: Vec<u32>,
}

#[derive(Default)]
struct Estado {
    /// os .exe (caminho completo, minúsculas) que o Dock quer saber
    pedidos: HashSet<String>,
    /// .exe rodando -> processos dele nesta sessão
    rodando: HashMap<String, Vec<u32>>,
}
static ESTADO: Mutex<Option<Estado>> = Mutex::new(None);
/// acorda a varredura antes dos 3 s (um .exe novo pedido, ou um app acabou de ser parado)
static ACORDA: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static INICIO: Once = Once::new();

fn nome(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}
fn caminho_de(pid: u32) -> String {
    unsafe {
        let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(hp);
        if ok { String::from_utf16_lossy(&buf[..n as usize]).to_lowercase() } else { String::new() }
    }
}
fn processos() -> HashMap<String, Vec<u32>> {
    let mut m: HashMap<String, Vec<u32>> = HashMap::new();
    unsafe {
        let mut sess = 0;
        let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut sess);
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return m };
        let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut pe).is_ok();
        while ok {
            let mut s = u32::MAX;
            if ProcessIdToSessionId(pe.th32ProcessID, &mut s).is_ok() && s == sess {
                m.entry(from_w(&pe.szExeFile).to_lowercase()).or_default().push(pe.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut pe).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    m
}
fn vivo(pid: u32) -> bool {
    unsafe {
        let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0u32;
        let v = GetExitCodeProcess(hp, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let _ = CloseHandle(hp);
        v
    }
}
fn acordar() {
    let (m, c) = &ACORDA;
    *m.lock().unwrap() = true;
    c.notify_one();
}
fn avisa_dock(w: usize, l: isize) -> bool {
    unsafe { PostMessageW(crate::dock::hwnd(), WM_DOCK_FUNDO, WPARAM(w), LPARAM(l)).is_ok() }
}

/// a thread da varredura: só ela chama Toolhelp/OpenProcess para o ponto
fn varredura() {
    // pid -> caminho completo (o caminho de um processo não muda; some quando o processo sai)
    let mut caminhos: HashMap<u32, String> = HashMap::new();
    loop {
        let pedidos: Vec<String> = ESTADO.lock().unwrap().as_ref().map(|e| e.pedidos.iter().cloned().collect()).unwrap_or_default();
        let mut novo: HashMap<String, Vec<u32>> = HashMap::new();
        if !pedidos.is_empty() {
            let procs = processos();
            let vivos: HashSet<u32> = procs.values().flatten().copied().collect();
            caminhos.retain(|p, _| vivos.contains(p));
            for alvo in pedidos {
                let Some(pids) = procs.get(&nome(&alvo)) else { continue };
                let meus: Vec<u32> = pids.iter().copied().filter(|p| *caminhos.entry(*p).or_insert_with(|| caminho_de(*p)) == alvo).collect();
                if !meus.is_empty() {
                    novo.insert(alvo, meus);
                }
            }
        }
        let mudou = {
            let mut g = ESTADO.lock().unwrap();
            let e = g.get_or_insert_with(Estado::default);
            let antes: HashSet<&String> = e.rodando.keys().collect();
            let depois: HashSet<&String> = novo.keys().collect();
            let mudou = antes != depois;
            e.rodando = novo;
            mudou
        };
        if mudou {
            avisa_dock(0, 0);
        }
        let (m, c) = &ACORDA;
        let g = m.lock().unwrap();
        let (mut g, _) = c.wait_timeout_while(g, Duration::from_secs(3), |a| !*a).unwrap();
        *g = false;
    }
}

/// algum processo deste .exe (caminho completo) está rodando nesta sessão. Não lê processos: devolve o que a última
/// varredura achou (pode chamar da pintura). O primeiro pedido de um .exe acorda a varredura
pub fn rodando(exe: &str) -> bool {
    let alvo = exe.to_lowercase();
    if alvo.is_empty() || !alvo.ends_with(".exe") {
        return false;
    }
    INICIO.call_once(|| {
        let _ = std::thread::Builder::new().name("segundo_plano".into()).spawn(varredura);
    });
    let (r, novo) = {
        let mut g = ESTADO.lock().unwrap();
        let e = g.get_or_insert_with(Estado::default);
        let r = e.rodando.contains_key(&alvo);
        (r, e.pedidos.insert(alvo))
    };
    if novo {
        acordar();
    }
    r
}

/// fecha o app que ficou rodando sem janelas como o próprio app fecharia: WM_CLOSE nas janelas (escondidas) dele.
/// Nunca encerra à força sem perguntar: se depois de 3 s ainda estiver rodando, o Dock pergunta (forcar) — encerrar
/// Discord, Steam etc. no meio de uma gravação pode perder dados
pub fn parar(exe: &str, nome_app: &str) {
    let alvo = exe.to_lowercase();
    let Some(pids) = ESTADO.lock().unwrap().as_ref().and_then(|e| e.rodando.get(&alvo).cloned()) else { return };
    let nome_app = nome_app.to_string();
    std::thread::spawn(move || unsafe {
        struct Alvo(Vec<u32>);
        unsafe extern "system" fn cada(h: HWND, l: LPARAM) -> BOOL {
            let alvo = &*(l.0 as *const Alvo);
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if alvo.0.contains(&pid) {
                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            TRUE
        }
        let a = Alvo(pids.clone());
        let _ = EnumWindows(Some(cada), LPARAM(&a as *const Alvo as isize));
        let mut restam = pids;
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(250));
            restam.retain(|p| vivo(*p));
            if restam.is_empty() {
                break;
            }
        }
        acordar(); // o ponto some (ou fica) na próxima varredura, logo agora
        if !restam.is_empty() {
            let b = Box::into_raw(Box::new(Teimoso { nome: nome_app, exe: alvo, pids: restam }));
            if !avisa_dock(1, b as isize) {
                drop(Box::from_raw(b));
            }
        }
    });
}

/// o usuário confirmou no alerta: encerra os processos que não fecharam com WM_CLOSE
pub fn forcar(t: Teimoso) {
    std::thread::spawn(move || {
        for pid in t.pids {
            // o alerta pode ter ficado aberto um tempo: o pid só vale se ainda for o mesmo programa
            if caminho_de(pid) != t.exe {
                continue;
            }
            unsafe {
                if let Ok(hp) = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let mut code = 0u32;
                    if GetExitCodeProcess(hp, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32 {
                        let _ = TerminateProcess(hp, 1);
                    }
                    let _ = CloseHandle(hp);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(300));
        acordar();
    });
}
