//! WacOSControlesTeste: um diálogo (#32770) e uma janela comum com todos os controles comuns do Windows, para ver o
//! desenho do Mac da WacOSWindow.dll (janelas/src/controles*.rs) sem tocar nos programas da pessoa. Carrega a DLL
//! indicada, chama a entrada de teste WacOSControlesTeste(janela, tema, escuro, destaque) e grava uma foto
//! (PrintWindow) por tema em PNG.
//!   WacOSControlesTeste.exe --dll=C:\...\WacOSWindow.dll --saida=C:\pasta
//! Sem --dll: só as fotos "antes" (desenho do Windows).
#![windows_subsystem = "windows"]
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
use comum::windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use comum::windows::Win32::UI::Controls::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::{pc, wz};

type Teste = unsafe extern "system" fn(HWND, u32, BOOL, u32) -> BOOL;

fn send(h: HWND, m: u32, w_: usize, l: isize) -> isize {
    unsafe { SendMessageW(h, m, WPARAM(w_), LPARAM(l)).0 }
}
struct Fab {
    pai: HWND,
    k: f32,
    fonte: HFONT,
}
impl Fab {
    fn ctl(&self, cls: &str, txt: &str, st: u32, ex: u32, x: i32, y: i32, w_: i32, h: i32, id: i32) -> HWND {
        let (c, t) = (wz(cls), wz(txt));
        let k = self.k;
        unsafe {
            let h = CreateWindowExW(
                WINDOW_EX_STYLE(ex),
                pc(&c),
                pc(&t),
                WINDOW_STYLE(st | WS_CHILD.0 | WS_VISIBLE.0),
                (x as f32 * k) as i32,
                (y as f32 * k) as i32,
                (w_ as f32 * k) as i32,
                (h as f32 * k) as i32,
                self.pai,
                HMENU(id as isize as *mut _),
                inst(),
                None,
            )
            .unwrap_or_default();
            send(h, WM_SETFONT, self.fonte.0 as usize, 1);
            h
        }
    }
}
fn inst() -> HINSTANCE {
    HINSTANCE(unsafe { GetModuleHandleW(None) }.unwrap_or_default().0)
}
fn wstr(s: &str) -> Vec<u16> {
    wz(s)
}

/// todos os controles dentro de `pai`
fn povoar(pai: HWND, fonte: HFONT) {
    let k = unsafe { GetDpiForWindow(pai) } as f32 / 96.0;
    let f = Fab { pai, k, fonte };
    unsafe {
        // botões
        f.ctl("Button", "Botões", 7, 0, 10, 8, 250, 196, 100);
        f.ctl("Button", "Normal", 0, 0, 22, 30, 110, 28, 101);
        let sp = f.ctl("Button", "Dividido", 0xC, 0, 138, 30, 110, 28, 102);
        let _ = sp;
        let cl = f.ctl("Button", "Link de comando", 0xE, 0, 22, 64, 226, 50, 103);
        let nota = wstr("A nota fica embaixo, menor");
        send(cl, 0x1609, 0, nota.as_ptr() as isize); // BCM_SETNOTE
        let c1 = f.ctl("Button", "Marcada", 3, 0, 22, 120, 110, 22, 104);
        send(c1, 0xF1, 1, 0);
        f.ctl("Button", "Desmarcada", 3, 0, 138, 120, 110, 22, 105);
        let c3 = f.ctl("Button", "Indeterminada", 6, 0, 22, 146, 120, 22, 106);
        send(c3, 0xF1, 2, 0);
        let r1 = f.ctl("Button", "Rádio ligado", 9, 0, 22, 172, 110, 22, 107);
        send(r1, 0xF1, 1, 0);
        f.ctl("Button", "Rádio", 9, 0, 138, 172, 100, 22, 108);
        // campos
        f.ctl("Static", "Campo:", 0, 0, 272, 14, 70, 18, 120);
        let ed = f.ctl("Edit", "Texto com foco", ES_AUTOHSCROLL as u32 | WS_TABSTOP.0, WS_EX_CLIENTEDGE.0, 344, 10, 190, 24, 121);
        f.ctl("Edit", "senha", ES_PASSWORD as u32, WS_EX_CLIENTEDGE.0, 344, 40, 190, 24, 122);
        f.ctl("Edit", "Só leitura", ES_READONLY as u32, WS_EX_CLIENTEDGE.0, 344, 70, 190, 24, 123);
        let longo = (1..=30).map(|i| format!("Linha {i} do campo de várias linhas")).collect::<Vec<_>>().join("\r\n");
        f.ctl("Edit", &longo, (ES_MULTILINE | ES_AUTOVSCROLL) as u32 | WS_VSCROLL.0, WS_EX_CLIENTEDGE.0, 272, 100, 262, 70, 124);
        let _ = LoadLibraryW(w!("Msftedit.dll"));
        f.ctl("RICHEDIT50W", "RichEdit: só a borda muda", 0, WS_EX_CLIENTEDGE.0, 272, 176, 262, 28, 125);
        // menus suspensos
        let cb = f.ctl("ComboBox", "", 3 | WS_VSCROLL.0, 0, 548, 10, 200, 200, 130);
        for t in ["Pop-up do Mac", "Segundo", "Terceiro"] {
            let s = wstr(t);
            send(cb, 0x143, 0, s.as_ptr() as isize); // CB_ADDSTRING
        }
        send(cb, 0x14E, 0, 0);
        let ce = f.ctl("ComboBox", "", 2 | WS_VSCROLL.0, 0, 548, 42, 200, 200, 131);
        for t in ["Editável", "Outro"] {
            let s = wstr(t);
            send(ce, 0x143, 0, s.as_ptr() as isize);
        }
        send(ce, 0x14E, 0, 0);
        let cx = f.ctl("ComboBoxEx32", "", 3 | WS_VSCROLL.0, 0, 548, 74, 200, 200, 132);
        #[repr(C)]
        struct Cbe {
            mask: u32,
            item: isize,
            text: *const u16,
            cch: i32,
            a: [i32; 4],
            lp: isize,
        }
        for (i, t) in ["ComboBoxEx", "Dois"].iter().enumerate() {
            let s = wstr(t);
            let it = Cbe { mask: 1, item: i as isize, text: s.as_ptr(), cch: 0, a: [0; 4], lp: 0 };
            send(cx, 0x40B, 0, &it as *const _ as isize); // CBEM_INSERTITEMW
        }
        send(cx, 0x14E, 0, 0);
        // lista
        let lb = f.ctl("ListBox", "", 1 | WS_VSCROLL.0, WS_EX_CLIENTEDGE.0, 548, 108, 200, 96, 133);
        for i in 1..=12 {
            let s = wstr(&format!("Item {i} da lista"));
            send(lb, 0x180, 0, s.as_ptr() as isize); // LB_ADDSTRING
        }
        send(lb, 0x186, 2, 0);
        // abas
        let tab = f.ctl("SysTabControl32", "", 0, 0, 10, 212, 360, 120, 140);
        for (i, t) in ["Geral", "Avançado", "Sobre"].iter().enumerate() {
            let s = wstr(t);
            #[repr(C)]
            struct Tci {
                mask: u32,
                st: u32,
                sm: u32,
                text: *const u16,
                cch: i32,
                img: i32,
                lp: isize,
            }
            let it = Tci { mask: 1, st: 0, sm: 0, text: s.as_ptr(), cch: 0, img: -1, lp: 0 };
            send(tab, 0x133E, i, &it as *const _ as isize); // TCM_INSERTITEMW
        }
        let trk = f.ctl("msctls_trackbar32", "", 0, 0, 26, 262, 200, 30, 141);
        send(trk, 0x406, 1, 100 << 16); // TBM_SETRANGE
        send(trk, 0x405, 1, 60); // TBM_SETPOS
        let pb = f.ctl("msctls_progress32", "", 0, 0, 26, 300, 200, 14, 142);
        send(pb, 0x402, 60, 0);
        f.ctl("msctls_progress32", "", 8, 0, 236, 300, 120, 14, 143);
        let buddy = f.ctl("Edit", "5", ES_NUMBER as u32, WS_EX_CLIENTEDGE.0, 236, 262, 70, 24, 144);
        let ud = f.ctl("msctls_updown32", "", 0x2 | 0x4 | 0x20, 0, 0, 0, 0, 0, 145); // UDS_SETBUDDYINT|ALIGNRIGHT|ARROWKEYS
        send(ud, 0x469, buddy.0 as usize, 0); // UDM_SETBUDDY
        let _ = ud;
        // lista em colunas
        let lv = f.ctl("SysListView32", "", 1 | 0x8 | WS_TABSTOP.0, WS_EX_CLIENTEDGE.0, 380, 212, 368, 120, 150); // LVS_REPORT|LVS_SHOWSELALWAYS
        send(lv, 0x1036, 0x21, 0x21); // grade + linha inteira
        #[repr(C)]
        struct Col {
            mask: u32,
            fmt: i32,
            cx: i32,
            text: *const u16,
            cch: i32,
            sub: i32,
            img: i32,
            order: i32,
            a: [i32; 3],
        }
        for (i, t) in ["Nome", "Tamanho", "Tipo"].iter().enumerate() {
            let s = wstr(t);
            let c = Col { mask: 0x1 | 0x2 | 0x4, fmt: 0, cx: (110.0 * k) as i32, text: s.as_ptr(), cch: 0, sub: 0, img: 0, order: 0, a: [0; 3] };
            send(lv, 0x1061, i, &c as *const _ as isize); // LVM_INSERTCOLUMNW
        }
        #[repr(C)]
        struct Lvi {
            mask: u32,
            item: i32,
            sub: i32,
            state: u32,
            sm: u32,
            text: *const u16,
            cch: i32,
            img: i32,
            lp: isize,
            indent: i32,
            gid: i32,
            ccol: u32,
            cols: *const i32,
            fmt: *const i32,
            gis: i32,
        }
        for i in 0..8 {
            for (j, t) in [format!("Arquivo {i}.txt"), format!("{} KB", i * 12 + 3), "Documento".to_string()].iter().enumerate() {
                let s = wstr(t);
                let it = Lvi { mask: 1, item: i, sub: j as i32, state: 0, sm: 0, text: s.as_ptr(), cch: 0, img: 0, lp: 0, indent: 0, gid: 0, ccol: 0, cols: std::ptr::null(), fmt: std::ptr::null(), gis: 0 };
                send(lv, if j == 0 { 0x104D } else { 0x1074 }, 0, &it as *const _ as isize); // LVM_INSERTITEMW / LVM_SETITEMTEXTW
            }
        }
        let sel = Lvi { mask: 8, item: 1, sub: 0, state: 3, sm: 3, text: std::ptr::null(), cch: 0, img: 0, lp: 0, indent: 0, gid: 0, ccol: 0, cols: std::ptr::null(), fmt: std::ptr::null(), gis: 0 };
        send(lv, 0x102B, 1, &sel as *const _ as isize); // LVM_SETITEMSTATE
        // árvore
        let tv = f.ctl("SysTreeView32", "", 0x1 | 0x2 | 0x4 | 0x20, WS_EX_CLIENTEDGE.0, 10, 340, 220, 130, 151); // botões, linhas, na raiz, mostrar seleção
        #[repr(C)]
        struct Tvi {
            parent: isize,
            after: isize,
            mask: u32,
            item: isize,
            state: u32,
            sm: u32,
            text: *const u16,
            cch: i32,
            img: i32,
            simg: i32,
            ch: i32,
            lp: isize,
        }
        let ins = |pai: isize, t: &str| -> isize {
            let s = wstr(t);
            let it = Tvi { parent: pai, after: -0xFFFE, mask: 1, item: 0, state: 0, sm: 0, text: s.as_ptr(), cch: 0, img: 0, simg: 0, ch: 0, lp: 0 };
            send(tv, 0x1132, 0, &it as *const _ as isize) // TVM_INSERTITEMW
        };
        let a = ins(0, "Documentos");
        let b = ins(a, "Projetos");
        ins(b, "WacOS");
        ins(a, "Fotos");
        let c = ins(0, "Música");
        ins(c, "Álbuns");
        ins(0, "Downloads");
        send(tv, 0x1102, 2, a); // TVM_EXPAND
        send(tv, 0x110B, 9, b); // TVM_SELECTITEM caret
        // barra de rolagem solta, data, calendário, link, atalho
        let sb = f.ctl("ScrollBar", "", 0, 0, 240, 344, 130, 16, 160);
        let si = SCROLLINFO { cbSize: std::mem::size_of::<SCROLLINFO>() as u32, fMask: SIF_ALL, nMin: 0, nMax: 100, nPage: 25, nPos: 30, nTrackPos: 0 };
        send(sb, 0xE9, 1, &si as *const _ as isize);
        f.ctl("SysDateTimePick32", "", 0, 0, 240, 368, 130, 26, 161);
        f.ctl("SysMonthCal32", "", 0, 0, 380, 340, 230, 160, 162);
        f.ctl("SysLink", "Um <a>link do SysLink</a> no texto", 0, 0, 618, 340, 130, 40, 163);
        f.ctl("msctls_hotkey32", "", 0, WS_EX_CLIENTEDGE.0, 618, 384, 130, 24, 164);
        f.ctl("Static", "", 0x10, 0, 240, 404, 130, 2, 165); // SS_ETCHEDHORZ
        // barra de ferramentas (sem se ajustar ao pai)
        let tb = f.ctl("ToolbarWindow32", "", 0x800 | 0x1000 | 0x4 | 0x8 | 0x40, 0, 240, 412, 135, 30, 170); // FLAT|LIST|CCS_NORESIZE|NOPARENTALIGN|NODIVIDER
        send(tb, 0x41E, 32, 0); // TB_BUTTONSTRUCTSIZE
        send(tb, 0x430, 0, 0); // TB_SETIMAGELIST null
        #[repr(C)]
        struct Tbb {
            bmp: i32,
            cmd: i32,
            st: u8,
            sty: u8,
            res: [u8; 6],
            data: usize,
            s: isize,
        }
        let ss = [wstr("Abrir"), wstr("Salvar"), wstr("Ver")];
        let bs: Vec<Tbb> = ss.iter().enumerate().map(|(i, s)| Tbb { bmp: -2, cmd: 200 + i as i32, st: 4 | if i == 2 { 1 } else { 0 }, sty: 0x10 | 0x40 | if i == 2 { 2 } else { 0 }, res: [0; 6], data: 0, s: s.as_ptr() as isize }).collect();
        send(tb, 0x444, bs.len(), bs.as_ptr() as isize); // TB_ADDBUTTONSW
        send(tb, 0x421, 0, 0); // TB_AUTOSIZE
        // barra de status
        let st = f.ctl("msctls_statusbar32", "", 0, 0, 0, 0, 0, 0, 180);
        let partes = [(260.0 * k) as i32, (520.0 * k) as i32, -1];
        send(st, 0x404, 3, partes.as_ptr() as isize); // SB_SETPARTS
        for (i, t) in ["Pronto", "\t12 itens", "\t\t1,2 GB livres"].iter().enumerate() {
            let s = wstr(t);
            send(st, 0x40B, i, s.as_ptr() as isize); // SB_SETTEXTW
        }
        // OK à esquerda do Cancelar (como no Windows): o Mac troca
        f.ctl("Button", "OK", 1 | WS_TABSTOP.0, 0, 618, 448, 62, 26, 1);
        f.ctl("Button", "Cancelar", WS_TABSTOP.0, 0, 686, 448, 62, 26, 2);
        send(pai, 0x401, 1, 0); // DM_SETDEFID: OK é o padrão
        let _ = SetFocus(ed);
    }
}

unsafe extern "system" fn dlg_proc(_: HWND, m: u32, _: WPARAM, _: LPARAM) -> isize {
    (m == WM_INITDIALOG) as isize
}
unsafe extern "system" fn win_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w_, l)
}

fn bombear(ms: u32) {
    unsafe {
        let fim = comum::windows::Win32::System::SystemInformation::GetTickCount().wrapping_add(ms);
        loop {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if comum::windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(fim) < 0x8000_0000 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

/// PNG sem compressão (blocos "stored" do zlib): não precisa de nada além da std
fn png(path: &std::path::Path, w_: u32, h: u32, bgra: &[u8]) {
    fn crc(d: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in d {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            }
        }
        !c
    }
    fn chunk(o: &mut Vec<u8>, t: &[u8], d: &[u8]) {
        o.extend((d.len() as u32).to_be_bytes());
        let mut x = t.to_vec();
        x.extend(d);
        o.extend(&x);
        o.extend(crc(&x).to_be_bytes());
    }
    let mut raw = Vec::with_capacity((w_ * 3 + 1) as usize * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        for x in 0..w_ as usize {
            let i = (y * w_ as usize + x) * 4;
            raw.extend([bgra[i + 2], bgra[i + 1], bgra[i]]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    let blocos: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, bl) in blocos.iter().enumerate() {
        z.push((i + 1 == blocos.len()) as u8);
        z.extend((bl.len() as u16).to_le_bytes());
        z.extend((!(bl.len() as u16)).to_le_bytes());
        z.extend(*bl);
    }
    z.extend(((b << 16) | a).to_be_bytes());
    let mut o = vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10];
    let mut ihdr = Vec::new();
    ihdr.extend(w_.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(&mut o, b"IHDR", &ihdr);
    chunk(&mut o, b"IDAT", &z);
    chunk(&mut o, b"IEND", &[]);
    let _ = std::fs::write(path, o);
}

fn foto(h: HWND, path: &std::path::Path) {
    unsafe {
        let _ = RedrawWindow(h, None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME | RDW_UPDATENOW);
        bombear(400);
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let (w_, hh) = (r.right - r.left, r.bottom - r.top);
        let tela = GetDC(None);
        let mem = CreateCompatibleDC(tela);
        let bmp = CreateCompatibleBitmap(tela, w_, hh);
        let old = SelectObject(mem, bmp);
        let _ = PrintWindow(h, mem, PRINT_WINDOW_FLAGS(2)); // PW_RENDERFULLCONTENT
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut px = vec![0u8; (w_ * hh * 4) as usize];
        SelectObject(mem, old);
        GetDIBits(mem, bmp, 0, hh as u32, Some(px.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, tela);
        png(path, w_ as u32, hh as u32, &px);
    }
}

fn main() {
    let arg = |n: &str| std::env::args().find_map(|a| a.strip_prefix(&format!("--{n}=")).map(|s| s.trim_matches('"').to_string()));
    let saida = std::path::PathBuf::from(arg("saida").unwrap_or_else(|| ".".into()));
    let _ = std::fs::create_dir_all(&saida);
    unsafe {
        let icc = INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_WIN95_CLASSES | ICC_DATE_CLASSES | ICC_USEREX_CLASSES | ICC_LINK_CLASS | ICC_BAR_CLASSES | ICC_PROGRESS_CLASS | ICC_HOTKEY_CLASS | ICC_STANDARD_CLASSES };
        let _ = InitCommonControlsEx(&icc);
        let teste: Option<Teste> = arg("dll").and_then(|d| {
            let dw = wz(&d);
            let m = LoadLibraryW(pc(&dw)).ok()?;
            GetProcAddress(m, s!("WacOSControlesTeste")).map(|p| std::mem::transmute::<_, Teste>(p))
        });
        // diálogo de verdade (#32770), por um modelo na memória sem itens: os controles entram depois
        let mut t: Vec<u16> = Vec::new();
        let st = (WS_POPUP | WS_CAPTION | WS_SYSMENU).0 | DS_SETFONT as u32 | DS_MODALFRAME as u32;
        t.extend([st as u16, (st >> 16) as u16, 0, 0, 0, 0, 0, 0, 0]); // estilo, estilo estendido, itens, x, y, cx, cy
        let (x0, y0) = (-4000i32, 60i32);
        let _ = (x0, y0);
        t.extend([0u16, 0u16]); // menu, classe
        t.extend(wz("Controles do Mac"));
        t.push(9);
        t.extend(wz("Segoe UI"));
        let dlg = CreateDialogIndirectParamW(inst(), t.as_ptr() as *const DLGTEMPLATE, None, Some(dlg_proc), LPARAM(0)).unwrap_or_default();
        let k = GetDpiForWindow(dlg) as f32 / 96.0;
        let fonte = HFONT(send(dlg, WM_GETFONT, 0, 0) as *mut _);
        let fora = arg("visivel").is_none();
        let px = if fora { -4000 } else { 40 };
        let _ = SetWindowPos(dlg, None, px, 60, (770.0 * k) as i32, (540.0 * k) as i32, SWP_NOZORDER | SWP_NOACTIVATE);
        povoar(dlg, fonte);
        // a janela comum (classe própria, fundo de botão)
        let cls = w!("ControlesTesteJanela");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(win_proc), hInstance: inst(), lpszClassName: cls, hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut _), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        let win = CreateWindowExW(WINDOW_EX_STYLE(0), cls, w!("Janela comum"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, px, 60, (770.0 * k) as i32, (560.0 * k) as i32, None, None, None, None).unwrap_or_default();
        povoar(win, fonte);
        let _ = ShowWindow(dlg, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(win, SW_SHOWNOACTIVATE);
        // fora da tela (o diálogo se recentraliza ao aparecer): as fotos vêm do DWM, a pessoa não vê a janela
        for w in [dlg, win] {
            let _ = SetWindowPos(w, None, px, 60, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        bombear(600);
        foto(dlg, &saida.join("dialogo-antes.png"));
        foto(win, &saida.join("janela-antes.png"));
        if let Some(f) = teste {
            let laranja = 0xF7 | 0x82 << 8 | 0x1B << 16;
            let casos: [(&str, u32, bool, u32); 9] = [
                ("tahoe-claro", 1, false, u32::MAX),
                ("tahoe-escuro", 1, true, u32::MAX),
                ("goldengate-claro", 5, false, u32::MAX),
                ("sequoia-claro", 2, false, u32::MAX),
                ("sequoia-escuro", 2, true, u32::MAX),
                ("sequoia-laranja", 2, false, laranja),
                ("leopard", 3, false, u32::MAX),
                ("system1", 4, false, u32::MAX),
                ("tahoe-escuro-laranja", 1, true, laranja),
            ];
            for (nome, tema, escuro, dest) in casos {
                let _ = f(dlg, 0, FALSE, 0);
                let _ = f(dlg, tema, escuro.into(), dest);
                foto(dlg, &saida.join(format!("dialogo-{nome}.png")));
                if std::env::var_os("CONTROLES_DEPURA").is_some() {
                    // a fonte que o campo ficou (para conferir a troca pela SF Pro)
                    let mut lf = LOGFONTW::default();
                    let st = GetDlgItem(dlg, 120).unwrap_or_default();
                    let hf = send(st, WM_GETFONT, 0, 0);
                    let n = GetObjectW(HGDIOBJ(hf as *mut _), std::mem::size_of::<LOGFONTW>() as i32, Some(&mut lf as *mut _ as *mut _));
                    let face = String::from_utf16_lossy(&lf.lfFaceName).trim_end_matches('\0').to_string();
                    let _ = std::fs::write(saida.join(format!("fonte-{nome}.txt")), format!("n={n} h={} w={} wt={} cs={} face={face} hf={hf:x}", lf.lfHeight, lf.lfWidth, lf.lfWeight, lf.lfCharSet.0));
                }
            }
            for (nome, tema) in [("tahoe", 1u32), ("sequoia", 2), ("leopard", 3), ("system1", 4)] {
                let _ = f(win, 0, FALSE, 0);
                let _ = f(win, tema, FALSE, u32::MAX);
                foto(win, &saida.join(format!("janela-{nome}.png")));
            }
            // desligar: tudo volta ao desenho do Windows
            let _ = f(dlg, 0, FALSE, 0);
            let _ = f(win, 0, FALSE, 0);
            foto(dlg, &saida.join("dialogo-desfeito.png"));
            foto(win, &saida.join("janela-desfeita.png"));
        }
        let _ = DestroyWindow(win);
        let _ = DestroyWindow(dlg);
    }
}
