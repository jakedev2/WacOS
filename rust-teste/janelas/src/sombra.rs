//! comum/sombra.h: a sombra grande e difusa do macOS para qualquer janela: uma janela em camadas, transparente para
//! cliques, logo abaixo da janela dona. O desfoque gaussiano de um retângulo é o produto de dois perfis 1D (função
//! erro), então o bitmap sai rápido mesmo redimensionando.

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda(LRESULT(0), || {
        if m == WM_NCHITTEST {
            return LRESULT(HTTRANSPARENT as isize);
        }
        DefWindowProcW(h, m, w_, l)
    })
}
/// erf (Abramowitz e Stegun 7.1.26, erro < 1,5e-7): a std do Rust não tem
fn erf(x: f32) -> f32 {
    let s = x.signum();
    let x = x.abs() as f64;
    let t = 1.0 / (1.0 + 0.3275911 * x);
    let y = 1.0 - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t + 0.254829592) * t * (-x * x).exp();
    s * y as f32
}

pub struct Sombra {
    pub wnd: HWND,
    pub owner: HWND,
    mem: HDC,
    dib: HBITMAP,
    bits: *mut core::ffi::c_void,
    last: SIZE,
    last_active: bool,
    /// Tahoe (quem usa liga): medidas do macOS 26 (guia, seções 51 e 61; blur CSS = 2σ)
    pub tahoe: bool,
    pub dark: bool,
    last_tahoe: bool,
    last_dark: bool,
    /// o bitmap atual já foi entregue ao DWM: sem mudança, a sombra só anda
    sent: bool,
}
impl Default for Sombra {
    fn default() -> Self {
        Sombra { wnd: HWND::default(), owner: HWND::default(), mem: HDC::default(), dib: HBITMAP::default(), bits: std::ptr::null_mut(), last: SIZE::default(), last_active: true, tahoe: false, dark: true, last_tahoe: false, last_dark: true, sent: false }
    }
}
impl Sombra {
    pub fn create(&mut self, owner: HWND, inst: HINSTANCE, cls: PCWSTR) -> bool {
        self.owner = owner;
        unsafe {
            let mut wc = WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, ..Default::default() };
            if GetClassInfoExW(inst, cls, &mut wc).is_err() {
                RegisterClassExW(&WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: cls, ..Default::default() });
            }
            self.wnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, cls, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, inst, None).unwrap_or_default();
            crate::mj::limpa_fundo_auxiliar(self.wnd);
        }
        !self.wnd.0.is_null()
    }
    fn rebuild(&mut self, w_: i32, h: i32, win: RECT, scale: f32, active: bool) {
        if w_ <= 0 || h <= 0 {
            return;
        }
        unsafe {
            if self.mem.is_invalid() {
                self.mem = CreateCompatibleDC(None);
            }
            if self.mem.is_invalid() {
                return;
            }
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut new_bits = std::ptr::null_mut();
            let Ok(new_dib) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut new_bits, None, 0) else { return };
            if new_dib.is_invalid() || new_bits.is_null() {
                if !new_dib.is_invalid() {
                    let _ = DeleteObject(new_dib);
                }
                return;
            }
            let old_dib = self.dib;
            // Select the new bitmap before deleting the old one so GDI frees it instead of leaking.
            SelectObject(self.mem, new_dib);
            if !old_dib.is_invalid() {
                let _ = DeleteObject(old_dib);
            }
            self.dib = new_dib;
            self.bits = new_bits;
        }
        // ativa: mais escura e maior, caindo para baixo (como no Mac); inativa: mais suave
        let (mut sigma, mut amount, mut dy) = if active { (20.0 * scale, 0.50, 16.0 * scale) } else { (16.0 * scale, 0.42, 12.0 * scale) };
        if self.tahoe {
            let d = self.dark;
            (sigma, amount, dy) = if active { ((if d { 19.5 } else { 20.0 }) * scale, if d { 0.69 } else { 0.43 }, (if d { 18.0 } else { 17.0 }) * scale) } else { ((if d { 16.0 } else { 15.0 }) * scale, if d { 0.62 } else { 0.42 }, (if d { 12.0 } else { 10.0 }) * scale) };
        }
        let (l, r, t, b) = (win.left as f32, win.right as f32, win.top as f32 + dy, win.bottom as f32 + dy);
        let k = 1.0 / (sigma * std::f32::consts::SQRT_2);
        let ax: Vec<f32> = (0..w_).map(|x| 0.5 * (erf((x as f32 + 0.5 - l) * k) - erf((x as f32 + 0.5 - r) * k))).collect();
        let ay: Vec<f32> = (0..h).map(|y| 0.5 * (erf((y as f32 + 0.5 - t) * k) - erf((y as f32 + 0.5 - b) * k))).collect();
        let px = unsafe { std::slice::from_raw_parts_mut(self.bits as *mut u32, (w_ * h) as usize) };
        for y in 0..h {
            let row_inside = y >= win.top + 12 && y < win.bottom - 12;
            for x in 0..w_ {
                let i = (y * w_ + x) as usize;
                if row_inside && x >= win.left + 12 && x < win.right - 12 {
                    px[i] = 0; // embaixo da janela: nada
                    continue;
                }
                let a = amount * ax[x as usize] * ay[y as usize];
                px[i] = ((a.min(1.0) * 255.0).round() as u32) << 24; // preto pré-multiplicado
            }
        }
    }
    /// chamar quando a dona mudar de lugar, tamanho, ordem ou estado. visible: a parte visível da dona, quando quem chama
    /// sabe (janela recortada: o DWM informaria o retângulo todo)
    pub fn update(&mut self, active: bool, visible: Option<RECT>) {
        if self.wnd.0.is_null() {
            return;
        }
        unsafe {
            let o = self.owner;
            // respect Windows "Show shadows under windows" (Performance Options > Visual Effects)
            let mut drop_shadow = BOOL(1);
            if SystemParametersInfoW(SPI_GETDROPSHADOW, 0, Some(&mut drop_shadow as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)).is_ok() && !drop_shadow.as_bool() {
                let _ = ShowWindow(self.wnd, SW_HIDE);
                return;
            }
            let mut cloaked = 0i32;
            let cl = DwmGetWindowAttribute(o, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_ok() && cloaked != 0;
            if !IsWindow(o).as_bool() || !IsWindowVisible(o).as_bool() || IsIconic(o).as_bool() || IsZoomed(o).as_bool() || cl {
                let _ = ShowWindow(self.wnd, SW_HIDE);
                return;
            }
            let vis = match visible {
                Some(v) => v,
                None => {
                    let mut v = RECT::default();
                    if DwmGetWindowAttribute(o, DWMWA_EXTENDED_FRAME_BOUNDS, &mut v as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
                        let _ = GetWindowRect(o, &mut v);
                    }
                    v
                }
            };
            // em tela cheia (cobre o monitor) não há sombra
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(MonitorFromWindow(o, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
                let m = mi.rcMonitor;
                if vis.left <= m.left && vis.top <= m.top && vis.right >= m.right && vis.bottom >= m.bottom {
                    let _ = ShowWindow(self.wnd, SW_HIDE);
                    return;
                }
            }
            let mut scale = GetDpiForWindow(o) as f32 / 96.0;
            if scale <= 0.0 {
                scale = 1.0;
            }
            let (m, mb) = ((64.0 * scale) as i32, (90.0 * scale) as i32);
            let r = RECT { left: vis.left - m, top: vis.top - m, right: vis.right + m, bottom: vis.bottom + mb };
            let size = SIZE { cx: r.right - r.left, cy: r.bottom - r.top };
            if size.cx <= 0 || size.cy <= 0 || size.cx > 16384 || size.cy > 16384 {
                return;
            }
            if size.cx != self.last.cx || size.cy != self.last.cy || active != self.last_active || self.tahoe != self.last_tahoe || (self.tahoe && self.dark != self.last_dark) || self.dib.is_invalid() {
                self.last_tahoe = self.tahoe;
                self.last_dark = self.dark;
                self.sent = false;
                let win = RECT { left: m, top: m, right: m + (vis.right - vis.left), bottom: m + (vis.bottom - vis.top) };
                self.rebuild(size.cx, size.cy, win, scale, active);
                self.last = size;
                self.last_active = active;
            }
            if self.dib.is_invalid() {
                return;
            }
            let (pos, zero) = (POINT { x: r.left, y: r.top }, POINT { x: 0, y: 0 });
            let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
            // sem mudança de tamanho/estado: só a posição (antes o bitmap inteiro ia de novo ao DWM a cada chamada)
            if self.sent {
                let _ = UpdateLayeredWindow(self.wnd, None, Some(&pos), None, None, None, COLORREF(0), None, UPDATE_LAYERED_WINDOW_FLAGS(0));
            } else {
                self.sent = UpdateLayeredWindow(self.wnd, None, Some(&pos), Some(&size), self.mem, Some(&zero), COLORREF(0), Some(&bf), ULW_ALPHA).is_ok();
            }
            let _ = SetWindowPos(self.wnd, o, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW); // logo abaixo da dona
        }
    }
    pub fn destroy(&mut self) {
        unsafe {
            if !self.wnd.0.is_null() {
                let _ = DestroyWindow(self.wnd);
            }
            if !self.mem.is_invalid() {
                let _ = DeleteDC(self.mem);
            }
            if !self.dib.is_invalid() {
                let _ = DeleteObject(self.dib);
            }
        }
        self.wnd = HWND::default();
        self.dib = HBITMAP::default();
        self.mem = HDC::default();
        self.last = SIZE::default();
        self.sent = false;
    }
}
