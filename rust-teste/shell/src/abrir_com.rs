//! "Abrir com", "Como você deseja abrir este arquivo?" e "O Windows não pode abrir este arquivo": as três são a
//! janela do OpenWith.exe. Quando ela aparece (semwin.rs, pelo nome do processo), sai da tela; uma thread acha o
//! arquivo (a linha de comando do OpenWith.exe; aberto pelo COM, com -Embedding, a seleção do Explorador com a mesma
//! extensão) e a folha "Escolher Aplicativo" do Mac aparece no lugar: os apps registrados para a extensão (os
//! recomendados em cima, com ícones), busca, "Sempre Abrir Com" (o mesmo de comum::abrircom, que o Finder usa) e
//! "Outro…" (o diálogo de abrir na pasta dos programas). A janela do Windows fecha. Sem arquivo, ela volta.
//! `abrir_com_mac=0` desliga.
#![allow(dead_code)]

use std::collections::HashSet;
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::folha::{self, Ctl, Evento, Folha, Icone, Linha};
use crate::{liquid, log, semwin, shell, ui};

static VISTOS: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

pub fn ligado() -> bool {
    shell::setting("abrir_com_mac", "1") != "0" && !liquid::leopard()
}
/// uma janela de primeiro nível apareceu (semwin.rs)
pub fn olhar(h: HWND, _cls: &str) {
    if !ligado() {
        return;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    if semwin::exe_do_pid(pid) != "openwith.exe" {
        return;
    }
    unsafe {
        // só a janela principal (com título e visível de verdade), uma vez por processo
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        if r.right - r.left < 120 || r.bottom - r.top < 80 {
            return;
        }
    }
    {
        let mut g = VISTOS.lock().unwrap();
        let v = g.get_or_insert_with(HashSet::new);
        if v.len() > 64 {
            v.clear();
        }
        if !v.insert(pid) {
            return;
        }
    }
    if semwin::tira_da_tela(h).is_none() {
        return;
    }
    let hh = h.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let h = HWND(hh as *mut _);
        let cmd = linha_de_comando(pid).unwrap_or_default();
        let mut arq = arquivo_da_linha(&cmd);
        if arq.is_none() {
            // aberto pelo COM (-Embedding): a extensão vem do texto da janela; o arquivo, da seleção do Explorador
            let ext = extensao_da_janela(h);
            arq = semwin::selecao_provavel(|e| e.sel.len() == 1 && (ext.is_empty() || e.sel[0].to_lowercase().ends_with(&ext))).map(|e| e.sel[0].clone());
        }
        CoUninitialize();
        let Some(arq) = arq else {
            log!("abrir com: não achei o arquivo (linha '{cmd}'); fica a do Windows");
            semwin::devolve(h);
            return;
        };
        shell::na_interface(Box::new(move || {
            let h = HWND(hh as *mut _);
            if escolher_aplicativo(&arq, HWND::default()) {
                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
                log!("abrir com: \"{arq}\" na folha Escolher Aplicativo");
            } else {
                semwin::devolve(h);
            }
        }));
    });
}
/// a linha de comando de outro processo (NtQueryInformationProcess, ProcessCommandLineInformation = 60)
pub fn linha_de_comando(pid: u32) -> Option<String> {
    type Nqip = unsafe extern "system" fn(HANDLE, u32, *mut core::ffi::c_void, u32, *mut u32) -> i32;
    unsafe {
        let nt = GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let f = GetProcAddress(nt, s!("NtQueryInformationProcess"))?;
        let f: Nqip = std::mem::transmute(f);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u8; 8192];
        let mut n = 0u32;
        let st = f(p, 60, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut n);
        let _ = CloseHandle(p);
        if st < 0 {
            return None;
        }
        // UNICODE_STRING { u16 Length; u16 MaximumLength; (padding) PWSTR Buffer } e o texto logo depois
        let len = u16::from_le_bytes([buf[0], buf[1]]) as usize / 2;
        let ptr = usize::from_le_bytes(buf[8..16].try_into().ok()?) as *const u16;
        if ptr.is_null() || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)))
    }
}
/// o arquivo na linha do OpenWith.exe ("C:\Windows\system32\OpenWith.exe" "C:\x\a.foo"); -Embedding não tem
pub fn arquivo_da_linha(cmd: &str) -> Option<String> {
    let mut partes = Vec::new();
    let mut atual = String::new();
    let mut aspas = false;
    for c in cmd.chars() {
        match c {
            '"' => aspas = !aspas,
            ' ' if !aspas => {
                if !atual.is_empty() {
                    partes.push(std::mem::take(&mut atual));
                }
            }
            _ => atual.push(c),
        }
    }
    if !atual.is_empty() {
        partes.push(atual);
    }
    partes.into_iter().skip(1).find(|p| !p.starts_with('-') && !p.starts_with('/') && (p.contains('\\') || p.contains(':')) && std::path::Path::new(p).exists())
}
/// ".txt" do texto da janela ("Selecione um aplicativo para abrir este arquivo .txt"), pela UI Automation
unsafe fn extensao_da_janela(h: HWND) -> String {
    use comum::windows::Win32::UI::Accessibility::*;
    let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return String::new() };
    let Ok(root) = uia.ElementFromHandle(h) else { return String::new() };
    let Ok(c) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_TextControlTypeId.0)) else { return String::new() };
    for _ in 0..10 {
        if let Ok(arr) = root.FindAll(TreeScope_Descendants, &c) {
            for i in 0..arr.Length().unwrap_or(0) {
                let nome = arr.GetElement(i).and_then(|e| e.CurrentName()).map(|b| b.to_string()).unwrap_or_default();
                if let Some(e) = extensao_no_texto(&nome) {
                    return e;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    String::new()
}
pub fn extensao_no_texto(t: &str) -> Option<String> {
    t.split(|c: char| c.is_whitespace() || c == '?' || c == ',' || c == '“' || c == '”' || c == '"').find(|p| p.len() >= 2 && p.len() <= 12 && p.starts_with('.') && p[1..].chars().all(|c| c.is_alphanumeric())).map(|p| p.to_lowercase())
}

// ---------------------------------------------------------------- a folha "Escolher Aplicativo"

struct App {
    h: IAssocHandler,
    nome: String,
    id: String,
}
unsafe fn pw(p: PWSTR) -> String {
    let s_ = from_w(p.as_wide());
    CoTaskMemFree(Some(p.0 as *const _));
    s_
}
fn apps_para(ext: &str) -> (Vec<App>, Vec<App>) {
    let (mut rec, mut out) = (Vec::new(), Vec::new());
    let mut vistos = HashSet::new();
    let ew = wz(ext);
    for (filtro, recomendado) in [(ASSOC_FILTER_RECOMMENDED, true), (ASSOC_FILTER_NONE, false)] {
        unsafe {
            let Ok(en) = SHAssocEnumHandlers(pc(&ew), filtro) else { continue };
            for _ in 0..80 {
                let mut h = [None];
                let mut got = 0u32;
                if en.Next(&mut h, Some(&mut got)).is_err() || got == 0 {
                    break;
                }
                let Some(h) = h[0].take() else { break };
                let id = comum::abrircom::nome_de(&h);
                let nome = h.GetUIName().map(|p| pw(p)).unwrap_or_else(|_| id.clone());
                if id.is_empty() || !vistos.insert(id.to_lowercase()) {
                    continue;
                }
                let a = App { h, nome, id };
                if recomendado {
                    rec.push(a);
                } else {
                    out.push(a);
                }
            }
        }
    }
    rec.sort_by_key(|a| a.nome.to_lowercase());
    out.sort_by_key(|a| a.nome.to_lowercase());
    (rec, out)
}
fn icone_do_app(id: &str) -> Option<ui::Img> {
    let img = if std::path::Path::new(id).is_absolute() {
        ui::shell_image(id, 64, true)
    } else if id.contains('!') {
        ui::shell_image(&format!("shell:AppsFolder\\{id}"), 64, true)
    } else {
        None
    };
    img.map(|i| ui::reduz(i, 64))
}
/// a folha do Mac para abrir `arq` (também usada pelo Finder do Shell e pelas pilhas, se quiserem). false: não abriu
pub fn escolher_aplicativo(arq: &str, dono: HWND) -> bool {
    let nome = arq.rsplit(['\\', '/']).next().unwrap_or(arq).to_string();
    let ext = match nome.rfind('.') {
        Some(i) if i > 0 => nome[i..].to_lowercase(),
        _ => String::new(),
    };
    let (rec, out) = if ext.is_empty() { (Vec::new(), Vec::new()) } else { apps_para(&ext) };
    let atual = comum::abrircom::escolhido(&ext).unwrap_or_default();
    let mut linhas = Vec::new();
    let mut apps: Vec<Option<App>> = Vec::new();
    if !rec.is_empty() {
        linhas.push(Linha { texto: tr("Aplicativos Recomendados"), secao: true, ..Default::default() });
        apps.push(None);
    }
    for a in rec {
        linhas.push(Linha { img: icone_do_app(&a.id), simbolo: "square.grid.2x2.fill".into(), texto: a.nome.clone(), dado: a.id.clone(), ..Default::default() });
        apps.push(Some(a));
    }
    if !out.is_empty() {
        linhas.push(Linha { texto: tr("Outros Aplicativos"), secao: true, ..Default::default() });
        apps.push(None);
    }
    for a in out {
        linhas.push(Linha { img: icone_do_app(&a.id), simbolo: "square.grid.2x2.fill".into(), texto: a.nome.clone(), dado: a.id.clone(), ..Default::default() });
        apps.push(Some(a));
    }
    let mut lista = Ctl::lista(linhas, 8, 30.0, true);
    if let Ctl::Lista { linhas, sel, vazio, .. } = &mut lista {
        *vazio = tr("Nenhum aplicativo encontrado para este tipo de arquivo.");
        if let Some(i) = linhas.iter().position(|l| !atual.is_empty() && l.dado.eq_ignore_ascii_case(&atual)) {
            *sel = i as i32;
        }
    }
    let fo = Folha {
        titulo: tr("Escolha um aplicativo para abrir o documento “{}”.").replace("{}", &nome),
        texto: String::new(),
        icone: Icone::Arquivo(arq.to_string()),
        ctls: vec![lista, Ctl::Marca { rotulo: tr("Sempre Abrir Com"), on: false }],
        botoes: vec![tr("Cancelar"), tr("Abrir")],
        botoes_esq: vec![tr("Outro…")],
        esc: 0,
        largura: 480.0,
        dono,
        ..Default::default()
    };
    let arq = arq.to_string();
    folha::abrir(
        fo,
        Box::new(move |e, fo| {
            let abre = match e {
                Evento::Botao(1) | Evento::Duplo(_) => true,
                Evento::Botao(100) => {
                    outro(arq.clone());
                    return true;
                }
                Evento::Botao(_) => return true,
                Evento::Mudou(_) => return false,
            };
            if !abre {
                return false;
            }
            let sel = fo.ctls[0].valor();
            let sempre = fo.ctls[1].marcado();
            let Some(Some(app)) = apps.get(sel.max(0) as usize) else { return false };
            if sempre && !ext.is_empty() {
                comum::abrircom::guardar(&ext, &app.id);
                unsafe {
                    // o padrão do Windows também, quando ele deixa (programas comuns; o hash da escolha protege o resto)
                    let d = wz(&app.nome);
                    let _ = app.h.MakeDefault(pc(&d));
                }
            }
            let ok = comum::ctxmenu::get_ui_object::<IDataObject>(HWND::default(), &[arq.clone()]).and_then(|d| unsafe { app.h.Invoke(&d) }).is_ok();
            if !ok {
                shell::abrir(Some("open"), &app.id, &format!("\"{arq}\""), "", SW_SHOWNORMAL);
            }
            log!("abrir com: \"{arq}\" em {} ({})", app.nome, if sempre { "sempre" } else { "uma vez" });
            true
        }),
    )
}
/// "Outro…": o diálogo de abrir (o do Finder, com o DialogoMac) na pasta dos programas, numa thread; abre com o escolhido
fn outro(arq: String) {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if let Ok(d) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) {
            let (n1, f1) = (wz(&tr("Aplicativos")), wz("*.exe;*.lnk;*.com;*.bat;*.cmd"));
            let tipos = [COMDLG_FILTERSPEC { pszName: pc(&n1), pszSpec: pc(&f1) }];
            let _ = d.SetFileTypes(&tipos);
            let titulo = wz(&tr("Escolher Aplicativo"));
            let _ = d.SetTitle(pc(&titulo));
            let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
            if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(pc(&wz(&pf)), None) {
                let _ = d.SetFolder(&item);
            }
            if d.Show(None).is_ok() {
                if let Ok(p) = d.GetResult().and_then(|i| i.GetDisplayName(SIGDN_FILESYSPATH)) {
                    let exe = pw(p);
                    log!("abrir com: \"{arq}\" em {exe} (Outro…)");
                    shell::na_interface(Box::new(move || shell::abrir(Some("open"), &exe, &format!("\"{arq}\""), "", SW_SHOWNORMAL)));
                }
            }
        }
        CoUninitialize();
    });
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn extensao() {
        assert_eq!(extensao_no_texto("Select an app to open this .txt file"), Some(".txt".into()));
        assert_eq!(extensao_no_texto("Como você deseja abrir arquivos .PDF?"), Some(".pdf".into()));
        assert_eq!(extensao_no_texto("Open with"), None);
    }
}
