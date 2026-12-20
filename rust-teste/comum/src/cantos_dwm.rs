//! Cantos das janelas pelo próprio Windows (09/12/2026): o DWM arredonda e recorta todas as janelas com 8 px; o
//! WacOSCantos.exe (apps/cantos), rodando como administrador por uma tarefa agendada, troca esse raio pelo do tema
//! (16 pt no Tahoe e no Golden Gate, 12 no Sequoia). Assim os apps que desenham pela placa de vídeo (Chrome, Electron)
//! ficam com o canto do Mac sem sobra, com a borda e a sombra do Windows acompanhando. Ligado por `cantos_dwm=1`.
//! Aqui fica o que o Shell e os Ajustes precisam: saber se o ajudante instalado é o desta versão e pedir a instalação.
use std::path::PathBuf;

/// muda quando o ajudante muda: o Shell/Ajustes pedem a instalação de novo (UAC) só quando não bate
pub const VERSAO: &str = "3"; // 3 (18/12): o vigia sai junto com o Shell e atende o evento de parada
/// na raiz do Agendador (numa pasta própria o schtasks /Create falhou com "caminho não encontrado")
pub const TAREFA: &str = "WacOS Cantos";

/// pasta só de administrador (o ajudante roda elevado: não pode ficar onde o usuário escreve)
pub fn pasta() -> PathBuf {
    let pf = std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).unwrap_or_else(|| "C:\\Program Files".into());
    PathBuf::from(pf).join("WacOS")
}
/// o ajudante desta versão já está instalado (a tarefa é criada junto com o arquivo de versão)
pub fn instalado() -> bool {
    std::fs::read_to_string(pasta().join("versao.txt")).map(|s| s.trim() == VERSAO).unwrap_or(false)
}
/// o raio que o tema pede (em pontos, como o DWM usa antes da escala do monitor); 8 = o do Windows
pub fn raio_do_tema(ajustes: &std::collections::BTreeMap<String, String>) -> f32 {
    let v = |k: &str| ajustes.get(k).map(|s| s.as_str()) == Some("1");
    if !v("cantos_dwm") {
        8.0
    } else if v("liquid_glass") {
        16.0
    } else {
        12.0
    }
}
/// janelas maximizadas também arredondadas, como no Mac (`cantos_maximizada`, ligado por padrão junto com os cantos)
pub fn maximizada(ajustes: &std::collections::BTreeMap<String, String>) -> bool {
    ajustes.get("cantos_dwm").map(|s| s.as_str()) == Some("1") && ajustes.get("cantos_maximizada").map(|s| s.as_str()) != Some("0")
}
/// pede a instalação (UAC) quando ligado e o ajudante instalado não é o desta versão. Devolve false se o usuário
/// recusou o UAC ou o ajudante não está ao lado deste programa
pub fn instalar_se_preciso() -> bool {
    if instalado() {
        iniciar(); // o vigia sai junto com o Shell: ligando de novo nos Ajustes, ele volta
        return true;
    }
    let Some(exe) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("WacOSCantos.exe"))).filter(|p| p.exists()) else {
        return false;
    };
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let (verbo, arq, args) = (crate::wz("runas"), crate::wz(&exe.to_string_lossy()), crate::wz("--instalar"));
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: crate::pc(&verbo),
        lpFile: crate::pc(&arq),
        lpParameters: crate::pc(&args),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut sei).is_err() {
            return false; // recusado no UAC
        }
        let hp = sei.hProcess; // cópia: no x86 a estrutura é compactada (packed)
        if !hp.is_invalid() {
            let _ = windows::Win32::System::Threading::WaitForSingleObject(hp, 30000);
            let _ = windows::Win32::Foundation::CloseHandle(hp);
        }
    }
    instalado()
}

/// 18/12: o vigia (WacOSCantos --vigiar, elevado) só vive enquanto o Shell vive. Ele cria este evento com uma DACL que
/// deixa os processos normais do usuário sinalizarem (não dá para matá-lo sem elevação: "Acesso negado"); sinalizado,
/// devolve o raio do Windows ao DWM e sai. Existir o evento = o vigia está rodando.
pub const EVENTO_PARAR: &str = "Local\\WacOSCantosParar";

fn abrir_evento(acesso: u32) -> Option<windows::Win32::Foundation::HANDLE> {
    use windows::Win32::System::Threading::{OpenEventW, SYNCHRONIZATION_ACCESS_RIGHTS};
    let n = crate::wz(EVENTO_PARAR);
    unsafe { OpenEventW(SYNCHRONIZATION_ACCESS_RIGHTS(acesso), false, crate::pc(&n)).ok() }
}
/// o vigia está rodando nesta sessão
pub fn vigia_rodando() -> bool {
    match abrir_evento(0x0010_0000) {
        Some(h) => {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(h);
            }
            true
        }
        None => false,
    }
}
/// pede ao vigia que devolva o raio do Windows e saia; espera até `espera_ms` ele sumir. true = não há vigia rodando
pub fn pedir_parada(espera_ms: u32) -> bool {
    let Some(h) = abrir_evento(0x0010_0002) else { return true }; // SYNCHRONIZE | EVENT_MODIFY_STATE
    unsafe {
        let _ = windows::Win32::System::Threading::SetEvent(h);
        let _ = windows::Win32::Foundation::CloseHandle(h); // segurar o handle manteria o evento vivo
    }
    let inicio = std::time::Instant::now();
    loop {
        if !vigia_rodando() {
            return true;
        }
        if inicio.elapsed().as_millis() as u64 >= espera_ms as u64 {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
/// abre o vigia pela tarefa (elevada, sem UAC: a tarefa é do próprio usuário) se ele estiver instalado e parado
pub fn iniciar() {
    if !instalado() || vigia_rodando() {
        return;
    }
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("schtasks.exe").args(["/Run", "/TN", TAREFA]).creation_flags(0x0800_0000).spawn(); // CREATE_NO_WINDOW
}
