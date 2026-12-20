// Incluído no fim de controles.rs (include!): o resto dos controles do Windows no visual do Mac, por tema (Liquid Glass
// Tahoe/Golden Gate, Sequoia, Leopard/Aqua, System 1 de 1 bit), claro e escuro, na cor de destaque dos Ajustes.
// Valem nos diálogos (#32770) e também nas janelas comuns dos programas Win32 (style_app): lá o fundo, a fonte e a
// disposição continuam os do app; só o desenho de cada controle muda. O app continua dono das janelas: nada de lógica
// trocada, só a pintura (WM_PAINT/WM_NCPAINT subclassificados, NM_CUSTOMDRAW no pai, WM_CTLCOLOR*, SetWindowTheme).
// Controles desenhados pelo próprio app (owner-draw, custom draw dele) e os de outros frameworks ficam de fora.

use comum::windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use comum::windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use comum::windows::Win32::UI::Controls::{ImageList_GetIconSize, HIMAGELIST};

const BS_SPLITBUTTON_: u32 = 0xC;
const BS_DEFSPLITBUTTON_: u32 = 0xD;
const BS_COMMANDLINK_: u32 = 0xE;
const BS_DEFCOMMANDLINK_: u32 = 0xF;
const BM_GETIMAGE_: u32 = 0xF6;
const BCM_GETNOTE: u32 = 0x160A;
const BCM_GETNOTELENGTH: u32 = 0x160B;
const CBS_DROPDOWN_: u32 = 2;
const CB_GETCOMBOBOXINFO_: u32 = 0x164;
const CB_SHOWDROPDOWN_: u32 = 0x14F;
const CBEM_GETITEMW: u32 = 0x40D;
const LBS_MULTIPLESEL_: u32 = 0x8;
const LBS_OWNERDRAWFIXED_: u32 = 0x10;
const LBS_OWNERDRAWVARIABLE_: u32 = 0x20;
const LBS_USETABSTOPS_: u32 = 0x80;
const LBS_MULTICOLUMN_: u32 = 0x200;
const LBS_EXTENDEDSEL_: u32 = 0x800;
const LBS_NODATA_: u32 = 0x2000;
const LB_SELITEMRANGEEX_: u32 = 0x183;
const LB_SETSEL_: u32 = 0x185;
const LB_SETCURSEL_: u32 = 0x186;
const LB_GETSEL_: u32 = 0x187;
const LB_GETCURSEL_: u32 = 0x188;
const LB_GETTEXT_: u32 = 0x189;
const LB_GETTEXTLEN_: u32 = 0x18A;
const LB_GETCOUNT_: u32 = 0x18B;
const LB_SELECTSTRING_: u32 = 0x18C;
const LB_GETTOPINDEX_: u32 = 0x18E;
const LB_SETTOPINDEX_: u32 = 0x197;
const LB_GETITEMRECT_: u32 = 0x198;
const LB_SELITEMRANGE_: u32 = 0x19B;
const LB_SETCARETINDEX_: u32 = 0x19E;
const SBS_VERT_: u32 = 1;
const SBS_SIZEBOX_: u32 = 0x8;
const SBS_SIZEGRIP_: u32 = 0x10;
const SBM_SETPOS_: u32 = 0xE0;
const SBM_SETRANGE_: u32 = 0xE2;
const SBM_SETRANGEREDRAW_: u32 = 0xE6;
const SBM_ENABLE_ARROWS_: u32 = 0xE4;
const SBM_SETSCROLLINFO_: u32 = 0xE9;
const TBSTYLE_CUSTOMERASE_: u32 = 0x2000;
const SS_TYPEMASK_: u32 = 0x1F;
const SS_ETCHEDHORZ_: u32 = 0x10;
const SS_ETCHEDVERT_: u32 = 0x11;
const SS_ETCHEDFRAME_: u32 = 0x12;
const PBS_VERTICAL_: u32 = 4;
const PBS_MARQUEE_: u32 = 8;
const PBM_SETRANGE_: u32 = 0x401;
const PBM_SETPOS_: u32 = 0x402;
const PBM_DELTAPOS_: u32 = 0x403;
const PBM_STEPIT_: u32 = 0x405;
const PBM_SETRANGE32_: u32 = 0x406;
const PBM_GETRANGE_: u32 = 0x407;
const PBM_GETPOS_: u32 = 0x408;
const PBM_SETMARQUEE_: u32 = 0x40A;
const PBM_SETSTATE_: u32 = 0x410;
const PBM_GETSTATE_: u32 = 0x411;
const UDS_HORZ_: u32 = 0x40;
const HDM_GETITEMCOUNT: u32 = 0x1200;
const HDM_GETITEMRECT: u32 = 0x1207;
const HDM_GETITEMW: u32 = 0x120B;
const HDF_JUSTIFYMASK: i32 = 3;
const HDF_RIGHT: i32 = 1;
const HDF_CENTER: i32 = 2;
const HDF_SORTDOWN: i32 = 0x200;
const HDF_SORTUP: i32 = 0x400;
const HDF_OWNERDRAW: i32 = 0x8000;
const SB_GETPARTS_: u32 = 0x406;
const SB_GETRECT_: u32 = 0x40A;
const SB_GETTEXTLENGTHW_: u32 = 0x40C;
const SB_GETTEXTW_: u32 = 0x40D;
const SB_ISSIMPLE_: u32 = 0x40E;
const SB_GETICON_: u32 = 0x414;
const SBT_OWNERDRAW_: usize = 0x1000;
const SBT_NOBORDERS_: usize = 0x100;
const DTM_GETDATETIMEPICKERINFO: u32 = 0x100E;
const MCM_SETCOLOR: u32 = 0x100A;
const MCM_GETCOLOR: u32 = 0x100B;
const TTM_SETTIPBKCOLOR: u32 = 0x413;
const TTM_SETTIPTEXTCOLOR: u32 = 0x414;
const TTM_GETTIPBKCOLOR: u32 = 0x416;
const TTM_GETTIPTEXTCOLOR: u32 = 0x417;
const TTM_SETMARGIN: u32 = 0x41A;
const TTM_GETMARGIN: u32 = 0x41B;
const LVM_GETBKCOLOR: u32 = 0x1000;
const LVM_GETITEMRECT: u32 = 0x100E;
const LVM_GETITEMSTATE: u32 = 0x102C;
const LVM_SETEXTENDEDLISTVIEWSTYLE: u32 = 0x1036;
const LVM_GETEXTENDEDLISTVIEWSTYLE: u32 = 0x1037;
const LVS_EX_GRIDLINES: isize = 1;
const LVS_EX_FULLROWSELECT: isize = 0x20;
const LVS_TYPEMASK_: u32 = 3;
const LVS_REPORT_: u32 = 1;
const LVS_OWNERDRAWFIXED_: u32 = 0x400;
const TVM_GETITEMRECT: u32 = 0x1104;
const TVM_GETINDENT: u32 = 0x1106;
const TVM_GETIMAGELIST: u32 = 0x1108;
const TVM_GETBKCOLOR: u32 = 0x111F;
const TVM_GETITEMSTATE: u32 = 0x1127;
const TVM_GETTEXTCOLOR_: u32 = 0x1120;
const LVM_GETTEXTCOLOR: u32 = 0x1023;
const LVM_GETTEXTBKCOLOR: u32 = 0x1025;
const TVM_GETITEMW: u32 = 0x113E;
const TVS_HASBUTTONS_: u32 = 1;
const TVS_HASLINES_: u32 = 2;
const TVS_LINESATROOT_: u32 = 4;
const TVIS_EXPANDED_: usize = 0x20;
const CDDS_POSTPAINT: u32 = 2;
const CDDS_ITEMPOSTPAINT: u32 = 0x10002;
const CDRF_NOTIFYPOSTPAINT: isize = 0x10;
const CDIS_SELECTED: u32 = 1;
const CDIS_DISABLED: u32 = 4;
const CDIS_CHECKED: u32 = 8;
const CDIS_FOCUS: u32 = 0x10;
const CDIS_HOT: u32 = 0x40;
const TBCDRF_NOEDGES: isize = 0x10000;
const TBCDRF_NOOFFSET: isize = 0x40000;
const TBCDRF_NOETCHEDEFFECT: isize = 0x100000;
const TBCDRF_NOBACKGROUND: isize = 0x400000;
const TBCD_TICS: usize = 1;
const CLR_NONE_: u32 = 0xFFFF_FFFF;
const EN_SETFOCUS_: u32 = 0x100;
const EN_KILLFOCUS_: u32 = 0x200;
const TIMER_MARQUEE: usize = 0x4D50;
/// no refdata da lista suspensa: os itens são do app (owner-draw), só os cantos são nossos
const POP_DONO: usize = 0x200;
const PROP_ESTILO: PCWSTR = w!("MacCtlEstilo"); // bits de estilo tirados (linhas da árvore, grade da lista)
const PROP_MARQ: PCWSTR = w!("MacCtlMarq");
const PROP_UD: PCWSTR = w!("MacCtlUd");
const PROP_COMBO: PCWSTR = w!("MacCtlCombo"); // a lista suspensa lembra o menu dela

#[repr(C)]
struct CbeItem {
    mask: u32,
    item: isize,
    text: *mut u16,
    cch: i32,
    image: i32,
    sel_image: i32,
    overlay: i32,
    indent: i32,
    lparam: isize,
}
impl Default for CbeItem {
    fn default() -> Self {
        CbeItem { mask: 0, item: 0, text: std::ptr::null_mut(), cch: 0, image: 0, sel_image: 0, overlay: 0, indent: 0, lparam: 0 }
    }
}
#[repr(C)]
#[derive(Default)]
struct ComboInfo {
    cb: u32,
    item: RECT,
    button: RECT,
    state: u32,
    combo: HWND,
    edit: HWND,
    list: HWND,
}
#[repr(C)]
struct HdItem {
    mask: u32,
    cxy: i32,
    text: *mut u16,
    hbm: isize,
    cch: i32,
    fmt: i32,
    lparam: isize,
    image: i32,
    order: i32,
    typ: u32,
    filter: *mut core::ffi::c_void,
    state: u32,
}
#[repr(C)]
#[derive(Default)]
struct DtpInfo {
    cb: u32,
    check: RECT,
    check_state: u32,
    button: RECT,
    button_state: u32,
    edit: HWND,
    updown: HWND,
    dropdown: HWND,
}
#[repr(C)]
struct NmLvCustomDraw {
    nmcd: NmCustomDraw,
    clr_text: u32,
    clr_text_bk: u32,
    sub_item: i32,
}
#[repr(C)]
struct NmTvCustomDraw {
    nmcd: NmCustomDraw,
    clr_text: u32,
    clr_text_bk: u32,
    level: i32,
}
#[repr(C)]
struct TvItem {
    mask: u32,
    item: isize,
    state: u32,
    state_mask: u32,
    text: *mut u16,
    cch: i32,
    image: i32,
    sel_image: i32,
    children: i32,
    lparam: isize,
}

// ---- tema, destaque, modo de teste
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tema {
    Tahoe,
    Sequoia,
    Leopard,
    S1,
}
fn tema() -> Tema {
    let e = comum::semaforo::ler(false);
    if e.system1 {
        Tema::S1
    } else if e.leopard {
        Tema::Leopard
    } else if e.liquid {
        Tema::Tahoe
    } else {
        Tema::Sequoia
    }
}
fn tm_caixa_reta() -> bool {
    matches!(tema(), Tema::Leopard | Tema::S1)
}
/// a cor de destaque dos Ajustes (destaque=); azul/multicor: o azul do tema. Leopard: o azul do Aqua (ou o grafite);
/// System 1: preto
fn destaque(t: Tema, padrao: u32) -> u32 {
    let d = match *TESTE.get() {
        Some(x) => x.1,
        None => crate::mj::controles_destaque(),
    };
    match t {
        Tema::S1 => padrao,
        Tema::Leopard => {
            if d == rgb(0x8C, 0x8C, 0x8C) {
                d
            } else {
                padrao
            }
        }
        _ => {
            if d == u32::MAX {
                padrao
            } else {
                d
            }
        }
    }
}
/// WacOSControlesTeste: (escuro, destaque) fixos, sem ler o Windows nem os Ajustes
static TESTE: Global<Option<(bool, u32)>> = Global::new(None);

/// os controles do Mac valem agora (controles_mac, native_controls_apps e alto contraste)
fn ativo() -> bool {
    if alto_contraste() {
        return false;
    }
    TESTE.get().is_some() || crate::mj::controles_ligados()
}
/// alto contraste ligado: tudo volta ao desenho do Windows (relido no máximo a cada segundo)
pub fn alto_contraste() -> bool {
    thread_local! {
        static HC: std::cell::Cell<(u32, bool)> = const { std::cell::Cell::new((0, false)) };
    }
    let agora = unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() } | 1;
    let (at, v) = HC.with(|c| c.get());
    if at != 0 && agora.wrapping_sub(at) < 1000 {
        return v;
    }
    let mut hc = HIGHCONTRASTW { cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    let on = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some(&mut hc as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok() && hc.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0;
    HC.with(|c| c.set((agora, on)));
    on
}

/// entrada de teste (ferramentas\ControlesTeste): põe os controles do Mac em `h` com o tema pedido, sem o Shell.
/// tema: 0 desfaz; 1 Tahoe, 2 Sequoia, 3 Leopard, 4 System 1, 5 Golden Gate. destaque: COLORREF ou u32::MAX
#[no_mangle]
pub unsafe extern "system" fn WacOSControlesTeste(h: HWND, tema_: u32, escuro: BOOL, destaque_: u32) -> BOOL {
    crate::guarda(FALSE, || {
        if tema_ == 0 {
            unstyle(h);
            *TESTE.get() = None;
            return TRUE;
        }
        *TESTE.get() = Some((escuro.as_bool(), destaque_));
        let liquid = tema_ == 1 || tema_ == 5;
        comum::semaforo::forcar(comum::semaforo::Estado { grafite: false, aqua: tema_ == 5, liquid, leopard: tema_ == 3, system1: tema_ == 4 });
        if is_dialog(h) {
            style(h);
        } else {
            style_app(h);
        }
        let _ = RedrawWindow(h, None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME | RDW_UPDATENOW);
        TRUE
    })
}

// ---- onde vale
/// janela de cima de um programa Win32 de verdade: as de outros frameworks (WPF, WinUI, Qt, Chromium, Electron, Gecko,
/// Java, WinForms, jogos) desenham os próprios controles
pub fn janela_comum_ok(h: HWND) -> bool {
    let c = class_of(h);
    const FORA: [&str; 17] = [
        "HwndWrapper",
        "WinUIDesktopWin32WindowClass",
        "Chrome_WidgetWin",
        "Qt",
        "Mozilla",
        "SunAwt",
        "GLFW",
        "SDL_app",
        "UnityWndClass",
        "UnrealWindow",
        "ApplicationFrameWindow",
        "Windows.UI.Core",
        "WindowsForms",
        "OpusApp",
        "XLMAIN",
        "PPTFrameClass",
        "rctrl_renwnd32",
    ];
    !FORA.iter().any(|f| c.starts_with(f))
}
/// dentro de uma parte da janela feita com outro desenho (DirectUI do Explorer, faixa do Office, barra de endereço)
fn dentro_de_framework(h: HWND) -> bool {
    let mut p = h;
    for _ in 0..24 {
        p = parent(p);
        if p.0.is_null() {
            return false;
        }
        let c = class_of(p);
        if matches!(
            c.as_str(),
            "DirectUIHWND" | "DUIViewWndClassName" | "CtrlNotifySink" | "Address Band Root" | "Breadcrumb Parent" | "ShellTabWindowClass" | "SHELLDLL_DefView" | "NetUIHWND" | "MsoCommandBar" | "WorkerW"
        ) || c.starts_with("WindowsForms")
            || c.starts_with("HwndWrapper")
        {
            return true;
        }
        if unsafe { GetWindowLongW(p, GWL_STYLE) as u32 } & WS_CHILD.0 == 0 {
            return false;
        }
    }
    false
}
/// o pai de `h` é um diálogo nosso (fundo do Mac); senão o fundo é o do app
fn our_dialog(p: HWND) -> bool {
    if p.0.is_null() {
        return false;
    }
    let mut refd = 0usize;
    unsafe { GetWindowSubclass(p, Some(ctl_proc), SUB_ID, Some(&mut refd)).as_bool() && refd & !SEM_FONTE == T_DIALOG }
}
fn tipo(h: HWND) -> usize {
    let mut refd = 0usize;
    if unsafe { GetWindowSubclass(h, Some(ctl_proc), SUB_ID, Some(&mut refd)).as_bool() } {
        refd & 0xFF
    } else {
        usize::MAX
    }
}
/// o pai de uma lista, árvore, régua ou barra de ferramentas numa janela comum recebe o NM_CUSTOMDRAW: subclassificado
/// só para isso (T_PARENT)
fn garantir_pai(h: HWND) {
    let p = parent(h);
    if !p.0.is_null() && !is_ours(p) {
        sub(p, T_PARENT | SEM_FONTE);
    }
}

// ---- cores do fundo de uma janela comum
fn cor_do_pincel(br: HBRUSH, dc: HDC) -> Option<u32> {
    if br.0.is_null() {
        return None;
    }
    unsafe {
        if br.0 == GetStockObject(DC_BRUSH).0 {
            return Some(GetDCBrushColor(dc).0);
        }
        let mut lb = LOGBRUSH::default();
        let n = GetObjectW(HGDIOBJ(br.0), std::mem::size_of::<LOGBRUSH>() as i32, Some(&mut lb as *mut _ as *mut _));
        (n != 0 && lb.lbStyle == BS_SOLID).then_some(lb.lbColor.0)
    }
}
/// a cor que o pai pinta embaixo do controle: a resposta dele ao WM_CTLCOLORSTATIC (como o próprio controle pede),
/// senão o pincel da classe, senão a cor de botão do Windows
fn fundo_alheio(ctl: HWND) -> u32 {
    fundo_por(ctl, WM_CTLCOLORSTATIC)
}
fn fundo_por(ctl: HWND, msg: u32) -> u32 {
    thread_local! {
        static DENTRO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    // a pergunta volta para cá (um pai que repassa o WM_CTLCOLOR* para outro controle nosso): para na segunda vez
    if DENTRO.with(|d| d.replace(true)) {
        return unsafe { GetSysColor(if msg == WM_CTLCOLORSTATIC { COLOR_BTNFACE } else { COLOR_WINDOW }) };
    }
    let r = fundo_por_(ctl, msg);
    DENTRO.with(|d| d.set(false));
    r
}
fn fundo_por_(ctl: HWND, msg: u32) -> u32 {
    unsafe {
        let p = parent(ctl);
        if p.0.is_null() {
            return GetSysColor(COLOR_BTNFACE);
        }
        let dc = GetDC(ctl);
        if !dc.0.is_null() {
            let br = HBRUSH(SendMessageW(p, msg, WPARAM(dc.0 as usize), LPARAM(ctl.0 as isize)).0 as *mut _);
            let c = cor_do_pincel(br, dc);
            ReleaseDC(ctl, dc);
            if let Some(c) = c {
                return c;
            }
        }
        if msg != WM_CTLCOLORSTATIC {
            return GetSysColor(COLOR_WINDOW);
        }
        let cb = comum::util::get_clp(p, GET_CLASS_LONG_INDEX(-10)); // GCLP_HBRBACKGROUND
        if cb != 0 && cb <= 31 {
            return GetSysColor(SYS_COLOR_INDEX(cb as i32 - 1));
        }
        if cb != 0 {
            let dc = GetDC(ctl);
            let c = cor_do_pincel(HBRUSH(cb as *mut _), dc);
            ReleaseDC(ctl, dc);
            if let Some(c) = c {
                return c;
            }
        }
        GetSysColor(COLOR_BTNFACE)
    }
}
fn luz(c: u32) -> f32 {
    (0.299 * get_r(c) as f32 + 0.587 * get_g(c) as f32 + 0.114 * get_b(c) as f32) / 255.0
}
/// pinta `f` no modo do controle: nos nossos diálogos o do Windows; numa janela comum o do fundo do app (um app claro
/// no Windows escuro continua com controles claros)
fn com_modo<R>(h: HWND, f: impl FnOnce() -> R) -> R {
    let d = if our_dialog(parent(h)) || our_dialog(h) || no_dialogo(h) { None } else { Some(luz(fundo_alheio(h)) < 0.45) };
    let old = DK_AGORA.with(|c| c.replace(d));
    let r = f();
    DK_AGORA.with(|c| c.set(old));
    r
}
/// cor de dentro de um campo ou lista
fn campo_cor(h: HWND) -> u32 {
    let cls = class_of(h);
    if cls.starts_with("RichEdit") || cls.starts_with("RICHEDIT") || cls == "msctls_hotkey32" {
        return unsafe { GetSysColor(COLOR_WINDOW) };
    }
    if cls == WC_LISTVIEW || cls == WC_TREEVIEW {
        let c = send(h, if cls == WC_LISTVIEW { LVM_GETBKCOLOR } else { TVM_GETBKCOLOR }, 0, 0) as u32;
        return if c == CLR_NONE_ || c == CLR_DEFAULT { unsafe { GetSysColor(COLOR_WINDOW) } } else { c };
    }
    if our_dialog(parent(h)) {
        return colors().field;
    }
    if cls == "ComboLBox" {
        let cb = HWND(unsafe { GetPropW(h, PROP_COMBO) }.0);
        if !cb.0.is_null() && our_dialog(parent(cb)) {
            return colors().field;
        }
        return colors().field;
    }
    fundo_por(h, if cls == "ListBox" { WM_CTLCOLORLISTBOX } else { WM_CTLCOLOREDIT })
}

// ---- botões: System 1, Leopard, botão dividido, link de comando
fn marca_classica(cv: &Canvas, bx: RectF, radio: bool, checked: usize, a: f32, s: f32) {
    let p = colors();
    let b = bx.right - bx.left;
    let cy = (bx.top + bx.bottom) / 2.0;
    let cx = (bx.left + bx.right) / 2.0;
    if tema() == Tema::S1 {
        // System 1: quadrado ou círculo preto de 1 px; marcado: X (caixa) ou ponto (rádio)
        let preto = col(0.0, 0.0, 0.0, a);
        if radio {
            cv.set(col(1.0, 1.0, 1.0, a));
            cv.ellipse(cx, cy, b / 2.0);
            cv.set(preto);
            unsafe { cv.rt().DrawEllipse(&ell(pt(cx, cy), b / 2.0 - 0.5, b / 2.0 - 0.5), cv.br(), 1.0, None) };
            if checked != 0 {
                cv.ellipse(cx, cy, b * 0.24);
            }
        } else {
            cv.fill(bx, 0.0, col(1.0, 1.0, 1.0, a));
            cv.stroke(rf(bx.left + 0.5, bx.top + 0.5, bx.right - 0.5, bx.bottom - 0.5), 0.0, preto, 1.0);
            cv.set(preto);
            if checked == BST_INDETERMINATE_ {
                cv.line((bx.left + 3.0 * s, cy), (bx.right - 3.0 * s, cy), 1.0 * s);
            } else if checked != 0 {
                cv.line((bx.left + 1.0, bx.top + 1.0), (bx.right - 1.0, bx.bottom - 1.0), 1.0);
                cv.line((bx.right - 1.0, bx.top + 1.0), (bx.left + 1.0, bx.bottom - 1.0), 1.0);
            }
        }
        return;
    }
    // Leopard: gel do Aqua (azul marcado, perolado vazio), marca preta
    let marcado = checked != 0;
    let stops = if marcado {
        [(0.0, col(0.66, 0.80, 0.98, a)), (0.5, col(0.38, 0.60, 0.93, a)), (0.5, col(0.24, 0.47, 0.87, a)), (1.0, col(0.58, 0.82, 1.0, a))]
    } else {
        [(0.0, col(1.0, 1.0, 1.0, a)), (0.5, col(0.95, 0.95, 0.95, a)), (0.5, col(0.88, 0.88, 0.88, a)), (1.0, col(0.98, 0.98, 0.98, a))]
    };
    let rad = if radio { b / 2.0 } else { 3.0 * s };
    unsafe {
        if let Some(lb) = linear(cv.rt(), &stops, pt(0.0, bx.top), pt(0.0, bx.bottom)) {
            cv.rt().FillRoundedRectangle(&rr(bx, rad, rad), &lb);
        }
    }
    cv.stroke(rf(bx.left + 0.5, bx.top + 0.5, bx.right - 0.5, bx.bottom - 0.5), rad, if marcado { col(0.12, 0.27, 0.58, 0.9 * a) } else { col(0.0, 0.0, 0.0, 0.42 * a) }, 1.0);
    if marcado {
        cv.set(col(0.0, 0.0, 0.0, 0.85 * a));
        if radio {
            cv.ellipse(cx, cy, b * 0.18);
        } else if checked == BST_INDETERMINATE_ {
            cv.line((bx.left + b * 0.28, cy), (bx.right - b * 0.28, cy), 1.8 * s);
        } else {
            check_path(cv, [(bx.left + b * 0.24, cy + b * 0.02), (bx.left + b * 0.43, cy + b * 0.22), (bx.left + b * 0.77, cy - b * 0.24)], 1.9 * s);
        }
    }
    let _ = p;
}

/// a setinha ⌄ do botão dividido, com a divisória
fn seta_dividido(cv: &Canvas, r: RectF, cor: Cor, linha: Cor, s: f32) {
    let x = r.right - 18.0 * s;
    cv.set(linha);
    cv.line((x, r.top + 4.0 * s), (x, r.bottom - 4.0 * s), 1.0);
    cv.set(cor);
    let (mx, cy, w_) = (r.right - 9.0 * s, (r.top + r.bottom) / 2.0, 3.5 * s);
    cv.polyline(&[pt(mx - w_, cy - w_ * 0.45), pt(mx, cy + w_ * 0.55), pt(mx + w_, cy - w_ * 0.45)], 1.4 * s);
}

fn paint_button_s1(cv: &Canvas, rc: RECT, def: bool, invert: bool, focus: bool, split: bool, a: f32, s: f32, fs: f32, text: &str, multi: bool) {
    // System 1: retângulo de cantos bem redondos com contorno preto; o padrão leva o anel grosso por fora; apertado:
    // invertido (fundo preto, texto branco)
    let (l, t, r_, b_) = (rc.left as f32, rc.top as f32, rc.right as f32, rc.bottom as f32);
    let m = if def { 4.0 * s } else { 1.0 * s };
    let r = rf(l + m, t + m, r_ - m, b_ - m);
    let rad = ((r.bottom - r.top) / 2.0).min(8.0 * s);
    let preto = col(0.0, 0.0, 0.0, a);
    let branco = col(1.0, 1.0, 1.0, a);
    if def {
        cv.stroke(rf(l + 1.5 * s, t + 1.5 * s, r_ - 1.5 * s, b_ - 1.5 * s), rad + 3.0 * s, preto, 3.0 * s);
    }
    cv.fill(r, rad, if invert { preto } else { branco });
    cv.stroke(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), rad, preto, 1.0);
    if focus && !def {
        cv.stroke(rf(r.left + 2.0 * s, r.top + 2.0 * s, r.right - 2.0 * s, r.bottom - 2.0 * s), (rad - 2.0 * s).max(0.0), col(0.0, 0.0, 0.0, 0.5 * a), 1.0);
    }
    let tc = if invert { branco } else { preto };
    let tr = if split { rf(r.left + 6.0 * s, r.top, r.right - 22.0 * s, r.bottom) } else { rf(r.left + 6.0 * s, r.top, r.right - 6.0 * s, r.bottom) };
    cv.text(text, tr, fs, tc, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_FONT_WEIGHT_NORMAL, multi);
    if split {
        seta_dividido(cv, r, tc, tc, s);
    }
}

/// link de comando (Vista+): uma linha do Mac com a seta › no destaque, o título e a nota embaixo
fn paint_command_link(cv: &Canvas, h: HWND, rc: RECT, def: bool, pressed: bool, focus: bool, a: f32, text: &str) {
    let p = colors();
    let (s, fs) = (scale(h), font_px(h));
    let dk = dark();
    let r = rf(rc.left as f32 + 1.0 * s, rc.top as f32 + 1.0 * s, rc.right as f32 - 1.0 * s, rc.bottom as f32 - 1.0 * s);
    let rad = if tema() == Tema::S1 { 2.0 * s } else { 7.0 * s };
    if pressed {
        cv.fill(r, rad, if tema() == Tema::S1 { col(0.0, 0.0, 0.0, 0.15) } else if dk { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.07) });
    }
    if def || focus {
        cv.stroke(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), rad, c(p.accent, if focus { 0.7 } else { 0.35 }), if focus { 2.0 * s } else { 1.0 });
    }
    // nota (BCM_GETNOTE)
    let mut nota = String::new();
    let n = send(h, BCM_GETNOTELENGTH, 0, 0);
    if n > 0 && n < 1024 {
        let mut b = vec![0u16; n as usize + 1];
        let mut cap = b.len() as u32;
        if send(h, BCM_GETNOTE, &mut cap as *mut u32 as usize, b.as_mut_ptr() as isize) != 0 {
            let k = b.iter().position(|&x| x == 0).unwrap_or(0);
            nota = String::from_utf16_lossy(&b[..k]);
        }
    }
    let seta = c(p.accent, a);
    let (ax, ay) = (r.left + 14.0 * s, r.top + 6.0 * s + fs * 0.6);
    cv.set(seta);
    cv.polyline(&[pt(ax - 3.0 * s, ay - 5.0 * s), pt(ax + 2.0 * s, ay), pt(ax - 3.0 * s, ay + 5.0 * s)], 1.8 * s);
    let tx = r.left + 26.0 * s;
    let th = fs * 1.5;
    cv.text(text, rf(tx, r.top + 4.0 * s, r.right - 8.0 * s, r.top + 4.0 * s + th), fs * 1.05, c(p.text, a), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_FONT_WEIGHT_SEMI_BOLD, false);
    if !nota.is_empty() {
        cv.text(&nota, rf(tx, r.top + 4.0 * s + th, r.right - 8.0 * s, r.bottom - 4.0 * s), fs * 0.92, c(p.text2, a), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_FONT_WEIGHT_NORMAL, true);
    }
}

/// botão com imagem posta pelo app (BM_SETIMAGE): o desenho é dele
fn botao_com_imagem(h: HWND) -> bool {
    send(h, BM_GETIMAGE_, 0, 0) != 0 || send(h, BM_GETIMAGE_, 1, 0) != 0
}

/// grupo numa janela comum: contorno arredondado e título, sem tocar no miolo (desenho direto no DC)
fn paint_group_alheio(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let p = colors();
    let (s, fs) = (scale(h), font_px(h));
    let under = under_of(h);
    let dk = dark();
    let t = clean_text(h);
    let tw = if t.is_empty() { 0.0 } else { text_width(&t, fs * 0.92, DWRITE_FONT_WEIGHT_SEMI_BOLD, false).unwrap_or(0.0) };
    let alto = (fs * 1.35).ceil();
    let top = (rc.top as f32 + alto / 2.0).round();
    {
        let cv = Canvas::direto(dc, rc);
        if cv.ok() {
            let bx = rf(rc.left as f32 + 0.5, top + 0.5, rc.right as f32 - 0.5, rc.bottom as f32 - 0.5);
            let cor = if tema() == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else if dk { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.14) };
            cv.stroke(bx, if tm_caixa_reta() { 0.0 } else { 7.0 * s }, cor, 1.0);
        }
    }
    if !t.is_empty() {
        // o título "corta" a linha de cima, como os títulos de seção
        let faixa = RECT { left: rc.left + (6.0 * s) as i32, top: rc.top, right: (rc.left as f32 + 12.0 * s + tw + 2.0).min(rc.right as f32) as i32, bottom: rc.top + alto as i32 };
        let cv = Canvas::new(dc, faixa);
        if cv.ok() {
            cv.fill(rfr(faixa), 0.0, c1(under));
            cv.text(&t, rf(faixa.left as f32 + 3.0 * s, faixa.top as f32, faixa.right as f32 + 20.0 * s, faixa.bottom as f32), fs * 0.92, c1(p.text2), DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_FONT_WEIGHT_SEMI_BOLD, false);
        }
    }
}

// ---- Mac: OK à direita do Cancelar
/// Windows põe OK, Cancelar; o Mac, Cancelar, OK (o padrão na ponta). Troca os dois quando estão lado a lado na mesma
/// linha, do mesmo tamanho; a ordem do Tab continua a do app. Desfeito no unstyle
fn ordem_do_mac(dlg: HWND) {
    let (Some(ok), Some(ca)) = (dlg_item(dlg, 1), dlg_item(dlg, 2)) else { return };
    if !visible(ok) || !visible(ca) || class_of(ok) != "Button" || class_of(ca) != "Button" {
        return;
    }
    let (ro, rc) = (map_rect(win_rect(ok), dlg), map_rect(win_rect(ca), dlg));
    let (wo, wc) = (ro.right - ro.left, rc.right - rc.left);
    if (ro.top - rc.top).abs() > 2 || (ro.bottom - ro.top) != (rc.bottom - rc.top) || ro.left >= rc.left || (wo - wc).abs() > 2 {
        return;
    }
    // nada entre os dois
    for b in child_windows(dlg) {
        if b == ok || b == ca || !visible(b) {
            continue;
        }
        let r = map_rect(win_rect(b), dlg);
        if r.left >= ro.right && r.right <= rc.left && r.bottom > ro.top && r.top < ro.bottom {
            return;
        }
    }
    let pack = |r: RECT| HANDLE(((r.left as u16 as usize) | ((r.top as u16 as usize) << 16)) as *mut _);
    unsafe {
        let _ = SetPropW(ok, w!("MacCtlPos"), pack(ro));
        let _ = SetPropW(ca, w!("MacCtlPos"), pack(rc));
        let _ = SetPropW(dlg, w!("MacCtlTrocou"), HANDLE(1 as *mut _));
        let _ = SetWindowPos(ok, None, rc.right - wo, rc.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = SetWindowPos(ca, None, ro.left, ro.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}
fn desfazer_ordem(dlg: HWND) {
    unsafe {
        if RemovePropW(dlg, w!("MacCtlTrocou")).map_or(true, |x| x.0.is_null()) {
            return;
        }
        for id in [1, 2] {
            if let Some(b) = dlg_item(dlg, id) {
                if let Ok(v) = RemovePropW(b, w!("MacCtlPos")) {
                    let v = v.0 as usize;
                    let (x, y) = ((v & 0xFFFF) as u16 as i16 as i32, ((v >> 16) & 0xFFFF) as u16 as i16 as i32);
                    let _ = SetWindowPos(b, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
            }
        }
    }
}

// ---- preparar / desfazer por tipo
fn preparar(h: HWND, t: usize) {
    unsafe {
        match t {
            T_LIST if class_of(h) == WC_LISTVIEW => {
                // sem a grade (o Mac não tem): lembrada para desfazer
                let ex = send(h, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0);
                if ex & LVS_EX_GRIDLINES != 0 {
                    let _ = SetPropW(h, PROP_ESTILO, HANDLE(LVS_EX_GRIDLINES as *mut _));
                    send(h, LVM_SETEXTENDEDLISTVIEWSTYLE, LVS_EX_GRIDLINES as usize, 0);
                }
            }
            T_TREE => {
                // sem as linhas pontilhadas (o Mac só tem os triângulos)
                let st = wstyle(h);
                if st & TVS_HASLINES_ != 0 {
                    let _ = SetPropW(h, PROP_ESTILO, HANDLE(TVS_HASLINES_ as usize as *mut _));
                    SetWindowLongW(h, GWL_STYLE, (st & !TVS_HASLINES_) as i32);
                }
            }
            T_MONTHCAL => {
                // o calendário só aceita cores sem o tema visual: as originais ficam guardadas
                let mut v = [0u32; 6];
                for (i, x) in v.iter_mut().enumerate() {
                    *x = send(h, MCM_GETCOLOR, i, 0) as u32;
                }
                CORES_GUARDADAS.with(|m| m.borrow_mut().insert(h.0 as isize, v.to_vec()));
                let _ = SetWindowTheme(h, w!(""), w!(""));
                cores_calendario(h);
            }
            T_TRACK => {
                // com o tema visual a régua não manda o NM_CUSTOMDRAW de cada parte (trilho, bolinha): sem ele, manda
                let _ = SetWindowTheme(h, w!(""), w!(""));
            }
            T_PROGRESS => {
                if wstyle(h) & PBS_MARQUEE_ != 0 {
                    let _ = SetPropW(h, PROP_MARQ, HANDLE(1 as *mut _));
                    SetTimer(h, TIMER_MARQUEE, 40, None);
                }
            }
            _ => {}
        }
    }
}
fn cores_calendario(h: HWND) {
    let p = colors();
    let dk = dark();
    let v = [p.field, p.text, p.accent, rgb(255, 255, 255), p.field, if dk { rgb(110, 110, 112) } else { rgb(170, 170, 172) }];
    for (i, x) in v.iter().enumerate() {
        send(h, MCM_SETCOLOR, i, *x as isize);
    }
}
fn desfazer(h: HWND, t: usize) {
    unsafe {
        let est = RemovePropW(h, PROP_ESTILO).map(|x| x.0 as usize).unwrap_or(0);
        match t {
            T_LIST => {
                if est != 0 {
                    send(h, LVM_SETEXTENDEDLISTVIEWSTYLE, est, est as isize);
                }
            }
            T_TREE => {
                if est != 0 {
                    SetWindowLongW(h, GWL_STYLE, (wstyle(h) | est as u32) as i32);
                }
            }
            T_MONTHCAL => {
                if let Some(v) = CORES_GUARDADAS.with(|m| m.borrow_mut().remove(&(h.0 as isize))) {
                    for (i, x) in v.iter().enumerate() {
                        send(h, MCM_SETCOLOR, i, *x as isize);
                    }
                }
                let _ = SetWindowTheme(h, PCWSTR::null(), PCWSTR::null());
            }
            T_TRACK => {
                let _ = SetWindowTheme(h, PCWSTR::null(), PCWSTR::null());
            }
            T_PROGRESS => {
                let _ = KillTimer(h, TIMER_MARQUEE);
                let _ = RemovePropW(h, PROP_MARQ);
            }
            T_UPDOWN => {
                let _ = RemovePropW(h, PROP_UD);
            }
            T_POPLIST => {
                let _ = RemovePropW(h, PROP_COMBO);
                let c: u32 = 0; // DWMWCP_DEFAULT
                let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &c as *const _ as *const _, 4);
            }
            T_TOOLTIP => {
                if let Some(v) = CORES_GUARDADAS.with(|m| m.borrow_mut().remove(&(h.0 as isize))) {
                    send(h, TTM_SETTIPBKCOLOR, v[0] as usize, 0);
                    send(h, TTM_SETTIPTEXTCOLOR, v[1] as usize, 0);
                    let mut mr = RECT { left: v[2] as i32, top: v[3] as i32, right: v[4] as i32, bottom: v[5] as i32 };
                    send(h, TTM_SETMARGIN, 0, &mut mr as *mut _ as isize);
                }
                let _ = SetWindowTheme(h, PCWSTR::null(), PCWSTR::null());
                let c: u32 = 0;
                let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &c as *const _ as *const _, 4);
                let _ = RemovePropW(h, w!("MacCtlModo"));
            }
            _ => {}
        }
    }
}
thread_local! {
    static CORES_GUARDADAS: std::cell::RefCell<HashMap<isize, Vec<u32>>> = std::cell::RefCell::new(HashMap::new());
    static ROLAGEM: std::cell::RefCell<HashMap<isize, [i32; 8]>> = std::cell::RefCell::new(HashMap::new());
    /// listas/árvores/réguas cujo NM_CUSTOMDRAW desta pintura é nosso (o app não desenhou ele mesmo)
    static DESENHO_NOSSO: std::cell::RefCell<HashMap<isize, bool>> = std::cell::RefCell::new(HashMap::new());
}
/// a janela morreu: some das tabelas
fn esquecer(h: HWND) {
    let k = h.0 as isize;
    ROLAGEM.with(|m| m.borrow_mut().remove(&k));
    DESENHO_NOSSO.with(|m| m.borrow_mut().remove(&k));
    CORES_GUARDADAS.with(|m| m.borrow_mut().remove(&k));
}

// ---- dicas (tooltips_class32): fundo e texto do Mac, cantos arredondados
pub fn tooltip(h: HWND, quer: bool) {
    let nosso = tipo(h) == T_TOOLTIP;
    unsafe {
        if !quer {
            if nosso {
                undo_one(h);
            }
            return;
        }
        if init().is_none() {
            return;
        }
        let modo = 1 + dark() as usize + 2 * (tema() as usize);
        if nosso && GetPropW(h, w!("MacCtlModo")).0 as usize == modo {
            return;
        }
        if !nosso {
            let mut mr = RECT::default();
            send(h, TTM_GETMARGIN, 0, &mut mr as *mut _ as isize);
            let v = vec![send(h, TTM_GETTIPBKCOLOR, 0, 0) as u32, send(h, TTM_GETTIPTEXTCOLOR, 0, 0) as u32, mr.left as u32, mr.top as u32, mr.right as u32, mr.bottom as u32];
            CORES_GUARDADAS.with(|m| m.borrow_mut().insert(h.0 as isize, v));
            if !SetWindowSubclass(h, Some(ctl_proc), SUB_ID, T_TOOLTIP | SEM_FONTE).as_bool() {
                return;
            }
            let _ = SetWindowTheme(h, w!(""), w!(""));
            let s = scale(h);
            let m = (3.0 * s) as i32;
            let mut mr = RECT { left: m + 1, top: m - 1, right: m + 1, bottom: m - 1 };
            send(h, TTM_SETMARGIN, 0, &mut mr as *mut _ as isize);
            let c: u32 = 3; // DWMWCP_ROUNDSMALL
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &c as *const _ as *const _, 4);
        }
        let _ = SetPropW(h, w!("MacCtlModo"), HANDLE(modo as *mut _));
        let (bk, tx) = match tema() {
            Tema::S1 => (rgb(255, 255, 255), rgb(0, 0, 0)),
            Tema::Leopard => (rgb(255, 255, 199), rgb(0, 0, 0)), // a amarelinha do 10.5
            _ if dark() => (rgb(44, 44, 46), rgb(235, 235, 237)),
            _ => (rgb(246, 246, 246), rgb(30, 30, 30)),
        };
        send(h, TTM_SETTIPBKCOLOR, bk as usize, 0);
        send(h, TTM_SETTIPTEXTCOLOR, tx as usize, 0);
    }
}

// ---- notificações de desenho (NM_CUSTOMDRAW) que chegam ao pai
unsafe fn notificacao(h: HWND, l: LPARAM) -> Option<isize> {
    let nm = &*(l.0 as *const Nmhdr);
    if nm.code != NM_CUSTOMDRAW_ || nm.from.0.is_null() {
        return None;
    }
    let from = nm.from;
    let t = tipo(from);
    if !matches!(t, T_TRACK | T_LIST | T_TREE | T_TOOLBAR) {
        return None;
    }
    let cd = &mut *(l.0 as *mut NmCustomDraw);
    let k = from.0 as isize;
    if cd.stage == CDDS_PREPAINT {
        // o app desenha ele mesmo (custom draw dele): fica o dele nesta pintura. Num diálogo a resposta do app vem do
        // DWLP_MSGRESULT: zerado antes, senão sobrava a nossa resposta da notificação anterior
        if tipo(h) == T_DIALOG {
            comum::util::set_wlp(h, WINDOW_LONG_PTR_INDEX(0), 0);
        }
        let r = DefSubclassProc(h, WM_NOTIFY, WPARAM(nm.id), l).0;
        let nosso = r == 0;
        DESENHO_NOSSO.with(|m| m.borrow_mut().insert(k, nosso));
        if !nosso {
            return Some(r);
        }
        if t == T_TRACK {
            // a régua inteira é nossa (fundo, trilho, marcas e a bolinha do tamanho do Mac, maior que a do Windows)
            let dc = cd.hdc;
            com_modo(from, || regua(from, dc));
            return Some(CDRF_SKIPDEFAULT);
        }
        return Some(match t {
            T_TREE => CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT,
            _ => CDRF_NOTIFYITEMDRAW,
        });
    }
    if !DESENHO_NOSSO.with(|m| m.borrow().get(&k).copied().unwrap_or(false)) {
        return None;
    }
    if cd.stage == CDDS_POSTPAINT {
        return Some(0);
    }
    Some(com_modo(from, || match t {
        T_TRACK => {
            if cd.item == TBCD_TICS {
                CDRF_DODEFAULT
            } else {
                trackbar_draw(cd)
            }
        }
        T_LIST => lista_draw(from, l),
        T_TREE => arvore_draw(from, l),
        T_TOOLBAR => ferramentas_draw(from, cd),
        _ => CDRF_DODEFAULT,
    }))
}

fn cor_selecao(foco: bool) -> (u32, Cor) {
    // (fundo, texto) da linha escolhida: destaque com o foco; cinza sem ele (como o Mac)
    let p = colors();
    match tema() {
        Tema::S1 => (rgb(0, 0, 0), col(1.0, 1.0, 1.0, 1.0)),
        _ if foco => (p.accent, col(1.0, 1.0, 1.0, 1.0)),
        _ if dark() => (rgb(70, 70, 72), c1(p.text)),
        _ => (rgb(220, 220, 222), c1(p.text)),
    }
}
fn pilula(cv: &Canvas, r: RectF, fundo: u32, s: f32) {
    let rad = match tema() {
        Tema::S1 | Tema::Leopard => 0.0,
        Tema::Tahoe => 6.0 * s,
        Tema::Sequoia => 4.5 * s,
    };
    if tema() == Tema::Leopard && fundo == colors().accent {
        unsafe {
            if let Some(lb) = linear(cv.rt(), &[(0.0, col(0.40, 0.62, 0.95, 1.0)), (1.0, col(0.15, 0.40, 0.85, 1.0))], pt(0.0, r.top), pt(0.0, r.bottom)) {
                cv.rt().FillRectangle(&r, &lb);
                return;
            }
        }
    }
    cv.fill(r, rad, c1(fundo));
}

unsafe fn lista_draw(lv: HWND, l: LPARAM) -> isize {
    let cd = &mut *(l.0 as *mut NmLvCustomDraw);
    if cd.nmcd.stage != CDDS_ITEMPREPAINT {
        return CDRF_DODEFAULT;
    }
    let st = wstyle(lv);
    // ícones grandes: a seleção do Windows (a pílula não cabe no desenho dos ícones)
    if st & LVS_TYPEMASK_ == 0 || st & LVS_OWNERDRAWFIXED_ != 0 {
        return CDRF_DODEFAULT;
    }
    let i = cd.nmcd.item;
    if send(lv, LVM_GETITEMSTATE, i, 2) & 2 == 0 {
        return CDRF_DODEFAULT;
    }
    let s = scale(lv);
    let cheia = st & LVS_TYPEMASK_ == LVS_REPORT_ && send(lv, LVM_GETEXTENDEDLISTVIEWSTYLE, 0, 0) & LVS_EX_FULLROWSELECT != 0;
    let mut r = RECT { left: if cheia { 0 } else { 3 }, ..Default::default() }; // LVIR_BOUNDS / LVIR_SELECTBOUNDS
    if send(lv, LVM_GETITEMRECT, i, &mut r as *mut _ as isize) == 0 {
        return CDRF_DODEFAULT;
    }
    let foco = GetFocus() == lv;
    let (fundo, texto) = cor_selecao(foco);
    {
        let cv = Canvas::direto(cd.nmcd.hdc, r);
        if cv.ok() {
            let m = if cheia { 4.0 * s } else { 0.0 };
            pilula(&cv, rf(r.left as f32 + m, r.top as f32 + 0.5, r.right as f32 - m, r.bottom as f32 - 0.5), fundo, s);
        }
    }
    // a seleção do Windows sai; o texto vai por cima da pílula, sem fundo
    cd.nmcd.state &= !(CDIS_SELECTED | CDIS_FOCUS);
    cd.clr_text = rgb((texto.r * 255.0) as u32, (texto.g * 255.0) as u32, (texto.b * 255.0) as u32);
    cd.clr_text_bk = CLR_NONE_;
    CDRF_NEWFONT
}

unsafe fn arvore_draw(tv: HWND, l: LPARAM) -> isize {
    let cd = &mut *(l.0 as *mut NmTvCustomDraw);
    let st = wstyle(tv);
    let item = cd.nmcd.item as isize;
    let s = scale(tv);
    let sel = send(tv, TVM_GETITEMSTATE, item as usize, 2) & 2 != 0;
    let foco = GetFocus() == tv;
    let (fundo, texto) = cor_selecao(foco);
    // a linha inteira do item
    let mut row = RECT::default();
    *(&mut row as *mut RECT as *mut isize) = item;
    let ok_row = send(tv, TVM_GETITEMRECT, 0, &mut row as *mut _ as isize) != 0;
    if cd.nmcd.stage == CDDS_ITEMPREPAINT {
        if !sel || !ok_row {
            return CDRF_NOTIFYPOSTPAINT;
        }
        let cv = Canvas::direto(cd.nmcd.hdc, row);
        if cv.ok() {
            pilula(&cv, rf(row.left as f32 + 4.0 * s, row.top as f32 + 0.5, row.right as f32 - 4.0 * s, row.bottom as f32 - 0.5), fundo, s);
        }
        drop(cv);
        cd.nmcd.state &= !(CDIS_SELECTED | CDIS_FOCUS);
        cd.clr_text = rgb((texto.r * 255.0) as u32, (texto.g * 255.0) as u32, (texto.b * 255.0) as u32);
        cd.clr_text_bk = fundo;
        return CDRF_NEWFONT | CDRF_NOTIFYPOSTPAINT;
    }
    if cd.nmcd.stage != CDDS_ITEMPOSTPAINT || st & TVS_HASBUTTONS_ == 0 || !ok_row {
        return CDRF_DODEFAULT;
    }
    if cd.level == 0 && st & TVS_LINESATROOT_ == 0 {
        return CDRF_DODEFAULT;
    }
    // filhos? (TVIF_CHILDREN | TVIF_STATE)
    let mut it = TvItem { mask: 0x40 | 0x8, item, state: 0, state_mask: TVIS_EXPANDED_ as u32, text: std::ptr::null_mut(), cch: 0, image: 0, sel_image: 0, children: 0, lparam: 0 };
    if send(tv, TVM_GETITEMW, 0, &mut it as *mut _ as isize) == 0 || it.children == 0 {
        return CDRF_DODEFAULT;
    }
    let aberto = it.state as usize & TVIS_EXPANDED_ != 0;
    // o lugar do botão: o recuo antes do ícone e do texto
    let mut tr = RECT::default();
    *(&mut tr as *mut RECT as *mut isize) = item;
    if send(tv, TVM_GETITEMRECT, 1, &mut tr as *mut _ as isize) == 0 {
        return CDRF_DODEFAULT;
    }
    let mut img = 0;
    let il = send(tv, TVM_GETIMAGELIST, 0, 0);
    if il != 0 {
        let (mut cx, mut cy) = (0i32, 0i32);
        let _ = ImageList_GetIconSize(HIMAGELIST(il as _), Some(&mut cx), Some(&mut cy));
        img = cx + 3;
    }
    let ind = send(tv, TVM_GETINDENT, 0, 0) as i32;
    let slot = RECT { left: tr.left - img - ind, top: row.top, right: tr.left - img, bottom: row.bottom };
    if slot.right <= slot.left {
        return CDRF_DODEFAULT;
    }
    let base = if sel { fundo } else { campo_cor(tv) };
    let cv = Canvas::direto(cd.nmcd.hdc, slot);
    if cv.ok() {
        cv.fill(rfr(slot), 0.0, c1(base));
        let (cx, cy) = ((slot.left + slot.right) as f32 / 2.0, (slot.top + slot.bottom) as f32 / 2.0);
        let k = 3.5 * s;
        let cor = if sel { texto } else if tema() == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else { c1(colors().text2) };
        if let Some(f) = init() {
            if let Ok(g) = f.d2d.CreatePathGeometry() {
                if let Ok(sk) = g.Open() {
                    if aberto {
                        sk.BeginFigure(pt(cx - k, cy - k * 0.55), D2D1_FIGURE_BEGIN_FILLED);
                        sk.AddLine(pt(cx + k, cy - k * 0.55));
                        sk.AddLine(pt(cx, cy + k * 0.75));
                    } else {
                        sk.BeginFigure(pt(cx - k * 0.55, cy - k), D2D1_FIGURE_BEGIN_FILLED);
                        sk.AddLine(pt(cx + k * 0.75, cy));
                        sk.AddLine(pt(cx - k * 0.55, cy + k));
                    }
                    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                    if sk.Close().is_ok() {
                        cv.set(cor);
                        cv.rt().FillGeometry(&g, cv.br(), None);
                    }
                }
            }
        }
    }
    CDRF_DODEFAULT
}

/// barra de ferramentas: os botões como os itens da barra do Mac (sem relevo; passar o mouse/apertar: cápsula leve)
unsafe fn ferramentas_draw(tb: HWND, cd: &mut NmCustomDraw) -> isize {
    if cd.stage != CDDS_ITEMPREPAINT {
        return CDRF_DODEFAULT;
    }
    let s = scale(tb);
    let dk = dark();
    let st = cd.state;
    let quente = st & CDIS_HOT != 0;
    let apertado = st & CDIS_SELECTED != 0;
    let ligado = st & CDIS_CHECKED != 0;
    if (quente || apertado || ligado) && st & CDIS_DISABLED == 0 {
        let r = cd.rc;
        let cv = Canvas::direto(cd.hdc, r);
        if cv.ok() {
            let k = rf(r.left as f32 + 1.0 * s, r.top as f32 + 1.0 * s, r.right as f32 - 1.0 * s, r.bottom as f32 - 1.0 * s);
            let rad = match tema() {
                Tema::Tahoe => (k.bottom - k.top) / 2.0,
                Tema::S1 => 0.0,
                _ => 5.0 * s,
            };
            if tema() == Tema::S1 {
                cv.stroke(rf(k.left + 0.5, k.top + 0.5, k.right - 0.5, k.bottom - 0.5), 0.0, col(0.0, 0.0, 0.0, 1.0), if apertado || ligado { 2.0 } else { 1.0 });
            } else {
                let a = if apertado { 0.16 } else if ligado { 0.12 } else { 0.07 };
                cv.fill(k, rad, if dk { col(1.0, 1.0, 1.0, a * 1.4) } else { col(0.0, 0.0, 0.0, a) });
            }
        }
    }
    TBCDRF_NOEDGES | TBCDRF_NOBACKGROUND | TBCDRF_NOOFFSET | TBCDRF_NOETCHEDEFFECT
}

// ---- régua (msctls_trackbar32): trilho fino, cheio no destaque até a bolinha; marcas finas embaixo
const TBM_GETTICPOS_: u32 = 0x40F;
const TBM_GETNUMTICS_: u32 = 0x410;
const TBM_GETCHANNELRECT_: u32 = 0x41A;
const TBS_TOP_: u32 = 4;
const TBS_BOTH_: u32 = 8;
const TBS_NOTICKS_: u32 = 0x10;
fn regua(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let p = colors();
    let s = scale(h);
    let st = wstyle(h);
    let vert = st & TBS_VERT_ != 0;
    let tm = tema();
    let dk = dark();
    let enabled = unsafe { IsWindowEnabled(h).as_bool() };
    let a = if enabled { 1.0 } else { 0.45 };
    let mut thumb = RECT::default();
    send(h, TBM_GETTHUMBRECT, 0, &mut thumb as *mut _ as isize);
    let mut ch = RECT::default();
    send(h, TBM_GETCHANNELRECT_, 0, &mut ch as *mut _ as isize);
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return;
    }
    cv.fill(rfr(rc), 0.0, c1(under_of(h)));
    let (cx, cy) = ((thumb.left + thumb.right) as f32 / 2.0, (thumb.top + thumb.bottom) as f32 / 2.0);
    let th = match tm {
        Tema::S1 => 2.0 * s,
        Tema::Leopard => 5.0 * s,
        _ => 4.0 * s,
    };
    let cheio = if tm == Tema::S1 { col(0.0, 0.0, 0.0, a) } else { c(p.accent, a) };
    let vazio = if tm == Tema::S1 { col(0.0, 0.0, 0.0, a) } else if dk { col(1.0, 1.0, 1.0, 0.16 * a) } else { c(p.track, a) };
    // o canal vem sempre "deitado" (o comprimento em left..right), também na régua de pé
    let (a0, a1) = (ch.left as f32, ch.right as f32);
    if !vert {
        let t = rf(a0, cy - th / 2.0, a1, cy + th / 2.0);
        cv.fill(t, th / 2.0, vazio);
        cv.fill(rf(t.left, t.top, cx.max(t.left + th), t.bottom), th / 2.0, cheio);
    } else {
        let t = rf(cx - th / 2.0, a0, cx + th / 2.0, a1);
        cv.fill(t, th / 2.0, vazio);
        cv.fill(rf(t.left, cy.min(t.bottom - th), t.right, t.bottom), th / 2.0, cheio);
    }
    // marcas: as do Windows (primeira, última e as do meio)
    if st & TBS_NOTICKS_ == 0 {
        let n = send(h, TBM_GETNUMTICS_, 0, 0).clamp(0, 400) as usize;
        let mut pos: Vec<f32> = Vec::with_capacity(n);
        if n >= 2 {
            pos.push(a0);
            for i in 0..n - 2 {
                let x = send(h, TBM_GETTICPOS_, i, 0);
                if x >= 0 {
                    pos.push(x as f32);
                }
            }
            pos.push(a1);
        }
        cv.set(if tm == Tema::S1 { col(0.0, 0.0, 0.0, a) } else if dk { col(1.0, 1.0, 1.0, 0.35 * a) } else { col(0.0, 0.0, 0.0, 0.30 * a) });
        let lados: &[bool] = if st & TBS_BOTH_ != 0 { &[true, false] } else if st & TBS_TOP_ != 0 { &[true] } else { &[false] };
        let d = 9.0 * s;
        for &x in &pos {
            for &cima in lados {
                if !vert {
                    let y = if cima { cy - d - 4.0 * s } else { cy + d };
                    cv.line((x.round() + 0.5, y), (x.round() + 0.5, y + 4.0 * s), 1.0);
                } else {
                    let xx = if cima { cx - d - 4.0 * s } else { cx + d };
                    cv.line((xx, x.round() + 0.5), (xx + 4.0 * s, x.round() + 0.5), 1.0);
                }
            }
        }
    }
    // a bolinha
    let maxd = if vert { (rc.right - rc.left) as f32 } else { (rc.bottom - rc.top) as f32 } - 4.0 * s;
    let d = (20.0 * s).min(maxd).max(10.0 * s);
    match tm {
        Tema::Tahoe => {
            // macOS 26: cápsula deitada (de pé na régua vertical), branca com sombra
            let (w_, hh) = if vert { (d * 0.62, d * 1.2) } else { (d * 1.2, d * 0.62) };
            let k = rf(cx - w_ / 2.0, cy - hh / 2.0, cx + w_ / 2.0, cy + hh / 2.0);
            cv.fill(rf(k.left, k.top + 0.8 * s, k.right, k.bottom + 0.8 * s), w_.min(hh) / 2.0, col(0.0, 0.0, 0.0, 0.22 * a));
            cv.fill(k, w_.min(hh) / 2.0, if dk { col(0.92, 0.92, 0.93, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
            if !dk {
                cv.stroke(rf(k.left + 0.5, k.top + 0.5, k.right - 0.5, k.bottom - 0.5), w_.min(hh) / 2.0, col(0.0, 0.0, 0.0, 0.08), 1.0);
            }
        }
        Tema::S1 => {
            cv.set(col(1.0, 1.0, 1.0, 1.0));
            cv.ellipse(cx, cy, d * 0.4);
            cv.set(col(0.0, 0.0, 0.0, a));
            unsafe { cv.rt().DrawEllipse(&ell(pt(cx, cy), d * 0.4 - 0.5, d * 0.4 - 0.5), cv.br(), 1.0, None) };
        }
        Tema::Leopard => {
            cv.set(col(0.0, 0.0, 0.0, 0.35));
            cv.ellipse(cx, cy + 0.6 * s, d * 0.42 + 0.5);
            unsafe {
                if let Some(lb) = linear(cv.rt(), &[(0.0, col(0.98, 0.98, 0.98, 1.0)), (0.5, col(0.86, 0.86, 0.88, 1.0)), (1.0, col(0.96, 0.97, 1.0, 1.0))], pt(0.0, cy - d * 0.42), pt(0.0, cy + d * 0.42)) {
                    cv.rt().FillEllipse(&ell(pt(cx, cy), d * 0.42, d * 0.42), &lb);
                }
            }
        }
        Tema::Sequoia => {
            cv.set(col(0.0, 0.0, 0.0, 0.25 * a));
            cv.ellipse(cx, cy + 0.6 * s, d * 0.42 + 0.5);
            cv.set(if dk { col(0.86, 0.86, 0.87, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
            cv.ellipse(cx, cy, d * 0.42);
        }
    }
    let foco = unsafe { GetFocus() } == h && send(h, WM_QUERYUISTATE_, 0, 0) as usize & UISF_HIDEFOCUS_ == 0;
    if foco {
        cv.set(c(p.accent, 0.5));
        unsafe { cv.rt().DrawEllipse(&ell(pt(cx, cy), d * 0.42 + 2.0 * s, d * 0.42 + 2.0 * s), cv.br(), 2.5 * s, None) };
    }
}

// ---- barras de rolagem: finas, por cima (estilo overlay do Mac), no lugar das do Windows
fn estado_rolagem(h: HWND) -> [i32; 8] {
    let mut v = [0i32; 8];
    let st = wstyle(h);
    for (k, bar) in [(0usize, SB_VERT), (4, SB_HORZ)] {
        let vis = st & if k == 0 { WS_VSCROLL.0 } else { WS_HSCROLL.0 } != 0;
        if !vis {
            continue;
        }
        let mut si = SCROLLINFO { cbSize: std::mem::size_of::<SCROLLINFO>() as u32, fMask: SIF_ALL, ..Default::default() };
        unsafe {
            let _ = GetScrollInfo(h, bar, &mut si);
        }
        v[k] = 1 + si.nPos;
        v[k + 1] = si.nPage as i32;
        v[k + 2] = si.nMax;
        v[k + 3] = si.nTrackPos;
    }
    v
}
/// depois de uma mensagem do controle: se a rolagem mudou, o Windows desenhou as barras dele: as nossas por cima
fn depois_rolagem(h: HWND, m: u32) {
    if matches!(m, WM_NCHITTEST | WM_SETCURSOR | WM_GETTEXT | WM_GETTEXTLENGTH | WM_GETDLGCODE | WM_NCPAINT | WM_ERASEBKGND | WM_GETFONT | WM_GETOBJECT | WM_NCDESTROY | WM_DESTROY) {
        return;
    }
    if wstyle(h) & (WS_VSCROLL.0 | WS_HSCROLL.0) == 0 {
        return;
    }
    let v = estado_rolagem(h);
    let mudou = ROLAGEM.with(|r| {
        let mut r = r.borrow_mut();
        let k = h.0 as isize;
        if r.get(&k) == Some(&v) {
            false
        } else {
            r.insert(k, v);
            true
        }
    });
    if mudou || matches!(m, WM_VSCROLL | WM_HSCROLL | WM_NCLBUTTONUP | WM_NCLBUTTONDOWN | WM_NCMOUSEMOVE | WM_CAPTURECHANGED | WM_SIZE) {
        com_modo(h, || paint_scrollbars(h));
    }
}
fn paint_scrollbars(h: HWND) {
    let st = wstyle(h);
    if st & (WS_VSCROLL.0 | WS_HSCROLL.0) == 0 || !visible(h) {
        return;
    }
    unsafe {
        let wr = win_rect(h);
        let dc = GetWindowDC(h);
        if dc.0.is_null() {
            return;
        }
        let fundo = campo_cor(h);
        let s = scale(h);
        let dk = luz(fundo) < 0.45;
        for (obj, vert) in [(OBJID_VSCROLL, true), (OBJID_HSCROLL, false)] {
            let mut sb = SCROLLBARINFO { cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32, ..Default::default() };
            if GetScrollBarInfo(h, obj, &mut sb).is_err() || sb.rgstate[0] & 0x8000 != 0 {
                continue; // STATE_SYSTEM_INVISIBLE
            }
            let r = RECT { left: sb.rcScrollBar.left - wr.left, top: sb.rcScrollBar.top - wr.top, right: sb.rcScrollBar.right - wr.left, bottom: sb.rcScrollBar.bottom - wr.top };
            if r.right <= r.left || r.bottom <= r.top {
                continue;
            }
            let cv = Canvas::new(dc, r);
            if !cv.ok() {
                continue;
            }
            cv.fill(rfr(r), 0.0, c1(fundo));
            if sb.rgstate[0] & 1 != 0 {
                continue; // STATE_SYSTEM_UNAVAILABLE: nada para rolar, só o trilho vazio
            }
            let (a, b) = (sb.xyThumbTop as f32, sb.xyThumbBottom as f32);
            if b <= a {
                continue;
            }
            let w_ = if tema() == Tema::S1 { 8.0 * s } else { 7.0 * s };
            let k = if vert {
                rf(r.right as f32 - w_ - 2.0 * s, r.top as f32 + a + 1.0 * s, r.right as f32 - 2.0 * s, r.top as f32 + b - 1.0 * s)
            } else {
                rf(r.left as f32 + a + 1.0 * s, r.bottom as f32 - w_ - 2.0 * s, r.left as f32 + b - 1.0 * s, r.bottom as f32 - 2.0 * s)
            };
            match tema() {
                Tema::S1 => {
                    cv.fill(k, 0.0, col(1.0, 1.0, 1.0, 1.0));
                    cv.stroke(rf(k.left + 0.5, k.top + 0.5, k.right - 0.5, k.bottom - 0.5), 0.0, col(0.0, 0.0, 0.0, 1.0), 1.0);
                }
                _ => cv.fill(k, w_ / 2.0, if dk { col(1.0, 1.0, 1.0, 0.36) } else { col(0.0, 0.0, 0.0, 0.34) }),
            }
        }
        // o quadradinho entre as duas barras
        if st & WS_VSCROLL.0 != 0 && st & WS_HSCROLL.0 != 0 {
            let mut v = SCROLLBARINFO { cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32, ..Default::default() };
            let mut hz = SCROLLBARINFO { cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32, ..Default::default() };
            if GetScrollBarInfo(h, OBJID_VSCROLL, &mut v).is_ok() && GetScrollBarInfo(h, OBJID_HSCROLL, &mut hz).is_ok() && v.rgstate[0] & 0x8000 == 0 && hz.rgstate[0] & 0x8000 == 0 {
                let r = RECT { left: v.rcScrollBar.left - wr.left, top: hz.rcScrollBar.top - wr.top, right: v.rcScrollBar.right - wr.left, bottom: hz.rcScrollBar.bottom - wr.top };
                FillRect(dc, &r, brush(fundo));
            }
        }
        ReleaseDC(h, dc);
    }
}

// ---- listas (ListBox e a lista do menu suspenso): itens desenhados por nós, a escolhida numa pílula
fn paint_listbox(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let p = colors();
    let (s, fs) = (scale(h), font_px(h));
    let st = wstyle(h);
    let enabled = unsafe { IsWindowEnabled(h).as_bool() };
    let a = if enabled { 1.0 } else { 0.45 };
    let popup = tipo(h) == T_POPLIST;
    let fundo = campo_cor(h);
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return;
    }
    cv.fill(rfr(rc), 0.0, c1(fundo));
    let n = send(h, LB_GETCOUNT_, 0, 0);
    if n <= 0 {
        return;
    }
    let top = send(h, LB_GETTOPINDEX_, 0, 0).max(0);
    let multi = st & (LBS_MULTIPLESEL_ | LBS_EXTENDEDSEL_) != 0;
    let cur = send(h, LB_GETCURSEL_, 0, 0);
    let foco = popup || unsafe { GetFocus() } == h;
    let (sel_fundo, sel_texto) = cor_selecao(foco);
    let mut buf = [0u16; 512];
    for i in top..n {
        let mut ir = RECT::default();
        if send(h, LB_GETITEMRECT_, i as usize, &mut ir as *mut _ as isize) == -1 || ir.top >= rc.bottom {
            break;
        }
        let sel = if multi { send(h, LB_GETSEL_, i as usize, 0) > 0 } else { i == cur };
        let r = rfr(ir);
        if sel {
            let m = if popup { 5.0 * s } else { 3.0 * s };
            pilula(&cv, rf(r.left + m, r.top + 0.5, r.right - m, r.bottom - 0.5), sel_fundo, s);
        }
        let len = send(h, LB_GETTEXTLEN_, i as usize, 0);
        if len <= 0 || len as usize >= buf.len() {
            continue;
        }
        let k = send(h, LB_GETTEXT_, i as usize, buf.as_mut_ptr() as isize);
        if k <= 0 || k as usize >= buf.len() {
            continue;
        }
        let t = String::from_utf16_lossy(&buf[..k as usize]);
        let tc = if sel { Cor { a, ..sel_texto } } else { c(p.text, a) };
        let x0 = r.left + if popup { 12.0 * s } else { 8.0 * s };
        cv.text(&t, rf(x0, r.top, r.right - 6.0 * s, r.bottom), fs, tc, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_FONT_WEIGHT_NORMAL, false);
    }
}
fn redesenhar_lista(h: HWND) {
    if !visible(h) {
        return;
    }
    unsafe {
        let dc = GetDC(h);
        if dc.0.is_null() {
            return;
        }
        com_modo(dono_da_lista(h), || paint_listbox(h, dc));
        ReleaseDC(h, dc);
    }
}
/// a lista suspensa pinta no modo do menu dela
fn dono_da_lista(h: HWND) -> HWND {
    let cb = HWND(unsafe { GetPropW(h, PROP_COMBO) }.0);
    if cb.0.is_null() {
        h
    } else {
        cb
    }
}
fn combo_lista(cb: HWND) -> Option<HWND> {
    let mut ci = ComboInfo { cb: std::mem::size_of::<ComboInfo>() as u32, ..Default::default() };
    (send(cb, CB_GETCOMBOBOXINFO_, 0, &mut ci as *mut _ as isize) != 0 && !ci.list.0.is_null()).then_some(ci.list)
}
/// a lista que desce do menu: cantos arredondados (DWM), fundo e itens do Mac; com owner-draw do app só os cantos
fn lista_do_combo(cb: HWND, itens: bool) {
    let Some(l) = combo_lista(cb) else { return };
    if is_ours(l) {
        return;
    }
    unsafe {
        let _ = SetPropW(l, PROP_COMBO, HANDLE(cb.0));
        if itens && wstyle(l) & (LBS_OWNERDRAWFIXED_ | LBS_OWNERDRAWVARIABLE_) == 0 {
            sub(l, T_POPLIST | SEM_FONTE);
        } else {
            // itens do app: só a marca (para desfazer os cantos)
            let _ = SetWindowSubclass(l, Some(ctl_proc), SUB_ID, T_POPLIST | SEM_FONTE | POP_DONO);
        }
        let c: u32 = 3; // DWMWCP_ROUNDSMALL
        let _ = DwmSetWindowAttribute(l, DWMWINDOWATTRIBUTE(33), &c as *const _ as *const _, 4);
    }
}

// ---- menu suspenso com campo de texto (CBS_DROPDOWN): campo arredondado e o botão ⌄ à direita
fn paint_combo_edit(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let p = colors();
    let s = scale(h);
    let enabled = unsafe { IsWindowEnabled(h).as_bool() };
    let a = if enabled { 1.0 } else { 0.45 };
    let mut ci = ComboInfo { cb: std::mem::size_of::<ComboInfo>() as u32, ..Default::default() };
    let tem = send(h, CB_GETCOMBOBOXINFO_, 0, &mut ci as *mut _ as isize) != 0;
    let foco = unsafe { GetFocus() };
    let focused = foco == h || (tem && foco == ci.edit && !foco.0.is_null());
    let tm = tema();
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return;
    }
    cv.fill(rfr(rc), 0.0, c1(under_of(h)));
    let f = rf(rc.left as f32 + 0.5, rc.top as f32 + 0.5, rc.right as f32 - 0.5, rc.bottom as f32 - 0.5);
    let rad = match tm {
        Tema::Tahoe => 7.0 * s,
        Tema::Sequoia => 4.5 * s,
        _ => 0.0,
    };
    cv.fill(f, rad, c1(campo_cor(h)));
    let borda = if tm == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else if focused { c1(p.accent) } else { c1(p.field_border) };
    if focused && tm != Tema::S1 {
        cv.stroke(rf(f.left + 1.0 * s, f.top + 1.0 * s, f.right - 1.0 * s, f.bottom - 1.0 * s), rad, c(p.accent, 0.45), 2.0 * s);
    }
    cv.stroke(f, rad, borda, 1.0);
    // botão: o lugar do Windows (rcButton), com a setinha
    let b = if tem && ci.button.right > ci.button.left { rfr(ci.button) } else { rf(f.right - 18.0 * s, f.top, f.right, f.bottom) };
    let q = (b.bottom - b.top - 4.0 * s).min(b.right - b.left - 2.0 * s);
    let (cx, cy) = ((b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0);
    let k = rf(cx - q / 2.0, cy - q / 2.0, cx + q / 2.0, cy + q / 2.0);
    let seta = match tm {
        Tema::S1 => {
            cv.set(col(0.0, 0.0, 0.0, 1.0));
            cv.line((b.left + 0.5, f.top), (b.left + 0.5, f.bottom), 1.0);
            col(0.0, 0.0, 0.0, a)
        }
        Tema::Leopard => {
            let stops = [(0.0, col(0.66, 0.80, 0.98, a)), (0.5, col(0.38, 0.60, 0.93, a)), (0.5, col(0.24, 0.47, 0.87, a)), (1.0, col(0.58, 0.82, 1.0, a))];
            unsafe {
                if let Some(lb) = linear(cv.rt(), &stops, pt(0.0, b.top), pt(0.0, b.bottom)) {
                    cv.rt().FillRectangle(&rf(b.left, f.top + 1.0, f.right - 1.0, f.bottom - 1.0), &lb);
                }
            }
            col(1.0, 1.0, 1.0, a)
        }
        Tema::Tahoe => {
            cv.fill(k, q / 2.0, c(p.accent, a));
            col(1.0, 1.0, 1.0, a)
        }
        Tema::Sequoia => {
            cv.fill(k, 4.0 * s, c(p.accent, a));
            col(1.0, 1.0, 1.0, a)
        }
    };
    cv.set(seta);
    let w_ = q * 0.22;
    cv.polyline(&[pt(cx - w_, cy - w_ * 0.45), pt(cx, cy + w_ * 0.55), pt(cx + w_, cy - w_ * 0.45)], 1.4 * s);
}

// ---- barra de progresso: trilho fino arredondado, cheio no destaque; indeterminada: listras andando (barber pole)
fn paint_progress(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let p = colors();
    let s = scale(h);
    let st = wstyle(h);
    let vert = st & PBS_VERTICAL_ != 0;
    let marq = st & PBS_MARQUEE_ != 0 && unsafe { !GetPropW(h, PROP_MARQ).0.is_null() };
    let tm = tema();
    let dk = dark();
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return;
    }
    cv.fill(rfr(rc), 0.0, c1(under_of(h)));
    let (w_, hh) = ((rc.right - rc.left) as f32, (rc.bottom - rc.top) as f32);
    let esp = match tm {
        Tema::Leopard => (12.0 * s).min(if vert { w_ } else { hh }),
        Tema::S1 => (10.0 * s).min(if vert { w_ } else { hh }),
        Tema::Tahoe => (5.0 * s).min(if vert { w_ } else { hh }),
        Tema::Sequoia => (6.0 * s).min(if vert { w_ } else { hh }),
    };
    let (cx, cy) = ((rc.left + rc.right) as f32 / 2.0, (rc.top + rc.bottom) as f32 / 2.0);
    let t = if vert { rf(cx - esp / 2.0, rc.top as f32 + 1.0, cx + esp / 2.0, rc.bottom as f32 - 1.0) } else { rf(rc.left as f32 + 1.0, cy - esp / 2.0, rc.right as f32 - 1.0, cy + esp / 2.0) };
    let rad = if tm == Tema::S1 { 0.0 } else { esp / 2.0 };
    let estado = send(h, PBM_GETSTATE_, 0, 0);
    let cheio = match (tm, estado) {
        (Tema::S1, _) => rgb(0, 0, 0),
        (_, 2) => rgb(255, 59, 48),  // erro: vermelho
        (_, 3) => rgb(255, 204, 0),  // pausa: amarelo
        _ => p.accent,
    };
    // trilho
    if tm == Tema::S1 {
        cv.fill(t, 0.0, col(1.0, 1.0, 1.0, 1.0));
        cv.stroke(rf(t.left + 0.5, t.top + 0.5, t.right - 0.5, t.bottom - 0.5), 0.0, col(0.0, 0.0, 0.0, 1.0), 1.0);
    } else {
        cv.fill(t, rad, if dk { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.09) });
    }
    if marq {
        // listras andando: a fase vem do relógio (sem estado guardado)
        let fase = (unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() } % 1000) as f32 / 1000.0;
        let passo = 14.0 * s;
        unsafe {
            cv.rt().PushAxisAlignedClip(&t, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        cv.fill(t, rad, c1(cheio));
        cv.set(if tm == Tema::S1 { col(1.0, 1.0, 1.0, 1.0) } else { col(1.0, 1.0, 1.0, 0.32) });
        let comp = if vert { t.bottom - t.top } else { t.right - t.left };
        let mut x = -passo * 2.0 + fase * passo;
        while x < comp + passo {
            if vert {
                cv.line((t.left - 2.0, t.top + x), (t.right + 2.0, t.top + x + passo * 0.5), passo * 0.35);
            } else {
                cv.line((t.left + x, t.bottom + 2.0), (t.left + x + passo * 0.5, t.top - 2.0), passo * 0.35);
            }
            x += passo;
        }
        unsafe {
            cv.rt().PopAxisAlignedClip();
        }
        return;
    }
    let lo = send(h, PBM_GETRANGE_, 1, 0) as i32;
    let hi = send(h, PBM_GETRANGE_, 0, 0) as i32;
    let pos = send(h, PBM_GETPOS_, 0, 0) as i32;
    if hi <= lo {
        return;
    }
    let k = ((pos - lo) as f32 / (hi - lo) as f32).clamp(0.0, 1.0);
    if k <= 0.0 {
        return;
    }
    let f = if vert {
        let y = t.bottom - (t.bottom - t.top) * k;
        rf(t.left, y.min(t.bottom - esp), t.right, t.bottom)
    } else {
        let x = t.left + (t.right - t.left) * k;
        rf(t.left, t.top, x.max(t.left + esp), t.bottom)
    };
    if tm == Tema::Leopard {
        // Aqua: gel azul
        let stops = [(0.0, col(0.66, 0.80, 0.98, 1.0)), (0.5, col(0.38, 0.60, 0.93, 1.0)), (0.5, col(0.24, 0.47, 0.87, 1.0)), (1.0, col(0.58, 0.82, 1.0, 1.0))];
        unsafe {
            if let Some(lb) = linear(cv.rt(), &stops, pt(0.0, f.top), pt(0.0, f.bottom)) {
                cv.rt().FillRoundedRectangle(&rr(f, rad, rad), &lb);
                return;
            }
        }
    }
    cv.fill(f, rad, c1(cheio));
}

// ---- passo a passo (up-down): o stepper do Mac, uma cápsula com ⌃ em cima e ⌄ embaixo
fn paint_updown(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let p = colors();
    let s = scale(h);
    let horz = wstyle(h) & UDS_HORZ_ != 0;
    let enabled = unsafe { IsWindowEnabled(h).as_bool() };
    let a = if enabled { 1.0 } else { 0.45 };
    let apertado = unsafe { GetPropW(h, PROP_UD) }.0 as usize;
    let tm = tema();
    let dk = dark();
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return;
    }
    cv.fill(rfr(rc), 0.0, c1(under_of(h)));
    let (w_, hh) = ((rc.right - rc.left) as f32, (rc.bottom - rc.top) as f32);
    let (cx, cy) = ((rc.left + rc.right) as f32 / 2.0, (rc.top + rc.bottom) as f32 / 2.0);
    let r = if horz {
        let ah = hh.min(20.0 * s);
        rf(rc.left as f32 + 1.0 * s, cy - ah / 2.0, rc.right as f32 - 1.0 * s, cy + ah / 2.0)
    } else {
        let aw = w_.min(15.0 * s) - 2.0 * s;
        rf(cx - aw / 2.0, rc.top as f32 + 1.0 * s, cx + aw / 2.0, rc.bottom as f32 - 1.0 * s)
    };
    let rad = match tm {
        Tema::Tahoe => (r.right - r.left).min(r.bottom - r.top) / 2.0,
        Tema::S1 => 2.0 * s,
        _ => 4.5 * s,
    };
    if tm != Tema::S1 && !dk {
        cv.fill(rf(r.left, r.top + 0.5 * s, r.right, r.bottom + 0.8 * s), rad, col(0.0, 0.0, 0.0, 0.10 * a));
    }
    cv.fill(r, rad, c(p.button, a));
    // metade apertada
    if apertado != 0 {
        let meia = if horz {
            if apertado == 1 { rf(r.left, r.top, (r.left + r.right) / 2.0, r.bottom) } else { rf((r.left + r.right) / 2.0, r.top, r.right, r.bottom) }
        } else if apertado == 1 {
            rf(r.left, r.top, r.right, (r.top + r.bottom) / 2.0)
        } else {
            rf(r.left, (r.top + r.bottom) / 2.0, r.right, r.bottom)
        };
        unsafe {
            cv.rt().PushAxisAlignedClip(&meia, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        cv.fill(r, rad, if tm == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else if dk { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.12) });
        unsafe {
            cv.rt().PopAxisAlignedClip();
        }
    }
    let borda = if tm == Tema::S1 { col(0.0, 0.0, 0.0, a) } else if dk { col(1.0, 1.0, 1.0, 0.10 * a) } else { col(0.0, 0.0, 0.0, 0.18 * a) };
    cv.stroke(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), rad, borda, 1.0);
    cv.set(borda);
    if horz {
        cv.line(((r.left + r.right) / 2.0, r.top + 3.0 * s), ((r.left + r.right) / 2.0, r.bottom - 3.0 * s), 1.0);
    } else {
        cv.line((r.left + 3.0 * s, (r.top + r.bottom) / 2.0), (r.right - 3.0 * s, (r.top + r.bottom) / 2.0), 1.0);
    }
    let k = 2.6 * s;
    let tc = |lado: usize| if tm == Tema::S1 && apertado == lado { col(1.0, 1.0, 1.0, a) } else { c(p.text, a) };
    if horz {
        let (x1, x2) = (r.left + (r.right - r.left) * 0.25, r.left + (r.right - r.left) * 0.75);
        cv.set(tc(1));
        cv.polyline(&[pt(x1 + k * 0.5, cy - k), pt(x1 - k * 0.5, cy), pt(x1 + k * 0.5, cy + k)], 1.3 * s);
        cv.set(tc(2));
        cv.polyline(&[pt(x2 - k * 0.5, cy - k), pt(x2 + k * 0.5, cy), pt(x2 - k * 0.5, cy + k)], 1.3 * s);
    } else {
        let mx = (r.left + r.right) / 2.0;
        let (y1, y2) = (r.top + (r.bottom - r.top) * 0.27, r.top + (r.bottom - r.top) * 0.73);
        cv.set(tc(1));
        cv.polyline(&[pt(mx - k, y1 + k * 0.45), pt(mx, y1 - k * 0.55), pt(mx + k, y1 + k * 0.45)], 1.3 * s);
        cv.set(tc(2));
        cv.polyline(&[pt(mx - k, y2 - k * 0.45), pt(mx, y2 + k * 0.55), pt(mx + k, y2 - k * 0.45)], 1.3 * s);
    }
}

// ---- cabeçalho das colunas (SysHeader32): fundo do campo, títulos discretos, divisórias finas, ⌃/⌄ da ordenação
/// false: um item é desenhado pelo app (owner-draw): fica o desenho do Windows
fn paint_header(h: HWND, dc: HDC) -> bool {
    let n = send(h, HDM_GETITEMCOUNT, 0, 0);
    let mut itens: Vec<(RECT, String, i32)> = Vec::with_capacity(n.clamp(0, 64) as usize);
    for i in 0..n.clamp(0, 64) {
        let mut b = [0u16; 128];
        let mut it = HdItem { mask: 0x2 | 0x4, cxy: 0, text: b.as_mut_ptr(), hbm: 0, cch: 127, fmt: 0, lparam: 0, image: 0, order: 0, typ: 0, filter: std::ptr::null_mut(), state: 0 };
        if send(h, HDM_GETITEMW, i as usize, &mut it as *mut _ as isize) == 0 {
            continue;
        }
        if it.fmt & HDF_OWNERDRAW != 0 {
            return false;
        }
        let mut r = RECT::default();
        send(h, HDM_GETITEMRECT, i as usize, &mut r as *mut _ as isize);
        let k = b.iter().position(|&x| x == 0).unwrap_or(127);
        itens.push((r, String::from_utf16_lossy(&b[..k]), it.fmt));
    }
    let rc = client_rect(h);
    let p = colors();
    let (s, fs) = (scale(h), font_px(h));
    let pai = parent(h);
    let fundo = if class_of(pai) == WC_LISTVIEW { campo_cor(pai) } else { under_of(h) };
    let dk = luz(fundo) < 0.45;
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return true;
    }
    cv.fill(rfr(rc), 0.0, c1(fundo));
    let linha = if tema() == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else if dk { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.12) };
    cv.set(linha);
    cv.line((rc.left as f32, rc.bottom as f32 - 0.5), (rc.right as f32, rc.bottom as f32 - 0.5), 1.0);
    for (k, (r, t, fmt)) in itens.iter().enumerate() {
        let rr_ = rfr(*r);
        if k + 1 < itens.len() || r.right < rc.right {
            cv.set(linha);
            cv.line((rr_.right - 0.5, rr_.top + 4.0 * s), (rr_.right - 0.5, rr_.bottom - 4.0 * s), 1.0);
        }
        let ordem = fmt & (HDF_SORTUP | HDF_SORTDOWN);
        let fim = if ordem != 0 { rr_.right - 16.0 * s } else { rr_.right - 6.0 * s };
        let al = match fmt & HDF_JUSTIFYMASK {
            HDF_RIGHT => DWRITE_TEXT_ALIGNMENT_TRAILING,
            HDF_CENTER => DWRITE_TEXT_ALIGNMENT_CENTER,
            _ => DWRITE_TEXT_ALIGNMENT_LEADING,
        };
        cv.text(t, rf(rr_.left + 6.0 * s, rr_.top, fim, rr_.bottom), fs * 0.95, c1(if tema() == Tema::S1 { p.text } else { p.text2 }), al, DWRITE_FONT_WEIGHT_NORMAL, false);
        if ordem != 0 {
            let (mx, cy, w_) = (rr_.right - 10.0 * s, (rr_.top + rr_.bottom) / 2.0, 3.2 * s);
            cv.set(c1(p.text2));
            if ordem & HDF_SORTUP != 0 {
                cv.polyline(&[pt(mx - w_, cy + w_ * 0.45), pt(mx, cy - w_ * 0.55), pt(mx + w_, cy + w_ * 0.45)], 1.3 * s);
            } else {
                cv.polyline(&[pt(mx - w_, cy - w_ * 0.45), pt(mx, cy + w_ * 0.55), pt(mx + w_, cy - w_ * 0.45)], 1.3 * s);
            }
        }
    }
    true
}

// ---- barra de rolagem solta (classe ScrollBar)
fn paint_scroll_ctl(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let vert = wstyle(h) & SBS_VERT_ != 0;
    let s = scale(h);
    let fundo = under_of(h);
    let dk = luz(fundo) < 0.45;
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return;
    }
    cv.fill(rfr(rc), 0.0, c1(fundo));
    let mut sb = SCROLLBARINFO { cbSize: std::mem::size_of::<SCROLLBARINFO>() as u32, ..Default::default() };
    if unsafe { GetScrollBarInfo(h, OBJID_CLIENT, &mut sb) }.is_err() || sb.rgstate[0] & 1 != 0 {
        return;
    }
    let (a, b) = (sb.xyThumbTop as f32, sb.xyThumbBottom as f32);
    if b <= a {
        return;
    }
    let w_ = 7.0 * s;
    let (cx, cy) = ((rc.left + rc.right) as f32 / 2.0, (rc.top + rc.bottom) as f32 / 2.0);
    // trilho bem leve, como o do Mac quando a barra aparece
    let tr = if vert { rf(cx - w_ / 2.0 - 2.0 * s, rc.top as f32 + 2.0 * s, cx + w_ / 2.0 + 2.0 * s, rc.bottom as f32 - 2.0 * s) } else { rf(rc.left as f32 + 2.0 * s, cy - w_ / 2.0 - 2.0 * s, rc.right as f32 - 2.0 * s, cy + w_ / 2.0 + 2.0 * s) };
    cv.fill(tr, (w_ + 4.0 * s) / 2.0, if dk { col(1.0, 1.0, 1.0, 0.06) } else { col(0.0, 0.0, 0.0, 0.04) });
    let k = if vert { rf(cx - w_ / 2.0, a + 1.0 * s, cx + w_ / 2.0, b - 1.0 * s) } else { rf(a + 1.0 * s, cy - w_ / 2.0, b - 1.0 * s, cy + w_ / 2.0) };
    if tema() == Tema::S1 {
        cv.fill(k, 0.0, col(1.0, 1.0, 1.0, 1.0));
        cv.stroke(rf(k.left + 0.5, k.top + 0.5, k.right - 0.5, k.bottom - 0.5), 0.0, col(0.0, 0.0, 0.0, 1.0), 1.0);
    } else {
        cv.fill(k, w_ / 2.0, if dk { col(1.0, 1.0, 1.0, 0.36) } else { col(0.0, 0.0, 0.0, 0.34) });
    }
}

// ---- barra de status: a faixa de baixo da janela do Mac (fundo da janela, linha fina em cima, texto secundário)
fn paint_status(h: HWND, dc: HDC) -> bool {
    let simples = send(h, SB_ISSIMPLE_, 0, 0) != 0;
    let mut partes = [0i32; 64];
    let n = if simples { 1 } else { send(h, SB_GETPARTS_, 64, partes.as_mut_ptr() as isize).clamp(0, 64) as usize };
    let ids: Vec<usize> = if simples { vec![255] } else { (0..n).collect() };
    for &i in &ids {
        if send(h, SB_GETTEXTLENGTHW_, i, 0) as usize >> 16 & SBT_OWNERDRAW_ != 0 {
            return false; // parte desenhada pelo app
        }
    }
    let rc = client_rect(h);
    let p = colors();
    let (s, fs) = (scale(h), font_px(h));
    let fundo = under_of(h);
    let dk = luz(fundo) < 0.45;
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return true;
    }
    cv.fill(rfr(rc), 0.0, c1(fundo));
    let linha = if tema() == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else if dk { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.12) };
    cv.set(linha);
    cv.line((rc.left as f32, rc.top as f32 + 0.5), (rc.right as f32, rc.top as f32 + 0.5), 1.0);
    let tc = if tema() == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else if dk { col(1.0, 1.0, 1.0, 0.62) } else { col(0.0, 0.0, 0.0, 0.58) };
    let _ = p;
    let mut buf = [0u16; 512];
    for (k, &i) in ids.iter().enumerate() {
        let mut r = RECT::default();
        if simples {
            r = rc;
        } else if send(h, SB_GETRECT_, i, &mut r as *mut _ as isize) == 0 {
            continue;
        }
        let info = send(h, SB_GETTEXTLENGTHW_, i, 0) as usize;
        let len = info & 0xFFFF;
        let mut t = String::new();
        if len > 0 && len < buf.len() {
            let got = send(h, SB_GETTEXTW_, i, buf.as_mut_ptr() as isize) as usize & 0xFFFF;
            t = String::from_utf16_lossy(&buf[..got.min(buf.len() - 1)]);
        }
        let mut x = r.left as f32 + 6.0 * s;
        let ic = HICON(send(h, SB_GETICON_, i, 0) as *mut _);
        if !ic.0.is_null() {
            let n_ = (16.0 * s) as i32;
            let y = (r.top + r.bottom) / 2 - n_ / 2;
            let ix = x as i32;
            drop_draw_icon(dc, ix, y, ic, n_);
            x += n_ as f32 + 4.0 * s;
        }
        // "\t" no começo: centralizado; "\t\t": à direita (como o Windows)
        let tabs = t.chars().take_while(|&ch| ch == '\t').count();
        let al = match tabs {
            0 => DWRITE_TEXT_ALIGNMENT_LEADING,
            1 => DWRITE_TEXT_ALIGNMENT_CENTER,
            _ => DWRITE_TEXT_ALIGNMENT_TRAILING,
        };
        let txt: String = t.trim_start_matches('\t').replace('\t', "  ");
        cv.text(&txt, rf(x, r.top as f32 + 1.0, r.right as f32 - 6.0 * s, r.bottom as f32), fs * 0.95, tc, al, DWRITE_FONT_WEIGHT_NORMAL, false);
        if k + 1 < ids.len() && info >> 16 & SBT_NOBORDERS_ == 0 {
            cv.set(linha);
            cv.line((r.right as f32 - 0.5, r.top as f32 + 4.0 * s), (r.right as f32 - 0.5, r.bottom as f32 - 3.0 * s), 1.0);
        }
    }
    true
}
/// os ícones da barra de status vão depois do desenho (GDI por cima do D2D): guardados e desenhados no fim
fn drop_draw_icon(dc: HDC, x: i32, y: i32, ic: HICON, n: i32) {
    ICONES.with(|v| v.borrow_mut().push((dc.0 as isize, x, y, ic.0 as isize, n)));
}
thread_local! {
    static ICONES: std::cell::RefCell<Vec<(isize, i32, i32, isize, i32)>> = const { std::cell::RefCell::new(Vec::new()) };
}
fn icones_pendentes() {
    let v: Vec<_> = ICONES.with(|v| std::mem::take(&mut *v.borrow_mut()));
    for (dc, x, y, ic, n) in v {
        unsafe {
            let _ = DrawIconEx(HDC(dc as *mut _), x, y, HICON(ic as *mut _), n, n, 0, None, DI_NORMAL);
        }
    }
}

// ---- data e hora (SysDateTimePick32): o desenho do Windows dentro de um campo arredondado do Mac, botão ⌄ nosso
fn por_cima_data(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let p = colors();
    let s = scale(h);
    let mut di = DtpInfo { cb: std::mem::size_of::<DtpInfo>() as u32, ..Default::default() };
    let tem = send(h, DTM_GETDATETIMEPICKERINFO, 0, &mut di as *mut _ as isize);
    let _ = tem;
    let foco = unsafe { GetFocus() } == h;
    let tm = tema();
    let rad = match tm {
        Tema::Tahoe => 7.0 * s,
        Tema::Sequoia => 4.5 * s,
        _ => 0.0,
    };
    let cv = Canvas::direto(dc, rc);
    if !cv.ok() {
        return;
    }
    let f = rf(rc.left as f32 + 0.5, rc.top as f32 + 0.5, rc.right as f32 - 0.5, rc.bottom as f32 - 0.5);
    // os cantos de fora do campo ficam na cor de baixo
    if rad > 0.0 {
        if let Some(fab) = init() {
            unsafe {
                let a = fab.d2d.CreateRectangleGeometry(&rfr(rc)).ok();
                let b = fab.d2d.CreateRoundedRectangleGeometry(&rr(f, rad, rad)).ok();
                if let (Some(a), Some(b)) = (a, b) {
                    let geos: [Option<ID2D1Geometry>; 2] = [a.cast().ok(), b.cast().ok()];
                    if let Ok(g) = fab.d2d.CreateGeometryGroup(D2D1_FILL_MODE_ALTERNATE, &geos) {
                        cv.set(c1(under_of(h)));
                        cv.rt().FillGeometry(&g, cv.br(), None);
                    }
                }
            }
        }
    }
    let fundo = campo_cor(h);
    // botão ⌄ (sem o do Windows)
    let b = di.button;
    if b.right > b.left && wstyle(h) & 1 == 0 {
        let br = rf(b.left as f32, b.top as f32 + 1.0, b.right as f32 - 1.0, b.bottom as f32 - 1.0);
        cv.fill(br, 0.0, c1(fundo));
        let (cx, cy) = ((br.left + br.right) / 2.0, (br.top + br.bottom) / 2.0);
        let w_ = 3.5 * s;
        cv.set(if tm == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else { c1(p.text2) });
        cv.polyline(&[pt(cx - w_, cy - w_ * 0.45), pt(cx, cy + w_ * 0.55), pt(cx + w_, cy - w_ * 0.45)], 1.4 * s);
    }
    let borda = if tm == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else if foco { c1(p.accent) } else { c1(p.field_border) };
    if foco && tm != Tema::S1 {
        cv.stroke(rf(f.left + 1.0 * s, f.top + 1.0 * s, f.right - 1.0 * s, f.bottom - 1.0 * s), rad, c(p.accent, 0.45), 2.0 * s);
    }
    cv.stroke(f, rad, borda, 1.0);
}

// ---- linha gravada (Static SS_ETCHED*): a linha fina do Mac
fn paint_linha(h: HWND, dc: HDC) {
    let rc = client_rect(h);
    let t = wstyle(h) & SS_TYPEMASK_;
    let dk = dark();
    let cv = Canvas::new(dc, rc);
    if !cv.ok() {
        return;
    }
    cv.fill(rfr(rc), 0.0, c1(under_of(h)));
    cv.set(if tema() == Tema::S1 { col(0.0, 0.0, 0.0, 1.0) } else if dk { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.14) });
    let (l, tp, r, b) = (rc.left as f32 + 0.5, rc.top as f32 + 0.5, rc.right as f32 - 0.5, rc.bottom as f32 - 0.5);
    match t {
        SS_ETCHEDHORZ_ => cv.line((l, tp), (r, tp), 1.0),
        SS_ETCHEDVERT_ => cv.line((l, tp), (l, b), 1.0),
        _ => cv.stroke(rf(l, tp, r, b), if tm_caixa_reta() { 0.0 } else { 5.0 * scale(h) }, if dk { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.14) }, 1.0),
    }
}

fn pintar_tipo(h: HWND, dc: HDC, t: usize) -> bool {
    match t {
        T_LISTBOX | T_POPLIST => paint_listbox(h, dc),
        T_COMBOEDIT => paint_combo_edit(h, dc),
        T_PROGRESS => paint_progress(h, dc),
        T_UPDOWN => paint_updown(h, dc),
        T_HEADER => return paint_header(h, dc),
        T_SCROLL => paint_scroll_ctl(h, dc),
        T_STATUS => {
            let ok = paint_status(h, dc);
            icones_pendentes();
            return ok;
        }
        T_LINE => paint_linha(h, dc),
        _ => return false,
    }
    true
}
fn redesenhar_tipo(h: HWND, t: usize) {
    if !visible(h) {
        return;
    }
    if t == T_POPLIST || t == T_LISTBOX {
        redesenhar_lista(h);
        return;
    }
    unsafe {
        let dc = GetDC(h);
        if dc.0.is_null() {
            return;
        }
        com_modo(h, || pintar_tipo(h, dc, t));
        ReleaseDC(h, dc);
    }
}

/// a janela de cada tipo novo (refdata >= T_LISTBOX)
unsafe fn proc_mais(h: HWND, m: u32, w_: WPARAM, l: LPARAM, typ: usize) -> LRESULT {
    let t = typ & 0xFF;
    // lista suspensa desenhada pelo app (owner-draw): só os cantos
    if typ & POP_DONO != 0 {
        return DefSubclassProc(h, m, w_, l);
    }
    match t {
        T_TOOLTIP | T_MONTHCAL => return DefSubclassProc(h, m, w_, l),
        T_DTP => {
            if m == WM_PAINT || m == WM_PRINTCLIENT {
                let r = DefSubclassProc(h, m, w_, l);
                let dc = if m == WM_PAINT { GetDC(h) } else { HDC(w_.0 as *mut _) };
                if !dc.0.is_null() {
                    com_modo(h, || por_cima_data(h, dc));
                    if m == WM_PAINT {
                        ReleaseDC(h, dc);
                    }
                }
                return r;
            }
            let r = DefSubclassProc(h, m, w_, l);
            if matches!(m, WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_MOUSELEAVE_ | WM_KEYDOWN | WM_CAPTURECHANGED) {
                let _ = InvalidateRect(h, None, false);
            }
            return r;
        }
        T_RICH => {
            if m == WM_NCPAINT {
                let r = DefSubclassProc(h, m, w_, l);
                paint_field_frame(h);
                return r;
            }
            let r = DefSubclassProc(h, m, w_, l);
            if matches!(m, WM_SETFOCUS | WM_KILLFOCUS | WM_ENABLE) {
                paint_field_frame(h);
            } else {
                depois_rolagem(h, m);
            }
            return r;
        }
        _ => {}
    }
    // listas: a borda e as barras de rolagem como nos campos
    if (t == T_LISTBOX || t == T_POPLIST) && m == WM_NCPAINT {
        let r = DefSubclassProc(h, m, w_, l);
        if t == T_LISTBOX {
            paint_field_frame(h);
        } else {
            com_modo(dono_da_lista(h), || {
                borda_popup(h);
                paint_scrollbars(h);
            });
        }
        return r;
    }
    if t == T_PROGRESS && m == WM_TIMER && w_.0 == TIMER_MARQUEE {
        if wstyle(h) & PBS_MARQUEE_ == 0 || GetPropW(h, PROP_MARQ).0.is_null() {
            let _ = KillTimer(h, TIMER_MARQUEE);
        } else {
            redesenhar_tipo(h, t);
        }
        return LRESULT(0);
    }
    if t == T_PROGRESS && m == PBM_SETMARQUEE_ {
        let r = DefSubclassProc(h, m, w_, l);
        if w_.0 != 0 {
            let _ = SetPropW(h, PROP_MARQ, HANDLE(1 as *mut _));
            SetTimer(h, TIMER_MARQUEE, 40, None);
        } else {
            let _ = RemovePropW(h, PROP_MARQ);
            let _ = KillTimer(h, TIMER_MARQUEE);
        }
        redesenhar_tipo(h, t);
        return r;
    }
    if t == T_UPDOWN {
        match m {
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let rc = client_rect(h);
                let (x, y) = (comum::get_x_lparam(l), comum::get_y_lparam(l));
                let lado = if wstyle(h) & UDS_HORZ_ != 0 { if x < (rc.left + rc.right) / 2 { 1 } else { 2 } } else if y < (rc.top + rc.bottom) / 2 { 1 } else { 2 };
                let _ = SetPropW(h, PROP_UD, HANDLE(lado as *mut _));
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE => {
                let _ = RemovePropW(h, PROP_UD);
            }
            _ => {}
        }
    }
    if m == WM_PAINT || m == WM_PRINTCLIENT {
        let mut ps = PAINTSTRUCT::default();
        if m == WM_PAINT {
            // owner-draw do app (cabeçalho, barra de status): o Windows pinta; nada nosso por cima
            let ok = {
                let dc = BeginPaint(h, &mut ps);
                let dono = if t == T_POPLIST || t == T_LISTBOX { dono_da_lista(h) } else { h };
                let ok = com_modo(dono, || pintar_tipo(h, dc, t));
                if !ok {
                    // devolve a área para o Windows pintar
                    let _ = InvalidateRect(h, Some(&ps.rcPaint), false);
                }
                let _ = EndPaint(h, &ps);
                ok
            };
            if !ok {
                let _ = SetWindowSubclass(h, Some(ctl_proc), SUB_ID, 0 | SEM_FONTE); // fica com o desenho do Windows
                return DefSubclassProc(h, m, w_, l);
            }
        } else {
            let dc = HDC(w_.0 as *mut _);
            let dono = if t == T_POPLIST || t == T_LISTBOX { dono_da_lista(h) } else { h };
            if !com_modo(dono, || pintar_tipo(h, dc, t)) {
                return DefSubclassProc(h, m, w_, l);
            }
        }
        return LRESULT(0);
    }
    if m == WM_ERASEBKGND {
        return LRESULT(1);
    }
    let r = DefSubclassProc(h, m, w_, l);
    // o Windows desenha alguns estados direto (seleção da lista, seta apertada, posição): o nosso por cima de novo
    let redesenha = match t {
        T_LISTBOX | T_POPLIST => matches!(
            m,
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_KEYDOWN | WM_CHAR | WM_SETFOCUS | WM_KILLFOCUS | WM_VSCROLL | WM_HSCROLL | WM_MOUSEWHEEL | WM_TIMER | WM_CAPTURECHANGED | WM_ENABLE
                | LB_SETCURSEL_ | LB_SETSEL_ | LB_SETTOPINDEX_ | LB_SELECTSTRING_ | LB_SETCARETINDEX_ | LB_SELITEMRANGE_ | LB_SELITEMRANGEEX_
        ) || (m == WM_MOUSEMOVE && (t == T_POPLIST || w_.0 & 1 != 0)),
        T_COMBOEDIT => {
            matches!(m, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_CAPTURECHANGED | WM_ENABLE | WM_SETFOCUS | WM_KILLFOCUS | CB_SHOWDROPDOWN_ | CB_SETCURSEL_ | WM_KEYDOWN | WM_MOUSELEAVE_)
                || (m == WM_COMMAND && matches!((w_.0 >> 16) as u32, EN_SETFOCUS_ | EN_KILLFOCUS_))
        }
        T_PROGRESS => matches!(m, PBM_SETPOS_ | PBM_DELTAPOS_ | PBM_STEPIT_ | PBM_SETRANGE_ | PBM_SETRANGE32_ | PBM_SETSTATE_ | WM_ENABLE),
        T_UPDOWN => matches!(m, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_TIMER | WM_CAPTURECHANGED | WM_ENABLE | WM_MOUSEMOVE | WM_MOUSELEAVE_),
        T_HEADER => matches!(m, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSELEAVE_ | WM_CAPTURECHANGED) || (m == WM_MOUSEMOVE && w_.0 & 1 != 0),
        T_SCROLL => matches!(m, SBM_SETPOS_ | SBM_SETRANGE_ | SBM_SETRANGEREDRAW_ | SBM_SETSCROLLINFO_ | SBM_ENABLE_ARROWS_ | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_ENABLE | WM_CAPTURECHANGED),
        T_STATUS => false,
        _ => false,
    };
    if redesenha {
        redesenhar_tipo(h, t);
    }
    if t == T_LISTBOX || t == T_POPLIST {
        if t == T_LISTBOX {
            depois_rolagem(h, m);
        } else if matches!(m, WM_VSCROLL | WM_MOUSEWHEEL | WM_KEYDOWN | WM_SHOWWINDOW) || (m == WM_MOUSEMOVE) {
            com_modo(dono_da_lista(h), || paint_scrollbars(h));
        }
    }
    r
}
/// largura da borda de fora do cliente (esquerda, cima): a distância até o cliente
fn borda_nc(h: HWND) -> (i32, i32) {
    let wr = win_rect(h);
    let mut p = POINT::default();
    unsafe {
        let _ = ClientToScreen(h, &mut p);
    }
    ((p.x - wr.left).clamp(0, 8), (p.y - wr.top).clamp(0, 8))
}
/// a borda de 1 px da lista suspensa no cinza do Mac (o DWM arredonda os cantos)
fn borda_popup(h: HWND) {
    unsafe {
        let dc = GetWindowDC(h);
        if dc.0.is_null() {
            return;
        }
        let wr = win_rect(h);
        let r = RECT { left: 0, top: 0, right: wr.right - wr.left, bottom: wr.bottom - wr.top };
        let (bx, by) = borda_nc(h);
        if bx > 0 || by > 0 {
            ExcludeClipRect(dc, bx, by, r.right - bx, r.bottom - by);
            let p = colors();
            let cor = if tema() == Tema::S1 { rgb(0, 0, 0) } else { p.field_border };
            FillRect(dc, &r, brush(cor));
        }
        ReleaseDC(h, dc);
    }
}
