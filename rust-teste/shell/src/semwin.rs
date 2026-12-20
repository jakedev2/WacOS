//! "Chega de ver qualquer coisa do Windows": o gancho que acha as janelas do Windows ainda sem troca e as passa para o
//! painel do Mac de cada uma (conflito de cópia antigo, "Abrir com", impressão, emojis, menus XAML...).
//! Um gancho só (WinEvent fora do processo, EVENT_OBJECT_SHOW), ligado na thread da interface assim que o Shell sobe;
//! o trabalho de verdade (UI Automation, ler a linha de comando de outro processo) vai para threads.
#![allow(dead_code)]

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{log, shell};

static mut GANCHO: HWINEVENTHOOK = HWINEVENTHOOK(std::ptr::null_mut());

/// chamado pelo main antes do laço do Shell: espera a janela de mensagens do Shell e liga o gancho na thread dela
pub fn agendar() {
    std::thread::spawn(|| {
        for _ in 0..600 {
            if !shell::msg_wnd().0.is_null() {
                shell::na_interface(Box::new(iniciar));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
}
fn iniciar() {
    unsafe {
        #[allow(static_mut_refs)]
        if !GANCHO.is_invalid() {
            return;
        }
        GANCHO = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
    }
    crate::menus_uia::iniciar();
    log!("semwin: gancho das janelas do Windows ligado");
}
pub fn parar() {
    unsafe {
        #[allow(static_mut_refs)]
        if !GANCHO.is_invalid() {
            let _ = UnhookWinEvent(GANCHO);
            GANCHO = HWINEVENTHOOK::default();
        }
    }
}
/// o nome do .exe dono da janela (minúsculo)
pub fn exe_de(h: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        exe_do_pid(pid)
    }
}
pub fn exe_do_pid(pid: u32) -> String {
    use comum::windows::Win32::System::Threading::*;
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, comum::windows::core::PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        if !ok {
            return String::new();
        }
        let s = String::from_utf16_lossy(&buf[..n as usize]);
        s.rsplit('\\').next().unwrap_or("").to_lowercase()
    }
}
/// guarda o lugar da original (as mesmas marcas dos alertas: um Shell que cair a devolve à tela quando abrir de novo)
pub fn tira_da_tela(h: HWND) -> Option<RECT> {
    use comum::windows::core::w;
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        if r.left > -30000 {
            let _ = SetPropW(h, w!("ShellAlertaX"), HANDLE((r.left + 40000) as isize as *mut _));
            let _ = SetPropW(h, w!("ShellAlertaY"), HANDLE((r.top + 40000) as isize as *mut _));
        }
        if SetWindowPos(h, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_err() {
            return None; // elevada: fica a do Windows
        }
        Some(r)
    }
}
pub fn devolve(h: HWND) {
    use comum::windows::core::w;
    unsafe {
        if !IsWindow(h).as_bool() {
            return;
        }
        let (x, y) = (GetPropW(h, w!("ShellAlertaX")), GetPropW(h, w!("ShellAlertaY")));
        if !x.is_invalid() && !y.is_invalid() {
            let _ = SetWindowPos(h, HWND_TOP, x.0 as isize as i32 - 40000, y.0 as isize as i32 - 40000, 0, 0, SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
        }
    }
}
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || h.0.is_null() || GetAncestor(h, GA_ROOT) != h {
        return;
    }
    let cls = shell::class_name(h);
    if cls == "#32770" {
        if crate::imprimir::olhar(h) {
            return;
        }
        crate::conflito_windows::olhar(h);
        return;
    }
    crate::abrir_com::olhar(h, &cls);
}

/// uma janela do Explorador (ou a mesa) com a pasta e a seleção dela
pub struct Explorador {
    pub h: isize,
    pub pasta: String,
    pub sel: Vec<String>,
}
unsafe fn le_navegador(wb: &comum::windows::Win32::UI::Shell::IWebBrowserApp) -> Option<(String, Vec<String>)> {
    use comum::windows::core::Interface;
    use comum::windows::Win32::System::Com::*;
    use comum::windows::Win32::UI::Shell::*;
    let sp: IServiceProvider = wb.cast().ok()?;
    let sb: IShellBrowser = sp.QueryService(&SID_STopLevelBrowser).ok()?;
    let fv: IFolderView = sb.QueryActiveShellView().ok()?.cast().ok()?;
    let mut pasta = String::new();
    if let Ok(pf) = fv.GetFolder::<IPersistFolder2>() {
        if let Ok(pidl) = pf.GetCurFolder() {
            let mut path = [0u16; 260];
            if SHGetPathFromIDListW(pidl, &mut path).as_bool() {
                pasta = comum::from_w(&path);
            }
            CoTaskMemFree(Some(pidl as *const _));
        }
    }
    let mut sel = Vec::new();
    if let Ok(items) = fv.Items::<IShellItemArray>(SVGIO_SELECTION) {
        for k in 0..items.GetCount().unwrap_or(0).min(256) {
            if let Ok(p) = items.GetItemAt(k).and_then(|it| it.GetDisplayName(SIGDN_FILESYSPATH)) {
                sel.push(comum::from_w(p.as_wide()));
                CoTaskMemFree(Some(p.0 as *const _));
            }
        }
    }
    Some((pasta, sel))
}
/// as janelas do Explorador e a mesa, da mais de cima para a de baixo (a mesa por último). Chamar numa thread com COM
pub fn exploradores() -> Vec<Explorador> {
    use comum::windows::core::Interface;
    use comum::windows::Win32::System::Com::*;
    use comum::windows::core::VARIANT;
    use comum::windows::Win32::UI::Shell::*;
    let mut v = Vec::new();
    unsafe {
        let Ok(sw) = CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) else { return v };
        for i in 0..sw.Count().unwrap_or(0) {
            let Ok(d) = sw.Item(&VARIANT::from(i)) else { continue };
            let Ok(wb) = d.cast::<IWebBrowserApp>() else { continue };
            let h = wb.HWND().map(|x| x.0 as isize).unwrap_or(0);
            if let Some((pasta, sel)) = le_navegador(&wb) {
                v.push(Explorador { h, pasta, sel });
            }
        }
        // a ordem na tela: quem está mais em cima primeiro
        let mut ordem = std::collections::HashMap::new();
        let mut w = GetTopWindow(None).unwrap_or_default();
        let mut z = 0;
        while !w.0.is_null() && z < 5000 {
            ordem.insert(w.0 as isize, z);
            z += 1;
            w = GetWindow(w, GW_HWNDNEXT).unwrap_or_default();
        }
        v.sort_by_key(|e| ordem.get(&e.h).copied().unwrap_or(i32::MAX - 1));
        // a mesa
        let mut hw = 0i32;
        let vazio = VARIANT::default();
        let csidl = VARIANT::from(0i32); // CSIDL_DESKTOP
        if let Ok(d) = sw.FindWindowSW(&csidl, &vazio, SWC_DESKTOP, &mut hw, SWFO_NEEDDISPATCH) {
            if let Ok(wb) = d.cast::<IWebBrowserApp>() {
                if let Some((pasta, sel)) = le_navegador(&wb) {
                    v.push(Explorador { h: hw as isize, pasta, sel });
                }
            }
        }
    }
    v
}
/// a seleção que provavelmente abriu a janela do Windows: a da janela do Explorador mais de cima que tenha uma
/// seleção que passe no filtro
pub fn selecao_provavel(filtro: impl Fn(&Explorador) -> bool) -> Option<Explorador> {
    exploradores().into_iter().find(|e| !e.sel.is_empty() && filtro(e))
}
