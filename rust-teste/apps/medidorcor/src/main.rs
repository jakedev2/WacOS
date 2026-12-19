//! Medidor de Cor Digital (Digital Color Meter): a lupa mostra os pixels em volta do ponteiro, ampliados, e os valores
//! de vermelho, verde e azul da média dentro da abertura (o quadradinho do meio). Como no Mac: o controle "Tamanho da
//! abertura" embaixo da lupa, o menu dos valores (decimal, hexadecimal, porcentagem), Ctrl+L trava a posição e
//! Ctrl+Shift+C copia a cor como texto.
//!
//! Por tema: o Leopard tem o corpo de metal e o menu "RGB como valor real, 8 bits"; os outros o fundo da janela e o
//! menu "Mostrar valores nativos" do macOS de hoje.
#![windows_subsystem = "windows"]

use comum::app2d::{self, *};
use comum::ctxmenu::{self, Item};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const T_LER: usize = 1;
/// pixels da tela que a lupa mostra (lado); a lupa tem LUPA DIP, então cada pixel vira LUPA/CAMPO DIP
const CAMPO: i32 = 19;
const LUPA: f32 = 152.0;

#[derive(Clone, Copy, PartialEq)]
enum Formato {
    Decimal,
    Hex,
    Porcento,
}

struct St {
    px: Vec<u8>, // CAMPO x CAMPO, BGRA
    pos: POINT,
    travado: bool,
    abertura: i32, // 1..=CAMPO, ímpar
    formato: Formato,
    media: (u8, u8, u8),
    arrastando: bool,
    hits: Vec<(i32, RectF)>,
    fmt_val: Option<IDWriteTextFormat>,
    fmt_rot: Option<IDWriteTextFormat>,
    fmt_peq: Option<IDWriteTextFormat>,
    fmt_menu: Option<IDWriteTextFormat>,
}
static A: Global<Option<St>> = Global::new(None);
fn a() -> &'static mut St {
    A.get().as_mut().unwrap()
}

fn leo() -> bool {
    comum::leopard::on()
}

/// lê CAMPO x CAMPO pixels da tela em volta do ponteiro (ou da posição travada)
fn ler() {
    unsafe {
        if !a().travado {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            a().pos = p;
        }
        let p = a().pos;
        let tela = GetDC(None);
        let mem = CreateCompatibleDC(tela);
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: CAMPO, biHeight: -CAMPO, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        if let Ok(dib) = CreateDIBSection(tela, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let velho = SelectObject(mem, dib);
            let _ = BitBlt(mem, 0, 0, CAMPO, CAMPO, tela, p.x - CAMPO / 2, p.y - CAMPO / 2, SRCCOPY | CAPTUREBLT);
            let _ = GdiFlush();
            let n = (CAMPO * CAMPO * 4) as usize;
            a().px = std::slice::from_raw_parts(bits as *const u8, n).to_vec();
            for i in 0..(CAMPO * CAMPO) as usize {
                a().px[i * 4 + 3] = 255;
            }
            SelectObject(mem, velho);
            let _ = DeleteObject(dib);
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, tela);
        // a média dentro da abertura
        let ab = a().abertura;
        let (c0, c1) = (CAMPO / 2 - ab / 2, CAMPO / 2 + ab / 2);
        let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
        for y in c0..=c1 {
            for x in c0..=c1 {
                let i = ((y * CAMPO + x) * 4) as usize;
                if i + 2 < a().px.len() {
                    b += a().px[i] as u32;
                    g += a().px[i + 1] as u32;
                    r += a().px[i + 2] as u32;
                    n += 1;
                }
            }
        }
        if n > 0 {
            a().media = ((r / n) as u8, (g / n) as u8, (b / n) as u8);
        }
    }
}

fn valor(v: u8) -> String {
    match a().formato {
        Formato::Decimal => v.to_string(),
        Formato::Hex => format!("{v:02X}"),
        Formato::Porcento => format!("{:.1}%", v as f32 / 255.0 * 100.0),
    }
}
fn texto_cor() -> String {
    let (r, g, b) = a().media;
    match a().formato {
        Formato::Hex => format!("#{r:02X}{g:02X}{b:02X}"),
        Formato::Porcento => format!("{:.1}% {:.1}% {:.1}%", r as f32 / 2.55, g as f32 / 2.55, b as f32 / 2.55),
        Formato::Decimal => format!("{r} {g} {b}"),
    }
}
fn nome_menu() -> String {
    if leo() {
        return match a().formato {
            Formato::Decimal => tr_pick("RGB como valor real, 8 bits", "RGB As Actual Value, 8-bit"),
            Formato::Hex => tr_pick("RGB como valor hexadecimal, 8 bits", "RGB As Hex Value, 8-bit"),
            Formato::Porcento => tr_pick("RGB como porcentagem", "RGB As Percentage"),
        };
    }
    match a().formato {
        Formato::Decimal => tr_pick("Mostrar valores nativos", "Display native values"),
        Formato::Hex => tr_pick("Mostrar em hexadecimal", "Display as hexadecimal"),
        Formato::Porcento => tr_pick("Mostrar em porcentagem", "Display as percentage"),
    }
}

fn r_lupa() -> RectF {
    rf(16.0, 16.0, 16.0 + LUPA, 16.0 + LUPA)
}
fn r_slider() -> RectF {
    rf(16.0, 16.0 + LUPA + 18.0, 16.0 + LUPA, 16.0 + LUPA + 22.0)
}

fn paint() {
    if !begin_paint() {
        return;
    }
    a().hits.clear();
    let dark = dark();
    let sz = size();
    let leo = leo();
    let tinta = if dark { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let cinza = if dark { rgb(152, 152, 157, 1.0) } else { rgb(110, 110, 115, 1.0) };
    if leo {
        unsafe { comum::leopard::metal(app2d::rt(), rf(0.0, 0.0, sz.width, sz.height), true, dark, false, 0.0) };
    } else {
        clear(if dark { rgb(40, 40, 42, 1.0) } else { rgb(236, 236, 236, 1.0) });
    }
    // a lupa: os pixels ampliados sem suavizar, com a borda funda
    let lr = r_lupa();
    unsafe {
        let rt = app2d::rt();
        if a().px.len() == (CAMPO * CAMPO * 4) as usize {
            let props = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0 };
            if let Ok(bmp) = rt.CreateBitmap(D2D_SIZE_U { width: CAMPO as u32, height: CAMPO as u32 }, Some(a().px.as_ptr() as *const _), (CAMPO * 4) as u32, &props) {
                rt.DrawBitmap(&bmp, Some(&lr), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            }
        }
    }
    stroke_rect(lr, if dark { rgb(0, 0, 0, 0.8) } else { rgb(0, 0, 0, 0.45) }, 0.0, 1.0);
    // a abertura: o quadrado do meio (preto e branco, para aparecer em qualquer cor)
    let cel = LUPA / CAMPO as f32;
    let ab = a().abertura as f32;
    let c = pt(lr.left + LUPA / 2.0, lr.top + LUPA / 2.0);
    let q = rf(c.x - ab * cel / 2.0, c.y - ab * cel / 2.0, c.x + ab * cel / 2.0, c.y + ab * cel / 2.0);
    stroke_rect(inflate(q, 1.0), rgb(0, 0, 0, 0.9), 0.0, 1.0);
    stroke_rect(q, rgb(255, 255, 255, 0.95), 0.0, 1.0);
    // o controle "Tamanho da abertura"
    let sr = r_slider();
    fill(sr, if dark { rgb(255, 255, 255, 0.18) } else { rgb(0, 0, 0, 0.14) }, 2.0);
    let f = (a().abertura - 1) as f32 / (CAMPO - 1) as f32;
    let kx = sr.left + (sr.right - sr.left) * f;
    let azul = if leo { rgb(84, 135, 207, 1.0) } else { kit::destaque() };
    fill(rf(sr.left, sr.top, kx, sr.bottom), azul, 2.0);
    circle(pt(kx, (sr.top + sr.bottom) / 2.0), 8.0, rgb(255, 255, 255, 1.0), true, 1.0);
    circle(pt(kx, (sr.top + sr.bottom) / 2.0), 8.0, rgb(0, 0, 0, 0.25), false, 0.75);
    a().hits.push((2, inflate(sr, 10.0)));
    text(&tr_pick("Tamanho da abertura", "Aperture Size"), a().fmt_peq.as_ref().unwrap(), rf(sr.left, sr.bottom + 8.0, sr.right, sr.bottom + 24.0), cinza);
    // à direita: o menu dos valores, a amostra e R G B
    let x0 = lr.right + 22.0;
    let mr = rf(x0, 16.0, sz.width - 16.0, 38.0);
    if leo {
        fill(mr, rgb(255, 255, 255, 1.0), 5.0);
        stroke_rect(mr, rgb(0, 0, 0, 0.35), 5.0, 1.0);
        fill(rf(mr.right - 20.0, mr.top + 1.0, mr.right - 1.0, mr.bottom - 1.0), rgb(84, 135, 207, 1.0), 4.0);
    } else if app2d::bar() > 0.0 || comum::tema::vidro() {
        glass_button_radius(mr, dark, false, 11.0);
    } else {
        fill(mr, if dark { rgb(90, 90, 94, 1.0) } else { rgb(255, 255, 255, 1.0) }, 6.0);
        stroke_rect(mr, rgb(0, 0, 0, if dark { 0.4 } else { 0.15 }), 6.0, 0.75);
    }
    text(&nome_menu(), a().fmt_menu.as_ref().unwrap(), rf(mr.left + 10.0, mr.top, mr.right - 22.0, mr.bottom), if leo { rgb(0, 0, 0, 1.0) } else { tinta });
    text("\u{E70D}", &fmt_full(9.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family())), rf(mr.right - 20.0, mr.top, mr.right - 2.0, mr.bottom), if leo { rgb(255, 255, 255, 1.0) } else { cinza });
    a().hits.push((1, mr));
    let (r, g, b) = a().media;
    let amostra = rf(x0, 54.0, x0 + 46.0, 54.0 + 46.0);
    fill(amostra, rgb(r as i32, g as i32, b as i32, 1.0), 4.0);
    stroke_rect(amostra, rgb(0, 0, 0, 0.3), 4.0, 0.75);
    let vx = amostra.right + 16.0;
    for (i, (rot, v)) in [("R:", r), ("G:", g), ("B:", b)].iter().enumerate() {
        let y = 50.0 + i as f32 * 30.0;
        text(rot, a().fmt_rot.as_ref().unwrap(), rf(vx, y, vx + 24.0, y + 28.0), tinta);
        text(&valor(*v), a().fmt_val.as_ref().unwrap(), rf(vx + 26.0, y, sz.width - 16.0, y + 28.0), tinta);
    }
    let p = a().pos;
    let pos = format!("({}, {}){}", p.x, p.y, if a().travado { format!("  {}", tr_pick("travado", "locked")) } else { String::new() });
    text(&pos, a().fmt_peq.as_ref().unwrap(), rf(x0, 150.0, sz.width - 16.0, 168.0), cinza);
    end_paint();
}

fn menu_formato(r: RectF) {
    let k = sc();
    let p = to_screen(wnd(), (r.left * k) as i32, (r.bottom * k) as i32);
    let f = a().formato;
    let items = vec![
        Item::new(tr_pick("Decimal", "As Decimal"), 1).checked(f == Formato::Decimal),
        Item::new(tr_pick("Hexadecimal", "As Hexadecimal"), 2).checked(f == Formato::Hex),
        Item::new(tr_pick("Porcentagem", "As Percentage"), 3).checked(f == Formato::Porcento),
        Item::sep(),
        Item::new(tr_pick("Travar Posição", "Lock Position"), 4).checked(a().travado).shortcut("Ctrl+L"),
        Item::new(tr_pick("Copiar Cor como Texto", "Copy Color as Text"), 5).shortcut("Ctrl+Shift+C"),
    ];
    match ctxmenu::show_items(wnd(), p, &items) {
        1 => a().formato = Formato::Decimal,
        2 => a().formato = Formato::Hex,
        3 => a().formato = Formato::Porcento,
        4 => a().travado = !a().travado,
        5 => copiar(),
        _ => {}
    }
    salvar_prefs();
    invalidate();
}
fn copiar() {
    let _ = clipboard_set_text(wnd(), &texto_cor());
}
fn salvar_prefs() {
    set_app_setting("medidor_abertura", &a().abertura.to_string());
    set_app_setting("medidor_formato", match a().formato {
        Formato::Decimal => "dec",
        Formato::Hex => "hex",
        Formato::Porcento => "pct",
    });
}
fn slider_em(x: f32) {
    let sr = r_slider();
    let f = ((x - sr.left) / (sr.right - sr.left)).clamp(0.0, 1.0);
    let v = 1 + (f * (CAMPO - 1) as f32).round() as i32;
    a().abertura = if v % 2 == 0 { v + 1 } else { v }.min(CAMPO);
    ler();
    invalidate();
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s_ = sc();
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => on_size(l),
            WM_DPICHANGED => on_dpi(w_, l),
            WM_SETTINGCHANGE => invalidate(),
            WM_TIMER if w_.0 == T_LER => {
                ler();
                invalidate();
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                for (k, r) in a().hits.clone() {
                    if in_rect(&r, x, y) {
                        match k {
                            1 => menu_formato(r),
                            2 => {
                                a().arrastando = true;
                                SetCapture(h);
                                slider_em(x);
                            }
                            _ => {}
                        }
                        break;
                    }
                }
            }
            WM_MOUSEMOVE if a().arrastando => slider_em(get_x_lparam(l) as f32 / s_),
            WM_LBUTTONUP if a().arrastando => {
                a().arrastando = false;
                let _ = ReleaseCapture();
                salvar_prefs();
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                match w_.0 as u8 {
                    b'L' if ctrl => {
                        a().travado = !a().travado;
                        invalidate();
                    }
                    b'C' if ctrl && shift => copiar(),
                    b'C' if ctrl => copiar(),
                    _ => {}
                }
                // setas: andam um pixel com a posição travada (como no Mac)
                if a().travado {
                    let (dx, dy) = match VIRTUAL_KEY(w_.0 as u16) {
                        VK_LEFT => (-1, 0),
                        VK_RIGHT => (1, 0),
                        VK_UP => (0, -1),
                        VK_DOWN => (0, 1),
                        _ => (0, 0),
                    };
                    if dx != 0 || dy != 0 {
                        a().pos.x += dx;
                        a().pos.y += dy;
                        ler();
                        invalidate();
                    }
                }
            }
            WM_GETMINMAXINFO => {
                // o menor tamanho em que tudo cabe
                let mm = &mut *(l.0 as *mut MINMAXINFO);
                let k = GetDpiForWindow(h) as f32 / 96.0;
                mm.ptMinTrackSize = POINT { x: (430.0 * k) as i32, y: (290.0 * k) as i32 };
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    let fam = family();
    *A.get() = Some(St {
        px: Vec::new(),
        pos: POINT::default(),
        travado: false,
        abertura: comum::ajustes::setting("medidor_abertura", "1").parse::<i32>().unwrap_or(1).clamp(1, CAMPO) | 1,
        formato: match comum::ajustes::setting("medidor_formato", "dec").as_str() {
            "hex" => Formato::Hex,
            "pct" => Formato::Porcento,
            _ => Formato::Decimal,
        },
        media: (0, 0, 0),
        arrastando: false,
        hits: Vec::new(),
        fmt_val: Some(fmt_full(22.0, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_TEXT_ALIGNMENT_LEADING, false, Some(&fam))),
        fmt_rot: Some(fmt_full(22.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, false, Some(&fam))),
        fmt_peq: Some(fmt_full(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, false, Some(&fam))),
        fmt_menu: Some(fmt_full(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, false, Some(&fam))),
    });
    ler();
    let Some(h) = create_main("MedidorCorJanela", &tr_pick("Medidor de Cor Digital", "Digital Color Meter"), proc_, 440, 300) else { std::process::exit(1) };
    unsafe {
        SetTimer(h, T_LER, 40, None);
    }
    show(h, SW_SHOWNORMAL);
    std::process::exit(app2d::run());
}
