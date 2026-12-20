//! A folha Imprimir do Mac no lugar das janelas "Imprimir" do Windows (PrintDlg, PrintDlgEx e "Configurar Impressão"),
//! de qualquer programa, do mesmo jeito do painel de Cores e de Fontes (paineis.rs): a original sai da tela, uma thread
//! lê os controles dela pelos ids do comdlg32 (sem depender do idioma), a folha mostra impressora, cópias, páginas,
//! agrupar e orientação, e a resposta escreve nos mesmos controles e aperta o Imprimir. "Detalhes…" devolve a janela
//! do Windows (as Preferências do driver). `imprimir_mac=0` desliga.
//!
//! E `--folha-imprimir=<arquivo>`: a mesma folha num processo à parte, para os nossos apps imprimirem sem o PrintDlgEx
//! (a Pré-Visualização): as escolhas vão para o arquivo numa linha (comum::impressao::Opcoes).
#![allow(dead_code)]

use comum::impressao::{self, Opcoes};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::folha::{self, Ctl, Evento, Folha, Icone};
use crate::{liquid, log, semwin, shell};

// ids do comdlg32 (dlgs.h)
const RAD1: i32 = 0x420;
const RAD2: i32 = 0x421;
const RAD3: i32 = 0x422;
const CHX2: i32 = 0x411;
const EDT1: i32 = 0x480;
const EDT2: i32 = 0x481;
const EDT3: i32 = 0x482;
const CMB1: i32 = 0x470;
const CMB2: i32 = 0x471;
const CMB4: i32 = 0x473;
const BM_GETCHECK_: u32 = 0x00F0;
const BM_SETCHECK_: u32 = 0x00F1;
const CB_SELECTSTRING_: u32 = 0x014D;
const CBN_SELCHANGE_: usize = 1;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Tipo {
    /// PrintDlg "Imprimir": impressora num ComboBox (cmb4), De/Até
    Classica,
    /// PrintDlgEx: folha de propriedades, impressoras numa lista, intervalo num campo só
    Ex,
    /// "Configurar Impressão": impressora (cmb1), papel (cmb2), orientação (rad1/rad2)
    Configurar,
}
pub fn ligado() -> bool {
    shell::setting("imprimir_mac", "1") != "0" && !liquid::leopard()
}
fn hw(k: isize) -> HWND {
    HWND(k as *mut _)
}
unsafe extern "system" fn junta(c: HWND, l: LPARAM) -> BOOL {
    let v = &mut *(l.0 as *mut Vec<HWND>);
    v.push(c);
    TRUE
}
fn filhos(dlg: HWND) -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumChildWindows(dlg, Some(junta), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
/// o controle `id` (direto na janela ou dentro da página da folha de propriedades)
fn achar(dlg: HWND, id: i32) -> HWND {
    filhos(dlg).into_iter().find(|c| unsafe { GetDlgCtrlID(*c) } == id && unsafe { IsWindowVisible(*c).as_bool() }).unwrap_or_default()
}
fn classe_e(c: HWND, cls: &str) -> bool {
    !c.0.is_null() && shell::class_name(c).eq_ignore_ascii_case(cls)
}
fn tipo_de(dlg: HWND) -> Option<Tipo> {
    if shell::class_name(dlg) != "#32770" {
        return None;
    }
    let tem_btn = |id| classe_e(achar(dlg, id), "Button");
    if classe_e(achar(dlg, EDT3), "Edit") && tem_btn(RAD1) {
        if classe_e(achar(dlg, CMB4), "ComboBox") {
            return Some(Tipo::Classica);
        }
        if filhos(dlg).iter().any(|c| classe_e(*c, "SysListView32")) {
            return Some(Tipo::Ex);
        }
    }
    // a "Configurar Impressão" (a Fonte tem os mesmos combos 1136-1138, mas não tem os rádios da orientação)
    if classe_e(achar(dlg, CMB1), "ComboBox") && classe_e(achar(dlg, CMB2), "ComboBox") && tem_btn(RAD1) && tem_btn(RAD2) && achar(dlg, EDT3).0.is_null() {
        return Some(Tipo::Configurar);
    }
    None
}
fn texto(h: HWND) -> String {
    unsafe {
        let mut n = 0usize;
        if h.0.is_null() || SendMessageTimeoutW(h, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 300, Some(&mut n)).0 == 0 || n == 0 || n > 1024 {
            return String::new();
        }
        let mut b = vec![0u16; n + 1];
        let mut lidos = 0usize;
        if SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(n + 1), LPARAM(b.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 300, Some(&mut lidos)).0 == 0 {
            return String::new();
        }
        b.truncate(lidos.min(n));
        String::from_utf16_lossy(&b)
    }
}
fn envia(h: HWND, m: u32, w_: usize, l: isize) -> usize {
    let mut r = 0usize;
    unsafe {
        let _ = SendMessageTimeoutW(h, m, WPARAM(w_), LPARAM(l), SMTO_ABORTIFHUNG, 500, Some(&mut r));
    }
    r
}
fn marcado(c: HWND) -> bool {
    !c.0.is_null() && envia(c, BM_GETCHECK_, 0, 0) == 1
}
fn ativo(c: HWND) -> bool {
    !c.0.is_null() && unsafe { IsWindowEnabled(c).as_bool() }
}

// ---------------------------------------------------------------- a folha

/// o que a folha mostra
#[derive(Clone, Debug, Default)]
pub struct Estado {
    pub impressoras: Vec<String>,
    pub atual: Opcoes,
    pub tem_selecao: bool,
    pub tem_paginas: bool,
    pub tem_agrupar: bool,
    pub tem_orientacao: bool,
    pub tem_copias: bool,
    pub titulo: String,
    pub detalhes: bool,
    pub rotulo_ok: String,
}
/// índices dos controles na folha
struct Idx {
    imp: usize,
    cop: Option<usize>,
    pag: Option<usize>,
    faixa: Option<usize>,
    agr: Option<usize>,
    ori: Option<usize>,
    com_sel: bool,
}
fn monta(e: &Estado) -> (Folha, Idx) {
    let mut ctls = Vec::new();
    let sel = e.impressoras.iter().position(|p| p.eq_ignore_ascii_case(&e.atual.impressora)).unwrap_or(0);
    let mut ops = e.impressoras.clone();
    if ops.is_empty() {
        ops.push(tr("Nenhuma impressora"));
    }
    ctls.push(Ctl::Popup { rotulo: tr("Impressora:"), opcoes: ops, sel });
    let mut idx = Idx { imp: 0, cop: None, pag: None, faixa: None, agr: None, ori: None, com_sel: e.tem_selecao };
    if e.tem_copias {
        idx.cop = Some(ctls.len());
        ctls.push(Ctl::numero(&tr("Cópias:"), e.atual.copias.max(1) as i32, 1, 999));
    }
    if e.tem_paginas || e.tem_selecao {
        let mut opcoes = vec![tr("Todas")];
        if e.tem_selecao {
            opcoes.push(tr("Seleção"));
        }
        if e.tem_paginas {
            opcoes.push(tr("Intervalo"));
        }
        let s_ = if e.atual.paginas == "sel" && e.tem_selecao { 1 } else if !e.atual.paginas.is_empty() && e.tem_paginas { opcoes.len() - 1 } else { 0 };
        idx.pag = Some(ctls.len());
        ctls.push(Ctl::Segmentos { rotulo: tr("Páginas:"), opcoes, sel: s_ });
        if e.tem_paginas {
            idx.faixa = Some(ctls.len());
            let f = if e.atual.paginas == "sel" { String::new() } else { e.atual.paginas.clone() };
            ctls.push(Ctl::campo("", &f, &tr("por exemplo, 1-3, 5")));
        }
    }
    if e.tem_agrupar {
        idx.agr = Some(ctls.len());
        ctls.push(Ctl::Marca { rotulo: tr("Agrupar páginas"), on: e.atual.agrupar });
    }
    if e.tem_orientacao {
        idx.ori = Some(ctls.len());
        ctls.push(Ctl::Segmentos { rotulo: tr("Orientação:"), opcoes: vec![tr("Retrato"), tr("Paisagem")], sel: e.atual.paisagem as usize });
    }
    let f = Folha {
        titulo: if e.titulo.is_empty() { tr("Imprimir") } else { e.titulo.clone() },
        icone: Icone::Simbolo("printer.fill".into()),
        ctls,
        botoes: vec![tr("Cancelar"), if e.rotulo_ok.is_empty() { tr("Imprimir") } else { e.rotulo_ok.clone() }],
        botoes_esq: if e.detalhes { vec![tr("Detalhes…")] } else { Vec::new() },
        esc: 0,
        largura: 460.0,
        rotulos: 100.0,
        ..Default::default()
    };
    (f, idx)
}
fn le(f: &Folha, idx: &Idx, e: &Estado) -> Opcoes {
    let imp = e.impressoras.get(f.ctls[idx.imp].escolha()).cloned().unwrap_or_default();
    let copias = idx.cop.map(|i| f.ctls[i].valor() as u32).unwrap_or(1);
    let agrupar = idx.agr.map(|i| f.ctls[i].marcado()).unwrap_or(false);
    let paisagem = idx.ori.map(|i| f.ctls[i].escolha() == 1).unwrap_or(false);
    let mut paginas = String::new();
    if let Some(i) = idx.pag {
        let s_ = f.ctls[i].escolha();
        if s_ == 1 && idx.com_sel {
            paginas = "sel".into();
        } else if s_ > 0 {
            paginas = idx.faixa.map(|k| f.ctls[k].texto()).unwrap_or_default().trim().to_string();
        }
    }
    Opcoes { impressora: imp, copias, agrupar, paginas, paisagem }
}
/// mostra a folha; `fim` recebe Some(escolhas), None (Cancelar) ou o pedido de Detalhes (Err)
fn mostra(e: Estado, fim: Box<dyn FnOnce(std::result::Result<Option<Opcoes>, ()>)>) -> bool {
    let (fo, idx) = monta(&e);
    let mut fim = Some(fim);
    folha::abrir(
        fo,
        Box::new(move |ev, f| {
            match ev {
                Evento::Mudou(i) if Some(i) == idx.faixa => {
                    // escreveu um intervalo: o segmento vai para "Intervalo"
                    if let Some(p) = idx.pag {
                        if let Ctl::Segmentos { opcoes, sel, .. } = &mut f.ctls[p] {
                            *sel = opcoes.len() - 1;
                        }
                    }
                    false
                }
                Evento::Botao(b) => {
                    let r = match b {
                        1 => Ok(Some(le(f, &idx, &e))),
                        100 => Err(()),
                        _ => Ok(None),
                    };
                    if let Some(fim) = fim.take() {
                        fim(r);
                    }
                    true
                }
                _ => false,
            }
        }),
    )
}

// ---------------------------------------------------------------- as janelas do Windows

/// uma #32770 apareceu (semwin.rs): é uma janela de impressão? Então sai da tela e a folha do Mac abre
pub fn olhar(h: HWND) -> bool {
    if !ligado() {
        return false;
    }
    let Some(t) = tipo_de(h) else { return false };
    if folha::aberta() || semwin::tira_da_tela(h).is_none() {
        return true;
    }
    let hh = h.0 as isize;
    std::thread::spawn(move || {
        let e = ler(hw(hh), t);
        shell::na_interface(Box::new(move || {
            let h = hw(hh);
            let ok = mostra(
                e,
                Box::new(move |r| match r {
                    Ok(Some(o)) => {
                        std::thread::spawn(move || aplicar(hw(hh), t, o, true));
                    }
                    Ok(None) => {
                        std::thread::spawn(move || aplicar(hw(hh), t, Opcoes::default(), false));
                    }
                    Err(()) => {
                        semwin::devolve(hw(hh));
                        shell::traz_pra_frente(hw(hh));
                    }
                }),
            );
            if !ok {
                semwin::devolve(h);
            } else {
                log!("imprimir: {t:?} na folha do Mac");
            }
        }));
    });
    true
}
/// o nome do item escolhido da lista de impressoras do PrintDlgEx (UI Automation)
fn selecionada_na_lista(dlg: HWND) -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let lista = filhos(dlg).into_iter().find(|c| classe_e(*c, "SysListView32"))?;
        let el = uia.ElementFromHandle(lista).ok()?;
        let sp = el.GetCurrentPatternAs::<IUIAutomationSelectionPattern>(UIA_SelectionPatternId).ok()?;
        let arr = sp.GetCurrentSelection().ok()?;
        if arr.Length().unwrap_or(0) == 0 {
            return None;
        }
        arr.GetElement(0).and_then(|e| e.CurrentName()).map(|b| b.to_string()).ok()
    }
}
fn escolhe_na_lista(dlg: HWND, nome: &str) -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return false };
        let Some(lista) = filhos(dlg).into_iter().find(|c| classe_e(*c, "SysListView32")) else { return false };
        let Ok(el) = uia.ElementFromHandle(lista) else { return false };
        let Ok(c) = uia.CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(nome))) else { return false };
        let Ok(it) = el.FindFirst(TreeScope_Children, &c) else { return false };
        it.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId).and_then(|s_| s_.Select()).is_ok()
    }
}
fn ler(dlg: HWND, t: Tipo) -> Estado {
    let (imps, padrao) = impressao::impressoras();
    let atual_imp = match t {
        Tipo::Classica => texto(achar(dlg, CMB4)),
        Tipo::Configurar => texto(achar(dlg, CMB1)),
        Tipo::Ex => selecionada_na_lista(dlg).unwrap_or_default(),
    };
    let atual_imp = if imps.iter().any(|p| p.eq_ignore_ascii_case(&atual_imp)) { atual_imp } else { padrao };
    let mut e = Estado { impressoras: imps, detalhes: true, ..Default::default() };
    e.atual.impressora = atual_imp;
    match t {
        Tipo::Configurar => {
            e.tem_orientacao = true;
            e.atual.paisagem = marcado(achar(dlg, RAD2));
            e.titulo = tr("Configurar Página");
            e.rotulo_ok = "OK".into();
        }
        _ => {
            e.tem_copias = true;
            e.atual.copias = texto(achar(dlg, EDT3)).trim().parse().unwrap_or(1);
            e.tem_selecao = ativo(achar(dlg, RAD2));
            e.tem_paginas = ativo(achar(dlg, RAD3));
            let chx = achar(dlg, CHX2);
            e.tem_agrupar = ativo(chx);
            e.atual.agrupar = marcado(chx);
            if marcado(achar(dlg, RAD2)) {
                e.atual.paginas = "sel".into();
            } else if marcado(achar(dlg, RAD3)) {
                e.atual.paginas = if t == Tipo::Classica { format!("{}-{}", texto(achar(dlg, EDT1)).trim(), texto(achar(dlg, EDT2)).trim()) } else { texto(achar(dlg, EDT1)) };
            }
        }
    }
    e
}
/// marca o rádio `id` (e desmarca os do grupo) como um clique: BM_SETCHECK e o BN_CLICKED para a dona dele
fn radio(dlg: HWND, id: i32, grupo: &[i32]) {
    for &g in grupo {
        let c = achar(dlg, g);
        if !c.0.is_null() {
            envia(c, BM_SETCHECK_, (g == id) as usize, 0);
        }
    }
    let c = achar(dlg, id);
    if !c.0.is_null() {
        unsafe {
            let pai = GetParent(c).unwrap_or(dlg);
            envia(pai, WM_COMMAND, id as usize, c.0 as isize);
        }
    }
}
fn escreve(c: HWND, t: &str) {
    if c.0.is_null() {
        return;
    }
    let w_ = wz(t);
    envia(c, WM_SETTEXT, 0, w_.as_ptr() as isize);
    unsafe {
        let id = GetDlgCtrlID(c);
        if let Ok(pai) = GetParent(c) {
            envia(pai, WM_COMMAND, (id as usize) | (0x0300 << 16), c.0 as isize); // EN_CHANGE
        }
    }
}
fn aplicar(dlg: HWND, t: Tipo, o: Opcoes, ok: bool) {
    unsafe {
        if !IsWindow(dlg).as_bool() {
            return;
        }
        if !ok {
            let _ = PostMessageW(dlg, WM_COMMAND, WPARAM(IDCANCEL.0 as usize), LPARAM(0));
            return;
        }
    }
    // a impressora primeiro (trocar de impressora refaz o resto da janela)
    match t {
        Tipo::Classica | Tipo::Configurar => {
            let cb = achar(dlg, if t == Tipo::Classica { CMB4 } else { CMB1 });
            let w_ = wz(&o.impressora);
            if envia(cb, CB_SELECTSTRING_, usize::MAX, w_.as_ptr() as isize) != usize::MAX {
                let id = unsafe { GetDlgCtrlID(cb) } as usize;
                let pai = unsafe { GetParent(cb).unwrap_or(dlg) };
                envia(pai, WM_COMMAND, id | (CBN_SELCHANGE_ << 16), cb.0 as isize);
            }
        }
        Tipo::Ex => {
            escolhe_na_lista(dlg, &o.impressora);
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(250));
    match t {
        Tipo::Configurar => radio(dlg, if o.paisagem { RAD2 } else { RAD1 }, &[RAD1, RAD2]),
        _ => {
            escreve(achar(dlg, EDT3), &o.copias.max(1).to_string());
            let chx = achar(dlg, CHX2);
            if ativo(chx) && marcado(chx) != o.agrupar {
                envia(chx, BM_SETCHECK_, o.agrupar as usize, 0);
                unsafe {
                    envia(GetParent(chx).unwrap_or(dlg), WM_COMMAND, CHX2 as usize, chx.0 as isize);
                }
            }
            if o.paginas == "sel" {
                radio(dlg, RAD2, &[RAD1, RAD2, RAD3]);
            } else if o.paginas.is_empty() {
                radio(dlg, RAD1, &[RAD1, RAD2, RAD3]);
            } else {
                radio(dlg, RAD3, &[RAD1, RAD2, RAD3]);
                if t == Tipo::Classica {
                    if let Some((a, b)) = impressao::de_ate(&o.paginas) {
                        escreve(achar(dlg, EDT1), &a.to_string());
                        escreve(achar(dlg, EDT2), &b.to_string());
                    }
                } else {
                    escreve(achar(dlg, EDT1), &o.paginas);
                }
            }
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(150));
    unsafe {
        let _ = PostMessageW(dlg, WM_COMMAND, WPARAM(IDOK.0 as usize), LPARAM(0));
    }
    log!("imprimir: {} · {} cópia(s) · páginas '{}'", o.impressora, o.copias, o.paginas);
    // o Windows recusou (intervalo inválido...): a janela dele volta para dizer o quê
    std::thread::sleep(std::time::Duration::from_millis(2500));
    unsafe {
        if IsWindow(dlg).as_bool() && IsWindowVisible(dlg).as_bool() {
            semwin::devolve(dlg);
        }
    }
}

// ---------------------------------------------------------------- --folha-imprimir (para os nossos apps)

/// `WacOSShell.exe --folha-imprimir=<saída> [--paginas=N] [--nome=<documento>]`: mostra a folha e grava as escolhas
/// (uma linha; vazio = Cancelar). Sai com 0 (escolheu ou cancelou) ou 2 (não deu para mostrar)
pub fn ajudante(args: &[String]) -> Option<i32> {
    let saida = args.iter().find_map(|a| a.strip_prefix("--folha-imprimir="))?.to_string();
    let total: u32 = args.iter().find_map(|a| a.strip_prefix("--paginas=")).and_then(|v| v.parse().ok()).unwrap_or(0);
    let nome = args.iter().find_map(|a| a.strip_prefix("--nome=")).unwrap_or("").to_string();
    use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use comum::windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let hi: HINSTANCE = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        shell::set_inst(hi);
        shell::log_abrir(&format!("{}\\wacos-folha-imprimir.log", std::env::var("TEMP").unwrap_or_else(|_| ".".into())));
        if !crate::ui::init() {
            return Some(2);
        }
        shell::load_settings();
    }
    let (imps, padrao) = impressao::impressoras();
    let mut e = Estado { impressoras: imps, tem_copias: true, tem_paginas: total > 1, tem_agrupar: total > 1, tem_orientacao: true, ..Default::default() };
    e.atual = Opcoes { impressora: padrao, copias: 1, agrupar: true, ..Default::default() };
    if !nome.is_empty() {
        e.titulo = format!("{} “{nome}”", tr("Imprimir"));
    }
    let s2 = saida.clone();
    let ok = mostra(
        e,
        Box::new(move |r| {
            let linha = match r {
                Ok(Some(o)) => o.linha(),
                _ => String::new(),
            };
            let _ = std::fs::write(&s2, linha);
            // a folha sai com a animação; depois o processo acaba
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(350));
                std::process::exit(0);
            });
        }),
    );
    if !ok {
        return Some(2);
    }
    unsafe {
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    Some(0)
}
