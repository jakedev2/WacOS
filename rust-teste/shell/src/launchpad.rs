//! launchpad.cpp: o Launchpad do Sequoia (medido no vídeo de referência, tela de 1080): papel de parede desfocado
//! cobrindo a tela, campo de busca no topo, grade de 7 × 5 apps com o nome embaixo, bolinhas de página e o Dock por
//! cima. Os apps vêm de shell:AppsFolder, lidos numa thread. Páginas deslizam numa mola; segurar um ícone faz a grade
//! tremer com o "×" que tira o app. No Tahoe não há Launchpad: abre o Spotlight no modo Aplicativos (as categorias
//! daqui são as fichas de lá). Leopard: sem campo até digitar, nomes em Lucida negrito com sombra.
//! Abrir e fechar são do compositor do Windows (DirectComposition): o papel de parede desfocado é uma camada parada e a
//! grade entra com mola e some sozinha, na placa de vídeo (launchpad_motor=composicao, o padrão); o outro motor é quadro
//! a quadro.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use comum::ctxmenu::{self, Item as MItem};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, ClientToScreen, EndPaint, ScreenToClient, PAINTSTRUCT};
use comum::windows::Win32::Graphics::DirectComposition::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount64;
use comum::windows::Win32::UI::Input::Ime::ISC_SHOWUICOMPOSITIONWINDOW;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::composicao::Composicao;
use crate::{anim, apps, dock, liquid, log, menubar, shell, spotlight, ui};
static DESCEU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Default)]
struct LApp {
    name: String,
    /// o que vem depois de shell:AppsFolder\ (AUMID ou caminho)
    parsing: String,
    icon_exe: String,
    w: u32,
    h: u32,
    px: Vec<u8>,
    /// ícone do pacote do macOS
    mac: bool,
    /// app nosso sem atalho no Menu Iniciar: parsing é o caminho do exe (issue #174)
    proprio: bool,
    /// item adicionado manualmente pelo usuário (%APPDATA%\Shell\launchpad-extras.txt)
    extra: bool,
}
fn exe_de(p: &str) -> String {
    if p.to_lowercase().ends_with(".exe") {
        p.into()
    } else {
        String::new()
    }
}
fn nome_de(a: &LApp) -> String {
    apps::nome_visivel(&a.name, &exe_de(&a.parsing))
}
const WM_LP_READY: u32 = WM_APP + 20;
const WM_LP_FRAME: u32 = WM_APP + 21;
const COLS: usize = 7;
const ROWS: usize = 5;
const PER_PAGE: usize = COLS * ROWS;
const ANIM_MS: f64 = 220.0;
const SPRING_MS: f64 = 650.0;
const PAGE_ANIM_MS_BASE: f64 = 450.0;
/// a troca de página dura até a mola assentar (com as animações líquidas, a SMOOTH do rust-glass leva ~0,7 s)
fn page_anim_ms() -> f64 {
    (if comum::liquido::em_tudo() { 750.0 } else { PAGE_ANIM_MS_BASE }) / crate::anim::rapidez() as f64 // a velocidade das animações
}
const T_LP_CLOSE: usize = 9;
// ---- compositor
struct Cp {
    /// por baixo da grade (que é a superfície de cima)
    ct: IDCompositionTarget,
    cback: IDCompositionVisual,
    back_fx: IDCompositionEffectGroup,
    fg_fx: IDCompositionEffectGroup,
    fg_sc: IDCompositionScaleTransform,
    back_surf: Option<IDCompositionSurface>,
    back_key: String,
}
static CP: Global<Option<Cp>> = Global::new(None);
/// esta abertura usa o compositor
static COMP_ON: Global<bool> = Global::new(false);
fn comp_init() -> bool {
    if CP.get().is_some() {
        return true;
    }
    let Some(cd) = ui::comp() else { return false };
    let r = unsafe {
        (|| -> Result<Cp> {
            let ct = cd.CreateTargetForHwnd(s().wnd, false)?;
            let cback = cd.CreateVisual()?;
            let (back_fx, fg_fx, fg_sc) = (cd.CreateEffectGroup()?, cd.CreateEffectGroup()?, cd.CreateScaleTransform()?);
            cback.SetEffect(&back_fx)?;
            ct.SetRoot(&cback)?;
            Ok(Cp { ct, cback, back_fx, fg_fx, fg_sc, back_surf: None, back_key: String::new() })
        })()
    };
    match r {
        Ok(c) => {
            *CP.get() = Some(c);
            true
        }
        Err(_) => {
            log!("launchpad: sem compositor");
            false
        }
    }
}
fn motor_composicao() -> bool {
    shell::setting("launchpad_motor", "composicao") == "composicao"
}
/// o papel de parede desfocado numa camada parada: refeito só se o papel (ou a tela) mudar
fn comp_backdrop(wpx: i32, hpx: i32) {
    *FUNDO_TAM.lock().unwrap_or_else(|e| e.into_inner()) = (wpx, hpx);
    ler_fundo(); // o papel é conferido e lido numa thread; até chegar, fica o fundo de antes (ou o azul)
    desenha_comp_backdrop(wpx, hpx);
}
fn desenha_comp_backdrop(wpx: i32, hpx: i32) {
    let Some(cp) = CP.get().as_mut() else { return };
    let (fkey, img) = fundo_atual();
    let key = format!("{fkey}|{wpx}x{hpx}");
    if cp.back_surf.is_some() && key == cp.back_key {
        return;
    }
    let t0 = anim::now();
    cp.back_surf = ui::comp_surface(wpx, hpx, &|dc: &ID2D1DeviceContext| unsafe { draw_backdrop(dc, img.as_deref(), wpx as f32, hpx as f32) });
    cp.back_key = key;
    if let Some(sf) = &cp.back_surf {
        unsafe {
            let _ = cp.cback.SetContent(sf);
        }
    }
    log!("launchpad: fundo desfocado refeito em {:.1} ms", anim::now() - t0);
}
/// abrir: aparece com a curva do Mac (220 ms) e a grade assenta numa mola leve (de 110 % para 100 %); fechar: some
/// suave (220 ms) e a grade cresce um pouco
fn comp_animate(closing: bool) {
    let Some(cp) = CP.get().as_ref() else { return };
    const K: usize = 24;
    let d = (if closing { ANIM_MS } else { SPRING_MS } / 1000.0) as f32;
    let (mut op, mut z) = (vec![0f32; K], vec![0f32; K]);
    for k in 0..K {
        let t = d * k as f32 / (K - 1) as f32;
        let (ease, zoom_k) = if closing {
            let e = 1.0 - anim::ease_in_out((t * 1000.0 / ANIM_MS as f32).min(1.0));
            (e, e)
        } else {
            (anim::ease((t * 1000.0 / ANIM_MS as f32).min(1.0)), anim::spring(t, 0.42, 0.86))
        };
        op[k] = ease;
        z[k] = if anim::reduce_motion() { 1.0 } else { 1.10 - 0.10 * zoom_k }; // Reduzir movimento: só o fade
    }
    if !closing {
        op[K - 1] = 1.0;
        z[K - 1] = 1.0;
    }
    unsafe {
        let mut rc = RECT::default();
        let _ = GetClientRect(s().wnd, &mut rc);
        let _ = cp.fg_sc.SetCenterX2(rc.right as f32 / 2.0);
        let _ = cp.fg_sc.SetCenterY2(rc.bottom as f32 / 2.0);
        if let Some(a) = ui::comp_curve(&op, d) {
            let _ = cp.back_fx.SetOpacity(&a);
        }
        if let Some(a) = ui::comp_curve(&op, d) {
            let _ = cp.fg_fx.SetOpacity(&a);
        }
        if let Some(a) = ui::comp_curve(&z, d) {
            let _ = cp.fg_sc.SetScaleX(&a);
        }
        if let Some(a) = ui::comp_curve(&z, d) {
            let _ = cp.fg_sc.SetScaleY(&a);
        }
        if let Some(c) = ui::comp() {
            let _ = c.Commit();
        }
    }
}
const T_LP_HOLD: usize = 10;
/// arrastando um app e parado na borda da tela: troca de página (como no Mac)
const T_LP_BORDA: usize = 11;
/// um app sendo arrastado para o Dock
struct ArrDock {
    /// índice em view (a cela fica apagada)
    vi: usize,
    parsing: String,
    name: String,
    /// do ponteiro ao meio do ícone (pt)
    off: Ponto,
    /// lado do ícone arrastado (pt)
    lado: f32,
    /// já está no Dock: não abre espaço nem fixa de novo
    no_dock: bool,
    /// perto da borda da tela, com o relógio de trocar de página ligado
    borda: bool,
}

/// a lista lida na thread; a janela troca em WM_LP_READY
struct Lista {
    ready: bool,
    pending: Option<Vec<LApp>>,
}
static LISTA: Mutex<Lista> = Mutex::new(Lista { ready: false, pending: None });
static SCANNING: AtomicBool = AtomicBool::new(false);
static SCAN_AGAIN: AtomicBool = AtomicBool::new(false);
static SEM_REAPROVEITAR: AtomicBool = AtomicBool::new(false);
static ICONS_WANTED: AtomicBool = AtomicBool::new(false);
static SCANNED_AT: AtomicU64 = AtomicU64::new(0);
static WND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

struct S {
    wnd: HWND,
    s: ui::GpuSurface,
    all: Vec<LApp>,
    bmps: Vec<Option<ID2D1Bitmap>>,
    bmp_rt: usize,
    style_key: String,
    view: Vec<usize>,
    page: usize,
    press: i32,
    query: String,
    opened_at: f64,
    closing_at: f64,
    open: bool,
    closing: bool,
    page_from: f32,
    page_at: f64,
    jiggle: bool,
    jiggle_at: f64,
    cat: i32,
    backdrop: Option<ID2D1Bitmap1>,
    fmt_k: f32,
    tf: Option<(IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat)>,
    ime: Composicao,
    /// modo foto: tamanho da tela (DIP)
    foto: Option<(f32, f32)>,
    /// app sendo arrastado (para o Dock) e a janela em camadas com o ícone dele, que segue o ponteiro por cima do Dock
    arr: Option<ArrDock>,
    fant: HWND,
    fant_s: ui::Surface,
    /// itens recém-adicionados pelo menu de contexto (balançam por 5 s ao abrir para destacar a posição)
    novos: std::collections::HashSet<String>,
    novos_at: f64,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S {
        wnd: HWND::default(),
        s: ui::GpuSurface::default(),
        all: Vec::new(),
        bmps: Vec::new(),
        bmp_rt: 0,
        style_key: String::new(),
        view: Vec::new(),
        page: 0,
        press: -1,
        query: String::new(),
        opened_at: 0.0,
        closing_at: 0.0,
        open: false,
        closing: false,
        page_from: 0.0,
        page_at: 0.0,
        jiggle: false,
        jiggle_at: 0.0,
        cat: 0,
        backdrop: None,
        fmt_k: 0.0,
        tf: None,
        ime: Composicao::default(),
        foto: None,
        arr: None,
        fant: HWND::default(),
        fant_s: ui::Surface::default(),
        novos: std::collections::HashSet::new(),
        novos_at: 0.0,
    })
}
fn pulsando_novo(now: f64) -> bool {
    let st = s();
    !st.novos.is_empty() && st.novos_at > 0.0 && now - st.novos_at < 5000.0
}
thread_local! {
    /// "Animações líquidas": a posição da página numa mola do rust-glass (com a velocidade do dedo ao soltar), o relógio
    /// e quando o dedo desceu (para a velocidade)
    static PAGINA: std::cell::RefCell<(comum::liquido::Spring, comum::liquido::Relogio, f64, bool)> = std::cell::RefCell::new(Default::default());
}
fn page_now() -> f32 {
    let st = s();
    if comum::liquido::em_tudo() && !anim::reduce_motion() {
        let alvo = st.page as f32;
        return PAGINA.with(|p| {
            let mut p = p.borrow_mut();
            if !p.3 {
                p.0 = comum::liquido::Spring::new(alvo);
                p.3 = true;
            }
            let dt = p.1.dt();
            let mexe = p.0.step_within(alvo, comum::liquido::Tuning::SMOOTH, dt, 0.0005);
            if !mexe {
                p.1.parar();
                st.page_at = 0.0;
            } else if st.page_at <= 0.0 {
                st.page_at = anim::now();
            }
            p.0.value
        });
    }
    if st.page_at <= 0.0 {
        return st.page as f32;
    }
    let t = ((anim::now() - st.page_at) / 1000.0) as f32;
    if t > (page_anim_ms() / 1000.0) as f32 {
        st.page_at = 0.0;
        return st.page as f32;
    }
    // "Animações líquidas": a página assenta na mola SMOOTH do rust-glass (0,38 s, 0,86)
    let (r, z) = if comum::liquido::em_tudo() { (comum::liquido::Tuning::SMOOTH.response, comum::liquido::Tuning::SMOOTH.damping) } else { (0.32, 0.9) };
    st.page_from + (st.page as f32 - st.page_from) * anim::spring(t, r, z)
}
fn sliding() -> bool {
    if comum::liquido::em_tudo() && !anim::reduce_motion() {
        let _ = page_now(); // a mola anda e zera page_at quando assenta
        return s().page_at > 0.0;
    }
    s().page_at > 0.0 && anim::now() - s().page_at < page_anim_ms()
}
/// troca sem animação (busca, categoria, abrir)
fn settle() {
    let st = s();
    st.page_from = st.page as f32;
    st.page_at = 0.0;
}
fn split_bar(t: &str) -> Vec<String> {
    t.split('|').filter(|x| !x.is_empty()).map(String::from).collect()
}
fn hidden(name: &str) -> bool {
    split_bar(&shell::setting("launchpad_ocultos", "")).iter().any(|n| n == name)
}
/// #1422: distinguir o Terminal do Windows antes de eliminar duplicatas pelo nome nos dois lançadores.
pub(crate) fn nome_apps_folder(name: String, parsing: &str) -> String {
    if parsing.eq_ignore_ascii_case("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App") {
        "Windows Terminal".into()
    } else {
        name
    }
}
/// Ferramentas do próprio Windows na lista de apps (System32, SysWOW64, Windows; Microsoft.Windows.*; pacotes do
/// editor cw5n1h2txyewy e os atalhos gerados das Ferramentas do Windows). Os apps comuns da Microsoft ficam.
pub fn app_do_sistema(name: &str, parsing: &str) -> bool {
    let p = parsing.to_lowercase();
    if p.contains("wacos") || p.ends_with(r"\windowspowershell\v1.0\powershell.exe") {
        return false;
    }
    for pre in ["{1ac14e77-02e7-4e5d-b744-2eb1ae5198b7}", "{d65231b0-b2f1-4857-a4ce-a8e7c6ea7d27}", "{f38bf404-1d43-42f2-9305-67de0b28fc23}", "c:\\windows\\"] {
        if p.starts_with(pre) {
            return true;
        }
    }
    if p.starts_with("microsoft.windows.") && !p.contains('!') {
        return true;
    }
    if p.contains("_cw5n1h2txyewy!") {
        return true;
    }
    let n = name.to_lowercase();
    const W: &[&str] = &[
        "ferramentas do windows", "windows tools", "painel de controle", "control panel", "windows powershell ise", "recuperação", "recovery drive",
        "unidade de recuperação", "windows media player legacy", "internet explorer", "odbc", "iscsi", "desfragmentar", "defragment", "limpeza de disco",
        "disk cleanup", "windows fax", "teclado virtual", "on-screen keyboard", "narrador", "narrator", "lupa", "magnifier", "executar", "run",
        "task scheduler", "agendador de tarefas", "computer management", "gerenciamento do computador", "performance monitor", "monitor de desempenho",
        "event viewer", "visualizador de eventos", "resource monitor", "monitor de recursos", "local security policy", "política de segurança local",
        "hyper-v manager", "gerenciador do hyper-v", "task manager", "gerenciador de tarefas", "windows memory diagnostic", "diagnóstico de memória do windows",
    ];
    W.contains(&n.as_str())
}

#[cfg(test)]
mod terminais {
    use super::*;

    #[test]
    fn powershell_visivel_sem_expor_outras_ferramentas() {
        for dir in [r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}", r"{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}", r"C:\Windows\System32"] {
            assert!(!app_do_sistema("Windows PowerShell", &format!(r"{dir}\WindowsPowerShell\v1.0\powershell.exe")));
            assert!(app_do_sistema("Windows PowerShell ISE", &format!(r"{dir}\WindowsPowerShell\v1.0\PowerShell_ISE.exe")));
            assert!(app_do_sistema("Task Manager", &format!(r"{dir}\taskmgr.exe")));
        }
    }

    #[test]
    fn nomes_distintos_para_os_dois_terminais() {
        let id = "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App";
        let nome = nome_apps_folder("Terminal".into(), id);
        assert_eq!(nome, "Windows Terminal");
        assert!(!app_do_sistema(&nome, id));
        assert_eq!(nome_apps_folder("Terminal".into(), "WacOSTerminal.exe"), "Terminal");
    }
}
/// tirado do painel pelo usuário ou do sistema (launchpad_sem_sistema)
pub fn escondido(name: &str, parsing: &str) -> bool {
    hidden(name) || (shell::setting("launchpad_sem_sistema", "1") == "1" && app_do_sistema(name, parsing))
}
pub fn ocultar(name: &str) {
    if hidden(name) {
        return;
    }
    let cur = shell::setting("launchpad_ocultos", "");
    shell::set_setting("launchpad_ocultos", &if cur.is_empty() { name.to_string() } else { format!("{cur}|{name}") });
    log!("launchpad: \"{name}\" oculto");
}
fn remover_extra(parsing: &str) {
    comum::novoarq::remover_do_launchpad(parsing);
    let d = dados();
    d.fixados.retain(|f| !f.eq_ignore_ascii_case(parsing));
    for p in d.pastas.iter_mut() {
        p.apps.retain(|a| !a.eq_ignore_ascii_case(parsing));
    }
    d.pastas.retain(|p| p.apps.len() >= 2);
    salvar_dados();
    let st = s();
    st.novos.remove(&parsing.to_lowercase());
    if let Some(pos) = st.all.iter().position(|a| a.extra && a.parsing.eq_ignore_ascii_case(parsing)) {
        st.all.remove(pos);
        st.bmps.clear();
    }
    log!("launchpad: \"{parsing}\" removido");
}
pub fn recarregar_extras() {
    let st = s();
    for p in comum::novoarq::extras_launchpad() {
        if !st.all.iter().any(|a| a.parsing.eq_ignore_ascii_case(&p)) {
            st.novos.insert(p.to_lowercase());
        }
    }
    dados().lido = false;
    rescan();
}
/// atalhos que não são apps (desinstaladores, manuais, sites)
fn skip(n: &str, parsing: &str) -> bool {
    let l = n.to_lowercase();
    if ["remover ", "readme", "leia-me", "read me", "website", "manual", "documentation", "documentação", "help", "ajuda", "release notes", "license", "licença"].iter().any(|w| l.contains(w)) {
        return true;
    }
    // desinstalador se reconhece pelo alvo do atalho: pelo nome, "Revo Uninstaller" (o app) sumia da grade
    apps::atalho_desinstalador(n, parsing)
}
/// thread de fundo: lista os apps e já carrega os ícones
fn loader() {
    let mut found: Vec<LApp> = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None) {
            if let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) {
                let mut it = [None];
                while en.Next(&mut it, None).is_ok() {
                    let Some(item) = it[0].take() else { break };
                    let (Ok(name), Ok(parse)) = (item.GetDisplayName(SIGDN_NORMALDISPLAY), item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)) else { continue };
                    let parsing = from_w(parse.as_wide());
                    let a = LApp { name: nome_apps_folder(from_w(name.as_wide()), &parsing), parsing, ..Default::default() };
                    CoTaskMemFree(Some(name.0 as *const _));
                    CoTaskMemFree(Some(parse.0 as *const _));
                    if !skip(&a.name, &a.parsing) {
                        found.push(a);
                    }
                }
            }
        }
    }
    // issue #174: rodando direto do zip (sem o WacOSSetup) não há atalhos no Menu Iniciar e os nossos apps sumiam do
    // Launchpad. Os que faltam entram pelo exe da pasta do Shell.
    {
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
        const NOSSOS: [(&str, &str); 23] = [
            ("WacOSFinder", "Finder"), ("WacOSSettings", "System Settings"), ("WacOSActivityMonitor", "Activity Monitor"),
            ("WacOSTerminal", "Terminal"), ("WacOSCalculator", "Calculator"), ("WacOSNotes", "Notes"),
            ("WacOSScreenshot", "Screenshot"), ("WacOSPreview", "Preview"), ("WacOSReminders", "Reminders"),
            ("WacOSArchiveUtility", "Archive Utility"),
            ("WacOSCalendar", "Calendar"), ("WacOSTextEdit", "TextEdit"), ("WacOSClock", "Clock"),
            ("WacOSWeather", "Weather"), ("WacOSMaps", "Maps"), ("WacOSAppStore", "App Store"), ("WacOSSafari", "Safari"), ("WacOSContacts", "Contacts"), ("WacOSPhotos", "Photos"),
            ("WacOSPhotoBooth", "Photo Booth"), ("WacOSTimeMachine", "Time Machine"), ("WacOSMusic", "Music"), ("WacOSQuickTime", "QuickTime Player"),
        ];
        for (exe, nome) in NOSSOS {
            let caminho = dir.join(format!("{exe}.exe"));
            if !caminho.exists() || (exe == "WacOSArchiveUtility" && crate::shell::setting("arquivador_padrao", "0") != "1") {
                continue; // o Utilitário de Arquivamento é opcional (Ajustes > Geral > Apps Padrão)
            }
            let low = format!("{exe}.exe").to_lowercase();
            if !found.iter().any(|a| a.parsing.to_lowercase().ends_with(&low)) {
                found.push(LApp { name: nome.to_string(), parsing: caminho.to_string_lossy().into_owned(), proprio: true, ..Default::default() });
            }
        }
    }
    // itens adicionados manualmente pelo menu de contexto (Mesa / Finder)
    for caminho in comum::novoarq::extras_launchpad() {
        let p = std::path::Path::new(&caminho);
        if !p.exists() || found.iter().any(|a| a.parsing.eq_ignore_ascii_case(&caminho)) {
            continue;
        }
        let nome = if p.is_dir() {
            p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| caminho.clone())
        } else {
            p.file_stem().or_else(|| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| caminho.clone())
        };
        if !nome.is_empty() {
            found.push(LApp { name: nome, parsing: caminho, proprio: true, extra: true, ..Default::default() });
        }
    }
    // os nossos apps no idioma escolhido (os atalhos do Menu Iniciar e a lista acima têm o nome em inglês). O nome
    // traduzido pode bater com um app do Windows de mesmo nome (Clima → "Hava Durumu", o MSN Weather): no dedup abaixo
    // fica o nosso, senão o do Windows ficava e era escondido como app do sistema
    let mut nossos = std::collections::HashSet::new();
    for a in found.iter_mut() {
        let mut o = crate::apps::our_name(&a.parsing);
        // só para os nossos (WacOS*.exe): senão, no Windows em inglês, a Calculadora, o Clima e as Fotos do Windows
        // (atalhos "Calculator", "Weather"...) ganhavam o nome dos nossos apps
        if o.is_empty() && a.parsing.to_lowercase().contains("wacos") {
            o = crate::apps::our_name_label(&a.name);
        }
        if !o.is_empty() {
            a.name = o;
            nossos.insert(a.parsing.clone());
        }
    }
    // abrir a Calculadora do Windows já abre a nossa (shell::open_calculator): as duas na grade eram a mesma, repetida.
    // Com calculadora_padrao=0 (Apps Padrão) o usuário escolheu a do Windows: as duas ficam
    if crate::shell::setting("calculadora_padrao", "1") != "0" && found.iter().any(|a| a.parsing.to_lowercase().ends_with("wacoscalculator.exe")) {
        found.retain(|a| !a.parsing.to_lowercase().contains("microsoft.windowscalculator"));
    }
    found.sort_by_key(|a| (a.name.to_lowercase(), !(a.proprio || nossos.contains(&a.parsing))));
    found.dedup_by(|a, b| !a.extra && !b.extra && a.name.eq_ignore_ascii_case(&b.name));
    // tamanho em que os ícones aparecem (108 de 1080 da altura da tela, com folga): guardar a 256 px custava ~90 MB
    let keep = ((unsafe { GetSystemMetrics(SM_CYSCREEN) } as f32 * 0.1 * 1.15).ceil() as u32).clamp(96, 256);
    // nova leitura: os ícones de quem já estava na lista são reaproveitados (menos quando um ícone próprio mudou)
    let reload = {
        let l = LISTA.lock().unwrap();
        let reaproveita = !SEM_REAPROVEITAR.swap(false, Ordering::Relaxed);
        let old: &Vec<LApp> = match &l.pending {
            Some(p) => p,
            None => &s().all,
        };
        if reaproveita && s().foto.is_none() {
            let by: std::collections::HashMap<&str, &LApp> = old.iter().map(|o| (o.parsing.as_str(), o)).collect();
            for a in found.iter_mut() {
                if let Some(o) = by.get(a.parsing.as_str()).filter(|o| !o.px.is_empty()) {
                    a.icon_exe.clone_from(&o.icon_exe);
                    a.w = o.w;
                    a.h = o.h;
                    a.px = o.px.clone();
                    a.mac = o.mac;
                }
            }
        }
        l.ready
    };
    let foto = s().foto.is_some();
    let load_icons = foto || !usa_spotlight() || ICONS_WANTED.load(Ordering::Relaxed);
    if load_icons {
        ICONS_WANTED.store(true, Ordering::Relaxed);
    }
    for a in found.iter_mut() {
        if !load_icons || !a.px.is_empty() || (foto && escondido(&a.name, &a.parsing)) {
            continue;
        }
        a.icon_exe = if a.proprio { exe_de(&a.parsing) } else { apps::apps_folder_icon_exe(&a.parsing) };
        let png = apps::launcher_icon_path(&a.name, &exe_de(&a.parsing), &a.icon_exe);
        if let Some(mut i) = if png.is_empty() { None } else { ui::load_png(&png) } {
            if apps::is_custom_icon_path(&png) {
                ui::normalize_mac_icon(&mut i);
            }
            ui::downscale(&mut i, keep);
            (a.w, a.h, a.px, a.mac) = (i.w, i.h, i.px, true);
            continue;
        }
        let src = if a.proprio { a.parsing.clone() } else { format!("shell:AppsFolder\\{}", a.parsing) };
        if let Some(mut i) = ui::shell_image(&src, 256, false) {
            ui::trim_to_square(&mut i);
            ui::downscale(&mut i, keep);
            (a.w, a.h, a.px) = (i.w, i.h, i.px);
        }
    }
    let n = found.len();
    {
        let mut l = LISTA.lock().unwrap();
        l.pending = Some(found);
        l.ready = true;
    }
    SCANNED_AT.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
    log!("launchpad: {n} apps{}", if reload { " (lista atualizada)" } else { "" });
    let h = WND.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), WM_LP_READY, WPARAM(0), LPARAM(0));
        }
    }
    unsafe { CoUninitialize() };
}
/// lê a lista de novo numa thread; pedidos durante uma leitura fazem mais uma no fim
fn scan() {
    SCAN_AGAIN.store(true, Ordering::Relaxed);
    if SCANNING.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        while SCAN_AGAIN.swap(false, Ordering::Relaxed) {
            loader();
        }
        SCANNING.store(false, Ordering::Relaxed);
    });
}
/// a lista nova entra aqui, na thread que cria e desenha os bitmaps
fn take_pending() {
    let st = s();
    if let Some(p) = LISTA.lock().unwrap().pending.take() {
        st.bmps = vec![None; p.len()];
        st.all = p;
        st.press = -1;
        rotulos_limpar();
    }
}
/// Discord (build-73, "o Launchpad é lento" num notebook de 144 Hz): tremendo ou arrastando, a tela inteira é refeita a
/// cada quadro e cada nome da grade passava pelo nome_visivel (trava + o disco a cada segundo) e por dois DrawText (cada
/// um monta e mede o texto de novo): uns 70 layouts do DirectWrite por quadro. Os nomes ficam guardados enquanto o
/// Launchpad está aberto (refeitos ao abrir e quando a lista muda) e cada layout é montado uma vez só
struct Rotulos {
    nomes: std::collections::HashMap<usize, String>,
    layouts: std::collections::HashMap<(String, u32, u32, usize), IDWriteTextLayout>,
    cats: Option<(usize, Vec<(String, f32)>)>,
}
static ROTULOS: Global<Option<Rotulos>> = Global::new(None);
fn rotulos() -> &'static mut Rotulos {
    ROTULOS.get().get_or_insert_with(|| Rotulos { nomes: std::collections::HashMap::new(), layouts: std::collections::HashMap::new(), cats: None })
}
fn rotulos_limpar() {
    *ROTULOS.get() = None;
}
/// o nome exibido do app `ai` (nome_de), guardado
fn nome_guardado(ai: usize) -> String {
    let r = rotulos();
    if let Some(n) = r.nomes.get(&ai) {
        return n.clone();
    }
    let n = nome_de(&s().all[ai]);
    r.nomes.insert(ai, n.clone());
    n
}
/// o layout do texto `t` numa caixa `larg` × `alt` (o mesmo que o DrawText monta por dentro), guardado
fn layout_guardado(t: &str, tf: &IDWriteTextFormat, larg: f32, alt: f32) -> Option<IDWriteTextLayout> {
    let r = rotulos();
    let chave = (t.to_string(), larg.to_bits(), alt.to_bits(), tf.as_raw() as usize);
    if let Some(l) = r.layouts.get(&chave) {
        return Some(l.clone());
    }
    if r.layouts.len() > 1024 {
        r.layouts.clear(); // formatos velhos (outra escala) não ficam juntando
    }
    let l = unsafe { ui::dw().CreateTextLayout(&w(t), tf, larg.max(0.0), alt.max(0.0)).ok()? };
    r.layouts.insert(chave, l.clone());
    Some(l)
}
#[cfg(test)]
mod testes_rotulos {
    use super::*;

    #[test]
    fn o_layout_de_um_nome_e_montado_uma_vez_por_caixa() {
        assert!(comum::app2d::init()); // as fábricas do Direct2D e do DirectWrite
        let tf = ui::fmt(14.0, DWRITE_FONT_WEIGHT_NORMAL);
        let a = layout_guardado("Safari", &tf, 100.0, 20.0).unwrap();
        let b = layout_guardado("Safari", &tf, 100.0, 20.0).unwrap();
        assert_eq!(a.as_raw(), b.as_raw());
        let c = layout_guardado("Safari", &tf, 120.0, 20.0).unwrap();
        assert_ne!(a.as_raw(), c.as_raw());
        unsafe {
            assert_eq!(c.GetMaxWidth(), 120.0);
        }
        rotulos_limpar();
        let d = layout_guardado("Safari", &tf, 100.0, 20.0).unwrap();
        assert_ne!(a.as_raw(), d.as_raw());
    }
}
/// os nomes das categorias e a largura de cada um no formato `tf`, guardados (eram medidos duas vezes por quadro)
fn cat_textos(tf: &IDWriteTextFormat) -> Vec<(String, f32)> {
    let nomes: Vec<String> = CATS.iter().map(|c| tr(c)).collect();
    let r = rotulos();
    let chave = tf.as_raw() as usize;
    if let Some((k, v)) = &r.cats {
        if *k == chave && v.len() == nomes.len() && v.iter().zip(&nomes).all(|(a, b)| a.0 == *b) {
            return v.clone();
        }
    }
    let v: Vec<(String, f32)> = nomes.into_iter().map(|n| (n.clone(), ui::text_width(tf, &n))).collect();
    r.cats = Some((chave, v.clone()));
    v
}
// ---- categorias (as fichas do Apps do Tahoe): o Windows não diz a categoria de um app; sai do nome. 0 = todos
const CATS: [&str; 9] = ["Todos", "Produtividade", "Criatividade", "Utilitários", "Desenvolvimento", "Entretenimento", "Social", "Jogos", "Outros"];
const NCATS: i32 = 9;
const WORDS: [&[&str]; 8] = [
    &[],
    &["word", "excel", "powerpoint", "outlook", "onenote", "office", "teams", "notion", "notas", "notes", "calendário", "calendar", "mail", "acrobat", "pdf", "to do", "todo", "zoom", "chrome", "edge", "firefox", "opera", "brave", "vivaldi", "navegador"],
    &[
        "photoshop", "illustrator", "premiere", "after effects", "lightroom", "blender", "gimp", "krita", "paint", "ableton", " live ", "fl studio", "audacity", " obs", "davinci", "figma", "canva", "capcut", "reaper", "fotos", "photos", "câmera",
        "camera", "clipchamp", "cubase", "studio one", "inkscape", "affinity", "vegas", "sony", "izotope", "native instruments", "serum", "splice",
    ],
    &[
        "terminal", "powershell", "prompt", "calculadora", "calculator", "monitor", "gerenciador", "ajustes", "settings", "configura", "painel de controle", "control panel", "7-zip", "winrar", "finder", "bloco de notas", "notepad",
        "ferrament", "tool", "captura", "snipping", "relógio", "clock", "defender", "segurança", "update", "driver", "nvidia", "amd ", "intel", "realtek", "logitech", "bluetooth", "disco", "backup", "onedrive", "dropbox",
        "google drive", "vpn", "utilit", "mapa de caracteres", "lupa", "teclado",
    ],
    &["visual studio", "vs code", " code", "git", "python", "node", "android studio", "intellij", "pycharm", "docker", "wsl", "ubuntu", "claude", "cursor", "postman", "sql", "unity", "unreal", "godot", "java", "developer", "sdk"],
    &["spotify", "netflix", "prime video", "youtube", "vlc", "música", "music", " tv", "filmes", "movies", "media player", "twitch", "deezer", "disney", "plex", "kindle", "podcast"],
    &["discord", "whatsapp", "telegram", "instagram", "facebook", "messenger", "twitter", " x ", "signal", "skype", "slack", "reddit"],
    &["steam", "epic games", "xbox", "game", "jogo", "minecraft", "roblox", "battle.net", "riot", "valorant", "league of", "ea app", "ubisoft", "gog", "solitaire", "paciência", "fortnite"],
];
fn category_of(name: &str) -> i32 {
    let n = format!(" {} ", name.to_lowercase());
    for (k, ws) in WORDS.iter().enumerate().skip(1) {
        if ws.iter().any(|w| n.contains(w)) {
            return k as i32;
        }
    }
    NCATS - 1
}
pub fn category(name: &str) -> i32 {
    category_of(name)
}
pub fn category_count() -> i32 {
    NCATS
}
pub fn category_name(k: i32) -> String {
    if (0..NCATS).contains(&k) {
        tr(CATS[k as usize])
    } else {
        String::new()
    }
}
// ---- pastas e fixados (pedidos do Discord: IggY usava pastas no MyDockFinder; The Reaper queria os mais usados no
// começo). A lista do Launchpad é a dos apps em ordem alfabética, sem ordem própria; então uma pasta entra na posição
// do nome dela e os fixados vêm antes de tudo, na ordem em que foram fixados. Os apps são guardados pelo `parsing`
// (AUMID ou caminho), que não muda com o nome nem com o idioma.
//   %APPDATA%\Shell\launchpad-pastas.txt: uma pasta por linha, "nome<TAB>parsing<TAB>parsing..."
//   %APPDATA%\Shell\launchpad-fixados.txt: um parsing por linha
//   %APPDATA%\Shell\launchpad-ordem.txt: ordem personalizada (parsing ou "pasta:<nome>", um por linha)
// As pastas só existem com launchpad_pastas=1 (desligado por padrão: o Launchpad fica como antes, e o arquivo é
// ignorado). Fixar é uma ação explícita do menu do app e vale sempre.
/// no `view`, os valores a partir daqui são pastas (PASTA_BASE + índice da pasta), não índices de `all`
const PASTA_BASE: usize = 1 << 30;
/// o que cabe numa pasta: uma página da grade
const PASTA_MAX: usize = PER_PAGE;
fn e_pasta(v: usize) -> Option<usize> {
    v.checked_sub(PASTA_BASE)
}
struct Pasta {
    nome: String,
    apps: Vec<String>,
}
struct Dados {
    lido: bool,
    pastas: Vec<Pasta>,
    fixados: Vec<String>,
    /// ordem personalizada da grade (%APPDATA%\Shell\launchpad-ordem.txt): parsing do app ou "pasta:<nome>"
    ordem: Vec<String>,
    /// os apps de cada pasta (índices de `all`), refeitos no filter(): o desenho de cada quadro não procura nomes
    membros: Vec<Vec<usize>>,
}
static DADOS: Global<Dados> = Global::new(Dados { lido: false, pastas: Vec::new(), fixados: Vec::new(), ordem: Vec::new(), membros: Vec::new() });
fn pastas_on() -> bool {
    shell::setting("launchpad_pastas", "0") == "1"
}
/// Ajustes > Mesa e Dock > Estilo do Launchpad (pedido do Discord, 07/12/2026), `launchpad_estilo`:
///  - "auto" (padrão): segue o tema, como sempre: a grade em tela cheia no Sequoia e no Leopard, o painel Apps do
///    Spotlight no Tahoe e no Golden Gate;
///  - "classico": a grade em tela cheia em qualquer tema (no Tahoe e no Golden Gate ela usa o vidro do tema);
///  - "painel": o painel Apps do Spotlight. Ele só existe com o vidro do Tahoe e do Golden Gate (no Sequoia e no
///    Leopard o Spotlight no modo Apps é uma barra vazia): nesses temas fica a grade.
/// `launchpad_tela_cheia=1` (GitHub PR #62) vale como "classico" enquanto o estilo não foi escolhido
pub fn estilo() -> &'static str {
    match shell::setting("launchpad_estilo", "").trim() {
        "classico" => "classico",
        "painel" => "painel",
        "auto" => "auto",
        _ if shell::setting("launchpad_tela_cheia", "0") == "1" => "classico",
        _ => "auto",
    }
}
/// o Launchpad abre como o painel Apps do Spotlight (e não a grade em tela cheia)
pub fn usa_spotlight() -> bool {
    liquid::on() && estilo() != "classico"
}
fn pode_reordenar() -> bool {
    let st = s();
    st.query.is_empty() && !(liquid::on() && st.cat > 0)
}
fn chave_pasta(nome: &str) -> String {
    format!("pasta:{nome}")
}
fn chave_item(vi: usize) -> Option<String> {
    if let Some(k) = e_pasta(vi) {
        dados().pastas.get(k).map(|p| chave_pasta(&p.nome))
    } else {
        s().all.get(vi).map(|a| a.parsing.clone())
    }
}
/// tira uma foto da grade visível em `d.ordem`, preservando itens hoje fora da grade
fn capturar_ordem_visivel() {
    let vis: Vec<String> = s().view.iter().filter_map(|&vi| chave_item(vi)).collect();
    if vis.is_empty() {
        return;
    }
    let d = dados();
    let mut nova = vis;
    for antigo in &d.ordem {
        if !nova.iter().any(|k| k.eq_ignore_ascii_case(antigo)) {
            nova.push(antigo.clone());
        }
    }
    d.ordem = nova;
}
fn nome_pasta_unico(base: &str) -> String {
    let d = dados();
    if !d.pastas.iter().any(|p| p.nome.eq_ignore_ascii_case(base)) {
        return base.to_string();
    }
    for n in 2..100 {
        let cand = format!("{base} {n}");
        if !d.pastas.iter().any(|p| p.nome.eq_ignore_ascii_case(&cand)) {
            return cand;
        }
    }
    base.to_string()
}
fn dados() -> &'static mut Dados {
    let d = DADOS.get();
    if !d.lido {
        d.lido = true;
        d.pastas.clear();
        d.fixados.clear();
        // arquivos pequenos (uns poucos KB): ler aqui, na primeira abertura, não atrasa nada
        if let Ok(t) = std::fs::read_to_string(data_path("launchpad-pastas.txt")) {
            for l in t.lines() {
                let mut c = l.split('\t');
                let nome = c.next().unwrap_or("").trim().to_string();
                let apps: Vec<String> = c.filter(|x| !x.is_empty()).map(String::from).collect();
                if apps.len() >= 2 {
                    d.pastas.push(Pasta { nome, apps });
                }
            }
        }
        if let Ok(t) = std::fs::read_to_string(data_path("launchpad-fixados.txt")) {
            d.fixados = t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        }
        if let Ok(t) = std::fs::read_to_string(data_path("launchpad-ordem.txt")) {
            d.ordem = t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        }
    }
    d
}
/// grava numa thread (a interface não espera o disco)
fn salvar_dados() {
    let d = dados();
    let pastas: String = d.pastas.iter().map(|p| format!("{}\t{}\n", p.nome.replace(['\t', '\r', '\n'], " "), p.apps.join("\t"))).collect();
    let fixados: String = d.fixados.iter().map(|p| format!("{p}\n")).collect();
    let ordem: String = d.ordem.iter().map(|p| format!("{p}\n")).collect();
    std::thread::spawn(move || {
        let _ = std::fs::write(data_path("launchpad-pastas.txt"), pastas);
        let _ = std::fs::write(data_path("launchpad-fixados.txt"), fixados);
        if ordem.is_empty() {
            let _ = std::fs::remove_file(data_path("launchpad-ordem.txt"));
        } else {
            let _ = std::fs::write(data_path("launchpad-ordem.txt"), ordem);
        }
    });
}
fn fixado(parsing: &str) -> bool {
    dados().fixados.iter().any(|f| f.eq_ignore_ascii_case(parsing))
}
/// remove pastas que ficaram com um só app, mantendo esse app no lugar da pasta em `d.ordem`
fn limpar_pastas_unitarias(d: &mut Dados) {
    for p in d.pastas.iter().filter(|p| p.apps.len() == 1) {
        let ch = chave_pasta(&p.nome);
        if let Some(pos) = d.ordem.iter().position(|o| o.eq_ignore_ascii_case(&ch)) {
            d.ordem[pos] = p.apps[0].clone();
        }
    }
    d.pastas.retain(|p| p.apps.len() >= 2);
}
fn fixar(parsing: &str, sim: bool) {
    let d = dados();
    d.fixados.retain(|f| !f.eq_ignore_ascii_case(parsing));
    let n_fix = d.fixados.len();
    if sim {
        d.fixados.push(parsing.to_string());
        // um app fixado sai da pasta em que estava (aparece no começo, não dentro dela)
        for p in d.pastas.iter_mut() {
            p.apps.retain(|a| !a.eq_ignore_ascii_case(parsing));
        }
        limpar_pastas_unitarias(d);
    }
    if !d.ordem.is_empty() {
        d.ordem.retain(|o| !o.eq_ignore_ascii_case(parsing));
        let pos = n_fix.min(d.ordem.len());
        d.ordem.insert(pos, parsing.to_string());
    }
    log!("launchpad: {parsing} {}", if sim { "fixado no início" } else { "desafixado" });
    salvar_dados();
}
/// move um app ou pasta na grade para a posição `hole`; apps soltos antes do último fixado entram na zona fixa
fn mover_ordem(src_vi: usize, hole: usize) {
    let Some(src_key) = chave_item(src_vi) else { return };
    let st = s();
    let d = dados();
    let n_fix = st
        .view
        .iter()
        .filter(|&&vi| vi != src_vi && e_pasta(vi).is_none() && d.fixados.iter().any(|f| f.eq_ignore_ascii_case(&st.all[vi].parsing)))
        .count();
    let mut vis: Vec<String> = st.view.iter().filter(|&&vi| vi != src_vi).filter_map(|&vi| chave_item(vi)).collect();
    let dst = hole.min(vis.len());
    vis.insert(dst, src_key.clone());
    for antigo in &d.ordem {
        if !vis.iter().any(|k| k.eq_ignore_ascii_case(antigo)) {
            vis.push(antigo.clone());
        }
    }
    d.ordem = vis;
    if e_pasta(src_vi).is_none() {
        d.fixados.retain(|f| !f.eq_ignore_ascii_case(&src_key));
        if dst < n_fix {
            let pos = dst.min(d.fixados.len());
            d.fixados.insert(pos, src_key);
        }
    }
    salvar_dados();
    filter();
}
/// nome automático, como no Mac: a categoria do app sobre o qual o outro foi solto
fn nome_auto(nome_app: &str) -> String {
    let c = category_of(nome_app);
    if c > 0 && c < NCATS - 1 {
        tr(CATS[c as usize])
    } else {
        tr("Pasta")
    }
}
/// soltou o app `src` sobre `alvo` (outro app ou uma pasta); devolve o `vi` da pasta destino na grade
fn juntar(src: usize, alvo: usize) -> Option<usize> {
    capturar_ordem_visivel();
    let st = s();
    let ps = st.all[src].parsing.clone();
    let d = dados();
    d.fixados.retain(|f| !f.eq_ignore_ascii_case(&ps));
    for p in d.pastas.iter_mut() {
        p.apps.retain(|a| !a.eq_ignore_ascii_case(&ps));
    }
    let mut pasta_nome = String::new();
    match e_pasta(alvo) {
        Some(k) if k < d.pastas.len() => {
            if d.pastas[k].apps.len() < PASTA_MAX {
                pasta_nome = d.pastas[k].nome.clone();
                d.pastas[k].apps.push(ps.clone());
                d.ordem.retain(|o| !o.eq_ignore_ascii_case(&ps));
                log!("launchpad: {} entrou na pasta \"{}\"", st.all[src].name, d.pastas[k].nome);
            }
        }
        Some(_) => {}
        None => {
            let pa = st.all[alvo].parsing.clone();
            d.fixados.retain(|f| !f.eq_ignore_ascii_case(&pa));
            let nome = nome_pasta_unico(&nome_auto(&st.all[alvo].name));
            pasta_nome = nome.clone();
            let pasta_key = chave_pasta(&nome);
            if let Some(pos) = d.ordem.iter().position(|o| o.eq_ignore_ascii_case(&pa)) {
                d.ordem[pos] = pasta_key;
            } else {
                d.ordem.push(pasta_key);
            }
            d.ordem.retain(|o| !o.eq_ignore_ascii_case(&ps));
            log!("launchpad: pasta \"{nome}\" criada com {} e {}", st.all[alvo].name, st.all[src].name);
            d.pastas.push(Pasta { nome, apps: vec![pa, ps] });
        }
    }
    // a pasta de onde o app saiu pode ter ficado com um só: desfaz mantendo o restante no lugar dela
    limpar_pastas_unitarias(d);
    salvar_dados();
    filter();
    if pasta_nome.is_empty() {
        return None;
    }
    dados().pastas.iter().position(|p| p.nome.eq_ignore_ascii_case(&pasta_nome)).map(|k| PASTA_BASE + k)
}
/// tira o app da pasta k; com um só app a pasta se desfaz no lugar dela
fn tirar_da_pasta(k: usize, ai: usize, origem: Option<Ponto>) {
    let g = layout();
    capturar_anim_grade(&g);
    let pasta_c = centro_item_visivel(&g, PASTA_BASE + k);
    let orig_pt = origem.or_else(|| {
        if pn().aberta == Some(k) {
            let m = dados().membros.get(k)?;
            let idx = m.iter().position(|&x| x == ai)?;
            Some(painel_centro(&g, &painel_geo(&g, m.len()), idx))
        } else {
            pasta_c
        }
    });
    capturar_ordem_visivel();
    let st = s();
    let ps = st.all[ai].parsing.clone();
    let d = dados();
    let mut sobrou_ps = None;
    let mut pasta_antes = None;
    if let Some(p) = d.pastas.get_mut(k) {
        let ch = chave_pasta(&p.nome);
        pasta_antes = Some(p.nome.clone());
        p.apps.retain(|a| !a.eq_ignore_ascii_case(&ps));
        log!("launchpad: {} saiu da pasta \"{}\"", st.all[ai].name, p.nome);
        let sobrou = (p.apps.len() == 1).then(|| p.apps[0].clone());
        sobrou_ps = sobrou.clone();
        if let Some(pos) = d.ordem.iter().position(|o| o.eq_ignore_ascii_case(&ch)) {
            if let Some(restante) = sobrou {
                d.ordem[pos] = restante;
            }
            d.ordem.retain(|o| !o.eq_ignore_ascii_case(&ps));
            d.ordem.insert((pos + 1).min(d.ordem.len()), ps);
        }
    }
    fechar_pasta();
    if let Some(f) = pn().fechando.as_mut() {
        if let Some(nm) = pasta_antes {
            f.nome = nm;
        }
        f.membros.retain(|&x| x != ai);
    }
    d.pastas.retain(|p| p.apps.len() >= 2);
    salvar_dados();
    filter();
    if !anim::reduce_motion() {
        let map = ANIM_POS.get().get_or_insert_with(std::collections::HashMap::new);
        if let Some(op) = orig_pt {
            map.insert(ai, (op, st.page));
        }
        if let (Some(rp), Some(pc)) = (sobrou_ps, pasta_c) {
            if let Some(rai) = st.all.iter().position(|a| a.parsing.eq_ignore_ascii_case(&rp)) {
                map.insert(rai, (pc, st.page));
            }
        }
        ANIM_ATIVO.store(true, Ordering::Relaxed);
        ui::frame_clock(st.wnd, WM_LP_FRAME, true);
    }
}
fn desfazer_pasta(k: usize) {
    let g = layout();
    capturar_anim_grade(&g);
    let pasta_c = centro_item_visivel(&g, PASTA_BASE + k);
    let membros_antes = dados().membros.get(k).cloned().unwrap_or_default();
    let aberta = pn().aberta == Some(k);
    let origens: Vec<(usize, Ponto)> = membros_antes
        .iter()
        .enumerate()
        .filter_map(|(i, &ai)| {
            let pt0 = if aberta {
                Some(painel_centro(&g, &painel_geo(&g, membros_antes.len()), i))
            } else {
                pasta_c
            }?;
            Some((ai, pt0))
        })
        .collect();
    fechar_pasta();
    if let Some(f) = pn().fechando.as_mut() {
        f.membros.clear();
    }
    let d = dados();
    if k < d.pastas.len() {
        let ch = chave_pasta(&d.pastas[k].nome);
        let apps = d.pastas[k].apps.clone();
        log!("launchpad: pasta \"{}\" desfeita", d.pastas[k].nome);
        if let Some(pos) = d.ordem.iter().position(|o| o.eq_ignore_ascii_case(&ch)) {
            d.ordem.remove(pos);
            for (j, a) in apps.into_iter().enumerate() {
                if !d.ordem.iter().any(|o| o.eq_ignore_ascii_case(&a)) {
                    d.ordem.insert((pos + j).min(d.ordem.len()), a);
                }
            }
        }
        d.pastas.remove(k);
        salvar_dados();
    }
    filter();
    if !anim::reduce_motion() && !origens.is_empty() {
        let st = s();
        let map = ANIM_POS.get().get_or_insert_with(std::collections::HashMap::new);
        for (ai, pt0) in origens {
            map.insert(ai, (pt0, st.page));
        }
        ANIM_ATIVO.store(true, Ordering::Relaxed);
        ui::frame_clock(st.wnd, WM_LP_FRAME, true);
    }
}
// ---- painel da pasta aberta (grade de vidro no meio, nome no topo; clique fora fecha) e o arraste de um app
struct FechandoPasta {
    nome: String,
    membros: Vec<usize>,
    at: f64,
    de_e: f32,
}
struct Painel {
    aberta: Option<usize>,
    at: f64,
    press: i32,
    editando: bool,
    nome_antes: String,
    fechando: Option<FechandoPasta>,
}
static PN: Global<Painel> = Global::new(Painel { aberta: None, at: 0.0, press: -1, editando: false, nome_antes: String::new(), fechando: None });
fn pn() -> &'static mut Painel {
    PN.get()
}
fn abrir_pasta(k: usize, editar: bool) {
    let p = pn();
    p.aberta = Some(k);
    p.at = anim::now();
    p.press = -1;
    p.editando = false;
    p.fechando = None;
    build_pasta_blur(&layout());
    if editar {
        comecar_edicao();
    }
    log!("launchpad: pasta aberta");
    ui::frame_clock(s().wnd, WM_LP_FRAME, true);
}
fn fechar_pasta() {
    terminar_edicao(true);
    let p = pn();
    let now = anim::now();
    if let Some(k) = p.aberta.take() {
        let st = s();
        if !anim::reduce_motion() && st.open && !st.closing {
            let nome = dados().pastas.get(k).map(|x| x.nome.clone()).unwrap_or_default();
            let membros = dados().membros.get(k).cloned().unwrap_or_default();
            // "Animações líquidas": fecha de onde a mola de abrir está agora (pode ter passado de 1)
            let de_e = if comum::liquido::ligado() { anim::spring(((now - p.at) / 1000.0) as f32, 0.36, 0.80) } else { anim::ease(((now - p.at) / 200.0).clamp(0.0, 1.0) as f32) };
            if de_e > 0.05 {
                p.fechando = Some(FechandoPasta { nome, membros, at: now, de_e });
                ui::frame_clock(st.wnd, WM_LP_FRAME, true);
            }
        }
    }
    p.press = -1;
}
fn comecar_edicao() {
    let p = pn();
    let Some(k) = p.aberta else { return };
    if let Some(pa) = dados().pastas.get(k) {
        p.nome_antes = pa.nome.clone();
        p.editando = true;
    }
}
/// Enter ou clique fora: fica o nome digitado; Esc: volta o de antes
fn terminar_edicao(manter: bool) {
    let p = pn();
    if !p.editando {
        return;
    }
    p.editando = false;
    let Some(k) = p.aberta else { return };
    let antes = p.nome_antes.clone();
    let Some(pa) = dados().pastas.get_mut(k) else { return };
    if !manter || pa.nome.trim().is_empty() {
        pa.nome = if antes.trim().is_empty() { tr("Pasta") } else { antes.clone() };
    }
    pa.nome = pa.nome.trim().to_string();
    let novo = pa.nome.clone();
    if !antes.is_empty() && !antes.eq_ignore_ascii_case(&novo) {
        let ch_ant = chave_pasta(&antes);
        let ch_nov = chave_pasta(&novo);
        if let Some(o) = dados().ordem.iter_mut().find(|o| o.eq_ignore_ascii_case(&ch_ant)) {
            *o = ch_nov;
        }
    }
    salvar_dados();
    filter();
}
fn editando() -> bool {
    pn().editando && pn().aberta.is_some()
}
fn pn_animando() -> bool {
    let now = anim::now();
    let p = pn();
    let liq = comum::liquido::ligado() && !anim::reduce_motion();
    (p.aberta.is_some() && now - p.at < if liq { 900.0 } else { 260.0 })
        || p.fechando.as_ref().is_some_and(|f| now - f.at < if liq { 520.0 } else { 200.0 })
        || VOANDO.get().as_ref().is_some_and(|v| now - v.at < VOO_MS + 30.0)
}
fn painel_e(now: f64) -> f32 {
    let p = pn();
    if comum::liquido::ligado() && !anim::reduce_motion() {
        // "Animações líquidas": a pasta abre e fecha nas molas do popup do rust-glass (0,36 / 0,80 e 0,30 / 0,95)
        if p.aberta.is_some() {
            return anim::spring(((now - p.at) / 1000.0) as f32, 0.36, 0.80);
        } else if let Some(f) = &p.fechando {
            let t = ((now - f.at) / 1000.0) as f32;
            let e = f.de_e * (1.0 - anim::spring(t, 0.30, 0.95));
            if t > 0.5 {
                p.fechando = None;
                return 0.0;
            }
            return e.max(0.0);
        }
        return 0.0;
    }
    if p.aberta.is_some() {
        if anim::reduce_motion() { 1.0 } else { anim::ease(((now - p.at) / 200.0).clamp(0.0, 1.0) as f32) }
    } else if let Some(f) = &p.fechando {
        let t = ((now - f.at) / 160.0).clamp(0.0, 1.0) as f32;
        if t >= 1.0 {
            p.fechando = None;
            0.0
        } else {
            f.de_e * (1.0 - anim::ease(t))
        }
    } else {
        0.0
    }
}
/// ícone voando suavemente para dentro de uma pasta ao soltar (220 ms)
struct Voo {
    ai: usize,
    de: Ponto,
    para: Ponto,
    esc_fim: f32,
    esconde_mini: bool,
    at: f64,
    pasta_vi: usize,
}
const VOO_MS: f64 = 220.0;
static VOANDO: Global<Option<Voo>> = Global::new(None);
/// grade atual desfocada uma vez ao abrir uma pasta (fosco de fundo como no Mac, sem custo por quadro)
static PASTA_BLUR: Global<Option<ID2D1Bitmap1>> = Global::new(None);

fn build_pasta_blur(g: &Geo) {
    *PASTA_BLUR.get() = None;
    let st = s();
    if !st.open || st.closing || st.foto.is_some() {
        return;
    }
    let Some(dc) = ui::gpu() else { return };
    let k = ui::scale(st.wnd);
    let (bw, bh) = ((g.w * k * 0.5).round() as u32, (g.h * k * 0.5).round() as u32);
    if bw < 2 || bh < 2 {
        return;
    }
    unsafe {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        let Ok(tmp) = dc.CreateBitmap(D2D_SIZE_U { width: bw, height: bh }, None, 0, &props) else { return };
        let Ok(dst) = dc.CreateBitmap(D2D_SIZE_U { width: bw, height: bh }, None, 0, &props) else { return };
        let Ok(rt) = dc.cast::<ID2D1RenderTarget>() else { return };
        let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
        dc.SetTarget(&tmp);
        dc.SetDpi(96.0 * k * 0.5, 96.0 * k * 0.5);
        dc.BeginDraw();
        dc.SetTransform(&mat::ident());
        dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        let first = st.page * PER_PAGE;
        for idx in first..(first + PER_PAGE).min(st.view.len()) {
            let vi = st.view[idx];
            let c = cell_center(g, idx % PER_PAGE);
            if let Some(pk) = e_pasta(vi) {
                let a = g.icon * 0.86;
                desenha_pasta(&dc, &rt, &br, rf(c.x - a / 2.0, c.y - a / 2.0, c.x + a / 2.0, c.y + a / 2.0), pk);
            } else if let Some(b) = bmp(&rt, vi) {
                let art = if st.all[vi].mac { g.icon } else { g.icon * 0.80 };
                dc.DrawBitmap(&b, Some(&rf(c.x - art / 2.0, c.y - art / 2.0, c.x + art / 2.0, c.y + art / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
            }
        }
        let _ = dc.EndDraw(None, None);
        dc.SetTarget(&dst);
        dc.SetDpi(96.0, 96.0);
        dc.BeginDraw();
        dc.SetTransform(&mat::ident());
        dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        if let Ok(blur) = dc.CreateEffect(&CLSID_D2D1GaussianBlur) {
            blur.SetInput(0, &tmp, true);
            let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(12.0f32 * k).to_le_bytes());
            let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &(D2D1_BORDER_MODE_HARD.0 as u32).to_le_bytes());
            if let Ok(out) = blur.GetOutput() {
                dc.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            }
        }
        let _ = dc.EndDraw(None, None);
        dc.SetTarget(None);
        *PASTA_BLUR.get() = Some(dst);
    }
}

fn checar_sair_da_pasta(h: HWND, g: &Geo) {
    let info = ARR.get().as_ref().and_then(|a| {
        if !a.ativo {
            return None;
        }
        let k = a.de_pasta?;
        if pn().aberta != Some(k) {
            return None;
        }
        let n = dados().membros.get(k).map_or(0, |m| m.len());
        let r = painel_geo(g, n).r;
        let folga = 10.0 * g.k;
        let fora = a.p.x < r.left - folga || a.p.x > r.right + folga || a.p.y < r.top - folga || a.p.y > r.bottom + folga;
        fora.then_some((k, a.vi, a.p))
    });
    let Some((k, ai, cur_p)) = info else { return };
    // saiu da borda da pasta: tira o app da pasta, fecha o painel suavemente e continua o arraste direto na grade
    tirar_da_pasta(k, ai, Some(cur_p));
    let new_slot = s().view.iter().position(|&x| x == ai);
    if let (Some(a), Some(slot)) = (ARR.get().as_mut(), new_slot) {
        a.de_pasta = None;
        a.src_slot = slot;
        a.hole = slot;
        a.mode = DragMode::Idle;
        a.p = cur_p;
        if let Some(map) = ANIM_POS.get().as_mut() {
            map.remove(&ai);
        }
        ui::frame_clock(h, WM_LP_FRAME, true);
    }
}

fn destino_miniatura_pasta(g: &Geo, pasta_vi: usize, ai: usize) -> Option<(Ponto, f32, bool)> {
    let pasta_c = centro_item_visivel(g, pasta_vi)?;
    let k = e_pasta(pasta_vi)?;
    let membros = dados().membros.get(k)?;
    let a = g.icon * 0.86;
    let grade = if membros.len() <= 4 { 2 } else { 3 };
    let m = a * 0.13;
    let cel = (a - m * 2.0) / grade as f32;
    let esc_fim = (cel * 0.96) / g.icon;
    if let Some(j) = membros.iter().position(|&x| x == ai).filter(|&j| j < grade * grade) {
        let cx = pasta_c.x - a / 2.0 + m + cel * ((j % grade) as f32 + 0.5);
        let cy = pasta_c.y - a / 2.0 + m + cel * ((j / grade) as f32 + 0.5);
        Some((pt(cx, cy), esc_fim, true))
    } else {
        Some((pasta_c, esc_fim, false))
    }
}

fn centro_item_visivel(g: &Geo, vi: usize) -> Option<Ponto> {
    let st = s();
    let idx = st.view.iter().position(|&x| x == vi)?;
    if idx / PER_PAGE != st.page {
        return None;
    }
    Some(cell_center(g, idx % PER_PAGE))
}
fn capturar_anim_grade(g: &Geo) {
    let st = s();
    let first = st.page * PER_PAGE;
    let map = ANIM_POS.get().get_or_insert_with(std::collections::HashMap::new);
    for idx in first..(first + PER_PAGE).min(st.view.len()) {
        let vi = st.view[idx];
        map.entry(vi).or_insert((cell_center(g, idx % PER_PAGE), st.page));
    }
}
/// geometria do painel: o retângulo, a faixa do nome e o centro de cada app
struct PnGeo {
    r: RectF,
    titulo: RectF,
    cols: usize,
    x0: f32,
    y0: f32,
}
fn painel_geo(g: &Geo, n: usize) -> PnGeo {
    // proporção equilibrada (tende a quadrado: 2×2, 3×3, 4×3, 4×4…) em vez de uma faixa larga de 7 colunas
    let cols = if n <= 3 { n.max(2) } else { (n as f32).sqrt().ceil() as usize }.clamp(2, COLS);
    let rows = n.div_ceil(cols).clamp(1, ROWS);
    let (pad, titulo_h) = (34.0 * g.k, 78.0 * g.k);
    let w = cols as f32 * g.step + pad * 2.0;
    let h = titulo_h + rows as f32 * g.row_step + pad * 0.5;
    let (x, y) = ((g.w - w) / 2.0, (g.h - h) / 2.0);
    PnGeo { r: rf(x, y, x + w, y + h), titulo: rf(x + pad, y + 18.0 * g.k, x + w - pad, y + 58.0 * g.k), cols, x0: x + pad + g.step / 2.0, y0: y + titulo_h + g.icon * 0.5 }
}
fn painel_centro(g: &Geo, pg: &PnGeo, k: usize) -> Ponto {
    pt(pg.x0 + (k % pg.cols) as f32 * g.step, pg.y0 + (k / pg.cols) as f32 * g.row_step)
}
fn dentro(r: &RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
/// o app do painel sob o ponteiro (índice em `membros`)
fn hit_painel(g: &Geo, p: Ponto) -> i32 {
    let Some(k) = pn().aberta else { return -1 };
    let Some(m) = dados().membros.get(k) else { return -1 };
    let pg = painel_geo(g, m.len());
    for i in 0..m.len().min(PASTA_MAX) {
        let c = painel_centro(g, &pg, i);
        if (p.x - c.x).abs() < g.step * 0.4 && p.y > c.y - g.icon * 0.5 && p.y < c.y + 80.0 * g.k {
            return i as i32;
        }
    }
    -1
}
const REORDER_DWELL_MS: f64 = 140.0;
const MERGE_DWELL_MS: f64 = 180.0;
/// issue #1146: uma pasta espera mais que um app antes de abrir espaço; com 140 ms ela saía de baixo do ponteiro que
/// ainda ia para o centro dela, e soltar ali trocava a ordem em vez de guardar o app na pasta
const REORDER_PASTA_MS: f64 = 450.0;
/// quanto o ponteiro fica no lugar novo antes de os ícones abrirem espaço
fn espera_reordenar(pode_fundir: bool, sobre_pasta: bool) -> f64 {
    match (pode_fundir, sobre_pasta) {
        (true, true) => REORDER_PASTA_MS,
        (true, false) => REORDER_DWELL_MS,
        (false, _) => 70.0,
    }
}
/// a distância do centro (em ícones) que conta como "em cima" para fundir: a pasta vale no ícone inteiro
fn raio_fusao(pasta: bool, atual: bool) -> f32 {
    match (pasta, atual) {
        (true, true) => 0.56,
        (true, false) => 0.52,
        (false, true) => 0.45,
        (false, false) => 0.42,
    }
}
#[cfg(test)]
mod testes_fusao {
    use super::*;

    #[test]
    fn a_pasta_espera_mais_que_a_fusao_e_o_app_nao_muda() {
        assert!(espera_reordenar(true, true) > MERGE_DWELL_MS);
        assert_eq!(espera_reordenar(true, false), REORDER_DWELL_MS);
        // arrastando uma pasta não há fusão: abre espaço depressa, como antes
        assert_eq!(espera_reordenar(false, true), 70.0);
        // a pasta vale no ícone inteiro (meio ícone do centro) e o alvo atual é um pouco mais largo
        assert!(raio_fusao(true, false) >= 0.5 && raio_fusao(true, true) > raio_fusao(true, false));
        assert_eq!((raio_fusao(false, false), raio_fusao(false, true)), (0.42, 0.45));
    }
}

#[derive(Clone, Copy)]
enum DragMode {
    Idle,
    PendingReorder { hole: usize, since: f64 },
    HoverMerge { target_vi: usize, since: f64, locked: bool },
}

/// um item (app ou pasta) sendo arrastado no modo de editar
struct Arr {
    vi: usize,
    src_slot: usize,
    hole: usize,
    de_pasta: Option<usize>,
    p0: Ponto,
    p: Ponto,
    ativo: bool,
    virou_em: f64,
    mode: DragMode,
}
static ARR: Global<Option<Arr>> = Global::new(None);
/// posições animadas dos itens na grade durante o arraste (e logo após soltar)
static ANIM_POS: Global<Option<std::collections::HashMap<usize, (Ponto, usize)>>> = Global::new(None);
static ANIM_LAST: Global<f64> = Global::new(0.0);
static ANIM_ATIVO: AtomicBool = AtomicBool::new(false);

fn arrastando() -> bool {
    ARR.get().as_ref().is_some_and(|a| a.ativo)
}
fn animando_grade() -> bool {
    ANIM_ATIVO.load(Ordering::Relaxed)
}
fn limpar_anim_grade() {
    if let Some(m) = ANIM_POS.get().as_mut() {
        m.clear();
    }
    *ANIM_LAST.get() = 0.0;
    ANIM_ATIVO.store(false, Ordering::Relaxed);
}
fn novo_arr(vi: usize, src_slot: usize, de_pasta: Option<usize>, p0: Ponto) -> Arr {
    Arr { vi, src_slot, hole: src_slot, de_pasta, p0, p: p0, ativo: false, virou_em: 0.0, mode: DragMode::Idle }
}
fn slot_visual(idx: usize, src_slot: usize, hole: usize) -> usize {
    if src_slot < hole && idx > src_slot && idx <= hole {
        idx - 1
    } else if src_slot > hole && idx >= hole && idx < src_slot {
        idx + 1
    } else {
        idx
    }
}
fn slot_sob_ponteiro(g: &Geo, p: Ponto) -> usize {
    let st = s();
    let col = ((p.x - g.left) / g.step).round().clamp(0.0, (COLS - 1) as f32) as usize;
    let row = ((p.y - g.top) / g.row_step).round().clamp(0.0, (ROWS - 1) as f32) as usize;
    (st.page * PER_PAGE + row * COLS + col).min(st.view.len().saturating_sub(1))
}
/// testa o alvo de fusão usando a posição visual atual de cada ícone (simétrico em todas as direções)
fn hit_merge_visual(g: &Geo, p: Ponto, src_slot: usize, hole: usize, atual: Option<usize>) -> Option<usize> {
    let st = s();
    let mut melhor: Option<(usize, f32)> = None;
    for (idx, &vi) in st.view.iter().enumerate() {
        if idx == src_slot {
            continue;
        }
        let vslot = slot_visual(idx, src_slot, hole);
        if vslot / PER_PAGE != st.page {
            continue;
        }
        let c = cell_center(g, vslot % PER_PAGE);
        let raio = g.icon * raio_fusao(e_pasta(vi).is_some(), atual == Some(vi));
        let (dx, dy) = ((p.x - c.x).abs(), (p.y - c.y).abs());
        if dx < raio && dy < raio {
            let d2 = dx * dx + dy * dy;
            if melhor.is_none_or(|(_, md)| d2 < md) {
                melhor = Some((vi, d2));
            }
        }
    }
    melhor.map(|(vi, _)| vi)
}
/// atualiza a intenção de arraste (fundir vs. reordenar) tanto em WM_MOUSEMOVE quanto em WM_LP_FRAME
fn atualizar_arraste(g: &Geo, now: f64) {
    checar_sair_da_pasta(s().wnd, g);
    let Some(a) = ARR.get().as_mut().filter(|a| a.ativo && a.de_pasta.is_none()) else { return };
    if sliding() {
        return;
    }
    // virada de página ao encostar na borda esquerda/direita
    let st = s();
    if now - a.virou_em > 600.0 && (a.p.x < 48.0 * g.k || a.p.x > g.w - 48.0 * g.k) {
        let dir = if a.p.x < 48.0 * g.k { -1 } else { 1 };
        let np = (st.page as i32 + dir).clamp(0, pages() as i32 - 1) as usize;
        if np != st.page {
            a.virou_em = now;
            a.mode = DragMode::Idle;
            go_page(np as i32);
            return;
        }
    }
    let pode_fundir = pastas_on() && e_pasta(a.vi).is_none();
    let cur_merge = match a.mode {
        DragMode::HoverMerge { target_vi, .. } => Some(target_vi),
        _ => None,
    };
    if pode_fundir {
        if let Some(target_vi) = hit_merge_visual(g, a.p, a.src_slot, a.hole, cur_merge) {
            match a.mode {
                DragMode::HoverMerge { target_vi: t, since, locked } if t == target_vi => {
                    if !locked && now - since >= MERGE_DWELL_MS {
                        a.mode = DragMode::HoverMerge { target_vi, since, locked: true };
                    }
                }
                _ => {
                    a.mode = DragMode::HoverMerge { target_vi, since: now, locked: false };
                }
            }
            return;
        }
    }
    let novo_hole = slot_sob_ponteiro(g, a.p);
    let sobre_pasta = st.view.iter().enumerate().any(|(i, &vi)| i != a.src_slot && slot_visual(i, a.src_slot, a.hole) == novo_hole && e_pasta(vi).is_some());
    let dwell = espera_reordenar(pode_fundir, sobre_pasta);
    if novo_hole != a.hole {
        match a.mode {
            DragMode::PendingReorder { hole, since } if hole == novo_hole => {
                if now - since >= dwell {
                    a.hole = novo_hole;
                    a.mode = DragMode::Idle;
                }
            }
            _ => {
                a.mode = DragMode::PendingReorder { hole: novo_hole, since: now };
            }
        }
    } else {
        a.mode = DragMode::Idle;
    }
}
fn filter() {
    let st = s();
    let q = crate::spotlight::fold(&st.query); // sem acentos e com o "İ" do turco, como no Spotlight
    let cats = liquid::on() && st.cat > 0;
    let base: Vec<usize> = (0..st.all.len())
        .filter(|&i| {
            let a = &st.all[i];
            !(cats && category_of(&a.name) != st.cat) && !escondido(&a.name, &a.parsing) && (q.is_empty() || crate::spotlight::fold(&a.name).contains(&q))
        })
        .collect();
    let d = dados();
    let por_parsing: std::collections::HashMap<String, usize> = base.iter().map(|&i| (st.all[i].parsing.to_lowercase(), i)).collect();
    d.membros = d.pastas.iter().map(|_| Vec::new()).collect();
    // com busca ou categoria a lista é plana (os apps de dentro das pastas também aparecem, como no Mac)
    let com_pastas = pastas_on() && q.is_empty() && !cats;
    let mut view: Vec<usize> = Vec::new();
    if q.is_empty() && !cats && !d.ordem.is_empty() {
        let mut em_pasta = std::collections::HashSet::new();
        let mut pasta_por_nome: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        if com_pastas {
            for (k, p) in d.pastas.iter().enumerate() {
                let m: Vec<usize> = p.apps.iter().filter_map(|a| por_parsing.get(&a.to_lowercase()).copied()).filter(|i| !em_pasta.contains(i)).collect();
                if m.is_empty() {
                    continue;
                }
                em_pasta.extend(m.iter().copied());
                pasta_por_nome.entry(p.nome.to_lowercase()).or_insert(k);
                d.membros[k] = m;
            }
        }
        let mut usados = std::collections::HashSet::new();
        let mut pastas_usadas = std::collections::HashSet::new();
        for ch in &d.ordem {
            let low = ch.to_lowercase();
            if let Some(nome) = low.strip_prefix("pasta:") {
                if com_pastas {
                    if let Some(&k) = pasta_por_nome.get(nome) {
                        if pastas_usadas.insert(k) {
                            view.push(PASTA_BASE + k);
                        }
                    }
                }
            } else if let Some(&i) = por_parsing.get(&low) {
                if !em_pasta.contains(&i) && usados.insert(i) {
                    view.push(i);
                }
            }
        }
        // apps fixados novos que ainda não estavam em `d.ordem` entram no início
        let mut novos_fix = Vec::new();
        for f in &d.fixados {
            if let Some(&i) = por_parsing.get(&f.to_lowercase()) {
                if !em_pasta.contains(&i) && usados.insert(i) {
                    novos_fix.push(i);
                }
            }
        }
        if !novos_fix.is_empty() {
            novos_fix.extend(view);
            view = novos_fix;
        }
        // pastas ou apps novos que ainda não têm posição gravada entram ao final em ordem alfabética
        let mut resto: Vec<(String, usize)> = Vec::new();
        if com_pastas {
            for (k, p) in d.pastas.iter().enumerate() {
                if !d.membros[k].is_empty() && pastas_usadas.insert(k) {
                    resto.push((p.nome.to_lowercase(), PASTA_BASE + k));
                }
            }
        }
        resto.extend(base.iter().filter(|i| !em_pasta.contains(i) && !usados.contains(i)).map(|&i| (st.all[i].name.to_lowercase(), i)));
        resto.sort_by(|a, b| a.0.cmp(&b.0));
        view.extend(resto.into_iter().map(|(_, v)| v));
    } else {
        let mut usados = std::collections::HashSet::new();
        // fixados primeiro, na ordem em que foram fixados
        for f in &d.fixados {
            if let Some(&i) = por_parsing.get(&f.to_lowercase()) {
                if usados.insert(i) {
                    view.push(i);
                }
            }
        }
        let mut resto: Vec<(String, usize)> = Vec::new();
        if com_pastas {
            for (k, p) in d.pastas.iter().enumerate() {
                let m: Vec<usize> = p.apps.iter().filter_map(|a| por_parsing.get(&a.to_lowercase()).copied()).filter(|i| !usados.contains(i)).collect();
                if m.is_empty() {
                    continue;
                }
                usados.extend(m.iter().copied());
                resto.push((p.nome.to_lowercase(), PASTA_BASE + k));
                d.membros[k] = m;
            }
        }
        resto.extend(base.iter().filter(|i| !usados.contains(i)).map(|&i| (st.all[i].name.to_lowercase(), i)));
        resto.sort_by(|a, b| a.0.cmp(&b.0)); // estável: os apps já vêm em ordem
        view.extend(resto.into_iter().map(|(_, v)| v));
    }
    st.view = view;
    if pn().aberta.is_some_and(|k| d.membros.get(k).is_none_or(|m| m.is_empty())) {
        pn().aberta = None;
    }
    st.page = st.page.min(pages() - 1);
    settle();
}
fn pages() -> usize {
    s().view.len().div_ceil(PER_PAGE).max(1)
}
/// geometria em DIPs: no vídeo (1080 de altura), colunas a cada 216, linhas a cada 166, primeira linha em 140,
/// ícones de 108 (com a margem do ícone do Mac), nome 67 abaixo do centro, busca de 300 × 30 em y = 29, bolinhas em 930
#[derive(Clone, Copy)]
struct Geo {
    w: f32,
    h: f32,
    k: f32,
    step: f32,
    row_step: f32,
    icon: f32,
    top: f32,
    left: f32,
}
fn layout() -> Geo {
    let st = s();
    let (w, h) = match st.foto {
        Some(t) => t,
        None => unsafe {
            let mut rc = RECT::default();
            let _ = GetClientRect(st.wnd, &mut rc);
            let sc = ui::scale(st.wnd);
            (rc.right as f32 / sc, rc.bottom as f32 / sc)
        },
    };
    let k = h / 1080.0;
    let step = 216.0 * k;
    // launchpad_icones (issue #40): 1 grande (padrão), 0,85 médio, 0,7 pequeno; a grade fica
    let tam = shell::setting("launchpad_icones", "1").replace(',', ".").parse::<f32>().unwrap_or(1.0).clamp(0.6, 1.0);
    Geo { w, h, k, step, row_step: 166.0 * k, icon: 108.0 * k * tam, top: (if liquid::on() { 178.0 } else { 140.0 }) * k, left: w / 2.0 - step * (COLS - 1) as f32 / 2.0 }
}
fn cell_center(g: &Geo, k: usize) -> Ponto {
    pt(g.left + (k % COLS) as f32 * g.step, g.top + (k / COLS) as f32 * g.row_step)
}
/// o cursor da busca (x, cima, baixo em DIP), anotado ao desenhar o campo (issue #277)
static IME_CURSOR: Global<(f32, f32, f32)> = Global::new((0.0, 0.0, 0.0));
fn search_rect(g: &Geo) -> RectF {
    if liquid::on() {
        return rf(g.w / 2.0 - 240.0 * g.k, 24.0 * g.k, g.w / 2.0 + 240.0 * g.k, 64.0 * g.k);
    }
    rf(g.w / 2.0 - 150.0 * g.k, 29.0 * g.k, g.w / 2.0 + 150.0 * g.k, 59.0 * g.k)
}
/// o texto inteiro, ou "…" com o maior final dele que cabe na largura
fn fim_que_cabe(t: &str, largura: f32, mede: impl Fn(&str) -> f32) -> String {
    if mede(t) <= largura {
        return t.to_string();
    }
    let c: Vec<char> = t.chars().collect();
    // busca binária do primeiro começo que cabe
    let (mut a, mut b) = (1usize, c.len());
    while a < b {
        let m = (a + b) / 2;
        let s: String = std::iter::once('…').chain(c[m..].iter().copied()).collect();
        if mede(&s) <= largura {
            b = m;
        } else {
            a = m + 1;
        }
    }
    std::iter::once('…').chain(c[a..].iter().copied()).collect()
}
#[cfg(test)]
mod testes_busca {
    #[test]
    fn busca_longa_mostra_o_final_dentro_do_campo() {
        let mede = |t: &str| t.chars().count() as f32;
        assert_eq!(super::fim_que_cabe("abc", 5.0, mede), "abc");
        assert_eq!(super::fim_que_cabe("abcdefghij", 5.0, mede), "…ghij");
        assert_eq!(super::fim_que_cabe("abc", 0.5, mede), "…");
    }
}
fn dots_y(g: &Geo) -> f32 {
    930.0 * g.k
}
fn hit_icon(g: &Geo, p: Ponto) -> i32 {
    let st = s();
    let first = st.page * PER_PAGE;
    for k in 0..PER_PAGE.min(st.view.len().saturating_sub(first)) {
        let c = cell_center(g, k);
        if (p.x - c.x).abs() < g.step * 0.4 && p.y > c.y - g.icon * 0.5 && p.y < c.y + 80.0 * g.k {
            return (first + k) as i32;
        }
    }
    -1
}
fn make_formats(k: f32) {
    let st = s();
    if st.fmt_k == k && st.tf.is_some() {
        return;
    }
    let label = ui::format(14.0 * k, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    unsafe {
        let dots = ui::dw().CreateEllipsisTrimmingSign(&label).ok();
        let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        let _ = label.SetTrimming(&t, dots.as_ref());
    }
    st.tf = Some((label, ui::fmt(14.0 * k, DWRITE_FONT_WEIGHT_NORMAL), ui::format(13.0 * k, DWRITE_FONT_WEIGHT_NORMAL, true, DWRITE_TEXT_ALIGNMENT_LEADING)));
    st.fmt_k = k;
}
/// pílulas das categorias (Tahoe), centradas abaixo da busca
fn cat_rects(g: &Geo) -> Vec<RectF> {
    make_formats(g.k);
    let tfs = s().tf.as_ref().unwrap().1.clone();
    let (gap, h, y) = (8.0 * g.k, 30.0 * g.k, 80.0 * g.k);
    let w: Vec<f32> = cat_textos(&tfs).iter().map(|(_, tw)| tw + 30.0 * g.k).collect();
    let total: f32 = w.iter().sum::<f32>() + gap * (w.len() - 1) as f32;
    let mut x = g.w / 2.0 - total / 2.0;
    w.iter()
        .map(|&wi| {
            let r = rf(x, y, x + wi, y + h);
            x += wi + gap;
            r
        })
        .collect()
}
/// Mantém o contraste do texto branco sem escurecer mais os papéis já escuros.
fn wallpaper_shade(pixels: &[u8]) -> f32 {
    const MIN_SHADE: f32 = 0.22;
    const MAX_BACKGROUND_CHANNEL: u8 = 90;
    let peak = pixels
        .chunks_exact(4)
        .step_by(64)
        .map(|p| p[0].max(p[1]).max(p[2]))
        .max()
        .unwrap_or(0);
    if peak <= MAX_BACKGROUND_CHANNEL {
        return MIN_SHADE;
    }
    (1.0 - f32::from(MAX_BACKGROUND_CHANNEL) / f32::from(peak)).max(MIN_SHADE)
}

#[cfg(test)]
mod backdrop_tests {
    use super::wallpaper_shade;

    #[test]
    fn dark_wallpaper_keeps_base_shade() {
        assert_eq!(wallpaper_shade(&[30, 55, 80, 255]), 0.22);
        assert_eq!(wallpaper_shade(&[]), 0.22);
    }

    #[test]
    fn bright_wallpaper_gets_more_shade() {
        for pixel in [[242, 243, 247, 255], [255, 20, 50, 255]] {
            let peak = f32::from(pixel[0].max(pixel[1]).max(pixel[2]));
            assert!(peak * (1.0 - wallpaper_shade(&pixel)) <= 90.01);
        }
    }
}

/// O papel de parede do fundo, decodificado numa thread (issue #1432: o JPG lido pelo WIC na thread da interface, no
/// aquecimento 4 s depois de abrir, travou o Shell até o vigia derrubá-lo). A chave é caminho|data do arquivo.
struct Fundo {
    key: String,
    img: Option<Arc<ui::Img>>,
}
static FUNDO: Mutex<Fundo> = Mutex::new(Fundo { key: String::new(), img: None });
static FUNDO_LENDO: AtomicBool = AtomicBool::new(false);
/// o tamanho do último fundo pedido (para redesenhar quando a leitura chegar)
static FUNDO_TAM: Mutex<(i32, i32)> = Mutex::new((0, 0));
/// confere o papel de parede (Registro e disco) e decodifica numa thread; mudou: refaz o fundo na interface
fn ler_fundo() {
    if FUNDO_LENDO.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        let ci = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let path = menubar::papel_de_parede();
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        let key = format!("{path}|{mtime:?}");
        let mudou = FUNDO.lock().unwrap_or_else(|e| e.into_inner()).key != key;
        if mudou {
            let img = if path.is_empty() { None } else { ui::load_photo(&path, 2560).map(Arc::new) };
            *FUNDO.lock().unwrap_or_else(|e| e.into_inner()) = Fundo { key, img };
        }
        if ci.is_ok() {
            unsafe { CoUninitialize() };
        }
        FUNDO_LENDO.store(false, Ordering::Release);
        if mudou {
            shell::na_interface(Box::new(fundo_pronto));
        }
    });
}
/// a leitura chegou (interface): refaz o fundo já montado com o papel novo
fn fundo_pronto() {
    let (w, h) = *FUNDO_TAM.lock().unwrap_or_else(|e| e.into_inner());
    if w <= 0 || h <= 0 {
        return;
    }
    if CP.get().as_ref().is_some_and(|c| c.back_surf.is_some()) {
        desenha_comp_backdrop(w, h);
    }
    let st = s();
    if st.backdrop.is_some() && !*COMP_ON.get() {
        desenha_backdrop(w, h);
        paint();
    }
}
/// a imagem já decodificada e a chave dela (nunca lê o disco)
fn fundo_atual() -> (String, Option<Arc<ui::Img>>) {
    let f = FUNDO.lock().unwrap_or_else(|e| e.into_inner());
    (f.key.clone(), f.img.clone())
}
/// papel de parede desfocado e escurecido, desenhado em `dc` (wpx × hpx)
unsafe fn draw_backdrop(dc: &ID2D1DeviceContext, img: Option<&ui::Img>, wpx: f32, hpx: f32) {
    let mut base = Default::default();
    dc.GetTransform(&mut base);
    dc.FillRectangle(&rf(0.0, 0.0, wpx, hpx), &dc.CreateSolidColorBrush(&col(0.08, 0.12, 0.28, 1.0), None).unwrap()); // sem papel: o azul do vídeo
    let mut shade = wallpaper_shade(&[]);
    if let Some(i) = img {
        if let Some(src) = ui::bitmap(&dc.cast().unwrap(), i.w, i.h, &i.px) {
            let s_ = (wpx / i.w as f32).max(hpx / i.h as f32); // cobre a tela inteira
            if let Ok(blur) = dc.CreateEffect(&CLSID_D2D1GaussianBlur) {
                blur.SetInput(0, &src, true);
                let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(45.0f32 / s_).to_le_bytes());
                let _ = blur.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &(D2D1_BORDER_MODE_HARD.0 as u32).to_le_bytes());
                dc.SetTransform(&mat::mul(&mat::mul(&mat::scale(s_, s_, 0.0, 0.0), &mat::trans((wpx - i.w as f32 * s_) / 2.0, (hpx - i.h as f32 * s_) / 2.0)), &base));
                if let Ok(out) = blur.GetOutput() {
                    shade = wallpaper_shade(&i.px);
                    dc.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                }
                dc.SetTransform(&base);
            }
        }
    }
    if let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, shade), None) {
        dc.FillRectangle(&rf(0.0, 0.0, wpx, hpx), &br);
    }
}
/// papel de parede desfocado do tamanho da tela (feito ao abrir)
fn build_backdrop(wpx: i32, hpx: i32) {
    *FUNDO_TAM.lock().unwrap_or_else(|e| e.into_inner()) = (wpx, hpx);
    ler_fundo();
    desenha_backdrop(wpx, hpx);
}
fn desenha_backdrop(wpx: i32, hpx: i32) {
    let st = s();
    st.backdrop = None;
    let Some(dc) = ui::gpu() else { return };
    unsafe {
        let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, colorContext: std::mem::ManuallyDrop::new(None) };
        let Ok(b) = dc.CreateBitmap(D2D_SIZE_U { width: wpx as u32, height: hpx as u32 }, None, 0, &props) else { return };
        dc.SetTarget(&b);
        dc.SetDpi(96.0, 96.0);
        dc.BeginDraw();
        dc.SetTransform(&mat::ident());
        let (_, img) = fundo_atual();
        draw_backdrop(&dc, img.as_deref(), wpx as f32, hpx as f32);
        let _ = dc.EndDraw(None, None);
        dc.SetTarget(None);
        st.backdrop = Some(b);
    }
}
/// os ícones viram bitmaps no alvo de desenho atual; estilo dos ícones (Tahoe) ou cor de destaque mudou: refeitos
fn bmp(rt: &ID2D1RenderTarget, i: usize) -> Option<ID2D1Bitmap> {
    let st = s();
    let k = ui::chave_alvo(rt);
    let sk = ui::icon_style_key();
    if st.bmp_rt != k || st.style_key != sk || st.bmps.len() != st.all.len() {
        st.bmps = vec![None; st.all.len()];
        st.bmp_rt = k;
        st.style_key = sk;
    }
    if st.bmps[i].is_none() && !st.all[i].px.is_empty() {
        let a = &st.all[i];
        st.bmps[i] = ui::bitmap(rt, a.w, a.h, &icone_px(a));
    }
    st.bmps[i].clone()
}
/// os pixels do ícone como na grade
fn icone_px(a: &LApp) -> Vec<u8> {
    let mut c = a.px.clone();
    dock::cela(a.w, a.h, &mut c); // issue #45: o quadrado cinza, como no Dock
    let sty = ui::icon_style();
    if sty != "padrao" {
        ui::style_icon(a.w, a.h, &mut c, &sty);
    }
    c
}
pub fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    let g = layout();
    let k = if st.foto.is_some() { ui::foto_scale() } else { ui::scale(st.wnd) };
    let Some(dc) = ui::gpu_begin(&mut st.s, (g.w * k).round() as i32, (g.h * k).round() as i32, k) else { return };
    unsafe { paint_on(&dc, &g) };
    ui::gpu_end(&mut st.s);
}
unsafe fn paint_on(dc: &ID2D1DeviceContext, g: &Geo) {
    let st = s();
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    make_formats(g.k);
    let (tf_label, tf_search, tf_icon) = st.tf.clone().unwrap();
    let now = anim::now();
    let pagina_deslizando = st.page_at > 0.0 && now - st.page_at < page_anim_ms();
    // abrir: aparece com a curva do Mac e os ícones assentam numa mola leve; fechar: some suave
    let (mut ease, mut zoom_k);
    if st.closing {
        let t = ((now - st.closing_at) / ANIM_MS).min(1.0) as f32;
        ease = 1.0 - anim::ease_in_out(t);
        zoom_k = ease;
    } else {
        let t = ((now - st.opened_at) / 1000.0) as f32;
        ease = anim::ease((t * 1000.0 / ANIM_MS as f32).min(1.0));
        zoom_k = anim::spring(t, 0.42, 0.86);
    }
    if st.foto.is_some() || *COMP_ON.get() {
        // o compositor anima a camada inteira (opacidade e escala): a grade é desenhada parada
        ease = 1.0;
        zoom_k = 1.0;
    }
    let mut base = Default::default();
    dc.GetTransform(&mut base);
    if st.foto.is_some() {
        // a foto lê na hora
        let p = menubar::papel_de_parede();
        let img = if p.is_empty() { None } else { ui::load_photo(&p, 2560) };
        draw_backdrop(dc, img.as_ref(), g.w, g.h);
    } else {
        dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        if let Some(b) = &st.backdrop {
            dc.DrawBitmap(b, Some(&rf(0.0, 0.0, g.w, g.h)), ease, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
    }
    let usar_layer = ease < 0.999;
    if usar_layer {
        let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: ease, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
        dc.PushLayer(&lp, None);
    }
    let z = if anim::reduce_motion() { 1.0 } else { 1.10 - 0.10 * zoom_k }; // os ícones chegam um pouco maiores e assentam
    dc.SetTransform(&mat::mul(&mat::scale(z, z, g.w / 2.0, g.h / 2.0), &base));
    let mut zb = Default::default();
    dc.GetTransform(&mut zb);
    let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else {
        if usar_layer {
            dc.PopLayer();
        }
        return;
    };
    let txt = |t: &str, tf: &IDWriteTextFormat, r: RectF, c: Cor| {
        br.SetColor(&c);
        // a lupa e os outros glifos da Segoe viram o SF Symbol do macOS (ou o desenho próprio)
        if comum::simbolo::texto_icone(&dc.cast().unwrap(), t, tf, r, &br.cast().unwrap()) {
            return;
        }
        dc.DrawText(&w(t), tf, &r, &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    };
    // os nomes da grade: o mesmo desenho do DrawText, com o layout guardado (rotulos)
    let rotulo = |t: &str, tf: &IDWriteTextFormat, r: RectF, c: Cor| {
        if t.chars().nth(1).is_some() {
            if let Some(l) = layout_guardado(t, tf, r.right - r.left, r.bottom - r.top) {
                br.SetColor(&c);
                dc.DrawTextLayout(pt(r.left, r.top), &l, &br, D2D1_DRAW_TEXT_OPTIONS_NONE);
                return;
            }
        }
        txt(t, tf, r, c);
    };
    let pe = painel_e(now);
    if pe <= 0.001 && PASTA_BLUR.get().is_some() {
        *PASTA_BLUR.get() = None;
    }
    let grid_op = (1.0 - pe).clamp(0.0, 1.0);
    let ready = LISTA.lock().unwrap().ready || !st.all.is_empty();
    let grid_layer = grid_op > 0.01 && grid_op < 0.999;
    if grid_layer {
        let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: grid_op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
        dc.PushLayer(&lp, None);
    }
    if grid_op > 0.01 {
    // busca
    let sr = search_rect(g);
    let tahoe = liquid::on();
    let leo_vazio = liquid::leopard() && st.query.is_empty();
    let rad = if tahoe { (sr.bottom - sr.top) / 2.0 } else { 7.0 * g.k };
    // "Animações líquidas": o campo de busca e as categorias são vidro do rust-glass (as categorias com o toque)
    let liq = tahoe && comum::liquido::ligado();
    if tahoe {
        // o fundo de verdade (o papel de parede desfocado do Launchpad, sem o zoom da entrada): o campo pode estar dentro
        // da camada do fade, onde o shader não enxerga o alvo
        let fundo_bmp = st.backdrop.clone();
        let (zw, zh, zz) = (g.w, g.h, z);
        let mut fundo = |d: &ID2D1DeviceContext| {
            if let Some(b) = &fundo_bmp {
                let mut t = mat::ident();
                d.GetTransform(&mut t);
                d.SetTransform(&mat::mul(&mat::scale(1.0 / zz, 1.0 / zz, zw / 2.0, zh / 2.0), &t));
                d.DrawBitmap(b, Some(&rf(0.0, 0.0, zw, zh)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                d.SetTransform(&t);
            }
        };
        let f_: Option<&mut dyn FnMut(&ID2D1DeviceContext)> = if fundo_bmp.is_some() { Some(&mut fundo) } else { None };
        if !(liq && comum::kit::vidro_liquido_fundo(&rt, sr, rad, true, comum::liquido::Material::REGULAR, false, f_)) {
            liquid::tile(&rt, sr, rad, true, 1.2);
        }
        let nomes_cat = cat_textos(&tf_search);
        for (i, cr) in cat_rects(g).iter().enumerate() {
            let pr = (cr.bottom - cr.top) / 2.0;
            if i as i32 == st.cat {
                br.SetColor(&col(1.0, 1.0, 1.0, 0.30));
                dc.FillRoundedRectangle(&comum::rr(*cr, pr, pr), &br);
                liquid::rim(&rt, *cr, pr, true, 0.9, 1.0, -1.0, -1.0);
            } else if !(liq && comum::kit::vidro_liquido(&rt, *cr, pr, true, comum::liquido::Material::REGULAR, true)) {
                liquid::tile(&rt, *cr, pr, true, 0.6);
            }
            let Some((n, tw)) = nomes_cat.get(i).cloned() else { continue };
            let cx = (cr.left + cr.right) / 2.0;
            txt(&n, &tf_search, rf(cx - tw / 2.0, cr.top, cx + tw / 2.0 + 4.0, cr.bottom), col(1.0, 1.0, 1.0, if i as i32 == st.cat { 1.0 } else { 0.85 }));
        }
    } else if !leo_vazio {
        br.SetColor(&col(1.0, 1.0, 1.0, 0.08));
        dc.FillRoundedRectangle(&comum::rr(sr, rad, rad), &br);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.20));
        dc.DrawRoundedRectangle(&comum::rr(sr, rad, rad), &br, 1.0, None);
    }
    if !leo_vazio {
        let gw = 20.0 * g.k;
        let shown = if st.query.is_empty() {
            tr(if tahoe { "Buscar apps" } else { "Buscar" })
        } else {
            // uma busca maior que o campo saía para fora dele: fica o fim (onde se escreve), com … no começo
            let cabe = sr.right - sr.left - gw - if tahoe { 26.0 * g.k } else { 20.0 * g.k };
            fim_que_cabe(&st.query, cabe, |t| ui::text_width(&tf_search, t))
        };
        let tw = ui::text_width(&tf_search, &shown);
        let tx = if tahoe {
            sr.left + 16.0 * g.k
        } else if st.query.is_empty() {
            (sr.left + sr.right) / 2.0 - (tw + gw) / 2.0
        } else {
            sr.left + 10.0 * g.k
        };
        let c = col(1.0, 1.0, 1.0, if st.query.is_empty() { 0.90 } else { 0.92 });
        txt("\u{E721}", &tf_icon, rf(tx, sr.top, tx + gw, sr.bottom), c);
        // Discord ("Overtyped"): busca longa passava da caixa. Fica recortada nela, rolada para mostrar o fim (onde se digita).
        let (x0, x1) = (tx + gw, sr.right - 10.0 * g.k);
        let sobra = (tw - (x1 - x0)).max(0.0);
        // o cursor da busca, para a lista do teclado chinês/japonês aparecer embaixo dele (issue #277)
        *IME_CURSOR.get() = (if st.query.is_empty() { x0 } else { (x0 + tw).min(x1) }, sr.top, sr.bottom);
        dc.PushAxisAlignedClip(&rf(x0, sr.top, x1, sr.bottom), D2D1_ANTIALIAS_MODE_ALIASED);
        txt(&shown, &tf_search, rf(x0 - sobra, sr.top, x1 + 2.0, sr.bottom), c);
        dc.PopAxisAlignedClip();
    }
    if !ready {
        txt(&tr("Carregando apps…"), &tf_label, rf(0.0, g.h / 2.0 - 20.0, g.w, g.h / 2.0 + 20.0), col(1.0, 1.0, 1.0, 0.90));
    } else {
        let px = page_now();
        let p0 = px.floor().max(0.0) as usize;
        let p1 = (px.ceil() as usize).min(pages() - 1);
        thread_local!(static TF_LEO: IDWriteTextFormat = {
            let f = ui::format_face("Lucida Sans Unicode", 12.0, DWRITE_FONT_WEIGHT_BOLD);
            unsafe {
                let _ = comum::cjk::alinhar(&f, DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_NO_WRAP);
                let d = ui::dw().CreateEllipsisTrimmingSign(&f).ok();
                let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                let _ = f.SetTrimming(&t, d.as_ref());
            }
            f
        });
        // arraste no modo de editar: o item sai da grade e os outros abrem espaço suavemente
        let arr_info = match ARR.get().as_ref() {
            Some(a) if a.ativo && a.de_pasta.is_none() => {
                let merge_vi = match a.mode {
                    DragMode::HoverMerge { target_vi, locked: true, .. } => Some(target_vi),
                    _ => None,
                };
                Some((a.vi, a.src_slot, a.hole, merge_vi))
            }
            _ => None,
        };
        let dt_anim = {
            let last = *ANIM_LAST.get();
            *ANIM_LAST.get() = now;
            if last > 0.0 { (now - last).clamp(1.0, 64.0) as f32 } else { 16.0 }
        };
        let alpha_anim = 1.0 - (-dt_anim / 55.0).exp();
        let usar_anim = arr_info.is_some() || animando_grade();
        let mut ainda_animando = false;
        let anim_map = ANIM_POS.get().get_or_insert_with(std::collections::HashMap::new);
        for pg in p0..=p1 {
            let dx = (pg as f32 - px) * g.w; // a página desliza inteira
            let first = pg * PER_PAGE;
            let iter_range = if arr_info.is_some() { 0..st.view.len() } else { first..(first + PER_PAGE).min(st.view.len()) };
            for idx in iter_range {
                let vi = st.view[idx];
                // o item arrastado sai da grade (vai junto com o ponteiro, desenhado no fim)
                let (vslot, merge_alvo) = if let Some((arr_vi, src_slot, hole, merge_vi)) = arr_info {
                    if vi == arr_vi || idx == src_slot {
                        continue;
                    }
                    let vs = slot_visual(idx, src_slot, hole);
                    if vs / PER_PAGE != pg {
                        continue;
                    }
                    (vs, merge_vi == Some(vi))
                } else {
                    (idx, false)
                };
                let k = vslot % PER_PAGE;
                let alvo_c = cell_center(g, k);
                let mut c = if usar_anim {
                    let e = anim_map.entry(vi).or_insert((alvo_c, pg));
                    if e.1 != pg {
                        *e = (alvo_c, pg);
                    } else {
                        let (ddx, ddy) = (alvo_c.x - e.0.x, alvo_c.y - e.0.y);
                        if ddx.hypot(ddy) > 0.5 {
                            e.0.x += ddx * alpha_anim;
                            e.0.y += ddy * alpha_anim;
                            ainda_animando = true;
                        } else {
                            e.0 = alvo_c;
                        }
                    }
                    e.0
                } else {
                    alvo_c
                };
                c.x += dx;
                if c.x < -g.step || c.x > g.w + g.step {
                    continue;
                }
                if merge_alvo && pg == st.page {
                    // soltar aqui junta numa pasta: o lugar acende, como no Mac
                    let a = g.icon * 1.08;
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.28));
                    dc.FillRoundedRectangle(&comum::rr(rf(c.x - a / 2.0, c.y - a / 2.0, c.x + a / 2.0, c.y + a / 2.0), a * 0.24, a * 0.24), &br);
                }
                if let Some(pk) = e_pasta(vi) {
                    if st.jiggle {
                        let tt = ((now - st.jiggle_at) / 1000.0) as f32;
                        let ang = 2.0 * (tt * 6.2832 * 3.4 + k as f32 * 1.7).sin();
                        dc.SetTransform(&mat::mul(&mat::rot(ang, c.x, c.y), &zb));
                    }
                    let pulso = VOANDO.get().as_ref().filter(|v| v.pasta_vi == vi && now - v.at < VOO_MS).map_or(1.0, |v| {
                        let e = anim::ease(((now - v.at) / VOO_MS).clamp(0.0, 1.0) as f32);
                        1.0 + 0.08 * (std::f32::consts::PI * e).sin()
                    });
                    let a = g.icon * 0.86 * pulso;
                    let dr = rf(c.x - a / 2.0, c.y - a / 2.0, c.x + a / 2.0, c.y + a / 2.0);
                    desenha_pasta(dc, &rt, &br, dr, pk);
                    if idx as i32 == st.press {
                        br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
                        dc.FillRoundedRectangle(&comum::rr(dr, a * 0.24, a * 0.24), &br);
                    }
                    let lr = rf(c.x - g.step / 2.0 + 6.0, c.y + 57.0 * g.k, c.x + g.step / 2.0 - 6.0, c.y + 77.0 * g.k);
                    let nome = dados().pastas.get(pk).map(|p| p.nome.clone()).unwrap_or_default();
                    rotulo(&nome, &tf_label, rf(lr.left, lr.top + 1.0, lr.right, lr.bottom + 1.0), col(0.0, 0.0, 0.0, 0.35));
                    rotulo(&nome, &tf_label, lr, col(1.0, 1.0, 1.0, 0.96));
                    if st.jiggle {
                        dc.SetTransform(&zb);
                    }
                    continue;
                }
                let ai = vi;
                let art = if st.all[ai].mac { g.icon } else { g.icon * 0.80 };
                let dr = rf(c.x - art / 2.0, c.y - art / 2.0, c.x + art / 2.0, c.y + art / 2.0);
                let novo_balanco = !st.jiggle && pulsando_novo(now) && st.novos.contains(&st.all[ai].parsing.to_lowercase());
                if st.jiggle || novo_balanco {
                    // balança uns 2 graus, cada um no seu ritmo (no novo, desacelera no fim até parar)
                    let tt = ((now - if st.jiggle { st.jiggle_at } else { st.novos_at }) / 1000.0) as f32;
                    let amp = if st.jiggle { 2.0 } else { 2.0 * ((5.0 - tt) / 0.5).clamp(0.0, 1.0) };
                    // "Animações líquidas": o tremor entra numa mola BOUNCY do rust-glass (0,48 / 0,68), passando um pouco
                    let amp = if st.jiggle && comum::liquido::em_tudo() { amp * anim::spring(tt, 0.48, 0.68) } else { amp };
                    let ang = amp * (tt * 6.2832 * 3.4 + k as f32 * 1.7).sin();
                    dc.SetTransform(&mat::mul(&mat::rot(ang, c.x, c.y), &zb));
                }
                // "Animações líquidas": o ícone apertado incha e estica para o dedo (PressEffect do rust-glass)
                let mut volta_t = None;
                if comum::liquido::em_tudo() && !st.jiggle && pg == st.page {
                    if let Some((gl, _)) = comum::kit::aperto_em_vidro(&rt, dr) {
                        if (gl.right - gl.left - art).abs() > 0.05 || (gl.left - dr.left).abs() > 0.05 {
                            let mut zz = mat::ident();
                            dc.GetTransform(&mut zz);
                            let (sx, sy) = ((gl.right - gl.left) / art.max(1.0), (gl.bottom - gl.top) / art.max(1.0));
                            let m = mat::mul(&mat::scale(sx, sy, c.x, c.y), &mat::trans((gl.left + gl.right) / 2.0 - c.x, (gl.top + gl.bottom) / 2.0 - c.y));
                            dc.SetTransform(&mat::mul(&m, &zz));
                            volta_t = Some(zz);
                        }
                    }
                }
                if let Some(b) = bmp(&rt, ai) {
                    // PR #518 (Enesuygurs): tremendo, a tela inteira é redesenhada a cada quadro e o cúbico de alta
                    // qualidade em ~35 ícones girados engasgava em notebook com duas GPUs; girando, o linear não se vê.
                    // O app sendo arrastado para o Dock fica apagado no lugar dele.
                    let op = if st.arr.as_ref().is_some_and(|a| a.vi == first + k) { 0.3 } else { 1.0 };
                    // Durante a troca de página os ícones se movem a cada quadro. O cúbico de alta
                    // qualidade custa mais na GPU e não melhora visualmente um bitmap em movimento.
                    dc.DrawBitmap(&b, Some(&dr), op, if st.jiggle || novo_balanco || usar_anim || pagina_deslizando { D2D1_INTERPOLATION_MODE_LINEAR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC }, None, None);
                }
                if st.jiggle {
                    let r = 12.0 * g.k;
                    let xc = pt(dr.left + art * 0.12, dr.top + art * 0.12);
                    br.SetColor(&col(0.30, 0.30, 0.32, 0.95));
                    dc.FillEllipse(&ell(xc, r, r), &br);
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
                    dc.DrawEllipse(&ell(xc, r, r), &br, 1.2 * g.k, None);
                    let q = r * 0.42;
                    draw_strokes(dc, &br, &[(pt(xc.x - q, xc.y - q), pt(xc.x + q, xc.y + q)), (pt(xc.x - q, xc.y + q), pt(xc.x + q, xc.y - q))], 2.0 * g.k, None);
                }
                if idx as i32 == st.press {
                    br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
                    dc.FillRoundedRectangle(&comum::rr(dr, art * 0.2, art * 0.2), &br);
                }
                if let Some(zz) = volta_t {
                    dc.SetTransform(&zz);
                }
                let lr = rf(c.x - g.step / 2.0 + 6.0, c.y + 57.0 * g.k, c.x + g.step / 2.0 - 6.0, c.y + 77.0 * g.k);
                let nome = nome_guardado(ai);
                if liquid::leopard() {
                    // Mac OS X: Lucida negrito com a sombra escura do Lion
                    let tf = TF_LEO.with(|t| t.clone());
                    rotulo(&nome, &tf, rf(lr.left, lr.top + 1.5, lr.right, lr.bottom + 1.5), col(0.0, 0.0, 0.0, 0.75));
                    rotulo(&nome, &tf, lr, col(1.0, 1.0, 1.0, 0.98));
                } else {
                    rotulo(&nome, &tf_label, rf(lr.left, lr.top + 1.0, lr.right, lr.bottom + 1.0), col(0.0, 0.0, 0.0, 0.35));
                    rotulo(&nome, &tf_label, lr, col(1.0, 1.0, 1.0, 0.96));
                }
                if st.jiggle || novo_balanco {
                    dc.SetTransform(&zb);
                }
            }
        }
        if usar_anim {
            ANIM_ATIVO.store(ainda_animando, Ordering::Relaxed);
            if !ainda_animando && arr_info.is_none() {
                anim_map.clear();
            }
        }
        if st.view.is_empty() {
            txt(&tr("Nenhum resultado"), &tf_label, rf(0.0, g.h / 2.0 - 20.0, g.w, g.h / 2.0 + 20.0), col(1.0, 1.0, 1.0, 0.90));
        }
        let n = pages();
        if n > 1 {
            let (y, x0) = (dots_y(g), g.w / 2.0 - (n - 1) as f32 * 12.0 * g.k);
            for i in 0..n {
                let on = (1.0 - (i as f32 - px).abs()).max(0.0); // a bolinha acende acompanhando o deslize
                br.SetColor(&col(1.0, 1.0, 1.0, 0.35 + 0.55 * on));
                dc.FillEllipse(&ell(pt(x0 + i as f32 * 24.0 * g.k, y), 4.0 * g.k, 4.0 * g.k), &br);
            }
        }
    }
    } // if grid_op > 0.01
    if grid_layer {
        dc.PopLayer();
    }
    // ícone voando para dentro da pasta ao soltar
    if let Some(v) = VOANDO.get().as_ref() {
        let t = ((now - v.at) / VOO_MS).clamp(0.0, 1.0) as f32;
        if t >= 1.0 {
            *VOANDO.get() = None;
        } else if let Some(b) = bmp(&rt, v.ai) {
            let e = anim::ease(t);
            let cx = v.de.x + (v.para.x - v.de.x) * e;
            let cy = v.de.y + (v.para.y - v.de.y) * e;
            let esc = 1.04 + (v.esc_fim - 1.04) * e;
            let base_art = g.icon * if st.all[v.ai].mac { 1.0 } else { 0.80 };
            let art = base_art * esc;
            let op = if v.esconde_mini || t < 0.65 { 1.0 } else { ((1.0 - t) / 0.35).clamp(0.0, 1.0) };
            dc.SetTransform(&zb);
            dc.DrawBitmap(&b, Some(&rf(cx - art / 2.0, cy - art / 2.0, cx + art / 2.0, cy + art / 2.0)), op, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
    }
    if pe > 0.001 {
        if let Some(pb) = PASTA_BLUR.get().as_ref() {
            dc.SetTransform(&zb);
            dc.DrawBitmap(pb, Some(&rf(0.0, 0.0, g.w, g.h)), pe * 0.78, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
        desenha_painel(dc, &rt, &br, g, &tf_label, now, &zb, pe);
    }
    // o item arrastado (app ou pasta), por cima de tudo, seguindo o ponteiro
    if ready {
        if let Some(a) = ARR.get().as_ref().filter(|a| a.ativo) {
            dc.SetTransform(&base);
            if let Some(pk) = e_pasta(a.vi) {
                let art = g.icon * 0.94;
                desenha_pasta(dc, &rt, &br, rf(a.p.x - art / 2.0, a.p.y - art / 2.0, a.p.x + art / 2.0, a.p.y + art / 2.0), pk);
            } else if let Some(b) = bmp(&rt, a.vi) {
                let art = g.icon * if st.all[a.vi].mac { 1.08 } else { 0.86 };
                dc.DrawBitmap(&b, Some(&rf(a.p.x - art / 2.0, a.p.y - art / 2.0, a.p.x + art / 2.0, a.p.y + art / 2.0)), 0.92, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
            }
        }
    }
    dc.SetTransform(&base);
    if usar_layer {
        dc.PopLayer();
    }
}
/// o ícone da pasta: um quadrado claro translúcido com os apps em miniatura (2 × 2 até 4 apps, 3 × 3 acima disso)
unsafe fn desenha_pasta(dc: &ID2D1DeviceContext, rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, dr: RectF, k: usize) {
    let a = dr.right - dr.left;
    br.SetColor(&col(1.0, 1.0, 1.0, 0.24));
    dc.FillRoundedRectangle(&comum::rr(dr, a * 0.24, a * 0.24), br);
    br.SetColor(&col(1.0, 1.0, 1.0, 0.30));
    dc.DrawRoundedRectangle(&comum::rr(dr, a * 0.24, a * 0.24), br, 1.0, None);
    let membros = dados().membros.get(k).cloned().unwrap_or_default();
    let grade = if membros.len() <= 4 { 2 } else { 3 };
    let m = a * 0.13;
    let cel = (a - m * 2.0) / grade as f32;
    let voando_ai = VOANDO.get().as_ref().filter(|v| v.esconde_mini && v.pasta_vi == PASTA_BASE + k && anim::now() - v.at < VOO_MS).map(|v| v.ai);
    for (j, &ai) in membros.iter().take(grade * grade).enumerate() {
        if voando_ai == Some(ai) {
            continue;
        }
        let mac = s().all.get(ai).is_some_and(|app| app.mac);
        let ic = cel * if mac { 0.96 } else { 0.96 * 0.80 };
        let (cx, cy) = (dr.left + m + cel * ((j % grade) as f32 + 0.5), dr.top + m + cel * ((j / grade) as f32 + 0.5));
        if let Some(b) = bmp(rt, ai) {
            dc.DrawBitmap(&b, Some(&rf(cx - ic / 2.0, cy - ic / 2.0, cx + ic / 2.0, cy + ic / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        }
    }
}
thread_local!(static TF_TITULO: std::cell::RefCell<Option<(f32, IDWriteTextFormat)>> = const { std::cell::RefCell::new(None) });
/// a pasta aberta (ou fechando): a grade atrás se funde num desfoque fosco suave e o painel cresce/encolhe
#[allow(clippy::too_many_arguments)]
unsafe fn desenha_painel(dc: &ID2D1DeviceContext, rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, g: &Geo, tf_label: &IDWriteTextFormat, now: f64, zb: &comum::windows::Foundation::Numerics::Matrix3x2, e: f32) {
    let st = s();
    let p = pn();
    let (k_opt, membros, nome) = if let Some(k) = p.aberta {
        let m = dados().membros.get(k).cloned().unwrap_or_default();
        let n = dados().pastas.get(k).map(|x| x.nome.clone()).unwrap_or_default();
        (Some(k), m, n)
    } else if let Some(f) = &p.fechando {
        (None, f.membros.clone(), f.nome.clone())
    } else {
        return;
    };
    dc.SetTransform(zb);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.20 * e));
    dc.FillRectangle(&rf(-g.w, -g.h, g.w * 2.0, g.h * 2.0), br);
    let pg = painel_geo(g, membros.len());
    let z = 0.90 + 0.10 * e;
    dc.SetTransform(&mat::mul(&mat::scale(z, z, (pg.r.left + pg.r.right) / 2.0, (pg.r.top + pg.r.bottom) / 2.0), zb));
    let usar_lp = e < 0.999;
    if usar_lp {
        let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: e, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
        dc.PushLayer(&lp, None);
    }
    let rad = 30.0 * g.k;
    // base fosca translúcida sobre o fundo desfocado, como no Mac
    br.SetColor(&col(0.08, 0.09, 0.12, 0.22));
    dc.FillRoundedRectangle(&comum::rr(pg.r, rad, rad), br);
    br.SetColor(&col(1.0, 1.0, 1.0, 0.16));
    dc.FillRoundedRectangle(&comum::rr(pg.r, rad, rad), br);
    br.SetColor(&col(1.0, 1.0, 1.0, 0.30));
    dc.DrawRoundedRectangle(&comum::rr(pg.r, rad, rad), br, 1.0, None);
    // o nome: clicar edita (com um campo claro e o cursor no fim)
    let tf = TF_TITULO.with(|c| {
        let mut c = c.borrow_mut();
        if c.as_ref().is_none_or(|(kk, _)| *kk != g.k) {
            *c = Some((g.k, ui::format(26.0 * g.k, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, DWRITE_TEXT_ALIGNMENT_CENTER)));
        }
        c.as_ref().unwrap().1.clone()
    });
    let editando_nome = k_opt.is_some() && p.editando;
    let mostra = if editando_nome { format!("{nome}|") } else { nome };
    if editando_nome {
        let tw = ui::text_width(&tf, &mostra).max(120.0 * g.k) + 28.0 * g.k;
        let cx = (pg.titulo.left + pg.titulo.right) / 2.0;
        let r = rf(cx - tw / 2.0, pg.titulo.top, cx + tw / 2.0, pg.titulo.bottom);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.18));
        dc.FillRoundedRectangle(&comum::rr(r, 8.0 * g.k, 8.0 * g.k), br);
    }
    br.SetColor(&col(1.0, 1.0, 1.0, 0.97));
    dc.DrawText(&w(&mostra), &tf, &pg.titulo, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    let arr = k_opt.and_then(|k| ARR.get().as_ref().filter(|a| a.ativo && a.de_pasta == Some(k)).map(|a| a.vi));
    let mut zp = Default::default();
    dc.GetTransform(&mut zp);
    for (i, &ai) in membros.iter().enumerate().take(PASTA_MAX) {
        if arr == Some(ai) || ai >= st.all.len() {
            continue;
        }
        let c = painel_centro(g, &pg, i);
        if st.jiggle {
            let tt = ((now - st.jiggle_at) / 1000.0) as f32;
            let ang = 2.0 * (tt * 6.2832 * 3.4 + i as f32 * 1.7).sin();
            dc.SetTransform(&mat::mul(&mat::rot(ang, c.x, c.y), &zp));
        }
        let art = if st.all[ai].mac { g.icon } else { g.icon * 0.80 };
        let dr = rf(c.x - art / 2.0, c.y - art / 2.0, c.x + art / 2.0, c.y + art / 2.0);
        if let Some(b) = bmp(rt, ai) {
            dc.DrawBitmap(&b, Some(&dr), 1.0, if st.jiggle { D2D1_INTERPOLATION_MODE_LINEAR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC }, None, None);
        }
        if k_opt.is_some() && i as i32 == p.press {
            br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
            dc.FillRoundedRectangle(&comum::rr(dr, art * 0.2, art * 0.2), br);
        }
        let lr = rf(c.x - g.step / 2.0 + 6.0, c.y + 57.0 * g.k, c.x + g.step / 2.0 - 6.0, c.y + 77.0 * g.k);
        let n = nome_guardado(ai);
        // o layout guardado (rotulos): o mesmo desenho do DrawText sem montar o texto a cada quadro
        if let Some(l) = layout_guardado(&n, tf_label, lr.right - lr.left, lr.bottom - lr.top) {
            br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
            dc.DrawTextLayout(pt(lr.left, lr.top + 1.0), &l, br, D2D1_DRAW_TEXT_OPTIONS_NONE);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.96));
            dc.DrawTextLayout(pt(lr.left, lr.top), &l, br, D2D1_DRAW_TEXT_OPTIONS_NONE);
        }
        if st.jiggle {
            dc.SetTransform(&zp);
        }
    }
    if usar_lp {
        dc.PopLayer();
    }
    dc.SetTransform(zb);
}
fn close() {
    let st = s();
    let mut q = std::mem::take(&mut st.query);
    st.ime.cancela(st.wnd, &mut q);
    st.query = q;
    cancela_arraste();
    if !st.open || st.closing {
        return;
    }
    st.jiggle = false; // PR #518 (Enesuygurs): fechar também sai do modo tremendo (o relógio de quadros não fica ligado)
    fechar_pasta();
    pn().fechando = None;
    *PASTA_BLUR.get() = None;
    *VOANDO.get() = None;
    *ARR.get() = None;
    limpar_anim_grade();
    st.closing = true;
    st.closing_at = anim::now();
    if *COMP_ON.get() {
        ui::frame_clock(st.wnd, WM_LP_FRAME, false);
        comp_animate(true);
        unsafe {
            SetTimer(st.wnd, T_LP_CLOSE, ANIM_MS as u32 + 10, None);
        }
        return;
    }
    ui::frame_clock(st.wnd, WM_LP_FRAME, true);
}
fn launch(i: usize) {
    let st = s();
    if i >= st.all.len() {
        return;
    }
    st.novos.remove(&st.all[i].parsing.to_lowercase());
    if st.all[i].proprio {
        // app nosso sem atalho: o exe direto
        unsafe {
            ShellExecuteW(None, w!("open"), &HSTRING::from(st.all[i].parsing.as_str()), None, None, SW_SHOWNORMAL);
        }
        log!("launchpad: abrindo {}", st.all[i].name);
        close();
        return;
    }
    let target = format!("shell:AppsFolder\\{}", st.all[i].parsing);
    log!("launchpad: abrindo {}", st.all[i].name);
    apps::espera_abrir(); // o app aberto fica na frente quando o Launchpad some
    apps::abrir_item(&target, false);
    close();
}
fn lp_pt(l: LPARAM) -> Ponto {
    let k = ui::scale(s().wnd);
    pt(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k)
}
/// PR #518 (Enesuygurs): o aperto longo que ligou o modo tremendo ainda não foi solto (o soltar dele não é um clique)
static JIGGLE_SOLTAR: AtomicBool = AtomicBool::new(false);
/// PR #518: tremendo, um quadro sim, um não
static PULA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// PR #500 (Cstan0824): a soma dos passos da roda/touchpad no gesto atual
struct Roda {
    x: i32,
    y: i32,
    at: u64,
    usado: bool,
}
static RODA: Global<Roda> = Global::new(Roda { x: 0, y: 0, at: 0, usado: false });
fn wheel_page_steps(delta: i32, horizontal: bool) -> i32 {
    let passos = delta / WHEEL_DELTA as i32;
    if horizontal { passos } else { -passos }
}
#[cfg(test)]
mod wheel_tests {
    use super::wheel_page_steps;

    #[test]
    fn discrete_wheel_notches_each_advance_one_page() {
        assert_eq!(wheel_page_steps(120, false), -1);
        assert_eq!(wheel_page_steps(-120, false), 1);
        assert_eq!(wheel_page_steps(240, false), -2);
    }

    #[test]
    fn horizontal_wheel_keeps_its_direction() {
        assert_eq!(wheel_page_steps(120, true), 1);
        assert_eq!(wheel_page_steps(-120, true), -1);
    }
}
/// onde o botão (ou o dedo) desceu e se já virou arrasto de página (issue #505; a mesma ideia do PR #501 de Cstan0824)
static ARRASTE: Global<Option<(Ponto, bool)>> = Global::new(None);
fn go_page(p: i32) {
    go_page_vel(p, 0.0);
}
/// a página `p`, herdando a velocidade do dedo (páginas por segundo) na mola do rust-glass
fn go_page_vel(p: i32, vel: f32) {
    let st = s();
    let p = p.clamp(0, pages() as i32 - 1) as usize;
    if p == st.page {
        return;
    }
    if vel != 0.0 {
        PAGINA.with(|g| {
            let mut g = g.borrow_mut();
            if g.3 && g.0.velocity.abs() < vel.abs() {
                g.0.velocity = vel;
            }
        });
    }
    st.page_from = page_now();
    st.page_at = anim::now();
    st.page = p;
    ui::frame_clock(st.wnd, WM_LP_FRAME, true);
}
fn screen_pt(h: HWND, l: LPARAM) -> POINT {
    let mut sp = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
    unsafe {
        let _ = ClientToScreen(h, &mut sp);
    }
    sp
}
/// o app (parsing de shell:AppsFolder) já está fixo no Dock
fn no_dock(parsing: &str) -> bool {
    let exe = exe_de(parsing);
    apps::list().iter().any(|a| a.pinned && (a.id == format!("aumid:{}", parsing.to_lowercase()) || (!exe.is_empty() && a.exe.eq_ignore_ascii_case(&exe))))
}
// ---- arrastar um app para o Dock (como no Mac): o ícone segue o ponteiro numa janela em camadas (por cima do Dock); no
// Dock os fixos abrem espaço e, solto ali, o app fica fixo nesse lugar e o Launchpad continua aberto. Solto em outro
// lugar, nada acontece.
/// o ícone arrastado sob o ponteiro (sp: tela, px); na primeira vez desenha o app `desenha` (índice em all)
fn move_fantasma(sp: POINT, desenha: Option<usize>) {
    let st = s();
    let Some(a) = st.arr.as_ref() else { return };
    let k = ui::scale(st.wnd);
    let px = (a.lado * k).ceil() as i32;
    let pos = POINT { x: sp.x + (a.off.x * k).round() as i32 - px / 2, y: sp.y + (a.off.y * k).round() as i32 - px / 2 };
    if let Some(ai) = desenha {
        let lado = a.lado;
        let app = &st.all[ai];
        let Some(rt) = ui::begin(&mut st.fant_s, px, px, k) else { return };
        if !app.px.is_empty() {
            if let Some(b) = ui::bitmap(&rt, app.w, app.h, &icone_px(app)) {
                let r = rf(0.0, 0.0, lado, lado);
                unsafe {
                    match rt.cast::<ID2D1DeviceContext>() {
                        Ok(dc) => dc.DrawBitmap(&b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None),
                        Err(_) => rt.DrawBitmap(&b, Some(&r), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None),
                    }
                }
            }
        }
        ui::end(&mut st.fant_s, true, pos);
    }
    unsafe {
        let _ = SetWindowPos(st.fant, HWND_TOPMOST, pos.x, pos.y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
/// apertou o ícone vi (de view) em p0 e mexeu além do limite de arrasto do Windows
fn comeca_arraste(h: HWND, vi: usize, p0: Ponto, l: LPARAM) {
    let st = s();
    let g = layout();
    let ai = st.view[vi];
    let c = cell_center(&g, vi.saturating_sub(st.page * PER_PAGE));
    let art = if st.all[ai].mac { g.icon } else { g.icon * 0.80 };
    let (parsing, name) = (st.all[ai].parsing.clone(), st.all[ai].name.clone());
    let no_dock = no_dock(&parsing);
    log!("launchpad: arrastando {name}{}", if no_dock { " (já está no Dock)" } else { "" });
    st.arr = Some(ArrDock { vi, parsing, name, off: pt(c.x - p0.x, c.y - p0.y), lado: art * 1.1, no_dock, borda: false });
    move_fantasma(screen_pt(h, l), Some(ai));
    arrasta(h, l);
}
/// o ponteiro andou com o app: o ícone vai junto, o Dock abre espaço; parado perto da borda da tela, troca de página
fn arrasta(h: HWND, l: LPARAM) {
    let st = s();
    let sp = screen_pt(h, l);
    move_fantasma(sp, None);
    let Some(a) = st.arr.as_mut() else { return };
    let sobre = !a.no_dock && dock::external_drag(Some(sp));
    let (p, g) = (lp_pt(l), layout());
    let borda = !sobre && (p.x < 40.0 * g.k || p.x > g.w - 40.0 * g.k);
    if borda != a.borda {
        a.borda = borda;
        unsafe {
            if borda {
                SetTimer(h, T_LP_BORDA, 600, None);
            } else {
                let _ = KillTimer(h, T_LP_BORDA);
            }
        }
    }
}
/// o app volta para o lugar e nada acontece (fechou, perdeu o mouse...)
fn cancela_arraste() {
    let st = s();
    if st.arr.take().is_none() {
        return;
    }
    unsafe {
        let _ = KillTimer(st.wnd, T_LP_BORDA);
        let _ = ShowWindow(st.fant, SW_HIDE);
    }
    dock::external_drag(None);
}
unsafe extern "system" fn fant_proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => DefWindowProcW(h, m, wp, l),
    }
}
/// botão direito: num app, o menu do shell do Windows (no visual do Mac) com Ocultar/Alterar Ícone/Restaurar/Renomear;
/// no fundo, Ocultar Apps do Sistema e Trazer de Volta
fn right_click(h: HWND, l: LPARAM) {
    let st = s();
    if st.jiggle {
        st.jiggle = false; // PR #518 (Enesuygurs): o botão direito também sai do modo tremendo (antes era ignorado)
        paint();
        return;
    }
    let g = layout();
    let sp = screen_pt(h, l);
    // pasta aberta: num app dela, Abrir / Tirar da Pasta; no painel, Renomear Pasta; fora, fecha a pasta
    if let Some(k) = pn().aberta {
        terminar_edicao(true);
        let p = lp_pt(l);
        let membros = dados().membros.get(k).cloned().unwrap_or_default();
        let hp = hit_painel(&g, p);
        if hp >= 0 {
            let ai = membros[hp as usize];
            let id = ctxmenu::show_items(h, sp, &[MItem::new(tr("Abrir"), 1), MItem::sep(), MItem::new(tr("Tirar da Pasta"), 2)]);
            match id {
                1 => launch(ai),
                2 => tirar_da_pasta(k, ai, None),
                _ => {}
            }
        } else if dentro(&painel_geo(&g, membros.len()).r, p) {
            let id = ctxmenu::show_items(h, sp, &[MItem::new(tr("Renomear Pasta"), 1), MItem::new(tr("Desfazer Pasta"), 2)]);
            match id {
                1 => comecar_edicao(),
                2 => desfazer_pasta(k),
                _ => {}
            }
        } else {
            fechar_pasta();
        }
        paint();
        return;
    }
    let hit = hit_icon(&g, lp_pt(l));
    if let Some(k) = (hit >= 0).then(|| e_pasta(st.view[hit as usize])).flatten() {
        let id = ctxmenu::show_items(h, sp, &[MItem::new(tr("Abrir"), 1), MItem::sep(), MItem::new(tr("Renomear Pasta"), 2), MItem::new(tr("Desfazer Pasta"), 3)]);
        match id {
            1 => abrir_pasta(k, false),
            2 => abrir_pasta(k, true),
            3 => desfazer_pasta(k),
            _ => {}
        }
        paint();
        return;
    }
    if hit < 0 {
        let sem = shell::setting("launchpad_sem_sistema", "1") == "1";
        let mut items = vec![MItem::new(tr("Ocultar Apps do Sistema"), 1).checked(sem)];
        let hid = split_bar(&shell::setting("launchpad_ocultos", ""));
        if !hid.is_empty() {
            let mut sub: Vec<MItem> = hid.iter().take(40).enumerate().map(|(k, n)| MItem::new(n.clone(), 100 + k as i32)).collect();
            sub.push(MItem::sep());
            sub.push(MItem::new(tr("Trazer Todos"), 99));
            items.push(MItem::new(tr("Trazer de Volta"), 0).sub(sub));
        }
        let id = ctxmenu::show_items(h, sp, &items);
        match id {
            1 => shell::set_setting("launchpad_sem_sistema", if sem { "0" } else { "1" }),
            99 => shell::set_setting("launchpad_ocultos", ""),
            _ if id >= 100 && ((id - 100) as usize) < hid.len() => {
                let mut v = hid;
                v.remove((id - 100) as usize);
                shell::set_setting("launchpad_ocultos", &v.join("|"));
            }
            _ => {}
        }
        if id != 0 {
            filter();
        }
        paint();
        return;
    }
    let i = st.view[hit as usize];
    let (name, exe, is_proprio, is_extra) = (st.all[i].name.clone(), st.all[i].icon_exe.clone(), st.all[i].proprio, st.all[i].extra);
    // ícone próprio (como o Obter Informações do Mac): escolher outro ou voltar ao original
    let mut extra = vec![
        if is_extra { MItem::new(tr("Remover do Launchpad"), 2).icon(0xE77A) } else { MItem::new(tr("Ocultar do Launchpad"), 2).icon(0xED1A) },
        MItem::new(tr("Alterar Ícone…"), 3).icon(0xEB9F),
    ];
    if apps::has_custom_icon(&name, &exe) {
        extra.push(MItem::new(tr("Restaurar Ícone Original"), 4).icon(0xE7A7));
    }
    extra.push(MItem::new(tr("Renomear…"), 5).icon(0xE8AC)); // pedido no Discord
    // issue #556: fixar no Dock direto do Launchpad, sem abrir o app antes
    let parsing = st.all[i].parsing.clone();
    if !no_dock(&parsing) {
        extra.push(MItem::new(tr("Manter no Dock"), 6).icon(0xE718));
    }
    // pedido no Discord (The Reaper): os mais usados no começo da primeira página
    let fix = fixado(&parsing);
    extra.push(if fix { MItem::new(tr("Desafixar do Início"), 7).icon(0xE77A) } else { MItem::new(tr("Fixar no Início"), 7).icon(0xE840) });
    let (dir_menu, path) = if is_proprio {
        let dir = std::path::Path::new(&parsing).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        (dir, parsing.clone())
    } else {
        ("shell:AppsFolder".to_string(), format!("shell:AppsFolder\\{}", parsing))
    };
    ctxmenu::extra_next(extra);
    let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
    let res = ctxmenu::show(h, sp, &dir_menu, &[path], shift);
    ctxmenu::extra_next(Vec::new());
    log!("launchpad: menu de {name}{}", if res.chosen { " (comando escolhido)" } else { "" });
    if res.chosen && res.extra == 0 {
        close();
        return;
    }
    match res.extra {
        2 => {
            if is_extra {
                remover_extra(&parsing);
            } else {
                ocultar(&name);
            }
            filter();
            paint();
        }
        3 => {
            close();
            apps::choose_icon(&name, &exe);
        }
        4 => apps::restore_icon(&name, &exe),
        5 => {
            close();
            apps::renomear(&name, &exe_de(&parsing));
        }
        6 => {
            let ok = if is_proprio && apps::is_program_file(&parsing) {
                apps::pin_path(&parsing, -1)
            } else if is_proprio && std::path::Path::new(&parsing).is_dir() {
                dock::fixar_pastas(&[parsing.clone()]) > 0
            } else {
                apps::pin_apps_folder(&parsing, &name, -1)
            };
            log!("launchpad: {name} {} no Dock", if ok { "fixado" } else { "não pôde ser fixado" });
            if ok {
                dock::update();
            }
        }
        7 => {
            fixar(&parsing, !fix);
            filter();
            paint();
        }
        _ => {}
    }
}
fn query_changed() {
    let st = s();
    st.page = 0;
    filter();
    paint();
}
unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, mut l: LPARAM) -> LRESULT {
    if matches!(m, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        // o menu do shell do app precisa das mensagens do dono
        if let Some(r) = ctxmenu::forward_owner_msg(m, wp, l) {
            return r;
        }
    }
    let st = s();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            return LRESULT(0);
        }
        WM_LP_READY => {
            take_pending();
            filter();
            paint();
            return LRESULT(0);
        }
        WM_TIMER => {
            if wp.0 == T_LP_CLOSE {
                let _ = KillTimer(h, T_LP_CLOSE);
                if st.closing {
                    st.closing = false;
                    st.open = false;
                    let _ = ShowWindow(h, SW_HIDE);
                }
                return LRESULT(0);
            }
            if wp.0 == T_LP_BORDA {
                // arrastando um app, parado perto da borda: a página do lado (e de novo a cada 600 ms)
                let mut c = POINT::default();
                let mut wr = RECT::default();
                let _ = GetCursorPos(&mut c);
                let _ = GetWindowRect(h, &mut wr);
                let (k, g) = (ui::scale(h), layout());
                let x = (c.x - wr.left) as f32 / k;
                if st.arr.is_none() {
                    let _ = KillTimer(h, T_LP_BORDA);
                } else if x < 40.0 * g.k {
                    go_page(st.page as i32 - 1);
                } else if x > g.w - 40.0 * g.k {
                    go_page(st.page as i32 + 1);
                }
                return LRESULT(0);
            }
            if wp.0 == T_LP_HOLD {
                // segurou o ícone: modo tremendo
                let _ = KillTimer(h, T_LP_HOLD);
                // o item segurado já pode ser arrastado (mover sem soltar o botão), como no Mac
                if pode_reordenar() && !st.jiggle && !usa_spotlight() {
                    let p0 = ARRASTE.get().map(|a| a.0).unwrap_or(pt(0.0, 0.0));
                    let pa = pn();
                    let alvo = match pa.aberta {
                        Some(k) if pa.press >= 0 && pastas_on() => dados().membros.get(k).and_then(|m| m.get(pa.press as usize)).map(|&ai| (ai, 0, Some(k))),
                        None if st.press >= 0 => Some((st.view[st.press as usize], st.press as usize, None)),
                        _ => None,
                    };
                    if let Some((vi, src_slot, de_pasta)) = alvo {
                        *ARR.get() = Some(novo_arr(vi, src_slot, de_pasta, p0));
                    }
                    if pa.press >= 0 {
                        pa.press = -1;
                        st.press = 0; // entra no modo abaixo
                    }
                }
                if st.press >= 0 && !st.jiggle && !usa_spotlight() {
                    st.jiggle = true;
                    JIGGLE_SOLTAR.store(true, Ordering::Relaxed); // PR #518: o soltar deste aperto não é um clique
                    st.jiggle_at = anim::now();
                    st.press = -1;
                    ui::frame_clock(h, WM_LP_FRAME, true);
                    paint();
                }
            }
            return LRESULT(0);
        }
        WM_LP_FRAME => {
            ui::frame_ack(h, WM_LP_FRAME);
            // PR #518 (Enesuygurs, issue #505): mensagem postada passa na frente do clique e da tecla. Tremendo, a tela
            // leva mais que um quadro para desenhar e o próximo quadro já estava na fila: o clique nunca era lido e o
            // Launchpad parecia travado. Com clique ou tecla esperando, este quadro fica para depois.
            if (GetQueueStatus(QS_MOUSEBUTTON | QS_KEY) >> 16) != 0 {
                return LRESULT(0);
            }
            if GetCapture() == h && (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 {
                if let Some(a) = ARR.get().as_mut() {
                    let mut cp = POINT::default();
                    let _ = GetCursorPos(&mut cp);
                    let _ = ScreenToClient(h, &mut cp);
                    let k = ui::scale(h);
                    let p = pt(cp.x as f32 / k, cp.y as f32 / k);
                    a.p = p;
                    if !a.ativo && (p.x - a.p0.x).hypot(p.y - a.p0.y) > 10.0 {
                        a.ativo = true;
                        let _ = KillTimer(h, T_LP_HOLD);
                        st.press = -1;
                        pn().press = -1;
                        JIGGLE_SOLTAR.store(false, Ordering::Relaxed);
                    }
                }
            }
            let drag = arrastando();
            // tremendo (sem arrastar): um quadro sim, um não (o balanço é lento; metade do trabalho da GPU)
            if st.jiggle && !drag && !animando_grade() && !st.closing && PULA.fetch_add(1, Ordering::Relaxed) & 1 == 1 {
                return LRESULT(0);
            }
            let now = anim::now();
            if drag {
                let g = layout();
                atualizar_arraste(&g, now);
            }
            if st.closing && now - st.closing_at >= ANIM_MS {
                ui::frame_clock(h, WM_LP_FRAME, false);
                st.closing = false;
                st.open = false;
                let _ = ShowWindow(h, SW_HIDE);
                return LRESULT(0);
            }
            if !st.novos.is_empty() && st.novos_at > 0.0 && !pulsando_novo(now) {
                st.novos.clear();
                st.novos_at = 0.0;
            }
            if !st.closing && now - st.opened_at >= 650.0 && !sliding() && !st.jiggle && !pn_animando() && !pulsando_novo(now) && !drag && !animando_grade() {
                ui::frame_clock(h, WM_LP_FRAME, false); // a mola assenta
            }
            paint();
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == WA_INACTIVE as usize {
                if st.open && !st.closing {
                    log!("launchpad: perdeu o foco, fechando");
                    // pedido de 02/12/2026: um Win que o gancho não viu abriu o Iniciar/Pesquisa do Windows por cima do
                    // Launchpad; quem apertou Win queria fechar o nosso, então fecha o do Windows também (Esc)
                    let mut to = HWND(l.0 as *mut std::ffi::c_void);
                    if to.0.is_null() {
                        to = GetForegroundWindow();
                    }
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(to, Some(&mut pid));
                    let exe = crate::apps::exe_of_pid(pid).to_lowercase();
                    if crate::spotlight::e_iniciar_windows(&exe) {
                        log!("launchpad: o Win foi ao Windows com o Launchpad aberto; fechando o Iniciar também");
                        crate::spotlight::fecha_iniciar_windows();
                    }
                }
                close();
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            DESCEU.store(true, std::sync::atomic::Ordering::Relaxed);
            *ARRASTE.get() = Some((lp_pt(l), false));
            PAGINA.with(|g| g.borrow_mut().2 = anim::now());
            let g = layout();
            let p = lp_pt(l);
            *ARR.get() = None;
            if pn().aberta.is_some() {
                // a pasta aberta recebe o clique; segurar um app dela também liga o modo de editar
                st.press = -1;
                pn().press = hit_painel(&g, p);
                if pn().press >= 0 {
                    if st.jiggle {
                        let k = pn().aberta.unwrap();
                        if let Some(&ai) = dados().membros.get(k).and_then(|m| m.get(pn().press as usize)) {
                            *ARR.get() = Some(novo_arr(ai, 0, Some(k), p));
                        }
                        pn().press = -1;
                    } else {
                        SetTimer(h, T_LP_HOLD, 650, None);
                    }
                }
                SetCapture(h);
                paint();
                return LRESULT(0);
            }
            st.press = if st.jiggle { -1 } else { hit_icon(&g, p) };
            if st.press >= 0 {
                SetTimer(h, T_LP_HOLD, 650, None);
            }
            // tremendo: qualquer app ou pasta pode ser arrastado (reordenar ou fundir em pasta)
            if st.jiggle && pode_reordenar() {
                let hit = hit_icon(&g, p);
                if hit >= 0 {
                    *ARR.get() = Some(novo_arr(st.view[hit as usize], hit as usize, None, p));
                }
            }
            SetCapture(h);
            paint();
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            // arrastando um item (modo de editar): segue o ponteiro; reordena ou cria pasta com atraso suave
            if GetCapture() == h {
                if let Some(a) = ARR.get().as_mut() {
                    let p = lp_pt(l);
                    a.p = p;
                    let ativou = !a.ativo && (p.x - a.p0.x).hypot(p.y - a.p0.y) > 10.0;
                    if ativou {
                        a.ativo = true;
                        let _ = KillTimer(h, T_LP_HOLD);
                        st.press = -1;
                        pn().press = -1;
                        JIGGLE_SOLTAR.store(false, Ordering::Relaxed);
                    }
                    if a.ativo {
                        ui::frame_clock(h, WM_LP_FRAME, true);
                    }
                    return LRESULT(0);
                }
            }
            if GetCapture() == h && st.arr.is_some() {
                arrasta(h, l);
                return LRESULT(0);
            }
            // issue #505: arrastar para o lado (dedo no tablet, ou o mouse) troca de página, como no Mac
            if GetCapture() == h && !st.jiggle && pn().aberta.is_none() {
                if let Some((p0, false)) = *ARRASTE.get() {
                    let p = lp_pt(l);
                    let (dx, dy) = (p.x - p0.x, p.y - p0.y);
                    // apertou um ícone e mexeu além do limite de arrasto do Windows: o app vai junto (para o Dock)
                    let lim = (GetSystemMetrics(SM_CXDRAG).max(GetSystemMetrics(SM_CYDRAG)) as f32 / ui::scale(h)).max(6.0);
                    // review do !68: só quando o ponteiro vai mais na direção do Dock do que para o lado; senão continua sendo
                    // o deslizar que troca de página (issue #505), mesmo começando num ícone
                    let rumo_dock = match dock::posicao() {
                        1 => -dx > dy.abs(),
                        2 => dx > dy.abs(),
                        _ => dy > dx.abs(),
                    };
                    if st.press >= 0 && (st.press as usize) < st.view.len() && dx.abs().max(dy.abs()) > lim && rumo_dock {
                        *ARRASTE.get() = Some((p0, true)); // o soltar não é clique (nem fecha o Launchpad)
                        let _ = KillTimer(h, T_LP_HOLD);
                        let vi = st.press as usize;
                        st.press = -1;
                        comeca_arraste(h, vi, p0, l);
                        paint();
                    } else if dx.abs() > 60.0 && dx.abs() > dy.abs() * 1.5 {
                        *ARRASTE.get() = Some((p0, true));
                        let _ = KillTimer(h, T_LP_HOLD);
                        st.press = -1;
                        // a velocidade do arrasto vai para a mola da página (rust-glass)
                        let seg = ((anim::now() - PAGINA.with(|g| g.borrow().2)) / 1000.0).max(0.03) as f32;
                        let largura = {
                            let mut rc = RECT::default();
                            let _ = GetClientRect(h, &mut rc);
                            ((rc.right - rc.left) as f32 / ui::scale(h)).max(1.0)
                        };
                        go_page_vel(st.page as i32 + if dx < 0.0 { 1 } else { -1 }, (-dx / largura / seg).clamp(-8.0, 8.0));
                        paint();
                    }
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let arr = st.arr.take(); // antes do ReleaseCapture: o WM_CAPTURECHANGED dele não cancela o arraste
            let _ = ReleaseCapture();
            let _ = KillTimer(h, T_LP_HOLD);
            if let Some(a) = arr {
                // soltou o app arrastado: no Dock fica fixo onde o espaço abriu; em outro lugar, nada
                let _ = KillTimer(h, T_LP_BORDA);
                let _ = ShowWindow(st.fant, SW_HIDE);
                *ARRASTE.get() = None;
                DESCEU.store(false, std::sync::atomic::Ordering::Relaxed);
                st.press = -1;
                if !a.no_dock {
                    if let Some(at) = dock::external_drop(screen_pt(h, l)) {
                        let ok = apps::pin_apps_folder(&a.parsing, &a.name, at);
                        log!("launchpad: {} {} no Dock pelo arraste (lugar {at})", a.name, if ok { "fixado" } else { "não pôde ser fixado" });
                        if ok {
                            dock::update();
                        }
                    }
                }
                paint();
                return LRESULT(0);
            }
            if let Some(a) = ARR.get().take().filter(|a| a.ativo) {
                // soltou o item arrastado: sobre outro app/pasta (em modo fusão) junta; senão reordena na grade
                *ARRASTE.get() = None;
                DESCEU.store(false, std::sync::atomic::Ordering::Relaxed);
                JIGGLE_SOLTAR.store(false, Ordering::Relaxed);
                let g = layout();
                let p = lp_pt(l);
                match a.de_pasta {
                    Some(k) => {
                        let n = dados().membros.get(k).map_or(0, |m| m.len());
                        if !dentro(&painel_geo(&g, n).r, p) {
                            tirar_da_pasta(k, a.vi, Some(p));
                        }
                    }
                    None => {
                        let merge_target = match a.mode {
                            DragMode::HoverMerge { target_vi, .. } => Some(target_vi),
                            _ => None,
                        };
                        if let Some(alvo_vi) = merge_target.filter(|&tv| tv != a.vi && e_pasta(a.vi).is_none() && pastas_on()) {
                            capturar_anim_grade(&g);
                            if let Some(pasta_vi) = juntar(a.vi, alvo_vi) {
                                if !anim::reduce_motion() {
                                    if let Some((para, esc_fim, esconde_mini)) = destino_miniatura_pasta(&g, pasta_vi, a.vi) {
                                        *VOANDO.get() = Some(Voo { ai: a.vi, de: p, para, esc_fim, esconde_mini, at: anim::now(), pasta_vi });
                                    }
                                }
                            }
                            ANIM_ATIVO.store(true, Ordering::Relaxed);
                            ui::frame_clock(h, WM_LP_FRAME, true);
                        } else {
                            let dest = match a.mode {
                                DragMode::PendingReorder { hole, .. } => hole,
                                _ => a.hole,
                            };
                            // faz o próprio ícone solto deslizar suavemente do ponteiro até a nova casa
                            ANIM_POS.get().get_or_insert_with(std::collections::HashMap::new).insert(a.vi, (p, st.page));
                            ANIM_ATIVO.store(true, Ordering::Relaxed);
                            if dest != a.src_slot {
                                mover_ordem(a.vi, dest);
                            }
                            ui::frame_clock(h, WM_LP_FRAME, true);
                        }
                    }
                }
                st.press = -1;
                paint();
                return LRESULT(0);
            }
            if let Some(k) = pn().aberta {
                // clique com a pasta aberta: no nome edita; num app abre (tremendo, nada); fora do painel fecha a pasta
                *ARRASTE.get() = None;
                let sem_descer = !DESCEU.swap(false, std::sync::atomic::Ordering::Relaxed);
                let g = layout();
                let p = lp_pt(l);
                let pr = std::mem::replace(&mut pn().press, -1);
                let membros = dados().membros.get(k).cloned().unwrap_or_default();
                let pg = painel_geo(&g, membros.len());
                if st.jiggle && JIGGLE_SOLTAR.swap(false, Ordering::Relaxed) {
                    paint();
                    return LRESULT(0);
                }
                if dentro(&pg.titulo, p) {
                    if !pn().editando {
                        comecar_edicao();
                    }
                } else {
                    terminar_edicao(true);
                    let hp = hit_painel(&g, p);
                    if !dentro(&pg.r, p) {
                        fechar_pasta();
                    } else if hp >= 0 && !st.jiggle && (hp == pr || sem_descer) {
                        launch(membros[hp as usize]);
                        return LRESULT(0);
                    }
                }
                paint();
                return LRESULT(0);
            }
            *ARR.get() = None;
            if matches!(ARRASTE.get().take(), Some((_, true))) {
                // foi um arrasto de página: não abre app nem fecha o Launchpad
                DESCEU.store(false, std::sync::atomic::Ordering::Relaxed);
                st.press = -1;
                paint();
                return LRESULT(0);
            }
            // issue #313: o botão desceu nesta janela? Senão o clique só a ativou, e o soltar já abre o app
            let sem_descer = !DESCEU.swap(false, std::sync::atomic::Ordering::Relaxed);
            let g = layout();
            let p = lp_pt(l);
            if st.jiggle && JIGGLE_SOLTAR.swap(false, Ordering::Relaxed) {
                // PR #518: soltou o aperto longo que ligou o modo: fica tremendo
                st.press = -1;
                paint();
                return LRESULT(0);
            }
            if st.jiggle {
                // tremendo: o "×" tira o app; clique fora de um ícone sai do modo
                let first = st.page * PER_PAGE;
                let mut removed = None;
                for k in 0..PER_PAGE.min(st.view.len().saturating_sub(first)) {
                    let ai = st.view[first + k];
                    if e_pasta(ai).is_some() {
                        continue; // pasta não tem "×" (como no Mac)
                    }
                    let c = cell_center(&g, k);
                    let art = if st.all[ai].mac { g.icon } else { g.icon * 0.80 };
                    let (xx, yy) = (c.x - art / 2.0 + art * 0.12, c.y - art / 2.0 + art * 0.12);
                    if (p.x - xx).hypot(p.y - yy) < 16.0 * g.k {
                        removed = Some(ai);
                    }
                }
                let hit = hit_icon(&g, p);
                let pasta = (hit >= 0).then(|| e_pasta(st.view[hit as usize])).flatten();
                if let Some(r) = removed {
                    if st.all[r].extra {
                        let parsing = st.all[r].parsing.clone();
                        remover_extra(&parsing);
                    } else {
                        let name = st.all[r].name.clone();
                        ocultar(&name);
                    }
                    filter();
                } else if let Some(k) = pasta {
                    abrir_pasta(k, false); // tremendo, a pasta abre e continua no modo de editar
                } else {
                    // PR #518 (Enesuygurs): fora do "×", qualquer clique sai do modo (antes só fora dos ícones: com a
                    // tela cheia de ícones nada respondia e o Launchpad parecia travado, issue #505)
                    st.jiggle = false;
                    log!("launchpad: saiu do modo tremendo (clique)");
                }
                st.press = -1;
                paint();
                return LRESULT(0);
            }
            let hit = hit_icon(&g, p);
            let pr = st.press;
            st.press = -1;
            let sr = search_rect(&g);
            let cat = if liquid::on() { cat_rects(&g).iter().position(|r| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom) } else { None };
            if let Some(c) = cat {
                st.cat = c as i32;
                st.page = 0;
                filter();
            } else if hit >= 0 && (hit == pr || (pr < 0 && sem_descer)) {
                if let Some(k) = e_pasta(st.view[hit as usize]) {
                    abrir_pasta(k, false);
                    paint();
                    return LRESULT(0);
                }
                launch(st.view[hit as usize]);
                return LRESULT(0);
            } else if !(p.x >= sr.left && p.x < sr.right && p.y >= sr.top && p.y < sr.bottom) {
                // bolinhas trocam de página; qualquer outro lugar vazio fecha
                let n = pages();
                let (y, x0) = (dots_y(&g), g.w / 2.0 - (n - 1) as f32 * 12.0 * g.k);
                let mut dot = false;
                for i in 0..n {
                    if n > 1 && (p.x - (x0 + i as f32 * 24.0 * g.k)).abs() < 10.0 * g.k && (p.y - y).abs() < 10.0 * g.k {
                        go_page(i as i32);
                        dot = true;
                    }
                }
                if !dot && hit < 0 {
                    close();
                }
            }
            paint();
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            // outra janela tomou o mouse no meio do arraste: o app volta e nada acontece
            if st.arr.is_some() && l.0 != h.0 as isize {
                cancela_arraste();
                paint();
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            right_click(h, l);
            return LRESULT(0);
        }
        WM_CONTEXTMENU => return LRESULT(0),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            // Rodas com entalhes mandam passos inteiros: cada entalhe troca uma página. O touchpad manda frações
            // contínuas: soma os passos e limita a inércia a uma página até uma pausa de 250 ms.
            let d = ((wp.0 >> 16) as u16 as i16) as i32;
            if d == 0 || pn().aberta.is_some() {
                return LRESULT(0);
            }
            comum::liquido::rolar_em(h, -d as f32 / 120.0 * 40.0); // a luz do vidro gira um pouco (rust-glass)
            let r = RODA.get();
            let agora = GetTickCount64();
            if agora.saturating_sub(r.at) >= 250 {
                (r.x, r.y, r.usado) = (0, 0, false);
            }
            r.at = agora;
            let lado = m == WM_MOUSEHWHEEL;
            let passos = wheel_page_steps(d, lado);
            if passos != 0 {
                (r.x, r.y, r.usado) = (0, 0, true);
                go_page(st.page as i32 + passos);
                paint();
                return LRESULT(0);
            }
            if r.usado {
                return LRESULT(0);
            }
            let delta = if lado {
                r.x += d;
                r.x
            } else {
                r.y -= d;
                r.y
            };
            if delta.abs() < WHEEL_DELTA as i32 {
                return LRESULT(0);
            }
            r.usado = true;
            go_page(st.page as i32 + if delta > 0 { 1 } else { -1 });
            paint();
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(wp.0 as u16);
            if crate::shell::win_no_painel(vk.0) {
                close(); // a tecla Windows com o Launchpad aberto: fecha (o Iniciar não abre)
                return LRESULT(0);
            }
            // pasta aberta: Enter confirma o nome, Esc desfaz a edição ou fecha a pasta; as setas não trocam de página
            if pn().aberta.is_some() {
                if vk == VK_RETURN && editando() {
                    terminar_edicao(true);
                } else if vk == VK_ESCAPE {
                    if editando() {
                        terminar_edicao(false);
                    } else {
                        fechar_pasta();
                    }
                }
                paint();
                return LRESULT(0);
            }
            if vk == VK_ESCAPE && st.jiggle {
                st.jiggle = false;
            } else if vk == VK_ESCAPE {
                if !st.query.is_empty() {
                    st.query.clear();
                    filter();
                } else {
                    close();
                }
            } else if vk == VK_RIGHT || vk == VK_NEXT {
                go_page(st.page as i32 + 1);
            } else if vk == VK_LEFT || vk == VK_PRIOR {
                go_page(st.page as i32 - 1);
            } else if vk == VK_RETURN && !st.view.is_empty() && !st.query.is_empty() {
                // Enter na busca: abre o primeiro resultado (com busca não há pastas na lista; por garantia, abre a pasta)
                let v = st.view[(st.page * PER_PAGE).min(st.view.len() - 1)];
                match e_pasta(v) {
                    Some(k) => abrir_pasta(k, false),
                    None => {
                        launch(v);
                        return LRESULT(0);
                    }
                }
            }
            paint();
            return LRESULT(0);
        }
        WM_IME_SETCONTEXT => l = LPARAM(l.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)),
        // editando o nome da pasta, o IME segue o caminho do Windows (o resultado chega como WM_CHAR)
        WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_ENDCOMPOSITION if !editando() => {
            if m != WM_IME_ENDCOMPOSITION {
                let (x, t, b) = *IME_CURSOR.get();
                let sc = ui::scale(h);
                crate::composicao::posiciona(h, (x * sc) as i32, (t * sc) as i32, (b * sc) as i32);
            }
            let mut mudou = false;
            let mut q = std::mem::take(&mut st.query);
            let tratou = st.ime.trata(h, m, l, &mut q, &mut mudou);
            st.query = q;
            if tratou {
                if mudou {
                    query_changed();
                }
                return LRESULT(0);
            }
        }
        WM_CHAR if pn().aberta.is_some() => {
            // o nome da pasta sendo editado; sem edição, digitar fecha a pasta e vai para a busca
            if editando() {
                if let Some(pa) = pn().aberta.and_then(|k| dados().pastas.get_mut(k)) {
                    if wp.0 == 8 {
                        pa.nome.pop();
                    } else if wp.0 == 127 {
                        let t = pa.nome.trim_end().to_string();
                        pa.nome = t.rsplit_once(' ').map(|x| format!("{} ", x.0)).unwrap_or_default();
                    } else if wp.0 >= 32 && pa.nome.chars().count() < 40 {
                        if let Some(c) = char::from_u32(wp.0 as u32) {
                            pa.nome.push(c);
                        }
                    }
                }
                paint();
                return LRESULT(0);
            }
            if wp.0 >= 32 && wp.0 != 127 {
                fechar_pasta();
                if let Some(c) = char::from_u32(wp.0 as u32) {
                    st.query.push(c);
                }
                query_changed();
            }
            return LRESULT(0);
        }
        WM_CHAR => {
            if wp.0 == 8 {
                st.query.pop();
            } else if wp.0 == 127 {
                // Discord ("ctrl + backspace"): Ctrl+Backspace chega como o caractere 127 e entrava na busca como um
                // quadrado; apaga a palavra, como no Spotlight
                let t = st.query.trim_end().to_string();
                st.query = t.rsplit_once(' ').map(|x| format!("{} ", x.0)).unwrap_or_default();
            } else if wp.0 >= 32 {
                if let Some(c) = char::from_u32(wp.0 as u32) {
                    st.query.push(c);
                }
            } else {
                return LRESULT(0);
            }
            query_changed();
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, l)
}
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellLaunchpad"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellLaunchpad"), w!("Launchpad"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
    }
    if st.wnd.0.is_null() {
        return false;
    }
    WND.store(st.wnd.0 as isize, Ordering::Relaxed);
    unsafe {
        // issue #505 (tablet): sem isto, segurar o dedo virava clique direito do Windows (o quadrado de "segurar" e um
        // menu) e o Launchpad parecia travado; agora segurar faz a grade tremer, como no Mac. Sem os "flicks" também.
        let _ = SetPropW(st.wnd, w!("MicrosoftTabletPenServiceProperty"), HANDLE(0x0001_0001 as *mut _));
    }
    apps::ours().push(st.wnd);
    unsafe {
        // o ícone do app arrastado para o Dock (por cima dele; não pega o mouse nem o foco)
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(fant_proc), hInstance: hi, lpszClassName: w!("ShellLaunchpadArraste"), ..Default::default() });
        st.fant = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT, w!("ShellLaunchpadArraste"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
    }
    st.fant_s.hwnd = st.fant;
    apps::ours().push(st.fant);
    st.s.hwnd = st.wnd;
    ui::gpu_soltar_escondida(&mut st.s); // escondido há 2 min: solta os buffers da tela cheia
    scan();
    true
}
pub fn rescan() {
    scan();
}
pub fn icons_changed() {
    SEM_REAPROVEITAR.store(true, Ordering::Relaxed);
    scan();
}
pub fn is_open() -> bool {
    s().open && !s().closing
}
/// antes da primeira abertura: o fundo desfocado (o papel de parede borrado, a parte cara do Launchpad)
pub fn warm() {
    let st = s();
    if usa_spotlight() || st.open || st.wnd.0.is_null() || st.foto.is_some() || !motor_composicao() || !comp_init() {
        return;
    }
    let r = ui::cursor_monitor_rect();
    comp_backdrop(r.right - r.left, r.bottom - r.top);
}
pub fn toggle() {
    if crate::liquid::system1() {
        return; // System 1: o Mac de 1984 não tinha este painel (nada moderno no tema)
    }
    let _m = crate::desempenho::Abrir::new("launchpad");
    let st = s();
    // Tahoe: o Launchpad virou "Apps", o Spotlight no modo Aplicativos (exceto com o estilo Clássico, launchpad_estilo)
    if usa_spotlight() && !st.open {
        spotlight::open_mode(1);
        return;
    }
    log!("launchpad: Toggle (aberto={} fechando={})", st.open as i32, st.closing as i32);
    if st.open && !st.closing {
        close();
        return;
    }
    if !ICONS_WANTED.swap(true, Ordering::Relaxed) {
        scan();
    }
    let r = ui::cursor_monitor_rect();
    unsafe {
        let _ = KillTimer(st.wnd, T_LP_CLOSE); // abrindo de novo no meio do fechar
    }
    *COMP_ON.get() = !usa_spotlight() && motor_composicao() && comp_init();
    if *COMP_ON.get() {
        st.backdrop = None;
        comp_backdrop(r.right - r.left, r.bottom - r.top);
    } else {
        build_backdrop(r.right - r.left, r.bottom - r.top);
    }
    st.query.clear();
    st.page = 0;
    settle();
    st.jiggle = false;
    *RODA.get() = Roda { x: 0, y: 0, at: 0, usado: false }; // PR #500: o gesto começa do zero
    *ARRASTE.get() = None;
    fechar_pasta();
    pn().fechando = None;
    *PASTA_BLUR.get() = None;
    *VOANDO.get() = None;
    *ARR.get() = None;
    limpar_anim_grade();
    st.cat = 0;
    let at = SCANNED_AT.load(Ordering::Relaxed);
    if at != 0 && unsafe { GetTickCount64() } - at > 5 * 60 * 1000 {
        scan();
    }
    rotulos_limpar(); // um nome trocado nos Ajustes aparece na próxima abertura
    take_pending();
    filter();
    st.open = true;
    DESCEU.store(false, std::sync::atomic::Ordering::Relaxed);
    st.closing = false;
    st.opened_at = anim::now();
    if !st.novos.is_empty() {
        st.novos_at = st.opened_at;
        ui::frame_clock(st.wnd, WM_LP_FRAME, true);
    }
    if *COMP_ON.get() {
        // a grade pronta (parada) e as curvas entregues antes de a janela aparecer: o primeiro quadro já é o certo
        unsafe {
            let _ = SetWindowPos(st.wnd, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE);
        }
        paint();
        if let (Some(v), Some(cp)) = (&s().s.visual, CP.get().as_ref()) {
            unsafe {
                let _ = v.SetEffect(&cp.fg_fx);
                let _ = v.SetTransform(&cp.fg_sc);
            }
        }
        comp_animate(false);
        unsafe {
            let _ = SetWindowPos(st.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(st.wnd);
            let _ = SetFocus(st.wnd);
        }
        dock::raise();
        crate::ilha::raise(); // Discord (meedo): o "notch" não pisca ao abrir
        return;
    }
    unsafe {
        if let Some(v) = &s().s.visual {
            let _ = v.SetEffect(None::<&IDCompositionEffect>);
            let _ = v.SetTransform(None::<&IDCompositionTransform>);
        }
        if let Some(cp) = CP.get().as_ref() {
            let _ = cp.back_fx.SetOpacity2(0.0); // a camada do compositor fica de fora
        }
        if let Some(c) = ui::comp() {
            let _ = c.Commit();
        }
    }
    unsafe {
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
    }
    dock::raise(); // o Dock continua por cima
    crate::ilha::raise(); // a Ilha também (o "notch" piscava ao abrir, Discord)
    paint();
    ui::frame_clock(st.wnd, WM_LP_FRAME, true);
}
/// modo foto: o Launchpad aberto cobrindo a tela (`busca` digitada; `tremendo` = modo de editar)
pub fn foto(tela_w: f32, tela_h: f32, busca: &str, tremendo: bool) {
    let st = s();
    st.foto = Some((tela_w, tela_h));
    loader();
    take_pending();
    st.query = busca.into();
    st.page = 0;
    filter();
    st.open = true;
    DESCEU.store(false, std::sync::atomic::Ordering::Relaxed);
    st.jiggle = tremendo;
    st.jiggle_at = anim::now() - 130.0;
    st.s.foto_pos = (0.0, 0.0);
    paint();
}
/// modo foto --medir: só repinta (o estado do foto() continua)
pub fn foto_repinta() {
    paint();
}
