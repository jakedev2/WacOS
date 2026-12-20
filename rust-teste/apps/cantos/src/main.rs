//! WacOSCantos: o raio dos cantos das janelas no DWM (comum::cantos_dwm explica o porquê).
//!
//! Como: em uDWM.dll, CTopLevelWindow::GetRadiusFromCornerStyle lê o raio das janelas normais (8.0) com
//! `movss xmmN, [rip+X]` e o das pequenas (4.0) com outro movss logo depois. Achamos esse par na memória do dwm.exe
//! (sem símbolos: o par 8.0/4.0 é único no .text), pomos o nosso float num enchimento int3 ao lado e trocamos só os 4
//! bytes do deslocamento da instrução para ler dali. Nada roda dentro do DWM (sem DLL, sem gancho); desfazer é devolver
//! os 4 bytes, e um DWM reiniciado volta limpo. Se o padrão não bater (outra versão do Windows), não mexe em nada.
//!
//!   --vigiar     a tarefa "WacOS Cantos" (no login e aberta pelo Shell, elevada): aplica o raio do tema, segue as trocas
//!                de tema e reaplica se o DWM reiniciar; sai devolvendo 8 junto com o Shell ou pelo evento de parada
//!   --instalar   (pelo UAC, a partir do Shell/Ajustes) copia este programa para Arquivos de Programas\WacOS e cria a tarefa
//!   --remover    apaga a tarefa e a pasta e devolve o raio do Windows
#![windows_subsystem = "windows"]

use std::io::Write as _;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use comum::cantos_dwm;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Security::*;
use comum::windows::Win32::System::Diagnostics::Debug::*;
use comum::windows::Win32::System::Diagnostics::ToolHelp::*;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::System::ProcessStatus::*;
use comum::windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use comum::windows::Win32::System::Threading::*;
use comum::*;

const SEM_JANELA: u32 = 0x0800_0000; // CREATE_NO_WINDOW

fn log(s: &str) {
    let p = cantos_dwm::pasta().join("cantos.log");
    if std::fs::metadata(&p).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{t} {s}");
    }
}

fn privilegio_depuracao() {
    unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok).is_err() {
            return;
        }
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(PCWSTR::null(), w!("SeDebugPrivilege"), &mut luid).is_ok() {
            let tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
            let _ = AdjustTokenPrivileges(tok, false, Some(&tp), 0, None, None);
        }
        let _ = CloseHandle(tok);
    }
}

/// os processos com este nome (pid, caminho)
fn processos(nome: &str) -> Vec<(u32, String)> {
    let mut v = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return v };
        let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut pe).is_ok();
        while ok {
            if from_w(&pe.szExeFile).eq_ignore_ascii_case(nome) {
                let mut cam = String::new();
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pe.th32ProcessID) {
                    let mut b = [0u16; 520];
                    let mut n = b.len() as u32;
                    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok() {
                        cam = String::from_utf16_lossy(&b[..n as usize]);
                    }
                    let _ = CloseHandle(h);
                }
                v.push((pe.th32ProcessID, cam));
            }
            ok = Process32NextW(snap, &mut pe).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    v
}
fn minha_sessao() -> u32 {
    let mut s = 0;
    unsafe {
        let _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut s);
    }
    s
}
/// o dwm.exe desta sessão
fn dwm_pid() -> Option<u32> {
    let eu = minha_sessao();
    processos("dwm.exe").into_iter().map(|p| p.0).find(|&pid| {
        let mut s = u32::MAX;
        unsafe { ProcessIdToSessionId(pid, &mut s).is_ok() && s == eu }
    })
}

/// o lugar trocado no uDWM de um dwm.exe
struct Alvo {
    h: HANDLE,
    pid: u32,
    ins: usize,         // endereço do movss do raio 8.0
    disp_orig: [u8; 4], // o deslocamento original
    cave: usize,        // onde fica o nosso float (enchimento int3)
    aplicado: f32,
    /// o byte 0x20 ("maximizada") do teste que zera o raio das janelas maximizadas; 0 = não achado
    maxi: usize,
    maxi_aplicado: Option<bool>,
}
impl Drop for Alvo {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.h);
        }
    }
}
fn ler(h: HANDLE, a: usize, n: usize) -> Option<Vec<u8>> {
    let mut b = vec![0u8; n];
    let mut lido = 0usize;
    unsafe { ReadProcessMemory(h, a as *const _, b.as_mut_ptr() as *mut _, n, Some(&mut lido)).ok()? };
    (lido == n).then_some(b)
}
fn escrever(h: HANDLE, a: usize, b: &[u8]) -> bool {
    unsafe {
        let mut old = PAGE_PROTECTION_FLAGS(0);
        if VirtualProtectEx(h, a as *const _, b.len(), PAGE_EXECUTE_READWRITE, &mut old).is_err() {
            return false;
        }
        let mut n = 0usize;
        let ok = WriteProcessMemory(h, a as *const _, b.as_ptr() as *const _, b.len(), Some(&mut n)).is_ok() && n == b.len();
        let mut o2 = PAGE_PROTECTION_FLAGS(0);
        let _ = VirtualProtectEx(h, a as *const _, b.len(), old, &mut o2);
        let _ = FlushInstructionCache(h, Some(a as *const _), b.len());
        ok
    }
}
fn f32_de(v: &[u8], i: usize) -> f32 {
    f32::from_le_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]])
}
fn i32_de(v: &[u8], i: usize) -> i32 {
    i32::from_le_bytes([v[i], v[i + 1], v[i + 2], v[i + 3]])
}
/// movss xmmN, [rip+disp32] em t[i..i+8]
fn movss_rip(t: &[u8], i: usize) -> bool {
    i + 8 <= t.len() && t[i] == 0xF3 && t[i + 1] == 0x0F && t[i + 2] == 0x10 && (t[i + 3] & 0xC7) == 0x05
}

/// o estado gravado (pid, endereço da instrução, deslocamento original, cave): um vigia novo acha o dwm já trocado
/// por um vigia anterior que foi encerrado sem desfazer
fn estado_arq() -> PathBuf {
    cantos_dwm::pasta().join("estado.txt")
}
/// Janelas maximizadas: CTopLevelWindow::GetFloatCornerRadiusForCurrentStyle devolve 0 quando a janela está
/// maximizada (`test byte [rcx+X], 0x20 / xorps xmm0,xmm0 / jne fim / mov rax,[rcx+Y] / test dword [rax+Z], imm / jne
/// fim / call GetRadiusFromCornerStyle`). Trocando o 0x20 do primeiro teste por 0 a maximizada ganha o mesmo raio das
/// outras, como no Mac. Só aceita se a chamada do fim cai na função que tem o movss do raio (`ins`).
fn achar_maxi(t: &[u8], trva: usize, base: usize, ins: usize) -> Option<usize> {
    let mut achados = Vec::new();
    let mut i = 0;
    while i + 33 < t.len() {
        if t[i] == 0xF6
            && t[i + 1] == 0x81
            && t[i + 4] == 0
            && t[i + 5] == 0
            && (t[i + 6] == 0x20 || t[i + 6] == 0)
            && t[i + 7..i + 10] == [0x0F, 0x57, 0xC0]
            && t[i + 10] == 0x75
            && t[i + 12..i + 15] == [0x48, 0x8B, 0x81]
            && t[i + 17] == 0
            && t[i + 18] == 0
            && t[i + 19..i + 21] == [0xF7, 0x40]
            && t[i + 26] == 0x75
            && t[i + 28] == 0xE8
        {
            let dest = (base + trva + i + 33).wrapping_add(i32_de(t, i + 29) as isize as usize);
            if ins >= dest && ins - dest < 0x80 {
                achados.push(i);
            }
        }
        i += 1;
    }
    (achados.len() == 1).then(|| base + trva + achados[0] + 6)
}

fn gravar_estado(a: &Alvo) {
    let _ = std::fs::write(estado_arq(), format!("{} {} {} {}", a.pid, a.ins, u32::from_le_bytes(a.disp_orig), a.cave));
}

fn abrir(pid: u32) -> Option<Alvo> {
    unsafe {
        let h = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_QUERY_INFORMATION | PROCESS_SYNCHRONIZE, false, pid).ok()?;
        let fechar = |m: &str| {
            log(m);
            let _ = CloseHandle(h);
            None
        };
        // o uDWM.dll dentro do dwm
        let mut mods = vec![HMODULE::default(); 1024];
        let mut need = 0u32;
        if EnumProcessModulesEx(h, mods.as_mut_ptr(), (mods.len() * 8) as u32, &mut need, LIST_MODULES_ALL).is_err() {
            return fechar("EnumProcessModulesEx falhou (o DWM ainda subindo?)");
        }
        let mut base = 0usize;
        for m in &mods[..(need as usize / 8).min(mods.len())] {
            let mut b = [0u16; 64];
            let n = GetModuleBaseNameW(h, *m, &mut b);
            if String::from_utf16_lossy(&b[..n as usize]).eq_ignore_ascii_case("uDWM.dll") {
                base = m.0 as usize;
            }
        }
        if base == 0 {
            return fechar("uDWM.dll ainda não está no DWM");
        }
        // o .text pelos cabeçalhos na memória
        let cab = ler(h, base, 0x1000)?;
        let pe = i32_de(&cab, 0x3C) as usize;
        if pe + 0x200 > cab.len() || &cab[pe..pe + 4] != b"PE\0\0" {
            return fechar("cabeçalho PE estranho");
        }
        let nsec = u16::from_le_bytes([cab[pe + 6], cab[pe + 7]]) as usize;
        let osz = u16::from_le_bytes([cab[pe + 20], cab[pe + 21]]) as usize;
        let mut secs: Vec<(String, usize, usize)> = Vec::new(); // nome, rva, tamanho
        for k in 0..nsec {
            let o = pe + 24 + osz + k * 40;
            if o + 40 > cab.len() {
                break;
            }
            let nome = String::from_utf8_lossy(&cab[o..o + 8]).trim_end_matches('\0').to_string();
            secs.push((nome, i32_de(&cab, o + 12) as u32 as usize, i32_de(&cab, o + 8) as u32 as usize));
        }
        let Some(&(_, trva, tsz)) = secs.iter().find(|s| s.0 == ".text") else { return fechar("sem .text") };
        let Some(t) = ler(h, base + trva, tsz) else { return fechar("não leu o .text") };
        // estado de um vigia anterior para este mesmo dwm
        if let Ok(s) = std::fs::read_to_string(estado_arq()) {
            let v: Vec<u64> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if v.len() == 4 && v[0] as u32 == pid {
                let a = Alvo { h, pid, ins: v[1] as usize, disp_orig: (v[2] as u32).to_le_bytes(), cave: v[3] as usize, aplicado: 0.0, maxi: 0, maxi_aplicado: None };
                if let Some(atual) = ler(h, a.ins, 8) {
                    if movss_rip(&atual, 0) {
                        log(&format!("dwm {pid}: retomado do estado gravado"));
                        let mut a = a;
                        a.aplicado = if atual[4..8] == a.disp_orig { 8.0 } else { -1.0 };
                        a.maxi = achar_maxi(&t, trva, base, a.ins).unwrap_or(0);
                        return Some(a);
                    }
                }
            }
        }
        // o float de um endereço (rva) em qualquer seção legível
        let float_em = |rva: usize| -> Option<f32> {
            secs.iter().find(|s| rva >= s.1 && rva + 4 <= s.1 + s.2)?;
            ler(h, base + rva, 4).map(|b| f32_de(&b, 0))
        };
        let mut achados = Vec::new();
        let mut i = 0;
        while i + 0x28 < t.len() {
            if movss_rip(&t, i) {
                let alvo = (trva + i + 8).wrapping_add(i32_de(&t, i + 4) as isize as usize);
                if float_em(alvo) == Some(8.0) {
                    if (i + 8..i + 0x20).any(|j| movss_rip(&t, j) && float_em((trva + j + 8).wrapping_add(i32_de(&t, j + 4) as isize as usize)) == Some(4.0)) {
                        achados.push(i);
                    }
                }
            }
            i += 1;
        }
        if achados.len() != 1 {
            return fechar(&format!("padrão do raio não achado neste Windows ({} lugares): nada mudado", achados.len()));
        }
        let i = achados[0];
        // cave: 4 bytes alinhados dentro de uma sequência de int3 (com int3 antes e depois), até 64 KB adiante
        let mut cave = None;
        let mut j = i + 8;
        while j + 6 < t.len() && j < i + 0x10000 {
            if (trva + j) % 4 == 0 && t[j - 1..j + 5].iter().all(|&b| b == 0xCC) {
                cave = Some(j);
                break;
            }
            j += 1;
        }
        let Some(c) = cave else { return fechar("sem enchimento livre perto da função") };
        let mut a = Alvo { h, pid, ins: base + trva + i, disp_orig: [t[i + 4], t[i + 5], t[i + 6], t[i + 7]], cave: base + trva + c, aplicado: 8.0, maxi: 0, maxi_aplicado: None };
        a.maxi = achar_maxi(&t, trva, base, a.ins).unwrap_or(0);
        log(&format!("dwm {pid}: raio em uDWM+{:#x}, cave uDWM+{:#x}, maximizada {}", trva + i, trva + c, if a.maxi != 0 { format!("uDWM+{:#x}", a.maxi - base) } else { "não achada".into() }));
        gravar_estado(&a);
        Some(a)
    }
}

fn aplicar(a: &mut Alvo, raio: f32) -> bool {
    let ok = if raio == 8.0 {
        escrever(a.h, a.ins + 4, &a.disp_orig)
    } else {
        let disp = (a.cave as i64 - (a.ins as i64 + 8)) as i32;
        escrever(a.h, a.cave, &raio.to_le_bytes()) && escrever(a.h, a.ins + 4, &disp.to_le_bytes())
    };
    log(&format!("dwm {}: raio {raio} {}", a.pid, if ok { "ok" } else { "FALHOU" }));
    if ok {
        a.aplicado = raio;
    }
    ok
}
/// liga/desliga o canto nas janelas maximizadas (o byte do teste: 0 = arredonda, 0x20 = o do Windows)
fn aplicar_maxi(a: &mut Alvo, ligar: bool) {
    if a.maxi == 0 || a.maxi_aplicado == Some(ligar) {
        return;
    }
    let atual = ler(a.h, a.maxi, 1).map(|b| b[0]);
    if !matches!(atual, Some(0x20) | Some(0)) {
        log(&format!("dwm {}: byte da maximizada inesperado ({atual:?}): não mexe", a.pid));
        a.maxi = 0;
        return;
    }
    let ok = escrever(a.h, a.maxi, &[if ligar { 0 } else { 0x20 }]);
    log(&format!("dwm {}: maximizada {} {}", a.pid, if ligar { "arredondada" } else { "como no Windows" }, if ok { "ok" } else { "FALHOU" }));
    a.maxi_aplicado = if ok { Some(ligar) } else { None };
}
fn morto(a: &Alvo) -> bool {
    unsafe { WaitForSingleObject(a.h, 0) != WAIT_TIMEOUT }
}

/// o WacOS ainda instalado para este usuário (sem ele o vigia se desinstala)
fn wacos_instalado() -> bool {
    std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Programs\\WacOS\\bin\\WacOSShell.exe").exists()).unwrap_or(true)
}

/// o evento que o Shell (ao sair) e o instalador sinalizam para o vigia parar (comum::cantos_dwm::EVENTO_PARAR). Este
/// processo é elevado: sem esta DACL (e o rótulo de integridade média) os processos normais do usuário não abririam o
/// evento. Só sinalizar e esperar (EVENT_MODIFY_STATE | SYNCHRONIZE) para os usuários autenticados.
fn criar_evento_parar() -> Option<HANDLE> {
    use comum::windows::Win32::Security::Authorization::*;
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let sddl = w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x100002;;;AU)S:(ML;;NW;;;ME)");
        let ok = ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl, SDDL_REVISION_1, &mut sd, None).is_ok();
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
        let nome = wz(cantos_dwm::EVENTO_PARAR);
        let h = CreateEventW(if ok { Some(&sa) } else { None }, true, false, pc(&nome));
        if ok {
            let _ = LocalFree(HLOCAL(sd.0));
        }
        match h {
            Ok(h) => {
                let _ = ResetEvent(h); // um pedido antigo, de antes deste vigia, não conta
                Some(h)
            }
            Err(e) => {
                log(&format!("evento de parada não criado ({e}): só a saída do Shell encerra o vigia"));
                None
            }
        }
    }
}

/// o processo do Shell (dono da janela ShellMensagens), aberto só para esperar ele terminar
fn abrir_shell() -> Option<(HANDLE, u32)> {
    let w = find_window("ShellMensagens")?;
    let mut pid = 0u32;
    unsafe {
        comum::windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(w, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok().map(|h| (h, pid))
    }
}

/// devolve o raio e o canto das maximizadas do Windows antes de sair
fn devolver(alvo: &mut Option<Alvo>) {
    if let Some(a) = alvo.as_mut() {
        if !morto(a) {
            aplicar(a, 8.0);
            aplicar_maxi(a, false);
        }
    }
}

/// sem Shell ao começar: espera até isto pela janela dele (a tarefa roda no login, às vezes antes do Shell subir)
const ESPERA_SHELL_INICIO: Duration = Duration::from_secs(45);
/// o Shell terminou: espera até isto por um Shell novo (ShellReiniciar abre outro e só então sai) antes de sair
const ESPERA_SHELL_NOVO: Duration = Duration::from_secs(20);

/// 18/12: o vigia vive só enquanto o Shell vive. Sai (devolvendo o raio do Windows) quando o Shell termina por qualquer
/// motivo e nenhum outro sobe em 20 s, quando o evento de parada é sinalizado (o Shell saindo, o instalador) ou quando o
/// WacOS é desinstalado. O Shell abre o vigia de novo pela tarefa ao subir (comum::cantos_dwm::iniciar).
fn vigiar() {
    unsafe {
        let _m = CreateMutexW(None, true, w!("Local\\WacOSCantos"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }
    privilegio_depuracao();
    let parar = criar_evento_parar();
    log("vigia começou");
    let mut alvo: Option<Alvo> = None;
    let mut tentou_em: Option<Instant> = None;
    let mut ajustes_mod = None;
    let mut ajustes = std::collections::BTreeMap::new();
    let mut shell: Option<(HANDLE, u32)> = None;
    let mut sem_shell_desde = Instant::now();
    let mut ja_teve_shell = false;
    let mut conferiu_wacos = Instant::now();
    let motivo: String = loop {
        // o Shell: ao começar, ou um novo depois que o anterior saiu
        if shell.is_none() {
            if let Some((h, pid)) = abrir_shell() {
                log(&format!("seguindo o Shell (pid {pid})"));
                shell = Some((h, pid));
                ja_teve_shell = true;
            } else if !ja_teve_shell && sem_shell_desde.elapsed() > ESPERA_SHELL_INICIO {
                break "nenhum Shell aberto: o vigia não fica rodando sozinho".into();
            } else if ja_teve_shell && sem_shell_desde.elapsed() > ESPERA_SHELL_NOVO {
                break "o Shell terminou e nenhum outro abriu".into();
            }
        }
        // o ajustes.txt só quando muda
        if let Some(p) = comum::ajustes::caminho_padrao() {
            let m = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
            if m != ajustes_mod {
                if let Ok(a) = comum::ajustes::ler(&p) {
                    if !a.is_empty() {
                        ajustes = a;
                        ajustes_mod = m;
                    }
                }
            }
        }
        let raio = cantos_dwm::raio_do_tema(&ajustes);
        let maxi = cantos_dwm::maximizada(&ajustes);
        if alvo.as_ref().is_some_and(morto) {
            log("o DWM reiniciou");
            alvo = None;
        }
        if alvo.is_none() && (raio != 8.0 || maxi) && tentou_em.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            tentou_em = Some(Instant::now());
            alvo = dwm_pid().and_then(abrir);
        }
        if let Some(a) = alvo.as_mut() {
            if a.aplicado != raio {
                aplicar(a, raio);
            }
            aplicar_maxi(a, maxi);
        }
        if conferiu_wacos.elapsed() > Duration::from_secs(60) {
            conferiu_wacos = Instant::now();
            if !wacos_instalado() {
                log("WacOS desinstalado: o vigia sai e se remove");
                devolver(&mut alvo);
                remover_tarefa_e_pasta();
                return;
            }
        }
        // espera 1 s, acordando na hora com o pedido de parada ou com a saída do Shell
        let mut hs: Vec<HANDLE> = Vec::new();
        if let Some(e) = parar {
            hs.push(e);
        }
        if let Some((h, _)) = shell {
            hs.push(h);
        }
        let r = if hs.is_empty() {
            std::thread::sleep(Duration::from_millis(1000));
            WAIT_TIMEOUT
        } else {
            unsafe { WaitForMultipleObjects(&hs, false, 1000) }
        };
        if r.0 < WAIT_OBJECT_0.0 + hs.len() as u32 {
            let h = hs[(r.0 - WAIT_OBJECT_0.0) as usize];
            if parar == Some(h) {
                break "pedido de parada (o Shell saindo ou o instalador)".into();
            }
            if let Some((hp, pid)) = shell.take() {
                let mut code = 0u32;
                unsafe {
                    let _ = GetExitCodeProcess(hp, &mut code);
                    let _ = CloseHandle(hp);
                }
                log(&format!("o Shell (pid {pid}) terminou (código {code:#x}); esperando um novo até {} s", ESPERA_SHELL_NOVO.as_secs()));
                sem_shell_desde = Instant::now();
            }
        } else if r == WAIT_FAILED {
            std::thread::sleep(Duration::from_millis(1000));
        }
    };
    devolver(&mut alvo);
    log(&format!("vigia saiu: {motivo}"));
    if let Some((h, _)) = shell {
        unsafe {
            let _ = CloseHandle(h);
        }
    }
}

fn schtasks(args: &[&str]) -> bool {
    match std::process::Command::new("schtasks.exe").args(args).creation_flags(SEM_JANELA).output() {
        Ok(o) if o.status.success() => true,
        Ok(o) => {
            log(&format!("schtasks {}: {}{}", args.first().unwrap_or(&""), String::from_utf8_lossy(&o.stdout).trim(), String::from_utf8_lossy(&o.stderr).trim()));
            false
        }
        Err(e) => {
            log(&format!("schtasks: {e}"));
            false
        }
    }
}
fn xml_esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
/// encerra os vigias rodando (menos este processo): primeiro pelo evento (devolvem o raio), depois à força
fn parar_vigias() {
    if !cantos_dwm::pedir_parada(3000) {
        log("o vigia não atendeu o pedido de parada: encerrado à força");
    }
    let eu = unsafe { GetCurrentProcessId() };
    for (pid, _) in processos("WacOSCantos.exe") {
        if pid != eu {
            unsafe {
                if let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) {
                    let _ = TerminateProcess(h, 0);
                    let _ = WaitForSingleObject(h, 3000);
                    let _ = CloseHandle(h);
                }
            }
        }
    }
}

fn instalar() -> bool {
    let dir = cantos_dwm::pasta();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::remove_file(dir.join("versao.txt"));
    parar_vigias();
    let destino = dir.join("WacOSCantos.exe");
    let Ok(eu) = std::env::current_exe() else { return false };
    if std::fs::copy(&eu, &destino).is_err() {
        log("não copiou o WacOSCantos.exe");
        return false;
    }
    let usuario = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>WacOS: window corners with the radius of the theme (DWM)</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{u}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>{u}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>"{c}"</Command><Arguments>--vigiar</Arguments></Exec></Actions>
</Task>
"#,
        u = xml_esc(&usuario),
        c = xml_esc(&destino.to_string_lossy())
    );
    let arq = dir.join("tarefa.xml");
    let mut b: Vec<u8> = vec![0xFF, 0xFE];
    for u in xml.encode_utf16() {
        b.extend_from_slice(&u.to_le_bytes());
    }
    if std::fs::write(&arq, b).is_err() {
        return false;
    }
    let ok = schtasks(&["/Create", "/TN", cantos_dwm::TAREFA, "/XML", &arq.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&arq);
    if !ok {
        log("schtasks /Create falhou");
        return false;
    }
    let _ = std::fs::write(dir.join("versao.txt"), cantos_dwm::VERSAO);
    schtasks(&["/Run", "/TN", cantos_dwm::TAREFA]);
    log(&format!("instalado (versão {}) para {usuario}", cantos_dwm::VERSAO));
    true
}

fn remover_tarefa_e_pasta() {
    schtasks(&["/Delete", "/TN", cantos_dwm::TAREFA, "/F"]);
    let dir = cantos_dwm::pasta();
    let _ = std::fs::remove_file(dir.join("versao.txt"));
    let _ = std::fs::remove_file(estado_arq());
    // o próprio .exe só sai depois que este processo terminar
    let _ = std::process::Command::new("cmd.exe")
        .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & rd /s /q \"{}\"", dir.display()))
        .creation_flags(SEM_JANELA)
        .spawn();
}
fn remover() {
    parar_vigias();
    privilegio_depuracao();
    if let Some(mut a) = dwm_pid().and_then(abrir) {
        aplicar(&mut a, 8.0);
        a.maxi_aplicado = None;
        aplicar_maxi(&mut a, false);
    }
    remover_tarefa_e_pasta();
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    match a.get(1).map(|s| s.as_str()) {
        Some("--vigiar") => vigiar(),
        Some("--instalar") => std::process::exit(if instalar() { 0 } else { 1 }),
        Some("--remover") => remover(),
        _ => {}
    }
}
