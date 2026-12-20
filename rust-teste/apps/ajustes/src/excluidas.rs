//! Ajustes > Experimental > Janelas > "Apps sem os botões do Mac" (pedido no Discord, IggY: um tema do Discord que já
//! tem os botões do Mac não pode receber outros). A lista é o mesmo %APPDATA%\Shell\janelas-excluidas.txt que o Shell
//! (shell\src\janelas.rs) e o WacOSTitleBars.exe já liam: um programa por linha, nome do .exe ou parte do caminho, '#'
//! comenta. Antes só dava para editar o arquivo à mão. Ao mudar, o Shell recebe ShellJanelasExcluidas e relê na hora.
use std::ffi::c_void;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::modelo::*;
use crate::paginas::*;
use crate::paginas2::shell_msg_window;
use crate::{rebuild, window};

fn arquivo() -> std::path::PathBuf {
    data_path("janelas-excluidas.txt")
}
/// as linhas que valem (sem comentários e vazias), em minúsculas como o Shell compara
pub fn lista() -> Vec<String> {
    app2d::read_lines(&arquivo()).into_iter().map(|l| l.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}
fn gravar(novas: &[String]) {
    // mantém os comentários do arquivo (o Shell cria um com a explicação)
    let mut v: Vec<String> = app2d::read_lines(&arquivo()).into_iter().filter(|l| l.trim().starts_with('#')).collect();
    if v.is_empty() {
        v.push("# Um programa por linha (nome do .exe ou parte do caminho). Estes nunca recebem a barra de título do Mac.".into());
    }
    v.extend(novas.iter().cloned());
    app2d::write_lines(&arquivo(), &v);
    if let Some(sh) = shell_msg_window() {
        unsafe {
            let _ = PostMessageW(sh, reg_msg("ShellJanelasExcluidas"), WPARAM(0), LPARAM(0));
        }
    }
    rebuild();
}
fn acrescentar(exe: &str) {
    let e = exe.trim().to_lowercase();
    if e.is_empty() {
        return;
    }
    let mut l = lista();
    if !l.iter().any(|x| x.to_lowercase() == e) {
        l.push(e);
        gravar(&l);
    }
}
fn tirar(item: &str) {
    let l: Vec<String> = lista().into_iter().filter(|x| x != item).collect();
    gravar(&l);
}
/// os .exe dos apps com janela aberta agora (para escolher sem procurar o arquivo)
pub fn apps_abertos() -> Vec<String> {
    apps_abertos_com(false)
}
/// `wacos`: inclui os apps do WacOS (a lista das animações líquidas)
pub fn apps_abertos_com(wacos: bool) -> Vec<String> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let (v, wacos) = &mut *(l.0 as *mut (Vec<String>, bool));
        let sty = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
        let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 || ex.contains(WS_EX_TOOLWINDOW) || sty.contains(WS_CHILD) || !GetWindow(h, GW_OWNER).unwrap_or_default().0.is_null() {
            return TRUE;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        if let Ok(ph) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut b = [0u16; 260];
            let mut n = b.len() as u32;
            if QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok() {
                let full = String::from_utf16_lossy(&b[..n as usize]).to_lowercase();
                let exe = full.rsplit('\\').next().unwrap_or("").to_string();
                // os apps do WacOS e o Explorer nunca recebem a DLL: não adianta listar
                if !exe.is_empty() && (*wacos || !exe.contains("wacos")) && exe != "wacosshell.exe" && exe != "explorer.exe" && exe != "applicationframehost.exe" && !v.contains(&exe) {
                    v.push(exe);
                }
            }
            let _ = CloseHandle(ph);
        }
        TRUE
    }
    let mut v: (Vec<String>, bool) = (Vec::new(), wacos);
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v.0.sort();
    v.0
}
fn escolher_exe() -> Option<String> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let nome = wz(&tr("Programas"));
        let f = [COMDLG_FILTERSPEC { pszName: pc(&nome), pszSpec: w!("*.exe") }];
        let _ = d.SetFileTypes(&f);
        let o = d.GetOptions().unwrap_or_default();
        let _ = d.SetOptions(o | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST);
        let t = wz(&tr("Escolha o programa que fica sem os botões do Mac"));
        let _ = d.SetTitle(pc(&t));
        d.Show(window()).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = from_w(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const c_void));
        s.rsplit('\\').next().map(|x| x.to_string())
    }
}
/// a linha que leva à página (vai no grupo Janelas do Experimental)
pub fn linha() -> Row {
    link_subpagina_v("Apps sem os botões do Mac", "Apps sem os botões do Mac", pagina, 0xE8BB, C_GRAY, || {
        let n = lista().len();
        if n == 0 { tr("Nenhum") } else { n.to_string() }
    })
}
pub fn pagina() -> Page {
    let mut p = Page::default();
    let mut gr = g(vec![], "Apps sem os botões do Mac", "Estes programas ficam com a barra de título do Windows. Útil quando um app já desenha os próprios botões do Mac (um tema do Discord, por exemplo). Tirar um app da lista vale nas janelas que ele abrir depois; reabra o app para ver a barra do Mac de novo.");
    for item in lista() {
        let i2 = item.clone();
        gr.rows.push(button(&item, "Remover", move || tirar(&i2), ""));
    }
    if gr.rows.is_empty() {
        gr.rows.push(note("Nenhum app na lista."));
    }
    p.groups.push(gr);
    p.groups.push(plain(buttons(vec![("Escolher Programa…", f0(|| {
        if let Some(e) = escolher_exe() {
            acrescentar(&e);
        }
    }))])));
    let ja = lista();
    let abertos: Vec<String> = apps_abertos().into_iter().filter(|e| !ja.iter().any(|x| x.to_lowercase() == *e)).collect();
    if !abertos.is_empty() {
        let mut ga = g(vec![], "Apps abertos", "Toque em Adicionar para tirar os botões do Mac do app. As janelas dele voltam à barra do Windows na hora.");
        for e in abertos {
            let e2 = e.clone();
            ga.rows.push(button(&e, "Adicionar", move || acrescentar(&e2), ""));
        }
        p.groups.push(ga);
    }
    p
}

fn add_rule(exe: &str, key: &str) {
    let exe = exe.trim().to_lowercase();
    if !exe.ends_with(".exe") || exe.contains(['|', '\n', '\r']) {
        return;
    }
    let mut items = rules(key);
    if !items.contains(&exe) {
        items.push(exe);
        crate::set_setting(key, &items.join("|"));
        rebuild();
    }
}

fn rules(key: &str) -> Vec<String> {
    crate::setting(key, "").split('|').filter(|s| !s.is_empty()).map(str::to_owned).collect()
}

pub fn compatibility() -> Page {
    let mut p = Page::default();
    for (key, label) in [
        ("native_animation_apps", "Usar animações nativas"),
        ("native_menu_apps", "Usar menus nativos sem o vidro do WacOS"),
        ("native_controls_apps", "Usar os controles do Windows dentro do app"),
    ] {
        let mut gr = g(vec![], label, "As exceções valem para todos os programas com o mesmo nome de arquivo. Os botões do Mac têm uma lista separada.");
        for exe in rules(key) {
            let item = exe.clone();
            gr.rows.push(button(&exe, "Remover", move || {
                let mut items = rules(key);
                items.retain(|s| s != &item);
                crate::set_setting(key, &items.join("|"));
                rebuild();
            }, ""));
        }
        gr.rows.push(button(label, "Escolher Programa…", move || {
            if let Some(path) = app2d::pick_file(false, &[("Programas", "*.exe")], None, None) {
                if let Some(name) = std::path::Path::new(&path).file_name().and_then(|s| s.to_str()) {
                    add_rule(name, key);
                }
            }
        }, ""));
        p.groups.push(gr);
    }
    p
}
