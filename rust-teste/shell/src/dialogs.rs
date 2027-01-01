//! dialogs.cpp: a janela de Abrir/Salvar do Windows trocada pelo Finder, POR FORA, para os programas que não deixam a
//! DLL entrar (Chrome, Discord, WhatsApp...).
//!  1. O Windows avisa (WinEvent, fora do processo) quando um diálogo aparece; é o de arquivos se tem o campo de nome
//!     (controle 1148), o botão OK e a área de itens do Explorador. Todo #32770 novo nasce invisível (alfa 0) até
//!     sabermos o que é.
//!  2. Lemos o modo (abrir/salvar/pasta), os tipos (combo 1136), o nome e a pasta atual; a original sai da tela
//!     (continua aberta) e o Finder abre em modo escolher (pela reserva escondida, se houver).
//!  3. Escolheu: o caminho vai para o campo de nome da original e ela recebe OK. Cancelou: Cancelar na original.
//! Shift segurado deixa a original. Programas elevados ficam com a original. (O modo nativo, com o Finder embutido no
//! explorer pela MacDialogo.dll, não foi portado: o Rust só roda como Shell próprio.)
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use comum::windows::Win32::System::SystemInformation::{GetTickCount, GetTickCount64};
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{log, shell};

const IDOK_: i32 = 1;
const IDCANCEL_: usize = 2;

fn hk(h: HWND) -> isize {
    h.0 as isize
}
fn hw(k: isize) -> HWND {
    HWND(k as *mut _)
}
#[derive(Clone, Copy)]
struct Veil {
    at: u32,
    had_layered: bool,
    info_tid: Option<u32>,
}
#[derive(Default)]
struct Shared {
    /// diálogos sendo atendidos
    busy: HashSet<isize>,
    /// onde a original estava antes de sair da tela
    orig_pos: HashMap<isize, RECT>,
    /// o Finder que atende cada um (para fechar se o Shell sair): thread do processo próprio ou a janela da reserva
    finder_tid: HashMap<isize, u32>,
    finder_wnd: HashMap<isize, isize>,
    /// a janela de arquivos que cada thread do programa tem com o Finder agora (uma por thread: o diálogo é modal nela)
    por_thread: HashMap<u32, isize>,
    /// outra janela de arquivos da mesma thread enquanto a 1ª é atendida (o diálogo se refez): fica escondida e vai
    /// para o Finder que já está aberto, nunca para um 2º
    seguinte: HashMap<u32, Request>,
    /// quando cada #32770 nasceu (hora do EVENT_OBJECT_CREATE): o log mede até o Finder aparecer
    nasceu: HashMap<isize, u32>,
}
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
fn shared<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    f(SHARED.lock().unwrap().get_or_insert_with(Shared::default))
}
static STOPPING: AtomicBool = AtomicBool::new(false);
static SELF_PID: AtomicU32 = AtomicU32::new(0);
static LAST: Mutex<(String, u64)> = Mutex::new((String::new(), 0));
/// só na thread da interface
#[derive(Default)]
struct Ui {
    hook: HWINEVENTHOOK,
    obj_hook: HWINEVENTHOOK,
    veiled: HashMap<isize, Veil>,
    veil_timer: usize,
    recheck: HashMap<isize, u32>,
    recheck_timer: usize,
    picker: HashMap<u32, bool>,
}
static UI: Global<Option<Ui>> = Global::new(None);
fn ui_() -> &'static mut Ui {
    UI.get().get_or_insert_with(Ui::default)
}

thread_local!(static TEXT_MS: std::cell::Cell<u32> = const { std::cell::Cell::new(300) });
fn text(h: HWND) -> String {
    let mut b = vec![0u16; 2048];
    unsafe {
        let _ = SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(b.len()), LPARAM(b.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, TEXT_MS.with(|t| t.get()), None);
    }
    from_w(&b)
}
/// a original responde a mensagens? (depois de trocar de pasta o Photoshop fica alguns segundos ocupado; issue #15)
fn responde(dlg: HWND, ms: u64) -> bool {
    let fim = unsafe { GetTickCount64() } + ms;
    loop {
        let mut r = 0usize;
        if unsafe { SendMessageTimeoutW(dlg, WM_NULL, WPARAM(0), LPARAM(0), SMTO_NORMAL, 250, Some(&mut r)) }.0 != 0 {
            return true;
        }
        if !unsafe { IsWindow(dlg).as_bool() } {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
        if unsafe { GetTickCount64() } >= fim {
            return false;
        }
    }
}
/// As janelas de Salvar novas (o campo do nome num ComboBox dentro de FloatNotifySink) guardam o nome à parte: o
/// WM_SETTEXT muda o que aparece, mas sem o CBN_EDITCHANGE que a digitação manda o OK devolve o nome antigo (Cisco
/// Packet Tracer: "Salvar Como" com outro nome perguntava se substituía o arquivo original)
fn avisa_edicao(edit: HWND) {
    unsafe {
        let combo = GetParent(edit).unwrap_or_default();
        if combo.0.is_null() || class_of(combo) != "ComboBox" {
            return;
        }
        let sink = GetParent(combo).unwrap_or_default();
        if sink.0.is_null() || class_of(sink) != "FloatNotifySink" {
            return;
        }
        let id = GetDlgCtrlID(combo) as usize & 0xFFFF;
        let _ = SendMessageTimeoutW(sink, WM_COMMAND, WPARAM(id | ((CBN_EDITCHANGE as usize) << 16)), LPARAM(combo.0 as isize), SMTO_NORMAL, 3000, None);
    }
}
/// escreve no campo e confere (até 5 vezes, esperando a janela ficar livre entre elas)
fn poe_texto(dlg: HWND, edit: HWND, v: &str) -> bool {
    let vw = wz(v);
    for _ in 0..5 {
        if !unsafe { IsWindow(edit).as_bool() } {
            break;
        }
        responde(dlg, 3000);
        unsafe {
            let _ = SendMessageTimeoutW(edit, WM_SETTEXT, WPARAM(0), LPARAM(vw.as_ptr() as isize), SMTO_NORMAL, 3000, None);
        }
        avisa_edicao(edit);
        if text(edit) == v {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}
fn class_of(h: HWND) -> String {
    let mut c = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}
unsafe extern "system" fn collect_cb(h: HWND, l: LPARAM) -> BOOL {
    (*(l.0 as *mut Vec<HWND>)).push(h);
    TRUE
}
fn children(p: HWND) -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(p, Some(collect_cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
fn dlg_item(dlg: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(dlg, id).unwrap_or_default() }
}
/// controle pelo id em qualquer nível (nas janelas antigas com modelo próprio, ex.: o Ableton, os campos ficam dentro
/// da área do Explorador, não como filhos diretos)
fn item(dlg: HWND, id: i32) -> HWND {
    let c = dlg_item(dlg, id);
    if !c.0.is_null() {
        return c;
    }
    children(dlg).into_iter().find(|&c| unsafe { GetDlgCtrlID(c) } == id).unwrap_or_default()
}
fn find_ex(p: HWND, cls: PCWSTR) -> HWND {
    unsafe { FindWindowExW(p, None, cls, None).unwrap_or_default() }
}
/// as caixas da faixa de baixo das janelas novas montadas pelo programa: dentro de FloatNotifySink e sem número; a do
/// nome tem um Edit dentro, a dos tipos não
fn float_combos(dlg: HWND) -> (HWND, HWND) {
    let (mut edit, mut ty) = (HWND::default(), HWND::default());
    for c in children(dlg) {
        if class_of(c) != "ComboBox" || class_of(unsafe { GetParent(c).unwrap_or_default() }) != "FloatNotifySink" {
            continue;
        }
        let e = find_ex(c, w!("Edit"));
        if !e.0.is_null() {
            if edit.0.is_null() {
                edit = e;
            }
        } else if ty.0.is_null() {
            ty = c;
        }
    }
    (edit, ty)
}
fn type_combo(dlg: HWND) -> HWND {
    let c = item(dlg, 1136);
    if !c.0.is_null() {
        c
    } else {
        float_combos(dlg).1
    }
}
/// o campo de texto de verdade do "Nome do arquivo" (ComboBoxEx32 > ComboBox > Edit, ou só Edit)
fn name_edit(dlg: HWND) -> HWND {
    let mut c = item(dlg, 1148);
    if c.0.is_null() {
        c = item(dlg, 1152); // janela antiga de abrir/salvar
    }
    if c.0.is_null() {
        return float_combos(dlg).0; // janela nova montada pelo programa
    }
    if class_of(c) == "Edit" {
        return c;
    }
    let cb = find_ex(c, w!("ComboBox"));
    if !cb.0.is_null() {
        let e = find_ex(cb, w!("Edit"));
        if !e.0.is_null() {
            return e;
        }
    }
    find_ex(c, w!("Edit"))
}
fn has_child_class(p: HWND, cls: &str) -> bool {
    children(p).into_iter().any(|c| class_of(c) == cls)
}
fn is_file_dialog(dlg: HWND) -> bool {
    if class_of(dlg) != "#32770" {
        return false;
    }
    let ok = !dlg_item(dlg, IDOK_).0.is_null();
    if ok && !name_edit(dlg).0.is_null() && (has_child_class(dlg, "DirectUIHWND") || has_child_class(dlg, "SHELLDLL_DefView")) {
        return true;
    }
    // "Procurar Pasta" (SHBrowseForFolder), com ou sem o campo de texto: o com campo é preenchido; o sem campo recebe a
    // pasta na árvore (escolhe_na_arvore)
    ok && ((!dlg_item(dlg, 0x3744).0.is_null() && has_child_class(dlg, "SysTreeView32")) || is_browse(dlg))
}
/// a janela "Procurar Pasta" do SHBrowseForFolder: a árvore das pastas dentro do "ShellNameSpace Control" (estilo novo)
/// ou direto no diálogo com o número 0x3741 (estilo antigo)
fn is_browse(dlg: HWND) -> bool {
    has_child_class(dlg, "SHBrowseForFolder ShellNameSpace Control") || (class_of(dlg_item(dlg, 0x3741)) == "SysTreeView32" && !dlg_item(dlg, IDOK_).0.is_null())
}
/// Escolhe a pasta na árvore do "Procurar Pasta" sem campo de texto: BFFM_SETSELECTIONW, a mensagem que o próprio
/// SHBrowseForFolder entende (é a que os programas usam no callback para abrir numa pasta). O caminho vai escrito na
/// memória do programa (o lParam é um ponteiro lá dentro). true = a seleção da árvore mudou ou já estava num item
fn escolhe_na_arvore(dlg: HWND, path: &str) -> bool {
    use comum::windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use comum::windows::Win32::System::Memory::*;
    const BFFM_SETSELECTIONW: u32 = WM_USER + 103;
    const TVM_GETNEXTITEM: u32 = 0x1100 + 10;
    const TVGN_CARET: usize = 9;
    let Some(tree) = children(dlg).into_iter().find(|&c| class_of(c) == "SysTreeView32") else { return false };
    let caret = || {
        let mut r = 0usize;
        unsafe { SendMessageTimeoutW(tree, TVM_GETNEXTITEM, WPARAM(TVGN_CARET), LPARAM(0), SMTO_ABORTIFHUNG, 2000, Some(&mut r)) };
        r
    };
    let antes = caret();
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(dlg, Some(&mut pid));
        let Ok(hp) = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_WRITE, false, pid) else { return false };
        let w16 = wz(path);
        let n = w16.len() * 2;
        let mem = VirtualAllocEx(hp, None, n, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        let mut ok = false;
        if !mem.is_null() {
            if WriteProcessMemory(hp, mem, w16.as_ptr() as *const _, n, None).is_ok() {
                ok = SendMessageTimeoutW(dlg, BFFM_SETSELECTIONW, WPARAM(1), LPARAM(mem as isize), SMTO_ABORTIFHUNG, 5000, None).0 != 0;
            }
            let _ = VirtualFreeEx(hp, mem, 0, MEM_RELEASE);
        }
        let _ = CloseHandle(hp);
        let depois = caret();
        ok && depois != 0 && (depois != antes || antes != 0)
    }
}
fn folder_edit(dlg: HWND) -> HWND {
    dlg_item(dlg, 0x3744)
}
fn pick_folders_shape(plain_name_edit: bool, has_combo_name: bool, has_types: bool, has_float_name: bool) -> bool {
    plain_name_edit && !has_combo_name && !has_types && !has_float_name
}
fn is_pick_folders(dlg: HWND) -> bool {
    let e = dlg_item(dlg, 1152);
    let plain = !e.0.is_null() && class_of(e) == "Edit" && has_child_class(dlg, "DirectUIHWND");
    plain && pick_folders_shape(plain, !item(dlg, 1148).0.is_null(), !type_combo(dlg).0.is_null(), !float_combos(dlg).0 .0.is_null())
}
fn folder_only(dlg: HWND) -> bool {
    is_pick_folders(dlg) || (name_edit(dlg).0.is_null() && (!folder_edit(dlg).0.is_null() || is_browse(dlg)))
}
/// o modo já dá para saber (o read não devolveria None)? Sem mensagens para o programa: o texto do OK pelo
/// GetWindowText, que não espera a thread dele
fn modo_pronto(dlg: HWND) -> bool {
    let mut t = [0u16; 64];
    let n = unsafe { GetWindowTextW(dlg_item(dlg, IDOK_), &mut t) };
    let ok = String::from_utf16_lossy(&t[..n.max(0) as usize]).to_lowercase();
    initial_mode(&ok, !type_combo(dlg).0.is_null(), folder_only(dlg)).is_some()
}
/// ms desde que a janela nasceu (None: nasceu antes do Shell ou sem o evento)
fn idade(k: isize) -> Option<u32> {
    shared(|s| s.nasceu.get(&k).copied()).map(|b| unsafe { GetTickCount() }.wrapping_sub(b))
}
/// marca para a barra do Mac (WacOSWindow.dll) esconder o que ela desenha em volta; o reposicionamento sem mudar nada
/// faz ela reavaliar na hora
fn mark(h: HWND, on: bool) {
    unsafe {
        if on {
            let _ = SetPropW(h, w!("ShellDialogoPorFora"), HANDLE(1 as *mut _));
        } else {
            let _ = RemovePropW(h, w!("ShellDialogoPorFora"));
        }
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
    }
}
fn unveil(h: HWND) {
    let Some(v) = ui_().veiled.remove(&hk(h)) else { return };
    unsafe {
        if IsWindow(h).as_bool() {
            mark(h, false);
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
            if !v.had_layered {
                SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_LAYERED.0 as isize));
            }
        }
    }
}
fn veil(h: HWND) {
    unsafe {
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let had = ex & WS_EX_LAYERED.0 as isize != 0;
        if !had && SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize) == 0 {
            return; // programa elevado: deixa
        }
        if SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA).is_err() {
            if !had {
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
            }
            return;
        }
        ui_().veiled.insert(hk(h), Veil { at: GetTickCount(), had_layered: had, info_tid: None });
    }
    mark(h, true);
}
/// segurança: nada fica invisível por engano
unsafe extern "system" fn veil_timer(_: HWND, _: u32, _: usize, _: u32) {
    let now = GetTickCount();
    let late: Vec<isize> = ui_()
        .veiled
        .iter()
        .filter(|(h, v)| {
            let janela = hw(**h);
            if !IsWindow(janela).as_bool() {
                return true;
            }
            let ms = now.wrapping_sub(v.at);
            if let Some(tid) = v.info_tid {
                return !crate::propriedades::aguarda_info(janela, tid, ms);
            }
            !shared(|s| s.busy.contains(h)) && ms > 700
        })
        .map(|(h, _)| *h)
        .collect();
    for h in late {
        unveil(hw(h));
    }
    let u = ui_();
    if u.veiled.is_empty() && u.veil_timer != 0 {
        let _ = KillTimer(None, u.veil_timer);
        u.veil_timer = 0;
    }
}
/// pastas especiais pelo nome que a barra de endereço mostra ("Área de Trabalho", "Bibliotecas\Documentos"): nome →
/// caminho de todas as pastas conhecidas do Windows que têm caminho, montado uma vez (issue #15)
fn known_folder_by_name(name: &str) -> String {
    static MAPA: OnceLock<HashMap<String, String>> = OnceLock::new();
    let m = MAPA.get_or_init(|| {
        let mut by: HashMap<String, String> = HashMap::new();
        unsafe {
            let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
            if let Ok(km) = CoCreateInstance::<_, IKnownFolderManager>(&KnownFolderManager, None, CLSCTX_INPROC_SERVER) {
                let mut ids: *mut GUID = std::ptr::null_mut();
                let mut n = 0u32;
                if km.GetFolderIds(&mut ids, &mut n).is_ok() && !ids.is_null() {
                    let perfil = std::env::var("USERPROFILE").unwrap_or_default().to_lowercase();
                    let do_usuario = |p: &str| !perfil.is_empty() && p.to_lowercase().starts_with(&perfil);
                    for i in 0..n as usize {
                        let Ok(kf) = km.GetFolder(&*ids.add(i)) else { continue };
                        let Ok(pp) = kf.GetPath(0) else { continue };
                        let path = from_w(pp.as_wide());
                        CoTaskMemFree(Some(pp.0 as *const _));
                        if !std::path::Path::new(&path).is_dir() {
                            continue;
                        }
                        // os nomes que a barra pode mostrar: o da pasta conhecida, o traduzido e o nome no disco
                        let mut nomes = vec![path.rsplit('\\').next().unwrap_or("").to_string()];
                        let disp = |it: IShellItem| it.GetDisplayName(SIGDN_NORMALDISPLAY).ok().map(|d| {
                            let s = from_w(d.as_wide());
                            CoTaskMemFree(Some(d.0 as *const _));
                            s
                        });
                        if let Some(d) = kf.GetShellItem::<IShellItem>(0).ok().and_then(disp) {
                            nomes.push(d);
                        }
                        if let Some(d) = SHCreateItemFromParsingName::<_, _, IShellItem>(pc(&wz(&path)), None).ok().and_then(disp) {
                            nomes.push(d);
                        }
                        for n_ in nomes {
                            // o mesmo nome em duas (a Mesa do usuário e a pública): fica a do usuário
                            let e = by.entry(n_.to_lowercase()).or_insert_with(|| path.clone());
                            if !do_usuario(e) && do_usuario(&path) {
                                *e = path.clone();
                            }
                        }
                    }
                    CoTaskMemFree(Some(ids as *const _));
                }
            }
            if ci.is_ok() {
                CoUninitialize();
            }
        }
        by
    });
    m.get(&name.to_lowercase()).cloned().unwrap_or_default()
}
/// pasta onde a original está: a barra de endereço tem "Endereço: C:\..."; `por_nome`: só veio o nome (pasta especial)
fn current_folder(dlg: HWND, por_nome: Option<&mut bool>) -> String {
    let mut found = String::new();
    let mut name = String::new();
    for c in children(dlg) {
        if class_of(c) != "ToolbarWindow32" {
            continue;
        }
        let t = text(c);
        let Some(i) = t.find(": ") else { continue };
        let p = &t[i + 2..];
        if std::path::Path::new(p).is_dir() {
            found = p.to_string();
            break;
        }
        if name.is_empty() && !p.is_empty() {
            name = p.to_string();
        }
    }
    if found.is_empty() && !name.is_empty() {
        found = known_folder_by_name(name.rsplit('\\').next().unwrap_or(&name)); // "Bibliotecas\Documentos"
        if let Some(b) = por_nome {
            *b = true;
        }
    }
    found
}
/// Entra na pasta pela barra de endereço da janela original (a caixa de texto do "Address Band Root", que existe mesmo
/// escondida atrás do caminho em migalhas): texto + Enter, sem o OK. Issue #35 (Illustrator e outros da Adobe): com a
/// pasta no campo do nome + OK, o diálogo deles fechava e salvava "Sem título-1" na pasta de antes. true = a original
/// está na pasta; false = não deu (sem a barra, ou não entrou em 4 s): segue o jeito antigo.
fn entra_pela_barra(dlg: HWND, dir: &str) -> bool {
    unsafe extern "system" fn achar(w_: HWND, p: LPARAM) -> BOOL {
        if shell::class_name(w_) != "ComboBoxEx32" {
            return TRUE;
        }
        let mut a = GetParent(w_).unwrap_or_default();
        while !a.0.is_null() {
            if shell::class_name(a) == "Address Band Root" {
                *(p.0 as *mut HWND) = w_;
                return FALSE;
            }
            a = GetParent(a).unwrap_or_default();
        }
        TRUE
    }
    const CBEM_GETEDITCONTROL: u32 = 0x0400 + 7;
    unsafe {
        let mut combo = HWND::default();
        let _ = EnumChildWindows(dlg, Some(achar), LPARAM(&mut combo as *mut HWND as isize));
        if combo.0.is_null() {
            return false;
        }
        let mut r = 0usize;
        if SendMessageTimeoutW(combo, CBEM_GETEDITCONTROL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 3000, Some(&mut r)).0 == 0 || r == 0 {
            return false;
        }
        let edit = HWND(r as *mut _);
        let t = wz(dir);
        let _ = SendMessageTimeoutW(edit, WM_SETTEXT, WPARAM(0), LPARAM(t.as_ptr() as isize), SMTO_ABORTIFHUNG, 3000, None);
        let _ = SendMessageTimeoutW(edit, WM_KEYDOWN, WPARAM(0x0D), LPARAM(0x001C0001), SMTO_ABORTIFHUNG, 3000, None);
        let _ = SendMessageTimeoutW(edit, WM_CHAR, WPARAM('\r' as usize), LPARAM(0x001C0001), SMTO_ABORTIFHUNG, 3000, None);
        let _ = SendMessageTimeoutW(edit, WM_KEYUP, WPARAM(0x0D), LPARAM(0xC01C0001u32 as isize), SMTO_ABORTIFHUNG, 3000, None);
        let ate = GetTickCount64() + 4000;
        while IsWindow(dlg).as_bool() && GetTickCount64() < ate {
            std::thread::sleep(Duration::from_millis(40));
            if same_folder(&current_folder(dlg, None), dir) {
                return true;
            }
        }
    }
    false
}
fn same_folder(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let t = |s: &str| {
        let mut x = s.to_string();
        while x.len() > 3 && x.ends_with('\\') {
            x.pop();
        }
        x.to_lowercase()
    };
    t(a) == t(b)
}
#[derive(Clone)]
struct Request {
    dlg: isize,
    /// a thread do programa dona da janela
    tid: u32,
    owner: isize,
    /// 0 abrir, 1 salvar, 2 pasta
    mode: i32,
    types: Vec<(String, String)>,
    ty: i32,
    name: String,
    folder: String,
}
// A ausência do seletor de formatos também ocorre em Abrir, inclusive enquanto
// o programa monta o diálogo. Sem um sinal positivo, a janela original decide.
fn initial_mode(ok: &str, has_types: bool, folder_only: bool) -> Option<i32> {
    if folder_only {
        return Some(2);
    }
    let has = |ws: &[&str]| ws.iter().any(|w_| ok.contains(w_));
    if has(&["salv", "save", "저장", "保存", "guard", "enregistr", "speicher", "сохран", "zapisz", "kaydet"]) {
        Some(1)
    } else if has(&["pasta", "folder", "폴더", "フォルダー", "文件夹", "資料夾", "carpeta", "dossier", "ordner", "cartella", "папк", "klasör"]) {
        Some(2)
    } else {
        has_types.then_some(0)
    }
}

#[test]
fn missing_types_do_not_turn_open_into_a_folder_picker() {
    assert_eq!(initial_mode("открыть", false, false), None);
    assert_eq!(initial_mode("import", false, false), None);
    assert_eq!(initial_mode("", false, false), None);
    assert_eq!(initial_mode("открыть", true, false), Some(0));
    assert_eq!(initial_mode("выбор папки", false, false), Some(2));
    assert_eq!(initial_mode("select folder", true, false), Some(2));
    assert_eq!(initial_mode("ok", false, true), Some(2));
    assert_eq!(initial_mode("сохранить", false, false), Some(1));
}

#[test]
fn folder_picker_with_a_save_label_stays_a_folder_picker() {
    assert!(pick_folders_shape(true, false, false, false));
    assert_eq!(initial_mode("save", false, pick_folders_shape(true, false, false, false)), Some(2));
    assert!(!pick_folders_shape(false, false, false, true));
    assert_eq!(initial_mode("&save", false, pick_folders_shape(false, false, false, true)), Some(1));
    assert!(!pick_folders_shape(true, false, true, false));
    assert!(!pick_folders_shape(true, true, false, false));
}

fn read(dlg: HWND) -> Option<Request> {
    let ok = text(dlg_item(dlg, IDOK_)).to_lowercase();
    let combo = type_combo(dlg);
    let ne = name_edit(dlg);
    let mode = initial_mode(&ok, !combo.0.is_null(), folder_only(dlg))?;
    let mut r = Request { dlg: hk(dlg), tid: 0, owner: hk(unsafe { GetWindow(dlg, GW_OWNER).unwrap_or_default() }), mode, types: Vec::new(), ty: 0, name: String::new(), folder: String::new() };
    if !combo.0.is_null() {
        // "Imagens (*.png;*.jpg)" → descrição + padrões; com tempo-limite (o combo é do programa que pediu a janela)
        let ms = TEXT_MS.with(|t| t.get());
        let cb = |m: u32, w_: usize, l: isize| -> isize {
            let mut res = 0usize;
            if unsafe { SendMessageTimeoutW(combo, m, WPARAM(w_), LPARAM(l), SMTO_ABORTIFHUNG, ms, Some(&mut res)) }.0 != 0 {
                res as isize
            } else {
                -1
            }
        };
        let n = cb(CB_GETCOUNT, 0, 0);
        // A leitura roda na thread dos eventos do Shell: um controle ocupado não pode prendê-la.
        let limite = unsafe { GetTickCount64() } + 1800;
        for i in 0..n.clamp(0, 64) as usize {
            if unsafe { GetTickCount64() } >= limite {
                log!("diálogo: leitura dos filtros interrompida pelo limite de tempo");
                break;
            }
            let len = cb(CB_GETLBTEXTLEN, i, 0);
            if !(0..511).contains(&len) {
                continue;
            }
            let mut buf = [0u16; 512];
            cb(CB_GETLBTEXT, i, buf.as_mut_ptr() as isize);
            let t = from_w(&buf);
            let (mut desc, mut spec) = (t.clone(), "*.*".to_string());
            if let (Some(o), Some(c)) = (t.rfind('('), t.rfind(')')) {
                if c > o {
                    spec = t[o + 1..c].to_string();
                    desc = t[..o].trim_end().to_string();
                }
            }
            r.types.push((if desc.is_empty() { t.clone() } else { desc }, spec.replace(',', ";")));
        }
        r.ty = cb(CB_GETCURSEL, 0, 0).max(0) as i32;
    }
    // Salvar pela estrutura: a de Abrir sempre tem o campo 1148; a de Salvar não tem (o nome fica num Edit dentro de
    // FloatNotifySink). O botão nasce com o texto "Abrir" e o programa troca depois (issue #8)
    if r.mode == 0 && item(dlg, 1148).0.is_null() && item(dlg, 1152).0.is_null() && !float_combos(dlg).0 .0.is_null() {
        r.mode = 1;
    }
    if !ne.0.is_null() {
        r.name = text(ne);
    }
    r.folder = current_folder(dlg, None);
    Some(r)
}
fn file_name(p: &str) -> &str {
    p.rsplit('\\').next().unwrap_or(p)
}
fn dir_of(p: &str) -> String {
    let mut d = p.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or_default();
    if d.len() == 2 {
        d.push('\\');
    }
    d
}
fn post_ok(dlg: HWND) {
    unsafe {
        let _ = PostMessageW(dlg, WM_COMMAND, WPARAM(IDOK_ as usize), LPARAM(dlg_item(dlg, IDOK_).0 as isize));
    }
}
fn send_ok(dlg: HWND) {
    unsafe {
        let _ = SendMessageTimeoutW(dlg, WM_COMMAND, WPARAM(IDOK_ as usize), LPARAM(dlg_item(dlg, IDOK_).0 as isize), SMTO_NORMAL, 10000, None);
    }
}
fn is_file_view_control_type(ct: i32) -> bool {
    ct == UIA_ListControlTypeId.0 || ct == UIA_DataGridControlTypeId.0 || ct == UIA_TableControlTypeId.0
}
fn format_multi_names(paths: &[String], common_dir: bool) -> String {
    if common_dir {
        paths.iter().map(|p| format!("\"{}\"", file_name(p))).collect::<Vec<_>>().join(" ")
    } else {
        paths.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(" ")
    }
}
fn all_same_dir(paths: &[String]) -> Option<String> {
    let first = paths.first()?;
    let dir = dir_of(first);
    if dir.is_empty() {
        return None;
    }
    if paths.iter().all(|p| same_folder(&dir_of(p), &dir)) {
        Some(dir)
    } else {
        None
    }
}
fn navigate_original_dir(dlg: HWND, edit: HWND, dir: &str) -> bool {
    if dir.is_empty() {
        return false;
    }
    let mut por_nome = false;
    let atual = current_folder(dlg, Some(&mut por_nome));
    let mut ja_nela = !por_nome && same_folder(&atual, dir);
    log!("  original em '{atual}'{}; escolhida '{dir}'", if por_nome { " (pelo nome)" } else { "" });
    if ja_nela {
        return true;
    }
    if entra_pela_barra(dlg, dir) {
        log!("  original na pasta escolhida pela barra de endereço");
        return true;
    }
    poe_texto(dlg, edit, dir);
    send_ok(dlg);
    let mut entrou = false;
    let ate = unsafe { GetTickCount64() } + 10000; // pasta do OneDrive/rede e programa ocupado podem demorar
    while unsafe { IsWindow(dlg).as_bool() } && !entrou && unsafe { GetTickCount64() } < ate {
        std::thread::sleep(Duration::from_millis(40));
        if responde(dlg, 2000) {
            entrou = same_folder(&current_folder(dlg, None), dir);
        }
    }
    ja_nela = entrou;
    log!("  original na pasta escolhida: {} (está em '{}')", if ja_nela { "sim" } else { "não (vai o caminho inteiro)" }, current_folder(dlg, None));
    ja_nela
}
/// Escolhe o item do tipo na própria combo pela automação: é o caminho do usuário, e é o que muda o índice do tipo
/// que o programa lê quando a caixa fecha (nas janelas novas o índice vive no modelo da caixa, e um CB_SETCURSEL com
/// o aviso WM_COMMAND não o alcança - Word e CorelDRAW salvavam no formato de sempre, issue #975). Falso quando a
/// caixa não expõe os itens; aí fica só o caminho de antes.
fn escolhe_tipo_pela_automacao(combo: HWND, ty: i32) -> bool {
    if ty < 0 {
        return false;
    }
    unsafe {
        let co = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut ok = false;
        if let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            if let Ok(el) = uia.ElementFromHandle(combo) {
                if let Ok(tudo) = uia.CreateTrueCondition() {
                    for tentativa in 0..2 {
                        if let Ok(itens) = el.FindAll(TreeScope_Children, &tudo) {
                            if let Ok(item) = itens.GetElement(ty) {
                                if let Ok(sp) = item.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                                    ok = sp.Select().is_ok();
                                }
                            }
                        }
                        if ok {
                            break;
                        }
                        // combo fechada e sem os itens na árvore: abre (o que o usuário faz), escolhe e fecha de novo
                        let Ok(ec) = el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) else { break };
                        if tentativa == 0 {
                            let _ = ec.Expand();
                            std::thread::sleep(Duration::from_millis(30));
                        } else {
                            let _ = ec.Collapse();
                        }
                    }
                }
            }
        }
        if co.is_ok() {
            CoUninitialize();
        }
        ok
    }
}
fn finish(r: &Request, paths: &[String], ty: i32) {
    let dlg = hw(r.dlg);
    unsafe {
        if !IsWindow(dlg).as_bool() {
            return; // o programa já fechou a janela
        }
        if paths.is_empty() {
            // Discord (PureGodw/mtpix, Adobe): o Cancelar ia sem o botão (lParam 0) e alguns programas o ignoram; a original
            // ficava aberta fora da tela e invisível, modal, e cada clique no programa só dava o bipe. Agora vai como o
            // clique no botão; se ela continua, WM_CLOSE; se nem assim, volta para a tela para o usuário fechar
            let _ = PostMessageW(dlg, WM_COMMAND, WPARAM(IDCANCEL_), LPARAM(dlg_item(dlg, IDCANCEL_ as i32).0 as isize));
            for passo in 0..30 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if !IsWindow(dlg).as_bool() {
                    return;
                }
                if passo == 12 {
                    log!("  o Cancelar não fechou a original; WM_CLOSE");
                    let _ = PostMessageW(dlg, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            log!("  a original continua aberta; de volta à tela");
            let _ = SetWindowPos(dlg, HWND_TOP, 100, 100, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
            let _ = SetLayeredWindowAttributes(dlg, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetForegroundWindow(dlg);
            return;
        }
    }
    TEXT_MS.with(|t| t.set(2000));
    responde(dlg, 10000);
    if r.mode == 2 && folder_edit(dlg).0.is_null() && name_edit(dlg).0.is_null() && is_browse(dlg) {
        // "Procurar Pasta" sem campo de texto: a pasta é escolhida na árvore e vai o OK
        let foi = escolhe_na_arvore(dlg, &paths[0]);
        log!("  Procurar Pasta sem campo: {} na árvore", if foi { "pasta escolhida" } else { "a árvore não aceitou a pasta" });
        if foi {
            post_ok(dlg);
            for _ in 0..60 {
                if !unsafe { IsWindow(dlg).as_bool() } {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        // não fechou (pasta que o programa não aceita, ou a árvore recusou): a original volta para a tela, com a pasta
        // escolhida já marcada, para o usuário confirmar
        log!("  a original continua aberta; de volta à tela");
        unsafe {
            let _ = SetWindowPos(dlg, HWND_TOP, 100, 100, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
            let _ = SetLayeredWindowAttributes(dlg, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetForegroundWindow(dlg);
        }
        return;
    }
    if r.mode == 1 {
        *LAST.lock().unwrap() = (paths[0].clone(), unsafe { GetTickCount64() });
    }
    let combo = type_combo(dlg);
    if !combo.0.is_null() && ty >= 0 && ty != r.ty {
        unsafe {
            let _ = SendMessageTimeoutW(combo, CB_SETCURSEL, WPARAM(ty as usize), LPARAM(0), SMTO_NORMAL, 3000, None);
            let parent = GetParent(combo).unwrap_or_default();
            let target = if !parent.0.is_null() { parent } else { dlg };
            let raw_id = GetDlgCtrlID(combo) as usize & 0xFFFF;
            let id = if raw_id == 0 && target == dlg { 1136 } else { raw_id };
            let _ = SendMessageTimeoutW(target, WM_COMMAND, WPARAM(id | ((CBN_SELCHANGE as usize) << 16)), LPARAM(combo.0 as isize), SMTO_NORMAL, 3000, None);
            // e o tipo é escolhido na própria combo pela automação, como quando é o usuário: nas janelas novas (Word,
            // CorelDRAW) o índice do tipo vive no modelo da caixa, e o CB_SETCURSEL com o aviso não o muda; o programa
            // lia o tipo de antes e salvava no formato de sempre (issue #975)
            let _ = escolhe_tipo_pela_automacao(combo, ty);
        }
    }
    let mut edit = name_edit(dlg);
    if edit.0.is_null() {
        edit = folder_edit(dlg);
    }
    let mut value = paths[0].clone();
    if paths.len() > 1 {
        // vários: entra na pasta comum (quando todas são da mesma pasta) e lista os nomes entre aspas
        if let Some(dir) = all_same_dir(paths) {
            let entrou = navigate_original_dir(dlg, edit, &dir);
            if !unsafe { IsWindow(dlg).as_bool() } {
                return;
            }
            value = format_multi_names(paths, entrou);
        } else {
            value = format_multi_names(paths, false);
        }
    } else if r.mode != 2 && edit == name_edit(dlg) {
        // um só: a original entra antes na pasta escolhida e recebe só o nome (Photoshop, Figma montam o destino com a
        // pasta da janela: issue #15). Já "na" pasta só vale com o caminho lido na barra (pelo nome pode ser outra)
        let dir = dir_of(&paths[0]);
        if navigate_original_dir(dlg, edit, &dir) {
            value = file_name(&paths[0]).to_string();
        }
        if !unsafe { IsWindow(dlg).as_bool() } {
            return;
        }
    }
    // a janela pode refazer o campo do nome ao trocar de pasta: o de antes já não vale
    responde(dlg, 10000);
    let e2 = name_edit(dlg);
    if !e2.0.is_null() && e2 != edit && r.mode != 2 {
        log!("  o campo do nome mudou ao trocar de pasta");
        edit = e2;
    }
    // só o nome: confere de novo que a original continua na pasta escolhida; se saiu, vai o caminho inteiro
    if r.mode == 1 && paths.len() == 1 && !value.contains('\\') {
        let atual = current_folder(dlg, None);
        if !same_folder(&atual, &dir_of(&paths[0])) {
            log!("  a original saiu da pasta escolhida ('{atual}'): vai o caminho inteiro");
            value = paths[0].clone();
        }
    }
    let mut nome_ok = poe_texto(dlg, edit, &value);
    if !nome_ok {
        // o campo pode ter sido refeito: procura de novo e tenta mais uma vez
        responde(dlg, 5000);
        let e3 = if r.mode != 2 { name_edit(dlg) } else { HWND::default() };
        if !e3.0.is_null() {
            edit = e3;
        }
        nome_ok = poe_texto(dlg, edit, &value);
    }
    if !nome_ok {
        log!("  o campo do nome não ficou com o escolhido ('{}')", text(edit));
    }
    // o programa pode trocar o nome DEPOIS (o Illustrator põe de volta "Sem título-1": issue #35): o nome tem que ficar
    // igual em 3 conferências seguidas (~300 ms) antes do OK
    if nome_ok && r.mode != 2 {
        let (mut iguais, mut refeitos) = (0, 0);
        for _ in 0..25 {
            if iguais >= 3 || !unsafe { IsWindow(dlg).as_bool() } {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            responde(dlg, 2000);
            let e4 = name_edit(dlg);
            if !e4.0.is_null() && e4 != edit {
                edit = e4;
            }
            if text(edit) == value {
                iguais += 1;
                continue;
            }
            iguais = 0;
            refeitos += 1;
            log!("  o programa trocou o nome para '{}': escrevendo de novo", text(edit));
            poe_texto(dlg, edit, &value);
        }
        if refeitos > 0 {
            log!("  nome {} depois de {refeitos} troca(s) do programa", if iguais >= 3 { "firme" } else { "ainda instável" });
        }
    }
    if !unsafe { IsWindow(dlg).as_bool() } {
        return;
    }
    confirm_original(r, paths, edit);
}

fn confirm_original(r: &Request, paths: &[String], edit: HWND) {
    let dlg = hw(r.dlg);
    // Um diálogo minimizado pode ignorar o OK. Restaure-o ainda sob o véu, antes do comando.
    unsafe {
        if IsIconic(dlg).as_bool() {
            let _ = SendMessageTimeoutW(dlg, WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None);
        }
    }
    post_ok(dlg);
    // a original (fora da tela) pode abrir uma pergunta depois do OK ("já existe, substituir?"): caixas de mensagem viram
    // o alerta do Mac; qualquer outra vem para o meio da tela, à frente (Firefox, issue #8)
    let mut reenviou = false;
    let mut ultimo_aviso = HWND::default();
    let mut i = 0;
    while i < 60 {
        if STOPPING.load(Ordering::SeqCst) || !unsafe { IsWindow(dlg).as_bool() } {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
        let pop = unsafe { GetWindow(dlg, GW_ENABLEDPOPUP).unwrap_or_default() };
        if pop.0.is_null() || pop == dlg || !unsafe { IsWindowVisible(pop).as_bool() } {
            i += 1;
            ultimo_aviso = HWND::default();
            // escolher pasta (VS Code "Abrir Pasta", issue #8): já dentro da pasta escolhida, campo vazio + OK escolhe a
            // pasta atual; só depois de ela estar MESMO lá (issue #15)
            if r.mode == 2 && !reenviou && i >= 4 && responde(dlg, 5000) && (same_folder(&current_folder(dlg, None), &paths[0]) || i >= 50) {
                reenviou = true;
                log!("  a original entrou na pasta: confirma a pasta atual ({})", if same_folder(&current_folder(dlg, None), &paths[0]) { "a escolhida" } else { "não confirmada" });
                if !edit.0.is_null() {
                    poe_texto(dlg, edit, "");
                }
                post_ok(dlg);
            }
            continue;
        }
        // Uma pergunta pode ser recusada, deixando o diálogo original aberto. Continue
        // acompanhando até ela fechar, sem reenviar o OK nem roubar o foco a cada volta.
        i = 0;
        if pop == ultimo_aviso {
            continue;
        }
        ultimo_aviso = pop;
        if class_of(pop) == "#32770" && shell::setting("alertas_mac", "1") != "0" {
            log!("  a original perguntou algo: vai para o alerta do Mac");
            continue;
        }
        unsafe {
            let mut pr = RECT::default();
            let _ = GetWindowRect(pop, &mut pr);
            let o = hw(r.owner);
            let mon = MonitorFromWindow(if o.0.is_null() { GetForegroundWindow() } else { o }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let (w_, h) = (pr.right - pr.left, pr.bottom - pr.top);
            let _ = SetWindowPos(pop, HWND_TOP, (mi.rcWork.left + mi.rcWork.right - w_) / 2, (mi.rcWork.top + mi.rcWork.bottom - h) / 3, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW);
            let _ = SetLayeredWindowAttributes(pop, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetForegroundWindow(pop);
        }
        log!("  aviso da original trazido para a tela");
    }
    if STOPPING.load(Ordering::SeqCst) {
        return;
    }
    let original = shared(|s| s.orig_pos.get(&r.dlg).copied());
    let (x, y) = original.map_or((100, 100), |rect| (rect.left, rect.top));
    unsafe {
        if IsWindow(dlg).as_bool() {
            log!("  a original não fechou depois do OK; de volta à tela");
            mark(dlg, false);
            if IsIconic(dlg).as_bool() {
                let _ = SendMessageTimeoutW(dlg, WM_SYSCOMMAND, WPARAM(SC_RESTORE as usize), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None);
            }
            let _ = SetLayeredWindowAttributes(dlg, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetWindowPos(dlg, HWND_TOP, x, y, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS);
            let _ = SetForegroundWindow(dlg);
        }
    }
}
/// o programa aceita vários arquivos? A lista/grade de itens (Items View pode ser List, DataGrid ou Table) diz
fn allows_multiple(dlg: HWND) -> bool {
    const LVS_SINGLESEL: u32 = 0x0004;
    let mut multi = false;
    let mut saw_view = false;
    unsafe {
        let co = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            let v = VARIANT::from(true);
            if let Ok(cond) = uia.CreatePropertyCondition(UIA_IsSelectionPatternAvailablePropertyId, &v) {
                for tentativa in 0..5 {
                    if let Ok(root) = uia.ElementFromHandle(dlg) {
                        if let Ok(arr) = root.FindAll(TreeScope_Descendants, &cond) {
                            for i in 0..arr.Length().unwrap_or(0) {
                                let Ok(e) = arr.GetElement(i) else { continue };
                                if !e.CurrentControlType().is_ok_and(|ct| is_file_view_control_type(ct.0)) {
                                    continue;
                                }
                                saw_view = true;
                                if let Ok(sp) = e.GetCurrentPatternAs::<IUIAutomationSelectionPattern>(UIA_SelectionPatternId) {
                                    if sp.CurrentCanSelectMultiple().is_ok_and(|b| b.as_bool()) {
                                        multi = true;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    if multi || saw_view || !IsWindow(dlg).as_bool() || tentativa == 4 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(40));
                }
            }
        }
        if !saw_view && !multi {
            for c in children(dlg) {
                if class_of(c) == "SysListView32" && (GetWindowLongW(c, GWL_STYLE) as u32 & LVS_SINGLESEL) == 0 {
                    multi = true;
                    break;
                }
            }
        }
        if co.is_ok() {
            CoUninitialize();
        }
    }
    multi
}
fn ler_resultado(res: &str) -> (Vec<String>, i32) {
    let mut paths = Vec::new();
    let mut ty = -1;
    let bytes = std::fs::read(res).unwrap_or_default();
    // o Finder grava em UTF-8 (com ou sem BOM)
    let t = String::from_utf8_lossy(bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes)).into_owned();
    for l in t.lines() {
        let l = l.trim_end_matches(['\r', '\n']);
        if let Some(x) = l.strip_prefix("tipo=") {
            ty = x.trim().parse().unwrap_or(-1);
        } else if !l.is_empty() {
            paths.push(l.to_string());
        }
    }
    (paths, ty)
}
/// aspas do jeito que o CommandLineToArgvW do Finder entende: barras antes de aspa dobram e aspas internas são
/// escapadas (só pôr aspas em volta quebrava com uma pasta "D:\": issue #19)
fn q(s: &str) -> String {
    let mut r = String::from("\"");
    let mut bs = 0;
    for c in s.chars() {
        if c == '\\' {
            bs += 1;
            continue;
        }
        if c == '"' {
            r.push_str(&"\\".repeat(bs * 2 + 1));
            r.push('"');
            bs = 0;
            continue;
        }
        r.push_str(&"\\".repeat(bs));
        bs = 0;
        r.push(c);
    }
    r.push_str(&"\\".repeat(bs * 2));
    r.push('"');
    r
}
// Mesmo protocolo do Finder e de dialogo/src/lib.rs. Uma reserva travada ainda tem
// HWND e processo válidos. Testar antes de enfileirar o pedido de Abrir/Salvar.
unsafe fn pedir_reserva(spare: HWND, cd: &COPYDATASTRUCT) -> bool {
    if SendMessageTimeoutW(spare, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None).0 == 0 {
        return false;
    }
    SetLastError(WIN32_ERROR(0));
    let mut ok = 0usize;
    let sent = SendMessageTimeoutW(spare, WM_COPYDATA, WPARAM(0), LPARAM(cd as *const _ as isize), SMTO_ABORTIFHUNG, 30000, Some(&mut ok));
    if sent.0 != 0 {
        return ok != 0;
    }
    // A reserva pode ter aceitado e aberto a janela antes de responder (Ableton).
    // Não esperar para sempre pelo processo de uma reserva ainda escondida (#1285).
    GetLastError() == ERROR_TIMEOUT && IsWindowVisible(spare).as_bool()
}

/// atende a janela e, se a mesma thread abriu outra enquanto isso (aninhada), depois atende aquela
fn serve(r: Request) {
    let mut proxima = Some(r);
    while let Some(r) = proxima.take() {
        proxima = serve_um(r);
    }
}
fn devolver_sem_finder(dlg: HWND) {
    let pos = shared(|s| s.orig_pos.get(&hk(dlg)).copied());
    let (x, y) = pos.map_or((100, 100), |r| (r.left, r.top));
    unsafe {
        if IsWindow(dlg).as_bool() {
            mark(dlg, false);
            let _ = SetLayeredWindowAttributes(dlg, COLORREF(0), 255, LWA_ALPHA);
            let _ = SetWindowPos(dlg, HWND_TOP, x, y, 0, 0, SWP_NOSIZE | SWP_SHOWWINDOW | SWP_ASYNCWINDOWPOS);
            let _ = SetForegroundWindow(dlg);
        }
    }
}
fn serve_um(mut r: Request) -> Option<Request> {
    let mut dlg = hw(r.dlg);
    let finder = format!("{}\\{}", shell::dir(), comum::nomes::EXE_FINDER);
    let res = format!("{}\\dlg{:x}.tmp", std::env::temp_dir().to_string_lossy().trim_end_matches('\\'), unsafe { GetTickCount64() } ^ (r.dlg as u64));
    let _ = std::fs::write(&res, b"");
    let mut start = r.folder.clone();
    if start.is_empty() {
        start = crate::menubar::known_folder(&FOLDERID_Documents);
    }
    let mut cmd = format!("{} {} --lista --escolher {}", q(&finder), q(&start), ["abrir", "salvar", "pasta"][r.mode.clamp(0, 2) as usize]);
    if r.mode == 1 {
        cmd += " --sem-confirmar"; // quem confirma a substituição é a original (vira o alerta do Mac)
    }
    if r.mode == 0 && allows_multiple(dlg) {
        cmd += " --multi"; // vários arquivos de uma vez (upload do navegador etc.)
    }
    if !r.types.is_empty() && r.mode != 2 {
        let t: Vec<String> = r.types.iter().map(|(d, sp)| format!("{d}|{sp}")).collect();
        cmd += &format!(" --tipos {} --tipo {}", q(&t.join("||")), r.ty);
    }
    if !r.name.is_empty() {
        cmd += &format!(" --nome {}", q(&r.name));
    }
    cmd += &format!(" --resultado {}", q(&res));
    if r.owner != 0 {
        cmd += &format!(" --pai {}", r.owner as usize);
    }
    match idade(r.dlg) {
        Some(ms) => log!("diálogo por fora ({ms} ms depois de a original nascer): {cmd}"),
        None => log!("diálogo por fora: {cmd}"),
    }
    let (mut paths, mut ty) = (Vec::new(), -1);
    // direto para o Finder reserva (já aberto e escondido): a janela aparece na hora
    let mut proc_ = HANDLE::default();
    let mut tid = 0u32;
    let spare = unsafe { FindWindowW(w!("ArquivosJanela"), w!("\u{200B}ArquivosReserva")).unwrap_or_default() };
    unsafe {
        if !spare.0.is_null() {
            let mut rpid = 0u32;
            GetWindowThreadProcessId(spare, Some(&mut rpid));
            proc_ = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, rpid).unwrap_or_default();
            let _ = AllowSetForegroundWindow(rpid);
            let cw = wz(&cmd);
            let cd = COPYDATASTRUCT { dwData: 0x4152_5156, cbData: (cw.len() * 2) as u32, lpData: cw.as_ptr() as *mut _ }; // 'ARQV'
            if !proc_.is_invalid() {
                if !pedir_reserva(spare, &cd) {
                    let _ = CloseHandle(proc_);
                    proc_ = HANDLE::default();
                }
            }
            if !proc_.is_invalid() {
                // a reserva só responde depois de a janela estar na tela: é o 1º quadro do diálogo do Mac
                match idade(r.dlg) {
                    Some(ms) => log!("  pela reserva do Finder: na tela {ms} ms depois de a original nascer"),
                    None => log!("  pela reserva do Finder"),
                }
            }
        }
        let mut via_spare = !proc_.is_invalid();
        if proc_.is_invalid() {
            // O Finder novo também encaminha para a reserva por padrão. Não repetir a tentativa.
            let mut c = wz(&format!("{cmd} --new-instance"));
            let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
            let mut pi = PROCESS_INFORMATION::default();
            if CreateProcessW(None, PWSTR(c.as_mut_ptr()), None, None, false, PROCESS_CREATION_FLAGS(0), None, None, &si, &mut pi).is_ok() {
                let _ = AllowSetForegroundWindow(pi.dwProcessId);
                let _ = CloseHandle(pi.hThread);
                proc_ = pi.hProcess;
                tid = pi.dwThreadId;
                via_spare = false;
                // sem reserva pronta: o Finder novo leva a abertura de um processo inteiro (o tempo aparece no log)
                let _ = WaitForInputIdle(proc_, 5000);
                log!("  sem reserva pronta: Finder novo, na tela {} ms depois de a original nascer", idade(r.dlg).map(|m| m as i64).unwrap_or(-1));
            }
        }
        if !proc_.is_invalid() {
            shared(|s| {
                s.finder_tid.insert(r.dlg, if via_spare { 0 } else { tid });
                s.finder_wnd.insert(r.dlg, if via_spare { hk(spare) } else { 0 });
            });
            let mut voltou = false;
            while WaitForSingleObject(proc_, 250) == WAIT_TIMEOUT {
                // o programa pôs a original de volta na tela (centralizou ou lembrou a posição): sai de novo; eram duas
                // janelas de salvar, a do Windows e o Finder (issue #486)
                let mut rr = RECT::default();
                if IsWindowVisible(dlg).as_bool() && GetWindowRect(dlg, &mut rr).is_ok() && rr.left > -30000 && !STOPPING.load(Ordering::SeqCst) {
                    let _ = SetWindowPos(dlg, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
                    if !voltou {
                        voltou = true;
                        log!("  a original voltou para a tela; saiu de novo");
                    }
                }
                if !IsWindow(dlg).as_bool() {
                    // a original se refez (a mesma thread abriu outra janela de arquivos): o mesmo Finder fica com a nova
                    let nova = shared(|s| s.seguinte.remove(&r.tid));
                    if let Some(n) = nova.filter(|n| IsWindow(hw(n.dlg)).as_bool()) {
                        log!("  a original se refez; o Finder aberto atende a nova");
                        shared(|s| {
                            s.busy.remove(&r.dlg);
                            s.orig_pos.remove(&r.dlg);
                            s.nasceu.remove(&r.dlg);
                            if let Some(t) = s.finder_tid.remove(&r.dlg) {
                                s.finder_tid.insert(n.dlg, t);
                            }
                            if let Some(w_) = s.finder_wnd.remove(&r.dlg) {
                                s.finder_wnd.insert(n.dlg, w_);
                            }
                            s.por_thread.insert(n.tid, n.dlg);
                        });
                        r = n;
                        dlg = hw(r.dlg);
                        continue;
                    }
                    // o programa desistiu
                    if via_spare {
                        let _ = PostMessageW(spare, WM_CLOSE, WPARAM(0), LPARAM(0));
                    } else {
                        let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
                    }
                    break;
                }
            }
            let mut code = 1u32;
            let _ = GetExitCodeProcess(proc_, &mut code);
            let _ = CloseHandle(proc_);
            // O Finder grava o resultado só quando a pessoa confirma: cancelar não escreve nada e o arquivo nasce vazio.
            // Se ele cair ao fechar (Windows.Data.Pdf na saída, #1540), o código não é 0 mas o caminho escolhido está lá:
            // vale o que está no arquivo, e o código de saída só decide quando o arquivo ficou vazio.
            let (p, t) = ler_resultado(&res);
            if !p.is_empty() {
                if code != 0 {
                    log!("  o Finder saiu com o código {} mas gravou o resultado: fica com o caminho escolhido", code);
                }
                (paths, ty) = (p, t);
            }
        }
    }
    let _ = std::fs::remove_file(&res);
    if STOPPING.load(Ordering::SeqCst) {
        return None; // a original já foi devolvida à tela por stop: fica com o usuário
    }
    if proc_.is_invalid() {
        // Falha ao iniciar não é Cancelar. finish com a lista vazia fecharia a janela devolvida.
        log!("  Finder indisponível; de volta ao diálogo original");
        devolver_sem_finder(dlg);
    } else {
        finish(&r, &paths, ty);
        log!("  {}", paths.first().map(|s| s.as_str()).unwrap_or("cancelado"));
    }
    shared(|s| {
        s.busy.remove(&r.dlg);
        s.orig_pos.remove(&r.dlg);
        s.finder_tid.remove(&r.dlg);
        s.finder_wnd.remove(&r.dlg);
        s.nasceu.remove(&r.dlg);
        if s.por_thread.get(&r.tid) == Some(&r.dlg) {
            s.por_thread.remove(&r.tid);
        }
        // outra da mesma thread esperando (aninhada, a 1ª continuou aberta até agora): a vez dela, uma depois da outra
        let n = s.seguinte.remove(&r.tid)?;
        if unsafe { IsWindow(hw(n.dlg)).as_bool() } {
            s.por_thread.insert(n.tid, n.dlg);
            Some(n)
        } else {
            s.busy.remove(&n.dlg);
            s.orig_pos.remove(&n.dlg);
            None
        }
    })
}
/// janelas montadas pelo próprio programa (ex.: o Ableton) ganham a área do Explorador e o campo do nome um pouco
/// DEPOIS de aparecer: ficam invisíveis e são olhadas de novo a cada 15 ms por até 600 ms
unsafe extern "system" fn recheck_timer(_: HWND, _: u32, _: usize, _: u32) {
    let now = GetTickCount();
    let u = ui_();
    let (mut ready, mut gone) = (Vec::new(), Vec::new());
    for (&h, &at) in u.recheck.iter() {
        if !IsWindow(hw(h)).as_bool() {
            gone.push(h);
        } else if is_file_dialog(hw(h)) && modo_pronto(hw(h)) {
            ready.push(h);
        } else if now.wrapping_sub(at) > 600 {
            gone.push(h);
        }
    }
    for h in gone {
        u.recheck.remove(&h);
        let hh = hw(h);
        if IsWindow(hh).as_bool() {
            let mut t = [0u16; 80];
            let n = GetWindowTextW(hh, &mut t);
            log!("diálogos por fora: \"{}\" não é de arquivos (nome {}, ok {}, área {})", String::from_utf16_lossy(&t[..n.max(0) as usize]), !item(hh, 1148).0.is_null() as i32, !dlg_item(hh, IDOK_).0.is_null() as i32, (has_child_class(hh, "DirectUIHWND") || has_child_class(hh, "SHELLDLL_DefView")) as i32);
            unveil(hh);
        }
    }
    for h in ready {
        u.recheck.remove(&h);
        log!("diálogos por fora: reconhecida na segunda olhada");
        on_dialog(HWINEVENTHOOK::default(), EVENT_SYSTEM_DIALOGSTART, hw(h), OBJID_WINDOW.0, CHILDID_SELF as i32, 0, 0);
    }
    let u = ui_();
    if u.recheck.is_empty() && u.recheck_timer != 0 {
        let _ = KillTimer(None, u.recheck_timer);
        u.recheck_timer = 0;
    }
}
/// programas que ficam com a janela de arquivos do Windows
const FICA_ORIGINAL: &[&str] = &["PickerHost.exe", "Illustrator.exe"];
fn shift() -> bool {
    unsafe { GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000 != 0 }
}
unsafe extern "system" fn on_dialog(_: HWINEVENTHOOK, ev: u32, hwnd: HWND, obj: i32, child: i32, _: u32, quando: u32) {
    if obj != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || hwnd.0.is_null() || class_of(hwnd) != "#32770" {
        return;
    }
    // só janelas de cima: um #32770 filho (página do Painel de Controle NVIDIA, abas de propriedades) nunca é a janela de
    // arquivos, e o véu deixava a página em camadas e invisível
    if GetAncestor(hwnd, GA_ROOT) != hwnd {
        return;
    }
    let mut pid = 0u32;
    let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == SELF_PID.load(Ordering::Relaxed) {
        return;
    }
    // seletor dos apps da Loja (PickerHost.exe): a resposta escrita no diálogo não volta para o app; fica o do Windows
    let u = ui_();
    if u.picker.len() > 512 {
        u.picker.clear();
    }
    let is_picker = *u.picker.entry(pid).or_insert_with(|| {
        let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut p = [0u16; 260];
        let mut n = p.len() as u32;
        // e o Adobe Illustrator (issue #486): o Salvar Como dele abria as duas, a do Windows e o Finder
        // PickerHost.exe (o FileOpenPicker/FileSavePicker dos apps da Loja e WinUI) só com dialogo_loja=1, em teste: em
        // 09/11/2026 ("Adicionar exclusão" da Segurança do Windows) a resposta escrita na janela dele não chegou ao
        // app, e a original escondida deixou o app desativado
        let loja = shell::setting("dialogo_loja", "0") == "1";
        let r = QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(p.as_mut_ptr()), &mut n).is_ok()
            && FICA_ORIGINAL.iter().filter(|e| !(loja && e.eq_ignore_ascii_case("PickerHost.exe"))).any(|e| file_name(&String::from_utf16_lossy(&p[..n as usize])).eq_ignore_ascii_case(e));
        let _ = CloseHandle(hp);
        r
    });
    if is_picker {
        return;
    }
    if ev == EVENT_OBJECT_CREATE {
        // nasce invisível até sabermos o que é
        if shift() {
            return;
        }
        // janela de arquivos sempre tem barra de título. #32770 sem ela é aviso desenhado pelo próprio programa (Fn+Q e
        // FnLock da Lenovo, com UpdateLayeredWindow): o véu tirava o WS_EX_LAYERED e o aviso virava um quadrado branco
        if GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0 {
            return;
        }
        veil(hwnd);
        shared(|s| {
            if s.nasceu.len() > 64 {
                s.nasceu.clear();
            }
            s.nasceu.insert(hk(hwnd), if quando != 0 { quando } else { GetTickCount() });
        });
        if u.veil_timer == 0 {
            u.veil_timer = SetTimer(None, 0, 120, Some(veil_timer));
        }
        return;
    }
    let k = hk(hwnd);
    if !is_file_dialog(hwnd) {
        // A folha de propriedades já nasceu transparente. Conserve o mesmo véu até
        // o Finder aparecer, sem mover a janela nem reiniciar o prazo no segundo SHOW.
        if let Some(v) = u.veiled.get_mut(&k) {
            if v.info_tid.is_some() {
                return;
            }
            if u.veil_timer != 0 && !u.recheck.contains_key(&k) && crate::propriedades::candidata(hwnd) {
                v.info_tid = Some(tid);
                v.at = GetTickCount();
                return;
            }
        }
        // tem os controles do modelo das janelas de arquivos (lista 1120, textos 1091...): ainda montando, olha de novo
        let montando = !dlg_item(hwnd, IDOK_).0.is_null() && (!dlg_item(hwnd, 1120).0.is_null() || !dlg_item(hwnd, 1091).0.is_null() || has_child_class(hwnd, "DUIViewWndClassName"));
        if montando && !u.recheck.contains_key(&k) && !shift() {
            if !u.veiled.contains_key(&k) {
                veil(hwnd);
            }
            if let Some(v) = ui_().veiled.get_mut(&k) {
                v.at = GetTickCount(); // o veil_timer não solta antes
            }
            let u = ui_();
            u.recheck.insert(k, GetTickCount());
            if u.recheck_timer == 0 {
                u.recheck_timer = SetTimer(None, 0, 15, Some(recheck_timer));
            }
            return;
        }
        if !ui_().recheck.contains_key(&k) {
            // uma caixa que o alerta do Mac pega (caixa de mensagem, TaskDialog): continua invisível e o véu passa
            // para o alerta, que tira se não pegar (mostrar aqui e tirar da tela lá fazia a caixa piscar)
            let had = ui_().veiled.get(&k).map(|v| v.had_layered);
            if had.is_some_and(|hd| crate::alertas::assume(hwnd, hd)) {
                ui_().veiled.remove(&k);
                mark(hwnd, false);
            } else {
                unveil(hwnd);
            }
        }
        return;
    }
    if shift() {
        unveil(hwnd); // escape: a janela original
        return;
    }
    if !shared(|s| s.busy.insert(k)) {
        return;
    }
    let Some(mut r) = read(hwnd) else {
        shared(|s| s.busy.remove(&k));
        // recém-nascida e ainda sem o modo (o programa põe "Salvar" no OK ou os tipos logo depois de mostrar): mais
        // uma olhada curta, escondida. Antes a original aparecia e, na olhada seguinte, vinha também o Finder
        // (eram duas janelas, uma depois da outra)
        if idade(k).is_some_and(|ms| ms < 300) && !ui_().recheck.contains_key(&k) && !shift() {
            if !ui_().veiled.contains_key(&k) {
                veil(hwnd);
            }
            if let Some(v) = ui_().veiled.get_mut(&k) {
                v.at = GetTickCount();
            }
            let u = ui_();
            u.recheck.insert(k, GetTickCount().wrapping_sub(600 - 250)); // espera no máximo 250 ms
            if u.recheck_timer == 0 {
                u.recheck_timer = SetTimer(None, 0, 15, Some(recheck_timer));
            }
            return;
        }
        unveil(hwnd);
        return;
    };
    r.tid = tid;
    mark(hwnd, true); // a barra do Mac do programa some com ela
    let mut orig = RECT::default();
    let _ = GetWindowRect(hwnd, &mut orig);
    if orig.left > -30000 {
        shared(|s| s.orig_pos.insert(k, orig));
    }
    // tira a original da tela; se não der (programa elevado), ela fica
    if SetWindowPos(hwnd, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_err() {
        shared(|s| s.busy.remove(&k));
        unveil(hwnd);
        return;
    }
    // uma janela de arquivos por thread com o Finder: outra da mesma thread (o diálogo se refez, ou abriu outro por
    // cima) fica escondida e vai para o Finder já aberto; nunca um 2º Finder
    let adotada = shared(|s| match s.por_thread.get(&tid) {
        Some(&a) if a != k && IsWindow(hw(a)).as_bool() => {
            s.seguinte.insert(tid, r.clone());
            true
        }
        _ => {
            s.por_thread.insert(tid, k);
            false
        }
    });
    if adotada {
        log!("diálogos por fora: a mesma thread abriu outra janela de arquivos; fica com o Finder que já está aberto");
        return;
    }
    std::thread::spawn(move || serve(r));
}
/// o véu das #32770 novas está ligado (dialogo_por_fora)? Sem ele, o alerta do Mac põe o dele
pub fn veu_ativo() -> bool {
    !ui_().obj_hook.is_invalid()
}
/// o último arquivo salvo por fora (até 20 s depois)
pub fn last_saved() -> String {
    let l = LAST.lock().unwrap();
    if unsafe { GetTickCount64() } - l.1 < 20000 {
        l.0.clone()
    } else {
        String::new()
    }
}
unsafe extern "system" fn aberta_cb(h: HWND, l: LPARAM) -> BOOL {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid != SELF_PID.load(Ordering::Relaxed) && IsWindowVisible(h).as_bool() && is_file_dialog(h) {
        (*(l.0 as *mut Vec<HWND>)).push(h);
    }
    TRUE
}
pub fn start() {
    if shell::setting("dialogo_por_fora", "1") != "1"
        || !std::path::Path::new(&shell::dir()).join(comum::nomes::EXE_FINDER).is_file()
    {
        return;
    }
    SELF_PID.store(unsafe { GetCurrentProcessId() }, Ordering::Relaxed);
    // o mapa das pastas especiais custava centenas de ms na 1ª janela (lido na thread da interface, com a original
    // esperando escondida): montado agora, no fundo
    std::thread::spawn(|| {
        let _ = known_folder_by_name("");
    });
    let u = ui_();
    unsafe {
        u.hook = SetWinEventHook(EVENT_SYSTEM_DIALOGSTART, EVENT_SYSTEM_DIALOGSTART, None, Some(on_dialog), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
        u.obj_hook = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, None, Some(on_dialog), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
    }
    log!("diálogos por fora: {}", if u.hook.is_invalid() { "falhou" } else { "ok" });
    // janelas de abrir/salvar que já estavam abertas (abertas enquanto o Shell reiniciava, ou deixadas fora da tela por
    // um Shell que caiu no meio): o Finder atende agora
    let mut open: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(aberta_cb), LPARAM(&mut open as *mut _ as isize));
    }
    for h in open {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(h, &mut r);
        }
        log!("diálogos por fora: janela de arquivos já aberta{}", if r.left <= -30000 { " (estava fora da tela)" } else { "" });
        unsafe { on_dialog(HWINEVENTHOOK::default(), EVENT_SYSTEM_DIALOGSTART, h, OBJID_WINDOW.0, CHILDID_SELF as i32, 0, 0) };
    }
}
pub fn stop() {
    STOPPING.store(true, Ordering::SeqCst);
    let u = ui_();
    unsafe {
        if !u.hook.is_invalid() {
            let _ = UnhookWinEvent(u.hook);
        }
        if !u.obj_hook.is_invalid() {
            let _ = UnhookWinEvent(u.obj_hook);
        }
    }
    u.hook = HWINEVENTHOOK::default();
    u.obj_hook = HWINEVENTHOOK::default();
    let all: Vec<isize> = u.veiled.keys().copied().collect();
    for h in all {
        unveil(hw(h)); // nada fica invisível quando o Shell sai
    }
    // as que estavam sendo atendidas voltam para a tela (senão o app parece travado) e o Finder delas fecha
    shared(|s| unsafe {
        for &h in &s.busy {
            let hh = hw(h);
            if !IsWindow(hh).as_bool() {
                continue;
            }
            let r = s.orig_pos.get(&h).copied().unwrap_or(RECT { left: 100, top: 100, right: 100, bottom: 100 });
            let _ = SetWindowPos(hh, None, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = SetLayeredWindowAttributes(hh, COLORREF(0), 255, LWA_ALPHA);
            if let Some(&t) = s.finder_tid.get(&h).filter(|t| **t != 0) {
                let _ = PostThreadMessageW(t, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            if let Some(&w_) = s.finder_wnd.get(&h).filter(|w_| **w_ != 0) {
                let _ = PostMessageW(hw(w_), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    });
}

#[cfg(test)]
mod dialogs_tests {
    use super::*;

    #[test]
    fn unresponsive_spare_does_not_take_the_picker_request() {
        let (ready, hwnd) = std::sync::mpsc::channel();
        let (done, wait) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let instance = comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap();
            let h = CreateWindowExW(
                WINDOW_EX_STYLE::default(), w!("STATIC"), w!("Hidden spare"), WS_POPUP,
                0, 0, 1, 1, None, None, instance, None,
            ).unwrap();
            ready.send(hk(h)).unwrap();
            // Não bombeia mensagens, mas continua viva e com HWND válido.
            let _ = wait.recv_timeout(Duration::from_secs(5));
            DestroyWindow(h).unwrap();
        });
        let spare = hw(hwnd.recv().unwrap());
        let accepted = unsafe { pedir_reserva(spare, &COPYDATASTRUCT::default()) };
        done.send(()).unwrap();
        thread.join().unwrap();
        assert!(!accepted);
    }

    #[test]
    fn file_view_control_types_accept_list_datagrid_and_table() {
        assert!(is_file_view_control_type(UIA_ListControlTypeId.0));
        assert!(is_file_view_control_type(UIA_DataGridControlTypeId.0));
        assert!(is_file_view_control_type(UIA_TableControlTypeId.0));
        assert!(!is_file_view_control_type(UIA_ComboBoxControlTypeId.0));
        assert!(!is_file_view_control_type(UIA_TreeControlTypeId.0));
        assert!(!is_file_view_control_type(UIA_EditControlTypeId.0));
    }

    #[test]
    fn missing_finder_leaves_native_dialog_open() {
        unsafe {
            let instance = comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap();
            let dlg = CreateWindowExW(
                WS_EX_LAYERED, w!("STATIC"), w!("Save test"), WS_POPUP | WS_CAPTION,
                -32000, -32000, 240, 180, None, None, instance, None,
            ).unwrap();
            SetLayeredWindowAttributes(dlg, COLORREF(0), 0, LWA_ALPHA).unwrap();
            mark(dlg, true);
            devolver_sem_finder(dlg);
            let mut rect = RECT::default();
            GetWindowRect(dlg, &mut rect).unwrap();
            let visible = IsWindowVisible(dlg).as_bool();
            let unmarked = GetPropW(dlg, w!("ShellDialogoPorFora")).0.is_null();
            DestroyWindow(dlg).unwrap();
            assert!(visible && unmarked);
            assert_eq!((rect.left, rect.top), (100, 100));
        }
    }

    #[test]
    fn stalled_open_dialog_is_restored_after_confirmation() {
        unsafe {
            let instance = comum::windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap();
            let dlg = CreateWindowExW(
                WS_EX_LAYERED, w!("STATIC"), w!("Open dialog test"), WS_POPUP | WS_CAPTION,
                -32000, -32000, 240, 180, None, None, instance, None,
            ).unwrap();
            SetLayeredWindowAttributes(dlg, COLORREF(0), 0, LWA_ALPHA).unwrap();
            mark(dlg, true);
            let request = Request {
                dlg: hk(dlg), tid: 0, owner: 0, mode: 0, types: Vec::new(), ty: -1,
                name: String::new(), folder: String::new(),
            };
            let expected = RECT { left: 125, top: 175, right: 365, bottom: 355 };
            shared(|s| s.orig_pos.insert(request.dlg, expected));
            let _ = ShowWindow(dlg, SW_SHOWMINNOACTIVE);
            assert!(IsIconic(dlg).as_bool());
            // The original remains open: leave the posted OK unhandled, like a stalled app.
            confirm_original(&request, &[r"C:\Downloads\attachment.bin".into()], HWND::default());
            let mut actual = RECT::default();
            let position = GetWindowRect(dlg, &mut actual);
            let visible = IsWindowVisible(dlg).as_bool() && !IsIconic(dlg).as_bool();
            let unmarked = GetPropW(dlg, w!("ShellDialogoPorFora")).0.is_null();
            let mut alpha = 0;
            let opacity = GetLayeredWindowAttributes(dlg, None, Some(&mut alpha), None);
            shared(|s| s.orig_pos.remove(&request.dlg));
            DestroyWindow(dlg).unwrap();
            position.unwrap();
            opacity.unwrap();
            assert_eq!((actual.left, actual.top), (expected.left, expected.top));
            assert_eq!(alpha, 255);
            assert!(visible && unmarked);
        }
    }

    #[test]
    fn formats_multi_file_names_without_trailing_space() {
        let same = vec![r"C:\Photos\a.png".to_string(), r"C:\Photos\b.jpg".to_string()];
        assert_eq!(format_multi_names(&same, true), "\"a.png\" \"b.jpg\"");

        let mixed = vec![r"C:\x\a.png".to_string(), r"D:\y\b.jpg".to_string()];
        assert_eq!(format_multi_names(&mixed, false), "\"C:\\x\\a.png\" \"D:\\y\\b.jpg\"");
    }

    #[test]
    fn detects_common_directory_across_selected_files() {
        let same = vec![r"c:\Pics\one.png".to_string(), r"C:\pics\two.jpg".to_string()];
        assert_eq!(all_same_dir(&same).as_deref(), Some(r"c:\Pics"));

        let root_drive = vec![r"C:\one.txt".to_string(), r"C:\two.txt".to_string()];
        assert_eq!(all_same_dir(&root_drive).as_deref(), Some(r"C:\"));

        let mixed = vec![r"C:\a\one.txt".to_string(), r"C:\b\two.txt".to_string()];
        assert_eq!(all_same_dir(&mixed), None);
    }
}
