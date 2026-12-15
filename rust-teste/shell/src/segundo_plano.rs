//! macOS 27: o app que saiu mas deixou um processo rodando fica com o ponto do Dock cinza-claro, e o menu do ícone tem
//! "Parar de Rodar em Segundo Plano". No Windows: o app fixado sem janelas cujo .exe continua aberto (os que ficam na
//! bandeja, como Discord e Steam). A lista de processos é lida no máximo a cada 3 s; o caminho completo só é perguntado
//! para os nomes que o Dock pede.
use std::collections::HashMap;

use comum::windows::core::PWSTR;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Diagnostics::ToolHelp::*;
use comum::windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

struct Cache {
    lido_em: u32,
    /// nome do .exe em minúsculas -> processos da sessão
    por_nome: HashMap<String, Vec<u32>>,
    /// pid -> caminho completo em minúsculas (vazio: não deu para perguntar)
    caminhos: HashMap<u32, String>,
}
static CACHE: Global<Option<Cache>> = Global::new(None);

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
fn cache() -> &'static mut Cache {
    let agora = unsafe { GetTickCount() };
    let c = CACHE.get().get_or_insert_with(|| Cache { lido_em: 0, por_nome: HashMap::new(), caminhos: HashMap::new() });
    if c.lido_em == 0 || agora.wrapping_sub(c.lido_em) > 3000 {
        c.por_nome = processos();
        let vivos: std::collections::HashSet<u32> = c.por_nome.values().flatten().copied().collect();
        c.caminhos.retain(|p, _| vivos.contains(p));
        c.lido_em = agora.max(1);
    }
    c
}
fn pids_de(exe: &str) -> Vec<u32> {
    let alvo = exe.to_lowercase();
    if alvo.is_empty() || !alvo.ends_with(".exe") {
        return Vec::new();
    }
    let c = cache();
    let Some(pids) = c.por_nome.get(&nome(&alvo)).cloned() else { return Vec::new() };
    pids.into_iter().filter(|p| c.caminhos.entry(*p).or_insert_with(|| caminho_de(*p)).as_str() == alvo).collect()
}
/// algum processo deste .exe (caminho completo) está rodando nesta sessão
pub fn rodando(exe: &str) -> bool {
    !pids_de(exe).is_empty()
}
/// fecha o app que ficou rodando sem janelas: pede para fechar (WM_CLOSE nas janelas escondidas dele) e, se depois de
/// 1,5 s ainda estiver aberto, encerra
pub fn parar(exe: &str) {
    let pids = pids_de(exe);
    if pids.is_empty() {
        return;
    }
    if let Some(c) = CACHE.get().as_mut() {
        c.lido_em = 0; // o ponto some na próxima pintura
    }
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
        std::thread::sleep(std::time::Duration::from_millis(1500));
        for pid in pids {
            if let Ok(hp) = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut code = 0u32;
                if GetExitCodeProcess(hp, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32 {
                    let _ = TerminateProcess(hp, 0);
                }
                let _ = CloseHandle(hp);
            }
        }
    });
}
