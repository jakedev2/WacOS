//! O conflito de nomes ao copiar ou mover, de qualquer programa que use as operações de arquivo do Windows, na
//! pergunta do Finder: "Já existe um item chamado “x” neste local." com Manter Ambos, Parar e Substituir (Ignorar à
//! esquerda) e "Aplicar a Todos" quando há vários. A resposta aperta os botões da janela do Windows (fora da tela) pela
//! UI Automation, sem depender do idioma:
//!  - "Substituir ou Ignorar Arquivos" (o bloco da janela de progresso, progresso.rs): IdTileKeepSource / KeepDest;
//!  - Manter Ambos, ou cada arquivo com a sua resposta: IdTileDecideForEach abre "N Conflitos de Arquivo" (uma #32770
//!    com uma caixa de marcar por lado e por arquivo); marcamos os lados como o Mac respondeu e apertamos Continuar;
//!  - o "Copiar Arquivo" antigo (#32770 com "Copiar e Substituir", "Não copiar", "Copiar, mas manter os dois",
//!    usado pelas pastas zip): o mesmo alerta, a resposta no botão dele.
//! Se algo não bater (outra versão do Windows, programa elevado), a janela do Windows volta para a tela.
//! `conflito_mac=0` desliga (volta a janela do Windows).
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{alertas, liquid, log, semwin, shell};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Escolha {
    Substituir,
    Ignorar,
    Ambos,
    Parar,
}
/// o que já foi respondido para o processo da cópia (o "Conflitos de Arquivo" que vem depois usa)
#[derive(Clone, Copy, Debug)]
enum Plano {
    /// a mesma resposta para todos
    Todos(Escolha),
    /// a primeira já respondida; as outras perguntam uma a uma
    CadaUm(Escolha),
}
static PLANOS: Mutex<Option<HashMap<u32, (Plano, Instant)>>> = Mutex::new(None);
static PERGUNTADOS: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

pub fn ligado() -> bool {
    shell::setting("conflito_mac", "1") != "0" && shell::setting("alertas_mac", "1") != "0" && !liquid::leopard()
}
fn pid_de(h: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    pid
}
fn guarda_plano(pid: u32, p: Plano) {
    let mut g = PLANOS.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    m.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(120));
    m.insert(pid, (p, Instant::now()));
}
fn pega_plano(pid: u32) -> Option<Plano> {
    let mut g = PLANOS.lock().unwrap();
    g.as_mut().and_then(|m| m.remove(&pid)).filter(|(_, t)| t.elapsed() < Duration::from_secs(120)).map(|(p, _)| p)
}
/// o nome entre aspas da frase ("The destination already has a file named “x”")
pub fn nome_entre_aspas(t: &str) -> Option<String> {
    let a = t.find(['"', '“'])?;
    let resto = &t[a + t[a..].chars().next()?.len_utf8()..];
    let b = resto.rfind(['"', '”'])?;
    (b > 0).then(|| resto[..b].to_string())
}
/// quantos conflitos a frase diz ("The destination has 3 files with the same names"); 1 se não diz
pub fn quantos(t: &str) -> usize {
    if nome_entre_aspas(t).is_some() {
        return 1;
    }
    let n: String = t.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    n.parse::<usize>().unwrap_or(1).max(1)
}
fn has(s_: &str, p: &str) -> bool {
    s_.to_lowercase().contains(&p.to_lowercase())
}

// ---------------------------------------------------------------- a pergunta do Mac (thread da interface)

/// monta e abre a pergunta, no alerta padrão do Shell (alertas::perguntar, o mesmo do Esvaziar Lixeira): Substituir
/// (o azul), Manter Ambos, Ignorar e Parar (Esc), empilhados como no Mac. `resto`: quantos conflitos ainda faltam além
/// deste (mostra o Aplicar a Todos)
fn pergunta_ui(nome: &str, mover: bool, resto: usize, f: Box<dyn FnOnce(Escolha, bool)>) -> bool {
    let titulo = if nome.is_empty() { tr("Já existe um item com este nome neste local.") } else { format!("{}{nome}{}", tr("Já existe um item chamado “"), tr("” neste local.")) };
    let texto = if mover { tr("Deseja substituí-lo pelo que você está movendo?") } else { tr("Deseja substituí-lo pelo que você está copiando?") };
    let mut opcoes = Vec::new();
    if resto > 0 {
        opcoes.push(alertas::Opcao { texto: format!("{} ({})", tr("Aplicar a Todos"), resto + 1), marcado: false, radio: false });
    }
    // a ordem da lista é a das respostas abaixo
    let p = alertas::Pergunta {
        titulo,
        info: texto,
        botoes: vec![(tr("Manter Ambos"), 0), (tr("Parar"), 0), (tr("Substituir"), 0), (tr("Ignorar"), 0)],
        padrao: 2,
        cancelar: Some(1),
        opcoes,
        icone: format!("doc:{}", if nome.is_empty() { "x.txt" } else { nome }),
        ..Default::default()
    };
    let mut f = Some(f);
    alertas::perguntar(
        p,
        HWND::default(),
        None,
        Box::new(move |b, marc| {
            let todos = marc.first().copied().unwrap_or(false);
            let esc = match b {
                0 => Escolha::Ambos,
                2 => Escolha::Substituir,
                3 => Escolha::Ignorar,
                _ => Escolha::Parar,
            };
            if let Some(f) = f.take() {
                f(esc, todos);
            }
        }),
        None,
    )
}
/// a mesma pergunta pedida de uma thread: espera a resposta (None: não deu para perguntar)
fn pergunta_da_thread(nome: String, mover: bool, resto: usize) -> Option<(Escolha, bool)> {
    let (tx, rx) = mpsc::channel::<Option<(Escolha, bool)>>();
    let tx2 = tx.clone();
    shell::na_interface(Box::new(move || {
        let tx3 = tx2.clone();
        let ok = pergunta_ui(&nome, mover, resto, Box::new(move |e, t| {
            let _ = tx3.send(Some((e, t)));
        }));
        if !ok {
            let _ = tx2.send(None);
        }
    }));
    drop(tx);
    rx.recv_timeout(Duration::from_secs(1800)).ok().flatten()
}

// ---------------------------------------------------------------- 1. o bloco "Substituir ou Ignorar" (progresso.rs)

/// o bloco de conflito da janela de progresso (lido por progresso.rs). true: a pergunta do Mac está cuidando (a janela
/// do Windows fica fora da tela); false: a do Windows volta
pub fn pergunta(win: isize, tile: &str, texto: &str, item: &str, start: &str) -> bool {
    if !ligado() {
        return false;
    }
    let chave = format!("{win}|{tile}|{texto}|{item}");
    {
        let mut g = PERGUNTADOS.lock().unwrap();
        let m = g.get_or_insert_with(HashMap::new);
        if let Some(t) = m.get(&chave) {
            // já perguntado: se a resposta não pegou em 4 s, a do Windows volta (rede de segurança)
            return t.elapsed() < Duration::from_secs(4);
        }
        if alertas::aberto() {
            return false;
        }
        if m.len() > 200 {
            m.clear();
        }
        m.insert(chave.clone(), Instant::now() + Duration::from_secs(3600));
    }
    let nome = nome_entre_aspas(texto).unwrap_or_else(|| item.to_string());
    let mover = has(start, "Moving") || has(start, "Movendo") || has(start, "Mover");
    let n = quantos(texto);
    let pid = pid_de(HWND(win as *mut _));
    let (tile2, ch) = (tile.to_string(), chave.clone());
    let ok = pergunta_ui(
        &if n > 1 { String::new() } else { nome.clone() },
        mover,
        n.saturating_sub(1),
        Box::new(move |e, todos| {
            if let Some(m) = PERGUNTADOS.lock().unwrap().as_mut() {
                m.insert(ch, Instant::now());
            }
            let todos = todos || n <= 1;
            let botao = match (e, todos) {
                (Escolha::Parar, _) => "eltCancelButton",
                (Escolha::Substituir, true) => "IdTileKeepSource",
                (Escolha::Ignorar, true) => "IdTileKeepDest",
                (Escolha::Ambos, true) => {
                    guarda_plano(pid, Plano::Todos(Escolha::Ambos));
                    "IdTileDecideForEach"
                }
                (e, false) => {
                    guarda_plano(pid, Plano::CadaUm(e));
                    "IdTileDecideForEach"
                }
            };
            log!("conflito: {e:?} (todos: {todos}) -> {botao}");
            crate::progresso::comando(win, &tile2, botao);
        }),
    );
    if !ok {
        if let Some(m) = PERGUNTADOS.lock().unwrap().as_mut() {
            m.remove(&chave);
        }
        return false;
    }
    log!("conflito: \"{nome}\" ({n}) na pergunta do Finder");
    true
}

// ---------------------------------------------------------------- 2. as #32770: "Conflitos de Arquivo" e o "Copiar Arquivo" antigo

/// uma #32770 apareceu (semwin.rs): numa thread, vê se é uma das duas e responde pela pergunta do Mac
pub fn olhar(h: HWND) {
    if !ligado() {
        return;
    }
    let exe = semwin::exe_de(h);
    // as operações de arquivo do Windows rodam no Explorer e em qualquer programa (dllhost, o próprio app)
    if exe.is_empty() {
        return;
    }
    let hh = h.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        trata(HWND(hh as *mut _));
        CoUninitialize();
    });
}
struct El {
    e: IUIAutomationElement,
    nome: String,
    tipo: UIA_CONTROLTYPE_ID,
}
unsafe fn elementos(uia: &IUIAutomation, h: HWND) -> Vec<El> {
    let mut v = Vec::new();
    let Ok(root) = uia.ElementFromHandle(h) else { return v };
    let Ok(cond) = uia.CreateTrueCondition() else { return v };
    let Ok(cache) = uia.CreateCacheRequest() else { return v };
    for p in [UIA_NamePropertyId, UIA_ControlTypePropertyId] {
        let _ = cache.AddProperty(p);
    }
    let Ok(arr) = root.FindAllBuildCache(TreeScope_Descendants, &cond, &cache) else { return v };
    for i in 0..arr.Length().unwrap_or(0) {
        let Ok(e) = arr.GetElement(i) else { continue };
        let nome = e.CachedName().map(|b| b.to_string()).unwrap_or_default();
        let tipo = e.CachedControlType().unwrap_or_default();
        v.push(El { e, nome, tipo });
    }
    v
}
unsafe fn aperta(e: &IUIAutomationElement) -> bool {
    if let Ok(inv) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
        return inv.Invoke().is_ok();
    }
    if let Ok(lp) = e.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
        return lp.DoDefaultAction().is_ok();
    }
    false
}
unsafe fn marcar(e: &IUIAutomationElement, on: bool) {
    let Ok(t) = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) else { return };
    for _ in 0..2 {
        let st = t.CurrentToggleState().unwrap_or(ToggleState_Off);
        if (st == ToggleState_On) == on {
            return;
        }
        let _ = t.Toggle();
    }
}
fn eh_continuar(n: &str) -> bool {
    let l = n.to_lowercase().replace('&', "");
    ["continue", "continuar", "continuer", "fortsetzen", "weiter", "continua", "kontynuuj", "продолжить", "devam", "继续", "繼續", "続行", "계속"].iter().any(|p| l == *p || l.starts_with(p))
}
fn eh_substituir(n: &str) -> bool {
    let l = n.to_lowercase();
    l.contains("replace") || l.contains("substituir") || l.contains("reemplazar") || l.contains("remplacer") || l.contains("ersetzen") || l.contains("sostituisci")
}
fn eh_ambos(n: &str) -> bool {
    let l = n.to_lowercase();
    l.contains("keep both") || l.contains("manter os dois") || l.contains("manter ambos") || l.contains("conservar ambos") || l.contains("conserver les deux") || l.contains("beide")
}
fn eh_nao(n: &str) -> bool {
    let l = n.to_lowercase();
    l.starts_with("don't") || l.starts_with("don’t") || l.starts_with("não ") || l.starts_with("no ") || l.starts_with("ne pas") || l.starts_with("nicht")
}
fn eh_mover(n: &str) -> bool {
    let l = n.to_lowercase();
    l.contains("move") || l.contains("mover") || l.contains("déplacer") || l.contains("verschieben")
}
unsafe fn trata(h: HWND) {
    let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return };
    // os controles da DirectUI nascem um instante depois da janela
    let mut els = Vec::new();
    for _ in 0..8 {
        if !IsWindow(h).as_bool() {
            return;
        }
        els = elementos(&uia, h);
        if els.len() > 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    let caixas: Vec<&El> = els.iter().filter(|e| e.tipo == UIA_CheckBoxControlTypeId).collect();
    let continuar = els.iter().find(|e| e.tipo == UIA_ButtonControlTypeId && eh_continuar(&e.nome));
    let substituir = els.iter().find(|e| (e.tipo == UIA_ButtonControlTypeId || e.tipo == UIA_HyperlinkControlTypeId) && eh_substituir(&e.nome) && !eh_ambos(&e.nome));
    let ambos = els.iter().find(|e| (e.tipo == UIA_ButtonControlTypeId || e.tipo == UIA_HyperlinkControlTypeId) && eh_ambos(&e.nome));
    if caixas.len() >= 4 && continuar.is_some() {
        conflitos_de_arquivo(h, &els, &caixas, continuar.unwrap());
    } else if let (Some(s_), Some(a)) = (substituir, ambos) {
        copiar_arquivo(h, &els, s_, a);
    }
}
/// "N Conflitos de Arquivo": duas caixas no alto (todos de um lado, todos do outro) e um par por arquivo
unsafe fn conflitos_de_arquivo(h: HWND, els: &[El], caixas: &[&El], continuar: &El) {
    let pid = pid_de(h);
    let plano = pega_plano(pid);
    let pares = (caixas.len() - 2) / 2;
    if pares == 0 || (caixas.len() - 2) % 2 != 0 {
        log!("conflito: \"Conflitos de Arquivo\" com {} caixas; fica a do Windows", caixas.len());
        return;
    }
    if semwin::tira_da_tela(h).is_none() {
        return;
    }
    // o nome de cada arquivo: o da caixa da esquerda do par, ou o primeiro texto depois dela
    let nome_do_par = |k: usize| -> String {
        let c = caixas[2 + 2 * k];
        if !c.nome.trim().is_empty() {
            return c.nome.trim().to_string();
        }
        let i = els.iter().position(|e| e.e.as_raw() == c.e.as_raw()).unwrap_or(0);
        els.iter().skip(i + 1).find(|e| e.tipo == UIA_TextControlTypeId && !e.nome.trim().is_empty()).map(|e| e.nome.trim().to_string()).unwrap_or_default()
    };
    let mover = els.iter().any(|e| eh_mover(&e.nome));
    let mut respostas: Vec<Escolha> = Vec::with_capacity(pares);
    let mut todos: Option<Escolha> = match plano {
        Some(Plano::Todos(e)) => Some(e),
        _ => None,
    };
    for k in 0..pares {
        if let Some(e) = todos {
            respostas.push(e);
            continue;
        }
        if k == 0 {
            if let Some(Plano::CadaUm(e)) = plano {
                respostas.push(e);
                continue;
            }
        }
        match pergunta_da_thread(nome_do_par(k), mover, pares - k - 1) {
            None => {
                semwin::devolve(h);
                return;
            }
            Some((Escolha::Parar, _)) => {
                let _ = PostMessageW(h, WM_COMMAND, WPARAM(IDCANCEL.0 as usize), LPARAM(0));
                log!("conflito: parado no \"Conflitos de Arquivo\"");
                return;
            }
            Some((e, t)) => {
                respostas.push(e);
                if t {
                    todos = Some(e);
                }
            }
        }
        if !IsWindow(h).as_bool() {
            return;
        }
    }
    // os lados de cada arquivo: Substituir = só o que chega; Ignorar = só o que está lá; Manter Ambos = os dois
    if let Some(e) = todos.filter(|_| respostas.iter().all(|r| Some(*r) == todos)) {
        let (a, b) = lados(e);
        marcar(&caixas[0].e, a);
        marcar(&caixas[1].e, b);
    }
    for (k, e) in respostas.iter().enumerate() {
        let (a, b) = lados(*e);
        marcar(&caixas[2 + 2 * k].e, a);
        marcar(&caixas[3 + 2 * k].e, b);
    }
    std::thread::sleep(Duration::from_millis(60));
    let ok = aperta(&continuar.e);
    log!("conflito: \"Conflitos de Arquivo\" respondido ({pares} arquivo(s), continuar {})", if ok { "ok" } else { "falhou" });
    std::thread::sleep(Duration::from_millis(1500));
    if IsWindow(h).as_bool() && IsWindowVisible(h).as_bool() {
        semwin::devolve(h); // o Windows pediu mais alguma coisa (nenhum lado marcado...): a dele volta
    }
}
fn lados(e: Escolha) -> (bool, bool) {
    match e {
        Escolha::Substituir => (true, false),
        Escolha::Ignorar => (false, true),
        _ => (true, true),
    }
}
/// o "Copiar Arquivo"/"Mover Arquivo" antigo (pastas zip): Copiar e Substituir, Não copiar, Copiar mas manter os dois
unsafe fn copiar_arquivo(h: HWND, els: &[El], substituir: &El, ambos: &El) {
    let nao = els.iter().find(|e| (e.tipo == UIA_ButtonControlTypeId || e.tipo == UIA_HyperlinkControlTypeId) && eh_nao(&e.nome));
    let marca = els.iter().find(|e| e.tipo == UIA_CheckBoxControlTypeId);
    let resto = marca.filter(|m| m.nome.chars().any(|c| c.is_ascii_digit())).map(|m| quantos(&m.nome)).unwrap_or(0);
    let nome = els.iter().filter(|e| e.tipo == UIA_TextControlTypeId).find_map(|e| nome_entre_aspas(&e.nome)).unwrap_or_default();
    let mover = eh_mover(&substituir.nome);
    if semwin::tira_da_tela(h).is_none() {
        return;
    }
    let Some((e, todos)) = pergunta_da_thread(nome.clone(), mover, resto) else {
        semwin::devolve(h);
        return;
    };
    if !IsWindow(h).as_bool() {
        return;
    }
    if let Some(m) = marca {
        marcar(&m.e, todos);
    }
    let ok = match e {
        Escolha::Substituir => aperta(&substituir.e),
        Escolha::Ambos => aperta(&ambos.e),
        Escolha::Ignorar => nao.is_some_and(|n| aperta(&n.e)),
        Escolha::Parar => PostMessageW(h, WM_COMMAND, WPARAM(IDCANCEL.0 as usize), LPARAM(0)).is_ok(),
    };
    log!("conflito: \"Copiar Arquivo\" \"{nome}\" -> {e:?} ({})", if ok { "ok" } else { "falhou" });
    if !ok {
        semwin::devolve(h);
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn frases() {
        assert_eq!(nome_entre_aspas("The destination already has a file named \"a.txt\""), Some("a.txt".into()));
        assert_eq!(nome_entre_aspas("O destino já tem um arquivo chamado “b.png”"), Some("b.png".into()));
        assert_eq!(quantos("The destination has 3 files with the same names"), 3);
        assert_eq!(quantos("The destination already has a file named \"a 2.txt\""), 1);
        assert!(eh_continuar("Continue") && eh_continuar("&Continuar"));
        assert!(eh_substituir("Copy and Replace") && eh_ambos("Copy, but keep both files") && eh_nao("Don't copy"));
    }
}
