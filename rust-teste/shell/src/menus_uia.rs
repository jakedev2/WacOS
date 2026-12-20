//! Os menus que os apps desenham pela WinUI/XAML (o menu de contexto do Explorador do Windows 11, os MenuFlyout do
//! Bloco de Notas, Terminal, Fotos...) no menu do Mac, como menus.rs faz com os #32768. Eles não têm HMENU: a UI
//! Automation avisa quando um abre (UIA_MenuOpenedEventId, numa thread MTA só dela), lemos os itens (MenuItem e os
//! botões da faixa de cima do menu do Explorador; submenus abertos e fechados pelo ExpandCollapse), o popup original sai
//! da tela e o menu do Mac (comum::ctxmenu) aparece no mesmo lugar. O escolhido é apertado no original (Invoke, Toggle
//! ou Expand); sem escolha, o original fecha com Esc. Os menus das páginas do Chromium (Chrome, Edge, Electron) ficam
//! como estão. `menus_uia=0` desliga.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use comum::ctxmenu::{self, Item};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

use crate::{liquid, log, semwin, shell};

/// lendo um menu (os submenus que abrimos para ler também avisam: esses não contam)
static LENDO: AtomicBool = AtomicBool::new(false);
static INICIADO: AtomicBool = AtomicBool::new(false);
static MEU_PID: AtomicU32 = AtomicU32::new(0);

pub fn ligado() -> bool {
    shell::setting("menus_uia", "1") != "0" && shell::setting("menus_mac", "1") != "0" && !liquid::leopard()
}
/// liga a escuta (semwin.rs, na subida do Shell)
pub fn iniciar() {
    if INICIADO.swap(true, Ordering::SeqCst) {
        return;
    }
    MEU_PID.store(std::process::id(), Ordering::SeqCst);
    std::thread::Builder::new()
        .name("menus-uia".into())
        .spawn(|| unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return };
            let Ok(raiz) = uia.GetRootElement() else { return };
            let h: IUIAutomationEventHandler = Ouvinte.into();
            if uia.AddAutomationEventHandler(UIA_MenuOpenedEventId, &raiz, TreeScope_Subtree, None, &h).is_err() {
                log!("menus_uia: a UI Automation não deixou ouvir os menus");
                return;
            }
            log!("menus_uia: ouvindo os menus WinUI/XAML");
            // a thread fica viva (a UI Automation chama o ouvinte nas threads dela)
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        })
        .ok();
}
#[implement(IUIAutomationEventHandler)]
struct Ouvinte;
impl IUIAutomationEventHandler_Impl for Ouvinte_Impl {
    fn HandleAutomationEvent(&self, sender: Option<&IUIAutomationElement>, _eventid: UIA_EVENT_ID) -> Result<()> {
        let Some(menu) = sender else { return Ok(()) };
        if LENDO.load(Ordering::SeqCst) || !ligado() {
            return Ok(());
        }
        let menu = menu.clone();
        // nada de esperar dentro do aviso: uma thread por menu
        let ptr = Agil(menu);
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let p = ptr;
            trata(&p.0);
            CoUninitialize();
        });
        Ok(())
    }
}
/// os elementos da UI Automation são ágeis (servem em qualquer thread MTA)
struct Agil(IUIAutomationElement);
unsafe impl Send for Agil {}

/// processos dos menus que não são nossos para trocar (páginas do Chromium/Firefox)
fn de_fora(exe: &str) -> bool {
    ["chrome.exe", "msedge.exe", "brave.exe", "opera.exe", "vivaldi.exe", "firefox.exe", "code.exe", "discord.exe", "slack.exe", "spotify.exe", "teams.exe", "ms-teams.exe", "msedgewebview2.exe"].contains(&exe)
}
#[derive(Clone)]
struct ItemLido {
    nome: String,
    atalho: String,
    sep: bool,
    ativo: bool,
    marcado: Option<bool>,
    filhos: Vec<ItemLido>,
    sub: bool,
    el: Option<Agil>,
}
impl Clone for Agil {
    fn clone(&self) -> Self {
        Agil(self.0.clone())
    }
}
unsafe fn le_itens(uia: &IUIAutomation, menu: &IUIAutomationElement, nivel: u32) -> Vec<ItemLido> {
    let mut v = Vec::new();
    let Ok(cond) = uia.CreateTrueCondition() else { return v };
    let Ok(arr) = menu.FindAll(TreeScope_Descendants, &cond) else { return v };
    for i in 0..arr.Length().unwrap_or(0).min(120) {
        let Ok(e) = arr.GetElement(i) else { continue };
        let tipo = e.CurrentControlType().unwrap_or_default();
        if tipo == UIA_SeparatorControlTypeId {
            if v.last().is_some_and(|x: &ItemLido| !x.sep) {
                v.push(ItemLido { nome: String::new(), atalho: String::new(), sep: true, ativo: false, marcado: None, filhos: Vec::new(), sub: false, el: None });
            }
            continue;
        }
        if tipo != UIA_MenuItemControlTypeId && tipo != UIA_ButtonControlTypeId {
            continue;
        }
        // só os filhos diretos deste menu (um item de submenu aberto pertence ao submenu)
        if let Ok(walker) = uia.ControlViewWalker() {
            let mut pai = walker.GetParentElement(&e).ok();
            let mut ok = false;
            for _ in 0..6 {
                let Some(p) = pai.clone() else { break };
                if uia.CompareElements(&p, menu).map(|b| b.as_bool()).unwrap_or(false) {
                    ok = true;
                    break;
                }
                let t = p.CurrentControlType().unwrap_or_default();
                if t == UIA_MenuItemControlTypeId || t == UIA_MenuControlTypeId {
                    break;
                }
                pai = walker.GetParentElement(&p).ok();
            }
            if !ok {
                continue;
            }
        }
        let nome = e.CurrentName().map(|b| b.to_string()).unwrap_or_default();
        if nome.trim().is_empty() {
            continue;
        }
        let atalho = e.CurrentAcceleratorKey().map(|b| b.to_string()).unwrap_or_default();
        let ativo = e.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true);
        let marcado = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).ok().and_then(|t| t.CurrentToggleState().ok()).map(|s_| s_ == ToggleState_On);
        let ec = e.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId).ok();
        let sub = ec.as_ref().is_some_and(|x| x.CurrentExpandCollapseState().map(|s_| s_ != ExpandCollapseState_LeafNode).unwrap_or(false)) && tipo == UIA_MenuItemControlTypeId;
        let mut filhos = Vec::new();
        if sub && nivel < 1 && ativo {
            // abre o submenu (fora da tela, junto com o menu) só para ler os itens e fecha
            if let Some(ec) = &ec {
                if ec.Expand().is_ok() {
                    std::thread::sleep(Duration::from_millis(120));
                    filhos = le_submenu(uia, &e, nivel + 1);
                    let _ = ec.Collapse();
                }
            }
        }
        v.push(ItemLido { nome, atalho, sep: false, ativo, marcado, filhos, sub, el: Some(Agil(e)) });
    }
    while v.last().is_some_and(|x| x.sep) {
        v.pop();
    }
    v
}
/// os itens do submenu de `item` (o Menu que nasceu filho dele, ou o primeiro Menu novo da janela)
unsafe fn le_submenu(uia: &IUIAutomation, item: &IUIAutomationElement, nivel: u32) -> Vec<ItemLido> {
    let Ok(c) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_MenuControlTypeId.0)) else { return Vec::new() };
    if let Ok(m) = item.FindFirst(TreeScope_Descendants, &c) {
        return le_itens(uia, &m, nivel);
    }
    Vec::new()
}
fn para_ctx(v: &[ItemLido], prox: &mut i32, ids: &mut Vec<(i32, Agil, bool)>) -> Vec<Item> {
    let mut out = Vec::new();
    for it in v {
        if it.sep {
            out.push(Item::sep());
            continue;
        }
        let mut m = Item::new(&it.nome, 0).disabled(!it.ativo).checked(it.marcado.unwrap_or(false));
        if !it.atalho.is_empty() {
            m = m.shortcut(&it.atalho);
        }
        if !it.filhos.is_empty() {
            m = m.sub(para_ctx(&it.filhos, prox, ids));
        } else if let Some(el) = &it.el {
            *prox += 1;
            m.id = *prox;
            ids.push((*prox, el.clone(), it.sub));
        }
        out.push(m);
    }
    out
}
unsafe fn trata(menu: &IUIAutomationElement) {
    let pid = menu.CurrentProcessId().unwrap_or(0) as u32;
    if pid == 0 || pid == MEU_PID.load(Ordering::SeqCst) {
        return;
    }
    let fw = menu.CurrentFrameworkId().map(|b| b.to_string()).unwrap_or_default();
    // os #32768 (Win32) já são de menus.rs; Chromium e companhia ficam
    if fw.eq_ignore_ascii_case("Win32") || fw.eq_ignore_ascii_case("Chrome") || fw.eq_ignore_ascii_case("Gecko") {
        return;
    }
    if de_fora(&semwin::exe_do_pid(pid)) {
        return;
    }
    let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return };
    let r = menu.CurrentBoundingRectangle().unwrap_or_default();
    // a janela do popup (a que sai da tela): a do próprio menu ou a de cima que tiver HWND
    let mut janela = menu.CurrentNativeWindowHandle().unwrap_or_default();
    if janela.0.is_null() {
        let p = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
        janela = WindowFromPoint(p);
        janela = GetAncestor(janela, GA_ROOT);
    }
    LENDO.store(true, Ordering::SeqCst);
    let itens = le_itens(&uia, menu, 0);
    LENDO.store(false, Ordering::SeqCst);
    if itens.iter().filter(|i| !i.sep).count() == 0 {
        return;
    }
    let mut ids = Vec::new();
    let mut prox = 0;
    let ctx = para_ctx(&itens, &mut prox, &mut ids);
    // o popup sai da tela (o menu do Mac aparece no mesmo lugar)
    let mut antes = RECT::default();
    let movido = !janela.0.is_null() && GetWindowRect(janela, &mut antes).is_ok() && GetWindowThreadProcessId(janela, None) != 0 && {
        let mut wpid = 0u32;
        GetWindowThreadProcessId(janela, Some(&mut wpid));
        wpid == pid && SetWindowPos(janela, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_ok()
    };
    let dono_app = GetForegroundWindow();
    let (tx, rx) = mpsc::channel::<i32>();
    let ponto = POINT { x: r.left, y: r.top };
    shell::na_interface(Box::new(move || {
        let escolhido = ctxmenu::show_items(shell::msg_wnd(), ponto, &ctx);
        let _ = tx.send(escolhido);
    }));
    let escolhido = rx.recv_timeout(Duration::from_secs(600)).unwrap_or(0);
    if !dono_app.0.is_null() {
        shell::traz_pra_frente(dono_app);
    }
    let alvo = ids.iter().find(|(i, _, _)| *i == escolhido);
    match alvo {
        Some((_, el, sub)) => {
            let e = &el.0;
            let ok = if let Ok(inv) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                inv.Invoke().is_ok()
            } else if let Ok(t) = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                t.Toggle().is_ok()
            } else if *sub {
                e.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId).and_then(|x| x.Expand()).is_ok()
            } else if let Ok(lp) = e.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) {
                lp.DoDefaultAction().is_ok()
            } else {
                false
            };
            log!("menus_uia: item {escolhido} ({})", if ok { "ok" } else { "não apertou" });
        }
        None => {
            // nada escolhido: o original fecha como fecharia com Esc
            std::thread::sleep(Duration::from_millis(40));
            let t = [
                INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_ESCAPE, dwExtraInfo: shell::KEY_MARK, ..Default::default() } } },
                INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_ESCAPE, dwFlags: KEYEVENTF_KEYUP, dwExtraInfo: shell::KEY_MARK, ..Default::default() } } },
            ];
            SendInput(&t, std::mem::size_of::<INPUT>() as i32);
        }
    }
    // se o popup continuar aberto (o menu não fechou), ele volta para onde estava
    if movido {
        std::thread::sleep(Duration::from_millis(600));
        if IsWindow(janela).as_bool() && IsWindowVisible(janela).as_bool() {
            let _ = SetWindowPos(janela, None, antes.left, antes.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }
}
