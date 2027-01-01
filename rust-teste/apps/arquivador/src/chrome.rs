use super::*;
use comum::windows::core::PCWSTR;
use comum::windows::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::MARGINS,
        HiDpi::{GetDpiForSystem, GetDpiForWindow, GetSystemMetricsForDpi},
    },
};

pub(super) const HEIGHT: f32 = 50.0;

pub(super) fn create(title: &str) -> Option<HWND> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let class = wz("WacOSArchiveUtility");
        let title = wz(title);
        let icon = LoadIconW(instance, PCWSTR(1 as *const u16)).ok()?;
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            lpszClassName: pc(&class),
            hIcon: icon,
            hIconSm: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        });
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(
            MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY),
            &mut monitor,
        );
        let scale = GetDpiForSystem() as f32 / 96.0;
        let (width, height) = ((960.0 * scale) as i32, (590.0 * scale) as i32);
        let work = monitor.rcWork;
        let h = CreateWindowExW(
            WS_EX_APPWINDOW,
            pc(&class),
            pc(&title),
            WS_POPUP
                | WS_THICKFRAME
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_CLIPCHILDREN,
            (work.left + work.right - width) / 2,
            (work.top + work.bottom - height) / 2,
            width,
            height,
            None,
            None,
            instance,
            None,
        )
        .ok()?;
        ui::s().wnd = h;
        comum::ampliacao::maximizar_animado_na_thread(); // maximizar/restaurar animado pelo Shell
        apply(h);
        let _ = SetWindowPos(
            h,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        Some(h)
    }
}

pub(super) fn apply(h: HWND) {
    let (dark, _, liquid, _) = s().appearance;
    let mode = BOOL::from(dark);
    let margin = if liquid && s().gfx.is_some() { -1 } else { 0 };
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(
            h,
            &MARGINS {
                cxLeftWidth: margin,
                cxRightWidth: margin,
                cyTopHeight: if margin == 0 { 1 } else { margin },
                cyBottomHeight: margin,
            },
        );
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &mode as *const _ as _, 4);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as _,
            4,
        );
    }
}

pub(super) unsafe fn client_rect(h: HWND, lp: LPARAM) {
    if IsZoomed(h).as_bool() {
        let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
        let dpi = GetDpiForWindow(h);
        let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        let x = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
        let y = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
        params.rgrc[0].left += x;
        params.rgrc[0].right -= x;
        params.rgrc[0].top += y;
        params.rgrc[0].bottom -= y;
    }
}

pub(super) fn contains(r: RectF, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

pub(super) unsafe fn hit_test(h: HWND, lp: LPARAM) -> LRESULT {
    let p = ui::screen_to_client(h, lp);
    let mut rc = RECT::default();
    let _ = GetClientRect(h, &mut rc);
    let scale = GetDpiForWindow(h).max(96) as f32 / 96.0;
    let b = (6.0 * scale) as i32;
    if !IsZoomed(h).as_bool() {
        let edge = match (p.y < b, p.y >= rc.bottom - b, p.x < b, p.x >= rc.right - b) {
            (true, _, true, _) => HTTOPLEFT,
            (true, _, _, true) => HTTOPRIGHT,
            (_, true, true, _) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (_, _, true, _) => HTLEFT,
            (_, _, _, true) => HTRIGHT,
            (true, _, _, _) => HTTOP,
            (_, true, _, _) => HTBOTTOM,
            _ => HTCLIENT,
        };
        if edge != HTCLIENT {
            return LRESULT(edge as isize);
        }
    }
    let (x, y) = (p.x as f32 / scale, p.y as f32 / scale);
    let control = s().hits.iter().any(|(r, _)| contains(*r, x, y));
    LRESULT(if y < HEIGHT && !control {
        HTCAPTION
    } else {
        HTCLIENT
    } as isize)
}

pub(super) fn lights() {
    let (dark, golden, _, leopard) = s().appearance;
    let lit = s().active || s().lights_hot;
    let fills = semaforo::pick(
        [
            rgb(255, 95, 87, 1.0),
            rgb(254, 188, 46, 1.0),
            rgb(40, 200, 64, 1.0),
        ],
        semaforo::Kind::Fill,
    );
    // semaforos_direita=1: os três botões vão para o canto direito, na ordem do Windows; a conta é a do projeto
    let (mut rcc, h) = (RECT::default(), ui::wnd());
    unsafe {
        let _ = GetClientRect(h, &mut rcc);
    }
    let cw = rcc.right as f32 / (unsafe { GetDpiForWindow(h) }.max(96) as f32 / 96.0);
    for (i, fill) in fills.into_iter().enumerate() {
        let x = semaforo::luz_x(i as i32, cw, 20.0, 20.0);
        let c = comum::pt(x, 25.0);
        let radius = if golden { 7.0 } else { 6.5 };
        // "Apple Liquid Glass" (experimental): the button stretches when pulled
        let _puxa = comum::elastico::puxar(ui::rt(), h, i as i32, c, radius);
        if lit && (leopard || golden) {
            unsafe {
                if leopard {
                    semaforo::draw_gel(
                        ui::rt(),
                        i as i32,
                        c,
                        radius,
                        if dark { 0.14 } else { 0.0 },
                    );
                } else {
                    semaforo::draw_mac27(ui::rt(), i, c, radius, if dark { 0.14 } else { 0.0 });
                }
            }
        } else {
            let face = if lit {
                fill
            } else if dark {
                rgb(86, 86, 89, 1.0)
            } else {
                rgb(202, 202, 205, 1.0)
            };
            ui::circle(c, radius, face, true, 0.0);
            ui::circle(c, radius - 0.3, col(0.0, 0.0, 0.0, 0.17), false, 0.6);
        }
        let action = [Action::Close, Action::Minimize, Action::Zoom][i];
        s().hits.push((rf(x - 9.0, 15.0, x + 9.0, 35.0), action));
        if s().lights_hot {
            let color = col(0.10, 0.06, 0.04, 0.75);
            let line = |x0: f32, y0: f32, x1: f32, y1: f32| {
                ui::line(
                    comum::pt(x + x0, 25.0 + y0),
                    comum::pt(x + x1, 25.0 + y1),
                    color,
                    1.15,
                )
            };
            match i {
                0 => comum::app2d::strokes(
                    &[
                        (comum::pt(x - 2.5, 25.0 - 2.5), comum::pt(x + 2.5, 25.0 + 2.5)),
                        (comum::pt(x - 2.5, 25.0 + 2.5), comum::pt(x + 2.5, 25.0 - 2.5)),
                    ],
                    color,
                    1.15,
                ),
                1 => line(-3.0, 0.0, 3.0, 0.0),
                _ => comum::app2d::strokes(
                    &[
                        (comum::pt(x - 3.0, 25.0 + 2.5), comum::pt(x + 2.5, 25.0 - 3.0)),
                        (comum::pt(x - 3.0, 25.0 + 2.5), comum::pt(x - 3.0, 25.0)),
                        (comum::pt(x + 2.5, 25.0 - 3.0), comum::pt(x, 25.0 - 3.0)),
                    ],
                    color,
                    1.15,
                ),
            }
        }
    }
}
