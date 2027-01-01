//! Window buttons that stretch when pulled ("Apple Liquid Glass", experimental: `liquido::apple`).
//!
//! On macOS the three buttons are drops of glass: pressed, they swell; dragged, they follow the pointer a little and
//! stretch towards it; let go, they snap back and wobble. Apple publishes no numbers for it. The springs below are the
//! ones measured in its interactive glass (macOS 26.6, published by spacedouut/liquid-glass): the drag follows with a
//! response of 0.15 s and a damping of 0.85, the stretch settles with 0.4 s and 0.5, saturates at 0.4 (natural log) and
//! gets thinner across by half of what it gains along. How far a button goes is chosen by eye.
//!
//! Each app draws its own buttons, so this only bends what they draw: `puxar` puts a transform on the render target
//! until the guard goes away. The pointer is read here and a thread timer repaints the window while something moves.
use std::cell::RefCell;

use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetCapture, GetKeyState, ReleaseCapture, SetCapture, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, IsWindow, KillTimer, PostMessageW, PostQuitMessage, SetTimer, TranslateMessage, WindowFromPoint, MSG, SM_SWAPBUTTON, WM_LBUTTONUP, WM_MOUSEMOVE};

use crate::liquido::{self, rubber_band, v2, Spring, Spring2d, Tuning, V2};
use crate::{col, Ponto};

const SEGUE: Tuning = Tuning::new(0.15, 0.85);
const SOLTA: Tuning = Tuning::new(0.40, 0.50);
/// the stretch never goes past e^0.4
const ESTICA_MAX: f32 = 0.4;
/// how near the pointer has to be (radii) for the timer to watch for a press
const PERTO: f32 = 6.0;

/// the movement of one button, in the units it is drawn in
#[derive(Clone, Copy, Debug, Default)]
pub struct Gota {
    puxa: Spring2d,
    incha: Spring,
    luz: Spring,
    /// where the pointer is, from the centre
    em: V2,
}
/// what to do with the drawing this frame: the button stays upright, only its width, height and place change
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forma {
    pub desloca: V2,
    pub escala: V2,
    pub luz: f32,
}
impl Gota {
    /// `puxada` = the pointer from where the button went down (None = not held), `em` = from the centre, `r` = radius
    pub fn passo(&mut self, puxada: Option<V2>, em: V2, r: f32, dt: f32) -> bool {
        let lim = r * 1.5;
        let alvo = puxada.map_or(V2::ZERO, |p| {
            let l = p.length();
            if l < 1e-3 { V2::ZERO } else { p * (rubber_band(l, lim) / l) }
        });
        let preso = puxada.is_some();
        let t = if preso { SEGUE } else { SOLTA };
        if preso {
            self.em = em;
        }
        let a = self.puxa.step_within(alvo, t, dt, 0.01);
        let b = self.incha.step(preso as u32 as f32, if preso { Tuning::new(0.20, 0.70) } else { SOLTA }, dt);
        let c = self.luz.step(preso as u32 as f32, if preso { Tuning::new(0.16, 1.0) } else { Tuning::new(0.55, 1.0) }, dt);
        a | b | c
    }
    pub fn forma(&self, r: f32) -> Forma {
        let p = self.puxa.value();
        // log stretch of each side by itself: along the pull, and half of it back across
        let e = |d: f32| ESTICA_MAX * (1.0 - (-d.abs() / (r * 1.1)).exp());
        let (ex, ey) = (e(p.x), e(p.y));
        // the side away from the pointer stays almost where it was: that is where the drop is held
        let anda = |d: f32, e: f32| d.signum() * r * (e.exp() - 1.0) * 0.8 + d * 0.18;
        let incha = 1.0 + 0.14 * self.incha.value;
        Forma {
            desloca: v2(anda(p.x, ex), anda(p.y, ey)),
            escala: v2((ex - 0.5 * ey).exp(), (ey - 0.5 * ex).exp()) * incha,
            luz: self.luz.value.clamp(0.0, 1.0),
        }
    }
}
impl Forma {
    /// the transform around the centre `c`
    pub fn matriz(&self, c: V2) -> Matrix3x2 {
        let s = self.escala;
        Matrix3x2 { M11: s.x, M12: 0.0, M21: 0.0, M22: s.y, M31: c.x + self.desloca.x - c.x * s.x, M32: c.y + self.desloca.y - c.y * s.y }
    }
}

struct Botao {
    h: isize,
    k: i32,
    gota: Gota,
    /// centre and radius, in pixels of the window
    c: V2,
    r: f32,
    preso: bool,
    mexe: bool,
    em: f64,
    repinta: Option<fn(HWND)>,
}
#[derive(Default)]
struct Estado {
    botoes: Vec<Botao>,
    timer: usize,
    baixo: bool,
    /// where on the screen the mouse button went down; None for a press that was not seen from the start
    apertou: Option<POINT>,
}
impl Estado {
    /// the mouse now, and whether its button changed since the last look
    fn olhar(&mut self) -> (POINT, bool) {
        let mut p = POINT::default();
        let baixo = unsafe {
            let _ = GetCursorPos(&mut p);
            GetAsyncKeyState(if GetSystemMetrics(SM_SWAPBUTTON) != 0 { 2 } else { VK_LBUTTON.0 as i32 }) < 0
        };
        let mudou = baixo != self.baixo;
        if mudou {
            // with the timer off nobody was watching: the press may have begun somewhere else
            self.apertou = (baixo && self.timer != 0).then_some(p);
            self.baixo = baixo;
        }
        (p, mudou)
    }
}
thread_local!(static ESTADO: RefCell<Estado> = RefCell::new(Estado::default()));

fn agora() -> f64 {
    static T: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    T.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}
fn no_cliente(h: HWND, mut p: POINT) -> V2 {
    unsafe {
        let _ = ScreenToClient(h, &mut p);
    }
    v2(p.x as f32, p.y as f32)
}

/// gives the drawing back its transform (and lights the button first)
pub struct Puxada<'a> {
    rt: &'a ID2D1RenderTarget,
    antes: Option<Matrix3x2>,
    c: Ponto,
    r: f32,
    luz: f32,
    em: V2,
}
/// Call right before drawing window button `k` (centre `c`, radius `r`, in the units of `rt`); keep the result until it
/// is drawn. Does nothing with the experimental glass off, with reduced motion, or outside a window on screen.
pub fn puxar(rt: &ID2D1RenderTarget, h: HWND, k: i32, c: Ponto, r: f32) -> Puxada<'_> {
    let liga = liquido::apple();
    puxar_com(rt, h, k, c, r, liga, liga && liquido::reduzir_movimento(), None)
}
/// `puxar` for the window hook, which reads the settings on its own thread and paints a layered window by hand:
/// `repinta` paints it (None = the window repaints itself when invalidated)
#[allow(clippy::too_many_arguments)]
pub fn puxar_com(rt: &ID2D1RenderTarget, h: HWND, k: i32, c: Ponto, r: f32, liga: bool, parado: bool, repinta: Option<fn(HWND)>) -> Puxada<'_> {
    let mut p = Puxada { rt, antes: None, c, r, luz: 0.0, em: V2::ZERO };
    if h.0.is_null() || !liga {
        return p;
    }
    let mut m = Matrix3x2::default();
    let (mut dx, mut dy) = (96.0f32, 96.0f32);
    unsafe {
        rt.GetTransform(&mut m);
        rt.GetDpi(&mut dx, &mut dy);
    }
    // pixels per unit. The offset of the transform is left out: on a composition surface it is the place in its atlas
    let esc = (m.M11 * dx / 96.0).abs().max(0.01);
    let forma = ESTADO.with(|e| {
        let mut e = e.borrow_mut();
        let t = agora();
        let (cursor, _) = e.olhar();
        let centro = v2(c.x, c.y) * esc;
        let mouse = no_cliente(h, cursor);
        let i = match e.botoes.iter().position(|b| b.h == h.0 as isize && b.k == k) {
            Some(i) => i,
            None if (mouse - centro).length() > PERTO * r * esc => return None,
            None => {
                e.botoes.push(Botao { h: h.0 as isize, k, gota: Gota::default(), c: centro, r: r * esc, preso: false, mexe: false, em: t, repinta });
                e.botoes.len() - 1
            }
        };
        let apertou = e.apertou;
        let b = &mut e.botoes[i];
        (b.c, b.r) = (centro, r * esc);
        let desde = apertou.and_then(|p| {
            let o = no_cliente(h, p);
            let meu = (o - centro).length() <= 1.25 * r * esc && (b.preso || unsafe { GetCapture() == h || WindowFromPoint(p) == h });
            meu.then_some(o)
        });
        b.preso = desde.is_some();
        let puxada = desde.map(|o| if parado { V2::ZERO } else { (mouse - o) * (1.0 / esc) });
        let dt = (t - b.em).clamp(0.0, 0.05) as f32;
        b.em = t;
        b.mexe = b.gota.passo(puxada, (mouse - centro) * (1.0 / esc), r, dt);
        let vivo = b.mexe || b.preso;
        let f = b.gota.forma(r);
        p.em = b.gota.em;
        if e.timer == 0 {
            e.timer = unsafe { SetTimer(None, 0, liquido::QUADRO_MS, Some(tique)) };
        }
        vivo.then_some(f)
    });
    if let Some(mut f) = forma {
        if parado {
            (f.desloca, f.escala) = (V2::ZERO, V2::splat(1.0));
        }
        p.luz = f.luz;
        p.antes = Some(m);
        unsafe { rt.SetTransform(&(f.matriz(v2(c.x, c.y)) * m)) };
    }
    p
}
impl Drop for Puxada<'_> {
    fn drop(&mut self) {
        let Some(antes) = self.antes else { return };
        unsafe {
            if self.luz > 0.01 {
                // the light under the pointer, inside the button
                let at = self.em.max(V2::splat(-self.r)).min(V2::splat(self.r));
                let stops = [D2D1_GRADIENT_STOP { position: 0.0, color: col(1.0, 1.0, 1.0, 0.55 * self.luz) }, D2D1_GRADIENT_STOP { position: 1.0, color: col(1.0, 1.0, 1.0, 0.0) }];
                let p = Ponto { x: self.c.x + at.x, y: self.c.y + at.y };
                if let Ok(g) = self.rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) {
                    if let Ok(b) = self.rt.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: p, gradientOriginOffset: Ponto { x: 0.0, y: 0.0 }, radiusX: self.r * 1.5, radiusY: self.r * 1.5 }, None, &g) {
                        self.rt.FillEllipse(&D2D1_ELLIPSE { point: self.c, radiusX: self.r, radiusY: self.r }, &b);
                    }
                }
            }
            self.rt.SetTransform(&antes);
        }
    }
}
/// For the apps that act as soon as a window button is pressed: with the experimental glass on, holds the press (the
/// button stretches meanwhile) until the mouse is let go, as on the Mac. True = let go over the button: do it.
pub fn segurar(h: HWND, k: i32) -> bool {
    let baixo = unsafe { GetKeyState(if GetSystemMetrics(SM_SWAPBUTTON) != 0 { 2 } else { VK_LBUTTON.0 as i32 }) < 0 };
    // not a press of the mouse (a key, a menu): nothing to wait for
    if !liquido::apple() || !baixo {
        return true;
    }
    let achou = ESTADO.with(|e| e.borrow().botoes.iter().find(|b| b.h == h.0 as isize && b.k == k).map(|b| (b.c, b.r)));
    let Some((c, r)) = achou else { return true };
    unsafe {
        SetCapture(h);
        let _ = InvalidateRect(h, None, false);
        let mut m = MSG::default();
        loop {
            match GetMessageW(&mut m, None, 0, 0).0 {
                0 => {
                    PostQuitMessage(m.wParam.0 as i32);
                    return false;
                }
                -1 => return false,
                _ => {}
            }
            match m.message {
                // the app would start a drag or change what is under the pointer
                WM_MOUSEMOVE if m.hwnd == h => {}
                WM_LBUTTONUP => {
                    let _ = ReleaseCapture();
                    let _ = InvalidateRect(h, None, false);
                    // the app still gets the end of its click, after this
                    let _ = PostMessageW(h, WM_LBUTTONUP, m.wParam, m.lParam);
                    return (no_cliente(h, m.pt) - c).length() <= r * 1.5;
                }
                _ => {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            if !IsWindow(h).as_bool() || GetCapture() != h {
                return false;
            }
        }
    }
}
/// repaints the windows whose buttons move; with the pointer only near them it just looks for a press
unsafe extern "system" fn tique(_: HWND, _: u32, id: usize, _: u32) {
    // in the window hook this runs inside other people's programs: a panic must not take them down
    let _ = std::panic::catch_unwind(|| unsafe { quadro(id) });
}
unsafe fn quadro(id: usize) {
    let (pintar, acabou) = ESTADO.with(|e| {
        let mut e = e.borrow_mut();
        let (cursor, mudou) = e.olhar();
        let mut v: Vec<(isize, Option<fn(HWND)>)> = Vec::new();
        e.botoes.retain(|b| {
            let h = HWND(b.h as *mut _);
            if !IsWindow(h).as_bool() {
                return false;
            }
            let perto = (no_cliente(h, cursor) - b.c).length() <= PERTO * b.r;
            if (b.mexe || b.preso || (mudou && perto)) && !v.iter().any(|x| x.0 == b.h) {
                v.push((b.h, b.repinta));
            }
            b.mexe || b.preso || perto
        });
        let acabou = e.botoes.is_empty();
        if acabou {
            e.timer = 0;
        }
        (v, acabou)
    });
    for (h, repinta) in pintar {
        let h = HWND(h as *mut _);
        match repinta {
            Some(f) => f(h),
            None => {
                let _ = InvalidateRect(h, None, false);
            }
        }
    }
    if acabou {
        let _ = KillTimer(None, id);
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    fn solta(g: &mut Gota, n: usize) {
        for _ in 0..n {
            g.passo(None, V2::ZERO, 7.0, 1.0 / 120.0);
        }
    }
    #[test]
    fn puxado_estica_para_o_lado_do_ponteiro() {
        let mut g = Gota::default();
        for _ in 0..120 {
            g.passo(Some(v2(40.0, 0.0)), v2(40.0, 0.0), 7.0, 1.0 / 120.0);
        }
        let f = g.forma(7.0);
        assert!(f.escala.x > 1.3 && f.escala.x < 1.75, "{f:?}");
        assert!(f.escala.y < f.escala.x * 0.75, "{f:?}");
        // it follows the pointer, but does not leave with it
        assert!(f.desloca.x > 2.0 && f.desloca.x < 7.0 && f.desloca.y.abs() < 0.01, "{f:?}");
        // the far side stays near its place
        let longe = f.desloca.x - 7.0 * f.escala.x;
        assert!((-9.5..-4.0).contains(&longe), "{longe}");
    }
    #[test]
    fn solto_passa_do_ponto_e_para() {
        let mut g = Gota::default();
        for _ in 0..120 {
            g.passo(Some(v2(0.0, 30.0)), V2::ZERO, 7.0, 1.0 / 120.0);
        }
        let mut menor = f32::MAX;
        for _ in 0..240 {
            solta(&mut g, 1);
            menor = menor.min(g.puxa.value().y);
        }
        assert!(menor < -0.3, "no snap back: {menor}");
        solta(&mut g, 600);
        assert!(!g.passo(None, V2::ZERO, 7.0, 1.0 / 120.0));
        let f = g.forma(7.0);
        assert!((f.escala.x - 1.0).abs() < 0.01 && (f.escala.y - 1.0).abs() < 0.01 && f.desloca.length() < 0.05, "{f:?}");
    }
    /// pulled any way, the button never turns: a horizontal line in it stays horizontal
    #[test]
    fn nunca_gira() {
        for a in 0..24 {
            let d = a as f32 * std::f32::consts::TAU / 24.0;
            let p = v2(d.cos(), d.sin()) * 25.0;
            let mut g = Gota::default();
            for _ in 0..120 {
                g.passo(Some(p), p, 7.0, 1.0 / 120.0);
            }
            let f = g.forma(7.0);
            let m = f.matriz(v2(20.0, 10.0));
            assert_eq!((m.M12, m.M21), (0.0, 0.0));
            // the centre goes towards the pointer and the far side stays near its place
            assert!(f.desloca.x * d.cos() + f.desloca.y * d.sin() > 1.5, "{a}: {f:?}");
            assert!((20.0 * m.M11 + m.M31 - 20.0 - f.desloca.x).abs() < 1e-3 && (10.0 * m.M22 + m.M32 - 10.0 - f.desloca.y).abs() < 1e-3);
        }
    }
}
