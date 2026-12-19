//! Stickies (Notas Autoadesivas): cada nota é uma janelinha colorida na mesa, como no Mac. A faixa de cima arrasta a
//! nota, o quadradinho da esquerda fecha, o da direita recolhe (duplo clique na faixa também); o canto de baixo à
//! direita muda o tamanho. Cores do Mac (amarelo, azul, verde, rosa, roxo, cinza) no menu do botão direito ou com
//! Ctrl+1…6, "Flutuar Acima" e "Translúcida" como no menu Janela do Mac. Ctrl+N abre uma nota nova.
//!
//! Um processo só cuida de todas as notas: abrir de novo (Dock, Launchpad) só traz as notas para a frente.
//! Tudo fica em %APPDATA%\Shell\notinhas.txt, gravado pouco depois de cada mudança.
//!
//! Por tema: o Leopard tem a faixa com degradê e a Lucida Grande; os outros (Sequoia, Tahoe, Golden Gate) a faixa lisa
//! um tom mais escuro e cantos arredondados do Windows 11.
#![windows_subsystem = "windows"]

use std::ffi::c_void;

use comum::app2d::{esc, read_lines, split, unesc, write_lines};
use comum::ctxmenu::{self, Item};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const CLS: &str = "NotinhasJanela";
const TITULO: f32 = 18.0; // a faixa de cima, em DIP
const ID_EDIT: usize = 100;
const T_SALVAR: usize = 1;
const WM_NOVA: u32 = WM_APP + 1; // outra instância pediu: traz para a frente (wParam 1: e abre uma nota nova)

/// (nome pt, nome en, fundo, faixa) — as cores do Stickies do Mac
const CORES: [(&str, &str, u32, u32); 6] = [
    ("Amarelo", "Yellow", 0xFEF49C, 0xFDE97A),
    ("Azul", "Blue", 0xADF4FF, 0x8FE5F6),
    ("Verde", "Green", 0xB2FFA1, 0x98EF86),
    ("Rosa", "Pink", 0xFFC7C7, 0xF5ADAD),
    ("Roxo", "Purple", 0xB6CAFF, 0x9DB4F5),
    ("Cinza", "Gray", 0xEEEEEE, 0xDCDCDC),
];

#[derive(Clone)]
struct Nota {
    id: i32,
    hwnd: HWND,
    edit: HWND,
    /// posição e tamanho em pixels da tela (o tamanho aberto, mesmo recolhida)
    r: RECT,
    cor: usize,
    recolhida: bool,
    flutua: bool,
    translucida: bool,
    texto: String,
    brush: HBRUSH,
}

struct App {
    notas: Vec<Nota>,
    prox: i32,
    arquivo: std::path::PathBuf,
    fonte: HFONT,
    fonte_dpi: u32,
    fonte_titulo: HFONT,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
fn nota(h: HWND) -> Option<&'static mut Nota> {
    a().notas.iter_mut().find(|n| n.hwnd == h || n.edit == h)
}
fn colorref(rgb: u32) -> COLORREF {
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}
fn dpi(h: HWND) -> f32 {
    let d = unsafe { GetDpiForWindow(h) };
    if d == 0 { 1.0 } else { d as f32 / 96.0 }
}
fn leopard() -> bool {
    comum::semaforo::leopard()
}

// ---- dados
fn salvar() {
    let mut out = vec!["# Stickies do WacOS: N id x y w h cor recolhida flutua translucida texto".to_string()];
    for n in &a().notas {
        out.push(format!(
            "N\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            n.id,
            n.r.left,
            n.r.top,
            n.r.right - n.r.left,
            n.r.bottom - n.r.top,
            n.cor,
            n.recolhida as i32,
            n.flutua as i32,
            n.translucida as i32,
            esc(&n.texto)
        ));
    }
    write_lines(&a().arquivo, &out);
}
fn salvar_logo(h: HWND) {
    unsafe {
        SetTimer(h, T_SALVAR, 600, None);
    }
}
fn carregar() -> Vec<Nota> {
    let mut v = Vec::new();
    for l in read_lines(&a().arquivo) {
        let f = split(&l);
        if f.len() < 11 || f[0] != "N" {
            continue;
        }
        let n = |i: usize| f[i].parse::<i32>().unwrap_or(0);
        let (x, y, w, h) = (n(2), n(3), n(4).max(120), n(5).max(60));
        v.push(Nota {
            id: n(1),
            hwnd: HWND::default(),
            edit: HWND::default(),
            r: RECT { left: x, top: y, right: x + w, bottom: y + h },
            cor: (n(6).max(0) as usize).min(CORES.len() - 1),
            recolhida: n(7) == 1,
            flutua: n(8) == 1,
            translucida: n(9) == 1,
            texto: unesc(&f[10]).replace("\r\n", "\n").replace('\n', "\r\n"), // a caixa de texto do Windows quer \r\n
            brush: HBRUSH::default(),
        });
    }
    v
}
fn boas_vindas() -> String {
    tr_pick(
        "Notas Autoadesivas\r\n\r\nGuarde lembretes, listas e ideias na mesa, como num bloquinho. Escreva aqui mesmo.\r\n\r\n• Ctrl+N: nota nova\r\n• Botão direito: cor, Flutuar Acima e Translúcida\r\n• Duplo clique na faixa de cima: recolher",
        "Stickies\r\n\r\nKeep reminders, lists and ideas on your desktop, like a notepad. Just start typing.\r\n\r\n• Ctrl+N: new note\r\n• Right-click: color, Float on Top and Translucent\r\n• Double-click the top strip: collapse",
    )
}

// ---- fontes
unsafe fn fonte(nome: &str, px: i32, peso: i32) -> HFONT {
    let w = wz(nome);
    CreateFontW(-px, 0, 0, 0, peso, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32, CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32, (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, PCWSTR(w.as_ptr()))
}
fn familia() -> &'static str {
    if leopard() {
        "Lucida Grande"
    } else if tem_fonte("SF Pro Text") {
        "SF Pro Text"
    } else {
        "Segoe UI"
    }
}
/// a fonte está instalada? (o GDI troca por outra quando não está: o nome que volta é o da substituta)
fn tem_fonte(nome: &str) -> bool {
    unsafe {
        let f = fonte(nome, 12, 400);
        let dc = GetDC(None);
        let v = SelectObject(dc, f);
        let mut buf = [0u16; 64];
        let n = GetTextFaceW(dc, Some(&mut buf));
        SelectObject(dc, v);
        ReleaseDC(None, dc);
        let _ = DeleteObject(f);
        n > 0 && String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1)]).eq_ignore_ascii_case(nome)
    }
}
unsafe fn fontes_para(d: u32) {
    let app = a();
    if app.fonte_dpi == d && !app.fonte.is_invalid() {
        return;
    }
    if !app.fonte.is_invalid() {
        let _ = DeleteObject(app.fonte);
        let _ = DeleteObject(app.fonte_titulo);
    }
    let k = d as f32 / 96.0;
    let fam = familia();
    // o Mac usa 12 pt na nota; no Windows 96 dpi: ~16 px
    app.fonte = fonte(fam, (15.0 * k) as i32, 400);
    app.fonte_titulo = fonte(fam, (11.0 * k) as i32, 400);
    app.fonte_dpi = d;
}

// ---- janelas
unsafe fn criar(mut n: Nota) -> HWND {
    let hi = GetModuleHandleW(None).unwrap_or_default();
    let (w, h) = (n.r.right - n.r.left, n.r.bottom - n.r.top);
    let ex = WS_EX_TOOLWINDOW | if n.flutua { WS_EX_TOPMOST } else { WINDOW_EX_STYLE(0) } | WS_EX_LAYERED;
    let cls = wz(CLS);
    let titulo = wz(&tr_pick("Notas Autoadesivas", "Stickies"));
    let hw = CreateWindowExW(ex, PCWSTR(cls.as_ptr()), PCWSTR(titulo.as_ptr()), WS_POPUP | WS_THICKFRAME | WS_CLIPCHILDREN, n.r.left, n.r.top, w, h, None, None, hi, None).unwrap_or_default();
    if hw.0.is_null() {
        return hw;
    }
    // cantos arredondados do Windows 11 e a sombra; o Leopard tinha cantos retos
    let canto: i32 = if leopard() { 1 } else { 3 }; // DWMWCP_DONOTROUND / DWMWCP_ROUNDSMALL
    let _ = DwmSetWindowAttribute(hw, DWMWA_WINDOW_CORNER_PREFERENCE, &canto as *const _ as *const c_void, 4);
    let ed = wz("EDIT");
    let edit = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        PCWSTR(ed.as_ptr()),
        PCWSTR::null(),
        WS_CHILD | WS_VISIBLE | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
        0,
        0,
        10,
        10,
        hw,
        HMENU(ID_EDIT as *mut c_void),
        hi,
        None,
    )
    .unwrap_or_default();
    // as teclas da nota (Ctrl+N, Ctrl+1…6) passam pela janela
    let antigo = SetWindowLongPtrW(edit, GWLP_WNDPROC, edit_proc as *const () as isize);
    SetWindowLongPtrW(edit, GWLP_USERDATA, antigo);
    n.hwnd = hw;
    n.edit = edit;
    n.brush = CreateSolidBrush(colorref(CORES[n.cor].2));
    fontes_para(GetDpiForWindow(hw));
    SendMessageW(edit, WM_SETFONT, WPARAM(a().fonte.0 as usize), LPARAM(1));
    let t = wz(&n.texto);
    let _ = SetWindowTextW(edit, PCWSTR(t.as_ptr()));
    SendMessageW(edit, EM_SETLIMITTEXT, WPARAM(0), LPARAM(0));
    let recolhida = n.recolhida;
    let transl = n.translucida;
    a().notas.push(n);
    aplicar_alpha(hw, transl);
    if recolhida {
        aplicar_recolher(hw, true);
    } else {
        layout(hw);
    }
    let _ = ShowWindow(hw, SW_SHOWNOACTIVATE);
    hw
}
unsafe fn aplicar_alpha(h: HWND, transl: bool) {
    let _ = SetLayeredWindowAttributes(h, COLORREF(0), if transl { 191 } else { 255 }, LWA_ALPHA);
}
unsafe fn layout(h: HWND) {
    let Some(n) = nota(h) else { return };
    let mut rc = RECT::default();
    let _ = GetClientRect(h, &mut rc);
    let k = dpi(h);
    let top = (TITULO * k) as i32;
    let m = (6.0 * k) as i32;
    let _ = MoveWindow(n.edit, m, top + (2.0 * k) as i32, (rc.right - 2 * m).max(1), (rc.bottom - top - m - (2.0 * k) as i32).max(1), true);
}
unsafe fn aplicar_recolher(h: HWND, rec: bool) {
    let Some(n) = nota(h) else { return };
    n.recolhida = rec;
    let k = dpi(h);
    let mut wr = RECT::default();
    let _ = GetWindowRect(h, &mut wr);
    if rec {
        let _ = ShowWindow(n.edit, SW_HIDE);
        let alt = (TITULO * k) as i32 + 2;
        let _ = SetWindowPos(h, HWND::default(), 0, 0, wr.right - wr.left, alt, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    } else {
        let alt = (n.r.bottom - n.r.top).max((80.0 * k) as i32);
        let _ = SetWindowPos(h, HWND::default(), 0, 0, wr.right - wr.left, alt, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = ShowWindow(n.edit, SW_SHOW);
        layout(h);
    }
    let _ = InvalidateRect(h, None, true);
}
fn nova_nota(perto: Option<HWND>) {
    unsafe {
        let k = perto.map(dpi).unwrap_or(1.0);
        let (w, h) = ((240.0 * k) as i32, (240.0 * k) as i32);
        let (x, y, cor) = match perto.and_then(nota) {
            Some(p) => (p.r.left + (22.0 * k) as i32, p.r.top + (22.0 * k) as i32, p.cor),
            None => {
                let mut wa = RECT::default();
                let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
                let n = a().notas.len() as i32 % 8;
                (wa.left + 120 + n * 26, wa.top + 80 + n * 26, 0)
            }
        };
        let id = a().prox;
        a().prox += 1;
        let hw = criar(Nota { id, hwnd: HWND::default(), edit: HWND::default(), r: RECT { left: x, top: y, right: x + w, bottom: y + h }, cor, recolhida: false, flutua: false, translucida: false, texto: String::new(), brush: HBRUSH::default() });
        let _ = SetForegroundWindow(hw);
        if let Some(n) = nota(hw) {
            let _ = SetFocus(n.edit);
        }
        salvar();
    }
}
unsafe fn fechar(h: HWND) {
    let Some(n) = nota(h) else { return };
    let vazio = n.texto.trim().is_empty();
    if !vazio {
        let p = wz(&tr_pick("Apagar esta nota? O texto dela não pode ser recuperado.", "Delete this note? Its text can’t be recovered."));
        let t = wz(&tr_pick("Notas Autoadesivas", "Stickies"));
        if MessageBoxW(h, PCWSTR(p.as_ptr()), PCWSTR(t.as_ptr()), MB_OKCANCEL | MB_ICONWARNING) != IDOK {
            return;
        }
    }
    let br = n.brush;
    a().notas.retain(|x| x.hwnd != h);
    let _ = DestroyWindow(h);
    let _ = DeleteObject(br);
    salvar();
    if a().notas.is_empty() {
        PostQuitMessage(0);
    }
}
unsafe fn mudar_cor(h: HWND, c: usize) {
    let Some(n) = nota(h) else { return };
    n.cor = c;
    let _ = DeleteObject(n.brush);
    n.brush = CreateSolidBrush(colorref(CORES[c].2));
    let _ = InvalidateRect(h, None, true);
    let _ = InvalidateRect(n.edit, None, true);
    salvar_logo(h);
}
unsafe fn menu(h: HWND, p: POINT) {
    let Some(n) = nota(h).cloned() else { return };
    let mut cores: Vec<Item> = CORES.iter().enumerate().map(|(i, c)| {
        let mut it = Item::new(tr_pick(c.0, c.1), 10 + i as i32).checked(i == n.cor).shortcut(format!("Ctrl+{}", i + 1));
        it.swatch = 0xFF00_0000 | c.2;
        it
    }).collect();
    cores.truncate(CORES.len());
    let items = vec![
        Item::new(tr_pick("Nova Nota", "New Note"), 1).shortcut("Ctrl+N"),
        Item::sep(),
        Item::new(tr_pick("Cor", "Color"), 0).sub(cores),
        Item::sep(),
        Item::new(tr_pick("Flutuar Acima", "Float on Top"), 2).checked(n.flutua),
        Item::new(tr_pick("Translúcida", "Translucent"), 3).checked(n.translucida),
        Item::new(if n.recolhida { tr_pick("Expandir", "Expand") } else { tr_pick("Recolher", "Collapse") }, 4),
        Item::sep(),
        Item::new(tr_pick("Exportar Texto…", "Export Text…"), 5),
        Item::new(tr_pick("Fechar Nota", "Close Note"), 6).shortcut("Ctrl+W"),
    ];
    let id = ctxmenu::show_items(h, p, &items);
    acao(h, id);
}
unsafe fn acao(h: HWND, id: i32) {
    match id {
        1 => nova_nota(Some(h)),
        2 => {
            if let Some(n) = nota(h) {
                n.flutua = !n.flutua;
                let _ = SetWindowPos(h, if n.flutua { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                salvar_logo(h);
            }
        }
        3 => {
            if let Some(n) = nota(h) {
                n.translucida = !n.translucida;
                aplicar_alpha(h, n.translucida);
                salvar_logo(h);
            }
        }
        4 => {
            if let Some(n) = nota(h) {
                let r = !n.recolhida;
                aplicar_recolher(h, r);
                salvar_logo(h);
            }
        }
        5 => exportar(h),
        6 => fechar(h),
        10..=15 => mudar_cor(h, (id - 10) as usize),
        _ => {}
    }
}
unsafe fn exportar(h: HWND) {
    let Some(n) = nota(h).cloned() else { return };
    let nome = primeira_linha(&n.texto);
    let nome = if nome.is_empty() { tr_pick("Nota", "Note") } else { nome.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).take(40).collect() };
    if let Some(p) = comum::app2d::pick_file(true, &[(&tr_pick("Texto", "Text"), "*.txt")], Some("txt"), Some(&nome)) {
        let _ = std::fs::write(p, n.texto.replace("\r\n", "\n").replace('\n', "\r\n"));
    }
}
fn primeira_linha(t: &str) -> String {
    t.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

unsafe fn pintar(h: HWND) {
    let Some(n) = nota(h).cloned() else { return };
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut rc = RECT::default();
    let _ = GetClientRect(h, &mut rc);
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, rc.right.max(1), rc.bottom.max(1));
    let velho = SelectObject(mem, bmp);
    let k = dpi(h);
    let top = (TITULO * k) as i32;
    let (fundo, faixa) = (CORES[n.cor].2, CORES[n.cor].3);
    let b = CreateSolidBrush(colorref(fundo));
    FillRect(mem, &rc, b);
    let _ = DeleteObject(b);
    let tr_ = RECT { left: 0, top: 0, right: rc.right, bottom: top };
    if leopard() {
        // Leopard: a faixa com degradê (mais clara em cima) e uma linha embaixo
        let mix = |c: u32, k: f32| -> u32 {
            let ch = |s: u32| ((((c >> s) & 0xFF) as f32) + (255.0 - ((c >> s) & 0xFF) as f32) * k).min(255.0) as u32;
            (ch(16) << 16) | (ch(8) << 8) | ch(0)
        };
        for y in 0..top {
            let t = y as f32 / top.max(1) as f32;
            let c = mix(faixa, 0.45 * (1.0 - t));
            let bb = CreateSolidBrush(colorref(c));
            FillRect(mem, &RECT { left: 0, top: y, right: rc.right, bottom: y + 1 }, bb);
            let _ = DeleteObject(bb);
        }
        let ln = CreateSolidBrush(colorref(0x000000 | ((faixa & 0xFEFEFE) >> 1)));
        FillRect(mem, &RECT { left: 0, top: top - 1, right: rc.right, bottom: top }, ln);
        let _ = DeleteObject(ln);
    } else {
        let bb = CreateSolidBrush(colorref(faixa));
        FillRect(mem, &tr_, bb);
        let _ = DeleteObject(bb);
    }
    // o quadradinho de fechar (esquerda) e o de recolher (direita), como no Stickies do Mac
    let s = (9.0 * k) as i32;
    let y0 = (top - s) / 2;
    let pen = CreatePen(PS_SOLID, 1.max(k as i32), colorref(darker(faixa, 0.45)));
    let vp = SelectObject(mem, pen);
    let vb = SelectObject(mem, GetStockObject(NULL_BRUSH));
    let x0 = (5.0 * k) as i32;
    let _ = Rectangle(mem, x0, y0, x0 + s, y0 + s);
    let x1 = rc.right - (5.0 * k) as i32 - s;
    let _ = Rectangle(mem, x1, y0, x1 + s, y0 + s);
    // dentro do de recolher: um tracinho (recolhida: o quadrado inteiro preenchido)
    let mid = y0 + s / 2;
    let _ = MoveToEx(mem, x1 + 2, mid, None);
    let _ = LineTo(mem, x1 + s - 2, mid);
    SelectObject(mem, vb);
    SelectObject(mem, vp);
    let _ = DeleteObject(pen);
    // recolhida: o começo do texto na faixa
    if n.recolhida {
        fontes_para(GetDpiForWindow(h));
        let vf = SelectObject(mem, a().fonte_titulo);
        SetBkMode(mem, TRANSPARENT);
        SetTextColor(mem, colorref(0x202020));
        let mut t = wz(&primeira_linha(&n.texto));
        let mut r = RECT { left: x0 + s + (6.0 * k) as i32, top: 0, right: x1 - (6.0 * k) as i32, bottom: top };
        let len = t.len() - 1;
        DrawTextW(mem, &mut t[..len], &mut r, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        SelectObject(mem, vf);
    }
    // a alça de redimensionar: três riscos no canto
    if !n.recolhida {
        let pen = CreatePen(PS_SOLID, 1, colorref(darker(fundo, 0.30)));
        let vp = SelectObject(mem, pen);
        for i in 1..=3 {
            let d = (i as f32 * 3.5 * k) as i32;
            let _ = MoveToEx(mem, rc.right - d, rc.bottom - 2, None);
            let _ = LineTo(mem, rc.right - 2, rc.bottom - d);
        }
        SelectObject(mem, vp);
        let _ = DeleteObject(pen);
    }
    let _ = BitBlt(dc, 0, 0, rc.right, rc.bottom, mem, 0, 0, SRCCOPY);
    SelectObject(mem, velho);
    let _ = DeleteObject(bmp);
    let _ = DeleteDC(mem);
    let _ = EndPaint(h, &ps);
}
fn darker(c: u32, k: f32) -> u32 {
    let ch = |s: u32| ((((c >> s) & 0xFF) as f32) * (1.0 - k)) as u32;
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}
unsafe fn guardar_rect(h: HWND) {
    let Some(n) = nota(h) else { return };
    let mut wr = RECT::default();
    let _ = GetWindowRect(h, &mut wr);
    if n.recolhida {
        let alt = n.r.bottom - n.r.top;
        n.r = RECT { left: wr.left, top: wr.top, right: wr.right, bottom: wr.top + alt };
    } else {
        n.r = wr;
    }
}

extern "system" fn edit_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let antigo: WNDPROC = std::mem::transmute(GetWindowLongPtrW(h, GWLP_USERDATA));
        let pai = GetParent(h).unwrap_or_default();
        match m {
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                if ctrl {
                    let k = w.0 as u8;
                    match k {
                        b'N' => {
                            nova_nota(Some(pai));
                            return LRESULT(0);
                        }
                        b'W' => {
                            fechar(pai);
                            return LRESULT(0);
                        }
                        b'A' => {
                            SendMessageW(h, EM_SETSEL, WPARAM(0), LPARAM(-1));
                            return LRESULT(0);
                        }
                        b'1'..=b'6' => {
                            mudar_cor(pai, (k - b'1') as usize);
                            return LRESULT(0);
                        }
                        _ => {}
                    }
                }
            }
            WM_CHAR if w.0 == 1 || w.0 == 14 || w.0 == 23 => return LRESULT(0), // Ctrl+A/N/W não viram caractere
            WM_CONTEXTMENU => {
                let mut p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                if p.x == -1 {
                    let _ = GetCursorPos(&mut p);
                }
                menu(pai, p);
                return LRESULT(0);
            }
            _ => {}
        }
        CallWindowProcW(antigo, h, m, w, l)
    }
}

extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => {
                pintar(h);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCCALCSIZE if w.0 != 0 => return LRESULT(0), // sem moldura do Windows: a borda grossa só serve para redimensionar
            WM_NCHITTEST => {
                let p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                let mut wr = RECT::default();
                let _ = GetWindowRect(h, &mut wr);
                let k = dpi(h);
                let b = (6.0 * k) as i32;
                let rec = nota(h).map(|n| n.recolhida).unwrap_or(false);
                let (x, y) = (p.x - wr.left, p.y - wr.top);
                let (w_, h_) = (wr.right - wr.left, wr.bottom - wr.top);
                if !rec {
                    if x >= w_ - (14.0 * k) as i32 && y >= h_ - (14.0 * k) as i32 {
                        return LRESULT(HTBOTTOMRIGHT as isize);
                    }
                    if y >= h_ - b {
                        return LRESULT(HTBOTTOM as isize);
                    }
                }
                if x >= w_ - b && y > (TITULO * k) as i32 {
                    return LRESULT(HTRIGHT as isize);
                }
                if x < b && y > (TITULO * k) as i32 {
                    return LRESULT(HTLEFT as isize);
                }
                if y < (TITULO * k) as i32 {
                    let s = (9.0 * k) as i32 + (8.0 * k) as i32;
                    if x < s || x > w_ - s {
                        return LRESULT(HTCLIENT as isize); // os quadradinhos
                    }
                    return LRESULT(HTCAPTION as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
            WM_NCLBUTTONDBLCLK if w.0 == HTCAPTION as usize => {
                acao(h, 4);
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let k = dpi(h);
                let (x, y) = (get_x_lparam(l), get_y_lparam(l));
                let top = (TITULO * k) as i32;
                if y < top {
                    let mut rc = RECT::default();
                    let _ = GetClientRect(h, &mut rc);
                    let s = (9.0 * k) as i32 + (8.0 * k) as i32;
                    if x < s {
                        fechar(h);
                    } else if x > rc.right - s {
                        acao(h, 4);
                    }
                }
                return LRESULT(0);
            }
            WM_NCRBUTTONUP | WM_RBUTTONUP => {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                menu(h, p);
                return LRESULT(0);
            }
            WM_ACTIVATE => {
                if loword(w.0) != WA_INACTIVE as u32 {
                    if let Some(n) = nota(h) {
                        if !n.recolhida {
                            let _ = SetFocus(n.edit);
                        }
                    }
                }
            }
            WM_SIZE => {
                if let Some(n) = nota(h) {
                    if !n.recolhida {
                        layout(h);
                    }
                }
                let _ = InvalidateRect(h, None, false);
            }
            WM_EXITSIZEMOVE => {
                guardar_rect(h);
                salvar_logo(h);
            }
            WM_GETMINMAXINFO => {
                let mm = &mut *(l.0 as *mut MINMAXINFO);
                let k = dpi(h);
                mm.ptMinTrackSize = POINT { x: (120.0 * k) as i32, y: (TITULO * k) as i32 + 2 };
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, HWND::default(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                fontes_para(hiword(w.0));
                if let Some(n) = nota(h) {
                    SendMessageW(n.edit, WM_SETFONT, WPARAM(a().fonte.0 as usize), LPARAM(1));
                }
                return LRESULT(0);
            }
            WM_CTLCOLOREDIT => {
                if let Some(n) = nota(h) {
                    let dc = HDC(w.0 as *mut c_void);
                    SetBkColor(dc, colorref(CORES[n.cor].2));
                    SetTextColor(dc, colorref(0x1D1D1F));
                    return LRESULT(n.brush.0 as isize);
                }
            }
            WM_COMMAND if hiword(w.0) == EN_CHANGE as u32 => {
                if let Some(n) = nota(h) {
                    let len = GetWindowTextLengthW(n.edit);
                    let mut buf = vec![0u16; len as usize + 1];
                    let got = GetWindowTextW(n.edit, &mut buf);
                    n.texto = String::from_utf16_lossy(&buf[..got as usize]);
                }
                salvar_logo(h);
            }
            WM_TIMER if w.0 == T_SALVAR => {
                let _ = KillTimer(h, T_SALVAR);
                guardar_rect(h);
                salvar();
                return LRESULT(0);
            }
            WM_NOVA => {
                for n in a().notas.clone() {
                    let _ = ShowWindow(n.hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(n.hwnd, if n.flutua { HWND_TOPMOST } else { HWND_TOP }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                if w.0 == 1 {
                    nova_nota(None);
                } else {
                    let _ = SetForegroundWindow(h);
                }
                return LRESULT(0);
            }
            WM_ENDSESSION | WM_CLOSE => {
                for n in a().notas.clone() {
                    guardar_rect(n.hwnd);
                }
                salvar();
                if m == WM_CLOSE {
                    PostQuitMessage(0);
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w, l)
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // já aberto: as notas vêm para a frente (--nova: e uma nota nova)
        let nova = tem_arg("--nova");
        if let Some(outro) = find_window(CLS) {
            let _ = PostMessageW(outro, WM_NOVA, WPARAM(nova as usize), LPARAM(0));
            let mut pid = 0;
            GetWindowThreadProcessId(outro, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            return;
        }
        *A.get() = Some(App { notas: Vec::new(), prox: 1, arquivo: data_path("notinhas.txt"), fonte: HFONT::default(), fonte_dpi: 0, fonte_titulo: HFONT::default() });
        if let Some(p) = arg_valor("--dados") {
            a().arquivo = p.into(); // teste sem tocar nas notas do usuário
        }
        let hi = GetModuleHandleW(None).unwrap_or_default();
        let cls = wz(CLS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc_),
            hInstance: hi.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            hIcon: LoadIconW(hi, PCWSTR(1 as *const u16)).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let salvas = carregar();
        if salvas.is_empty() {
            // primeira vez: uma nota de boas-vindas, como o Mac
            let mut wa = RECT::default();
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            let (x, y) = (wa.left + 140, wa.top + 100);
            criar(Nota { id: 1, hwnd: HWND::default(), edit: HWND::default(), r: RECT { left: x, top: y, right: x + 300, bottom: y + 260 }, cor: 0, recolhida: false, flutua: false, translucida: false, texto: boas_vindas(), brush: HBRUSH::default() });
            a().prox = 2;
            salvar();
        } else {
            for n in salvas {
                a().prox = a().prox.max(n.id + 1);
                criar(n);
            }
        }
        if nova {
            nova_nota(None);
        }
        if let Some(n) = a().notas.last() {
            let _ = SetForegroundWindow(n.hwnd);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for n in a().notas.clone() {
            guardar_rect(n.hwnd);
        }
        salvar();
    }
}
