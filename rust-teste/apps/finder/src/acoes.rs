//! main.cpp: ações sobre os itens e os menus. O menu de contexto na ordem e com os nomes do Mac (Abrir, Abrir Com ›,
//! Mover para o Lixo, Obter Informações, Renomear, Comprimir, Duplicar, Criar Atalho, Visualização Rápida, Copiar,
//! Copiar como Nome de Caminho, Compartilhar, etiquetas, Ações Rápidas = o menu do Windows); a Lixeira com Devolver e
//! Apagar Imediatamente; o menu do título (o caminho) e da barra de caminho; os botões da barra de ferramentas.
#![allow(dead_code)]

use std::ffi::c_void;

use comum::ctxmenu::{Dot, Item};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::*;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::System::Ole::{OleSetClipboard, CF_HDROP, DROPEFFECT_MOVE};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::base::*;
use crate::estado::*;
use crate::opcoes::*;
use crate::painel::new_tab;
use crate::pasta::*;
use crate::vistas::*;
use crate::{pastacor, shellmenu, tags};

pub const WM_APP_ZIPDONE: u32 = WM_APP + 30;

fn ext_lower(p: &str) -> String {
    std::path::Path::new(p).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default()
}
fn open_with_flags() -> OPEN_AS_INFO_FLAGS {
    OAIF_ALLOW_REGISTRATION | OAIF_EXEC
}
fn should_fallback_open_with(hr: HRESULT) -> bool {
    hr != S_OK && hr != HRESULT::from_win32(ERROR_CANCELLED.0)
}
#[cfg(test)]
#[test]
fn open_with_dialog_flags_and_cancel_handling() {
    let f = open_with_flags();
    assert_eq!(f.0 & OAIF_ALLOW_REGISTRATION.0, OAIF_ALLOW_REGISTRATION.0);
    assert_eq!(f.0 & OAIF_EXEC.0, OAIF_EXEC.0);
    assert!(!should_fallback_open_with(S_OK));
    assert!(!should_fallback_open_with(HRESULT::from_win32(ERROR_CANCELLED.0)));
    assert!(should_fallback_open_with(E_FAIL));
}
fn spans_multiple_folders(paths: &[String]) -> bool {
    let Some(first) = paths.first() else { return false };
    let p0 = parent(first).to_lowercase();
    paths[1..].iter().any(|p| parent(p).to_lowercase() != p0)
}
/// Writes CF_HDROP (+ Preferred DropEffect for cut) directly so multi-folder selections (e.g. Search results) keep every item.
fn set_files_clipboard(paths: &[String], cut: bool) -> bool {
    let mut wide: Vec<u16> = Vec::new();
    for p in paths {
        wide.extend(p.encode_utf16());
        wide.push(0);
    }
    wide.push(0);
    let head = std::mem::size_of::<DROPFILES>();
    let Some(byte_len) = wide.len().checked_mul(2).and_then(|n| head.checked_add(n)) else {
        return false;
    };
    unsafe {
        if OpenClipboard(s().hwnd).is_err() {
            return false;
        }
        let mut ok = EmptyClipboard().is_ok();
        if ok {
            if let Ok(h) = GlobalAlloc(GHND, byte_len) {
                let ptr = GlobalLock(h) as *mut u8;
                if ptr.is_null() {
                    let _ = GlobalFree(h);
                    ok = false;
                } else {
                    let df = ptr as *mut DROPFILES;
                    (*df).pFiles = head as u32;
                    (*df).fWide = true.into();
                    std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr.add(head), wide.len() * 2);
                    let _ = GlobalUnlock(h);
                    if SetClipboardData(CF_HDROP.0 as u32, HANDLE(h.0)).is_err() {
                        let _ = GlobalFree(h);
                        ok = false;
                    }
                }
            } else {
                ok = false;
            }
        }
        if ok && cut {
            let cf = RegisterClipboardFormatW(w!("Preferred DropEffect"));
            if cf != 0 {
                if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, 4) {
                    let ptr = GlobalLock(h) as *mut u32;
                    if ptr.is_null() {
                        let _ = GlobalFree(h);
                        ok = false;
                    } else {
                        *ptr = DROPEFFECT_MOVE.0;
                        let _ = GlobalUnlock(h);
                        if SetClipboardData(cf, HANDLE(h.0)).is_err() {
                            let _ = GlobalFree(h);
                            ok = false;
                        }
                    }
                } else {
                    ok = false;
                }
            }
        }
        let _ = CloseClipboard();
        ok
    }
}
pub fn run_verb(verb: &str) {
    let mut paths = selected_paths();
    if paths.is_empty() {
        return;
    }
    if s().tag_view == VIEW_TRASH && (verb == "copy" || verb == "cut") {
        trash_clipboard(&paths, verb == "cut");
        return;
    }
    // issue #1296: in Search / virtual views, selected files can live in different folders; don't drop everything outside paths[0]'s folder.
    if (verb == "copy" || verb == "cut") && spans_multiple_folders(&paths) {
        if crate::modo_foto() {
            return;
        }
        if !set_files_clipboard(&paths, verb == "cut") {
            flash(&tr("Não foi possível concluir a ação"));
        }
        return;
    }
    let folder = if s().folder.is_empty() { parent(&paths[0]) } else { s().folder.clone() };
    if s().folder.is_empty() {
        paths = same_folder_as(&paths);
    }
    if crate::modo_foto() {
        return;
    }
    if verb == "windows.modernshare" {
        if comum::compartilhar::mostrar(s().hwnd, &paths).is_err() {
            flash(&tr("Não foi possível concluir a ação"));
        }
        return;
    }
    let hr = shellmenu::invoke_verb(s().hwnd, &folder, &paths, verb);
    if hr.is_err() {
        flash(&tr("Não foi possível concluir a ação"));
    } else if verb == "delete" {
        record_trash(&paths);
    }
}
/// Copiar/Recortar na Lixeira (Discord, #199): pela própria Lixeira. Pelos arquivos $Rxxxx soltos, colar numa pasta
/// trazia o arquivo com o nome de dentro da Lixeira ($Rxxxx.ext) e deixava o $I dele para trás.
fn trash_clipboard(paths: &[String], cut: bool) {
    if crate::modo_foto() {
        return;
    }
    if cut && trash_verb(paths, "cut") > 0 {
        return;
    }
    let Some(d) = trash_data_object(paths) else {
        flash(&tr("Não foi possível concluir a ação"));
        return;
    };
    unsafe {
        if cut {
            // sem o verbo "cut" da Lixeira: o mesmo pedido de mover que o Explorador grava
            let cf = RegisterClipboardFormatW(w!("Preferred DropEffect"));
            if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, 4) {
                let p = GlobalLock(h) as *mut u32;
                if !p.is_null() {
                    *p = DROPEFFECT_MOVE.0;
                    let _ = GlobalUnlock(h);
                    let fe = FORMATETC { cfFormat: cf as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
                    let mut sm = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: h }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
                    if d.SetData(&fe, &mut sm, true).is_err() {
                        let _ = GlobalFree(h);
                    }
                } else {
                    let _ = GlobalFree(h);
                }
            }
        }
        if OleSetClipboard(&d).is_err() {
            flash(&tr("Não foi possível concluir a ação"));
        }
    }
}
/// liga ou desliga a etiqueta `t` nos itens (gravando no próprio arquivo); t < 0 tira todas
pub fn set_tag(paths: &[String], t: i32, on: bool) {
    let mut fails = 0;
    for p in paths {
        let cur = tags::read(p);
        let m = if t < 0 {
            0
        } else if on {
            cur | 1 << t
        } else {
            cur & !(1 << t)
        };
        if m == cur {
            continue;
        }
        if !tags::write(p, m) {
            fails += 1;
            continue;
        }
        for e in s().items.iter_mut().chain(s().all.iter_mut()) {
            if same_path(&e.path, p) {
                e.tags = m;
            }
        }
    }
    if fails > 0 {
        flash(&format!("{}{fails}{}", tr("Não foi possível marcar "), tr(" item(ns): o disco precisa ser NTFS local")));
    }
    if s().tag_view >= 0 {
        crate::vistas::refresh_tag_view();
    }
    crate::invalidate();
}
fn all_have(t: usize) -> bool {
    s().items.iter().all(|e| !e.sel || e.tags & (1 << t) != 0)
}
/// menu do botão de etiqueta: cores com ✓ nas que todos os selecionados já têm
fn show_tag_menu(p: POINT) {
    let paths = selected_paths();
    if paths.is_empty() {
        return;
    }
    let mut items: Vec<Item> = (0..tags::COUNT).map(|t| Item::new(tr(tags::NAMES[t]), 1 + t as i32).checked(all_have(t))).collect();
    items.push(Item::sep());
    items.push(Item::new(tr("Remover Todas as Etiquetas"), 20));
    let id = ctxmenu::show_items(s().hwnd, p, &items);
    if id == 20 {
        set_tag(&paths, -1, false);
    } else if id >= 1 && id as usize <= tags::COUNT {
        set_tag(&paths, id - 1, !items[id as usize - 1].checked);
    }
}
pub fn open_new_window(folder: &str) {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    shell_open(&exe, Some(&format!("\"{folder}\"")));
}
/// clique direito num item da barra lateral
fn show_sidebar_menu(k: usize, screen: POINT) {
    let e = s().side[k].clone();
    let mut items = vec![Item::new(tr("Abrir"), 1), Item::new(tr("Abrir em Nova Aba"), 6), Item::new(tr("Abrir em Nova Janela"), 2), Item::sep()];
    if e.fav >= 0 {
        items.push(Item::new(tr("Remover da Barra Lateral"), 3));
        items.push(Item::sep());
    }
    items.push(Item::new(tr("Obter Informações"), 4));
    items.push(Item::new(tr("Mais opções do Windows"), 5));
    let id = ctxmenu::show_items(s().hwnd, screen, &items);
    let par = parent(&e.path);
    match id {
        1 => navigate(&e.path, true, "", false),
        2 => open_new_window(&e.path),
        6 => new_tab(&e.path),
        3 => crate::lateral::remove_favorite(e.fav),
        4 => get_info(vec![e.path.clone()]),
        5 => {
            shellmenu::show(s().hwnd, screen, if par.is_empty() { &e.path } else { &par }, &[e.path.clone()], false);
        }
        _ => {}
    }
    crate::invalidate();
}
pub(crate) fn stem_of(name: &str) -> (String, String) {
    match name.rfind('.') {
        Some(d) if d > 0 => (name[..d].to_string(), name[d..].to_string()),
        _ => (name.to_string(), String::new()),
    }
}
pub(crate) fn free_name(folder: &str, stem: &str, ext: &str) -> String {
    let mut n = format!("{stem}{ext}");
    let mut k = 2;
    while std::fs::symlink_metadata(join(folder, &n)).is_ok() {
        n = format!("{stem} {k}{ext}");
        k += 1;
    }
    n
}
pub fn compress_selected() {
    let paths = selected_paths();
    compress_items(&paths);
}
/// Comprimir, como no Finder: um item vira "nome completo.zip" ao lado; vários, "Arquivo.zip". Montado numa thread
/// (zipar.rs, GitLab #11: sem o tar.exe); no fim o Finder seleciona o .zip.
fn compress_items(paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    let folder = parent(&paths[0]);
    let base = if paths.len() == 1 { file_name(&paths[0]) } else { tr("Arquivo") };
    let zip = join(&folder, &free_name(&folder, &base, ".zip"));
    let paths = paths.to_vec();
    flash(&tr("Comprimindo…"));
    crate::set_timer(crate::T_ZIP, 150);
    let h = s().hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        // code: bit 0 = deu certo; do bit 8 em diante, quantos itens ficaram de fora (em uso, sem permissão)
        let code = match crate::zipar::comprime(&paths, &zip) {
            Ok(fora) => 1 | (fora.min(0xFFFF) << 8),
            Err(e) => {
                eprintln!("finder: comprimir falhou: {e}");
                0
            }
        };
        let z = Box::into_raw(Box::new(zip));
        if PostMessageW(HWND(h as *mut c_void), WM_APP_ZIPDONE, WPARAM(code), LPARAM(z as isize)).is_err() {
            drop(Box::from_raw(z)); // a janela já fechou
        }
    });
}
/// roda um programa escondido e devolve o código de saída (1 se nem abriu)
fn run_hidden(cmd: &str) -> u32 {
    unsafe {
        let mut cw = wz(cmd);
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, dwFlags: STARTF_USESHOWWINDOW, wShowWindow: SW_HIDE.0 as u16, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        let mut code = 1u32;
        if CreateProcessW(PCWSTR::null(), PWSTR(cw.as_mut_ptr()), None, None, false, CREATE_NO_WINDOW, None, PCWSTR::null(), &si, &mut pi).is_ok() {
            WaitForSingleObject(pi.hProcess, INFINITE);
            let _ = GetExitCodeProcess(pi.hProcess, &mut code);
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        code
    }
}
pub fn is_archive(p: &str) -> bool {
    !is_dir(p) && [".zip", ".7z", ".tar", ".gz", ".tgz", ".rar"].contains(&ext_lower(p).as_str())
}

fn archive_utility() -> std::path::PathBuf {
    exe_dir().join(comum::nomes::EXE_ARCHIVE)
}

/// o Utilitário de Arquivamento é opcional (pedido de 07/12/2026): Ajustes > Geral > Apps Padrão, desligado de
/// fábrica. Desligado, o Finder comprime e expande .zip sozinho e o duplo clique abre o arquivo no app do Windows
pub fn utility_on() -> bool {
    comum::ajustes::setting("arquivador_padrao", "0") == "1" && archive_utility().is_file()
}

pub fn launch_archive(mode: &str, paths: &[String]) -> bool {
    if !utility_on() {
        return false;
    }
    std::process::Command::new(archive_utility()).arg(mode).args(paths).spawn().is_ok()
}

pub fn is_zip(p: &str) -> bool {
    ext_lower(p) == ".zip" && !is_dir(p)
}
/// O menu "Expandir aqui" e a abertura pela linha de comando mantêm o item único.
pub fn expand_one(z: &str) -> Option<String> {
    extract_next_to(z, false)
}

fn extract_next_to(z: &str, always_folder: bool) -> Option<String> {
    unsafe {
        let sys = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()) + "\\System32";
        let folder = parent(z);
        let (stem, _) = stem_of(&file_name(z));
        // Nunca apagar uma pasta preexistente. Outra janela pode estar extraindo o mesmo ZIP.
        let id = CoCreateGuid().ok()?;
        // O Dropbox trata o prefixo .~ como temporário. Assim só começa a
        // sincronizar os arquivos após a troca para o nome definitivo.
        let tmp = join(&folder, &format!(".~expandindo-{id:?}"));
        std::fs::create_dir(&tmp).ok()?;
        // GitLab #11: pelo zip do próprio Finder (o tar.exe caía com emoji no nome); o tar fica de reserva
        let code = match crate::zipar::extrai(z, &tmp) {
            Ok(()) => 0,
            Err(_) if always_folder || crate::zipar::cancelado() => {
                let _ = std::fs::remove_dir_all(&tmp);
                return None;
            }
            Err(e) => {
                eprintln!("finder: expandir pelo zip falhou ({e}); tenta o tar.exe");
                let _ = std::fs::remove_dir_all(&tmp);
                std::fs::create_dir(&tmp).ok()?;
                let rc = run_hidden(&format!("\"{sys}\\tar.exe\" -x -f \"{z}\" -C \"{tmp}\""));
                if rc == 0 {
                    if let Some(origin) = crate::zipar::read_origin_mark(std::path::Path::new(z)) {
                        crate::zipar::apply_origin_mark_recursive(std::path::Path::new(&tmp), &origin);
                    }
                }
                rc
            }
        };
        let itens: Vec<std::fs::DirEntry> = std::fs::read_dir(&tmp).map(|r| r.flatten().collect()).unwrap_or_default();
        if code != 0 || itens.is_empty() {
            let _ = std::fs::remove_dir_all(&tmp);
            return None;
        }
        if always_folder {
            // Publicar só depois da extração completa, sem substituir um destino criado em paralelo.
            let stem = stem.trim_end_matches([' ', '.']);
            let stem = if stem.is_empty() { "ZIP" } else { stem };
            let d = join(&folder, &free_name(&folder, stem, ""));
            if rename_no_replace(&tmp, &d).is_ok() {
                return Some(d);
            }
            let _ = std::fs::remove_dir_all(&tmp);
            return None;
        }
        let destino = if itens.len() == 1 {
            // um item só no topo: ele mesmo vai para o lado do zip
            let nome = itens[0].file_name().to_string_lossy().to_string();
            let (st, ex) = if itens[0].path().is_dir() { (nome.clone(), String::new()) } else { stem_of(&nome) };
            let d = join(&folder, &free_name(&folder, &st, &ex));
            let r = std::fs::rename(itens[0].path(), &d);
            let _ = std::fs::remove_dir_all(&tmp);
            r.map(|_| d)
        } else {
            let d = join(&folder, &free_name(&folder, &stem, ""));
            std::fs::rename(&tmp, &d).map(|_| d)
        };
        match destino {
            Ok(d) => Some(d),
            Err(_e) => {
                let _ = std::fs::remove_dir_all(&tmp);
                None
            }
        }
    }
}
/// Expandir (issue #491), como o Utilitário de Compactação do Mac: "x.zip" vira a pasta "x" ao lado (ou, se o zip
/// tem um item só no topo, esse item); nome em uso ganha " 2". Feito pelo tar.exe do Windows numa pasta temporária
/// ao lado (nada pela metade fica com o nome final) e sem as janelas de progresso que travavam (WinRAR, Explorador).
fn expand_items(paths: &[String]) {
    let zips: Vec<String> = paths.iter().filter(|p| is_zip(p)).cloned().collect();
    expand_async(zips, false);
}

fn expand_async(zips: Vec<String>, always_folder: bool) {
    if zips.is_empty() {
        return;
    }
    flash(&tr("Expandindo…"));
    crate::set_timer(crate::T_ZIP, 150);
    let h = s().hwnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let mut ultimo = String::new();
        let mut ok = true;
        for z in &zips {
            match extract_next_to(z, always_folder) {
                Some(d) => ultimo = d,
                None => ok = false,
            }
        }
        let code = 2 | (ok && !ultimo.is_empty()) as usize;
        let z = Box::into_raw(Box::new(ultimo));
        if PostMessageW(HWND(h as *mut c_void), WM_APP_ZIPDONE, WPARAM(code), LPARAM(z as isize)).is_err() {
            drop(Box::from_raw(z));
        }
    });
}
/// fim do Comprimir (code 0/1) ou do Expandir (2/3): seleciona o resultado
pub fn on_zip_done(code: usize, z: String) {
    let ok = code & 1 != 0;
    let fora = code >> 8;
    crate::kill_timer(crate::T_ZIP);
    if !ok && crate::zipar::cancelado() {
        flash(&tr("Cancelado"));
        crate::invalidate();
        return;
    }
    if code & 2 == 0 && ok && fora > 0 {
        flash(&tr_pick("Comprimido; {} itens em uso ou sem permissão ficaram de fora", "Compressed; {} items in use or without permission were left out").replace("{}", &fora.to_string()));
    }
    if code & 2 != 0 && !ok {
        flash(&tr("Não foi possível expandir"));
        if z.is_empty() {
            return;
        }
    } else if !ok {
        flash(&tr("Não foi possível comprimir"));
        return;
    }
    if same_path(&parent(&z), &s().folder) {
        s().select_after_reload = file_name(&z);
        reload();
    }
}
/// Duplicar: "nome cópia.ext" na mesma pasta, como no Finder
fn duplicate_items(paths: &[String]) {
    if s().async_file_ops && !paths.is_empty() {
        let dest = parent(&paths[0]);
        crate::fileops::enqueue_batch(s().hwnd, paths.to_vec(), dest, crate::fileops::OpKind::Duplicate, crate::conflito::Escolha::ManterAmbos);
        return;
    }
    let mut last = String::new();
    let mut pedidos = Vec::new();
    for p in paths {
        let folder = parent(p);
        let (mut stem, mut ext) = stem_of(&file_name(p));
        if is_dir(p) {
            stem += &ext;
            ext.clear();
        }
        last = free_name(&folder, &format!("{stem}{}", tr(" cópia")), &ext);
        pedidos.push(crate::conflito::Pedido { origem: p.clone(), pasta: folder, novo: Some(last.clone()), mover: false });
    }
    if paths.len() == 1 {
        s().select_after_reload = last;
    }
    // a cópia anda numa thread própria: o Finder continua respondendo (o Windows mostra o progresso)
    crate::conflito::em_segundo_plano(s().hwnd, FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR, pedidos);
}
/// Criar Atalho: "nome atalho" ao lado (o alias do Mac)
fn make_alias(paths: &[String]) {
    let mut last = String::new();
    unsafe {
        for p in paths {
            let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { continue };
            let folder = parent(p);
            let (pw, fw) = (wz(p), wz(&folder));
            let _ = sl.SetPath(pc(&pw));
            let _ = sl.SetWorkingDirectory(pc(&fw));
            let (stem, _) = stem_of(&file_name(p));
            last = free_name(&folder, &format!("{stem}{}", tr(" atalho")), ".lnk");
            if let Ok(pf) = sl.cast::<IPersistFile>() {
                let dst = wz(&join(&folder, &last));
                let _ = pf.Save(pc(&dst), true);
            }
        }
    }
    if paths.len() == 1 {
        s().select_after_reload = last;
    }
    reload();
}
/// "Usar como Imagem da Mesa" (issue #58): o Shell é avisado primeiro e o Windows grava o novo papel de parede
fn imagem_de_mesa(p: &str) -> bool {
    [".jpg", ".jpeg", ".png", ".bmp", ".gif", ".tif", ".tiff", ".webp", ".heic", ".jfif"].contains(&ext_lower(p).as_str())
}
fn usar_como_mesa(p: &str) {
    unsafe {
        if let Some(sh) = find_window("ShellMensagens") {
            let pw = wz(p);
            let cd = COPYDATASTRUCT { dwData: 0x4C504150, cbData: (pw.len() * 2) as u32, lpData: pw.as_ptr() as *mut c_void };
            let mut r = 0usize;
            SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 300, Some(&mut r));
        }
        let pw = wz(p);
        let ok = match CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) {
            Ok(dw) => dw.SetWallpaper(PCWSTR::null(), pc(&pw)).is_ok(),
            Err(_) => SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(pw.as_ptr() as *mut c_void), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE).is_ok(),
        };
        if !ok {
            flash(&tr("Não foi possível usar esta imagem na mesa"));
        }
    }
}
fn rename_path(p: &str) {
    if let Some(i) = s().items.iter().position(|e| same_path(&e.path, p)) {
        start_rename(i as i32);
    }
}
fn terminal_exe() -> std::path::PathBuf {
    exe_dir().join("WacOSTerminal.exe")
}
/// o menu do Finder (itens ou fundo da pasta)
fn show_mac_menu(screen: POINT, folder: &str, paths: &[String]) {
    const M_OPEN: i32 = 1;
    const M_OPENTAB: i32 = 2;
    const M_TRASH: i32 = 3;
    const M_INFO: i32 = 4;
    const M_RENAME: i32 = 5;
    const M_ZIP: i32 = 6;
    const M_DUP: i32 = 7;
    const M_ALIAS: i32 = 8;
    const M_QL: i32 = 9;
    const M_COPY: i32 = 10;
    const M_SHARE: i32 = 11;
    const M_MORE: i32 = 12;
    const M_NEWFOLDER: i32 = 13;
    const M_PASTE: i32 = 14;
    const M_VIEWOPTS: i32 = 15;
    const M_TERMINAL: i32 = 16;
    const M_TAGNONE: i32 = 17;
    const M_RUNPS: i32 = 18;
    const M_RUNADMIN: i32 = 19;
    const M_COPYPATH: i32 = 20;
    const M_HIDDEN: i32 = 21;
    const M_WALLPAPER: i32 = 22;
    const M_DOCK: i32 = 23; // Adicionar ao Dock (pastas, issue #469)
    const M_UNZIP: i32 = 24;
    const M_ARCHIVE: i32 = 25;
    const M_EXPAND_TO: i32 = 26;
    const M_COMPRESS_AS: i32 = 27;
    const M_LAUNCHPAD: i32 = 28;
    const M_NEWFILE0: i32 = 300; // Novo Arquivo › tipos (issue #454)
    const M_ALWAYS0: i32 = 150; // Abrir Com › Sempre Abrir Com › app (issue #478)
    const M_DEFOPEN: i32 = 170; // Abrir Com › Sempre Abrir Com › o padrão do Windows
    const M_TAG0: i32 = 40;
    const M_SORT0: i32 = 60;
    const M_OTHER: i32 = 99;
    const M_WITH0: i32 = 100;
    const M_PCOLOR0: i32 = 200;
    const M_PEMOJI0: i32 = 220;
    const M_PRESET: i32 = 260;
    const M_PCUSTOM: i32 = 262;
    let i_ = |l: String, id: i32, icon: u16| Item::new(l, id).icon(icon);
    let novos = if paths.is_empty() { comum::novoarq::tipos() } else { Vec::new() };
    let mut items: Vec<Item> = Vec::new();
    let mut handlers: Vec<IAssocHandler> = Vec::new();
    if !paths.is_empty() {
        let all_dirs = paths.iter().all(|p| is_dir(p));
        let one = if paths.len() == 1 { file_name(&paths[0]) } else { String::new() };
        items.push(i_(tr("Abrir"), M_OPEN, 0xE8E5));
        // scripts e programas: as opções do Windows que fazem falta (instaladores pedem administrador)
        let all_ps = paths.iter().all(|p| ext_lower(p) == ".ps1");
        let all_run = paths.iter().all(|p| [".ps1", ".exe", ".bat", ".cmd", ".msi"].contains(&ext_lower(p).as_str()));
        if !all_dirs && all_ps {
            items.push(i_(tr("Executar no Terminal"), M_RUNPS, 0xE756));
        }
        if !all_dirs && all_run {
            items.push(i_(tr("Executar como Administrador"), M_RUNADMIN, 0xEA18));
        }
        if all_dirs {
            items.push(i_(tr("Abrir em Nova Aba"), M_OPENTAB, 0xE8A7));
            // Personalizar Pasta… (macOS 26/27): abre um painel com a prévia, as cores e os emojis, não um submenu
            items.push(i_(format!("{}…", tr("Personalizar Pasta")), M_PCUSTOM, 0xE790)); // a chave antiga: as traduções continuam
            items.push(i_(tr("Adicionar ao Dock"), M_DOCK, 0xE718)); // issue #469
            items.push(i_(tr("Adicionar ao Launchpad"), M_LAUNCHPAD, 0xE80A));
        } else {
            // Abrir Com ›: os apps recomendados para o tipo do primeiro arquivo
            let mut with = i_(tr("Abrir Com"), 0, 0xE7AC);
            let ext = ext_lower(&paths[0]);
            if !ext.is_empty() {
                let ew = wz(&ext);
                unsafe {
                    if let Ok(en) = SHAssocEnumHandlers(pc(&ew), ASSOC_FILTER_RECOMMENDED) {
                        while handlers.len() < 12 {
                            let mut h = [None];
                            let mut got = 0u32;
                            if en.Next(&mut h, Some(&mut got)).is_err() || got == 0 {
                                break;
                            }
                            let Some(h) = h[0].take() else { break };
                            if let Ok(nm) = h.GetUIName() {
                                with.sub.push(Item::new(from_w(nm.as_wide()), M_WITH0 + handlers.len() as i32));
                                CoTaskMemFree(Some(nm.0 as *const c_void));
                                handlers.push(h);
                            }
                        }
                    }
                }
            }
            if !with.sub.is_empty() {
                // issue #478: "Sempre Abrir Com" guarda o app para a extensão no próprio WacOS (o duplo clique no Finder usa ele)
                let atual = crate::abrircom::escolhido(&ext).unwrap_or_default();
                let mut sempre = Item::new(tr("Sempre Abrir Com"), 0);
                for (k, h) in handlers.iter().enumerate() {
                    let nome = with.sub[k].label.clone();
                    let marcado = !atual.is_empty() && crate::abrircom::nome_de(h).eq_ignore_ascii_case(&atual);
                    sempre.sub.push(Item::new(nome, M_ALWAYS0 + k as i32).checked(marcado));
                }
                sempre.sub.push(Item::sep());
                sempre.sub.push(Item::new(tr("Padrão do Windows"), M_DEFOPEN).checked(atual.is_empty()));
                with.sub.push(Item::sep());
                with.sub.push(sempre);
                with.sub.push(Item::sep());
            }
            with.sub.push(Item::new(tr("Outro…"), M_OTHER));
            items.push(with);
            if paths.iter().all(|p| comum::novoarq::is_launchpad_item(p)) {
                items.push(i_(tr("Adicionar ao Launchpad"), M_LAUNCHPAD, 0xE80A));
            }
        }
        items.push(Item::sep());
        items.push(i_(tr("Mover para o Lixo"), M_TRASH, 0xE74D));
        items.push(Item::sep());
        items.push(i_(tr("Obter Informações"), M_INFO, 0xE946));
        if paths.len() == 1 {
            items.push(i_(tr("Renomear"), M_RENAME, 0xE8AC));
        }
        let zl = if paths.len() == 1 { format!("{}{one}{}", tr("Comprimir “"), tr("”")) } else { format!("{}{}{}", tr("Comprimir "), paths.len(), tr(" Itens")) };
        items.push(i_(zl, M_ZIP, 0xF012));
        let utility = utility_on();
        if utility {
            items.push(i_(tr("Comprimir…"), M_COMPRESS_AS, 0xF012));
        }
        if paths.iter().any(|p| is_archive(p)) {
            if utility {
                items.push(i_(tr("Abrir no Utilitário de Arquivamento"), M_ARCHIVE, 0xE8A7));
            }
            items.push(i_(tr("Expandir aqui"), M_UNZIP, 0xE8B7).disabled(!utility && !paths.iter().any(|p| is_zip(p))));
            if utility {
                items.push(i_(tr("Expandir para…"), M_EXPAND_TO, 0xE8B7));
            }
        }
        items.push(i_(tr("Duplicar"), M_DUP, 0xF413));
        items.push(i_(tr("Criar Atalho"), M_ALIAS, 0xE71B));
        if paths.len() == 1 {
            items.push(i_(format!("{}{one}{}", tr("Visualização Rápida de “"), tr("”")), M_QL, 0xE890));
        }
        items.push(Item::sep());
        items.push(i_(tr("Copiar"), M_COPY, 0xE8C8));
        items.push(i_(copy_path_label(paths), M_COPYPATH, 0xE71B));
        items.push(i_(tr("Compartilhar…"), M_SHARE, 0xE72D));
        if paths.len() == 1 && imagem_de_mesa(&paths[0]) {
            items.push(i_(tr("Usar como Imagem da Mesa"), M_WALLPAPER, 0xE91B)); // issue #58
        }
        items.push(Item::sep());
        // fileira de bolinhas das etiquetas, como no Tahoe; ✓ nas que todos os selecionados já têm
        let mut dots = Item::new(" ", 0);
        for t in 0..tags::COUNT {
            dots.dots.push(Dot { id: M_TAG0 + t as i32, rgb: tags::color(t), on: all_have(t) });
        }
        items.push(dots);
        let mut ti = i_(tr("Etiquetas"), 0, 0xE8EC);
        for t in 0..tags::COUNT {
            ti.sub.push(Item::new(tr(tags::NAMES[t]), M_TAG0 + t as i32).checked(all_have(t)));
        }
        ti.sub.push(Item::sep());
        ti.sub.push(Item::new(tr("Remover Todas as Etiquetas"), M_TAGNONE));
        items.push(ti);
        items.push(Item::sep());
        items.push(i_(tr("Ações Rápidas"), M_MORE, 0xE945));
    } else {
        // fundo da pasta
        items.push(i_(tr("Nova Pasta"), M_NEWFOLDER, 0xE8F4));
        // Novo Arquivo ›: os tipos do Novo do Windows (issue #454)
        if !folder.is_empty() {
            let mut nf = i_(tr("Novo Arquivo"), 0, 0xE8A5);
            for (k, t) in novos.iter().enumerate() {
                nf.sub.push(Item::new(format!("{} ({})", t.nome, t.ext), M_NEWFILE0 + k as i32));
            }
            if !nf.sub.is_empty() {
                items.push(nf);
            }
        }
        items.push(Item::sep());
        items.push(i_(tr("Obter Informações"), M_INFO, 0xE946));
        if !folder.is_empty() {
            items.push(i_(copy_path_label(&[folder.to_string()]), M_COPYPATH, 0xE71B));
        }
        items.push(Item::sep());
        let can_paste = unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() };
        items.push(i_(tr("Colar Item"), M_PASTE, 0xE77F).disabled(!can_paste));
        items.push(Item::sep());
        let mut sort = i_(tr("Ordenar Por"), 0, 0xE8CB);
        for k in 0..=crate::opcoes::last_sort() {
            sort.sub.push(Item::new(sort_name(sort_from(k)), M_SORT0 + k).checked(sort_num(s().sort_col) == k));
        }
        items.push(sort);
        items.push(i_(tr("Mostrar Opções de Visualização"), M_VIEWOPTS, 0xE713));
        items.push(i_(tr("Mostrar Arquivos Ocultos"), M_HIDDEN, 0xE7B3).checked(s().show_hidden).shortcut("Ctrl+Shift+."));
        items.push(i_(tr("Novo Terminal na Pasta"), M_TERMINAL, 0xE756));
        items.push(Item::sep());
        items.push(i_(tr("Ações Rápidas"), M_MORE, 0xE945));
    }
    let id = ctxmenu::show_items(s().hwnd, screen, &items);
    let base = if folder.is_empty() && !paths.is_empty() { parent(&paths[0]) } else { folder.to_string() };
    if id >= M_ALWAYS0 && ((id - M_ALWAYS0) as usize) < handlers.len() && !paths.is_empty() {
        let h = &handlers[(id - M_ALWAYS0) as usize];
        crate::abrircom::guardar(&ext_lower(&paths[0]), &crate::abrircom::nome_de(h));
        if let Ok(d) = shellmenu::get_ui_object::<IDataObject>(s().hwnd, paths) {
            unsafe {
                let _ = h.Invoke(&d);
            }
        }
    }
    if id == M_DEFOPEN && !paths.is_empty() {
        crate::abrircom::esquecer(&ext_lower(&paths[0]));
    }
    if id == M_DEFOPEN || (id >= M_ALWAYS0 && ((id - M_ALWAYS0) as usize) < handlers.len()) {
        s().gen += 1;
        crate::thumbs::set_generation(s().gen);
        crate::pasta::release_images();
        crate::quicklook::clear_app_names();
        crate::invalidate();
    }
    if id >= M_WITH0 && ((id - M_WITH0) as usize) < handlers.len() {
        if let Ok(d) = shellmenu::get_ui_object::<IDataObject>(s().hwnd, paths) {
            unsafe {
                let _ = handlers[(id - M_WITH0) as usize].Invoke(&d);
            }
        }
    }
    if id == M_PCUSTOM && !paths.is_empty() {
        crate::personalizar::show(s().hwnd, screen, paths.to_vec(), s().dark, s().tahoe, &s().ui_family.clone());
    }
    let n_emoji = pastacor::EMOJIS.len() as i32;
    if (M_PCOLOR0..M_PCOLOR0 + pastacor::COUNT as i32).contains(&id) || (M_PEMOJI0..M_PEMOJI0 + n_emoji).contains(&id) || id == M_PRESET {
        for p in paths {
            let mut cur = pastacor::get(p).unwrap_or(pastacor::Info { color: -1, emoji: String::new() });
            if id == M_PRESET {
                cur.color = -1;
                cur.emoji.clear();
            } else if id < M_PEMOJI0 {
                let c = id - M_PCOLOR0;
                cur.color = if cur.color == c { -1 } else { c };
            } else {
                let e = pastacor::EMOJIS[(id - M_PEMOJI0) as usize];
                cur.emoji = if cur.emoji == e { String::new() } else { e.to_string() };
                if cur.color < 0 {
                    cur.color = 5; // símbolo sem cor: azul
                }
            }
            pastacor::set(p, cur.color, &cur.emoji, s().tahoe);
        }
        crate::invalidate();
    }
    if (M_TAG0..M_TAG0 + tags::COUNT as i32).contains(&id) {
        let t = (id - M_TAG0) as usize;
        set_tag(paths, t as i32, !all_have(t));
    }
    if (M_SORT0..=M_SORT0 + 5).contains(&id) {
        let k = id - M_SORT0;
        if k == sort_num(s().sort_col) {
            s().sort_asc = !s().sort_asc;
        } else {
            s().sort_col = sort_from(k);
            s().sort_asc = crate::opcoes::sort_asc_padrao(s().sort_col);
        }
        resort();
    }
    let hwnd = s().hwnd;
    match id {
        M_OPEN => open_selection(),
        M_OPENTAB => {
            for p in paths {
                new_tab(p);
            }
        }
        M_RUNPS | M_RUNADMIN => {
            for p in paths {
                let dir = parent(p);
                let verb = if id == M_RUNADMIN { "runas" } else { "open" };
                let (file, args) = if ext_lower(p) == ".ps1" {
                    // no nosso Terminal (como administrador, o Terminal inteiro sobe elevado); sem ele, o PowerShell
                    let term = terminal_exe();
                    if term.exists() {
                        (term.to_string_lossy().to_string(), format!("--pasta \"{dir}\" --executar \"{p}\""))
                    } else {
                        ("powershell.exe".to_string(), format!("-NoProfile -ExecutionPolicy Bypass -File \"{p}\""))
                    }
                } else {
                    (p.clone(), String::new())
                };
                let (vw, fw, aw, dw) = (wz(verb), wz(&file), wz(&args), wz(&dir));
                unsafe {
                    ShellExecuteW(hwnd, pc(&vw), pc(&fw), if args.is_empty() { PCWSTR::null() } else { pc(&aw) }, pc(&dw), SW_SHOWNORMAL);
                }
            }
        }
        M_OTHER => {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
            if paths.len() == 1 {
                let fw = wz(&paths[0]);
                let info = OPENASINFO {
                    pcszFile: pc(&fw),
                    pcszClass: PCWSTR::null(),
                    oaifInFlags: open_with_flags(),
                };
                let hr = unsafe { SHOpenWithDialog(hwnd, &info) }.err().map(|e| e.code()).unwrap_or(S_OK);
                if should_fallback_open_with(hr) {
                    let _ = shellmenu::invoke_verb(hwnd, &base, paths, "openas");
                }
            } else {
                let _ = shellmenu::invoke_verb(hwnd, &base, paths, "openas");
            }
        }
        M_TRASH => run_verb("delete"),
        M_INFO => get_info(if paths.is_empty() { vec![folder.to_string()] } else { paths.to_vec() }),
        M_RENAME => rename_path(&paths[0]),
        M_ZIP => {
            if !launch_archive("--compress-quick", paths) { compress_items(paths); }
        }
        M_UNZIP => {
            let mut legacy = Vec::new();
            for p in paths.iter().filter(|p| is_archive(p)) {
                if !launch_archive("--expand-here", std::slice::from_ref(p)) {
                    if is_zip(p) {
                        legacy.push(p.clone());
                    } else {
                        flash(&tr("Não foi possível expandir"));
                    }
                }
            }
            expand_items(&legacy);
        }
        M_ARCHIVE | M_EXPAND_TO => {
            let mode = if id == M_ARCHIVE { "--open" } else { "--expand-to" };
            for p in paths.iter().filter(|p| is_archive(p)) {
                if !launch_archive(mode, std::slice::from_ref(p)) {
                    flash(&tr("Não foi possível abrir o arquivo."));
                }
            }
        }
        M_COMPRESS_AS => {
            if !launch_archive("--compress", paths) {
                flash(&tr("Não foi possível comprimir"));
            }
        }
        M_DUP => duplicate_items(paths),
        M_ALIAS => make_alias(paths),
        M_QL => crate::quicklook::ql_toggle(),
        M_COPY => run_verb("copy"),
        M_COPYPATH => copy_pathnames(&if paths.is_empty() { vec![folder.to_string()] } else { paths.to_vec() }),
        M_SHARE => run_verb("windows.modernshare"),
        M_WALLPAPER => usar_como_mesa(&paths[0]),
        M_TAGNONE => set_tag(paths, -1, false),
        M_NEWFOLDER => new_folder(),
        M_DOCK => {
            let n = comum::novoarq::fixar_no_dock(paths);
            flash(&if n > 0 { tr("Adicionado ao Dock") } else { tr("Já está no Dock") });
        }
        M_LAUNCHPAD => match comum::novoarq::fixar_no_launchpad(paths) {
            Ok(n) => flash(&if n > 0 { tr("Adicionado ao Launchpad") } else { tr("Já está no Launchpad") }),
            Err(e) => flash(&format!("{} ({e})", tr("Não foi possível adicionar ao Launchpad"))),
        },
        _ if id >= M_NEWFILE0 && ((id - M_NEWFILE0) as usize) < novos.len() => {
            match comum::novoarq::criar(folder, &novos[(id - M_NEWFILE0) as usize]) {
                Ok(c) => {
                    // já com o nome em edição, como o Nova Pasta
                    s().search.set_text("", false);
                    s().select_after_reload = file_name(&c);
                    s().rename_after_reload = true;
                    reload();
                }
                Err(e) => flash(&format!("{} ({e})", tr("Não foi possível criar o arquivo"))),
            }
        }
        M_PASTE => {
            if crate::drop::paste_into(hwnd, folder).is_err() {
                flash(&tr("Nada para colar"));
            }
        }
        M_VIEWOPTS => s().view_opts = true,
        M_HIDDEN => toggle_show_hidden(true),
        M_TERMINAL => {
            // o nosso Terminal (PowerShell) nesta pasta; sem ele, o PowerShell do Windows
            let term = terminal_exe();
            if term.exists() {
                shell_open(&term.to_string_lossy(), Some(&format!("--pasta \"{folder}\"")));
            } else {
                let (f, d) = (wz("powershell.exe"), wz(folder));
                unsafe {
                    ShellExecuteW(None, w!("open"), pc(&f), w!("-NoExit"), pc(&d), SW_SHOWNORMAL);
                }
            }
        }
        M_MORE => {
            // o menu do Windows, no mesmo lugar
            let r = shellmenu::show(hwnd, screen, &base, paths, false);
            if r.rename && paths.len() == 1 {
                rename_path(&paths[0]);
            } else if r.chosen && r.verb == "delete" {
                record_trash(paths);
            }
        }
        _ => {}
    }
    crate::invalidate();
}
/// keyboard: menu da seleção atual; keep_point: usa `screen` como está (botão de ações)
pub fn show_context_menu(mut screen: POINT, keyboard: bool, keep_point: bool) {
    let mut paths: Vec<String>;
    let mut folder = s().folder.clone();
    if keyboard && keep_point {
        paths = selected_paths();
    } else if keyboard {
        paths = selected_paths();
        let sc = s().scale;
        let (x, y) = if s().focus >= 0 {
            let r = to_view(icon_doc(s().focus as usize));
            (r.right * sc, r.top * sc + 20.0 * sc)
        } else {
            let c = content_rect();
            ((c.left + 40.0) * sc, (c.top + 20.0) * sc)
        };
        screen = app2d::to_screen(s().hwnd, x as i32, y as i32);
    } else {
        let mut cp = screen;
        unsafe {
            let _ = comum::windows::Win32::Graphics::Gdi::ScreenToClient(s().hwnd, &mut cp);
        }
        let p = pt(cp.x as f32 / s().scale, cp.y as f32 / s().scale);
        let k = hit_side(p);
        if k >= 0 && s().side[k as usize].path.is_empty() {
            return; // etiqueta: sem menu por enquanto
        }
        if k >= 0 {
            show_sidebar_menu(k as usize, screen);
            return;
        }
        if !inr(&content_rect(), p) {
            return;
        }
        let i = hit_item(p);
        if i >= 0 {
            if !s().items[i as usize].sel {
                select_only(i);
            }
            s().focus = i;
            paths = selected_paths();
        } else {
            clear_sel();
            paths = Vec::new();
        }
    }
    if s().tag_view == VIEW_TRASH {
        // Lixeira: Devolver / Apagar Imediatamente; no fundo, Esvaziar
        crate::render_now();
        let items = if paths.is_empty() {
            vec![Item::new(tr("Esvaziar Lixeira…"), 10).disabled(s().all.is_empty()), Item::sep(), Item::new(tr("Ordenar Por Data de Remoção"), 11)]
        } else {
            vec![Item::new(tr("Devolver"), 1), Item::new(tr("Apagar Imediatamente…"), 2), Item::sep(), Item::new(tr("Obter Informações"), 3), Item::new(tr("Visualização Rápida"), 4), Item::sep(), Item::new(tr("Copiar"), 5)]
        };
        match ctxmenu::show_items(s().hwnd, screen, &items) {
            1 => drop(trash_verb(&paths, "undelete")),
            2 => drop(trash_verb(&paths, "delete")),
            3 => get_info(paths.clone()),
            4 => crate::quicklook::ql_toggle(),
            5 => run_verb("copy"),
            10 => empty_trash(),
            11 => {
                s().sort_col = SortCol::Date;
                s().sort_asc = false;
                resort();
            }
            _ => {}
        }
        crate::vistas::refresh_tag_view();
        return;
    }
    if folder.is_empty() && paths.is_empty() && s().tag_view == VIEW_COMPUTER {
        // Este Computador, no fundo: só a ordem (PR #294)
        crate::render_now();
        let mut sort = Item::new(tr("Ordenar Por"), 0);
        for k in 0..=5 {
            sort.sub.push(Item::new(sort_name(sort_from(k)), 100 + k).checked(sort_num(s().sort_col) == k));
        }
        let id = ctxmenu::show_items(s().hwnd, screen, &[sort]);
        if (100..=105).contains(&id) {
            let k = sort_from(id - 100);
            if k == s().sort_col {
                s().sort_asc = !s().sort_asc; // de novo na mesma coluna: inverte (como no menu das pastas)
            } else {
                s().sort_col = k;
                s().sort_asc = crate::opcoes::sort_asc_padrao(k);
            }
            resort();
        }
        return;
    }
    if folder.is_empty() {
        // visão de etiqueta: sem menu de fundo; itens de uma pasta só
        if paths.is_empty() {
            return;
        }
        folder = parent(&paths[0]);
        paths = same_folder_as(&paths);
    }
    crate::render_now();
    let shift = unsafe { GetKeyState(0x10) } < 0;
    if !shift && (s().tag_view < 0 || paths.iter().any(|p| is_archive(p))) {
        show_mac_menu(screen, &folder, &paths); // Shift: o menu completo do Windows
        return;
    }
    let r = shellmenu::show(s().hwnd, screen, &folder, &paths, shift);
    if r.rename && paths.len() == 1 {
        rename_path(&paths[0]);
    } else if r.chosen && r.hr.is_err() {
        flash(&format!("{}{:X})", tr("A ação falhou (0x"), r.hr.0 as u32));
    } else if r.chosen && r.verb == "delete" {
        record_trash(&paths);
    }
    crate::invalidate();
}
/// canto de baixo à esquerda do botão, em pixels de tela
fn below_tool(k: usize) -> POINT {
    let r = tool_rect(k);
    app2d::to_screen(s().hwnd, (r.left * s().scale) as i32, ((r.bottom + 4.0) * s().scale) as i32)
}
/// menu ⋯ sem seleção: o do próprio Finder
fn show_finder_action_menu() {
    let items = vec![
        Item::new(tr("Nova Pasta"), 1),
        Item::sep(),
        Item::new(tr("Obter Informações"), 2),
        Item::sep(),
        Item::new(tr("Usar Grupos"), 3).checked(s().group_by != GroupBy::None),
        Item::new(tr("Agrupar por"), 0).sub(group_items(100)),
        Item::new(tr("Mostrar Opções de Visualização"), 4),
    ];
    let id = ctxmenu::show_items(s().hwnd, below_tool(TB_ACTION), &items);
    match id {
        1 => new_folder(),
        2 => get_info(vec![s().folder.clone()]),
        3 => {
            s().group_by = if s().group_by == GroupBy::None { GroupBy::Kind } else { GroupBy::None };
            resort();
        }
        4 => s().view_opts = true,
        x if x >= 100 => {
            s().group_by = group_from(x - 100);
            resort();
        }
        _ => {}
    }
    crate::invalidate();
}
pub fn tool_click(k: usize) {
    match k {
        TB_BACK => go_back(),
        TB_FWD => go_forward(),
        TB_V_ICONS => {
            if wide_toolbar() {
                set_view(View::Icons);
            } else {
                // seletor recolhido: menu com as visões
                let v = s().view;
                let items = vec![Item::new(tr("Ícones"), 1).checked(v == View::Icons), Item::new(tr("Lista"), 2).checked(v == View::List), Item::new(tr("Colunas"), 3).checked(v == View::Columns), Item::new(tr("Galeria"), 4).checked(v == View::Gallery)];
                match ctxmenu::show_items(s().hwnd, below_tool(TB_V_ICONS), &items) {
                    1 => set_view(View::Icons),
                    2 => set_view(View::List),
                    3 => set_view(View::Columns),
                    4 => set_view(View::Gallery),
                    _ => {}
                }
            }
        }
        TB_V_LIST => set_view(View::List),
        TB_V_COLS => set_view(View::Columns),
        TB_V_GALLERY => set_view(View::Gallery),
        TB_GROUP => {
            if !s().tahoe && crate::leopard_theme() {
                crate::quicklook::ql_toggle(); // Leopard: o botão é o olho do Quick Look
                return;
            }
            let id = ctxmenu::show_items(s().hwnd, below_tool(TB_GROUP), &group_items(100));
            if id >= 100 {
                s().group_by = group_from(id - 100);
                resort();
            }
        }
        TB_TAG => {
            if sel_count() > 0 {
                show_tag_menu(below_tool(TB_TAG));
            }
        }
        TB_SHARE => {
            if sel_count() > 0 {
                run_verb("windows.modernshare");
            }
        }
        TB_TRASH => {
            if sel_count() > 0 {
                run_verb("delete");
            }
        }
        TB_ACTION => {
            if sel_count() == 0 {
                show_finder_action_menu();
            } else {
                show_context_menu(below_tool(TB_ACTION), true, true);
            }
        }
        _ => {}
    }
}
/// Menu do caminho, como no Finder: Ctrl-clique, clique direito ou clique simples no título abre a hierarquia
pub fn path_menu() {
    if s().folder.is_empty() {
        return; // etiqueta, Lixeira, Este Computador: não há caminho
    }
    let mut chain = Vec::new();
    let mut p = s().folder.clone();
    loop {
        chain.push(p.clone());
        if p.chars().count() <= 3 && p.chars().nth(1) == Some(':') {
            break; // a raiz do disco
        }
        let Some(k) = p.rfind('\\') else { break };
        let mut up = p[..k].to_string();
        if up.len() == 2 && up.ends_with(':') {
            up.push('\\');
        }
        if up == p || up.len() < 3 {
            break;
        }
        p = up;
    }
    let mut items: Vec<Item> = chain
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let root = c.chars().count() <= 3;
            Item::new(if root { display_name(c) } else { file_name(c) }, i as i32 + 1).icon(if root { 0xEDA2 } else { 0xE8B7 })
        })
        .collect();
    items.push(Item::new(tr("Este Computador"), 1000).icon(0xE7F4));
    items.push(Item::sep());
    items.push(Item::new(copy_path_label(&[s().folder.clone()]), 2000).icon(0xE71B));
    let tx = tool_rect(TB_FWD).right + 12.0;
    let pt_ = app2d::to_screen(s().hwnd, ((tx - 6.0) * s().scale).round() as i32, ((s().lay.tool_cy + 15.0) * s().scale).round() as i32);
    let id = ctxmenu::show_items(s().hwnd, pt_, &items);
    if id == 1000 {
        navigate_tag(VIEW_COMPUTER);
    } else if id == 2000 {
        copy_pathnames(&[s().folder.clone()]);
    } else if id > 1 && id as usize <= chain.len() {
        navigate(&chain[id as usize - 1], true, "", false);
    }
}
/// botão direito num trecho da barra de caminho
pub fn path_seg_menu(path: &str, screen: POINT) {
    let up = parent(path);
    let items = vec![
        Item::new(tr("Abrir"), 1).icon(0xE8E5),
        Item::new(tr("Abrir em Nova Aba"), 2).icon(0xE8A7),
        Item::new(tr("Mostrar na Pasta Superior"), 3).icon(0xE8B7).disabled(up.is_empty() || same_path(&up, path)),
        Item::sep(),
        Item::new(tr("Obter Informações"), 4).icon(0xE946),
        Item::sep(),
        Item::new(copy_path_label(&[path.to_string()]), 5).icon(0xE71B),
    ];
    match ctxmenu::show_items(s().hwnd, screen, &items) {
        1 if !same_path(path, &s().folder) => navigate(path, true, "", false),
        2 => new_tab(path),
        3 => {
            s().select_after_reload = file_name(path);
            navigate(&up, true, "", false);
        }
        4 => get_info(vec![path.to_string()]),
        5 => copy_pathnames(&[path.to_string()]),
        _ => {}
    }
    crate::invalidate();
}
// ---- teclado
pub fn move_focus(vk: u16, shift: bool) {
    let n = s().items.len() as i32;
    if n == 0 {
        return;
    }
    let cols = columns();
    let f = s().focus;
    let c = content_rect();
    let row_h = if s().view == View::List { list_row_h() } else { cell_h() };
    let page = (((c.bottom - c.top) / row_h) as i32).max(1) * cols;
    let t = if f < 0 {
        0
    } else {
        match vk {
            0x25 => (f - 1).max(0),
            0x27 => (f + 1).min(n - 1),
            0x26 => {
                if f - cols >= 0 {
                    f - cols
                } else {
                    f
                }
            }
            0x28 => {
                if f + cols < n {
                    f + cols
                } else if f / cols < (n - 1) / cols {
                    n - 1
                } else {
                    f
                }
            }
            0x24 => 0,
            0x23 => n - 1,
            0x21 => (f - page).max(0),
            0x22 => (f + page).min(n - 1),
            _ => f,
        }
    };
    if shift && s().anchor >= 0 {
        select_range(s().anchor, t);
        s().focus = t;
        ensure_visible(t);
    } else {
        select_only(t);
    }
    crate::invalidate();
}
pub fn type_ahead(ch: char) {
    let now = unsafe { GetTickCount() };
    if now.wrapping_sub(s().typed_at) > 900 {
        s().typed.clear();
    }
    s().typed_at = now;
    s().typed.extend(ch.to_lowercase());
    let t = s().typed.clone();
    if let Some(i) = s().items.iter().position(|e| e.label.to_lowercase().starts_with(&t)) {
        select_only(i as i32);
        crate::invalidate();
    }
}
pub fn focus_search(on: bool) {
    s().search_focus = on;
    s().caret_on = true;
    if on {
        crate::set_timer(crate::T_CARET, 530);
    } else if s().rename_idx < 0 {
        crate::kill_timer(crate::T_CARET);
    }
    crate::invalidate();
}
#[cfg(test)]
mod multi_copy_tests {
    use super::*;
    #[test]
    fn spans_multiple_folders_detects_search_selections() {
        assert!(!spans_multiple_folders(&[]));
        assert!(!spans_multiple_folders(&[r"C:\a\1.txt".into()]));
        assert!(!spans_multiple_folders(&[r"C:\a\1.txt".into(), r"c:\A\2.txt".into()]));
        assert!(spans_multiple_folders(&[r"C:\a\1.txt".into(), r"C:\b\2.txt".into()]));
    }
}
