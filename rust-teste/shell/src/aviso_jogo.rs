//! Aviso do Modo Jogo (07/12/2026, pedido do usuário: "mostra um aviso quando o modo jogo ligar"). Como o aviso do Game
//! Mode do Mac: um balão com o controle e "Modo Jogo ligado" no alto do monitor do jogo, por ~3,5 s, e some devagar.
//! Janela em camadas própria (WacOSAvisoJogo), sem foco e sem receber o mouse (o jogo continua com o teclado e o mouse).
//! Desenhada uma vez em GDI + Direct2D (como a dica.rs); o sumiço só muda a opacidade da camada.
//! aviso_modo_jogo=0 no ajustes.txt desliga.

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::ui;

/// quanto tempo fica inteiro (ms) e quanto leva para sumir
const FICA: f32 = 3500.0;
const SOME: f32 = 400.0;

#[derive(Default)]
struct Estado {
    wnd: HWND,
    timer: usize,
    desde: u64,
}
static S: Global<Option<Estado>> = Global::new(None);
fn s() -> &'static mut Estado {
    S.get().get_or_insert_with(Estado::default)
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(h, m, w_, l)
}
fn agora() -> u64 {
    unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount64() }
}
fn esconde() {
    let st = s();
    unsafe {
        if st.timer != 0 {
            let _ = KillTimer(None, st.timer);
            st.timer = 0;
        }
        if !st.wnd.0.is_null() {
            let _ = ShowWindow(st.wnd, SW_HIDE);
        }
    }
}
unsafe extern "system" fn tique(_: HWND, _: u32, _: usize, _: u32) {
    let st = s();
    let t = agora().saturating_sub(st.desde) as f32;
    if t < FICA {
        return;
    }
    let a = 1.0 - ((t - FICA) / SOME).clamp(0.0, 1.0);
    if a <= 0.0 {
        esconde();
        return;
    }
    let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (a * 255.0).round() as u8, AlphaFormat: 1 };
    let _ = UpdateLayeredWindow(st.wnd, None, None, None, None, None, COLORREF(0), Some(&bf), ULW_ALPHA);
}
/// mostra o aviso no alto do monitor de `jogo` (a janela do jogo)
pub fn mostrar(jogo: HWND) {
    if crate::shell::setting("aviso_modo_jogo", "1") == "0" || crate::shell::foto() {
        return;
    }
    let titulo = tr("Modo Jogo ligado");
    let texto = tr("O jogo fica com a CPU e a placa de vídeo");
    let escuro = ui::dark();
    let fam = ui::family();
    let (Some(tf1), Some(tf2)) = (
        cjk::format(ui::dw(), &fam, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 13.0, ""),
        cjk::format(ui::dw(), &fam, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 11.5, ""),
    ) else {
        return;
    };
    let Ok(tfi) = (unsafe { ui::dw().CreateTextFormat(&HSTRING::from(ui::icon_family()), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 17.0, w!("")) }) else { return };
    let st = s();
    unsafe {
        for tf in [&tf1, &tf2, &tfi] {
            let _ = comum::cjk::quebrar(tf, DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        }
        let _ = tfi.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        if st.wnd.0.is_null() {
            let Ok(hi) = GetModuleHandleW(None) else { return };
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi.into(), lpszClassName: w!("WacOSAvisoJogo"), ..Default::default() });
            st.wnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST, w!("WacOSAvisoJogo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            if st.wnd.0.is_null() {
                return;
            }
        }
        let mon = MonitorFromWindow(jogo, MONITOR_DEFAULTTOPRIMARY);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let sc = dx.max(96) as f32 / 96.0;
        let medir = |t: &str, tf: &IDWriteTextFormat| -> f32 {
            let mut tm = DWRITE_TEXT_METRICS::default();
            if let Ok(lay) = ui::dw().CreateTextLayout(&w(t), tf, 2000.0, 40.0) {
                let _ = lay.GetMetrics(&mut tm);
            }
            tm.widthIncludingTrailingWhitespace
        };
        const SOM: f32 = 10.0; // margem da sombra
        const ICONE: f32 = 46.0;
        let tw = medir(&titulo, &tf1).max(medir(&texto, &tf2));
        let (ww, hh) = (ICONE + tw.ceil() + 18.0 + 2.0 * SOM, 54.0 + 2.0 * SOM);
        let (wpx, hpx) = ((ww * sc).round() as i32, (hh * sc).round() as i32);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let m = mi.rcMonitor;
        let x = m.left + (m.right - m.left - wpx) / 2;
        let y = m.top + (24.0 * sc).round() as i32;
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: wpx, biHeight: -hpx, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return;
        };
        let old = SelectObject(mem, bmp);
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0 * sc, dpiY: 96.0 * sc, ..Default::default() };
        if let Ok(rt) = ui::d2d().CreateDCRenderTarget(&props) {
            let rb = RECT { left: 0, top: 0, right: wpx, bottom: hpx };
            if rt.BindDC(mem, &rb).is_ok() {
                rt.BeginDraw();
                rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                if let Ok(b) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.05), None) {
                    let r = rf(SOM, SOM, ww - SOM, hh - SOM);
                    let raio = 14.0;
                    for k in (1..=8).rev() {
                        let k = k as f32;
                        b.SetColor(&col(0.0, 0.0, 0.0, if escuro { 0.05 } else { 0.025 }));
                        rt.FillRoundedRectangle(&rr(rf(r.left - k * 0.7, r.top - k * 0.3, r.right + k * 0.7, r.bottom + k * 1.0), raio + k * 0.7, raio + k * 0.7), &b);
                    }
                    b.SetColor(&if escuro { col(0.16, 0.16, 0.17, 0.97) } else { col(0.97, 0.97, 0.97, 0.97) });
                    rt.FillRoundedRectangle(&rr(r, raio, raio), &b);
                    b.SetColor(&if escuro { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.12) });
                    rt.DrawRoundedRectangle(&rr(rf(r.left + 0.25, r.top + 0.25, r.right - 0.25, r.bottom - 0.25), raio - 0.25, raio - 0.25), &b, 0.5, None);
                    // o controle (Segoe Fluent Icons E7FC) num círculo azul, como o ícone do Game Mode
                    let (cx, cy) = (r.left + 10.0 + 15.0, (r.top + r.bottom) / 2.0);
                    b.SetColor(&crate::ui::destaque_ou(col(0.0, 0.48, 1.0, 1.0)));
                    rt.FillEllipse(&D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: 15.0, radiusY: 15.0 }, &b);
                    b.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                    // o controle de jogo (gamecontroller) do macOS; a Segoe só sem a fonte nem o desenho
                    if !comum::simbolo::texto_icone(&rt.cast().unwrap(), "\u{E7FC}", &tfi, rf(cx - 15.0, cy - 15.0, cx + 15.0, cy + 15.0), &b.cast().unwrap()) {
                        rt.DrawText(&w("\u{E7FC}"), &tfi, &rf(cx - 15.0, cy - 15.0, cx + 15.0, cy + 15.0), &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    }
                    let tx = r.left + ICONE;
                    b.SetColor(&if escuro { col(1.0, 1.0, 1.0, 0.95) } else { col(0.0, 0.0, 0.0, 0.88) });
                    rt.DrawText(&w(&titulo), &tf1, &rf(tx, r.top + 8.0, r.right, r.top + 26.0), &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                    b.SetColor(&if escuro { col(1.0, 1.0, 1.0, 0.62) } else { col(0.0, 0.0, 0.0, 0.55) });
                    rt.DrawText(&w(&texto), &tf2, &rf(tx, r.top + 27.0, r.right, r.bottom - 8.0), &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                }
                let _ = rt.EndDraw(None, None);
            }
        }
        let (dst, src, sz) = (POINT { x, y }, POINT { x: 0, y: 0 }, SIZE { cx: wpx, cy: hpx });
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(st.wnd, screen, Some(&dst), Some(&sz), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        st.desde = agora();
        if st.timer == 0 {
            st.timer = SetTimer(None, 0, 30, Some(tique));
        }
    }
}
/// o jogo fechou antes do aviso sumir
pub fn sumir() {
    esconde();
}
