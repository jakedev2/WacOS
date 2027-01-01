//! progresso.cpp: a janela de progresso do Finder (copiar, mover, apagar, expandir...) no lugar da do Windows. A
//! "OperationStatusWindow" aparece em qualquer programa que use as operações de arquivo do Windows; quando ela aparece,
//! sai da tela, uma thread lê os blocos dela pela UI Automation (eltTile1..N: "Copying N items from X to Y", "44%
//! complete", tempo e itens restantes, botões) e nós desenhamos a janela do Mac, todas as operações empilhadas numa só,
//! com o (x) de parar e a pausa (os botões apertam os da original: Invoke). Perguntas no meio (substituir, pular...)
//! viram o alerta do Mac (alertas::perguntar; o conflito de nomes, a pergunta do Finder de conflito_windows.rs): "o arquivo está aberto em outro programa", "acesso negado à pasta de
//! destino", caminho comprido demais, disco cheio e as outras interrupções (o texto do eltInterruptDescription, os
//! botões eltInterrupt*Btn, a caixa "fazer isto para todos"); a resposta aperta o botão do bloco (Invoke). Com outro
//! alerta na tela, ou se a resposta não pegar em 3 s, a janela do Windows volta. `progresso_mac=0` desliga.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{alertas, anim, apps, backdrop, liquid, log, shell, ui};

const WM_PG_SHOWN: u32 = WM_APP + 90;
const WM_PG_SNAP: u32 = WM_APP + 91;
const WM_PG_FRAME: u32 = WM_APP + 92;

fn golden() -> bool {
    liquid::golden()
}
fn ww() -> f32 {
    if golden() {
        404.0
    } else {
        452.0
    }
}
fn row_h() -> f32 {
    if golden() {
        56.0
    } else {
        68.0
    }
}
fn pad() -> f32 {
    if golden() {
        22.0
    } else {
        16.0
    }
}
fn icon() -> f32 {
    if golden() {
        32.0
    } else {
        38.0
    }
}
fn btn() -> f32 {
    if golden() {
        11.0
    } else {
        16.0
    }
}
#[derive(Clone, Copy, PartialEq, Default)]
enum Kind {
    Copy,
    Move,
    Delete,
    Extract,
    Compress,
    #[default]
    Other,
}
/// um bloco (operação) da janela do Windows, como a thread leu
#[derive(Clone, Default)]
struct Tile {
    win: isize,
    id: String,
    start: String,
    from: String,
    to: String,
    group: String,
    summary: String,
    time: String,
    remaining: String,
    item: String,
    pause_name: String,
    interrupted: bool,
    /// "Substituir ou Ignorar" (IdTileKeepSource/IdTileKeepDest): vira o alerta do Mac com conflito_mac=1
    conflito: bool,
    /// "The destination already has a file named "x"" (para tirar o nome)
    conflito_texto: String,
    /// outra interrupção (arquivo aberto, acesso negado, caminho comprido, disco cheio...): o texto, os botões (id,
    /// nome, com o foco) e as caixas de seleção (id, nome, marcada)
    perg_texto: String,
    perg_btns: Vec<(String, String, bool)>,
    perg_checks: Vec<(String, String, bool)>,
}
struct WinSnap {
    h: isize,
    visible: bool,
    interrupted: bool,
    tiles: Vec<Tile>,
}
/// o que desenhamos por operação
#[derive(Clone, Default)]
struct Row {
    win: isize,
    id: String,
    kind: Kind,
    line1: String,
    line2: String,
    /// -1: ainda calculando (barra indeterminada)
    pct: f32,
    shown: f32,
    paused: bool,
    can_pause: bool,
}
struct Cmd {
    win: isize,
    tile: String,
    /// o id do botão do bloco; "toggle:<id>" muda a caixa de seleção
    button: String,
}
#[derive(Default)]
struct Shared {
    saved: HashMap<isize, RECT>,
    track: BTreeSet<isize>,
    hidden: HashSet<isize>,
    cmds: Vec<Cmd>,
}
static SH: Mutex<Option<Shared>> = Mutex::new(None);
fn sh<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    f(SH.lock().unwrap().get_or_insert_with(Shared::default))
}
static WAKE: AtomicIsize = AtomicIsize::new(0);
static QUIT: AtomicBool = AtomicBool::new(false);
static WND: AtomicIsize = AtomicIsize::new(0);

#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    glass: bool,
    in_glass: bool,
    visible: bool,
    dismissed: bool,
    closing: bool,
    open_at: f64,
    close_at: f64,
    s: ui::GpuSurface,
    hook: HWINEVENTHOOK,
    hook_fg: HWINEVENTHOOK,
    /// GitHub #199: as operações do próprio Shell (Lixeira da mesa e do Dock), que o gancho acima pula
    hook_proprio: HWINEVENTHOOK,
    loc_hooks: BTreeMap<u32, HWINEVENTHOOK>,
    rows: Vec<Row>,
    seen: HashSet<String>,
    /// 0 = fechar; 1 + 2i = pausar a linha i; 2 + 2i = parar a linha i
    hover: i32,
    press: i32,
    /// onde o usuário deixou a janela
    pos: Option<POINT>,
    /// centro da janela do Windows (a primeira vez)
    anchor: Option<POINT>,
    last_fg: HWND,
    sem_blocos: HashMap<isize, u32>,
    foco_tentado: HashMap<isize, u32>,
    foto: bool,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { hover: -1, press: -1, ..Default::default() })
}
fn sc() -> f32 {
    if s().foto {
        ui::foto_scale()
    } else {
        ui::scale(s().wnd)
    }
}
fn tahoe() -> bool {
    liquid::on()
}
fn title_h() -> f32 {
    if tahoe() {
        32.0
    } else {
        28.0
    }
}
fn radius() -> f32 {
    if golden() {
        16.0
    } else if tahoe() {
        22.0
    } else {
        10.0
    }
}
fn panel_h() -> f32 {
    title_h() + s().rows.len().max(1) as f32 * row_h() + 6.0
}
fn has(s_: &str, p: &str) -> bool {
    s_.to_lowercase().contains(&p.to_lowercase())
}
fn starts(s_: &str, p: &str) -> bool {
    s_.to_lowercase().starts_with(&p.to_lowercase())
}
fn hw(k: isize) -> HWND {
    HWND(k as *mut _)
}

// ---------------------------------------------------------------- thread da UI Automation (travar aqui não trava o Shell)
unsafe fn find_by_id(uia: &IUIAutomation, inn: &IUIAutomationElement, id: &str) -> Option<IUIAutomationElement> {
    let v = VARIANT::from(BSTR::from(id));
    let c = uia.CreatePropertyCondition(UIA_AutomationIdPropertyId, &v).ok()?;
    inn.FindFirst(TreeScope_Descendants, &c).ok()
}
unsafe fn invoke(e: &IUIAutomationElement) {
    if let Ok(inv) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
        let _ = inv.Invoke();
    }
}
unsafe fn run_cmd(uia: &IUIAutomation, c: &Cmd) {
    if !IsWindow(hw(c.win)).as_bool() {
        return;
    }
    let Ok(root) = uia.ElementFromHandle(hw(c.win)) else { return };
    if let Some(id) = c.button.strip_prefix("toggle:") {
        // a caixa "fazer isto para todos" de uma interrupção
        if let Some(e) = find_by_id(uia, &root, &c.tile).and_then(|t| find_by_id(uia, &t, id)) {
            if let Ok(t) = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                let _ = t.Toggle();
            }
        }
        return;
    }
    let mut b = find_by_id(uia, &root, &c.tile).and_then(|t| find_by_id(uia, &t, &c.button));
    // "Parar" na pergunta de substituir: o bloco do conflito não tem o eltCancelButton. Procura na janela toda e, sem
    // ele, fecha a janela do Windows (fechar = cancelar a operação)
    let parar = c.button == "eltCancelButton";
    if b.is_none() && parar {
        b = find_by_id(uia, &root, &c.button);
    }
    if let Some(b) = &b {
        invoke(b);
    } else if parar {
        let _ = PostMessageW(hw(c.win), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    log!("progresso: {} em {} ({})", c.button, c.tile, if b.is_some() { "ok" } else if parar { "não achou; janela fechada" } else { "não achou" });
}
/// botões da barra de título da janela (sem id; o nome muda com o idioma do Windows)
fn botao_da_barra(id: &str, name: &str) -> bool {
    if !id.is_empty() {
        return false;
    }
    matches!(
        name.trim().to_lowercase().as_str(),
        "minimize" | "maximize" | "close" | "restore"
            | "minimizar" | "maximizar" | "fechar" | "restaurar"
            | "cerrar" | "restablecer"
            | "schließen" | "minimieren" | "maximieren" | "wiederherstellen"
            | "fermer" | "réduire" | "agrandir" | "restaurer"
            | "chiudi" | "riduci a icona" | "ingrandisci" | "ripristina"
            | "закрыть" | "свернуть" | "развернуть" | "восстановить"
            | "zamknij" | "minimalizuj" | "maksymalizuj" | "przywróć"
            | "kapat" | "simge durumuna küçült" | "ekranı kapla" | "önceki boyut"
            | "닫기" | "최소화" | "최대화" | "이전 크기로 복원"
            | "閉じる" | "最小化" | "最大化" | "元に戻す"
            | "关闭" | "向下还原" | "關閉" | "還原"
            | "sluiten" | "đóng"
    )
}
fn eh_botao_de_interrupcao(id: &str, name: &str) -> bool {
    !["eltCancelButton", "Minimize", "Maximize", "Close", "Restore", "SmallIcon"].contains(&id) && !botao_da_barra(id, name)
}
fn deve_expandir_detalhes(ja_expandiu: bool, expand_state_collapsed: Option<bool>, viu_detalhes: bool, nome: &str) -> bool {
    if ja_expandiu {
        return false;
    }
    if let Some(collapsed) = expand_state_collapsed {
        return collapsed;
    }
    let l = nome.trim().to_lowercase();
    if matches!(
        l.as_str(),
        "more details"
            | "mais detalhes"
            | "más detalles"
            | "più dettagli"
            | "plus de détails"
            | "mehr details"
            | "meer details"
            | "подробнее"
            | "자세히"
            | "詳細"
            | "详细信息"
            | "詳細資訊"
    ) {
        return true;
    }
    if matches!(
        l.as_str(),
        "fewer details"
            | "menos detalhes"
            | "menos detalles"
            | "meno dettagli"
            | "moins de détails"
            | "weniger details"
            | "minder details"
            | "кратко"
            | "간단히"
            | "詳細を非表示"
            | "隐藏详细信息"
            | "隱藏詳細資訊"
    ) {
        return false;
    }
    !viu_detalhes
}
unsafe fn read(uia: &IUIAutomation, cache: &IUIAutomationCacheRequest, all: &IUIAutomationCondition, h: isize, expanded: &mut HashSet<isize>, ditos: &mut HashSet<String>) -> WinSnap {
    let mut s_ = WinSnap { h, visible: IsWindowVisible(hw(h)).as_bool(), interrupted: false, tiles: Vec::new() };
    if !s_.visible {
        return s_;
    }
    let Ok(root) = uia.ElementFromHandle(hw(h)) else { return s_ };
    let mut display_btn: Option<(IUIAutomationElement, String)> = None;
    let mut saw_details = false;
    if let Ok(arr) = root.FindAllBuildCache(TreeScope_Descendants, all, cache) {
        for i in 0..arr.Length().unwrap_or(0) {
            let Ok(e) = arr.GetElement(i) else { continue };
            let name = e.CachedName().map(|b| b.to_string()).unwrap_or_default();
            let id = e.CachedAutomationId().map(|b| b.to_string()).unwrap_or_default();
            if id == "eltDisplayModeBtn" {
                display_btn = Some((e, name));
            } else if id.starts_with("eltTile") {
                let mut cur = Tile { win: h, id: id.clone(), interrupted: has(&name, "Interrupted") || has(&name, "Interrompid"), group: name, ..Default::default() };
                // Lê só os descendentes deste bloco para que botões da barra de título (ex.: "Cerrar") não virem interrupção
                if let Ok(kids) = e.FindAllBuildCache(TreeScope_Descendants, all, cache) {
                    for j in 0..kids.Length().unwrap_or(0) {
                        let Ok(k) = kids.GetElement(j) else { continue };
                        let name = k.CachedName().map(|b| b.to_string()).unwrap_or_default();
                        let id = k.CachedAutomationId().map(|b| b.to_string()).unwrap_or_default();
                        let ty = k.CachedControlType().unwrap_or_default();
                        match id.as_str() {
                            "eltStartText" => cur.start = name,
                            "eltFirstLocation" => cur.from = name,
                            "eltSecondLocation" => cur.to = name,
                            "eltSummary" => cur.summary = name,
                            "eltTimeRemaining" | "eltItemsRemaining" | "eltItemName" => {
                                if !name.is_empty() {
                                    saw_details = true;
                                }
                                match id.as_str() {
                                    "eltTimeRemaining" => cur.time = name,
                                    "eltItemsRemaining" => cur.remaining = name,
                                    _ => cur.item = name,
                                }
                            }
                            "eltPauseButton" => cur.pause_name = name,
                            "eltInterruptDescription" => {
                                cur.interrupted = true;
                                cur.perg_texto = name;
                            }
                            _ if id.starts_with("eltInterrupt") => cur.interrupted = true,
                            "IdTileKeepSource" => {
                                cur.interrupted = true;
                                cur.conflito = true;
                            }
                            "IdTileKeepDest" | "IdTileDecideForEach" => cur.interrupted = true,
                            _ if ty == UIA_CheckBoxControlTypeId && !name.is_empty() => {
                                let on = k.GetCachedPropertyValue(UIA_ToggleToggleStatePropertyId).ok().and_then(|v| i32::try_from(&v).ok()) == Some(1);
                                cur.perg_checks.push((id.clone(), name, on));
                            }
                            // a frase com o nome do arquivo em conflito
                            _ if ty == UIA_TextControlTypeId && (name.contains('"') || name.contains('“')) => cur.conflito_texto = name,
                            // qualquer outro botão dentro do bloco é uma pergunta (substituir, pular...)
                            _ if ty == UIA_ButtonControlTypeId && eh_botao_de_interrupcao(&id, &name) => {
                                cur.interrupted = true;
                                if ditos.insert(format!("{id}|{name}")) {
                                    log!("progresso: botão de pergunta id='{id}' nome='{name}'");
                                }
                                if !name.is_empty() && !cur.conflito {
                                    cur.perg_btns.push((id.clone(), name, k.CachedHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false)));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                s_.tiles.push(cur);
            }
        }
    }
    if let Some((btn, name)) = display_btn {
        let collapsed = btn
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .ok()
            .and_then(|p| p.CurrentExpandCollapseState().ok())
            .map(|st| st == ExpandCollapseState_Collapsed);
        if deve_expandir_detalhes(expanded.contains(&h), collapsed, saw_details, &name) {
            invoke(&btn);
        }
        expanded.insert(h);
    }
    s_.interrupted = s_.tiles.iter().any(|t| t.interrupted);
    s_
}

#[cfg(test)]
#[test]
fn expandir_detalhes_independe_do_idioma() {
    assert!(deve_expandir_detalhes(false, Some(true), true, "anything"));
    assert!(!deve_expandir_detalhes(false, Some(false), false, "More details"));
    assert!(!deve_expandir_detalhes(true, Some(true), false, "More details"));
    assert!(deve_expandir_detalhes(false, None, false, "Più dettagli"));
    assert!(deve_expandir_detalhes(false, None, false, "Mehr Details"));
    assert!(deve_expandir_detalhes(false, None, false, "More details"));
    assert!(!deve_expandir_detalhes(false, None, false, "Meno dettagli"));
    assert!(!deve_expandir_detalhes(false, None, false, "Fewer details"));
    assert!(deve_expandir_detalhes(false, None, false, "Unknown locale label"));
    assert!(!deve_expandir_detalhes(false, None, true, "Unknown locale label"));
}
fn worker() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: Option<IUIAutomation> = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        let mut cache = None;
        let mut all = None;
        if let Some(u) = &uia {
            if let Ok(c) = u.CreateCacheRequest() {
                for p in [UIA_NamePropertyId, UIA_AutomationIdPropertyId, UIA_ControlTypePropertyId, UIA_HasKeyboardFocusPropertyId, UIA_ToggleToggleStatePropertyId] {
                    let _ = c.AddProperty(p);
                }
                cache = Some(c);
            }
            all = u.CreateTrueCondition().ok();
        }
        let mut expanded = HashSet::new();
        let mut ditos = HashSet::new();
        while !QUIT.load(Ordering::SeqCst) {
            let (Some(u), Some(c), Some(a)) = (&uia, &cache, &all) else { break };
            let (cmds, wins) = sh(|x| {
                let cmds = std::mem::take(&mut x.cmds);
                x.track.retain(|w_| IsWindow(hw(*w_)).as_bool());
                (cmds, x.track.iter().copied().collect::<Vec<_>>())
            });
            expanded.retain(|w_| wins.contains(w_));
            for cm in &cmds {
                run_cmd(u, cm);
            }
            let snap: Vec<WinSnap> = wins.iter().map(|&h| read(u, c, a, h, &mut expanded, &mut ditos)).collect();
            let b = Box::into_raw(Box::new(snap));
            if PostMessageW(hw(WND.load(Ordering::SeqCst)), WM_PG_SNAP, WPARAM(0), LPARAM(b as isize)).is_err() {
                drop(Box::from_raw(b));
            }
            WaitForSingleObject(HANDLE(WAKE.load(Ordering::SeqCst) as *mut _), if wins.is_empty() { 2000 } else { 300 });
        }
        CoUninitialize();
    }
}
/// aperta um botão de um bloco da janela do Windows (pela thread da UI Automation); usado também por
/// conflito_windows.rs (a pergunta de substituir do Finder)
pub(crate) fn comando(win: isize, tile: &str, button: &str) {
    command(win, tile, button);
}
fn command(win: isize, tile: &str, button: &str) {
    sh(|x| x.cmds.push(Cmd { win, tile: tile.to_string(), button: button.to_string() }));
    unsafe {
        let _ = SetEvent(HANDLE(WAKE.load(Ordering::SeqCst) as *mut _));
    }
}
// ---------------------------------------------------------------- a janela do Windows: fora da tela enquanto só mostra progresso
fn off_screen(r: &RECT) -> bool {
    r.right <= unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) } - 100
}
/// a janela do Windows vem com o foco do teclado; fora da tela, as teclas iriam para ela: o foco volta para quem pediu a
/// operação (a dona) ou para a janela que estava na frente
fn focus_away(h: HWND) {
    let st = s();
    unsafe {
        if GetForegroundWindow() != h {
            return;
        }
        let mut to = GetWindow(h, GW_OWNER).unwrap_or_default();
        if to.0.is_null() || !IsWindowVisible(to).as_bool() {
            to = st.last_fg;
        }
        if to.0.is_null() || !IsWindow(to).as_bool() || !IsWindowVisible(to).as_bool() {
            return;
        }
        let ft = GetWindowThreadProcessId(h, None);
        let me = GetCurrentThreadId();
        let att = ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        let mut ok = SetForegroundWindow(to).as_bool();
        if att {
            let _ = AttachThreadInput(me, ft, false);
        }
        // o truque do Alt (o mesmo do Dock), no máximo a cada 2 s por janela
        let t = st.foco_tentado.entry(h.0 as isize).or_insert(0);
        if !ok && GetTickCount().wrapping_sub(*t) > 2000 {
            *t = GetTickCount();
            shell::libera_frente();
            ok = SetForegroundWindow(to).as_bool();
            log!("progresso: foco de volta pelo Alt ({})", if ok { "ok" } else { "falhou" });
        }
    }
}
fn hide_original(h: HWND) {
    let mut r = RECT::default();
    unsafe {
        if GetWindowRect(h, &mut r).is_err() {
            return;
        }
    }
    let k = h.0 as isize;
    let st = s();
    sh(|x| unsafe {
        if !off_screen(&r) {
            // janelas de cópia que já fecharam saem da lista (um HWND reaproveitado herdava a posição velha)
            x.saved.retain(|w_, _| IsWindow(hw(*w_)).as_bool());
            x.saved.insert(k, r);
            // também na própria janela: um Shell encerrado à força não a devolve; o novo lê daqui
            let _ = SetPropW(h, w!("ShellProgressoX"), HANDLE((r.left + 40000) as isize as *mut _));
            let _ = SetPropW(h, w!("ShellProgressoY"), HANDLE((r.top + 40000) as isize as *mut _));
            if st.anchor.is_none() && IsWindowVisible(h).as_bool() {
                st.anchor = Some(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 });
            }
            let xx = GetSystemMetrics(SM_XVIRTUALSCREEN) - (r.right - r.left) - 4000;
            let _ = SetWindowPos(h, None, xx, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        } else if !x.saved.contains_key(&k) {
            // já estava fora da tela sem posição guardada aqui: escondida por um Shell anterior encerrado à força
            let (px, py) = (GetPropW(h, w!("ShellProgressoX")), GetPropW(h, w!("ShellProgressoY")));
            let (ww_, hh) = (r.right - r.left, r.bottom - r.top);
            let (x0, y0) = if !px.is_invalid() && !py.is_invalid() {
                (px.0 as isize as i32 - 40000, py.0 as isize as i32 - 40000)
            } else {
                // sem a marca: no meio do monitor principal
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi);
                ((mi.rcWork.left + mi.rcWork.right - ww_) / 2, (mi.rcWork.top + mi.rcWork.bottom - hh) / 2)
            };
            x.saved.insert(k, RECT { left: x0, top: y0, right: x0 + ww_, bottom: y0 + hh });
        }
        x.hidden.insert(k);
    });
    focus_away(h);
}
/// título de quando ela só mostra progresso ("44% complete", "Calculating..."); outro título é pergunta
fn progress_title(h: HWND) -> bool {
    let mut t = [0u16; 128];
    let n = unsafe { GetWindowTextW(h, &mut t) };
    let s_ = String::from_utf16_lossy(&t[..n.max(0) as usize]);
    s_.is_empty() || s_.contains('%') || ["Progress", "Progresso", "Calculating", "Calculando", "Preparing", "Preparando", "Discovering", "Descobrindo"].iter().any(|p| starts(&s_, p))
}
fn show_original(h: HWND, front: bool) {
    let k = h.0 as isize;
    sh(|x| unsafe {
        x.hidden.remove(&k);
        let Some(sv) = x.saved.get(&k).copied() else { return };
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() || !off_screen(&r) {
            return;
        }
        let f = SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | if front { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOZORDER };
        let _ = SetWindowPos(h, if front { HWND_TOP } else { HWND::default() }, sv.left, sv.top, 0, 0, f);
        if front {
            let _ = SetForegroundWindow(h);
        }
    });
}
// ---------------------------------------------------------------- textos do Mac a partir dos do Windows (inglês ou português)
fn kind_of(start: &str) -> Kind {
    if starts(start, "Copying") || starts(start, "Copiando") {
        Kind::Copy
    } else if starts(start, "Moving") || starts(start, "Movendo") {
        Kind::Move
    } else if ["Deleting", "Excluindo", "Recycling", "Reciclando"].iter().any(|p| starts(start, p)) {
        Kind::Delete
    } else if starts(start, "Extracting") || starts(start, "Extraindo") {
        Kind::Extract
    } else if starts(start, "Compressing") || starts(start, "Compactando") {
        Kind::Compress
    } else {
        Kind::Other
    }
}
/// "48,124" de "Copying 48,124 items from "
fn count_of(start: &str) -> String {
    let Some(i) = start.find(|c: char| c.is_ascii_digit()) else { return String::new() };
    let rest = &start[i..];
    let j = rest.find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.' || c == ' ' || c == '\u{a0}')).unwrap_or(rest.len());
    rest[..j].trim_end().to_string()
}
/// "About 3 minutes" do Windows em inglês vira "Cerca de 3 minutos" com o idioma em português
fn time_text(t: &str) -> String {
    if !comum::idioma::pt() {
        return t.to_string();
    }
    let mut s_ = t.to_string();
    for (a, b) in [("About ", "Cerca de "), (" and ", " e "), ("seconds", "segundos"), ("second", "segundo"), ("minutes", "minutos"), ("minute", "minuto"), ("hours", "horas"), ("hour", "hora"), ("days", "dias"), ("day", "dia")] {
        if !s_.contains(b) {
            s_ = s_.replace(a, b);
        }
    }
    s_
}
fn fmt1(f: &str, a: &str) -> String {
    tr(f).replacen("%ls", a, 1)
}
fn fmt2(f: &str, a: &str, b: &str) -> String {
    tr(f).replacen("%ls", a, 1).replacen("%ls", b, 1)
}
fn make_row(t: &Tile) -> Row {
    let mut r = Row { win: t.win, id: t.id.clone(), kind: kind_of(&t.start), pct: -1.0, ..Default::default() };
    let n = count_of(&t.start);
    let what = if n == "1" && !t.item.is_empty() { format!("{}{}{}", tr("“"), t.item, tr("”")) } else { fmt1("%ls itens", &n) };
    r.line1 = match r.kind {
        Kind::Copy if t.to.is_empty() => fmt1("Copiando %ls", &what),
        Kind::Copy => fmt2("Copiando %ls para “%ls”", &what, &t.to),
        Kind::Move if t.to.is_empty() => fmt1("Movendo %ls", &what),
        Kind::Move => fmt2("Movendo %ls para “%ls”", &what, &t.to),
        Kind::Delete if t.from.is_empty() => fmt1("Apagando %ls", &what),
        Kind::Delete => fmt2("Apagando %ls de “%ls”", &what, &t.from),
        Kind::Extract if t.to.is_empty() => fmt1("Expandindo “%ls”", &t.from),
        Kind::Extract => fmt2("Expandindo “%ls” para “%ls”", &t.from, &t.to),
        Kind::Compress => fmt1("Comprimindo %ls", &what),
        Kind::Other => {
            // operação que não conhecemos: o texto do Windows
            let mut l = format!("{}{}", t.start, t.from);
            if !t.to.is_empty() {
                l += &format!(" → {}", t.to);
            }
            if l.is_empty() {
                t.group.clone()
            } else {
                l
            }
        }
    };
    // porcentagem: "44% complete"
    if let Some(pc) = t.summary.find('%') {
        let digits: String = t.summary[..pc].chars().rev().take_while(|c| c.is_ascii_digit()).collect::<Vec<_>>().into_iter().rev().collect();
        if let Ok(v) = digits.parse::<f32>() {
            r.pct = (v / 100.0).clamp(0.0, 1.0);
        }
    }
    r.can_pause = !t.pause_name.is_empty();
    r.paused = ["Resume", "Retomar", "Continuar"].iter().any(|p| has(&t.pause_name, p)) || has(&t.group, "Paused") || has(&t.group, "Pausad");
    // "26,764 (509 MB)" -> "509 MB"
    let mut left = t.remaining.clone();
    if let (Some(a), Some(z)) = (left.find('('), left.rfind(')')) {
        if z > a {
            left = left[a + 1..z].to_string();
        }
    }
    let calculating = r.pct < 0.0 || t.time.is_empty() || has(&t.time, "Calculat") || has(&t.time, "Calculand");
    r.line2 = if r.paused {
        if left.is_empty() {
            tr("Pausado")
        } else {
            fmt1("Pausado — faltam %ls", &left)
        }
    } else if calculating {
        if r.pct > 0.0 {
            if left.is_empty() {
                t.summary.clone()
            } else {
                fmt1("Faltam %ls", &left)
            }
        } else {
            tr(match r.kind {
                Kind::Copy => "Preparando para copiar…",
                Kind::Move => "Preparando para mover…",
                Kind::Delete => "Preparando para apagar…",
                _ => "Preparando…",
            })
        }
    } else if left.is_empty() {
        time_text(&t.time)
    } else {
        fmt2("Faltam %ls — %ls", &left, &time_text(&t.time))
    };
    r
}
fn title() -> String {
    let rows = &s().rows;
    let Some(k) = rows.first().map(|r| r.kind) else { return tr("Copiar") };
    if rows.iter().any(|r| r.kind != k) {
        return tr("Progresso");
    }
    tr(match k {
        Kind::Copy => "Copiar",
        Kind::Move => "Mover",
        Kind::Delete => "Apagar",
        Kind::Extract => "Expandir",
        Kind::Compress => "Comprimir",
        Kind::Other => "Progresso",
    })
}
// ---------------------------------------------------------------- desenho
fn close_rect() -> RectF {
    let (cy, d, x) = (title_h() / 2.0, if tahoe() { 14.0 } else { 12.0 }, if golden() { 9.0 } else { 13.0 });
    rf(x, cy - d / 2.0, x + d, cy + d / 2.0)
}
fn stop_rect(i: usize) -> RectF {
    let b = btn();
    if golden() {
        let y = title_h() + i as f32 * row_h() + 23.5;
        return rf(ww() - 14.0 - b, y - b / 2.0, ww() - 14.0, y + b / 2.0);
    }
    let y = title_h() + i as f32 * row_h() + 31.0;
    rf(ww() - pad() - b, y - b / 2.0, ww() - pad(), y + b / 2.0)
}
fn pause_rect(i: usize) -> RectF {
    let r = stop_rect(i);
    rf(r.left - btn() - 8.0, r.top, r.left - 8.0, r.bottom)
}
fn inn(r: &RectF, x: f32, y: f32) -> bool {
    x >= r.left - 3.0 && x < r.right + 3.0 && y >= r.top - 3.0 && y < r.bottom + 3.0
}
fn hit_test(x: f32, y: f32) -> i32 {
    if inn(&close_rect(), x, y) {
        return 0;
    }
    for (i, r) in s().rows.iter().enumerate() {
        if r.can_pause && inn(&pause_rect(i), x, y) {
            return 1 + 2 * i as i32;
        }
        if inn(&stop_rect(i), x, y) {
            return 2 + 2 * i as i32;
        }
    }
    -1
}
fn trimmed(size: f32, wt: DWRITE_FONT_WEIGHT, a: DWRITE_TEXT_ALIGNMENT) -> IDWriteTextFormat {
    let tf = ui::format(size, wt, false, a);
    unsafe {
        let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
        if let Ok(sign) = ui::dw().CreateEllipsisTrimmingSign(&tf) {
            let _ = tf.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign);
        }
    }
    tf
}
unsafe fn txt(dc: &ID2D1DeviceContext, s_: &str, tf: &IDWriteTextFormat, r: RectF, br: &ID2D1SolidColorBrush) {
    dc.DrawText(&w(s_), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
unsafe fn paint_on(dc: &ID2D1DeviceContext) {
    let st = s();
    let (h, w_) = (panel_h(), ww());
    let (dark, th, gg) = (ui::dark(), tahoe(), golden());
    let r_ = radius();
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else { return };
    if st.foto {
        backdrop::foto_vidro(dc, rf(0.0, 0.0, w_, h), r_, tint(dark, th, gg));
    } else if !st.glass {
        br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.97) } else { col(0.95, 0.95, 0.96, 0.97) });
        dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), r_, r_), &br);
    }
    if gg {
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.10) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, w_ - 0.5, h - 0.5), r_ - 0.5, r_ - 0.5), &br, 1.0, None);
    } else if th {
        liquid::rim0(&rt, rf(0.0, 0.0, w_, h), r_, dark);
    } else {
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.14) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, w_ - 0.5, h - 0.5), r_ - 0.5, r_ - 0.5), &br, 1.0, None);
    }
    let text = if dark { col(1.0, 1.0, 1.0, 0.90) } else { col(0.0, 0.0, 0.0, 0.85) };
    let gray = if dark { col(1.0, 1.0, 1.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.50) };
    // barra de título: fechar (vermelho), os outros dois apagados, e o título no meio
    let c_ = close_rect();
    let (d, gap) = (c_.right - c_.left, if th { 9.0 } else { 8.0 });
    for k in 0..3 {
        let e = ell(pt(c_.left + d / 2.0 + k as f32 * (d + gap), (c_.top + c_.bottom) / 2.0), d / 2.0, d / 2.0);
        br.SetColor(&if k == 0 {
            comum::semaforo::close()
        } else if gg && k == 1 {
            col(0.996, 0.737, 0.18, 1.0) // macOS 27: minimizar aceso, zoom apagado
        } else if dark {
            col(1.0, 1.0, 1.0, 0.16)
        } else {
            col(0.0, 0.0, 0.0, 0.13)
        });
        dc.FillEllipse(&e, &br);
        comum::semaforo::gloss(&rt, e.point, d / 2.0, &br);
        if k == 0 {
            br.SetColor(&col(0.75, 0.2, 0.18, 0.6));
            dc.DrawEllipse(&ell(e.point, d / 2.0 - 0.25, d / 2.0 - 0.25), &br, 0.5, None);
            if st.hover == 0 {
                // o "x" aparece com o mouse em cima, como no Mac
                br.SetColor(&col(0.30, 0.0, 0.0, 0.8));
                let q = d * 0.2;
                draw_strokes(dc, &br, &[(pt(e.point.x - q, e.point.y - q), pt(e.point.x + q, e.point.y + q)), (pt(e.point.x - q, e.point.y + q), pt(e.point.x + q, e.point.y - q))], 1.2, None);
            }
        }
    }
    if !gg {
        // macOS 27: sem título
        let tt = trimmed(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = tt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.80) } else { col(0.0, 0.0, 0.0, 0.75) });
        txt(dc, &title(), &tt, rf(90.0, 0.0, w_ - 90.0, title_h()), &br);
    }
    let t1 = trimmed(12.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let t2 = trimmed(if gg { 13.0 } else { 11.0 }, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let accent = if dark { crate::ui::destaque_ou(col(0.04, 0.52, 1.0, 1.0)) } else { crate::ui::destaque_ou(col(0.0, 0.48, 1.0, 1.0)) };
    let now = (anim::now() / 1000.0) as f32;
    let (pd, ic_sz, rh, bt) = (pad(), icon(), row_h(), btn());
    for (i, r) in st.rows.iter().enumerate() {
        let y = title_h() + i as f32 * rh;
        if i > 0 {
            // divisória entre as operações
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.09) });
            dc.FillRectangle(&rf(pd + ic_sz + 12.0, y, w_ - pd, y + 1.0 / sc().max(1.0)), &br);
        }
        let ic = if gg { rf(pd, y + 8.0, pd + ic_sz, y + 8.0 + ic_sz) } else { rf(pd, y + 14.0, pd + ic_sz, y + 14.0 + ic_sz) };
        if r.kind == Kind::Delete {
            ui::draw_trash(&rt, ic, true);
        } else {
            ui::draw_folder(&rt, ic, 0);
        }
        let x0 = if gg { 62.0 } else { pd + ic_sz + 12.0 };
        let xr = (if r.can_pause { pause_rect(i).left } else { stop_rect(i).left }) - 10.0;
        br.SetColor(&text);
        txt(dc, &r.line1, &t1, if gg { rf(x0, y + 4.0, w_ - 14.0, y + 20.0) } else { rf(x0, y + 9.0, w_ - pd, y + 26.0) }, &br);
        // barra fina do Mac: trilho cinza e o azul crescendo (calculando: um pedaço indo e voltando)
        let bh = if gg { 8.0 } else if th { 6.0 } else { 5.0 };
        let by = if gg { y + 23.5 - bh / 2.0 } else { y + 31.0 - bh / 2.0 };
        let track = rf(x0, by, xr, by + bh);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.10) });
        dc.FillRoundedRectangle(&rr(track, bh / 2.0, bh / 2.0), &br);
        br.SetColor(&if r.paused { gray } else { accent });
        let tw = track.right - track.left;
        if r.pct < 0.0 && !r.paused {
            let seg = tw * 0.25;
            let u = ((now * 2.6).sin() + 1.0) / 2.0;
            let a = track.left + u * (tw - seg);
            dc.FillRoundedRectangle(&rr(rf(a, by, a + seg, by + bh), bh / 2.0, bh / 2.0), &br);
        } else if r.shown > 0.0 {
            let wf = bh.max(tw * r.shown);
            dc.FillRoundedRectangle(&rr(rf(track.left, by, track.left + wf, by + bh), bh / 2.0, bh / 2.0), &br);
        }
        br.SetColor(&gray);
        txt(dc, &r.line2, &t2, if gg { rf(x0, y + 33.0, w_ - 14.0, y + 51.0) } else { rf(x0, y + 40.0, w_ - pd, y + 56.0) }, &br);
        // pausar/continuar e parar: círculos cinza com o desenho branco (o "xmark.circle.fill" do Mac)
        for b in (if r.can_pause { 0 } else { 1 })..2 {
            let rc = if b == 0 { pause_rect(i) } else { stop_rect(i) };
            let id = if b == 0 { 1 + 2 * i as i32 } else { 2 + 2 * i as i32 };
            let c = pt((rc.left + rc.right) / 2.0, (rc.top + rc.bottom) / 2.0);
            let rad = bt / 2.0;
            let k = if st.press == id { 0.62 } else if st.hover == id { 0.52 } else { 0.40 };
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, k * 0.9) } else { col(0.0, 0.0, 0.0, k * 0.85) });
            dc.FillEllipse(&ell(c, rad, rad), &br);
            br.SetColor(&if dark { col(0.12, 0.12, 0.13, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
            if b == 1 {
                let q = rad * 0.38;
                draw_strokes(dc, &br, &[(pt(c.x - q, c.y - q), pt(c.x + q, c.y + q)), (pt(c.x - q, c.y + q), pt(c.x + q, c.y - q))], 1.6, None);
            } else if r.paused {
                // continuar: triângulo
                if let Ok(g) = ui::d2d().CreatePathGeometry() {
                    if let Ok(sk) = g.Open() {
                        sk.BeginFigure(pt(c.x - rad * 0.28, c.y - rad * 0.42), D2D1_FIGURE_BEGIN_FILLED);
                        sk.AddLine(pt(c.x + rad * 0.45, c.y));
                        sk.AddLine(pt(c.x - rad * 0.28, c.y + rad * 0.42));
                        sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                        let _ = sk.Close();
                        dc.FillGeometry(&g, &br, None);
                    }
                }
            } else {
                // pausar: duas barrinhas
                let (bw, bhh) = (rad * 0.22, rad * 0.42);
                dc.FillRectangle(&rf(c.x - bw * 1.9, c.y - bhh, c.x - bw * 0.6, c.y + bhh), &br);
                dc.FillRectangle(&rf(c.x + bw * 0.6, c.y - bhh, c.x + bw * 1.9, c.y + bhh), &br);
            }
        }
    }
}
fn tint(dark: bool, th: bool, gg: bool) -> Cor {
    if gg {
        if dark {
            col(0.17, 0.17, 0.17, 0.98)
        } else {
            col(1.0, 1.0, 1.0, 0.98) // macOS 27: janela opaca
        }
    } else if dark {
        col(0.15, 0.15, 0.16, if th { 0.62 } else { 0.84 })
    } else {
        col(0.95, 0.95, 0.96, if th { 0.55 } else { 0.80 })
    }
}
fn paint() {
    let st = s();
    if !st.visible {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((ww() * k).round() as i32, (panel_h() * k).round() as i32);
    if st.glass && !st.foto {
        backdrop::set_pieces(st.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: radius() * k, ..Default::default() }], tint(ui::dark(), tahoe(), golden()), 30.0);
    }
    let gdc = if st.glass && !st.foto { backdrop::content_begin(st.back, wpx, hpx, k) } else { None };
    st.in_glass = gdc.is_some();
    let dc = match gdc {
        Some(d) => d,
        None => {
            let Some(d) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
            d
        }
    };
    unsafe { paint_on(&dc) };
    if st.in_glass {
        backdrop::content_end(st.back);
    } else {
        ui::gpu_end(&mut st.s);
    }
    motion();
}
fn motion() {
    let st = s();
    if st.foto {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((ww() * k).round() as f32, (panel_h() * k).round() as f32);
    let mo = anim::painel(!st.closing, st.open_at, st.close_at, anim::now());
    if st.in_glass {
        backdrop::fade(st.back, mo.fade, mo.scale, wpx / 2.0, hpx / 2.0);
    } else {
        ui::gpu_motion(&st.s, mo.scale, wpx / 2.0, hpx / 2.0, mo.fade);
        if st.glass {
            backdrop::fade(st.back, mo.fade, mo.scale, wpx / 2.0, hpx / 2.0);
        }
    }
}
fn animating() -> bool {
    let st = s();
    if !st.visible {
        return false;
    }
    st.closing || !anim::panel_in(anim::now() - st.open_at).done || st.rows.iter().any(|r| (r.pct < 0.0 && !r.paused) || (r.pct >= 0.0 && (r.shown - r.pct).abs() > 0.002))
}
fn tick() {
    for r in s().rows.iter_mut() {
        if r.pct >= 0.0 {
            r.shown += (r.pct - r.shown) * 0.18; // a barra anda macio entre as leituras
        }
    }
    ui::frame_clock(s().wnd, WM_PG_FRAME, animating());
}
/// tamanho e lugar: a janela cresce para baixo, mantendo o topo
fn place(first: bool) {
    let st = s();
    let k = sc();
    let (wpx, hpx) = ((ww() * k).round() as i32, (panel_h() * k).round() as i32);
    unsafe {
        if first {
            let (x, y) = match st.pos {
                Some(p) => (p.x, p.y),
                None => {
                    let mut c = st.anchor.unwrap_or_default();
                    if st.anchor.is_none() {
                        let _ = GetCursorPos(&mut c);
                    }
                    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                    let _ = GetMonitorInfoW(MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY), &mut mi);
                    if st.anchor.is_none() {
                        c = POINT { x: (mi.rcWork.left + mi.rcWork.right) / 2, y: mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top) / 3 };
                    }
                    let x = (c.x - wpx / 2).clamp(mi.rcWork.left, (mi.rcWork.right - wpx).max(mi.rcWork.left));
                    let y = (c.y - (row_h() * k).round() as i32).clamp(mi.rcWork.top, (mi.rcWork.bottom - hpx).max(mi.rcWork.top));
                    (x, y)
                }
            };
            let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
            let _ = SetWindowPos(st.back, st.wnd, x, y, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = ShowWindow(st.wnd, SW_SHOWNA);
        } else {
            let mut r = RECT::default();
            let _ = GetWindowRect(st.wnd, &mut r);
            if r.bottom - r.top == hpx && r.right - r.left == wpx {
                return;
            }
            let _ = SetWindowPos(st.wnd, None, 0, 0, wpx, hpx, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = SetWindowPos(st.back, None, 0, 0, wpx, hpx, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}
fn open() {
    let st = s();
    st.visible = true;
    st.closing = false;
    st.open_at = anim::now();
    place(true);
    paint();
    tick();
}
fn close(by_user: bool) {
    let st = s();
    if !st.visible || st.closing {
        return;
    }
    if by_user {
        st.dismissed = true;
    }
    st.closing = true;
    st.close_at = anim::now();
    ui::frame_clock(st.wnd, WM_PG_FRAME, true);
}
fn hide_now() {
    let st = s();
    st.visible = false;
    st.closing = false;
    ui::frame_clock(st.wnd, WM_PG_FRAME, false);
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    st.hover = -1;
    st.press = -1;
}
/// leitura nova da thread: linhas, janelas do Windows para esconder ou devolver
/// conflito -> quando foi respondido (0: alerta ainda aberto)
static PERGUNTADOS: Global<Option<HashMap<String, u32>>> = Global::new(None);
fn perguntados() -> &'static mut HashMap<String, u32> {
    PERGUNTADOS.get().get_or_insert_with(HashMap::new)
}
/// o nome entre aspas da frase do conflito ("The destination already has a file named “x”")
fn nome_entre_aspas(t: &str) -> Option<String> {
    let a = t.find(['"', '“'])?;
    let resto = &t[a + t[a..].chars().next()?.len_utf8()..];
    let b = resto.rfind(['"', '”'])?;
    (b > 0).then(|| resto[..b].to_string())
}
/// "Substituir ou Ignorar" do Windows no alerta do Mac (conflito_mac=1): Substituir (azul), Parar e Ignorar. A resposta
/// aperta o botão do bloco na janela do Windows (que continua fora da tela) pela UI Automation. Cada conflito pergunta
/// uma vez; com outro alerta na tela, ou se a resposta não pegar em 3 s, a janela do Windows volta, como antes.
/// Porte de 363c1c8 (branch nativo, testado na VM).
fn pergunta_do_mac(sn: &WinSnap) -> bool {
    let Some(t) = sn.tiles.iter().find(|x| x.conflito) else { return false };
    if shell::setting("conflito_mac", "0") != "1" || shell::setting("alertas_mac", "1") == "0" || crate::liquid::leopard() {
        return false;
    }
    let chave = format!("{}|{}|{}|{}", sn.h, t.id, t.conflito_texto, t.item);
    if let Some(&quando) = perguntados().get(&chave) {
        // respondido há mais de 3 s e a pergunta continua: a resposta não pegou; a do Windows volta (rede de segurança)
        return !(quando != 0 && unsafe { GetTickCount() }.wrapping_sub(quando) > 3000);
    }
    let nome = nome_entre_aspas(&t.conflito_texto).unwrap_or_else(|| t.item.clone());
    let mover = has(&t.start, "Moving") || has(&t.start, "Movendo");
    let titulo = if nome.is_empty() { tr("Já existe um item com este nome neste local.") } else { format!("{}{nome}{}", tr("Já existe um item chamado “"), tr("” neste local.")) };
    let info = if mover { tr("Deseja substituí-lo pelo que você está movendo?") } else { tr("Deseja substituí-lo pelo que você está copiando?") };
    let (win, tile, ch) = (t.win, t.id.clone(), chave.clone());
    let ok = alertas::escolher(
        &titulo,
        &info,
        &tr("Substituir"),
        &tr("Parar"),
        &tr("Ignorar"),
        Box::new(move |r| {
            perguntados().insert(ch, unsafe { GetTickCount() }.max(1));
            command(win, &tile, if r == 1 { "IdTileKeepSource" } else if r == 2 { "IdTileKeepDest" } else { "eltCancelButton" });
        }),
        &format!("doc:{nome}"),
    );
    if !ok {
        return false;
    }
    if perguntados().len() > 200 {
        perguntados().clear();
    }
    perguntados().insert(chave, 0);
    log!("progresso: conflito \"{nome}\" no alerta do Mac");
    true
}
/// o bloco de conflito vai para conflito_windows.rs (Manter Ambos, Aplicar a Todos); sem ele, o alerta antigo
fn pergunta_do_finder(sn: &WinSnap) -> bool {
    if let Some(t) = sn.tiles.iter().find(|x| x.conflito) {
        if crate::conflito_windows::pergunta(t.win, &t.id, &t.conflito_texto, &t.item, &t.start) {
            return true;
        }
    }
    pergunta_do_mac(sn)
}
/// as outras interrupções da cópia (o arquivo está aberto em outro programa, acesso negado à pasta de destino, caminho
/// comprido demais, disco cheio...) no alerta do Mac: o texto do Windows, os botões do bloco (o que tem o foco é o
/// padrão, o eltInterruptCancelBtn é o cancelar) e a caixa "fazer isto para todos". A resposta aperta o botão do bloco
/// na janela do Windows, que continua fora da tela. Cada interrupção pergunta uma vez; com outro alerta na tela, ou se
/// a resposta não pegar em 3 s, a janela do Windows volta, como antes
fn repetidas() -> &'static mut HashMap<String, u32> {
    static R: Global<Option<HashMap<String, u32>>> = Global::new(None);
    let m = R.get().get_or_insert_with(HashMap::new);
    if m.len() > 200 {
        m.clear();
    }
    m
}
fn pergunta_generica(sn: &WinSnap) -> bool {
    let Some(t) = sn.tiles.iter().find(|x| x.interrupted && !x.conflito && !x.perg_btns.is_empty()) else { return false };
    if shell::setting("alertas_mac", "1") == "0" {
        return false;
    }
    let nomes: Vec<&str> = t.perg_btns.iter().map(|b| b.1.as_str()).collect();
    let chave = format!("{}|{}|{}|{}|{}", sn.h, t.id, t.perg_texto, t.item, nomes.join("|"));
    if let Some(&quando) = perguntados().get(&chave) {
        // aberta agora, ou respondida há pouco (a janela do Windows ainda reagindo): espera
        if quando == 0 || unsafe { GetTickCount() }.wrapping_sub(quando) < 1500 {
            return true;
        }
        // a mesma pergunta de novo (Tentar Novamente e o arquivo continua aberto): pergunta outra vez, até 3 vezes;
        // depois, a janela do Windows volta (a resposta não está pegando)
        let n = repetidas().entry(chave.clone()).or_insert(0);
        *n += 1;
        if *n > 2 {
            return false;
        }
        perguntados().remove(&chave);
    }
    // "A ação não pode ser concluída porque...\n\nFeche o arquivo e tente de novo.": o 1º parágrafo é o título
    let texto = t.perg_texto.replace("\r\n", "\n");
    let (titulo, mut info) = match texto.split_once("\n\n") {
        Some((a, b)) => (a.trim().to_string(), b.trim().to_string()),
        None => (texto.trim().to_string(), String::new()),
    };
    let titulo = if titulo.is_empty() { t.group.clone() } else { titulo };
    if !t.item.is_empty() && !titulo.contains(&t.item) && !info.contains(&t.item) {
        info = if info.is_empty() { format!("“{}”", t.item) } else { format!("“{}”\n\n{info}", t.item) };
    }
    let p = alertas::Pergunta {
        titulo,
        info,
        botoes: t.perg_btns.iter().map(|b| alertas::tira_e(&b.1)).collect(),
        padrao: t.perg_btns.iter().position(|b| b.2).unwrap_or(0),
        cancelar: t.perg_btns.iter().position(|b| b.0 == "eltInterruptCancelBtn"),
        opcoes: t.perg_checks.iter().map(|c| alertas::Opcao { texto: c.1.clone(), marcado: c.2, radio: false }).collect(),
        icone: format!("doc:{}", t.item),
        ..Default::default()
    };
    let (win, tile, ch) = (t.win, t.id.clone(), chave.clone());
    let ids: Vec<String> = t.perg_btns.iter().map(|b| b.0.clone()).collect();
    let checks: Vec<(String, bool)> = t.perg_checks.iter().map(|c| (c.0.clone(), c.2)).collect();
    let ok = alertas::perguntar(
        p,
        HWND::default(),
        None,
        Box::new(move |idx, marc| {
            perguntados().insert(ch, unsafe { GetTickCount() }.max(1));
            for (j, (id, ini)) in checks.iter().enumerate() {
                if marc.get(j).is_some_and(|m| m != ini) {
                    command(win, &tile, &format!("toggle:{id}"));
                }
            }
            if let Some(id) = usize::try_from(idx).ok().and_then(|i| ids.get(i)) {
                command(win, &tile, id);
            }
        }),
        None,
    );
    if !ok {
        return false;
    }
    if perguntados().len() > 200 {
        perguntados().clear();
    }
    perguntados().insert(chave, 0);
    log!("progresso: interrupção \"{}\" no alerta do Mac ({} botões)", t.perg_texto.lines().next().unwrap_or(""), t.perg_btns.len());
    true
}
fn on_snap(snap: Vec<WinSnap>) {
    let st = s();
    let mut rows = Vec::new();
    let mut fresh = false;
    // janela que a leitura não consegue ler (nenhum bloco) ficava fora da tela para sempre: depois de 1,5 s sem blocos a
    // do Windows volta (recém-criada ela também vem vazia)
    st.sem_blocos.retain(|h, _| unsafe { IsWindow(hw(*h)).as_bool() });
    for sn in &snap {
        if !sn.visible {
            continue;
        }
        let h = hw(sn.h);
        if sn.tiles.is_empty() && !sn.interrupted {
            let agora = unsafe { GetTickCount() };
            let novo = !st.sem_blocos.contains_key(&sn.h);
            let t0 = *st.sem_blocos.entry(sn.h).or_insert(agora);
            if t0 == 0 {
                show_original(h, false); // já desistimos dela
                continue;
            }
            if !novo && agora.wrapping_sub(t0) > 1500 {
                log!("progresso: janela do Windows sem blocos legíveis há 1,5 s: fica a do Windows");
                st.sem_blocos.insert(sn.h, 0);
                show_original(h, false);
                continue;
            }
        } else if st.sem_blocos.get(&sn.h).is_some_and(|v| *v != 0) {
            st.sem_blocos.remove(&sn.h);
        }
        if sn.interrupted && (pergunta_do_finder(sn) || pergunta_generica(sn)) {
            hide_original(h); // Substituir ou Ignorar, arquivo aberto, acesso negado...: alerta do Mac
        } else if sn.interrupted {
            show_original(h, true); // outra pergunta: responde na janela do Windows
        } else {
            hide_original(h);
        }
        if sn.interrupted {
            continue;
        }
        for t in &sn.tiles {
            let mut r = make_row(t);
            if let Some(old) = st.rows.iter().find(|o| o.win == r.win && o.id == r.id) {
                r.shown = old.shown;
            }
            if st.seen.insert(format!("{}|{}|{}{}{}", t.win, t.id, t.start, t.from, t.to)) {
                fresh = true;
            }
            rows.push(r);
        }
    }
    // processos que ainda têm janela de progresso: os outros perdem o gancho de posição
    let pids: HashSet<u32> = sh(|x| {
        x.track
            .iter()
            .filter_map(|w_| unsafe {
                let mut pid = 0u32;
                (IsWindow(hw(*w_)).as_bool() && GetWindowThreadProcessId(hw(*w_), Some(&mut pid)) != 0).then_some(pid)
            })
            .collect()
    });
    st.loc_hooks.retain(|pid, hk| {
        if pids.contains(pid) {
            return true;
        }
        unsafe {
            let _ = UnhookWinEvent(*hk);
        }
        false
    });
    st.rows = rows;
    if fresh {
        st.dismissed = false; // operação nova: a janela volta, mesmo que tenha sido fechada
    }
    if st.rows.is_empty() {
        if st.visible {
            close(false);
        }
        return;
    }
    if st.dismissed {
        return;
    }
    if !st.visible || st.closing {
        open();
        return;
    }
    place(false);
    paint();
    tick();
}
/// criada (ainda escondida) ou mostrada: sai da tela antes de aparecer; e quem está na frente (para o foco voltar)
unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || h.0.is_null() || GetAncestor(h, GA_ROOT) != h {
        return;
    }
    let mut c = [0u16; 32];
    let n = GetClassNameW(h, &mut c);
    let ours = String::from_utf16_lossy(&c[..n.max(0) as usize]) == "OperationStatusWindow";
    if ev == EVENT_SYSTEM_FOREGROUND {
        if !ours {
            s().last_fg = h;
        }
        return;
    }
    if ours && ev != EVENT_OBJECT_DESTROY {
        let _ = PostMessageW(s().wnd, WM_PG_SHOWN, WPARAM((ev == EVENT_OBJECT_CREATE) as usize), LPARAM(h.0 as isize));
    }
}
/// o diálogo do Windows se centraliza sozinho depois de aparecer: vigiamos as mudanças de posição só no processo dele
unsafe extern "system" fn on_location(_: HWINEVENTHOOK, _: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || h.0.is_null() || !sh(|x| x.hidden.contains(&(h.0 as isize))) {
        return;
    }
    let mut r = RECT::default();
    if GetWindowRect(h, &mut r).is_ok() && !off_screen(&r) {
        log!("progresso: a janela do Windows voltou para {},{}; fora de novo", r.left, r.top);
        hide_original(h);
    }
}
fn track(h: HWND) {
    sh(|x| x.track.insert(h.0 as isize));
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        let st = s();
        if pid != 0 && !st.loc_hooks.contains_key(&pid) {
            st.loc_hooks.insert(pid, SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_location), pid, 0, WINEVENT_OUTOFCONTEXT));
        }
        let _ = SetEvent(HANDLE(WAKE.load(Ordering::SeqCst) as *mut _));
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_PG_SHOWN => {
            let t = HWND(l.0 as *mut _);
            if !IsWindow(t).as_bool() {
                return LRESULT(0);
            }
            track(t);
            // sai da tela já (criada: ainda sem conteúdo; mostrada: se o título é de progresso); pergunta fica até a leitura
            let hide = w_.0 != 0 || progress_title(t);
            if hide {
                hide_original(t);
            }
            log!("progresso: janela do Windows {}: {}", if w_.0 != 0 { "criada" } else { "mostrada" }, if hide { "fora da tela" } else { "esperando a leitura" });
            LRESULT(0)
        }
        WM_PG_SNAP => {
            on_snap(*Box::from_raw(l.0 as *mut Vec<WinSnap>));
            LRESULT(0)
        }
        WM_PG_FRAME => {
            ui::frame_ack(h, WM_PG_FRAME);
            if st.closing && anim::panel_out(anim::now() - st.close_at).done {
                hide_now();
                return LRESULT(0);
            }
            if st.visible {
                paint();
            }
            tick();
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let k = sc();
            let hit = hit_test(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            if m == WM_MOUSEMOVE {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                if hit != st.hover {
                    st.hover = hit;
                    paint();
                }
                return LRESULT(0);
            }
            if m == WM_LBUTTONDOWN {
                let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                let _ = SetWindowPos(st.back, h, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                if hit < 0 {
                    // arrasta pelo fundo
                    let _ = ReleaseCapture();
                    SendMessageW(h, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                    return LRESULT(0);
                }
                st.press = hit;
                SetCapture(h);
                paint();
                return LRESULT(0);
            }
            let was = st.press;
            st.press = -1;
            let _ = ReleaseCapture();
            if was >= 0 && was == hit {
                if hit == 0 {
                    close(true); // fechar não para nada (como no Mac): as operações continuam
                } else {
                    let i = ((hit - 1) / 2) as usize;
                    if let Some(r) = st.rows.get_mut(i) {
                        let stop = hit % 2 == 0;
                        command(r.win, &r.id.clone(), if stop { "eltCancelButton" } else { "eltPauseButton" });
                        if !stop {
                            r.paused = !r.paused; // resposta imediata; a próxima leitura confirma
                        }
                    }
                }
            }
            paint();
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover != -1 {
                st.hover = -1;
                paint();
            }
            LRESULT(0)
        }
        WM_MOVE => {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            if st.visible {
                st.pos = Some(POINT { x: r.left, y: r.top });
            }
            let _ = SetWindowPos(st.back, h, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
            LRESULT(0)
        }
        0x02E0 => {
            // WM_DPICHANGED
            if st.visible {
                place(false);
                paint();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}
/// a janela do Windows desta operação está escondida por nós (o abrir não anima ela)
pub fn owns(h: HWND) -> bool {
    sh(|x| x.hidden.contains(&(h.0 as isize)))
}
unsafe extern "system" fn ja_abertas_cb(h: HWND, _: LPARAM) -> BOOL {
    let mut c = [0u16; 32];
    let n = GetClassNameW(h, &mut c);
    if String::from_utf16_lossy(&c[..n.max(0) as usize]) == "OperationStatusWindow" && IsWindowVisible(h).as_bool() {
        let _ = PostMessageW(s().wnd, WM_PG_SHOWN, WPARAM(0), LPARAM(h.0 as isize));
    }
    TRUE
}
pub fn create(hi: HINSTANCE) -> bool {
    if shell::setting("progresso_mac", "1") == "0" {
        return false;
    }
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellProgresso"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellProgressoFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellProgresso"), w!("Progresso"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellProgressoFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellProgressoFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        }
        let corner: u32 = 1;
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        apps::ours().push(st.wnd);
        apps::ours().push(st.back);
        st.s.hwnd = st.wnd;
        WND.store(st.wnd.0 as isize, Ordering::SeqCst);
        WAKE.store(CreateEventW(None, false, false, None).map(|h| h.0 as isize).unwrap_or(0), Ordering::SeqCst);
        QUIT.store(false, Ordering::SeqCst);
        std::thread::spawn(worker);
        st.hook = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
        st.hook_fg = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
        if shell::sem_proprio() != 0 {
            // GitHub #199: mandar para a Lixeira pela mesa ou pelo Dock abre a janela de progresso aqui dentro do Shell
            // (as operações rodam numa thread própria, a interface segue livre para trocar ela pela do Mac)
            st.hook_proprio = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, None, Some(on_event), GetCurrentProcessId(), 0, WINEVENT_OUTOFCONTEXT);
        }
        // as que já estavam abertas quando o Shell começou
        let _ = EnumWindows(Some(ja_abertas_cb), LPARAM(0));
    }
    true
}
pub fn stop() {
    let st = s();
    unsafe {
        for hk in [&mut st.hook, &mut st.hook_fg, &mut st.hook_proprio] {
            if !hk.is_invalid() {
                let _ = UnhookWinEvent(*hk);
                *hk = HWINEVENTHOOK::default();
            }
        }
        for (_, hk) in std::mem::take(&mut st.loc_hooks) {
            let _ = UnhookWinEvent(hk);
        }
        // a thread pode estar presa numa chamada da UI Automation a um Explorer travado: não espera por ela
        QUIT.store(true, Ordering::SeqCst);
        let _ = SetEvent(HANDLE(WAKE.load(Ordering::SeqCst) as *mut _));
    }
    // as janelas do Windows voltam para onde estavam
    sh(|x| unsafe {
        for (h, r) in &x.saved {
            let mut now = RECT::default();
            if IsWindow(hw(*h)).as_bool() && GetWindowRect(hw(*h), &mut now).is_ok() && off_screen(&now) {
                let _ = SetWindowPos(hw(*h), None, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
        }
        x.hidden.clear();
    });
}
/// modo foto: a janela com duas operações (uma copiando a 44 %, outra calculando)
pub fn foto(tela_w: f32, tela_h: f32) {
    let st = s();
    st.foto = true;
    st.visible = true;
    let t1 = Tile { start: "Copying 3 items from ".into(), from: "Downloads".into(), to: tr("Documentos"), summary: "44% complete".into(), time: "About 3 minutes".into(), remaining: "2 (509 MB)".into(), pause_name: "Pause".into(), ..Default::default() };
    let t2 = Tile { start: "Moving 1 item from ".into(), from: tr("Mesa"), to: tr("Projetos"), item: "Relatorio.pdf".into(), ..Default::default() };
    st.rows = vec![make_row(&t1), make_row(&t2)];
    for r in st.rows.iter_mut() {
        r.shown = r.pct.max(0.0);
    }
    let k = ui::foto_scale();
    st.s.foto_pos = ((tela_w - ww()) / 2.0 * k, tela_h / 3.0 * k);
    paint();
}

#[cfg(test)]
mod tests {
    use super::eh_botao_de_interrupcao;

    #[test]
    fn botao_de_interrupcao_ignora_barra_de_titulo_em_outros_idiomas() {
        assert!(!eh_botao_de_interrupcao("", "Cerrar"));
        assert!(!eh_botao_de_interrupcao("", "Schließen"));
        assert!(!eh_botao_de_interrupcao("", "Fermer"));
        assert!(!eh_botao_de_interrupcao("", "닫기"));
        assert!(!eh_botao_de_interrupcao("", "关闭"));
        assert!(!eh_botao_de_interrupcao("Close", "Cerrar"));
        assert!(!eh_botao_de_interrupcao("eltCancelButton", "Cancelar"));

        assert!(eh_botao_de_interrupcao("eltInterruptSkipBtn", "Omitir"));
        assert!(eh_botao_de_interrupcao("eltInterruptTryAgainBtn", "Reintentar"));
        assert!(eh_botao_de_interrupcao("", "Reintentar"));
    }
}
