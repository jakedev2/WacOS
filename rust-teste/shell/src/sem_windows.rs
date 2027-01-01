//! "Esconder as telas do Windows" (esconder_telas_windows, padrão ligado; pedido de 18/12/2026: "chega de ver qualquer
//! coisa do Windows") e "crash_mac" (padrão ligado): valores do registro do usuário (só HKCU, nada da máquina toda)
//! aplicados pelo Shell ao abrir e quando os ajustes mudam. O valor de antes de cada um fica no ajustes.txt
//! (antes_<id>; "x" = não existia) e volta exatamente como era quando o ajuste é desligado. Só guarda o de antes de
//! um valor que o Shell de fato trocou.
//!  - esconder_telas_windows: a sugestão de janelas do encaixe (Snap Assist) e a barra do encaixe no alto da tela, a
//!    Game Bar e a gravação em segundo plano (GameDVR), o botão dos Widgets, o Copilot (a política de usuário
//!    documentada TurnOffWindowsCopilot e o botão), o Print Screen abrindo a Ferramenta de Captura (o PrtSc vai para a
//!    nossa Captura de Tela pelo gancho do teclado). O Mixer de Volume do Windows (sndvol.exe) fecha ao aparecer e
//!    abre o menu Som da barra de menus no lugar (sem a barra: Ajustes > Som; a página de som das Configurações já
//!    vira Ajustes > Som pelo ajustes_no_lugar_windows). O aviso de reinício do Windows Update só tem políticas da máquina
//!    (HKLM): fica de fora. Os Widgets também só têm política da máquina (Dsh\AllowNewsAndInterests): fica só o botão.
//!  - crash_mac: Windows Error Reporting\DontShowUI=1, sem o "X parou de funcionar"; o Shell mostra o alerta do Mac
//!    "X fechou inesperadamente." (falhas.rs).
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{apps, log, menubar, shell, som};

use comum::telas_windows::{self as tw, Reg, CRASH, TELAS};

/// lido no sync (o gancho do teclado não lê ajustes)
static ESCONDER: AtomicBool = AtomicBool::new(false);

pub fn esconder_ligado() -> bool {
    shell::setting("esconder_telas_windows", "1") == "1"
}
pub fn crash_ligado() -> bool {
    shell::setting("crash_mac", "1") == "1"
}
/// para o gancho do teclado: o PrtSc vai para a nossa Captura e o Win+G (Game Bar) é engolido
pub fn esconder() -> bool {
    ESCONDER.load(Ordering::Relaxed)
}

/// liga ou desliga uma lista (comum::telas_windows::aplicar, com o ajustes.txt do Shell); true se mudou algo
fn aplica(lista: &[Reg], on: bool) -> bool {
    let get = |k: &str| shell::setting(k, "");
    let mut set = |k: &str, v: &str| shell::set_setting(k, v);
    let m = tw::aplicar(lista, on, &get, &mut set);
    for l in &m {
        log!("sem_windows: {l}");
    }
    !m.is_empty()
}
/// o Explorador e os outros releem a barra de tarefas e as políticas (numa thread: o broadcast pode demorar)
fn avisa() {
    std::thread::spawn(tw::avisar_windows);
}
/// saindo para o Windows (o "Alternar entre Windows e WacOS" do PR #622, o atalho de sair, Parar de usar): tudo volta
/// como estava, sem mudar os ajustes; ao abrir de novo, o sync aplica outra vez
pub fn devolver_tudo() {
    if shell::foto() {
        return;
    }
    let a = aplica(&TELAS, false);
    let b = aplica(&CRASH, false);
    if a || b {
        tw::avisar_windows();
    }
}
// O Snap nativo tem preferência sobre a opção geral de esconder telas (#1421).
fn esconder_valor(id: &str, esconder: bool, snap_windows: bool) -> bool {
    esconder && !(snap_windows && matches!(id, "snap_flyout" | "snap_bar"))
}

#[test]
fn encaixe_nativo_preserva_as_opcoes_do_snap() {
    let restaurados: Vec<_> = TELAS.iter().filter(|r| !esconder_valor(r.id, true, true)).map(|r| r.nome).collect();
    assert_eq!(restaurados, ["EnableSnapAssistFlyout", "EnableSnapBar"]);
    assert!(TELAS.iter().all(|r| esconder_valor(r.id, true, false)));
    for snap in [true, false] {
        assert!(TELAS.iter().all(|r| !esconder_valor(r.id, false, snap)));
    }
}

/// na partida e quando o ajustes.txt muda
pub fn sync() {
    if shell::foto() {
        return;
    }
    let esc = esconder_ligado();
    ESCONDER.store(esc, Ordering::Relaxed);
    let snap_windows = shell::setting("encaixe_windows", "0") == "1";
    let mut a = false;
    for r in &TELAS {
        a |= aplica(std::slice::from_ref(r), esconder_valor(r.id, esc, snap_windows));
    }
    aplica(&CRASH, crash_ligado());
    if a {
        avisa();
    }
}

// ---------------------------------------------------------------- o Mixer de Volume do Windows (sndvol.exe)

static PIDS: Mutex<Option<HashMap<u32, bool>>> = Mutex::new(None);

fn e_sndvol(pid: u32) -> bool {
    let mut g = PIDS.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if let Some(v) = m.get(&pid) {
        return *v;
    }
    if m.len() > 256 {
        m.clear();
    }
    let v = apps::exe_of_pid(pid).to_lowercase().ends_with("\\sndvol.exe");
    m.insert(pid, v);
    v
}
unsafe extern "system" fn ao_mostrar(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != 0 || h.0.is_null() || !ESCONDER.load(Ordering::Relaxed) || GetAncestor(h, GA_ROOT) != h || !GetWindow(h, GW_OWNER).unwrap_or_default().0.is_null() {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid == 0 || !e_sndvol(pid) {
        return;
    }
    // some já (não pisca) e fecha; o nosso menu Som abre no lugar (sem a barra de menus: Ajustes > Som)
    let _ = SetWindowPos(h, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
    log!("sem_windows: Mixer de Volume do Windows fechado; menu Som no lugar");
    shell::na_interface(Box::new(|| match menubar::sound_icon() {
        Some(r) if !som::is_open() => som::toggle(r),
        Some(_) => {}
        None => shell::open_settings("ms-settings:sound"),
    }));
}
/// na partida: aplica os valores e vigia o Mixer de Volume
pub fn iniciar() {
    sync();
    unsafe {
        let _ = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(ao_mostrar), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    }
}
