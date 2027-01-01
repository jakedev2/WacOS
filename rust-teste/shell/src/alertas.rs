//! alertas.cpp: o alerta do Mac no lugar das confirmações do Windows, por fora (UI Automation e os textos das janelas):
//!  - confirmações de excluir do Explorer ("Delete File"...): ícone da Lixeira, "Você não pode desfazer esta ação.";
//!  - a de substituir de qualquer programa ("Confirm Save As": "“x.wav” já existe. Deseja substituí-lo?");
//!  - as caixas de mensagem (MessageBox, MessageBoxIndirect), com o ícone do programa, quantos botões tiverem (mais de
//!    três ficam empilhados, como no Mac), o Ajuda virando o (?) do canto e as caixas de seleção virando opções; o botão
//!    padrão e o de cancelar são os do original; a resposta volta como o clique no botão original (WM_COMMAND com o id
//!    dele, sem depender do idioma);
//!  - qualquer pergunta de fora pelo `perguntar` (título, texto, "Mostrar Detalhes", opções, N botões);
//!  - os TaskDialog (TaskDialogIndirect, o SHMessageBoxCheck do Windows 11: um DirectUIHWND de classe "TaskDialog"
//!    dentro do #32770) e a "Este app não pode ser executado no PC" (Shell_Dialog): lidos pela UI Automation numa
//!    thread (MainInstruction, ContentText, Expanded*, RadioButton_N, VerificationCheckBox, CommandButton_N /
//!    CommandLink_N, FootnoteText). A resposta do TaskDialog volta pelas mensagens documentadas dele
//!    (TDM_CLICK_RADIO_BUTTON, TDM_CLICK_VERIFICATION, TDM_CLICK_BUTTON com o id); a das outras, pelo Invoke e pelo
//!    Toggle da UI Automation nos elementos originais.
//! A original sai da tela e fica esperando; se ela some sozinha, o alerta some junto.
//! Sem atraso: a DLL das janelas (dentro do programa) deixa a caixa invisível no fim do WM_INITDIALOG, antes de ela
//! aparecer, e pergunta ao alerta na hora (ShellAlertaNovo); sem a DLL, a caixa fica invisível no EVENT_OBJECT_CREATE e
//! o alerta é montado já no EVENT_OBJECT_SHOW, sem passar por outra mensagem. O alerta de outro programa aparece inteiro
//! no 1º quadro, e o log registra quantos ms ele levou desde que a caixa nasceu. E as perguntas do próprio Shell
//! (Esvaziar Lixeira, Desligar...). Desenhos do Sequoia, do Tahoe (macOS 26), do Golden Gate (macOS 27) e do Leopard.
#![allow(dead_code)]

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN};
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, dialogs, liquid, log, shell, ui};

const AW0: f32 = 260.0;
const APAD: f32 = 20.0;
const AICON: f32 = 64.0;
const ABTN: f32 = 28.0;
const AGAP: f32 = 8.0;
const RADIUS: f32 = 12.0;
// Sequoia: medidas do alerta de Esvaziar Lixeira num print do macOS Sequoia a 2x (pt)
/// da base do ícone (20 + 64) à 1ª linha de base do título; de uma linha do título à outra
const S_TITULO: f32 = 33.0;
const S_LINHA_TITULO: f32 = 16.0;
/// da última linha de base do título à da mensagem; de uma linha da mensagem à outra
const S_ATE_INFO: f32 = 24.0;
const S_LINHA_INFO: f32 = 14.0;
/// da última linha de base do texto ao topo dos botões; botões a 16 das bordas e de baixo
const S_ATE_BTN: f32 = 19.0;
const S_BORDA: f32 = 16.0;
const S_RAIO: f32 = 10.0;
const S_RAIO_BTN: f32 = 6.0;
const WM_AL_CHECK: u32 = WM_APP + 70;
const WM_AL_FRAME: u32 = WM_APP + 71;
/// a thread da UI Automation terminou de ler uma caixa (wParam = a caixa, lParam = Box<Option<Lido>>)
const WM_AL_LIDO: u32 = WM_APP + 73;
/// TaskDialog: as mensagens documentadas de responder por fora
const TDM_CLICK_BUTTON: u32 = WM_USER + 102;
const TDM_CLICK_RADIO_BUTTON: u32 = WM_USER + 110;
const TDM_CLICK_VERIFICATION: u32 = WM_USER + 113;
// Tahoe (guia macOS26-Theme-Reference, seções 14 e 31): 260 de largura, ícone de 32 no meio em cima, título 13 em negrito
// e texto 11 centralizados, botões de 28 empilhados em largura total com 6 entre eles e 16 de margem; cantos de 26
const T_PAD: f32 = 20.0;
const T_TOP: f32 = 20.0;
const T_ICON: f32 = 32.0;
const T_BM: f32 = 16.0;
const T_BTN: f32 = 28.0;
const T_GAP: f32 = 6.0;
// macOS 27 Golden Gate: ícone de 64 em (20, 17); título e texto 13 à esquerda a 23 da borda; botões de 27,5 lado a lado
const G_ICON: f32 = 64.0;
const G_IX: f32 = 20.0;
const G_IY: f32 = 17.0;
const G_PAD: f32 = 23.0;
const G_BTN: f32 = 27.5;
const G_BM: f32 = 16.0;
const G_GAP: f32 = 8.0;
// Leopard (alerta do 10.5): janela cinza 232 de 420 de largura; ícone de 64 em (24, 15); texto a 104; pílulas Aqua de 20
const L_W: f32 = 420.0;
const L_TX: f32 = 104.0;
const L_TOP: f32 = 15.0;
const IDYES_: i32 = 6;
const IDNO_: i32 = 7;
const IDOK_: i32 = 1;
const IDCANCEL_: i32 = 2;
/// botões que cabem no alerta (os três de sempre e 13 empilhados)
const MAX_BTN: usize = 16;
/// espaço entre as opções (caixas de seleção)
const OPC_GAP: f32 = 4.0;

/// uma caixa de seleção (ou de escolha, `radio`) no alerta, entre o texto e os botões
#[derive(Clone, Default)]
pub struct Opcao {
    pub texto: String,
    pub marcado: bool,
    pub radio: bool,
}
/// uma pergunta de outro programa no alerta do Mac (perguntar)
#[derive(Clone, Default)]
pub struct Pergunta {
    pub titulo: String,
    pub info: String,
    /// a informação expandida: fica atrás do "Mostrar Detalhes"
    pub detalhes: String,
    /// os botões na ordem do original, com a tecla de acesso de cada um (0 = nenhuma; tira_e)
    pub botoes: Vec<(String, u16)>,
    pub padrao: usize,
    pub cancelar: Option<usize>,
    /// sem botão de cancelar, Esc ainda fecha (a resposta é -2): o TaskDialog que tem o X
    pub esc_livre: bool,
    pub opcoes: Vec<Opcao>,
    pub icone: String,
}

#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    shadow: HWND,
    glass: bool,
    s: ui::GpuSurface,
    hook: HWINEVENTHOOK,
    uia: Option<IUIAutomation>,
    open_at: f64,
    pendente: HWND,
    pendente_pos: RECT,
    tentando: HWND,
    tentativas: i32,
    // o alerta
    target: HWND,
    on_yes: Option<Box<dyn FnOnce()>>,
    /// pergunta de três respostas do próprio Shell (escolher): 1 = o botão azul, 2 = o terceiro, 0 = Cancelar
    on_choice: Option<Box<dyn FnOnce(i32)>>,
    /// o 1º quadro desta abertura (paint em show_em): sem o fundo do vidro real montado, abre já com o fosco
    abrindo: bool,
    /// o quadro seguinte ao 1º: monta o fundo do vidro real (fora do 1º quadro) e troca o fosco por ele
    montar_vidro: bool,
    /// contagem regressiva (o Desligar do Mac): o fim (anim::now) e o texto com {n}; no zero, o botão azul
    contagem_fim: f64,
    contagem_txt: String,
    title: String,
    info: String,
    yes: String,
    no: String,
    third: String,
    title_h: f32,
    info_h: f32,
    /// issue #629: a altura do texto inteiro da mensagem (info_h fica menor quando ele não cabe na tela) e quanto ele
    /// já rolou para cima
    info_total: f32,
    info_rola: f32,
    hover: i32,
    press: i32,
    /// botões: 0 = cancelar, 1 = confirmar (padrão), 2 = o terceiro
    focus: i32,
    btn: [RectF; MAX_BTN],
    icon_img: Option<ui::Img>,
    icon: Option<ID2D1Bitmap>,
    /// de quem é o ícone guardado ("" = Lixeira, "sym:pc", "pack:...", ou o .exe)
    icon_of: String,
    id_yes: i32,
    id_no: i32,
    id_third: i32,
    single: bool,
    task_dlg: bool,
    foto: bool,
    /// botões além dos três (lugares 3..): TaskDialog e caixas com mais respostas, empilhados como no Mac
    mais: Vec<String>,
    /// pergunta de fora com resposta própria (perguntar): o índice na lista original de cada lugar [cancelar, padrão,
    /// terceiro, mais...] e quem responde (o índice, ou -2 = Esc sem botão de cancelar, e as opções marcadas)
    mapa: Vec<i32>,
    on_resp: Option<Box<dyn FnOnce(i32, Vec<bool>)>>,
    /// Esc responde (há um Cancelar, ou um botão só); esc_livre: Esc fecha sem botão
    esc: bool,
    esc_livre: bool,
    /// caixas de seleção e de escolha (o "Não perguntar de novo" do Mac, os botões de opção do TaskDialog)
    opcoes: Vec<Opcao>,
    opc_h: Vec<f32>,
    opc_r: Vec<RectF>,
    /// o "Mostrar Detalhes" (a informação expandida do TaskDialog): o texto, aberto ou não, e a mensagem sem ele
    detalhes: String,
    det_aberto: bool,
    det_r: RectF,
    info_base: String,
    /// o (?) de ajuda (o Ajuda das caixas de mensagem): não fecha o alerta
    ajuda: Option<Box<dyn Fn()>>,
    ajuda_r: RectF,
    /// as teclas de acesso do original ("&Sim" = S): a tecla e o lugar do botão
    atalhos: Vec<(u16, i32)>,
    /// caixas que a thread da UI Automation está lendo (fora da tela, invisíveis): a caixa, quando começou e onde estava
    lendo: Vec<(isize, u32, RECT)>,
    /// o fundo escuro (Shell_Dim) que a "Este app não pode ser executado" põe na tela, tirado junto com ela
    dims: Vec<(isize, isize)>,
    /// quando cada caixa nasceu (anim::now): o 1º quadro do alerta registra a demora
    nascidos: Vec<(isize, f64)>,
    /// caixas que o alerta viu e deixou para o Windows (dialogs.rs não passa o véu delas para cá)
    recusadas: Vec<isize>,
    hook_fg: HWINEVENTHOOK,
}
static SS: Global<Option<S>> = Global::new(None);
fn g() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { hover: -1, press: -1, focus: 1, btn: [rf(0.0, 0.0, 0.0, 0.0); MAX_BTN], ..Default::default() })
}
fn leo() -> bool {
    liquid::leopard()
}
fn tahoe() -> bool {
    liquid::on()
}
fn golden() -> bool {
    liquid::golden()
}
fn buttons() -> i32 {
    if g().single {
        1
    } else if g().id_third != 0 {
        3
    } else {
        2
    }
}
/// todos os botões (os três lugares e os de mais)
fn n_botoes() -> usize {
    buttons() as usize + g().mais.len()
}
/// mais de três botões: todos empilhados de borda a borda, como no Mac
fn empilhado() -> bool {
    !g().mais.is_empty()
}
/// a ordem de cima para baixo dos botões empilhados: o padrão, o terceiro, os outros, o cancelar
fn ordem() -> Vec<usize> {
    let st = g();
    let mut v = vec![1usize];
    if st.id_third != 0 {
        v.push(2);
    }
    v.extend((0..st.mais.len()).map(|k| 3 + k));
    if !st.single {
        v.push(0);
    }
    v
}
/// dois botões que não cabem lado a lado (GitLab #20: "Uruchom ponownie", o Reiniciar em polonês, saía do botão):
/// como no Mac, ficam empilhados de borda a borda (confirmar em cima). Só no Sequoia e no Golden Gate; o Tahoe já empilha.
fn empilha2() -> bool {
    let st = g();
    if st.single || st.id_third != 0 || !st.mais.is_empty() || leo() || (tahoe() && !golden()) {
        return false;
    }
    let (pad, gap) = if golden() { (G_BM, G_GAP) } else { (S_BORDA, AGAP) };
    let bw = (aw() - 2.0 * pad - gap) / 2.0;
    let f = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false);
    [0usize, 1].iter().any(|&i| ui::text_width(&f, &label(i)) + 16.0 > bw)
}
fn aw() -> f32 {
    if leo() {
        L_W
    } else {
        AW0
    }
}
fn alert_r() -> f32 {
    if leo() {
        6.0
    } else if tahoe() {
        26.0
    } else {
        S_RAIO
    }
}
fn tahoe_panel_h(title_h: f32, info_h: f32, ex: f32, nb: f32) -> f32 {
    let info = if info_h > 0.0 { 6.0 + info_h } else { 0.0 };
    T_TOP + T_ICON + 12.0 + title_h + info + 18.0 + ex + nb * T_BTN + (nb - 1.0) * T_GAP + T_BM
}
fn panel_h() -> f32 {
    let st = g();
    let info = |gap: f32| if st.info_h > 0.0 { gap + st.info_h } else { 0.0 };
    // as opções e o "Mostrar Detalhes" ficam entre o texto e os botões
    let ex = extras_h();
    let nb = n_botoes() as f32;
    if leo() {
        let bloco = if empilhado() { nb * 20.0 + (nb - 1.0) * 8.0 } else { 20.0 };
        return (L_TOP + 64.0).max(L_TOP + 2.0 + st.title_h + info(8.0)) + 18.0 + ex + bloco + 18.0;
    }
    if golden() {
        let rows = if empilhado() {
            nb
        } else if buttons() == 3 {
            3.0
        } else if empilha2() {
            2.0
        } else {
            1.0
        };
        return G_IY + G_ICON + 19.0 + st.title_h + info(10.0) + 17.0 + ex + rows * G_BTN + (rows - 1.0) * G_GAP + G_BM;
    }
    if tahoe() {
        return tahoe_panel_h(st.title_h, st.info_h, ex, nb);
    }
    let _ = info;
    let rows = if empilhado() {
        nb
    } else if st.id_third != 0 {
        3.0
    } else if empilha2() {
        2.0
    } else {
        1.0
    };
    seq_y().2 + ex + rows * ABTN + (rows - 1.0) * AGAP + S_BORDA
}
/// Sequoia: quantas linhas o texto ocupa na largura do alerta
fn linhas(t: &str, negrito: bool, size: f32) -> f32 {
    if t.is_empty() {
        return 0.0;
    }
    let f = fmt(size, if negrito { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL }, DWRITE_TEXT_ALIGNMENT_CENTER, true);
    unsafe {
        ui::dw().CreateTextLayout(&w(t), &f, aw() - 2.0 * APAD, 4000.0).ok().and_then(|l| {
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m).ok().map(|_| m.lineCount.max(1) as f32)
        })
    }
    .unwrap_or(1.0)
}
/// Sequoia: a 1ª linha de base do título, a 1ª da mensagem (0 sem mensagem) e o topo dos botões
fn seq_y() -> (f32, f32, f32) {
    let st = g();
    let t0 = APAD + AICON + S_TITULO;
    let ultima = t0 + (linhas(&st.title, true, 13.0) - 1.0).max(0.0) * S_LINHA_TITULO;
    if st.info.is_empty() {
        return (t0, 0.0, ultima + S_ATE_BTN);
    }
    let i0 = ultima + S_ATE_INFO;
    // issue #605/#629: a mensagem que não cabe na tela fica numa caixa mais baixa (limitar_info) e rola dentro dela
    let corte = (st.info_total - st.info_h).max(0.0);
    let resto = ((linhas(&st.info, false, 11.0) - 1.0).max(0.0) * S_LINHA_INFO - corte).max(0.0);
    (t0, i0, i0 + resto + S_ATE_BTN)
}
/// texto centrado em linhas de altura fixa `passo`, com a 1ª linha de base em `base`
unsafe fn txt_base(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, tf: &IDWriteTextFormat, x0: f32, x1: f32, base: f32, passo: f32) {
    let Ok(l) = ui::dw().CreateTextLayout(&w(t), tf, x1 - x0, 4000.0) else { return };
    let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    let _ = l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, passo, passo * 0.8);
    dc.DrawTextLayout(pt(x0, base - passo * 0.8), &l, br, D2D1_DRAW_TEXT_OPTIONS_NONE);
}
fn sc() -> f32 {
    if g().foto {
        ui::foto_scale()
    } else {
        ui::scale(g().wnd)
    }
}
/// o ícone do alerta: a Lixeira (apagar), o do programa que pergunta, um do pacote ("pack:") ou o computador ("sym:pc")
fn set_icon(exe: &str) {
    let st = g();
    if st.icon_img.is_some() && st.icon_of == exe {
        return;
    }
    st.icon = None;
    st.icon_img = None;
    st.icon_of = exe.to_string();
    if exe == "sym:pc" {
        return; // desenhado na hora
    }
    let png = |n: &str| {
        let p = ui::pack_icon(n);
        if p.is_empty() {
            None
        } else {
            ui::load_png(&p)
        }
    };
    st.icon_img = if let Some(n) = exe.strip_prefix("doc:") {
        // o documento do tipo do arquivo (a folha do Mac com a extensão); o triângulo de aviso é desenhado por cima
        ui::doc_pixels(n, 128).or_else(|| png("GenericDocumentIcon"))
    } else if let Some(n) = exe.strip_prefix("pack:") {
        png(n).or_else(|| ui::shell_image("shell:MyComputerFolder", 128, true))
    } else if exe.is_empty() {
        png("trashfull@2x").or_else(|| ui::shell_image("shell:RecycleBinFolder", 128, true))
    } else if leo() {
        // Leopard: o ícone do app no tema; sem ele, o "Alert Note" do 10.5
        let nm = exe.rsplit('\\').next().unwrap_or("");
        let nm = &nm[..nm.len().saturating_sub(4)];
        let p = apps::pack_icon_by_name(nm, exe);
        (if p.is_empty() { None } else { ui::load_png(&p) }).or_else(|| png("Alert Note")).or_else(|| {
            ui::shell_image(exe, 128, true).map(|mut i| {
                ui::trim_to_square(&mut i);
                i
            })
        })
    } else {
        ui::shell_image(exe, 128, true).map(|mut i| {
            ui::trim_to_square(&mut i);
            i
        })
    };
}
fn exe_of(h: HWND) -> String {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut p = [0u16; 260];
        let mut n = p.len() as u32;
        let ok = QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(p.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(hp);
        if ok {
            String::from_utf16_lossy(&p[..n as usize])
        } else {
            String::new()
        }
    }
}
fn fmt(size: f32, wt: DWRITE_FONT_WEIGHT, a: DWRITE_TEXT_ALIGNMENT, wrap: bool) -> IDWriteTextFormat {
    let tf = ui::format(size, wt, false, a);
    unsafe {
        let _ = comum::cjk::quebrar(&tf, if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        if wrap {
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        }
    }
    tf
}
fn leo_fmt(size: f32, wt: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    let tf = ui::format_face("Lucida Sans Unicode", size, wt);
    unsafe {
        let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_WRAP);
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    }
    tf
}
fn text_h(s_: &str, tf: &IDWriteTextFormat, width: f32) -> f32 {
    if s_.is_empty() {
        return 0.0;
    }
    unsafe {
        ui::dw().CreateTextLayout(&w(s_), tf, width, 4000.0).ok().and_then(|l| {
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m).ok().map(|_| m.height)
        })
    }
    .unwrap_or(0.0)
}
unsafe fn txt(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, tf: &IDWriteTextFormat, r: RectF) {
    dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
}
fn info_rolavel() -> bool {
    let st = g();
    st.info_total > st.info_h + 0.5
}
fn info_rola_max() -> f32 {
    (g().info_total - g().info_h).max(0.0)
}
/// a mensagem na caixa r. Se ela não coube (issue #629), o texto inteiro rola dentro da caixa, com uma barrinha à
/// direita, como no Mac (roda do mouse, Page Up/Down, Home/End)
unsafe fn info_txt(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, tf: &IDWriteTextFormat, r: RectF) {
    let st = g();
    if !info_rolavel() {
        txt(dc, br, &st.info, tf, r);
        return;
    }
    dc.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
    let topo = r.top - st.info_rola;
    txt(dc, br, &st.info, tf, rf(r.left, topo, r.right, topo + st.info_total + 4.0));
    dc.PopAxisAlignedClip();
    let c = br.GetColor();
    let alto = r.bottom - r.top;
    let th = (alto * alto / (alto + info_rola_max())).max(18.0f32.min(alto));
    let ty = r.top + (alto - th) * (st.info_rola / info_rola_max()).clamp(0.0, 1.0);
    br.SetColor(&col(c.r, c.g, c.b, c.a * 0.35));
    dc.FillRoundedRectangle(&rr(rf(r.right + 3.0, ty, r.right + 6.0, ty + th), 1.5, 1.5), br);
    br.SetColor(&c);
}
fn rolar_info(dy: f32) {
    let st = g();
    let v = (st.info_rola + dy).clamp(0.0, info_rola_max());
    if v != st.info_rola {
        st.info_rola = v;
        paint();
    }
}
/// o ícone no lugar r ("sym:pc": o computador em alumínio do Sobre Este Mac)
unsafe fn draw_icone(dc: &ID2D1DeviceContext, r: RectF) {
    let st = g();
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    if st.icon_of == "sym:pc" {
        let dark = ui::dark();
        let (a, b) = if dark { (col(0.86, 0.86, 0.88, 1.0), col(0.58, 0.58, 0.61, 1.0)) } else { (col(0.62, 0.62, 0.65, 1.0), col(0.36, 0.36, 0.39, 1.0)) };
        if let Some(lb) = linear(&rt, &[(0.0, a), (1.0, b)], pt(0.0, r.top), pt(0.0, r.bottom)) {
            simbolo::draw(&rt, "desktopcomputer", r, &lb.cast().unwrap());
        }
        return;
    }
    if st.icon.is_none() {
        if let Some(i) = &st.icon_img {
            st.icon = ui::bitmap(&rt, i.w, i.h, &i.px);
        }
    }
    if let Some(b) = &st.icon {
        dc.DrawBitmap(b, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
    }
    if st.icon_of.starts_with("doc:") {
        aviso(dc, r);
    }
}
/// o triângulo amarelo de aviso no canto de baixo à direita do ícone (o "Substituir" do Finder)
unsafe fn aviso(dc: &ID2D1DeviceContext, r: RectF) {
    let s = (r.right - r.left) * 0.56;
    let (x0, y0) = (r.right - s, r.bottom - s * 0.9);
    let Ok(geo) = ui::d2d().CreatePathGeometry() else { return };
    let Ok(sink) = geo.Open() else { return };
    sink.BeginFigure(pt(x0 + s / 2.0, y0), comum::windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED);
    sink.AddLine(pt(x0 + s, y0 + s * 0.88));
    sink.AddLine(pt(x0, y0 + s * 0.88));
    sink.EndFigure(comum::windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
    let _ = sink.Close();
    let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 0.80, 0.0, 1.0), None) else { return };
    let so = D2D1_STROKE_STYLE_PROPERTIES { lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() };
    let style = ui::d2d().CreateStrokeStyle(&so, None).ok();
    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
    dc.DrawGeometry(&geo, &br, s * 0.12, style.as_ref());
    br.SetColor(&col(1.0, 0.80, 0.0, 1.0));
    dc.FillGeometry(&geo, &br, None);
    dc.DrawGeometry(&geo, &br, s * 0.05, style.as_ref());
    br.SetColor(&col(0.0, 0.0, 0.0, 0.85));
    let cx = x0 + s / 2.0;
    dc.FillRoundedRectangle(&rr(rf(cx - s * 0.045, y0 + s * 0.28, cx + s * 0.045, y0 + s * 0.62), s * 0.04, s * 0.04), &br);
    dc.FillEllipse(&ell(pt(cx, y0 + s * 0.73), s * 0.055, s * 0.055), &br);
}
fn label(i: usize) -> String {
    let st = g();
    match i {
        0 => st.no.clone(),
        1 => st.yes.clone(),
        2 => st.third.clone(),
        _ => st.mais.get(i - 3).cloned().unwrap_or_default(),
    }
}
/// a coluna do texto do tema atual (as opções e o "Mostrar Detalhes" ficam nela)
fn coluna() -> (f32, f32) {
    let w_ = aw();
    if leo() {
        (L_TX, w_ - 20.0)
    } else if golden() {
        (G_PAD, w_ - G_PAD)
    } else if tahoe() {
        (T_PAD, w_ - T_PAD)
    } else {
        (APAD, w_ - APAD)
    }
}
fn opc_fmt() -> IDWriteTextFormat {
    if leo() {
        leo_fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL)
    } else {
        fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true)
    }
}
/// a altura das opções e do "Mostrar Detalhes", com a folga até os botões
fn extras_h() -> f32 {
    let st = g();
    let mut h: f32 = st.opc_h.iter().map(|x| x + OPC_GAP).sum();
    if !st.detalhes.is_empty() {
        h += 18.0 + OPC_GAP;
    }
    if h > 0.0 {
        h + 6.0
    } else {
        0.0
    }
}
/// as opções (caixas de seleção e de escolha) e o "Mostrar Detalhes", de `top` para baixo, na coluna do texto
unsafe fn paint_extras(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, top: f32, text: Cor) {
    let st = g();
    st.opc_r.clear();
    st.det_r = rf(0.0, 0.0, 0.0, 0.0);
    if st.opcoes.is_empty() && st.detalhes.is_empty() {
        return;
    }
    let (x0, x1) = coluna();
    let dark = ui::dark() && !leo();
    let of = opc_fmt();
    let azul = if leo() { col(0.24, 0.47, 0.87, 1.0) } else { crate::ui::destaque_ou(col(0.0, 122.0 / 255.0, 1.0, 1.0)) };
    let mut y = top;
    for k in 0..st.opcoes.len() {
        let o = st.opcoes[k].clone();
        let h = st.opc_h.get(k).copied().unwrap_or(16.0);
        let caixa = rf(x0, y + 1.0, x0 + 14.0, y + 15.0);
        let raio = if o.radio { 7.0 } else { 3.5 };
        let hv = st.hover == 100 + k as i32;
        if o.marcado {
            br.SetColor(&azul);
            dc.FillRoundedRectangle(&rr(caixa, raio, raio), br);
            br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            if o.radio {
                dc.FillEllipse(&ell(pt(x0 + 7.0, y + 8.0), 3.0, 3.0), br);
            } else if let Ok(geo) = ui::d2d().CreatePathGeometry() {
                // o visto
                if let Ok(sink) = geo.Open() {
                    sink.BeginFigure(pt(x0 + 3.5, y + 8.2), D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(pt(x0 + 6.0, y + 10.8));
                    sink.AddLine(pt(x0 + 10.8, y + 4.8));
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sink.Close();
                    dc.DrawGeometry(&geo, br, 1.8, None);
                }
            }
        } else {
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, if hv { 0.16 } else { 0.10 }) } else { col(1.0, 1.0, 1.0, 1.0) });
            dc.FillRoundedRectangle(&rr(caixa, raio, raio), br);
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.30) } else { col(0.0, 0.0, 0.0, if hv { 0.40 } else { 0.28 }) });
            dc.DrawRoundedRectangle(&rr(rf(caixa.left + 0.5, caixa.top + 0.5, caixa.right - 0.5, caixa.bottom - 0.5), raio - 0.5, raio - 0.5), br, 1.0, None);
        }
        if st.focus == 100 + k as i32 {
            focus_ring(dc, br, caixa, raio);
        }
        br.SetColor(&text);
        txt(dc, br, &o.texto, &of, rf(x0 + 20.0, y, x1, y + h + 2.0));
        st.opc_r.push(rf(x0 - 2.0, y - 1.0, x1, y + h + 1.0));
        y += h + OPC_GAP;
    }
    if !st.detalhes.is_empty() {
        // o triângulo do Mac: para a direita fechado, para baixo aberto
        let (cx, cy) = (x0 + 5.0, y + 9.0);
        if let Ok(geo) = ui::d2d().CreatePathGeometry() {
            if let Ok(sink) = geo.Open() {
                if st.det_aberto {
                    sink.BeginFigure(pt(cx - 4.5, cy - 2.5), D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(pt(cx + 4.5, cy - 2.5));
                    sink.AddLine(pt(cx, cy + 3.5));
                } else {
                    sink.BeginFigure(pt(cx - 2.5, cy - 4.5), D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(pt(cx + 3.5, cy));
                    sink.AddLine(pt(cx - 2.5, cy + 4.5));
                }
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sink.Close();
                br.SetColor(&Cor { a: text.a * 0.75, ..text });
                dc.FillGeometry(&geo, br, None);
            }
        }
        br.SetColor(&text);
        let rotulo = if st.det_aberto { tr("Ocultar Detalhes") } else { tr("Mostrar Detalhes") };
        let tf = if leo() { leo_fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL) } else { fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, false) };
        txt(dc, br, &rotulo, &tf, rf(x0 + 16.0, y + 1.0, x1, y + 18.0));
        st.det_r = rf(x0 - 2.0, y, (x0 + 16.0 + ui::text_width(&tf, &rotulo) + 4.0).min(x1), y + 18.0);
        if st.focus == 200 {
            focus_ring(dc, br, st.det_r, 4.0);
        }
    }
}
/// o (?) de ajuda no canto de cima à direita (o Ajuda das caixas de mensagem)
unsafe fn paint_ajuda(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush) {
    let st = g();
    st.ajuda_r = rf(0.0, 0.0, 0.0, 0.0);
    if st.ajuda.is_none() {
        return;
    }
    let (cx, cy, r) = (aw() - 24.0, 24.0, 10.5);
    let dark = ui::dark() && !leo();
    let hv = st.hover == 201;
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, if hv { 0.24 } else { 0.16 }) } else { col(1.0, 1.0, 1.0, 1.0) });
    dc.FillEllipse(&ell(pt(cx, cy), r, r), br);
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.25) } else { col(0.0, 0.0, 0.0, if hv { 0.35 } else { 0.22 }) });
    dc.DrawEllipse(&ell(pt(cx, cy), r - 0.5, r - 0.5), br, 1.0, None);
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.9) } else { col(0.0, 0.0, 0.0, 0.8) });
    let tf = fmt(13.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, false);
    let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    st.ajuda_r = rf(cx - r, cy - r, cx + r, cy + r);
    txt(dc, br, "?", &tf, st.ajuda_r);
    if st.focus == 201 {
        focus_ring(dc, br, st.ajuda_r, r);
    }
}
fn focus_ring(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF, rad: f32) {
    unsafe {
        br.SetColor(&col(0.04, 0.52, 1.0, 0.55));
        dc.DrawRoundedRectangle(&rr(rf(r.left - 1.5, r.top - 1.5, r.right + 1.5, r.bottom + 1.5), rad + 1.5, rad + 1.5), br, 3.0, None);
    }
}
/// Leopard: desenho próprio do alerta do 10.5
unsafe fn paint_leopard(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, h: f32, r_: f32) {
    let st = g();
    let w_ = aw();
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let cinza = col(232.0 / 255.0, 232.0 / 255.0, 232.0 / 255.0, 1.0);
    br.SetColor(&cinza);
    dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, w_, h), r_, r_), br);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.40));
    dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, w_ - 0.5, h - 0.5), r_ - 0.5, r_ - 0.5), br, 1.0, None);
    draw_icone(dc, rf(24.0, L_TOP, 88.0, L_TOP + 64.0));
    let (tb, ti) = (leo_fmt(13.0, DWRITE_FONT_WEIGHT_BOLD), leo_fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL));
    br.SetColor(&col(0.0, 0.0, 0.0, 0.9));
    let mut y = L_TOP + 2.0;
    txt(dc, br, &st.title, &tb, rf(L_TX, y, w_ - 20.0, y + st.title_h + 4.0));
    y += st.title_h + 8.0;
    if st.info_h > 0.0 {
        info_txt(dc, br, &ti, rf(L_TX, y, w_ - 20.0, y + st.info_h + 4.0));
    }
    let tbtn = ui::format_face("Lucida Sans Unicode", 13.0, DWRITE_FONT_WEIGHT_NORMAL);
    let _ = comum::cjk::alinhar(&tbtn, DWRITE_TEXT_ALIGNMENT_CENTER);
    let _ = tbtn.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let pill = |i: usize, r: RectF, blue: bool| {
        let gg = g();
        gg.btn[i] = r;
        let down = gg.press == i as i32 && gg.hover == i as i32;
        let rad = (r.bottom - r.top) / 2.0;
        br.SetColor(&col(1.0, 1.0, 1.0, 0.6));
        dc.FillRoundedRectangle(&rr(rf(r.left, r.top + 1.0, r.right, r.bottom + 1.0), rad, rad), br);
        let b = blue || down;
        let stops = if b {
            [(0.0, col(0.66, 0.80, 0.98, 1.0)), (0.5, col(0.38, 0.60, 0.93, 1.0)), (0.5, col(0.24, 0.47, 0.87, 1.0)), (1.0, col(0.58, 0.82, 1.0, 1.0))]
        } else {
            [(0.0, col(1.0, 1.0, 1.0, 1.0)), (0.5, col(0.95, 0.95, 0.95, 1.0)), (0.5, col(0.88, 0.88, 0.88, 1.0)), (1.0, col(0.98, 0.98, 0.98, 1.0))]
        };
        if let Some(lb) = linear(&rt, &stops, pt(0.0, r.top), pt(0.0, r.bottom)) {
            dc.FillRoundedRectangle(&rr(r, rad, rad), &lb);
        }
        br.SetColor(&if b { col(0.12, 0.27, 0.58, 0.9) } else { col(0.0, 0.0, 0.0, 0.42) });
        dc.DrawRoundedRectangle(&rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), rad - 0.5, rad - 0.5), br, 1.0, None);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.9));
        txt(dc, br, &label(i), &tbtn, r);
    };
    let bw = |t: &str| 82.0f32.max(ui::text_width(&tbtn, t) + 32.0);
    let preto = col(0.0, 0.0, 0.0, 0.9);
    if empilhado() {
        // mais de três: pílulas empilhadas na coluna do texto (o padrão em cima, o cancelar embaixo)
        let ord = ordem();
        let n = ord.len() as f32;
        let y0 = h - 18.0 - (n * 20.0 + (n - 1.0) * 8.0);
        paint_extras(dc, br, y0 - extras_h(), preto);
        for (row, &i) in ord.iter().enumerate() {
            let y = y0 + row as f32 * 28.0;
            pill(i, rf(L_TX, y, w_ - 20.0, y + 20.0), i == 1);
        }
        return;
    }
    let by = h - 18.0 - 20.0;
    paint_extras(dc, br, by - extras_h(), preto);
    let mut x = w_ - 20.0;
    let w1 = bw(&st.yes);
    pill(1, rf(x - w1, by, x, by + 20.0), true); // o padrão (gel azul) na direita
    x -= w1 + 12.0;
    if !st.single {
        let w0 = bw(&st.no);
        pill(0, rf(x - w0, by, x, by + 20.0), false);
    }
    if st.id_third != 0 {
        let w2 = bw(&st.third);
        pill(2, rf(L_TX, by, L_TX + w2, by + 20.0), false);
    }
}
/// os botões em cápsula do Tahoe e do Golden Gate (o de confirmar em azul)
unsafe fn capsule(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, i: usize, r: RectF, bh: f32, azul: Cor, azul_down: Cor, text: Cor, tbtn: &IDWriteTextFormat, base_a: (f32, f32)) {
    let st = g();
    let dark = ui::dark();
    st.btn[i] = r;
    let down = st.press == i as i32 && st.hover == i as i32;
    let hv = st.hover == i as i32;
    let a = if dark { base_a.0 + if down { 0.09 } else if hv { 0.04 } else { 0.0 } } else { base_a.1 + if down { 0.08 } else if hv { 0.03 } else { 0.0 } };
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, a) } else { col(0.0, 0.0, 0.0, a) });
    if i == 1 {
        br.SetColor(&if down { azul_down } else { Cor { a: if hv { 0.92 } else { 1.0 }, ..azul } });
    }
    // "Animações líquidas": o botão sobre o vidro incha e estica para o dedo e acende (Button do rust-glass)
    let rt_: ID2D1RenderTarget = dc.cast().unwrap();
    if let Some((rg, luz)) = comum::kit::aperto_em_vidro(&rt_, r) {
        let rad = (rg.bottom - rg.top) / 2.0;
        dc.FillRoundedRectangle(&rr(rg, rad, rad), br);
        br.SetColor(&col(1.0, 1.0, 1.0, luz));
        dc.FillRoundedRectangle(&rr(rg, rad, rad), br);
    } else {
        dc.FillRoundedRectangle(&rr(r, bh / 2.0, bh / 2.0), br);
    }
    if st.focus == i as i32 && i != 1 {
        focus_ring(dc, br, r, bh / 2.0);
    }
    br.SetColor(&if i == 1 { col(1.0, 1.0, 1.0, 1.0) } else { text });
    txt(dc, br, &label(i), tbtn, r);
}
unsafe fn paint_golden(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, h: f32) {
    let st = g();
    let w_ = aw();
    let dark = ui::dark();
    let text = if dark { col(1.0, 1.0, 1.0, 0.92) } else { col(0.0, 0.0, 0.0, 0.88) };
    draw_icone(dc, rf(G_IX, G_IY, G_IX + G_ICON, G_IY + G_ICON));
    let mut y = G_IY + G_ICON + 19.0;
    let (tb, ti) = (fmt(13.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, true), fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true));
    br.SetColor(&text);
    txt(dc, br, &st.title, &tb, rf(G_PAD, y, w_ - G_PAD, y + st.title_h));
    y += st.title_h + 10.0;
    if st.info_h > 0.0 {
        info_txt(dc, br, &ti, rf(G_PAD, y, w_ - G_PAD, y + st.info_h));
    }
    let tbtn = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false);
    let bottom = h - G_BM;
    let mut rects: Vec<(usize, RectF)> = Vec::new();
    if st.id_third != 0 || empilhado() {
        // três ou mais: empilhados (confirmar, o terceiro, os outros, cancelar), de borda a borda
        let ord = ordem();
        let n = ord.len();
        for (k, &i) in ord.iter().enumerate() {
            let y0 = bottom - (n - k) as f32 * G_BTN - (n - 1 - k) as f32 * G_GAP;
            rects.push((i, rf(G_BM, y0, w_ - G_BM, y0 + G_BTN)));
        }
    } else if st.single {
        rects.push((1, rf(G_BM, bottom - G_BTN, w_ - G_BM, bottom)));
    } else if empilha2() {
        // rótulo comprido: confirmar em cima, cancelar embaixo
        rects.push((1, rf(G_BM, bottom - 2.0 * G_BTN - G_GAP, w_ - G_BM, bottom - G_BTN - G_GAP)));
        rects.push((0, rf(G_BM, bottom - G_BTN, w_ - G_BM, bottom)));
    } else {
        let bw = (w_ - 2.0 * G_BM - G_GAP) / 2.0;
        rects.push((0, rf(G_BM, bottom - G_BTN, G_BM + bw, bottom)));
        rects.push((1, rf(G_BM + bw + G_GAP, bottom - G_BTN, w_ - G_BM, bottom)));
    }
    let topo = rects.iter().map(|r| r.1.top).fold(bottom, f32::min);
    paint_extras(dc, br, topo - extras_h(), text);
    for (i, r) in rects {
        capsule(dc, br, i, r, G_BTN, crate::ui::destaque_ou(col(0.0, 122.0 / 255.0, 1.0, 1.0)), crate::ui::destaque_ou(col(0.0, 0.40, 0.86, 1.0)), text, &tbtn, (0.12, 0.07));
    }
}
unsafe fn paint_tahoe(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, h: f32) {
    let st = g();
    let w_ = aw();
    let dark = ui::dark();
    let text = if dark { col(1.0, 1.0, 1.0, 0.92) } else { col(0.0, 0.0, 0.0, 0.88) };
    draw_icone(dc, rf(w_ / 2.0 - T_ICON / 2.0, T_TOP, w_ / 2.0 + T_ICON / 2.0, T_TOP + T_ICON));
    let mut y = T_TOP + T_ICON + 12.0;
    let (tb, ti) = (fmt(13.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, true), fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, true));
    br.SetColor(&text);
    txt(dc, br, &st.title, &tb, rf(T_PAD, y, w_ - T_PAD, y + st.title_h));
    y += st.title_h + 6.0;
    if st.info_h > 0.0 {
        info_txt(dc, br, &ti, rf(T_PAD, y, w_ - T_PAD, y + st.info_h));
    }
    let tbtn = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false);
    let n = n_botoes() as f32;
    let y0 = h - T_BM - n * T_BTN - (n - 1.0) * T_GAP;
    paint_extras(dc, br, y0 - extras_h(), text);
    let mut row = 0.0;
    for i in ordem() {
        // confirmar, o terceiro, os outros, cancelar
        let r = rf(T_BM, y0 + row * (T_BTN + T_GAP), w_ - T_BM, y0 + row * (T_BTN + T_GAP) + T_BTN);
        row += 1.0;
        // o botão padrão leva a tinta de destaque do macOS 26: Bezel Tint #0086FF (guia, seção 31)
        capsule(dc, br, i, r, T_BTN, crate::ui::destaque_ou(col(0.0, 0.525, 1.0, 1.0)), crate::ui::destaque_ou(col(0.0, 0.44, 0.86, 1.0)), text, &tbtn, (0.13, 0.08));
    }
}
unsafe fn paint_sequoia(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, h: f32) {
    let st = g();
    let w_ = aw();
    let dark = ui::dark();
    let cx = w_ / 2.0;
    draw_icone(dc, rf(cx - AICON / 2.0, APAD, cx + AICON / 2.0, APAD + AICON));
    let text = if dark { col(1.0, 1.0, 1.0, 0.92) } else { col(0.0, 0.0, 0.0, 0.86) };
    // Sequoia (print do Mac a 2x): título de 13 em negrito em linhas de 16, mensagem de 11 em linhas de 14
    let (b_titulo, b_info, y) = seq_y();
    let (tb, ti) = (fmt(13.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, true), fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, true));
    br.SetColor(&text);
    txt_base(dc, br, &st.title, &tb, APAD, w_ - APAD, b_titulo, S_LINHA_TITULO);
    if !st.info.is_empty() {
        if info_rolavel() {
            // mensagem longa (#696): a caixa que rola, do topo da 1ª linha ao pé da última visível
            let topo = b_info - S_LINHA_INFO * 0.8;
            info_txt(dc, br, &ti, rf(APAD, topo, w_ - APAD, y - S_ATE_BTN + S_LINHA_INFO * 0.2));
        } else {
            txt_base(dc, br, &st.info, &ti, APAD, w_ - APAD, b_info, S_LINHA_INFO);
        }
    }
    let _ = h;
    // as opções e o "Mostrar Detalhes" ficam logo acima dos botões
    paint_extras(dc, br, y, text);
    let y = y + extras_h();
    let bw = (w_ - 2.0 * S_BORDA - AGAP) / 2.0;
    let tbtn = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false);
    let brr = S_RAIO_BTN;
    let mut rects: Vec<(usize, RectF)> = Vec::new();
    if st.single {
        // um botão só: ocupa a largura toda
        rects.push((1, rf(S_BORDA, y, w_ - S_BORDA, y + ABTN)));
    } else if st.id_third != 0 || empilhado() || empilha2() {
        // três ou mais (ou rótulo comprido, GitLab #20): empilhados de borda a borda (confirmar, o terceiro, os outros,
        // cancelar), como no Mac
        for (row, i) in ordem().into_iter().enumerate() {
            let y0 = y + row as f32 * (ABTN + AGAP);
            rects.push((i, rf(S_BORDA, y0, w_ - S_BORDA, y0 + ABTN)));
        }
    } else {
        for i in 0..2usize {
            rects.push((i, rf(S_BORDA + i as f32 * (bw + AGAP), y, S_BORDA + i as f32 * (bw + AGAP) + bw, y + ABTN)));
        }
    }
    for (i, r) in rects {
        st.btn[i] = r;
        let (def, down) = (i == 1, st.press == i as i32 && st.hover == i as i32);
        // o botão padrão segue a cor de destaque, como no Mac (azul só com o destaque azul)
        let destaque = !matches!(shell::setting("destaque", "azul").as_str(), "" | "azul");
        let acc = crate::ui::destaque_ou(col(0.0, 0.48, 1.0, 1.0));
        let mut fill = if def && destaque {
            acc
        } else if def {
            col(if dark { 0.04 } else { 0.0 }, if dark { 0.52 } else { 0.48 }, 1.0, 1.0)
        } else if dark {
            col(1.0, 1.0, 1.0, 0.20)
        } else {
            col(0.0, 0.0, 0.0, 0.12) // claro: o botão comum é cinza (12 % de preto sobre o fundo), sem sombra, como no Mac
        };
        if down {
            fill.r *= 0.85;
            fill.g *= 0.85;
            fill.b *= 0.85;
            if !dark && !def {
                fill.a = 0.20;
            }
        }
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        // claro: o azul do botão padrão desce de #488EF7 a #3478F7 (print do Mac)
        let (topo, base) = if destaque {
            let claro = |c: f32| c + (1.0 - c) * 0.15;
            (col(claro(acc.r), claro(acc.g), claro(acc.b), 1.0), acc)
        } else {
            (col(72.0 / 255.0, 142.0 / 255.0, 247.0 / 255.0, 1.0), col(52.0 / 255.0, 120.0 / 255.0, 247.0 / 255.0, 1.0))
        };
        let grad = (def && !dark && !down).then(|| linear(&rt, &[(0.0, topo), (1.0, base)], pt(0.0, r.top), pt(0.0, r.bottom))).flatten();
        if let Some(lb) = &grad {
            dc.FillRoundedRectangle(&rr(r, brr, brr), lb);
        } else {
            br.SetColor(&fill);
            dc.FillRoundedRectangle(&rr(r, brr, brr), br);
        }
        if st.focus == i as i32 && !def {
            focus_ring(dc, br, r, brr); // anel de foco do Mac (Tab muda o foco)
        }
        br.SetColor(&if def { col(1.0, 1.0, 1.0, 1.0) } else { text });
        txt(dc, br, &label(i), &tbtn, r);
    }
}
fn tint() -> (Cor, f32) {
    let dark = ui::dark();
    if leo() {
        (col(232.0 / 255.0, 232.0 / 255.0, 232.0 / 255.0, 1.0), 0.0) // opaca
    } else if golden() {
        (if dark { col(0.15, 0.15, 0.16, 0.88) } else { col(0.97, 0.96, 0.95, 0.86) }, 30.0)
    } else if tahoe() {
        // o material do NSAlert do macOS 26 (guia, layers_alert_sheet): o fundo vira uma faixa de brilho de 0,2 a 0,6
        // com 35 % de preto por cima; aqui, desfoque largo e tinta quase fechada (o que está atrás só aparece apagado)
        (if dark { col(0.15, 0.15, 0.16, 0.88) } else { col(0.97, 0.97, 0.98, 0.86) }, 30.0)
    } else {
        (if dark { col(0.17, 0.17, 0.18, 0.88) } else { col(0.95, 0.95, 0.96, 0.85) }, 30.0)
    }
}
fn paint() {
    let st = g();
    let k = sc();
    let h = panel_h();
    let (wpx, hpx) = ((aw() * k).round() as i32, (h * k).round() as i32);
    let r_ = alert_r();
    let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
    unsafe {
        let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else {
            ui::gpu_end(&mut st.s);
            return;
        };
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        st.btn = [rf(0.0, 0.0, 0.0, 0.0); MAX_BTN];
        if st.foto && !leo() {
            backdrop::foto_vidro_piso(&dc, rf(0.0, 0.0, aw(), h), r_, tint().0);
        }
        if leo() {
            paint_leopard(&dc, &br, h, r_);
        } else {
            if !backdrop::liquid() || !backdrop::real() {
                // com o vidro real o próprio vidro desenha o contorno
                if liquid::on() {
                    liquid::rim0(&rt, rf(0.0, 0.0, aw(), h), r_, ui::dark());
                } else {
                    br.SetColor(&if ui::dark() { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.12) });
                    dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, aw() - 0.5, h - 0.5), r_ - 0.5, r_ - 0.5), &br, 1.0, None);
                }
            }
            if golden() {
                paint_golden(&dc, &br, h);
            } else if tahoe() {
                paint_tahoe(&dc, &br, h);
            } else {
                paint_sequoia(&dc, &br, h);
            }
        }
        paint_ajuda(&dc, &br);
    }
    ui::gpu_end(&mut st.s);
    if st.foto {
        return;
    }
    let (tn, frost) = tint();
    if st.glass {
        // sem o fundo do vidro real montado o painel saía vazio (transparente, o texto direto sobre as janelas): no 1º
        // quadro fica o fosco com a tinta do piso, sem esperar a montagem; no quadro seguinte monta e troca
        let montar = std::mem::take(&mut st.montar_vidro);
        backdrop::set_pieces_alerta(st.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: r_ * k, piso: tn.a, ..Default::default() }], tn, frost, st.abrindo, montar);
    }
    let mo = abertura(anim::now() - st.open_at);
    // "Animações líquidas": o alerta é uma folha que cresce da barra de título (a borda de cima) nas molas do popup do
    // rust-glass, em vez de crescer do meio
    let cy = if comum::liquido::em_tudo() && !anim::reduce_motion() { 0.0 } else { hpx as f32 / 2.0 };
    ui::gpu_motion(&st.s, mo.scale, wpx as f32 / 2.0, cy, mo.fade);
    if st.glass {
        backdrop::fade(st.back, mo.fade, mo.scale, wpx as f32 / 2.0, cy);
    }
    sombra_alfa(st.shadow, mo.fade);
}
/// como o alerta aparece: na hora, inteiro já no 1º quadro, em todos os temas (pedido de 18/12/2026: o esmaecimento e
/// a mola faziam o alerta parecer atrasado)
fn abertura(_ms: f64) -> anim::Panel {
    anim::Panel { fade: 1.0, scale: 1.0, done: true }
}
/// opacidade da janela da sombra, acompanhando a do cartão (a Executar do Mac também usa)
pub fn sombra_alfa(h: HWND, a: f32) {
    if h.0.is_null() {
        return;
    }
    let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (a.clamp(0.0, 1.0) * 255.0).round() as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
    unsafe {
        let _ = UpdateLayeredWindow(h, None, None, None, None, None, COLORREF(0), Some(&bf), ULW_ALPHA);
    }
}
unsafe extern "system" fn def_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w_, l)
}
/// sombra do alerta (como a do Mac: larga, suave, caindo para baixo), numa janela em camadas logo abaixo do fundo,
/// seguindo o canto arredondado do cartão
fn shadow_show(x: i32, y: i32, w_: i32, h: i32, k: f32, radius: f32) {
    let st = g();
    let a = abertura(anim::now() - st.open_at).fade;
    sombra_com(&mut st.shadow, st.back, x, y, w_, h, k, radius, a);
}
/// a mesma sombra para outro painel (a Executar do Mac): `slot` guarda a janela da sombra, que fica logo abaixo de `abaixo`
pub fn sombra(slot: &mut HWND, abaixo: HWND, x: i32, y: i32, w_: i32, h: i32, k: f32, radius: f32) {
    sombra_com(slot, abaixo, x, y, w_, h, k, radius, 1.0);
}
#[allow(clippy::too_many_arguments)]
pub fn sombra_com(slot: &mut HWND, abaixo: HWND, x: i32, y: i32, w_: i32, h: i32, k: f32, radius: f32, alfa: f32) {
    sombra_params(slot, abaixo, x, y, w_, h, k, radius, 22.0, 12.0, 70.0, alfa);
}
/// sombra com alcance personalizado (em pt: `sigma_pt`, `dy_pt`, margem `m_pt`)
#[allow(clippy::too_many_arguments)]
pub fn sombra_params(slot: &mut HWND, abaixo: HWND, x: i32, y: i32, w_: i32, h: i32, k: f32, radius: f32, sigma_pt: f32, dy_pt: f32, m_pt: f32, alfa: f32) {
    unsafe {
        if slot.0.is_null() {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(def_proc), hInstance: shell::inst(), lpszClassName: w!("ShellAlertaSombra"), ..Default::default() });
            *slot = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, w!("ShellAlertaSombra"), w!(""), WS_POPUP, 0, 0, 1, 1, None, None, shell::inst(), None).unwrap_or_default();
            if !slot.0.is_null() {
                apps::ours().push(*slot);
            }
        }
        if slot.0.is_null() {
            return;
        }
        let (sigma, dy, amount, r) = (sigma_pt * k, dy_pt * k, if ui::dark() { 0.55 } else { 0.30 }, radius * k);
        let m = (m_pt * k) as i32;
        // o mesmo tamanho da última vez: só muda o lugar e a opacidade (o desenho pixel a pixel custava milissegundos
        // antes do 1º quadro)
        static FEITAS: Global<Vec<(isize, [i32; 8])>> = Global::new(Vec::new());
        let chave = [w_, h, (k * 1000.0) as i32, (radius * 100.0) as i32, ui::dark() as i32, (sigma_pt * 10.0) as i32, (dy_pt * 10.0) as i32, (m_pt * 10.0) as i32];
        let feitas = FEITAS.get();
        if feitas.iter().any(|x| x.0 == slot.0 as isize && x.1 == chave) {
            let pos = POINT { x: x - m, y: y - m };
            let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (alfa.clamp(0.0, 1.0) * 255.0).round() as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(*slot, None, Some(&pos), None, None, None, COLORREF(0), Some(&bf), ULW_ALPHA);
            let _ = SetWindowPos(*slot, abaixo, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            return;
        }
        feitas.retain(|x| x.0 != slot.0 as isize);
        feitas.push((slot.0 as isize, chave));
        let (ww, hh) = (w_ + 2 * m, h + 2 * m + dy as i32);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: ww, biHeight: -hh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mem = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            return;
        };
        let old = SelectObject(mem, dib);
        // distância até o retângulo arredondado (negativa dentro)
        let dist = |px: f32, py: f32, cx: f32, cy: f32| {
            let qx = (px - cx).abs() - (w_ as f32 / 2.0 - r);
            let qy = (py - cy).abs() - (h as f32 / 2.0 - r);
            let (ox, oy) = (qx.max(0.0), qy.max(0.0));
            (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
        };
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (ww * hh) as usize);
        let (cx, cy) = (m as f32 + w_ as f32 / 2.0, m as f32 + h as f32 / 2.0);
        for yy in 0..hh {
            for xx in 0..ww {
                let i = (yy * ww + xx) as usize;
                let (fx, fy) = (xx as f32 + 0.5, yy as f32 + 0.5);
                if dist(fx, fy, cx, cy) < -1.5 {
                    px[i] = 0; // embaixo do cartão: nada
                    continue;
                }
                let d = dist(fx, fy, cx, cy + dy);
                let a = if d <= 0.0 { amount } else { amount * (-(d * d) / (2.0 * sigma * sigma)).exp() };
                px[i] = ((a.min(1.0) * 255.0).round() as u32) << 24; // preto pré-multiplicado
            }
        }
        let pos = POINT { x: x - m, y: y - m };
        let zero = POINT::default();
        let size = SIZE { cx: ww, cy: hh };
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (alfa.clamp(0.0, 1.0) * 255.0).round() as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(*slot, None, Some(&pos), Some(&size), mem, Some(&zero), COLORREF(0), Some(&bf), ULW_ALPHA);
        let _ = SetWindowPos(*slot, abaixo, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SelectObject(mem, old);
        let _ = DeleteObject(dib);
        let _ = DeleteDC(mem);
    }
}
fn close() {
    let st = g();
    // escondido já transparente: senão, na próxima abertura, o último quadro (inteiro) aparecia por um instante antes
    // do esmaecimento começar do zero, e o alerta parecia abrir, sumir e abrir de novo
    ui::gpu_motion(&st.s, 1.0, 0.0, 0.0, 0.0);
    if st.glass {
        backdrop::fade(st.back, 0.0, 1.0, 0.0, 0.0);
    }
    sombra_alfa(st.shadow, 0.0);
    unsafe {
        if !st.shadow.0.is_null() {
            let _ = ShowWindow(st.shadow, SW_HIDE);
        }
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
        let _ = KillTimer(st.wnd, 1);
    }
    st.target = HWND::default();
    st.on_yes = None;
    st.on_choice = None;
    st.contagem_fim = 0.0;
    st.contagem_txt.clear();
    unsafe {
        let _ = KillTimer(st.wnd, 5);
    }
    st.id_yes = 0;
    st.id_no = 0;
    st.id_third = 0;
    st.task_dlg = false;
    st.third.clear();
    st.btn = [rf(0.0, 0.0, 0.0, 0.0); MAX_BTN];
    st.single = false;
    st.mais.clear();
    st.mapa.clear();
    st.on_resp = None;
    st.esc = false;
    st.esc_livre = false;
    st.opcoes.clear();
    st.opc_h.clear();
    st.opc_r.clear();
    st.detalhes.clear();
    st.det_aberto = false;
    st.det_r = rf(0.0, 0.0, 0.0, 0.0);
    st.info_base.clear();
    st.ajuda = None;
    st.ajuda_r = rf(0.0, 0.0, 0.0, 0.0);
    st.atalhos.clear();
}
/// alerta na tela (de outro programa ou do próprio Shell)
pub fn aberto() -> bool {
    !g().target.0.is_null() || g().on_yes.is_some() || g().on_choice.is_some() || g().on_resp.is_some()
}
/// um lugar do alerta foi escolhido (0 = cancelar, 1 = o padrão, 2 = o terceiro, 3.. = os de mais)
fn responder(slot: i32) {
    let st = g();
    if st.on_resp.is_none() {
        if (0..3).contains(&slot) {
            answer(slot == 1, slot == 2);
        }
        return;
    }
    let idx = if slot < 0 { -1 } else { st.mapa.get(slot as usize).copied().unwrap_or(-1) };
    if idx >= 0 {
        responder_idx(idx);
    }
}
/// a resposta da pergunta de fora (o índice do botão na lista dela, ou -2 = Esc sem botão), com as opções marcadas
fn responder_idx(idx: i32) {
    let st = g();
    let Some(f) = st.on_resp.take() else { return };
    let marcadas: Vec<bool> = st.opcoes.iter().map(|o| o.marcado).collect();
    let t = st.target;
    let mut back = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.wnd, &mut back);
    }
    close();
    unsafe {
        // rede de segurança: se a original não fechar logo depois da resposta, ela volta para a tela no lugar do alerta
        if !t.0.is_null() && IsWindow(t).as_bool() {
            st.pendente = t;
            st.pendente_pos = back;
            SetTimer(st.wnd, 3, 1500, None);
        }
    }
    f(idx, marcadas);
}
/// Esc (e Alt+F4, o fechar): o cancelar do original; sem ele, nada (como no Windows), a não ser com um botão só
fn esc() {
    let st = g();
    if st.on_resp.is_some() {
        if st.esc {
            responder(if st.single { 1 } else { 0 });
        } else if st.esc_livre {
            responder_idx(-2);
        }
        return;
    }
    answer(false, false);
}
/// clique (ou Espaço) num alvo do alerta: botão (lugar), opção (100+), "Mostrar Detalhes" (200), ajuda (201)
fn ativar(alvo: i32) {
    match alvo {
        201 => {
            if let Some(f) = &g().ajuda {
                f();
            }
        }
        200 => alterna_detalhes(),
        k if k >= 100 => marcar((k - 100) as usize),
        k if k >= 0 => responder(k),
        _ => {}
    }
}
fn marcar(k: usize) {
    let st = g();
    let Some(o) = st.opcoes.get(k).cloned() else { return };
    if o.radio {
        for (j, x) in st.opcoes.iter_mut().enumerate() {
            if x.radio {
                x.marcado = j == k;
            }
        }
    } else {
        st.opcoes[k].marcado = !o.marcado;
    }
    paint();
}
/// abre ou fecha a informação expandida embaixo da mensagem; o alerta cresce para baixo
fn alterna_detalhes() {
    let st = g();
    if st.detalhes.is_empty() {
        return;
    }
    st.det_aberto = !st.det_aberto;
    st.info = if !st.det_aberto {
        st.info_base.clone()
    } else if st.info_base.is_empty() {
        st.detalhes.clone()
    } else {
        format!("{}\n\n{}", st.info_base, st.detalhes)
    };
    let foco = st.focus;
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.wnd, &mut r);
    }
    medir();
    let hpx = (panel_h() * sc()).round() as i32;
    show_em((r.left + r.right) / 2, r.top + hpx / 2, false);
    g().focus = foco;
    paint();
}
/// a ordem do Tab: os botões de cima para baixo, as opções, o "Mostrar Detalhes" e a ajuda
fn focaveis() -> Vec<i32> {
    let st = g();
    let mut v: Vec<i32> = ordem().into_iter().map(|i| i as i32).collect();
    v.extend((0..st.opcoes.len()).map(|k| 100 + k as i32));
    if !st.detalhes.is_empty() {
        v.push(200);
    }
    if st.ajuda.is_some() {
        v.push(201);
    }
    v
}
fn mover_foco(passo: i32) {
    let v = focaveis();
    if v.len() < 2 {
        return;
    }
    let p = v.iter().position(|&f| f == g().focus).unwrap_or(0) as i32;
    g().focus = v[(p + passo).rem_euclid(v.len() as i32) as usize];
    paint();
}
/// o que está embaixo do ponto: botão (lugar), opção (100+), "Mostrar Detalhes" (200), ajuda (201) ou nada (-1)
fn acerto(x: f32, y: f32) -> i32 {
    let st = g();
    if in_rect(&st.ajuda_r, x, y) {
        return 201;
    }
    if let Some(k) = st.opc_r.iter().position(|r| in_rect(r, x, y)) {
        return 100 + k as i32;
    }
    if in_rect(&st.det_r, x, y) {
        return 200;
    }
    (0..MAX_BTN).rev().find(|&i| in_rect(&st.btn[i], x, y)).map(|i| i as i32).unwrap_or(-1)
}
/// "&Sim" → ("Sim", a tecla do S); "&&" é um & de verdade
pub fn tira_e(s_: &str) -> (String, u16) {
    let mut out = String::new();
    let mut tecla = 0u16;
    let mut it = s_.chars();
    while let Some(c) = it.next() {
        if c != '&' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('&') => out.push('&'),
            Some(x) => {
                if tecla == 0 && (x as u32) < 0x10000 {
                    let v = unsafe { VkKeyScanW(x as u16) };
                    if v != -1 {
                        tecla = (v as u16) & 0xFF;
                    }
                }
                out.push(x);
            }
            None => {}
        }
    }
    // "はい(Y)": a letra entre parênteses do Windows em japonês, chinês e coreano não aparece no Mac
    if tecla != 0 && out.ends_with(')') {
        if let Some(a) = out.rfind('(') {
            if out[a..].chars().count() == 3 && a > 0 {
                out.truncate(a);
                out = out.trim_end().to_string();
            }
        }
    }
    (out, tecla)
}
/// uma pergunta de outro programa (ou do próprio Shell) no alerta do Mac: o botão padrão é o azul, o de cancelar fica
/// embaixo (Esc), mais de três ficam empilhados. `alvo` é a janela original (se ela fechar, o alerta some; se não fechar
/// depois da resposta, volta para a tela). `f` recebe o índice do botão (ou -2: Esc sem cancelar) e as opções.
/// Devolve false (sem chamar nada) se já houver um alerta aberto
pub fn perguntar(p: Pergunta, alvo: HWND, centro: Option<(i32, i32)>, f: Box<dyn FnOnce(i32, Vec<bool>)>, ajuda: Option<Box<dyn Fn()>>) -> bool {
    let st = g();
    if aberto() || p.botoes.is_empty() {
        return false;
    }
    let n = p.botoes.len();
    let padrao = p.padrao.min(n - 1);
    let cancelar = p.cancelar.filter(|&c| c < n && c != padrao);
    let mut resto: Vec<usize> = (0..n).filter(|&i| i != padrao && Some(i) != cancelar).collect();
    // lugar 0: o cancelar; sem ele, o outro botão (Esc não responde, como no Windows)
    let zero = cancelar.or_else(|| (!resto.is_empty()).then(|| resto.remove(0)));
    let terceiro = (!resto.is_empty()).then(|| resto.remove(0));
    resto.truncate(MAX_BTN - 3);
    st.mapa = vec![zero.map(|i| i as i32).unwrap_or(-1), padrao as i32, terceiro.map(|i| i as i32).unwrap_or(-1)];
    st.mapa.extend(resto.iter().map(|&i| i as i32));
    let nome = |i: Option<usize>| i.map(|i| p.botoes[i].0.clone()).unwrap_or_default();
    st.yes = p.botoes[padrao].0.clone();
    st.no = nome(zero);
    st.third = nome(terceiro);
    st.mais = resto.iter().map(|&i| p.botoes[i].0.clone()).collect();
    st.id_yes = 0;
    st.id_no = 0;
    st.id_third = if terceiro.is_some() { 7 } else { 0 };
    st.single = zero.is_none();
    st.esc = cancelar.is_some() || n == 1;
    st.esc_livre = p.esc_livre;
    st.atalhos = (0..n).filter(|&i| p.botoes[i].1 != 0).filter_map(|i| st.mapa.iter().position(|&m| m == i as i32).map(|lugar| (p.botoes[i].1, lugar as i32))).collect();
    st.title = p.titulo;
    st.info_base = p.info.clone();
    st.info = p.info;
    st.detalhes = p.detalhes;
    st.det_aberto = false;
    st.opcoes = p.opcoes;
    st.on_yes = None;
    st.on_choice = None;
    st.on_resp = Some(f);
    st.ajuda = ajuda;
    st.target = alvo;
    set_icon(&p.icone);
    let (cx, cy) = centro.unwrap_or_else(|| {
        let mut c = POINT::default();
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            let _ = GetCursorPos(&mut c);
            let _ = GetMonitorInfoW(MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        }
        ((mi.rcWork.left + mi.rcWork.right) / 2, mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top) / 3)
    });
    show(cx, cy);
    true
}
/// responde na janela original (o botão dela) ou faz a pergunta do próprio Shell
fn answer(yes: bool, third: bool) {
    let st = g();
    let t = st.target;
    let on_yes = st.on_yes.take();
    let on_choice = st.on_choice.take();
    let (id_yes, id_no, id_third, task_dlg) = (st.id_yes, st.id_no, st.id_third, st.task_dlg);
    let mut back = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.wnd, &mut back);
    }
    close();
    if let Some(f) = on_choice {
        f(if third { 2 } else if yes { 1 } else { 0 });
        return;
    }
    if let Some(f) = on_yes {
        if yes {
            f();
        }
        return;
    }
    unsafe {
        // rede de segurança: se a original não fechar logo depois da resposta, ela volta para a tela no lugar do alerta
        if !t.0.is_null() && IsWindow(t).as_bool() {
            st.pendente = t;
            st.pendente_pos = back;
            SetTimer(st.wnd, 3, 1500, None);
        }
        if id_yes != 0 {
            // caixa de mensagem comum: o clique no botão original
            let id = if third && id_third != 0 {
                id_third
            } else if yes || id_no == 0 {
                id_yes
            } else {
                id_no
            };
            if !t.0.is_null() && IsWindow(t).as_bool() {
                if task_dlg {
                    // TaskDialog: o "clique" documentado (TDM_CLICK_BUTTON); se ela não fechar, volta para a tela
                    let _ = PostMessageW(t, WM_USER + 102, WPARAM(id as usize), LPARAM(0));
                    SetTimer(st.wnd, 3, 800, None);
                } else {
                    let _ = PostMessageW(t, WM_COMMAND, WPARAM((id as u32 | ((BN_CLICKED) << 16)) as usize), LPARAM(GetDlgItem(t, id).unwrap_or_default().0 as isize));
                }
            }
            return;
        }
        let Some(uia) = st.uia.clone() else { return };
        if t.0.is_null() || !IsWindow(t).as_bool() {
            return;
        }
        let Ok(root) = uia.ElementFromHandle(t) else { return };
        let v = VARIANT::from(UIA_ButtonControlTypeId.0);
        let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v) else { return };
        let Ok(arr) = root.FindAll(TreeScope_Descendants, &cond) else { return };
        for i in 0..arr.Length().unwrap_or(0) {
            let Ok(e) = arr.GetElement(i) else { continue };
            let s_ = e.CurrentName().map(|b| b.to_string()).unwrap_or_default().replace('&', "").to_lowercase();
            // os nomes dos botões no idioma do Windows (os outros caem na rede de segurança: a original volta)
            let is_yes = ["yes", "sim", "sí", "si", "oui", "ja", "tak", "evet", "да"].contains(&s_.as_str());
            let is_no = ["no", "não", "nao", "non", "nein", "nie", "hayır", "нет"].contains(&s_.as_str());
            if (yes && is_yes) || (!yes && is_no) {
                if let Ok(inv) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                    let _ = inv.Invoke();
                }
                break;
            }
        }
    }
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
fn class_of(h: HWND) -> String {
    let mut c = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}
fn wnd_text(h: HWND, max: usize) -> String {
    let mut b = vec![0u16; max];
    unsafe {
        let _ = SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(max), LPARAM(b.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    }
    from_w(&b)
}
/// o texto inteiro do controle (issue #629: com 2048 fixos, uma mensagem maior chegava cortada no meio da palavra),
/// até `teto` caracteres
fn wnd_text_inteiro(h: HWND, teto: usize) -> String {
    let mut n = 0usize;
    unsafe {
        let _ = SendMessageTimeoutW(h, WM_GETTEXTLENGTH, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 200, Some(&mut n));
    }
    wnd_text(h, (n + 1).clamp(2048, teto))
}
fn caption(h: HWND) -> String {
    let mut c = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}
/// a posição original fica numa propriedade da própria janela: um Shell encerrado à força deixava a caixa em -32000
fn guarda_lugar(dlg: HWND, wr: &RECT) {
    if wr.left <= -30000 {
        return;
    }
    unsafe {
        let _ = SetPropW(dlg, w!("ShellAlertaX"), HANDLE((wr.left + 40000) as isize as *mut _));
        let _ = SetPropW(dlg, w!("ShellAlertaY"), HANDLE((wr.top + 40000) as isize as *mut _));
    }
}
/// a original sai da tela (continua viva, esperando a resposta), sem esperar a thread dela
fn tira_da_tela(dlg: HWND) -> Option<RECT> {
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(dlg, &mut wr);
        guarda_lugar(dlg, &wr);
        SetWindowPos(dlg, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).ok()?;
    }
    Some(wr)
}
/// textos da janela original (pergunta, nome do arquivo) e o alerta do Mac no lugar
fn take(dlg: HWND) {
    let st = g();
    if aberto() {
        recusa(dlg);
        return;
    }
    // os textos direto dos Static da janela (a UI Automation voltava vazia nas caixas de mensagem do Ableton); uma linha
    // de cada vez
    let mut texts: Vec<String> = Vec::new();
    for c in children(dlg) {
        if !class_of(c).eq_ignore_ascii_case("Static") {
            continue;
        }
        texts.extend(wnd_text(c, 1024).split(['\n', '\r']).filter(|l| !l.is_empty()).map(|l| l.to_string()));
    }
    if let Some(uia) = &st.uia {
        unsafe {
            if let Ok(root) = uia.ElementFromHandle(dlg) {
                let v = VARIANT::from(UIA_TextControlTypeId.0);
                if let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &v) {
                    if let Ok(arr) = root.FindAll(TreeScope_Descendants, &cond) {
                        for i in 0..arr.Length().unwrap_or(0) {
                            if let Some(n) = arr.GetElement(i).ok().and_then(|e| e.CurrentName().ok()).map(|b| b.to_string()).filter(|s_| !s_.is_empty()) {
                                texts.push(n);
                            }
                        }
                    }
                }
            }
        }
    }
    // substituir: "x.wav already exists." / "x.wav já existe." + "Do you want to replace it?"
    let cap = caption(dlg);
    let save_as = cap.eq_ignore_ascii_case("Confirm Save As")
        || cap.eq_ignore_ascii_case("Confirmar Salvar como")
        || (!sis().salvar.is_empty() && cap.to_lowercase() == sis().salvar.to_lowercase());
    let mut achou = false;
    let mut name = String::new();
    for t in &texts {
        let l = t.to_lowercase();
        let at = l.find(" already exists").or_else(|| l.find(" já existe"));
        if let Some(at) = at.filter(|&a| a > 0) {
            name = l.get(..at).and_then(|_| t.get(..at)).unwrap_or(&l[..at]).to_string();
            achou = true;
            break;
        }
        // no idioma do Windows: "<antes>nome<depois>" ("x.png ya existe.")
        let s_ = sis();
        if s_.existe_depois.is_empty() || !l.starts_with(s_.existe_antes.as_str()) {
            continue;
        }
        let ini = s_.existe_antes.len();
        if let Some(at) = l[ini..].find(s_.existe_depois.as_str()).filter(|&a| a > 0) {
            name = l[ini..ini + at].to_string();
            if let Some(orig) = t.get(ini..ini + at) {
                name = orig.to_string(); // com as maiúsculas do original quando os índices batem
            }
            achou = true;
            break;
        }
    }
    // a do Abrir/Salvar novo (a do Ableton) é um TaskDialog: nem o texto nem a UI Automation leem por fora; olha de novo
    // algumas vezes; sem texto, o nome vem do que foi escolhido no Finder
    if !achou && save_as {
        if texts.is_empty() && (st.tentando != dlg || st.tentativas < 3) {
            if st.tentando != dlg {
                st.tentando = dlg;
                st.tentativas = 0;
            }
            st.tentativas += 1;
            unsafe { SetTimer(st.wnd, 2, 150, None) };
            return;
        }
        let last = dialogs::last_saved();
        if !last.is_empty() {
            name = last.rsplit('\\').next().unwrap_or("").to_string();
        }
        achou = true;
    }
    if achou {
        st.title = if name.is_empty() { tr("Já existe um item com este nome. Deseja substituí-lo?") } else { format!("{}{name}{}", tr("“"), tr("” já existe. Deseja substituí-lo?")) };
        st.info = tr("Já existe um arquivo com o mesmo nome. Substituí-lo irá sobrescrever o conteúdo atual.");
        st.yes = tr("Substituir");
        st.no = tr("Cancelar");
        st.target = dlg;
        st.on_yes = None;
        // caixa de mensagem com Sim/Não de verdade: responde pelo id do botão; TaskDialog: TDM_CLICK_BUTTON com Sim/Não
        unsafe {
            if GetDlgItem(dlg, IDYES_).is_ok() && GetDlgItem(dlg, IDNO_).is_ok() {
                st.id_yes = IDYES_;
                st.id_no = IDNO_;
            } else if children(dlg).iter().any(|c| class_of(*c) == "DirectUIHWND") {
                st.id_yes = IDYES_;
                st.id_no = IDNO_;
                st.task_dlg = true;
            }
        }
        set_icon(&exe_of(dlg));
        if let Some(wr) = tira_da_tela(dlg) {
            show((wr.left + wr.right) / 2, (wr.top + wr.bottom) / 2);
        }
        unsafe {
            let _ = SetPropW(dlg, w!("ShellAlertaPego"), HANDLE(1 as *mut _));
        }
        log!("alertas: confirmação de substituir no alerta do Mac ({name}{})", if st.task_dlg { ", TaskDialog" } else { "" });
        return;
    }
    let (mut q, mut file) = (String::new(), String::new());
    for (i, t) in texts.iter().enumerate() {
        let l = t.to_lowercase();
        if q.is_empty() && (l.contains("are you sure") || l.contains("tem certeza") || comeca_com(&l, &sis().apagar) || comeca_com(&l, &sis().lixeira)) {
            q = t.clone();
            if let Some(n) = texts.get(i + 1).filter(|n| !n.contains(':')) {
                file = n.clone();
            }
        }
    }
    if q.is_empty() {
        // não é a confirmação que conhecemos: fica a do Windows
        log!("alertas: confirmação não reconhecida ({} textos)", texts.len());
        recusa(dlg);
        return;
    }
    let lq = q.to_lowercase();
    let permanent = lq.contains("permanent") || comeca_com(&lq, &sis().apagar);
    let to_bin = !permanent && (lq.contains("recycle bin") || lq.contains("lixeira") || comeca_com(&lq, &sis().lixeira));
    let count: u32 = lq.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
    let what = if !file.is_empty() && count == 0 {
        format!("{}{file}{}", tr("“"), tr("”"))
    } else if count > 1 {
        format!("{}{count}{}", tr("estes "), tr(" itens"))
    } else {
        tr("este item")
    };
    if permanent {
        st.title = format!("{}{what}{}", tr("Tem certeza de que deseja apagar "), tr(" permanentemente?"));
        st.info = tr("Você não pode desfazer esta ação.");
        st.yes = tr("Apagar");
    } else if to_bin {
        st.title = format!("{}{what}{}", tr("Tem certeza de que deseja mover "), tr(" para a Lixeira?"));
        st.info.clear();
        st.yes = tr("Mover para a Lixeira");
    } else {
        st.title = q; // pergunta que não reconhecemos: o texto do Windows, no alerta do Mac
        st.info.clear();
        st.yes = tr("Sim");
    }
    st.no = tr("Cancelar");
    st.target = dlg;
    st.on_yes = None;
    set_icon("");
    if let Some(wr) = tira_da_tela(dlg) {
        show((wr.left + wr.right) / 2, (wr.top + wr.bottom) / 2);
    }
    unsafe {
        let _ = SetPropW(dlg, w!("ShellAlertaPego"), HANDLE(1 as *mut _));
    }
    log!("alertas: confirmação do Explorer no alerta do Mac ({})", st.title);
}
/// botões do Windows em inglês → os do projeto
fn rotulo(s_: &str) -> String {
    let t = [("ok", "OK"), ("yes", "Sim"), ("no", "Não"), ("cancel", "Cancelar"), ("retry", "Tentar Novamente"), ("try again", "Tentar Novamente"), ("continue", "Continuar"), ("close", "Fechar"), ("ignore", "Ignorar"), ("abort", "Anular"), ("help", "Ajuda"), ("skip", "Ignorar")];
    let l = s_.to_lowercase();
    t.iter().find(|(en, _)| *en == l).map(|(_, pt_)| tr(pt_)).unwrap_or_else(|| s_.to_string())
}
/// caixa de mensagem (MessageBox, MessageBoxIndirect e as parecidas, com caixas de seleção) de qualquer programa →
/// alerta do Mac, com o botão padrão e o de cancelar do original, o Ajuda no (?) e as teclas de acesso. `cedo`: chamada
/// pela DLL das janelas no WM_INITDIALOG, antes de a caixa aparecer. Devolve se pegou a caixa
fn take_message(dlg: HWND, cedo: bool) -> bool {
    if aberto() || (!cedo && !unsafe { IsWindowVisible(dlg).as_bool() }) {
        return false;
    }
    let mut textos: Vec<HWND> = Vec::new();
    let mut btns: Vec<(HWND, i32, u32)> = Vec::new();
    // caixas de seleção e de escolha: (janela, id, é de escolha)
    let mut checks: Vec<(HWND, i32, bool)> = Vec::new();
    let mut ajuda = HWND::default();
    for c in children(dlg) {
        let cls = class_of(c);
        // a faixa e os enfeites que a nossa DLL das janelas põe dentro da caixa (MacJanelaBarra...) não contam: com eles
        // a caixa parecia ter um controle a mais e ficava a do Windows (o "Windows não encontra..." do Explorador, 18/12)
        if cls.starts_with("MacJanela") || cls.starts_with("WacOS") || cls.starts_with("Shell") {
            continue;
        }
        let id = unsafe { GetDlgCtrlID(c) };
        let estilo = unsafe { GetWindowLongW(c, GWL_STYLE) } as u32;
        if cls.eq_ignore_ascii_case("Static") {
            let tipo = estilo & 0x1F;
            if tipo == 0x3 || (0x4..=0x9).contains(&tipo) || tipo >= 0xE {
                continue; // o ícone (SS_ICON, o 20), imagens e molduras
            }
            if id == 0xFFFF {
                textos.push(c);
            } else if id != 20 {
                return false; // um rótulo de formulário: não é caixa de mensagem
            }
        } else if cls.eq_ignore_ascii_case("Button") {
            match estilo & 0xF {
                0 | 1 | 0xE | 0xF if id == 9 => ajuda = c, // IDHELP: o Ajuda manda WM_HELP e não fecha a caixa
                0 | 1 | 0xE | 0xF if (1..=11).contains(&id) => btns.push((c, id, estilo & 0xF)),
                2 | 3 | 5 | 6 => checks.push((c, id, false)),
                4 | 9 => checks.push((c, id, true)),
                _ => return false, // moldura de grupo, botão desenhado pelo programa
            }
        } else {
            return false; // campo, lista...: não é caixa de mensagem simples, fica a do Windows
        }
    }
    if textos.is_empty() || btns.is_empty() {
        return false;
    }
    let texto = textos.iter().map(|&t| wnd_text_inteiro(t, 1 << 16).trim_end().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    if texto.is_empty() {
        return false; // programa elevado (não deixa ler) ou caixa vazia
    }
    let cap = caption(dlg);
    // título em negrito = o primeiro parágrafo; o resto vira o texto menor
    let mut br_ = texto.find("\n\n").map(|i| (i, 2)).or_else(|| texto.find("\r\n\r\n").map(|i| (i, 4)));
    if br_.is_none() && leo() {
        // Leopard: a 1ª linha é o texto em negrito, o resto o informativo (10.5)
        br_ = texto.find('\n').map(|i| if i > 0 && texto.as_bytes()[i - 1] == b'\r' { (i - 1, 2) } else { (i, 1) });
    }
    let (titulo, info) = if let Some((b, skip)) = br_ {
        (texto[..b].to_string(), texto[b + skip..].to_string())
    } else if texto.chars().count() > 140 && !cap.is_empty() {
        (cap.clone(), texto)
    } else {
        (texto, String::new())
    };
    // o botão padrão é o do original (BS_DEFPUSHBUTTON, ou o DM_GETDEFID); sem ele, o de afirmar
    let mut padrao = btns.iter().position(|b| b.2 == 1 || b.2 == 0xF);
    if padrao.is_none() {
        let mut r = 0usize;
        unsafe {
            let _ = SendMessageTimeoutW(dlg, WM_USER, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut r)); // DM_GETDEFID
        }
        if (r >> 16) & 0xFFFF == 0x534B {
            padrao = btns.iter().position(|b| b.1 == (r & 0xFFFF) as i32);
        }
    }
    let afirma = |id: i32| id == IDOK_ || id == IDYES_ || id == 4 || id == 10 || id == 11; // OK, Sim, Repetir, Tentar, Continuar
    let padrao = padrao.or_else(|| btns.iter().position(|b| afirma(b.1))).unwrap_or(0);
    let botoes: Vec<(String, u16)> = btns
        .iter()
        .map(|b| {
            let (t, k) = tira_e(&wnd_text(b.0, 256));
            (rotulo(&t), k)
        })
        .collect();
    let opcoes: Vec<Opcao> = checks
        .iter()
        .map(|c| {
            let mut m = 0usize;
            unsafe {
                let _ = SendMessageTimeoutW(c.0, BM_GETCHECK, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut m));
            }
            Opcao { texto: tira_e(&wnd_text(c.0, 512)).0, marcado: m == 1, radio: c.2 }
        })
        .collect();
    let p = Pergunta {
        titulo,
        info,
        botoes,
        padrao,
        cancelar: btns.iter().position(|b| b.1 == IDCANCEL_),
        opcoes: opcoes.clone(),
        icone: exe_of(dlg),
        ..Default::default()
    };
    let d = dlg.0 as isize;
    let bt: Vec<(isize, i32)> = btns.iter().map(|b| (b.0 .0 as isize, b.1)).collect();
    let ck: Vec<(isize, i32, bool, bool)> = checks.iter().zip(&opcoes).map(|(c, o)| (c.0 .0 as isize, c.1, c.2, o.marcado)).collect();
    // a resposta: o clique nas caixas de seleção que mudaram (o estado e o aviso BN_CLICKED, como um clique) e no botão
    let f = Box::new(move |idx: i32, marc: Vec<bool>| unsafe {
        let d = HWND(d as *mut _);
        if !IsWindow(d).as_bool() {
            return;
        }
        let clique = |id: i32| WPARAM(((id as u32 & 0xFFFF) | (BN_CLICKED << 16)) as usize);
        for (k, &(h, id, radio, ini)) in ck.iter().enumerate() {
            let m = marc.get(k).copied().unwrap_or(ini);
            if m != ini && (m || !radio) {
                let _ = PostMessageW(HWND(h as *mut _), BM_SETCHECK, WPARAM(m as usize), LPARAM(0));
                let _ = PostMessageW(d, WM_COMMAND, clique(id), LPARAM(h));
            }
        }
        if let Some(&(h, id)) = usize::try_from(idx).ok().and_then(|i| bt.get(i)) {
            let _ = PostMessageW(d, WM_COMMAND, clique(id), LPARAM(h));
        }
    });
    let aj = ajuda.0 as isize;
    let fa: Option<Box<dyn Fn()>> = (aj != 0).then(|| {
        Box::new(move || unsafe {
            let _ = PostMessageW(HWND(d as *mut _), WM_COMMAND, WPARAM((9 | (BN_CLICKED << 16)) as usize), LPARAM(aj));
        }) as Box<dyn Fn()>
    });
    // sem esperar a thread do programa (o Ableton ocupado deixava o Shell parado)
    let Some(wr) = tira_da_tela(dlg) else {
        return false; // não deixou mexer (elevado)
    };
    let n = btns.len();
    unsafe {
        let _ = SetPropW(dlg, w!("ShellAlertaPego"), HANDLE(1 as *mut _));
    }
    if !perguntar(p, dlg, Some(((wr.left + wr.right) / 2, (wr.top + wr.bottom) / 2)), f, fa) {
        unsafe {
            let _ = RemovePropW(dlg, w!("ShellAlertaPego"));
        }
        devolve(dlg);
        return false;
    }
    log!("alertas: caixa de mensagem de {cap} no alerta do Mac ({n} botão(ões), {} opção(ões){})", checks.len(), if aj != 0 { ", Ajuda" } else { "" });
    true
}
/// a original volta para onde estava (não deu para mostrar o alerta, ou ele não respondeu)
fn devolve(dlg: HWND) {
    unsafe {
        let (x, y) = (GetPropW(dlg, w!("ShellAlertaX")), GetPropW(dlg, w!("ShellAlertaY")));
        if !x.is_invalid() && !y.is_invalid() {
            let _ = SetWindowPos(dlg, HWND_TOP, x.0 as isize as i32 - 40000, y.0 as isize as i32 - 40000, 0, 0, SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
        }
    }
}
// ---------------------------------------------------------------- caixas lidas pela UI Automation

/// a caixa fica invisível (alfa 0) até o alerta decidir; a marca "ShellAlertaVeu" guarda se ela já era em camadas (a
/// mesma marca vale para a DLL das janelas, que faz isso de dentro do programa). Programa elevado: não deixa (false)
pub fn veu(h: HWND) -> bool {
    unsafe {
        if !GetPropW(h, w!("ShellAlertaVeu")).is_invalid() {
            return true;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let had = ex & WS_EX_LAYERED.0 as isize != 0;
        if !had && SetWindowLongPtrW(h, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize) == 0 {
            return false;
        }
        if SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA).is_err() {
            if !had {
                SetWindowLongPtrW(h, GWL_EXSTYLE, ex);
            }
            return false;
        }
        let _ = SetPropW(h, w!("ShellAlertaVeu"), HANDLE((1 | if had { 2 } else { 0 }) as *mut _));
    }
    true
}
/// tira o véu (a caixa volta a aparecer, como era)
pub fn desvela(h: HWND) {
    unsafe {
        let v = GetPropW(h, w!("ShellAlertaVeu"));
        if v.is_invalid() || !IsWindow(h).as_bool() {
            return;
        }
        let _ = RemovePropW(h, w!("ShellAlertaVeu"));
        let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
        if v.0 as isize & 2 == 0 {
            SetWindowLongPtrW(h, GWL_EXSTYLE, GetWindowLongPtrW(h, GWL_EXSTYLE) & !(WS_EX_LAYERED.0 as isize));
        }
    }
}
fn devolve_dims(dlg: HWND) {
    let st = g();
    let k = dlg.0 as isize;
    for (_, d) in st.dims.iter().filter(|x| x.0 == k) {
        devolve(HWND(*d as *mut _));
    }
    st.dims.retain(|x| x.0 != k);
}
/// não deu para pôr o alerta: a original (e o fundo escuro dela) volta como era
fn devolve_tudo(dlg: HWND) {
    if unsafe { IsWindow(dlg).as_bool() } {
        devolve(dlg);
        desvela(dlg);
    }
    devolve_dims(dlg);
}
/// #32770 com o DirectUIHWND de um TaskDialog (e nada das janelas de arquivos, folhas de propriedades e formulários)
fn e_task(h: HWND) -> bool {
    let mut tem = false;
    for c in children(h) {
        let cls = class_of(c);
        if cls == "DirectUIHWND" {
            tem |= unsafe { GetParent(c) }.is_ok_and(|p| p == h);
        } else if ["DUIViewWndClassName", "SHELLDLL_DefView", "Edit", "ComboBox", "ComboBoxEx32", "SysTabControl32", "SysListView32", "SysTreeView32", "msctls_progress32"].contains(&cls.as_str()) || cls.starts_with("RichEdit") {
            return false;
        }
    }
    tem
}
unsafe extern "system" fn dims_cb(h: HWND, l: LPARAM) -> BOOL {
    let (pid, v) = &mut *(l.0 as *mut (u32, Vec<HWND>));
    let mut p = 0u32;
    GetWindowThreadProcessId(h, Some(&mut p));
    if p == *pid && IsWindowVisible(h).as_bool() && class_of(h) == "Shell_Dim" {
        v.push(h);
    }
    TRUE
}
/// a caixa vai ser lida pela UI Automation (TaskDialog, Shell_Dialog): fica invisível e sai da tela já, e a thread lê
fn comecar_leitura(dlg: HWND) -> bool {
    let st = g();
    let k = dlg.0 as isize;
    if st.lendo.iter().any(|x| x.0 == k) || st.target == dlg {
        return true;
    }
    if aberto() || unsafe { !GetPropW(dlg, w!("ShellAlertaPego")).is_invalid() } {
        return false;
    }
    if !veu(dlg) {
        return false; // elevado: fica a do Windows
    }
    let Some(wr) = tira_da_tela(dlg) else {
        desvela(dlg);
        return false;
    };
    if class_of(dlg) == "Shell_Dialog" {
        // o fundo escuro que ela põe na tela inteira sai junto
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(dlg, Some(&mut pid)) };
        let mut achou: (u32, Vec<HWND>) = (pid, Vec::new());
        unsafe {
            let _ = EnumWindows(Some(dims_cb), LPARAM(&mut achou as *mut _ as isize));
        }
        for d in achou.1 {
            if tira_da_tela(d).is_some() {
                st.dims.push((k, d.0 as isize));
            }
        }
    }
    if !mandar(Trabalho::Ler(k)) {
        devolve_tudo(dlg);
        return false;
    }
    st.lendo.push((k, unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() }, wr));
    unsafe { SetTimer(st.wnd, 6, 500, None) };
    true
}
/// como a resposta volta para a caixa original
enum Volta {
    /// TaskDialog: o id de cada botão; de cada opção, o id do botão de opção (-1 = a caixa de seleção) e como estava
    Task { ids: Vec<i32>, radios: Vec<i32>, ini: Vec<bool> },
    /// as outras: o id e o nome (UI Automation) de cada botão e de cada opção, e como as opções estavam
    Uia { botoes: Vec<(String, String)>, opcoes: Vec<(String, String)>, ini: Vec<bool> },
}
struct Lido {
    p: Pergunta,
    volta: Volta,
    tipo: &'static str,
}
enum Trabalho {
    Ler(isize),
    Agir { dlg: isize, botao: Option<(String, String)>, marcar: Vec<(String, String)> },
}
static LEITOR: std::sync::Mutex<Option<std::sync::mpsc::Sender<Trabalho>>> = std::sync::Mutex::new(None);
static LEITOR_JANELA: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
fn mandar(t: Trabalho) -> bool {
    LEITOR.lock().ok().and_then(|f| f.as_ref().map(|s| s.send(t).is_ok())).unwrap_or(false)
}
/// a thread da UI Automation: lê as caixas e aperta os botões delas, sem parar a thread da interface (um programa
/// ocupado faria o Shell esperar até o prazo da UI Automation)
fn iniciar_leitor() {
    let (tx, rx) = std::sync::mpsc::channel::<Trabalho>();
    *LEITOR.lock().unwrap() = Some(tx);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(u) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) else { return };
        if let Ok(u2) = u.cast::<IUIAutomation2>() {
            let _ = u2.SetConnectionTimeout(800);
            let _ = u2.SetTransactionTimeout(1500);
        }
        while let Ok(t) = rx.recv() {
            match t {
                Trabalho::Ler(dlg) => {
                    let r = ler_uia(&u, HWND(dlg as *mut _));
                    let b = Box::into_raw(Box::new(r));
                    let w_ = HWND(LEITOR_JANELA.load(std::sync::atomic::Ordering::SeqCst) as *mut _);
                    if PostMessageW(w_, WM_AL_LIDO, WPARAM(dlg as usize), LPARAM(b as isize)).is_err() {
                        drop(Box::from_raw(b));
                    }
                }
                Trabalho::Agir { dlg, botao, marcar } => agir_uia(&u, HWND(dlg as *mut _), botao, marcar),
            }
        }
        CoUninitialize();
    });
}
/// um elemento lido (tudo de uma vez, pelo cache da UI Automation)
struct El {
    id: String,
    nome: String,
    tipo: i32,
    hwnd: isize,
    foco: bool,
    /// o estado do MSAA (0x1 indisponível, 0x10 marcado, 0x100 padrão)
    estado: u32,
    marcado: bool,
    tecla: u16,
}
unsafe fn raiz_uia(u: &IUIAutomation, dlg: HWND) -> Option<IUIAutomationElement> {
    let du = FindWindowExW(dlg, None, w!("DirectUIHWND"), None).ok().filter(|h| !h.0.is_null())?;
    u.ElementFromHandle(du).ok()
}
unsafe fn ler_todos(u: &IUIAutomation, root: &IUIAutomationElement) -> (Vec<El>, Vec<IUIAutomationElement>) {
    let (mut els, mut objs) = (Vec::new(), Vec::new());
    let (Ok(c), Ok(tc)) = (u.CreateCacheRequest(), u.CreateTrueCondition()) else { return (els, objs) };
    for p in [
        UIA_NamePropertyId,
        UIA_AutomationIdPropertyId,
        UIA_ControlTypePropertyId,
        UIA_NativeWindowHandlePropertyId,
        UIA_HasKeyboardFocusPropertyId,
        UIA_LegacyIAccessibleStatePropertyId,
        UIA_ToggleToggleStatePropertyId,
        UIA_SelectionItemIsSelectedPropertyId,
        UIA_AccessKeyPropertyId,
    ] {
        let _ = c.AddProperty(p);
    }
    let Ok(arr) = root.FindAllBuildCache(TreeScope_Descendants, &tc, &c) else { return (els, objs) };
    for i in 0..arr.Length().unwrap_or(0) {
        let Ok(e) = arr.GetElement(i) else { continue };
        let num = |p: UIA_PROPERTY_ID| e.GetCachedPropertyValue(p).ok().and_then(|v| i32::try_from(&v).ok());
        let estado = num(UIA_LegacyIAccessibleStatePropertyId).unwrap_or(0) as u32;
        let sel = e.GetCachedPropertyValue(UIA_SelectionItemIsSelectedPropertyId).ok().and_then(|v| bool::try_from(&v).ok()).unwrap_or(false);
        // a tecla de acesso ("Alt+y")
        let ak = e.CachedAccessKey().map(|b| b.to_string()).unwrap_or_default();
        let tecla = ak.rsplit('+').next().filter(|t| t.chars().count() == 1).and_then(|t| t.chars().next()).map(|ch| {
            let v = VkKeyScanW(ch as u16);
            if v == -1 { 0 } else { (v as u16) & 0xFF }
        });
        els.push(El {
            id: e.CachedAutomationId().map(|b| b.to_string()).unwrap_or_default(),
            nome: e.CachedName().map(|b| b.to_string()).unwrap_or_default(),
            tipo: e.CachedControlType().map(|t| t.0).unwrap_or(0),
            hwnd: e.CachedNativeWindowHandle().map(|h| h.0 as isize).unwrap_or(0),
            foco: e.CachedHasKeyboardFocus().map(|b| b.as_bool()).unwrap_or(false),
            estado,
            marcado: num(UIA_ToggleToggleStatePropertyId) == Some(1) || sel || estado & 0x10 != 0,
            tecla: tecla.unwrap_or(0),
        });
        objs.push(e);
    }
    (els, objs)
}
unsafe fn invocar(e: &IUIAutomationElement) -> bool {
    e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).is_ok_and(|inv| inv.Invoke().is_ok())
}
/// a pergunta da caixa (na thread da UI Automation)
unsafe fn ler_uia(u: &IUIAutomation, dlg: HWND) -> Option<Lido> {
    if !IsWindow(dlg).as_bool() {
        return None;
    }
    let root = raiz_uia(u, dlg)?;
    let classe = root.CurrentClassName().map(|b| b.to_string()).unwrap_or_default();
    let (els, objs) = ler_todos(u, &root);
    let mut p = Pergunta { icone: exe_of(dlg), ..Default::default() };
    if classe == "TaskDialog" {
        let mut detalhes: String = els.iter().filter(|e| e.id.starts_with("Expanded") && e.tipo == UIA_TextControlTypeId.0).map(|e| e.nome.clone()).collect::<Vec<_>>().join("\n\n");
        if detalhes.is_empty() {
            // a informação expandida só existe aberta: abre na original (fora da tela, invisível), lê e fecha de novo
            if let Some(k) = els.iter().position(|e| e.id == "ExpandoButton") {
                if invocar(&objs[k]) {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    let (e2, o2) = ler_todos(u, &root);
                    detalhes = e2.iter().filter(|e| e.id.starts_with("Expanded") && e.tipo == UIA_TextControlTypeId.0).map(|e| e.nome.clone()).collect::<Vec<_>>().join("\n\n");
                    if let Some(k2) = e2.iter().position(|e| e.id == "ExpandoButton") {
                        invocar(&o2[k2]);
                    }
                }
            }
        }
        let (mut instr, mut conteudo, mut rodape) = (String::new(), String::new(), String::new());
        let (mut ids, mut radios, mut padrao, mut foco) = (Vec::new(), Vec::new(), None, None);
        for e in &els {
            match e.id.as_str() {
                "MainInstruction" => instr = e.nome.clone(),
                "ContentText" => conteudo = e.nome.clone(),
                "FootnoteText" => rodape = e.nome.clone(),
                "VerificationCheckBox" => {
                    p.opcoes.push(Opcao { texto: e.nome.clone(), marcado: e.marcado, radio: false });
                    radios.push(-1);
                }
                x if x.starts_with("RadioButton_") => {
                    p.opcoes.push(Opcao { texto: e.nome.clone(), marcado: e.marcado, radio: true });
                    radios.push(x[12..].parse().unwrap_or(0));
                }
                x if x.starts_with("CommandButton_") || x.starts_with("CommandLink_") => {
                    let id: i32 = x.rsplit('_').next().and_then(|n| n.parse().ok()).unwrap_or(0);
                    // o padrão: o estilo do botão (BS_DEFPUSHBUTTON, BS_DEFCOMMANDLINK) ou o estado "padrão" do MSAA
                    let estilo = if e.hwnd != 0 { GetWindowLongW(HWND(e.hwnd as *mut _), GWL_STYLE) as u32 & 0xF } else { 0 };
                    if estilo == 1 || estilo == 0xF || e.estado & 0x100 != 0 {
                        padrao.get_or_insert(ids.len());
                    }
                    if e.foco {
                        foco.get_or_insert(ids.len());
                    }
                    // o link de comando tem a nota numa segunda linha: fica só o rótulo
                    p.botoes.push((rotulo(e.nome.lines().next().unwrap_or("").trim()), e.tecla));
                    ids.push(id);
                }
                _ => {}
            }
        }
        if ids.is_empty() {
            return None;
        }
        if instr.is_empty() {
            p.titulo = conteudo;
        } else {
            p.titulo = instr;
            p.info = conteudo;
        }
        if !rodape.is_empty() {
            p.info = if p.info.is_empty() { rodape } else { format!("{}\n\n{rodape}", p.info) };
        }
        p.detalhes = detalhes;
        p.padrao = padrao.or(foco).unwrap_or(0);
        p.cancelar = ids.iter().position(|&i| i == IDCANCEL_);
        // sem o Cancelar, o X (TDF_ALLOW_DIALOG_CANCELLATION) ainda fecha com Esc
        p.esc_livre = p.cancelar.is_none() && GetWindowLongW(dlg, GWL_STYLE) as u32 & WS_SYSMENU.0 != 0;
        let ini = p.opcoes.iter().map(|o| o.marcado).collect();
        return Some(Lido { p, volta: Volta::Task { ids, radios, ini }, tipo: "TaskDialog" });
    }
    // as outras (a "Este app não pode ser executado no PC"): os textos, os botões e as opções que houver; com campo,
    // lista, árvore ou abas é um formulário, e fica o do Windows
    let formulario = [UIA_EditControlTypeId, UIA_ComboBoxControlTypeId, UIA_ListControlTypeId, UIA_TreeControlTypeId, UIA_TabControlTypeId, UIA_DocumentControlTypeId, UIA_DataGridControlTypeId];
    if els.iter().any(|e| formulario.iter().any(|t| t.0 == e.tipo)) {
        return None;
    }
    let textos: Vec<&El> = els.iter().filter(|e| e.tipo == UIA_TextControlTypeId.0 && !e.nome.trim().is_empty()).collect();
    let ti = textos.iter().position(|e| e.id == "Title" || e.id == "MainInstruction").unwrap_or(0);
    p.titulo = textos.get(ti).map(|e| e.nome.clone()).unwrap_or_else(|| caption(dlg));
    p.info = textos.iter().enumerate().filter(|(i, e)| *i != ti && e.nome != p.titulo).map(|(_, e)| e.nome.trim().to_string()).collect::<Vec<_>>().join("\n\n");
    let (mut botoes, mut opcoes) = (Vec::new(), Vec::new());
    for e in &els {
        if e.nome.trim().is_empty() || e.estado & 0x1 != 0 {
            continue; // sem nome ou desabilitado
        }
        if e.tipo == UIA_ButtonControlTypeId.0 {
            if e.foco || e.estado & 0x100 != 0 {
                p.padrao = botoes.len();
            }
            let l = e.nome.to_lowercase();
            if e.id.to_lowercase().contains("cancel") || ["cancel", "cancelar", "close", "fechar"].contains(&l.as_str()) {
                p.cancelar = Some(botoes.len());
            }
            p.botoes.push((rotulo(&e.nome), e.tecla));
            botoes.push((e.id.clone(), e.nome.clone()));
        } else if e.tipo == UIA_CheckBoxControlTypeId.0 || e.tipo == UIA_RadioButtonControlTypeId.0 {
            p.opcoes.push(Opcao { texto: e.nome.clone(), marcado: e.marcado, radio: e.tipo == UIA_RadioButtonControlTypeId.0 });
            opcoes.push((e.id.clone(), e.nome.clone()));
        }
    }
    if botoes.is_empty() || p.titulo.is_empty() {
        return None;
    }
    let ini = p.opcoes.iter().map(|o| o.marcado).collect();
    Some(Lido { p, volta: Volta::Uia { botoes, opcoes, ini }, tipo: "caixa do Windows" })
}
/// a resposta numa caixa que não é TaskDialog: Toggle/Select nas opções que mudaram e Invoke no botão (UI Automation)
unsafe fn agir_uia(u: &IUIAutomation, dlg: HWND, botao: Option<(String, String)>, marcar: Vec<(String, String)>) {
    if !IsWindow(dlg).as_bool() {
        return;
    }
    let Some(root) = raiz_uia(u, dlg) else { return };
    let (els, objs) = ler_todos(u, &root);
    let acha = |k: &(String, String)| els.iter().position(|e| e.id == k.0 && e.nome == k.1);
    for k in &marcar {
        if let Some(i) = acha(k) {
            if let Ok(t) = objs[i].GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                let _ = t.Toggle();
            } else if let Ok(s_) = objs[i].GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                let _ = s_.Select();
            }
        }
    }
    match botao.as_ref().and_then(|b| acha(b)) {
        Some(i) => {
            invocar(&objs[i]);
        }
        None => {
            let _ = PostMessageW(dlg, WM_CLOSE, WPARAM(0), LPARAM(0)); // Esc sem botão: fechar
        }
    }
}
/// a thread leu a caixa: o alerta do Mac no lugar dela, ou ela volta (não deu para ler, ou já há outro alerta)
fn lido(k: isize, r: Option<Lido>) {
    let st = g();
    let dlg = HWND(k as *mut _);
    let Some(pos) = st.lendo.iter().position(|x| x.0 == k) else { return };
    let (_, _, wr) = st.lendo.remove(pos);
    let Some(l) = r.filter(|_| unsafe { IsWindow(dlg).as_bool() } && !aberto()) else {
        log!("alertas: a caixa não deu para ler ou já há um alerta; fica a do Windows");
        devolve_tudo(dlg);
        return;
    };
    let n = l.p.botoes.len();
    let radio: Vec<bool> = l.p.opcoes.iter().map(|o| o.radio).collect();
    let f: Box<dyn FnOnce(i32, Vec<bool>)> = match l.volta {
        Volta::Task { ids, radios, ini } => Box::new(move |idx, marc| unsafe {
            let d = HWND(k as *mut _);
            if !IsWindow(d).as_bool() {
                return;
            }
            for (j, &id) in radios.iter().enumerate() {
                let m = marc.get(j).copied().unwrap_or(ini[j]);
                if m == ini[j] {
                    continue;
                }
                if id == -1 {
                    let _ = PostMessageW(d, TDM_CLICK_VERIFICATION, WPARAM(m as usize), LPARAM(0));
                } else if m {
                    let _ = PostMessageW(d, TDM_CLICK_RADIO_BUTTON, WPARAM(id as usize), LPARAM(0));
                }
            }
            let id = usize::try_from(idx).ok().and_then(|i| ids.get(i).copied()).unwrap_or(IDCANCEL_);
            let _ = PostMessageW(d, TDM_CLICK_BUTTON, WPARAM(id as usize), LPARAM(0));
        }),
        Volta::Uia { botoes, opcoes, ini } => Box::new(move |idx, marc| {
            // as que mudaram (o botão de opção só quando foi escolhido: desmarcar é escolher outro)
            let marcar = opcoes.iter().enumerate().filter(|(j, _)| marc.get(*j).is_some_and(|&m| m != ini[*j] && (m || !radio[*j]))).map(|(_, o)| o.clone()).collect();
            let botao = usize::try_from(idx).ok().and_then(|i| botoes.get(i).cloned());
            mandar(Trabalho::Agir { dlg: k, botao, marcar });
        }),
    };
    unsafe {
        let _ = SetPropW(dlg, w!("ShellAlertaPego"), HANDLE(1 as *mut _));
    }
    let tipo = l.tipo;
    if !perguntar(l.p, dlg, Some(((wr.left + wr.right) / 2, (wr.top + wr.bottom) / 2)), f, None) {
        devolve_tudo(dlg);
        return;
    }
    log!("alertas: {tipo} de {} no alerta do Mac ({n} botão(ões))", caption(dlg));
}

/// a largura do texto e as fontes do título e da mensagem do tema atual
fn formatos() -> (f32, IDWriteTextFormat, IDWriteTextFormat) {
    let inner = if leo() {
        L_W - L_TX - 20.0
    } else if golden() {
        aw() - 2.0 * G_PAD
    } else if tahoe() {
        aw() - 2.0 * T_PAD
    } else {
        aw() - 2.0 * APAD
    };
    let (tt, ti) = if leo() {
        (leo_fmt(13.0, DWRITE_FONT_WEIGHT_BOLD), leo_fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL))
    } else {
        let al = if golden() { DWRITE_TEXT_ALIGNMENT_LEADING } else { DWRITE_TEXT_ALIGNMENT_CENTER };
        (fmt(13.0, DWRITE_FONT_WEIGHT_BOLD, al, true), fmt(if golden() { 13.0 } else { 11.0 }, DWRITE_FONT_WEIGHT_NORMAL, al, true))
    };
    (inner, tt, ti)
}
fn medir() {
    let st = g();
    let (inner, tt, ti) = formatos();
    st.title_h = text_h(&st.title, &tt, inner);
    st.info_h = text_h(&st.info, &ti, inner);
    let (x0, x1) = coluna();
    let of = opc_fmt();
    st.opc_h = st.opcoes.iter().map(|o| text_h(&o.texto, &of, x1 - x0 - 20.0).max(16.0)).collect();
    st.info_total = st.info_h;
    st.info_rola = 0.0;
    st.hover = -1;
    st.press = -1;
    st.focus = 1;
    if st.icon_img.is_none() {
        let i = st.icon_of.clone();
        st.icon_of = "\u{0}".into();
        set_icon(&i);
    }
}
/// issue #605: uma mensagem enorme (a pilha de um erro do .NET) deixava o alerta mais alto que a tela, com o botão fora
/// dela. A caixa da mensagem fica da altura que cabe em max_h e o texto rola dentro dela (issue #629: antes ele era
/// cortado com "…" e o resto da mensagem não tinha como ser lido)
fn limitar_info(max_h: f32) {
    let st = g();
    let sobra = panel_h() - max_h;
    if sobra > 0.0 && st.info_h > 0.0 {
        st.info_h = (st.info_h - sobra).max(48.0f32.min(st.info_total)).floor();
    }
}
fn show(cx: i32, cy: i32) {
    show_em(cx, cy, true);
}
/// `animar`: o esmaecimento de abrir. A pergunta de outro programa aparece inteira já no 1º quadro (ela toma o lugar
/// de uma caixa que o programa acabou de abrir: nada de atraso)
fn show_em(mut cx: i32, mut cy: i32, animar: bool) {
    let st = g();
    medir();
    unsafe {
        // a dona da pergunta saiu da tela (a janela de Salvar trocada pelo Finder fica em -32000), ou fora de qualquer
        // monitor: no meio do monitor do ponteiro, a um terço da altura, como o Mac (Firefox, issue #8)
        let own = if st.target.0.is_null() { HWND::default() } else { GetWindow(st.target, GW_OWNER).unwrap_or_default() };
        let mut orc = RECT::default();
        if !own.0.is_null() {
            let _ = GetWindowRect(GetAncestor(own, GA_ROOT), &mut orc);
        }
        if (!own.0.is_null() && orc.left <= -30000) || MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONULL).is_invalid() {
            let mut c = POINT::default();
            let _ = GetCursorPos(&mut c);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY), &mut mi);
            cx = (mi.rcWork.left + mi.rcWork.right) / 2;
            cy = mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top) / 3;
        }
        // a escala do monitor onde vai abrir (a da janela pode ser a de outro monitor ainda: abria cortado)
        let k = if g().foto { sc() } else { ui::scale_mon(MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTOPRIMARY)) };
        let mut mw = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let tem_mon = GetMonitorInfoW(MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTOPRIMARY), &mut mw).as_bool() && !g().foto;
        if tem_mon {
            limitar_info((mw.rcWork.bottom - mw.rcWork.top) as f32 / k * 0.9);
        }
        let (wpx, hpx) = ((aw() * k).round() as i32, (panel_h() * k).round() as i32);
        let (x, mut y) = (cx - wpx / 2, cy - hpx / 2);
        if tem_mon {
            // dentro da área de trabalho do monitor: o botão nunca fica fora da tela
            y = y.min(mw.rcWork.bottom - hpx).max(mw.rcWork.top);
        }
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        // posicionar sem mostrar -> desenhar -> mostrar: mostrado antes do desenho, o vidro de trás aparecia por um
        // instante como ficou na última vez (inteiro) e só depois a animação começava do zero; o alerta parecia abrir,
        // fechar e abrir de novo
        let _ = SetWindowPos(st.back, st.wnd, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = animar;
        st.open_at = anim::now() - 1000.0;
        st.abrindo = true;
        paint();
        st.abrindo = false;
        let _ = SetWindowPos(st.back, st.wnd, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        shadow_show(x, y, wpx, hpx, k, alert_r());
        let _ = ShowWindow(st.wnd, SW_SHOW);
        let k_ = st.target.0 as isize;
        if let Some(p) = st.nascidos.iter().position(|x| x.0 == k_ && k_ != 0) {
            let (_, t0) = st.nascidos.remove(p);
            // (programa de 32 bits: o instante chega cortado no lParam e não dá para medir)
            let d = anim::now() - t0;
            if (0.0..10000.0).contains(&d) {
                log!("alertas: 1º quadro do alerta {d:.1} ms depois de a caixa nascer");
            }
        }
        ui::frame_clock(st.wnd, WM_AL_FRAME, true);
        traz_para_frente();
        if !st.target.0.is_null() {
            SetTimer(st.wnd, 1, 300, None); // a original sumiu? o alerta some junto
        }
    }
}
fn preparar_confirm(st: &mut S, titulo: &str, texto: &str, botao: &str, ok: Box<dyn FnOnce()>, single: bool) {
    st.title = titulo.into();
    st.info = texto.into();
    st.yes = botao.into();
    st.no = tr("Cancelar");
    st.id_third = 0;
    st.third.clear();
    st.mais.clear();
    st.single = single;
    st.on_yes = Some(ok);
}
fn confirm_com(titulo: &str, texto: &str, botao: &str, ok: Box<dyn FnOnce()>, icone: &str, single: bool) {
    let st = g();
    if !st.target.0.is_null() || st.on_choice.is_some() || st.on_resp.is_some() {
        return; // já tem um alerta aberto
    }
    preparar_confirm(st, titulo, texto, botao, ok, single);
    set_icon(icone);
    let mut c = POINT::default();
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetCursorPos(&mut c);
        let _ = GetMonitorInfoW(MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    }
    show((mi.rcWork.left + mi.rcWork.right) / 2, mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top) / 3);
    g().target = HWND::default();
}
/// pergunta do próprio Shell (Esvaziar Lixeira do Dock, Desligar...): o mesmo alerta, no meio da tela
pub fn confirm(titulo: &str, texto: &str, botao: &str, ok: Box<dyn FnOnce()>, icone: &str) {
    confirm_com(titulo, texto, botao, ok, icone, false);
}
/// pergunta do próprio Shell com três respostas (o conflito de cópia: Substituir, Ignorar, Parar; o Desligar do
/// Windows: Desligar, Reiniciar, Cancelar). `f` recebe 1 (`sim`, o botão azul), 2 (`terceiro`) ou 0 (`nao`, Esc).
/// Devolve false (e não chama `f`) se já houver um alerta na tela.
/// Todas no alerta padrão, o mesmo do Esvaziar Lixeira (painel, ícone, texto, botões e vidro de cada tema): o "fechou
/// inesperadamente", o Desligar, o Substituir da cópia.
pub fn escolher(titulo: &str, texto: &str, sim: &str, nao: &str, terceiro: &str, f: Box<dyn FnOnce(i32)>, icone: &str) -> bool {
    let st = g();
    if aberto() {
        return false;
    }
    st.title = titulo.into();
    st.info = texto.into();
    st.yes = sim.into();
    st.no = nao.into();
    st.third = terceiro.into();
    st.id_third = 7; // três botões (o desenho só olha se há um terceiro)
    st.single = false;
    st.on_yes = None;
    st.on_choice = Some(f);
    set_icon(icone);
    let mut c = POINT::default();
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetCursorPos(&mut c);
        let _ = GetMonitorInfoW(MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY), &mut mi);
    }
    show((mi.rcWork.left + mi.rcWork.right) / 2, mi.rcWork.top + (mi.rcWork.bottom - mi.rcWork.top) / 3);
    g().target = HWND::default();
    true
}
/// contagem regressiva no alerta aberto (o Desligar do Mac: "Se você não fizer nada, o computador será desligado
/// automaticamente em 60 segundos."): `modelo` tem {n}; o texto muda a cada segundo e, no zero, vale o botão azul
pub fn contagem(segundos: u32, modelo: &str) {
    let st = g();
    if !aberto() {
        return;
    }
    st.contagem_fim = anim::now() + segundos as f64 * 1000.0;
    st.contagem_txt = modelo.to_string();
    st.info = modelo.replace("{n}", &segundos.to_string());
    medir();
    show_mesmo_lugar();
    unsafe {
        SetTimer(st.wnd, 5, 250, None);
    }
}
/// refaz o tamanho do alerta aberto sem mudar de lugar (o texto mudou)
fn show_mesmo_lugar() {
    let st = g();
    if st.foto {
        paint();
        return;
    }
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(st.wnd, &mut r);
        show((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    }
}
fn passa_contagem() {
    let st = g();
    if st.contagem_fim == 0.0 || !aberto() {
        return;
    }
    let falta = ((st.contagem_fim - anim::now()) / 1000.0).ceil().max(0.0) as u32;
    if falta == 0 {
        log!("alertas: a contagem chegou a zero");
        answer(true, false);
        return;
    }
    let novo = st.contagem_txt.replace("{n}", &falta.to_string());
    if novo != st.info {
        st.info = novo;
        paint();
    }
}
/// aviso do próprio Shell com um botão só (o "Sobre" dos apps do WacOS, issue #548): fecha no OK, Esc ou Enter
pub fn informar(titulo: &str, texto: &str, icone: &str) {
    confirm_com(titulo, texto, &tr("OK"), Box::new(|| {}), icone, true);
}
fn is_delete_dialog(h: HWND) -> bool {
    if class_of(h) != "#32770" {
        return false;
    }
    let t = caption(h);
    ["Delete File", "Delete Folder", "Delete Multiple Items", "Delete Shortcut", "Excluir Arquivo", "Excluir Pasta", "Excluir Vários Itens", "Excluir Atalho", "Confirm Save As", "Confirmar Salvar como", "Confirmar Salvar Como"].iter().any(|s_| t.eq_ignore_ascii_case(s_))
        || sis().titulos.iter().any(|s_| t.to_lowercase() == s_.to_lowercase()) // no idioma do Windows
}

// Os textos dessas confirmações no idioma do Windows, lidos do shell32/comdlg32: antes só reconhecia inglês e
// português, e no Windows em espanhol a caixa ficava a do Windows com a barra do Mac por cima (#441, #451).
fn texto_sis(dll: &str, id: u32) -> String {
    use comum::windows::Win32::System::LibraryLoader::*;
    let w: Vec<u16> = dll.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let m = GetModuleHandleW(PCWSTR(w.as_ptr())).or_else(|_| {
            LoadLibraryExW(PCWSTR(w.as_ptr()), None, LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE | LOAD_LIBRARY_SEARCH_SYSTEM32)
        });
        let Ok(m) = m else { return String::new() };
        let mut b = [0u16; 2048];
        let n = LoadStringW(HINSTANCE(m.0), id, PWSTR(b.as_mut_ptr()), b.len() as i32);
        if n > 0 { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() }
    }
}
fn comeco(s: &str) -> String {
    s.split(['%', '\n', '\r']).next().unwrap_or("").to_lowercase() // até o 1º %n
}
#[derive(Default)]
struct TextosSis {
    titulos: Vec<String>,
    apagar: Vec<String>,
    lixeira: Vec<String>,
    salvar: String,
    existe_antes: String, // "%1 already exists." → "" e " already exists"
    existe_depois: String,
}
fn sis() -> &'static TextosSis {
    static T: std::sync::OnceLock<TextosSis> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut r = TextosSis::default();
        for id in [16792, 16793, 16877, 16884, 16934, 16979] {
            let s = texto_sis("shell32.dll", id); // Delete File/Folder/Multiple Items/Shortcut/Item
            if !s.is_empty() {
                r.titulos.push(s);
            }
        }
        r.salvar = texto_sis("comdlg32.dll", 435); // Confirm Save As
        if !r.salvar.is_empty() {
            r.titulos.push(r.salvar.clone());
        }
        for id in [16724, 16725, 16731, 16800, 16855, 16977, 16983, 16984] {
            let s = comeco(&texto_sis("shell32.dll", id)); // "...permanently delete..."
            if s.chars().count() > 8 {
                r.apagar.push(s);
            }
        }
        for id in [16722, 16723, 16730, 16798] {
            let s = comeco(&texto_sis("shell32.dll", id)); // "...move ... to the Recycle Bin?"
            if s.chars().count() > 8 {
                r.lixeira.push(s);
            }
        }
        let e = texto_sis("comdlg32.dll", 257); // "%1 already exists.\nDo you want to replace it?"
        if let Some(a) = e.find("%1") {
            let resto = &e[a + 2..];
            let depois = resto.split(['\n', '\r']).next().unwrap_or("");
            r.existe_antes = e[..a].to_lowercase();
            r.existe_depois = depois.trim_end_matches(['.', ' ']).to_lowercase();
            if r.existe_depois.chars().count() < 4 {
                r.existe_depois.clear();
            }
        }
        r
    })
}
fn comeca_com(l: &str, v: &[String]) -> bool {
    v.iter().any(|p| l.starts_with(p.as_str()))
}
/// o alerta volta para a frente (a original escondida pegou o foco ao aparecer, depois do alerta)
fn traz_para_frente() {
    let st = g();
    unsafe {
        let fg = GetForegroundWindow();
        if fg == st.wnd {
            return;
        }
        let ft = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let att = ft != 0 && ft != me && AttachThreadInput(me, ft, true).as_bool();
        let _ = SetForegroundWindow(st.wnd);
        let _ = SetFocus(st.wnd);
        if att {
            let _ = AttachThreadInput(me, ft, false);
        }
    }
}
/// a caixa tem o texto de uma caixa de mensagem (o Static de id -1)?
fn tem_texto_de_mensagem(h: HWND) -> bool {
    children(h).into_iter().any(|c| unsafe { GetDlgCtrlID(c) } == 0xFFFF && class_of(c).eq_ignore_ascii_case("Static"))
}
fn recusa(h: HWND) {
    let st = g();
    desvela(h);
    if st.recusadas.len() > 64 {
        st.recusadas.remove(0);
    }
    st.recusadas.push(h.0 as isize);
}
fn nasceu(h: HWND, quando: f64) {
    let st = g();
    let k = h.0 as isize;
    if st.nascidos.iter().any(|x| x.0 == k) {
        return;
    }
    if st.nascidos.len() > 32 {
        st.nascidos.remove(0);
    }
    st.nascidos.push((k, quando));
}
/// dialogs.rs (o véu das janelas de arquivos) ia mostrar uma #32770 que não é de arquivos: se for uma caixa que o
/// alerta pega (ou já pegou), o véu passa para cá e ela continua invisível; o alerta tira o véu se não pegar
pub fn assume(h: HWND, had_layered: bool) -> bool {
    let st = g();
    let k = h.0 as isize;
    if shell::setting("alertas_mac", "1") == "0" || st.recusadas.contains(&k) {
        return false;
    }
    let pego = unsafe { !GetPropW(h, w!("ShellAlertaPego")).is_invalid() };
    if !pego && !st.lendo.iter().any(|x| x.0 == k) && !(is_delete_dialog(h) || e_task(h) || tem_texto_de_mensagem(h)) {
        return false;
    }
    unsafe {
        if GetPropW(h, w!("ShellAlertaVeu")).is_invalid() {
            let _ = SetPropW(h, w!("ShellAlertaVeu"), HANDLE((1 | if had_layered { 2 } else { 0 }) as *mut _));
        }
    }
    true
}
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, quando: u32) {
    if obj != OBJID_WINDOW.0 || h.0.is_null() {
        return;
    }
    let st = g();
    if ev == EVENT_SYSTEM_FOREGROUND {
        // a original (invisível, fora da tela) ganhou o foco ao aparecer depois do alerta: as teclas iriam para ela
        if h == st.target && IsWindowVisible(st.wnd).as_bool() {
            traz_para_frente();
        }
        return;
    }
    if (ev != EVENT_OBJECT_CREATE && ev != EVENT_OBJECT_SHOW) || GetAncestor(h, GA_ROOT) != h {
        return;
    }
    let cls = class_of(h);
    if cls != "#32770" && cls != "Shell_Dialog" {
        return;
    }
    let ligado = shell::setting("alertas_mac", "1") != "0";
    if ev == EVENT_OBJECT_CREATE {
        // nasce invisível até sabermos o que é (com o véu do dialogs.rs ligado, ele faz isso nas #32770 com barra)
        nasceu(h, anim::now() - comum::windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(quando) as f64);
        let barra = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        if ligado && (cls == "Shell_Dialog" || (barra && !crate::dialogs::veu_ativo())) {
            veu(h);
        }
        return;
    }
    if !GetPropW(h, w!("ShellAlertaPego")).is_invalid() {
        // pega pela DLL das janelas antes de aparecer: agora que ela apareceu (e talvez pegou o foco), o alerta volta
        if h == st.target {
            traz_para_frente();
        }
        return;
    }
    if st.lendo.iter().any(|x| x.0 == h.0 as isize) {
        return;
    }
    if is_delete_dialog(h) {
        // fora do evento: a UI Automation não pode rodar dentro dele
        veu(h);
        let _ = PostMessageW(st.wnd, WM_AL_CHECK, WPARAM(0), LPARAM(h.0 as isize));
    } else if !ligado {
        desvela(h);
    } else if cls == "Shell_Dialog" || e_task(h) {
        // lida pela UI Automation numa thread; aqui só sai da tela, invisível
        if !comecar_leitura(h) {
            recusa(h);
        }
    } else if !take_message(h, false) {
        // talvez uma caixa de mensagem: decidida aqui mesmo, sem outra volta pela fila de mensagens
        recusa(h);
    }
}
/// a DLL das janelas viu uma caixa terminar o WM_INITDIALOG, ainda invisível (wParam = a caixa, lParam = o
/// QueryPerformanceCounter de quando ela nasceu). 0: não é com o alerta (a DLL mostra a caixa); 1: o alerta tomou o
/// lugar dela; 2: o alerta vai ler (UI Automation) e devolve a caixa se não der
fn novo_da_dll(dlg: HWND, qpc: i64) -> isize {
    unsafe {
        if shell::setting("alertas_mac", "1") == "0" || !IsWindow(dlg).as_bool() {
            return 0;
        }
        let mut f = 0i64;
        let _ = comum::windows::Win32::System::Performance::QueryPerformanceFrequency(&mut f);
        nasceu(dlg, qpc as f64 * 1000.0 / f.max(1) as f64);
    }
    if is_delete_dialog(dlg) {
        let _ = unsafe { PostMessageW(g().wnd, WM_AL_CHECK, WPARAM(0), LPARAM(dlg.0 as isize)) };
        return 2;
    }
    if e_task(dlg) {
        return if comecar_leitura(dlg) { 2 } else { 0 };
    }
    if take_message(dlg, true) {
        1
    } else {
        g().recusadas.push(dlg.0 as isize);
        0
    }
}
fn msg_novo() -> u32 {
    static M: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let v = M.load(std::sync::atomic::Ordering::Relaxed);
    if v != 0 {
        return v;
    }
    let v = unsafe { RegisterWindowMessageW(w!("ShellAlertaNovo")) };
    M.store(v, std::sync::atomic::Ordering::Relaxed);
    v
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = g();
    if m != 0 && m == msg_novo() {
        return LRESULT(novo_da_dll(HWND(w_.0 as *mut _), l.0 as i64));
    }
    match m {
        // Alt+F4 com o alerta na frente: era o fechar do Windows, que destruía a janela do alerta e deixava a sombra e o
        // fundo vazios na tela, sem como sair (issue #576). Vale como Cancelar; a janela fica para o próximo alerta
        WM_SYSCOMMAND if (w_.0 & 0xFFF0) as u32 == SC_CLOSE => {
            if aberto() {
                esc();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if aberto() {
                esc();
            }
            LRESULT(0)
        }
        // Alt+letra: a tecla de acesso do botão original ("&Sim")
        WM_SYSKEYDOWN => {
            if let Some(&(_, alvo)) = st.atalhos.iter().find(|(k, _)| *k as usize == w_.0) {
                ativar(alvo);
                return LRESULT(0);
            }
            DefWindowProcW(h, m, w_, l)
        }
        WM_AL_CHECK => {
            let t = HWND(l.0 as *mut _);
            if IsWindow(t).as_bool() {
                if w_.0 == 2 {
                    comecar_leitura(t);
                } else if w_.0 == 1 {
                    take_message(t, false);
                } else {
                    take(t);
                }
            }
            LRESULT(0)
        }
        WM_AL_LIDO => {
            let b = Box::from_raw(l.0 as *mut Option<Lido>);
            lido(w_.0 as isize, *b);
            LRESULT(0)
        }
        WM_AL_FRAME => {
            ui::frame_ack(h, WM_AL_FRAME);
            if aberto() {
                st.montar_vidro = true;
                paint();
            }
            if !aberto() || abertura(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_AL_FRAME, false);
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            if aberto() {
                paint();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match w_.0 {
                2 => {
                    let _ = KillTimer(h, 2);
                    if IsWindow(st.tentando).as_bool() {
                        take(st.tentando);
                    }
                }
                5 => passa_contagem(),
                6 => {
                    // a leitura que não voltou em 3 s: a original volta para a tela
                    let agora = comum::windows::Win32::System::SystemInformation::GetTickCount();
                    let velhas: Vec<isize> = st.lendo.iter().filter(|x| agora.wrapping_sub(x.1) > 3000).map(|x| x.0).collect();
                    for d in velhas {
                        log!("alertas: a leitura da caixa não voltou; fica a do Windows");
                        st.lendo.retain(|x| x.0 != d);
                        devolve_tudo(HWND(d as *mut _));
                    }
                    if st.lendo.is_empty() {
                        let _ = KillTimer(h, 6);
                    }
                }
                3 => {
                    let _ = KillTimer(h, 3);
                    if IsWindow(st.pendente).as_bool() {
                        // não fechou com a resposta: devolve à tela para o usuário responder nela
                        log!("alertas: a confirmação original não respondeu; voltou para a tela");
                        let _ = SetWindowPos(st.pendente, HWND_TOP, st.pendente_pos.left, st.pendente_pos.top, 0, 0, SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
                        desvela(st.pendente);
                        devolve_dims(st.pendente);
                    }
                    st.pendente = HWND::default();
                }
                _ => {
                    if !st.target.0.is_null() && !IsWindow(st.target).as_bool() {
                        close();
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w_.0 as u16);
            if vk == VK_ESCAPE {
                esc();
            } else if vk == VK_RETURN {
                responder(1); // o botão padrão (o azul), como no Mac
            } else if vk == VK_SPACE {
                ativar(st.focus); // o que tem o foco (botão, opção, "Mostrar Detalhes")
            } else if [VK_PRIOR, VK_NEXT, VK_HOME, VK_END].contains(&vk) && info_rolavel() {
                // a mensagem que não coube (issue #629): uma página por vez, ou até o começo e o fim
                let pagina = (st.info_h - 16.0).max(16.0);
                rolar_info(if vk == VK_PRIOR {
                    -pagina
                } else if vk == VK_NEXT {
                    pagina
                } else if vk == VK_HOME {
                    -f32::MAX
                } else {
                    f32::MAX
                });
            } else if vk == VIRTUAL_KEY(b'C' as u16) && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                // Ctrl+C copia o alerta inteiro (título e mensagem), como na caixa de mensagem do Windows (issue #629)
                let t = if st.info.is_empty() { st.title.clone() } else { format!("{}\r\n\r\n{}", st.title, st.info) };
                let _ = comum::util::clipboard_set_text(h, &t);
            } else if [VK_TAB, VK_LEFT, VK_RIGHT, VK_DOWN, VK_UP].contains(&vk) {
                let volta = vk == VK_LEFT || vk == VK_UP || (vk == VK_TAB && GetKeyState(VK_SHIFT.0 as i32) < 0);
                mover_foco(if volta { -1 } else { 1 });
            } else if let Some(&(_, alvo)) = st.atalhos.iter().find(|(k, _)| *k == vk.0) {
                // a letra sozinha também vale, como na caixa de mensagem do Windows
                ativar(alvo);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            // issue #629: a roda rola a mensagem que não coube no alerta (3 linhas por dente, como o Windows)
            if info_rolavel() {
                let dentes = ((w_.0 >> 16) as u16 as i16) as f32 / WHEEL_DELTA as f32;
                rolar_info(-dentes * 48.0);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let k = sc();
            let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            let hit = acerto(x, y);
            if m == WM_LBUTTONDOWN {
                if hit < 0 {
                    // arrasta pelo fundo
                    let _ = ReleaseCapture();
                    SendMessageW(h, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                    return LRESULT(0);
                }
                st.press = hit;
                SetCapture(h);
            } else if m == WM_LBUTTONUP {
                let was = st.press;
                st.press = -1;
                let _ = ReleaseCapture();
                if was >= 0 && was == hit {
                    ativar(hit);
                    return LRESULT(0);
                }
            }
            if hit != st.hover || m != WM_MOUSEMOVE {
                st.hover = hit;
                paint();
            }
            LRESULT(0)
        }
        WM_MOVE => {
            if IsWindowVisible(st.back).as_bool() {
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let _ = SetWindowPos(st.back, h, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                if !st.shadow.0.is_null() && IsWindowVisible(st.shadow).as_bool() {
                    let m_ = (70.0 * sc()) as i32;
                    let _ = SetWindowPos(st.shadow, st.back, r.left - m_, r.top - m_, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                }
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
unsafe extern "system" fn volta_cb(h: HWND, _: LPARAM) -> BOOL {
    // caixas que um Shell encerrado à força deixou fora da tela voltam para onde estavam
    let (x, y) = (GetPropW(h, w!("ShellAlertaX")), GetPropW(h, w!("ShellAlertaY")));
    let mut r = RECT::default();
    if !x.is_invalid() && !y.is_invalid() && IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() && GetWindowRect(h, &mut r).is_ok() && r.left <= -30000 {
        let _ = SetWindowPos(h, HWND_TOP, x.0 as isize as i32 - 40000, y.0 as isize as i32 - 40000, 0, 0, SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
        log!("alertas: caixa deixada fora da tela por um Shell anterior voltou");
    }
    // e as que ele deixou invisíveis (alfa 0) esperando o alerta
    if IsWindowVisible(h).as_bool() {
        desvela(h);
    }
    TRUE
}
pub fn create(hi: HINSTANCE) -> bool {
    let st = g();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellAlerta"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellAlertaFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellAlerta"), w!("Alerta"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellAlertaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        let _ = EnumWindows(Some(volta_cb), LPARAM(0));
        st.glass = backdrop::attach(st.back);
        let corner: u32 = if st.glass { 1 } else { 2 };
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellAlertaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            ui::acrylic(st.back, if ui::dark() { 0xE020_1E1E } else { 0xE0F6_F6F6 });
        }
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        apps::ours().push(st.wnd);
        apps::ours().push(st.back);
        st.s.hwnd = st.wnd;
        st.uia = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        // programa ocupado: a UI Automation esperava até 20 s na thread do Shell; o vigia derruba em 10 s
        if let Some(u2) = st.uia.as_ref().and_then(|u| u.cast::<IUIAutomation2>().ok()) {
            let _ = u2.SetConnectionTimeout(500);
            let _ = u2.SetTransactionTimeout(1000);
        }
        // do nascer (o véu) ao aparecer (a decisão); e o foco, para o alerta não perder as teclas para a original
        st.hook = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
        st.hook_fg = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
        // a DLL das janelas pergunta de programas comuns mesmo com o Shell como administrador
        let _ = ChangeWindowMessageFilterEx(st.wnd, msg_novo(), MSGFLT_ALLOW, None);
        // a primeira vez desenhada já agora (fontes, superfície da GPU), escondida: o 1º alerta de verdade não espera
        st.title = " ".into();
        medir();
        paint();
        st.title.clear();
        LEITOR_JANELA.store(st.wnd.0 as isize, std::sync::atomic::Ordering::SeqCst);
        iniciar_leitor();
    }
    true
}
pub fn stop() {
    let st = g();
    unsafe {
        if !st.hook.is_invalid() {
            let _ = UnhookWinEvent(st.hook);
            st.hook = HWINEVENTHOOK::default();
        }
        if !st.hook_fg.is_invalid() {
            let _ = UnhookWinEvent(st.hook_fg);
            st.hook_fg = HWINEVENTHOOK::default();
        }
        if !st.target.0.is_null() && IsWindow(st.target).as_bool() {
            // devolve a janela original à tela
            let mut r = RECT::default();
            let _ = GetWindowRect(st.wnd, &mut r);
            let _ = SetWindowPos(st.target, HWND_TOP, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_ASYNCWINDOWPOS);
            desvela(st.target);
            devolve_dims(st.target);
        }
        for d in std::mem::take(&mut st.lendo) {
            devolve_tudo(HWND(d.0 as *mut _));
        }
    }
    *LEITOR.lock().unwrap() = None; // a thread da UI Automation sai
    st.uia = None;
}
/// modo foto: o alerta de Esvaziar Lixeira (ou, com `tres`, uma caixa de três botões) no meio da tela
pub fn foto(tela_w: f32, tela_h: f32, tres: bool) {
    foto_de(tela_w, tela_h, if tres { "tres" } else { "" });
}
/// --painel=alerta[:tres|desligar|conflito|falha]: o Desligar do Windows (desligar.rs) e o Substituir ou Ignorar
/// (progresso.rs) no alerta do Mac
pub fn foto_de(tela_w: f32, tela_h: f32, qual: &str) {
    let st = g();
    st.foto = true;
    st.on_yes = Some(Box::new(|| {}));
    let tres = qual == "tres";
    if qual == "desligar" {
        st.title = tr("Tem certeza de que deseja desligar o computador agora?");
        st.info = tr("Se você não fizer nada, o computador será desligado automaticamente em {n} segundos.").replace("{n}", "60");
        st.yes = tr("Desligar");
        st.no = tr("Cancelar");
        st.third = tr("Reiniciar");
        st.id_third = 7;
        set_icon("sym:pc");
    } else if qual == "reiniciar" {
        // dois botões com rótulo que pode não caber lado a lado (GitLab #20, polonês)
        st.title = tr("Tem certeza de que deseja reiniciar o computador agora?");
        st.info.clear();
        st.yes = tr("Reiniciar");
        st.no = tr("Cancelar");
        set_icon("sym:pc");
    } else if qual == "conflito" {
        st.title = format!("{}relatorio.pdf{}", tr("Já existe um item chamado “"), tr("” neste local."));
        st.info = tr("Deseja substituí-lo pelo que você está copiando?");
        st.yes = tr("Substituir");
        st.no = tr("Parar");
        st.third = tr("Ignorar");
        st.id_third = 7;
        set_icon("doc:relatorio.pdf");
    } else if qual == "falha" {
        // o "fechou inesperadamente" (falhas.rs): os mesmos textos e botões, com o ícone do Shell
        st.title = tr("{app} fechou inesperadamente.").replace("{app}", "WacOSShell");
        st.info = tr("Clique em Reabrir para abrir o aplicativo de novo. Clique em Relatar para ver os detalhes.");
        st.yes = tr("Reabrir");
        st.no = tr("Ignorar");
        st.third = tr("Relatar…");
        st.id_third = 7;
        set_icon(&std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default());
    } else if qual == "task" || qual == "opcoes" {
        // --painel=alerta:task: um TaskDialog com cinco botões, escolhas, caixa de seleção, detalhes e ajuda;
        // --painel=alerta:opcoes: uma caixa de mensagem com caixa de seleção e Ajuda
        st.title = "Instrução principal do teste".into();
        st.info = "Conteúdo do diálogo, explicando o que acontece.".into();
        st.info_base = st.info.clone();
        st.yes = "Descartar".into();
        st.no = tr("Cancelar");
        st.opcoes = vec![Opcao { texto: "Não mostrar de novo".into(), ..Default::default() }];
        st.ajuda = Some(Box::new(|| {}));
        if qual == "task" {
            st.third = "Salvar tudo".into();
            st.id_third = 7;
            st.mais = vec!["Revisar um por um".into(), "Outro botão".into()];
            st.opcoes.insert(0, Opcao { texto: "Opção A".into(), radio: true, marcado: true });
            st.opcoes.insert(1, Opcao { texto: "Opção B".into(), radio: true, marcado: false });
            st.detalhes = "Informação expandida, detalhes técnicos 0x80004005.".into();
        }
        set_icon("sym:pc");
    } else if tres {
        st.title = tr("Deseja salvar as alterações feitas no documento?");
        st.info = tr("Suas alterações serão perdidas se você não salvá-las.");
        st.yes = tr("Salvar");
        st.no = tr("Cancelar");
        st.third = tr("Não Salvar");
        st.id_third = 7;
        set_icon("sym:pc");
    } else {
        st.title = tr("Tem certeza de que deseja apagar permanentemente os itens da Lixeira?");
        st.info = tr("Você não pode desfazer esta ação.");
        st.yes = tr("Esvaziar Lixeira");
        st.no = tr("Cancelar");
        set_icon("");
    }
    medir();
    let k = ui::foto_scale();
    st.s.foto_pos = ((tela_w - aw()) / 2.0 * k, (tela_h / 3.0 - panel_h() / 2.0) * k);
    paint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn informar_configura_um_botao_antes_de_medir_e_encolhe_altura() {
        let mut st = S {
            hover: -1,
            press: -1,
            focus: 1,
            btn: [rf(0.0, 0.0, 0.0, 0.0); MAX_BTN],
            id_third: 7,
            third: "Extra".into(),
            mais: vec!["Mais".into()],
            ..Default::default()
        };
        preparar_confirm(&mut st, "OpenCode", "Version 1.0", "OK", Box::new(|| {}), true);
        assert!(st.single);
        assert_eq!(st.id_third, 0);
        assert!(st.third.is_empty());
        assert!(st.mais.is_empty());

        preparar_confirm(&mut st, "Restart", "", "Restart", Box::new(|| {}), false);
        assert!(!st.single);

        let h1 = tahoe_panel_h(18.0, 16.0, 0.0, 1.0);
        let h2 = tahoe_panel_h(18.0, 16.0, 0.0, 2.0);
        assert!(h1 < h2);
        assert!((h2 - h1 - (T_BTN + T_GAP)).abs() < 1e-4);
    }
}
