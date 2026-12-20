//! espaco_slide.rs: 1:1 macOS horizontal Space/Workspace & App slide animation on the primary monitor.
//! Wired to 4-finger horizontal swipes (Windows Virtual Desktops / Spaces) and 3-finger horizontal swipes (Apps).
#![allow(dead_code, non_snake_case)]

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, fotojanela, gestos, log, mesa, mesas, ui};

const WM_SLIDE_FRAME: u32 = WM_APP + 200;
const T_SLIDE_HIDE: usize = 0x4761;
const GUTTER_DIP: f32 = 28.0;
pub(crate) const KEY_MARK: usize = 0x5741_434F;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideMode {
    Spaces,
    Apps,
}

impl Default for SlideMode {
    fn default() -> Self {
        Self::Spaces
    }
}

static SLIDE_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn is_active() -> bool {
    SLIDE_ACTIVE.load(Ordering::Acquire)
}

/// Apple UIScrollView / macOS rubber-band edge resistance.
pub fn rubber_band_edge(overscroll: f32, limit: f32) -> f32 {
    let x = overscroll.abs();
    let c = 0.55f32;
    let d = limit.max(0.05);
    ((x * d * c) / (d + c * x)).copysign(overscroll)
}

pub fn apply_bounds(raw: f32, can_prev: bool, can_next: bool) -> f32 {
    let min_bound = if can_next { -1.0 } else { 0.0 };
    let max_bound = if can_prev { 1.0 } else { 0.0 };
    if raw < min_bound {
        min_bound + rubber_band_edge(raw - min_bound, 0.28)
    } else if raw > max_bound {
        max_bound + rubber_band_edge(raw - max_bound, 0.28)
    } else {
        raw
    }
}

/// Returns `-1` to commit Next (`dir = +1`), `1` to commit Prev (`dir = -1`), or `0` to snap back.
pub fn slide_settle_target(offset: f32, vel: f32, can_prev: bool, can_next: bool) -> i32 {
    let proj = offset + vel * 0.16;
    if (proj <= -0.35 || offset <= -0.5) && can_next {
        -1
    } else if (proj >= 0.35 || offset >= 0.5) && can_prev {
        1
    } else {
        0
    }
}

/// Critically damped analytical spring step with NaN/Inf guard.
pub fn step_spring(pos: f32, vel: f32, target: f32, dt: f32, omega: f32) -> (f32, f32) {
    if !pos.is_finite() || !vel.is_finite() || !target.is_finite() || !dt.is_finite() || !omega.is_finite() {
        return (target, 0.0);
    }
    let dt = dt.clamp(0.0, 0.05);
    if comum::liquido::em_tudo() && !crate::anim::reduce_motion() && omega > 0.0 {
        // "Animações líquidas": a mola do rust-glass com o mesmo período, amortecimento SMOOTH (0,86), herdando a
        // velocidade do dedo (deslizar entre Mesas, App Exposé, Mission Control)
        let mut m = comum::liquido::Spring::new(pos);
        m.velocity = vel;
        m.step_within(target, comum::liquido::Tuning::new(std::f32::consts::TAU / omega, comum::liquido::Tuning::SMOOTH.damping), dt, 0.0005);
        return (m.value, m.velocity);
    }
    let dist = pos - target;
    let c = vel + omega * dist;
    let dec = (-omega * dt).exp();
    let next_dist = (dist + c * dt) * dec;
    let next_vel = (c - omega * (dist + c * dt)) * dec;
    let next_pos = target + next_dist;
    if !next_pos.is_finite() || !next_vel.is_finite() {
        (target, 0.0)
    } else {
        (next_pos, next_vel)
    }
}

struct PreviewWin {
    rect: RectF,
    title: String,
    bmp: Option<ID2D1Bitmap>,
}

struct PreviewDesc {
    label: String,
    wins: Vec<PreviewWin>,
}

#[derive(Default)]
struct S {
    wnd: HWND,
    s: ui::GpuSurface,
    mon: RECT,
    open: bool,
    scrub_active: bool,
    committed: bool,
    pending_space: Option<(GUID, std::time::Instant)>,
    mode: SlideMode,
    raw_offset: f32,
    offset: f32,
    vel: f32,
    settle_target: Option<i32>,
    settle_omega: f32,
    last_ms: f64,
    can_prev: bool,
    can_next: bool,
    space_guids: Vec<GUID>,
    space_names: Vec<String>,
    space_cur: usize,
    app_ids: Vec<String>,
    app_cur: usize,
    prev_app_idx: Option<usize>,
    next_app_idx: Option<usize>,
    cur_bmp: Option<ID2D1Bitmap>,
    prev_bmp: Option<ID2D1Bitmap>,
    prev_built: bool,
    next_bmp: Option<ID2D1Bitmap>,
    next_built: bool,
    prev_fallback: Option<PreviewDesc>,
    next_fallback: Option<PreviewDesc>,
    wall_key: String,
    wall_bmp: Option<ID2D1Bitmap>,
    wall_cache: Vec<(usize, ID2D1Bitmap)>,
    gpu_gen: u32,
    vdm: Option<IVirtualDesktopManager>,
    source_windows: Vec<RectF>,
    chrome_rects: Vec<RectF>,
    dock_punch_rect: Option<RectF>,
    widget_rects: Vec<RectF>,
    queued_dirs: VecDeque<i32>,
    space_cache: Vec<(GUID, MonKey, ID2D1Bitmap)>,
    app_cache: Vec<(String, MonKey, ID2D1Bitmap)>,
    tf_label: Option<IDWriteTextFormat>,
    tf_title: Option<IDWriteTextFormat>,
}

static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

fn ww() -> f32 {
    (s().mon.right - s().mon.left).max(1) as f32
}

fn hh() -> f32 {
    (s().mon.bottom - s().mon.top).max(1) as f32
}

fn sc() -> f32 {
    ui::scale(s().wnd).max(1.0)
}

type MonKey = (i32, i32, i32, i32);

fn mon_key(r: RECT) -> MonKey {
    (r.left, r.top, r.right, r.bottom)
}

fn wallpaper_path() -> String {
    let mut p = [0u16; 260];
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETDESKWALLPAPER, p.len() as u32, Some(p.as_mut_ptr() as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    from_w(&p)
}

fn ensure_wall_cached(st: &mut S) {
    let path = wallpaper_path();
    if path.is_empty() {
        return;
    }
    if st.wall_key != path || st.wall_bmp.is_none() {
        st.wall_key = path.clone();
        st.wall_bmp = (|| {
            let mut img = ui::load_png(&path)?;
            ui::downscale(&mut img, 1920);
            let dc = ui::gpu()?;
            ui::bitmap(&dc.cast().ok()?, img.w, img.h, &img.px)
        })();
    }
}

fn capture_monitor(mon: RECT) -> Option<ID2D1Bitmap> {
    let w = (mon.right - mon.left).max(0);
    let h = (mon.bottom - mon.top).max(0);
    if w < 4 || h < 4 {
        return None;
    }
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let mut bits = std::ptr::null_mut();
        let mut out = None;
        if let Ok(bm) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mdc, bm);
            let ok = BitBlt(mdc, 0, 0, w, h, sdc, mon.left, mon.top, SRCCOPY | CAPTUREBLT).is_ok();
            let _ = GdiFlush();
            SelectObject(mdc, old);
            if ok && !bits.is_null() {
                let len = (w as usize) * (h as usize);
                let px32 = std::slice::from_raw_parts_mut(bits as *mut u32, len);
                for p in px32.iter_mut() {
                    *p |= 0xFF00_0000;
                }
                if let Some(dc) = ui::gpu() {
                    if let Ok(rt) = dc.cast::<ID2D1RenderTarget>() {
                        if w > 2560 {
                            let px = std::slice::from_raw_parts(bits as *const u8, len * 4).to_vec();
                            let mut img = ui::Img { w: w as u32, h: h as u32, px };
                            ui::downscale(&mut img, 2560);
                            out = ui::bitmap(&rt, img.w, img.h, &img.px);
                        } else {
                            let raw = std::slice::from_raw_parts(bits as *const u8, len * 4);
                            out = ui::bitmap(&rt, w as u32, h as u32, raw);
                        }
                    }
                }
            }
            let _ = DeleteObject(bm);
        }
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        out
    }
}

fn cache_space_bmp(st: &mut S, guid: GUID, mk: MonKey, bmp: ID2D1Bitmap) {
    if guid == GUID::zeroed() {
        return;
    }
    if let Some(pos) = st.space_cache.iter().position(|(g, m, _)| *g == guid && *m == mk) {
        st.space_cache.remove(pos);
    }
    st.space_cache.push((guid, mk, bmp));
    while st.space_cache.len() > 12 {
        st.space_cache.remove(0);
    }
}

fn cache_app_bmp(st: &mut S, id: &str, mk: MonKey, bmp: ID2D1Bitmap) {
    if id.is_empty() {
        return;
    }
    if let Some(pos) = st.app_cache.iter().position(|(k, m, _)| k == id && *m == mk) {
        st.app_cache.remove(pos);
    }
    st.app_cache.push((id.to_string(), mk, bmp));
    while st.app_cache.len() > 14 {
        st.app_cache.remove(0);
    }
}

fn reg_bin(name: PCWSTR, buf: &mut [u8]) -> usize {
    let mut cb = buf.len() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops"),
            name,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut cb),
        )
        .is_ok()
    };
    if ok { cb as usize } else { 0 }
}

fn guid_of(b: &[u8]) -> GUID {
    GUID::from_values(
        u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        u16::from_le_bytes([b[4], b[5]]),
        u16::from_le_bytes([b[6], b[7]]),
        [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
    )
}

fn load_spaces_context(st: &mut S) {
    st.space_guids.clear();
    st.space_names.clear();
    st.space_cur = 0;
    let mut ids = [0u8; 16 * 32];
    let mut cur = [0u8; 16];
    let has_cur = reg_bin(w!("CurrentVirtualDesktop"), &mut cur) == 16;
    let n = reg_bin(w!("VirtualDesktopIDs"), &mut ids);
    let key = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";
    for (idx, c) in ids[..n].chunks_exact(16).enumerate() {
        let g = guid_of(c);
        if has_cur && c == cur {
            st.space_cur = st.space_guids.len();
        }
        let gs = format!(
            "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
            g.data1, g.data2, g.data3, c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15]
        );
        let sub = format!("{key}\\Desktops\\{gs}");
        let mut name = [0u16; 128];
        let mut nb = 256u32;
        let label = unsafe {
            if RegGetValueW(HKEY_CURRENT_USER, pc(&wz(&sub)), w!("Name"), RRF_RT_REG_SZ, None, Some(name.as_mut_ptr() as *mut _), Some(&mut nb)).is_ok() && name[0] != 0 {
                from_w(&name)
            } else {
                format!("Desktop {}", idx + 1)
            }
        };
        st.space_guids.push(g);
        st.space_names.push(label);
    }
    if st.space_guids.is_empty() {
        st.space_guids.push(GUID::zeroed());
        st.space_names.push("Desktop 1".into());
    }
    st.can_prev = st.space_cur > 0;
    st.can_next = st.space_cur + 1 < st.space_guids.len();
}

fn load_apps_context(st: &mut S) {
    st.app_ids = gestos::ordem_no_monitor(st.mon);
    let fg = unsafe { GetForegroundWindow() };
    let root = if fg.0.is_null() { HWND::default() } else { unsafe { GetAncestor(fg, GA_ROOTOWNER) } };
    let frente = apps::of_window(root).or_else(|| apps::of_window(fg)).map(|a| a.id.clone());
    st.app_cur = frente.as_ref().and_then(|f| st.app_ids.iter().position(|id| id == f)).unwrap_or(usize::MAX);
    st.prev_app_idx = gestos::wrap_step(st.app_cur, -1, st.app_ids.len());
    st.next_app_idx = gestos::wrap_step(st.app_cur, 1, st.app_ids.len());
    st.can_prev = st.prev_app_idx.is_some();
    st.can_next = st.next_app_idx.is_some();
}

fn build_space_preview(
    mon: RECT,
    scale: f32,
    target: GUID,
    label: String,
    capture: bool,
    vdm: Option<&IVirtualDesktopManager>,
) -> PreviewDesc {
    let mut wins = Vec::new();
    if target != GUID::zeroed() {
        if let Some(vdm) = vdm {
            unsafe {
                let mut hs = Vec::new();
                let mut h = GetTopWindow(None).unwrap_or_default();
                while !h.0.is_null() {
                    let next = GetWindow(h, GW_HWNDNEXT).unwrap_or_default();
                    let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
                    let ok = IsWindowVisible(h).as_bool()
                        && !IsIconic(h).as_bool()
                        && !apps::is_shell_window(h)
                        && !(ex.contains(WS_EX_TOOLWINDOW) && !ex.contains(WS_EX_APPWINDOW))
                        && !(!GetWindow(h, GW_OWNER).unwrap_or_default().0.is_null() && !ex.contains(WS_EX_APPWINDOW))
                        && GetWindowTextLengthW(h) > 0;
                    if ok {
                        let mut cloaked = 0u32;
                        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
                        if cloaked & 1 == 0 && vdm.GetWindowDesktopId(h).ok() == Some(target) {
                            let mut cls = [0u16; 64];
                            let n = GetClassNameW(h, &mut cls);
                            let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
                            if !mesa::is_desk_class(&cls) && cls != "Shell_TrayWnd" {
                                hs.push(h);
                            }
                        }
                    }
                    h = next;
                }
                for &h in hs.iter().rev() {
                    let mut r = RECT::default();
                    if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
                        let _ = GetWindowRect(h, &mut r);
                    }
                    if r.right - r.left < 60 || r.bottom - r.top < 40 {
                        continue;
                    }
                    let mut x = RECT::default();
                    if !IntersectRect(&mut x, &r, &mon).as_bool() {
                        continue;
                    }
                    let mut t = [0u16; 256];
                    let n = GetWindowTextW(h, &mut t);
                    let rect = rf(
                        (r.left - mon.left) as f32 / scale,
                        (r.top - mon.top) as f32 / scale,
                        (r.right - mon.left) as f32 / scale,
                        (r.bottom - mon.top) as f32 / scale,
                    );
                    let bmp = if capture {
                        let mut wr = RECT::default();
                        let _ = GetWindowRect(h, &mut wr);
                        let src = RECT { left: r.left-wr.left, right: r.right-wr.left,
                            top: r.top-wr.top, bottom: r.bottom-wr.top };
                        fotojanela::window(h, src, 0.0).and_then(|(px,w,h)| ui::bitmap(&ui::gpu()?.cast().ok()?, w,h,&px))
                    } else { None };
                    wins.push(PreviewWin {
                        rect,
                        title: String::from_utf16_lossy(&t[..n.max(0) as usize]),
                        bmp,
                    });
                }
            }
        }
    }
    PreviewDesc { label, wins }
}

fn build_app_preview(mon: RECT, scale: f32, app_id: &str) -> PreviewDesc {
    let mut label = app_id.to_string();
    let mut wins = Vec::new();
    if let Some(a) = apps::find_by_id(app_id) {
        label = a.name.clone();
        if let Some(w_) = a.wins.iter().find(|w_| !w_.minimized) {
            unsafe {
                let mut wr = RECT::default();
                if GetWindowRect(w_.hwnd, &mut wr).is_ok() {
                    let mut efb = wr;
                    let _ = DwmGetWindowAttribute(w_.hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut efb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32);
                    let mut inter = RECT::default();
                    if IntersectRect(&mut inter, &efb, &mon).as_bool() {
                        let src = RECT {
                            left: efb.left - wr.left,
                            top: efb.top - wr.top,
                            right: efb.right - wr.left,
                            bottom: efb.bottom - wr.top,
                        };
                        let corner = if IsZoomed(w_.hwnd).as_bool() { 0.0 } else { 8.0 * ui::scale(w_.hwnd) };
                        let bmp = fotojanela::window(w_.hwnd, src, corner).and_then(|(px, bw, bh)| {
                            let dc = ui::gpu()?;
                            ui::bitmap(&dc.cast().ok()?, bw, bh, &px)
                        });
                        let rect = rf(
                            (efb.left - mon.left) as f32 / scale,
                            (efb.top - mon.top) as f32 / scale,
                            (efb.right - mon.left) as f32 / scale,
                            (efb.bottom - mon.top) as f32 / scale,
                        );
                        wins.push(PreviewWin {
                            rect,
                            title: a.name.clone(),
                            bmp,
                        });
                    }
                }
            }
        }
    }
    PreviewDesc { label, wins }
}

fn ensure_neighbor(st: &mut S, dir: i32) {
    if dir < 0 {
        if st.prev_built || !st.can_prev {
            return;
        }
        st.prev_built = true;
        match st.mode {
            SlideMode::Spaces => {
                let idx = st.space_cur - 1;
                let guid = st.space_guids[idx];
                let mk = mon_key(st.mon);
                st.prev_bmp = st.space_cache.iter().find(|(g, m, _)| *g == guid && *m == mk).map(|(_, _, b)| b.clone());
                if st.prev_bmp.is_none() {
                    ensure_wall_cached(st);
                }
                st.prev_fallback = Some(build_space_preview(st.mon, sc(), guid, st.space_names[idx].clone(), st.prev_bmp.is_none(), st.vdm.as_ref()));
            }
            SlideMode::Apps => {
                if let Some(idx) = st.prev_app_idx {
                    let id = st.app_ids[idx].clone();
                    let mk = mon_key(st.mon);
                    if let Some((_, _, b)) = st.app_cache.iter().find(|(k, m, _)| k == &id && *m == mk) {
                        st.prev_bmp = Some(b.clone());
                    } else {
                        ensure_wall_cached(st);
                        st.prev_fallback = Some(build_app_preview(st.mon, sc(), &id));
                    }
                }
            }
        }
    } else if dir > 0 {
        if st.next_built || !st.can_next {
            return;
        }
        st.next_built = true;
        match st.mode {
            SlideMode::Spaces => {
                let idx = st.space_cur + 1;
                let guid = st.space_guids[idx];
                let mk = mon_key(st.mon);
                st.next_bmp = st.space_cache.iter().find(|(g, m, _)| *g == guid && *m == mk).map(|(_, _, b)| b.clone());
                if st.next_bmp.is_none() {
                    ensure_wall_cached(st);
                }
                st.next_fallback = Some(build_space_preview(st.mon, sc(), guid, st.space_names[idx].clone(), st.next_bmp.is_none(), st.vdm.as_ref()));
            }
            SlideMode::Apps => {
                if let Some(idx) = st.next_app_idx {
                    let id = st.app_ids[idx].clone();
                    let mk = mon_key(st.mon);
                    if let Some((_, _, b)) = st.app_cache.iter().find(|(k, m, _)| k == &id && *m == mk) {
                        st.next_bmp = Some(b.clone());
                    } else {
                        ensure_wall_cached(st);
                        st.next_fallback = Some(build_app_preview(st.mon, sc(), &id));
                    }
                }
            }
        }
    }
}

unsafe fn draw_cover(dc: &ID2D1DeviceContext, wall: &ID2D1Bitmap, panel: RectF) {
    let sz = wall.GetSize();
    let pw = panel.right - panel.left;
    let ph = panel.bottom - panel.top;
    let k = (pw / sz.width.max(1.0)).max(ph / sz.height.max(1.0));
    let cx = (panel.left + panel.right) / 2.0;
    let cy = (panel.top + panel.bottom) / 2.0;
    let dst = rf(cx - sz.width * k / 2.0, cy - sz.height * k / 2.0, cx + sz.width * k / 2.0, cy + sz.height * k / 2.0);
    dc.DrawBitmap(wall, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
}

unsafe fn draw_fallback_panel(
    dc: &ID2D1DeviceContext,
    st: &S,
    br: &ID2D1SolidColorBrush,
    desc: &PreviewDesc,
    panel: RectF,
) {
    if let Some(w) = &st.wall_bmp {
        draw_cover(dc, w, panel);
    } else {
        br.SetColor(&col(0.08, 0.12, 0.24, 1.0));
        dc.FillRectangle(&panel, br);
    }
    for w_ in &desc.wins {
        let r = rf(
            panel.left + w_.rect.left,
            panel.top + w_.rect.top,
            panel.left + w_.rect.right,
            panel.top + w_.rect.bottom,
        );
        if let Some(bm) = &w_.bmp {
            dc.DrawBitmap(bm, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        } else {
            br.SetColor(&col(0.11, 0.12, 0.14, 0.90));
            dc.FillRoundedRectangle(&rr(r, 10.0, 10.0), br);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.22));
            dc.DrawRoundedRectangle(&rr(r, 10.0, 10.0), br, 1.0, None);
            if let Some(tf) = &st.tf_title {
                br.SetColor(&col(1.0, 1.0, 1.0, 0.92));
                dc.DrawText(&wz(&w_.title), tf, &rf(r.left + 12.0, r.top + 10.0, r.right - 12.0, r.bottom - 10.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    }
    if desc.wins.is_empty() || desc.wins.iter().all(|w_| w_.bmp.is_none()) {
        let cx = (panel.left + panel.right) / 2.0;
        let cy = (panel.top + panel.bottom) / 2.0;
        let pw = 280.0f32;
        let ph = 56.0f32;
        let pill = rf(cx - pw / 2.0, cy - ph / 2.0, cx + pw / 2.0, cy + ph / 2.0);
        br.SetColor(&col(0.08, 0.08, 0.10, 0.78));
        dc.FillRoundedRectangle(&rr(pill, 16.0, 16.0), br);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.18));
        dc.DrawRoundedRectangle(&rr(pill, 16.0, 16.0), br, 1.0, None);
        if let Some(tf) = &st.tf_label {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.96));
            dc.DrawText(&wz(&desc.label), tf, &pill, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
}

fn clamp_crop_rect(r: RectF, wd: f32, hd: f32) -> Option<RectF> {
    let left = r.left.max(0.0).min(wd);
    let top = r.top.max(0.0).min(hd);
    let right = r.right.max(0.0).min(wd);
    let bottom = r.bottom.max(0.0).min(hd);
    (right - left > 0.5 && bottom - top > 0.5).then_some(rf(left, top, right, bottom))
}

fn clip_rect_to_mon_dip(r: RECT, mon: RECT, scale: f32) -> Option<RectF> {
    let left = r.left.max(mon.left);
    let top = r.top.max(mon.top);
    let right = r.right.min(mon.right);
    let bottom = r.bottom.min(mon.bottom);
    if right <= left || bottom <= top || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    Some(rf(
        (left - mon.left) as f32 / scale,
        (top - mon.top) as f32 / scale,
        (right - mon.left) as f32 / scale,
        (bottom - mon.top) as f32 / scale,
    ))
}

fn inflate_shadow_rect(r: RectF, wd: f32, hd: f32) -> RectF {
    rf(
        (r.left - 64.0).max(0.0),
        (r.top - 64.0).max(0.0),
        (r.right + 64.0).min(wd),
        (r.bottom + 90.0).min(hd),
    )
}

fn rects_intersect(a: RectF, b: RectF) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn expand_rect_clamped(r: RectF, pad: f32, wd: f32, hd: f32) -> RectF {
    rf(
        (r.left - pad).max(0.0),
        (r.top - pad).max(0.0),
        (r.right + pad).min(wd),
        (r.bottom + pad).min(hd),
    )
}

fn widget_erase_alpha(widget: RectF, source_windows: &[RectF], wd: f32, hd: f32, offset_abs: f32) -> f32 {
    let base_fade = offset_abs.clamp(0.0, 1.0);
    let shadow_fade = (offset_abs * 6.0).clamp(0.0, 1.0);
    if source_windows.iter().any(|&w| rects_intersect(widget, w)) {
        if offset_abs > 0.0005 { 1.0 } else { 0.0 }
    } else if source_windows.iter().any(|&w| rects_intersect(widget, inflate_shadow_rect(w, wd, hd))) {
        base_fade.max(shadow_fade)
    } else {
        base_fade
    }
}

fn enqueue_switch_dir(queue: &mut VecDeque<i32>, dir: i32, max_len: usize) {
    if dir != 0 && queue.len() < max_len {
        queue.push_back(if dir > 0 { 1 } else { -1 });
    }
}

fn should_queue_keyboard_switch(slide_active: bool, reveal_active: bool) -> bool {
    slide_active || reveal_active
}

unsafe fn draw(dc: &ID2D1DeviceContext, scale: f32) {
    let st = s();
    let wd = ww() / scale;
    let hd = hh() / scale;
    dc.Clear(Some(&col(0.0, 0.0, 0.0, 1.0)));
    let mut br_opt: Option<ID2D1SolidColorBrush> = None;
    if st.mode == SlideMode::Spaces {
        if let (Some(wall), Some(current)) = (&st.wall_bmp, &st.cur_bmp) {
            let screen = rf(0.0, 0.0, wd, hd);
            dc.DrawBitmap(current, Some(&screen), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
            let crop_alpha = |bmp: &ID2D1Bitmap, r: RectF, dx: f32, alpha: f32| {
                let Some(cr) = clamp_crop_rect(r, wd, hd) else { return };
                let sz = bmp.GetSize();
                let src = rf(
                    cr.left * sz.width / wd,
                    cr.top * sz.height / hd,
                    cr.right * sz.width / wd,
                    cr.bottom * sz.height / hd,
                );
                let dst = rf(cr.left + dx, cr.top, cr.right + dx, cr.bottom);
                dc.DrawBitmap(bmp, Some(&dst), alpha.clamp(0.0, 1.0), D2D1_INTERPOLATION_MODE_LINEAR, Some(&src), None);
            };
            let dx = st.offset * wd;
            for &r in &st.source_windows {
                crop_alpha(wall, r, 0.0, 1.0);
            }
            let shadow_fade = (st.offset.abs() * 6.0).clamp(0.0, 1.0);
            if shadow_fade > 0.01 {
                for &r in &st.source_windows {
                    crop_alpha(wall, inflate_shadow_rect(r, wd, hd), 0.0, shadow_fade);
                }
            }
            if let Some(dr) = st.dock_punch_rect {
                crop_alpha(wall, dr, 0.0, 1.0);
            }
            let offset_abs = st.offset.abs();
            for &r in &st.widget_rects {
                let alpha = widget_erase_alpha(r, &st.source_windows, wd, hd, offset_abs);
                if alpha > 0.01 {
                    crop_alpha(wall, expand_rect_clamped(r, 2.0, wd, hd), 0.0, alpha);
                }
            }
            for &r in &st.source_windows {
                crop_alpha(current, r, dx, 1.0);
            }
            if dx.abs() > 0.5 {
                let (preview, cached, dest) = if dx < 0.0 {
                    (&st.next_fallback, &st.next_bmp, dx + wd)
                } else {
                    (&st.prev_fallback, &st.prev_bmp, dx - wd)
                };
                if let Some(desc) = preview {
                    for win in &desc.wins {
                        let Some(cr) = clamp_crop_rect(win.rect, wd, hd) else { continue };
                        if let Some(bitmap) = cached {
                            crop_alpha(bitmap, cr, dest, 1.0);
                        } else {
                            let dst = rf(cr.left + dest, cr.top, cr.right + dest, cr.bottom);
                            if let Some(bitmap) = &win.bmp {
                                let sz = bitmap.GetSize();
                                let rw = (win.rect.right - win.rect.left).max(1.0);
                                let rh = (win.rect.bottom - win.rect.top).max(1.0);
                                let src = rf(
                                    (cr.left - win.rect.left) * sz.width / rw,
                                    (cr.top - win.rect.top) * sz.height / rh,
                                    (cr.right - win.rect.left) * sz.width / rw,
                                    (cr.bottom - win.rect.top) * sz.height / rh,
                                );
                                dc.DrawBitmap(bitmap, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, Some(&src), None);
                            } else {
                                if br_opt.is_none() {
                                    br_opt = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None).ok();
                                }
                                if let Some(br) = br_opt.as_ref() {
                                    br.SetColor(&col(0.11, 0.12, 0.14, 0.9));
                                    dc.FillRoundedRectangle(&rr(dst, 8.0, 8.0), br);
                                    if let Some(tf) = &st.tf_title {
                                        br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
                                        dc.DrawText(&wz(&win.title), tf, &dst, br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            for &r in &st.chrome_rects {
                crop_alpha(current, r, 0.0, 1.0);
            }
            return;
        }
    }
    let Some(br) = br_opt.or_else(|| dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None).ok()) else { return };
    let stride = wd + GUTTER_DIP;

    let draw_slot = |x: f32, bmp: &Option<ID2D1Bitmap>, desc: &Option<PreviewDesc>| {
        if x + wd <= 0.0 || x >= wd {
            return;
        }
        let panel = rf(x, 0.0, x + wd, hd);
        dc.PushAxisAlignedClip(&panel, D2D1_ANTIALIAS_MODE_ALIASED);
        if let Some(b) = bmp {
            dc.DrawBitmap(b, Some(&panel), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
        } else if let Some(d) = desc {
            draw_fallback_panel(dc, st, &br, d, panel);
        }
        dc.PopAxisAlignedClip();
        // Subtle 1 DIP macOS sheet edge divider
        br.SetColor(&col(1.0, 1.0, 1.0, 0.10));
        dc.FillRectangle(&rf(x, 0.0, x + 1.0, hd), &br);
        dc.FillRectangle(&rf(x + wd - 1.0, 0.0, x + wd, hd), &br);
    };

    if st.can_prev {
        draw_slot((st.offset - 1.0) * stride, &st.prev_bmp, &st.prev_fallback);
    }
    draw_slot(st.offset * stride, &st.cur_bmp, &None);
    if st.can_next {
        draw_slot((st.offset + 1.0) * stride, &st.next_bmp, &st.next_fallback);
    }
}

fn paint() {
    let st = s();
    if st.wnd.0.is_null() || !st.open {
        return;
    }
    let scale = sc();
    let Some(dc) = ui::gpu_begin(&mut st.s, ww() as i32, hh() as i32, scale) else { return };
    unsafe { draw(&dc, scale) };
    ui::gpu_end(&mut s().s);
}

fn finish_hide() {
    let st = s();
    let was_committed_space = st.committed && st.mode == SlideMode::Spaces;
    let was_cancelled_space = !st.committed && st.mode == SlideMode::Spaces;
    ui::frame_clock(st.wnd, WM_SLIDE_FRAME, false);
    unsafe {
        let _ = KillTimer(st.wnd, T_SLIDE_HIDE);
    }
    st.pending_space = None;
    st.open = false;
    st.scrub_active = false;
    st.committed = false;
    st.settle_target = None;
    st.settle_omega = 0.0;
    st.raw_offset = 0.0;
    st.offset = 0.0;
    st.vel = 0.0;
    st.cur_bmp = None;
    st.prev_bmp = None;
    st.next_bmp = None;
    st.prev_built = false;
    st.next_built = false;
    st.prev_fallback = None;
    st.next_fallback = None;
    st.source_windows.clear();
    st.chrome_rects.clear();
    st.dock_punch_rect = None;
    st.widget_rects.clear();
    SLIDE_ACTIVE.store(false, Ordering::Release);
    if was_committed_space {
        if !mesa::sync_workspace_change() {
            crate::sombras::workspace_changed();
        }
    } else if was_cancelled_space {
        mesa::resume_after_slide_cancel();
    }
    unsafe {
        if !st.wnd.0.is_null() {
            let _ = ShowWindow(st.wnd, SW_HIDE);
        }
    }
    dispatch_next_queued();
}

fn dispatch_next_queued() {
    if is_active() || mesa::is_revealing() {
        return;
    }
    if let Some(next_dir) = s().queued_dirs.pop_front() {
        crate::shell::na_interface(Box::new(move || keyboard_switch(next_dir)));
    }
}

pub fn on_reveal_finished() {
    dispatch_next_queued();
}

fn send_win_ctrl_arrow(dir: i32) {
    let arrow = if dir > 0 { VK_RIGHT } else { VK_LEFT };
    let seq = [
        (VK_LWIN, false, false),
        (VK_LCONTROL, false, false),
        (arrow, false, true),
        (arrow, true, true),
        (VK_LCONTROL, true, false),
        (VK_LWIN, true, false),
    ];
    let inputs: Vec<INPUT> = seq
        .iter()
        .map(|&(vk, up, ext)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: (if up { KEYEVENTF_KEYUP } else { KEYEVENTF_EVENT_FLAGS_ZERO }) | (if ext { KEYEVENTF_EXTENDEDKEY } else { KEYEVENTF_EVENT_FLAGS_ZERO }),
                    time: 0,
                    dwExtraInfo: KEY_MARK,
                },
            },
        })
        .collect();
    unsafe {
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}
const KEYEVENTF_EVENT_FLAGS_ZERO: KEYBD_EVENT_FLAGS = KEYBD_EVENT_FLAGS(0);

fn commit_switch(st: &mut S, target: i32) {
    let dir = -target; // target = -1 -> Next (+1); target = 1 -> Prev (-1)
    match st.mode {
        SlideMode::Spaces => {
            let idx = (st.space_cur as isize + dir as isize) as usize;
            if idx < st.space_guids.len() {
                log!("espaco_slide: mesa {} -> {}", st.space_cur + 1, idx + 1);
                st.pending_space = Some((st.space_guids[idx], std::time::Instant::now()));
                crate::sombras::prepare_workspace_switch();
                if !mesas::switch(idx) {
                    send_win_ctrl_arrow(dir);
                }
            }
        }
        SlideMode::Apps => {
            let target_idx = if dir > 0 { st.next_app_idx } else { st.prev_app_idx };
            if let Some(idx) = target_idx {
                if let Some(id) = st.app_ids.get(idx).cloned() {
                    log!("espaco_slide: app -> {}", id);
                    gestos::activate_app_by_id(&id);
                }
            }
        }
    }
    st.committed = true;
}

pub fn keyboard_switch(dir: i32) {
    if crate::missioncontrol::is_open() {
        s().queued_dirs.clear();
        crate::missioncontrol::switch_desk_delta(dir);
        return;
    }
    if !anim::workspace_anims() || comum::weather_sky::windows_reduces_motion() || s().wnd.0.is_null() {
        s().queued_dirs.clear();
        send_win_ctrl_arrow(dir);
        return;
    }
    if should_queue_keyboard_switch(is_active(), mesa::is_revealing()) {
        if !is_active() || s().mode == SlideMode::Spaces {
            enqueue_switch_dir(&mut s().queued_dirs, dir, 4);
        }
        return;
    }
    scrub_begin_inner(SlideMode::Spaces, false);
    if (dir < 0 && !s().can_prev) || (dir > 0 && !s().can_next) {
        s().queued_dirs.clear();
        finish_hide();
        send_win_ctrl_arrow(dir);
        return;
    }
    let st = s();
    ensure_neighbor(st, dir);
    st.scrub_active = false;
    st.vel = -3.0 * dir as f32;
    st.settle_omega = 22.0;
    st.settle_target = Some(-dir);
    st.last_ms = anim::now();
    ui::frame_clock(st.wnd, WM_SLIDE_FRAME, true);
}

pub fn scrub_begin(mode: SlideMode) {
    scrub_begin_inner(mode, true);
}

fn scrub_begin_inner(mode: SlideMode, clear_queue: bool) {
    let st = s();
    if st.wnd.0.is_null() || (mode == SlideMode::Spaces && !anim::workspace_anims()) {
        return;
    }
    if clear_queue {
        st.queued_dirs.clear();
    }
    let target_mon = ui::cursor_monitor_rect();
    if st.open {
        if st.committed || st.mode != mode || mon_key(st.mon) != mon_key(target_mon) {
            finish_hide();
        } else {
            // Mid-flight catch on the same slide session
            ui::frame_clock(st.wnd, WM_SLIDE_FRAME, false);
            unsafe {
                let _ = KillTimer(st.wnd, T_SLIDE_HIDE);
            }
            st.scrub_active = true;
            st.settle_target = None;
            st.raw_offset = st.offset;
            st.vel = 0.0;
            paint();
            return;
        }
    }
    if mode == SlideMode::Spaces {
        mesa::pause_reveal_for_slide();
    }
    st.mon = target_mon;
    let gen = ui::gpu_geracao();
    if st.gpu_gen != gen {
        st.gpu_gen = gen;
        st.wall_cache.clear();
        st.space_cache.clear();
        st.app_cache.clear();
    }
    let cur_bmp = capture_monitor(st.mon);
    // move the hidden overlay to this monitor right away so sc() reads its DPI
    unsafe {
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, st.mon.left, st.mon.top, ww() as i32, hh() as i32, SWP_NOACTIVATE);
    }
    let mk = mon_key(st.mon);
    st.cur_bmp = cur_bmp.clone();
    st.prev_bmp = None;
    st.next_bmp = None;
    st.prev_built = false;
    st.next_built = false;
    st.prev_fallback = None;
    st.next_fallback = None;
    st.dock_punch_rect = None;
    st.mode = mode;

    match mode {
        SlideMode::Spaces => {
            load_spaces_context(st);
            if st.vdm.is_none() {
                st.vdm = unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL).ok() };
            }
            st.wall_bmp = None;
            st.wall_key.clear();
            if let Some((id, _, settled)) = mesa::papel_identity() {
                if settled {
                    if let Some(pos) = st.wall_cache.iter().position(|(k, _)| *k == id) {
                        let item = st.wall_cache.remove(pos);
                        st.wall_bmp = Some(item.1.clone());
                        st.wall_cache.push(item);
                    }
                }
                if st.wall_bmp.is_none() {
                    let mut fetch_key = 0usize;
                    if let Some((_, Some((w, h, pixels)))) = mesa::papel(&mut fetch_key) {
                        if let Some(bm) = ui::gpu().and_then(|dc| ui::bitmap(&dc.cast().ok()?, w as u32, h as u32, &pixels)) {
                            if settled && id != 0 {
                                st.wall_cache.retain(|(k, _)| *k != id);
                                st.wall_cache.push((id, bm.clone()));
                                while st.wall_cache.len() > 4 {
                                    st.wall_cache.remove(0);
                                }
                            }
                            st.wall_bmp = Some(bm);
                        }
                    }
                }
            } else if let Some((_, Some((w, h, pixels)))) = mesa::papel(&mut 0) {
                st.wall_bmp = ui::gpu().and_then(|dc| ui::bitmap(&dc.cast().ok()?, w as u32, h as u32, &pixels));
            }
            if st.wall_bmp.is_none() {
                ensure_wall_cached(st);
            }
            let guid = st.space_guids.get(st.space_cur).copied().unwrap_or(GUID::zeroed());
            st.source_windows = build_space_preview(st.mon, sc(), guid, String::new(), false, st.vdm.as_ref())
                .wins.into_iter().map(|win| win.rect).collect();
            let k = sc();
            let mut chrome = Vec::new();
            let mb = crate::menubar::hwnd();
            if !mb.0.is_null() && unsafe { IsWindowVisible(mb) }.as_bool() {
                let mut rect = RECT::default();
                if unsafe { GetWindowRect(mb, &mut rect) }.is_ok() {
                    if let Some(mr) = clip_rect_to_mon_dip(rect, st.mon, k) {
                        chrome.push(mr);
                    }
                }
            }
            st.chrome_rects = chrome;
            st.dock_punch_rect = crate::dock::vidro().and_then(|r| clip_rect_to_mon_dip(r, st.mon, k));
            st.widget_rects = crate::widgets::areas().into_iter().filter_map(|r| clip_rect_to_mon_dip(r, st.mon, k)).collect();
            if let (Some(g), Some(b)) = (st.space_guids.get(st.space_cur).copied(), cur_bmp) {
                cache_space_bmp(st, g, mk, b);
            }
        }
        SlideMode::Apps => {
            load_apps_context(st);
            if let (Some(id), Some(b)) = (st.app_ids.get(st.app_cur).cloned(), cur_bmp) {
                cache_app_bmp(st, &id, mk, b);
            }
        }
    }

    unsafe {
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, st.mon.left, st.mon.top, ww() as i32, hh() as i32, SWP_NOACTIVATE);
    }
    st.open = true;
    st.scrub_active = true;
    st.committed = false;
    st.raw_offset = 0.0;
    st.offset = 0.0;
    st.vel = 0.0;
    st.settle_target = None;
    SLIDE_ACTIVE.store(true, Ordering::Release);
    paint();
    unsafe {
        let _ = ShowWindow(st.wnd, SW_SHOWNOACTIVATE);
    }
    if mode == SlideMode::Spaces {
        crate::dock::raise();
    }
}

pub fn scrub_update(delta_norm: f32) {
    let st = s();
    if !st.open || !st.scrub_active {
        return;
    }
    st.raw_offset = (st.raw_offset + delta_norm).clamp(-1.6, 1.6);
    st.offset = apply_bounds(st.raw_offset, st.can_prev, st.can_next);
    if st.offset < -0.004 && st.can_next && !st.next_built {
        ensure_neighbor(st, 1);
    } else if st.offset > 0.004 && st.can_prev && !st.prev_built {
        ensure_neighbor(st, -1);
    }
    paint();
}

pub fn scrub_end(vel_norm_per_sec: f32) {
    let st = s();
    if !st.open || !st.scrub_active {
        return;
    }
    st.scrub_active = false;
    let target = slide_settle_target(st.offset, vel_norm_per_sec, st.can_prev, st.can_next);
    if target != 0 {
        ensure_neighbor(st, -target);
    }
    st.vel = vel_norm_per_sec.clamp(-5.0, 5.0);
    st.settle_omega = if st.mode == SlideMode::Spaces { 13.5 } else { 13.0 };
    st.settle_target = Some(target);
    st.last_ms = anim::now();
    ui::frame_clock(st.wnd, WM_SLIDE_FRAME, true);
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            LRESULT(0)
        }
        WM_SLIDE_FRAME => {
            ui::frame_ack(h, WM_SLIDE_FRAME);
            if let Some(target) = st.settle_target {
                let now = anim::now();
                let dt = ((now - st.last_ms) / 1000.0).clamp(0.001, 0.05) as f32;
                st.last_ms = now;
                let base_omega = if st.settle_omega > 0.0 { st.settle_omega } else { 14.0 };
                let omega = base_omega / anim::velocidade().max(0.5);
                let (next_pos, next_vel) = step_spring(st.offset, st.vel, target as f32, dt, omega);
                st.offset = next_pos;
                st.vel = next_vel;
                paint();
                if (st.offset - target as f32).abs() < 0.004 && st.vel.abs() < 0.04 {
                    st.offset = target as f32;
                    st.vel = 0.0;
                    st.settle_target = None;
                    ui::frame_clock(h, WM_SLIDE_FRAME, false);
                    if target == 0 {
                        finish_hide();
                    } else {
                        paint();
                        commit_switch(st, target);
                        SetTimer(h, T_SLIDE_HIDE, 35, None);
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER if w_.0 == T_SLIDE_HIDE => {
            if let Some((id, since)) = st.pending_space {
                if since.elapsed().as_millis() < 500 && crate::espacos::active_id().map(|b| guid_of(&b)) != Some(id) {
                    return LRESULT(0);
                }
            }
            st.pending_space = None;
            let _ = KillTimer(h, T_SLIDE_HIDE);
            finish_hide();
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(h, m, w_, l),
    }
}

pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: hi,
            lpszClassName: w!("ShellEspacoSlide"),
            ..Default::default()
        });
        st.wnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT,
            w!("ShellEspacoSlide"),
            w!(""),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            hi,
            None,
        )
        .unwrap_or_default();
        if st.wnd.0.is_null() {
            return false;
        }
        apps::ours().push(st.wnd);
        st.s.hwnd = st.wnd;
        ui::gpu_soltar_escondida(&mut st.s as *mut _);
    }
    let tl = ui::format(18.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    let tt = ui::format(13.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    unsafe {
        let _ = tl.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = tt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let trim = DWRITE_TRIMMING {
            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
            delimiter: 0,
            delimiterCount: 0,
        };
        let _ = tt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        let _ = tt.SetTrimming(&trim, None);
    }
    st.tf_label = Some(tl);
    st.tf_title = Some(tt);
    true
}

#[cfg(test)]
mod espaco_slide_tests {
    use super::*;

    #[test]
    fn rubber_band_edge_is_monotonic_odd_and_bounded() {
        assert_eq!(rubber_band_edge(0.0, 0.28), 0.0);
        let a = rubber_band_edge(0.1, 0.28);
        let b = rubber_band_edge(0.5, 0.28);
        let c = rubber_band_edge(5.0, 0.28);
        assert!(a > 0.0 && b > a && c > b && c < 0.28);
        assert!((rubber_band_edge(-0.3, 0.28) + rubber_band_edge(0.3, 0.28)).abs() < 1e-6);
    }

    #[test]
    fn apply_bounds_clamps_with_rubber_band_when_no_neighbor() {
        assert_eq!(apply_bounds(-0.4, true, true), -0.4);
        assert_eq!(apply_bounds(0.6, true, true), 0.6);
        let left_edge = apply_bounds(-0.5, true, false);
        assert!(left_edge < 0.0 && left_edge > -0.28);
        let right_edge = apply_bounds(0.5, false, true);
        assert!(right_edge > 0.0 && right_edge < 0.28);
        let beyond_next = apply_bounds(-1.5, true, true);
        assert!(beyond_next < -1.0 && beyond_next > -1.28);
    }

    #[test]
    fn slide_settle_target_respects_velocity_and_bounds() {
        assert_eq!(slide_settle_target(-0.6, 0.0, true, true), -1);
        assert_eq!(slide_settle_target(-0.2, -1.5, true, true), -1);
        assert_eq!(slide_settle_target(0.2, 1.5, true, true), 1);
        assert_eq!(slide_settle_target(0.2, 0.0, true, true), 0);
        assert_eq!(slide_settle_target(-0.6, -2.0, true, false), 0);
        assert_eq!(slide_settle_target(0.6, 2.0, false, true), 0);
    }

    #[test]
    fn mon_key_distinguishes_displays() {
        let primary = RECT { left: 0, top: 0, right: 1600, bottom: 1000 };
        let above = RECT { left: 0, top: -900, right: 1600, bottom: 0 };
        let portrait = RECT { left: 1600, top: -1253, right: 2500, bottom: 347 };
        assert_ne!(mon_key(primary), mon_key(above));
        assert_ne!(mon_key(primary), mon_key(portrait));
        assert_ne!(mon_key(above), mon_key(portrait));
        assert_eq!(mon_key(primary), (0, 0, 1600, 1000));
    }

    #[test]
    fn step_spring_converges_cleanly_without_nan() {
        let (mut p, mut v) = (-0.4f32, -2.0f32);
        for _ in 0..80 {
            let (np, nv) = step_spring(p, v, -1.0, 1.0 / 120.0, 22.0);
            p = np;
            v = nv;
            assert!(p.is_finite() && v.is_finite());
        }
        assert!((p + 1.0).abs() < 0.01);
        assert_eq!(step_spring(f32::NAN, 1.0, 0.0, 0.016, 22.0), (0.0, 0.0));
    }

    #[test]
    fn clamp_crop_rect_clips_and_rejects_empty_areas() {
        let clipped = clamp_crop_rect(rf(-40.0, 10.0, 500.0, 1200.0), 1920.0, 1080.0).unwrap();
        assert_eq!(clipped.left, 0.0);
        assert_eq!(clipped.top, 10.0);
        assert_eq!(clipped.right, 500.0);
        assert_eq!(clipped.bottom, 1080.0);
        assert!(clamp_crop_rect(rf(-200.0, 0.0, -5.0, 100.0), 1920.0, 1080.0).is_none());
        assert!(clamp_crop_rect(rf(1920.0, 0.0, 2100.0, 100.0), 1920.0, 1080.0).is_none());
    }

    #[test]
    fn clip_rect_to_mon_dip_clips_and_rejects_off_monitor_rects() {
        let mon = RECT { left: 100, top: 200, right: 2020, bottom: 1280 };
        let inside = clip_rect_to_mon_dip(RECT { left: 200, top: 250, right: 400, bottom: 350 }, mon, 2.0).unwrap();
        assert_eq!((inside.left, inside.top, inside.right, inside.bottom), (50.0, 25.0, 150.0, 75.0));

        let partial = clip_rect_to_mon_dip(RECT { left: 0, top: 100, right: 500, bottom: 1400 }, mon, 1.0).unwrap();
        assert_eq!((partial.left, partial.top, partial.right, partial.bottom), (0.0, 0.0, 400.0, 1080.0));

        // Rect completely below monitor (e.g. hidden dock) or on another monitor returns None
        assert!(clip_rect_to_mon_dip(RECT { left: 100, top: 1280, right: 2020, bottom: 1400 }, mon, 1.0).is_none());
        assert!(clip_rect_to_mon_dip(RECT { left: 2020, top: 200, right: 3940, bottom: 1280 }, mon, 1.0).is_none());
        assert!(clip_rect_to_mon_dip(RECT { left: 200, top: 250, right: 400, bottom: 350 }, mon, 0.0).is_none());
    }

    #[test]
    fn inflate_shadow_rect_expands_and_clamps_to_screen() {
        let mid = inflate_shadow_rect(rf(200.0, 200.0, 600.0, 500.0), 1920.0, 1080.0);
        assert_eq!((mid.left, mid.top, mid.right, mid.bottom), (136.0, 136.0, 664.0, 590.0));

        let edge = inflate_shadow_rect(rf(10.0, 20.0, 1900.0, 1060.0), 1920.0, 1080.0);
        assert_eq!((edge.left, edge.top, edge.right, edge.bottom), (0.0, 0.0, 1920.0, 1080.0));
    }

    #[test]
    fn widget_erase_alpha_eliminates_window_and_shadow_cutouts() {
        let widget_under_win = rf(40.0, 80.0, 220.0, 240.0);
        let widget_near_shadow = rf(260.0, 80.0, 420.0, 240.0);
        let widget_far = rf(900.0, 80.0, 1080.0, 240.0);
        let wins = [rf(150.0, 60.0, 240.0, 300.0)];

        assert_eq!(widget_erase_alpha(widget_under_win, &wins, 1920.0, 1080.0, 0.0), 0.0);
        assert_eq!(widget_erase_alpha(widget_under_win, &wins, 1920.0, 1080.0, 0.01), 1.0);
        assert!((widget_erase_alpha(widget_near_shadow, &wins, 1920.0, 1080.0, 0.1) - 0.6).abs() < 1e-5);
        assert!((widget_erase_alpha(widget_far, &wins, 1920.0, 1080.0, 0.1) - 0.1).abs() < 1e-5);
    }

    #[test]
    fn queued_keyboard_switches_wait_for_slide_or_reveal_and_preserve_order() {
        assert!(!should_queue_keyboard_switch(false, false));
        assert!(should_queue_keyboard_switch(true, false));
        assert!(should_queue_keyboard_switch(false, true));
        assert!(should_queue_keyboard_switch(true, true));

        let mut q = VecDeque::new();
        enqueue_switch_dir(&mut q, 0, 4);
        enqueue_switch_dir(&mut q, 5, 4);
        enqueue_switch_dir(&mut q, -3, 4);
        enqueue_switch_dir(&mut q, 1, 4);
        enqueue_switch_dir(&mut q, -1, 4);
        enqueue_switch_dir(&mut q, 1, 4); // capped at max_len=4
        assert_eq!(q.into_iter().collect::<Vec<_>>(), vec![1, -1, 1, -1]);
    }
}
