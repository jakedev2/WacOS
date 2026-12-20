//! Folha "Propriedades" do Windows (de um arquivo ou pasta) trocada pelo "Obter Informações" do Finder, por fora:
//! qualquer programa que peça as propriedades de um arquivo (SHObjectProperties, o verbo "properties", Alt+Enter)
//! recebe a janela do Mac. `propriedades_mac=0` desliga; ligada por padrão; fica de fora no Leopard.
//!  1. O gancho da Executar (executar.rs) vê uma #32770 de primeiro nível aparecer; se tem abas (SysTabControl32) e
//!     título de propriedades ("x Properties", "Propriedades de x"), ela sai da tela na hora. O título pode chegar um
//!     instante depois: uma thread olha de novo por meio segundo.
//!  2. Numa thread: a aba Geral mostra o nome e o "Local:" (a pasta). Com os dois, e o item existindo no disco, o
//!     Finder abre o Obter Informações dele (--info-arquivo, só essa janela) no lugar da folha, que fecha.
//!  3. Unidade ("Drive C:" ao lado da pizza): o Obter Informações do volume. Atalho: a folha abre na aba Atalho, então
//!     a aba Geral é pedida (PSM_SETCURSEL) antes de ler. Vários itens ("3 Files, 1 Folder", "All in C:\x"): a seleção do Explorador de onde veio
//!     abre um Obter Informações por item (até 10, --info-arquivos). Sem caminho (impressora, rede...): a folha do
//!     Windows volta para onde estava.
//! Porte de e1d28e4 (branch nativo, testado na VM). Nada disto roda na thread da interface.
use std::collections::HashSet;
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{liquid, log, shell};

static VISTAS: Mutex<Option<HashSet<isize>>> = Mutex::new(None);

pub fn ligado() -> bool {
    shell::setting("propriedades_mac", "1") == "1" && !liquid::leopard()
}
/// o texto de uma janela de outro processo: GetWindowText só lê o título; campos precisam do WM_GETTEXT (com prazo)
fn texto(h: HWND) -> String {
    unsafe {
        let mut n = 0usize;
        if SendMessageTimeoutW(h, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 300, Some(&mut n)).0 == 0 || n == 0 || n > 4096 {
            return String::new();
        }
        let mut buf = vec![0u16; n + 1];
        let mut lidos = 0usize;
        if SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(n + 1), LPARAM(buf.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 300, Some(&mut lidos)).0 == 0 {
            return String::new();
        }
        buf.truncate(lidos.min(n));
        String::from_utf16_lossy(&buf)
    }
}
pub fn titulo_de_propriedades(t: &str) -> bool {
    let l = t.to_lowercase();
    if (l.ends_with(" properties") && t.len() > 11) || (l.ends_with(" propriedades") && t.len() > 13) || l.starts_with("propriedades de ") {
        return true;
    }
    // ligada por padrão agora: o título da folha nos outros idiomas do Windows (antes só inglês e português, e a
    // folha do Windows ficava na tela nos outros)
    const ANTES: [&str; 6] = ["propiedades de ", "propriétés de ", "eigenschaften von ", "proprietà - ", "właściwości: ", "свойства: "];
    const DEPOIS: [&str; 3] = [" eigenschaften", " özellikleri", " のプロパティ"];
    ANTES.iter().any(|p| l.starts_with(p) && l.len() > p.len()) || DEPOIS.iter().any(|s| l.ends_with(s) && l.len() > s.len())
}
fn tem_abas(h: HWND) -> bool {
    unsafe { FindWindowExW(h, None, w!("SysTabControl32"), PCWSTR::null()).map(|c| !c.0.is_null()).unwrap_or(false) }
}
/// é a folha? (o título e as abas podem chegar um instante depois de ela aparecer)
fn e_folha(h: HWND) -> bool {
    let viva = unsafe { IsWindow(h).as_bool() };
    viva && shell::class_name(h) == "#32770" && titulo_de_propriedades(&texto(h)) && tem_abas(h)
}
unsafe extern "system" fn junta(c: HWND, l: LPARAM) -> BOOL {
    let v = &mut *(l.0 as *mut Vec<(isize, RECT)>);
    let mut r = RECT::default();
    if IsWindowVisible(c).as_bool() && GetWindowRect(c, &mut r).is_ok() {
        v.push((c.0 as isize, r));
    }
    TRUE
}
/// o valor na mesma linha do rótulo, à direita dele (a ordem das janelas não é a da tela)
fn valor_ao_lado(todas: &[(isize, RECT)], rot: &RECT) -> String {
    let meio = (rot.top + rot.bottom) / 2;
    let mut melhor: Option<(i32, HWND)> = None;
    for (c, r) in todas {
        if r.left < rot.right - 2 || meio < r.top || meio > r.bottom {
            continue;
        }
        let c = HWND(*c as *mut _);
        if texto(c).is_empty() {
            continue;
        }
        let d = r.left - rot.right;
        if melhor.map_or(true, |m| d < m.0) {
            melhor = Some((d, c));
        }
    }
    melhor.map(|m| texto(m.1)).unwrap_or_default()
}
#[derive(Default, Debug)]
struct Lido {
    local: String,
    nome: String,
    tipo: String,
    /// folha de uma unidade: a letra do "Drive C:" / "Unidade C:" ao lado do gráfico de pizza
    unidade: Option<char>,
    /// folha de vários itens ("3 Files, 1 Folder" / "3 arquivos, 1 pasta"): quantos
    varios: usize,
}
/// "3 Files, 1 Folder", "2 arquivos, 1 pasta", "5 Elemente"...: a soma dos números (0 se não for um texto assim)
pub fn quantos_itens(t: &str) -> usize {
    let l = t.to_lowercase();
    let palavras = ["file", "folder", "item", "arquivo", "pasta", "archivo", "carpeta", "fichier", "dossier", "datei", "ordner", "element", "elemento", "cartella"];
    if !palavras.iter().any(|p| l.contains(p)) || l.contains('\\') {
        return 0;
    }
    l.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse::<usize>().ok()).sum()
}
/// "All in C:\x" / "Tudo em C:\x" / "Alle in C:\x": a pasta
pub fn pasta_de_todos(t: &str) -> Option<String> {
    let i = t.find(":\\").or_else(|| t.find("\\\\"))?;
    let ini = if t[..i].ends_with(|c: char| c.is_ascii_alphabetic()) && t[..i].chars().count() >= 1 { i - 1 } else { i };
    let p = t[ini..].trim().to_string();
    (ini > 0).then_some(p)
}
/// "Drive C:", "Unidade C:", "Laufwerk C:"… (o rótulo da pizza da folha de uma unidade): a letra, sem depender do idioma
pub fn letra_de_unidade(t: &str) -> Option<char> {
    let t = t.trim();
    let c: Vec<char> = t.chars().collect();
    let n = c.len();
    (n >= 4 && n <= 24 && c[n - 1] == ':' && c[n - 2].is_ascii_alphabetic() && c[n - 3] == ' ').then(|| c[n - 2].to_ascii_uppercase())
}
fn ler(h: HWND) -> Lido {
    let mut todas: Vec<(isize, RECT)> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(h, Some(junta), LPARAM(&mut todas as *mut _ as isize));
    }
    let mut b = Lido::default();
    let mut topo = i32::MAX;
    for (c, r) in &todas {
        let c = HWND(*c as *mut _);
        let cls = shell::class_name(c);
        let t = texto(c);
        if cls.eq_ignore_ascii_case("Static") {
            match t.trim_start_matches('&') {
                "Location:" | "Local:" => b.local = valor_ao_lado(&todas, r),
                "Type of file:" | "Tipo de arquivo:" => b.tipo = valor_ao_lado(&todas, r),
                outro if quantos_itens(outro) > 1 && b.varios == 0 => b.varios = quantos_itens(outro),
                outro => {
                    if b.unidade.is_none() {
                        b.unidade = letra_de_unidade(outro);
                    }
                }
            }
        }
        // o nome: o campo de texto mais alto da aba Geral (o nome do arquivo, editável)
        if cls.eq_ignore_ascii_case("Edit") && !t.is_empty() && r.top < topo && !t.contains('\\') {
            topo = r.top;
            b.nome = t;
        }
    }
    b
}
/// o caminho do item da folha: pasta + nome; com a extensão escondida, a do tipo ("Application (.exe)")
pub fn caminho_de(local: &str, nome: &str, tipo: &str, existe: impl Fn(&str) -> bool) -> Option<String> {
    if nome.is_empty() && local.len() == 3 && local.ends_with(":\\") && existe(local) {
        return Some(local[..2].to_string()); // a unidade ("C:"), como o Finder a reconhece
    }
    if local.is_empty() || nome.is_empty() {
        return None;
    }
    let mut c = local.to_string();
    if !c.ends_with('\\') {
        c.push('\\');
    }
    c.push_str(nome);
    if existe(&c) {
        return Some(c);
    }
    let (a, z) = (tipo.rfind("(."), tipo.rfind(')'));
    if let (Some(a), Some(z)) = (a, z) {
        if z > a + 1 {
            let com = format!("{c}{}", &tipo[a + 1..z]);
            if existe(&com) {
                return Some(com);
            }
        }
    }
    None
}
fn trocar(h: isize, onde: RECT) {
    let hw = HWND(h as *mut _);
    // as páginas da folha nascem e se preenchem logo depois dela: tenta por até 1 s
    let mut b = Lido::default();
    for i in 0..12 {
        if !unsafe { IsWindow(hw).as_bool() } {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        b = ler(hw);
        if (!b.local.is_empty() && !b.nome.is_empty()) || b.unidade.is_some() || (b.varios > 1 && !b.local.is_empty()) {
            break;
        }
        if i == 3 {
            // a folha de um atalho abre na aba Atalho, sem o "Local:": pede a primeira aba (Geral), que só nasce quando
            // é mostrada (PSM_SETCURSEL, índice 0; passa entre processos por ser só números)
            unsafe {
                let _ = PostMessageW(hw, WM_USER + 101, WPARAM(0), LPARAM(0));
            }
        }
    }
    if let Some(l) = b.unidade.filter(|_| b.local.is_empty()) {
        // uma unidade: o Obter Informações do volume
        b.local = format!("{l}:\\");
        b.nome.clear();
    }
    let existe = |p: &str| std::path::Path::new(p).exists();
    if b.varios > 1 {
        // vários itens: um Obter Informações por item, como o Cmd+I do Finder (a seleção vem do Explorador de onde veio)
        let pasta = pasta_de_todos(&b.local);
        unsafe {
            let _ = comum::windows::Win32::System::Com::CoInitializeEx(None, comum::windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let sel = crate::semwin::selecao_provavel(|e| e.sel.len() == b.varios && pasta.as_ref().map_or(true, |p| e.sel.iter().all(|x| x.to_lowercase().starts_with(&p.to_lowercase()))));
        if let Some(e) = sel {
            let lista: Vec<String> = e.sel.into_iter().take(10).collect();
            let finder = format!("{}\\{}", shell::dir(), nomes::EXE_FINDER);
            shell::abrir(Some("open"), &finder, &format!("--info-arquivos \"{}\" {} {}", lista.join("|"), onde.left, onde.top), "", SW_SHOWNORMAL);
            unsafe {
                let _ = PostMessageW(hw, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            log!("propriedades: {} itens -> Obter Informações do Finder", lista.len());
            return;
        }
        log!("propriedades: {} itens, mas a seleção não foi achada", b.varios);
    }
    let Some(caminho) = caminho_de(&b.local, &b.nome, &b.tipo, existe) else {
        // não é um item só no disco: a do Windows volta
        unsafe {
            if IsWindow(hw).as_bool() {
                let _ = SetWindowPos(hw, None, onde.left, onde.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
        }
        log!("propriedades: sem caminho (local '{}', nome '{}'): fica a do Windows", b.local, b.nome);
        return;
    };
    let finder = format!("{}\\{}", shell::dir(), nomes::EXE_FINDER);
    shell::abrir(Some("open"), &finder, &format!("--info-arquivo \"{caminho}\" {} {}", onde.left, onde.top), "", SW_SHOWNORMAL);
    unsafe {
        let _ = PostMessageW(hw, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    log!("propriedades: {caminho} -> Obter Informações do Finder");
}
fn pegar(h: HWND) {
    {
        let mut g = VISTAS.lock().unwrap();
        let v = g.get_or_insert_with(HashSet::new);
        if v.len() > 64 {
            v.clear();
        }
        if !v.insert(h.0 as isize) {
            return;
        }
    }
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
        // fora da tela já (a troca acontece na thread)
        let _ = SetWindowPos(h, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
    let hh = h.0 as isize;
    std::thread::spawn(move || trocar(hh, r));
}
/// uma #32770 de primeiro nível apareceu (chamado pelo gancho da Executar, fora do evento): é a folha agora, ou olha de
/// novo por meio segundo numa thread (o título "x Properties" chega depois de a janela aparecer)
pub fn olhar(h: HWND) {
    if !ligado() {
        return;
    }
    let hh = h.0 as isize;
    std::thread::spawn(move || {
        let h = HWND(hh as *mut _);
        for _ in 0..25 {
            if !unsafe { IsWindow(h).as_bool() } {
                return;
            }
            if e_folha(h) {
                pegar(h);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn unidades() {
        assert_eq!(letra_de_unidade("Drive C:"), Some('C'));
        assert_eq!(letra_de_unidade("Unidade d:"), Some('D'));
        assert_eq!(letra_de_unidade("Location:"), None);
        assert_eq!(letra_de_unidade("C:"), None);
        let existe = |p: &str| p == "C:\\";
        assert_eq!(caminho_de("C:\\", "", "", existe), Some("C:".into()));
    }
    #[test]
    fn titulos() {
        assert!(titulo_de_propriedades("notas.txt Properties"));
        assert!(titulo_de_propriedades("Propriedades de notas.txt"));
        assert!(titulo_de_propriedades("notas.txt Propriedades"));
        assert!(!titulo_de_propriedades("Properties"));
        assert!(!titulo_de_propriedades("Run"));
        assert!(titulo_de_propriedades("Propiedades de notas.txt"));
        assert!(titulo_de_propriedades("Propriétés de notas.txt"));
        assert!(titulo_de_propriedades("Eigenschaften von notas.txt"));
        assert!(!titulo_de_propriedades("Eigenschaften von "));
    }
    #[test]
    fn caminho_com_extensao_escondida() {
        let existe = |p: &str| p == "C:\\Windows\\notepad.exe" || p == "C:\\Users\\x\\a.txt";
        assert_eq!(caminho_de("C:\\Windows", "notepad", "Application (.exe)", existe), Some("C:\\Windows\\notepad.exe".into()));
        assert_eq!(caminho_de("C:\\Users\\x\\", "a.txt", "Text Document (.txt)", existe), Some("C:\\Users\\x\\a.txt".into()));
        assert_eq!(caminho_de("", "a.txt", "", existe), None);
        assert_eq!(caminho_de("C:\\", "nada", "", existe), None);
    }
    #[test]
    fn varios_itens() {
        assert_eq!(quantos_itens("3 Files, 1 Folder"), 4);
        assert_eq!(quantos_itens("2 arquivos, 1 pasta"), 3);
        assert_eq!(quantos_itens("Drive C:"), 0);
        assert_eq!(pasta_de_todos("All in C:\\Users\\x\\Desktop"), Some("C:\\Users\\x\\Desktop".into()));
        assert_eq!(pasta_de_todos("Tudo em D:\\"), Some("D:\\".into()));
    }
}
