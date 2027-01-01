//! main.cpp (4ª parte): o desenho — cores, ícones da barra de ferramentas, pastas, documentos, discos, botões da janela,
//! barra lateral, barra de ferramentas, ícones dos itens, etiquetas, tamanhos e datas.
#![allow(dead_code)]

use std::collections::HashMap;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};
use comum::windows::Win32::System::WindowsProgramming::{DRIVE_CDROM, DRIVE_REMOTE, DRIVE_REMOVABLE};
use comum::*;

use crate::base::*;
use crate::estado::*;
use crate::pasta::*;
use crate::{pastacor, tags, thumbs};

#[derive(Clone, Copy)]
pub struct Palette {
    pub side: Cor,
    pub content: Cor,
    pub text: Cor,
    pub text2: Cor,
    pub line: Cor,
    pub hover: Cor,
    pub sel_icon: Cor,
    pub accent: Cor,
    pub field: Cor,
    pub inactive_sel: Cor,
    pub bar: Cor,
}
fn colors_base() -> Palette {
    let c = col;
    if s().dark {
        return Palette { side: c(0.0, 0.0, 0.0, 0.22), content: c(0.118, 0.118, 0.125, 1.0), text: c(0.96, 0.96, 0.97, 1.0), text2: c(1.0, 1.0, 1.0, 0.5), line: c(1.0, 1.0, 1.0, 0.1), hover: c(1.0, 1.0, 1.0, 0.08), sel_icon: c(1.0, 1.0, 1.0, 0.12), accent: c(0.04, 0.42, 0.92, 1.0), field: c(1.0, 1.0, 1.0, 0.08), inactive_sel: c(1.0, 1.0, 1.0, 0.22), bar: c(0.188, 0.196, 0.196, 1.0) };
    }
    Palette { side: c(0.0, 0.0, 0.0, 0.0), content: c(1.0, 1.0, 1.0, 1.0), text: c(0.11, 0.11, 0.12, 1.0), text2: c(0.0, 0.0, 0.0, 0.5), line: c(0.0, 0.0, 0.0, 0.09), hover: c(0.0, 0.0, 0.0, 0.06), sel_icon: c(0.0, 0.0, 0.0, 0.09), accent: c(0.0, 0.39, 0.88, 1.0), field: c(0.0, 0.0, 0.0, 0.05), inactive_sel: c(0.0, 0.0, 0.0, 0.14), bar: c(0.985, 0.985, 0.985, 1.0) }
}
/// Tahoe: o fundo da janela leva um pouco da cor do papel de parede
pub fn colors() -> Palette {
    let mut p = colors_base();
    if crate::golden() {
        p.content = if s().dark { rgb(30, 30, 30, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) }; // Golden Gate: branco puro
    } else if s().tahoe {
        p.content = app2d::tinted(p.content);
    }
    p.accent = crate::accent(false);
    if !s().tahoe && crate::leopard_theme() {
        p.side = leopard::sidebar(s().win_active, s().dark); // Leopard: barra lateral azul-acinzentada, opaca
    }
    if !s().tahoe && crate::system1_theme() {
        // System 1: só preto e branco; a seleção é a inversão (preto chapado com o texto branco)
        let (pr, br_) = (col(0.0, 0.0, 0.0, 1.0), col(1.0, 1.0, 1.0, 1.0));
        p = Palette { side: br_, content: br_, text: pr, text2: pr, line: pr, hover: col(0.0, 0.0, 0.0, 0.12), sel_icon: col(0.0, 0.0, 0.0, 0.25), accent: pr, field: br_, inactive_sel: col(0.0, 0.0, 0.0, 0.5), bar: br_ };
    }
    p
}
pub fn round_stroke() -> Option<ID2D1StrokeStyle> {
    static R: Global<Option<ID2D1StrokeStyle>> = Global::new(None);
    if R.get().is_none() {
        let sp = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() };
        *R.get() = unsafe { app2d::d2d().CreateStrokeStyle(&sp, None).ok() };
    }
    R.get().clone()
}
pub fn line(rt: &ID2D1RenderTarget, b: &ID2D1Brush, x1: f32, y1: f32, x2: f32, y2: f32, w_: f32) {
    unsafe { rt.DrawLine(pt(x1, y1), pt(x2, y2), b, w_, round_stroke().as_ref()) }
}
/// Traça uma polilinha num único PathGeometry para evitar sobreposição dupla de alfa nos vértices
pub fn polyline(rt: &ID2D1RenderTarget, b: &ID2D1Brush, pts: &[Ponto], w_: f32, closed: bool) {
    if pts.len() < 2 {
        return;
    }
    unsafe {
        let Ok(g) = app2d::d2d().CreatePathGeometry() else { return };
        if let Ok(sk) = g.Open() {
            sk.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
            for p in &pts[1..] {
                sk.AddLine(*p);
            }
            sk.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            let _ = sk.Close();
            rt.DrawGeometry(&g, b, w_, round_stroke().as_ref());
        }
    }
}
/// Traça vários segmentos num único PathGeometry para evitar escurecimento/clareamento nos cruzamentos com alfa < 1
pub fn strokes(rt: &ID2D1RenderTarget, b: &ID2D1Brush, segs: &[(Ponto, Ponto)], w_: f32) {
    if segs.is_empty() {
        return;
    }
    unsafe {
        let Ok(g) = app2d::d2d().CreatePathGeometry() else { return };
        if let Ok(sk) = g.Open() {
            for &(p1, p2) in segs {
                sk.BeginFigure(p1, D2D1_FIGURE_BEGIN_HOLLOW);
                sk.AddLine(p2);
                sk.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            let _ = sk.Close();
            rt.DrawGeometry(&g, b, w_, round_stroke().as_ref());
        }
    }
}
pub fn draw_glyph(rt: &ID2D1RenderTarget, g: u16, r: RectF, b: &ID2D1Brush, tf: Option<&IDWriteTextFormat>) {
    unsafe {
        // o SF Symbol do macOS no lugar do glifo da Segoe (barra de ferramentas, menus, lista)
        if comum::simbolo::texto_icone(rt, &String::from_utf16_lossy(&[g]), tf.unwrap_or(&s().f.glyph), r, b) {
            return;
        }
        rt.DrawText(&[g], tf.unwrap_or(&s().f.glyph), &r, b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    }
}
pub fn text(rt: &ID2D1RenderTarget, t: &str, tf: &IDWriteTextFormat, r: RectF, b: &ID2D1Brush) {
    if t.is_empty() {
        return;
    }
    unsafe { rt.DrawText(&w(t), tf, &r, b, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, DWRITE_MEASURING_MODE_NATURAL) }
}
pub fn br(c: &ID2D1SolidColorBrush) -> ID2D1Brush {
    c.cast().unwrap()
}
pub unsafe fn fill_rr(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, r: RectF, rad: f32, cor: Cor) {
    b.SetColor(&cor);
    rt.FillRoundedRectangle(&rr(r, rad, rad), b);
}
pub unsafe fn stroke_rr(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, r: RectF, rad: f32, cor: Cor, w_: f32) {
    b.SetColor(&cor);
    rt.DrawRoundedRectangle(&rr(r, rad, rad), b, w_, None);
}
pub unsafe fn gradient(rt: &ID2D1RenderTarget, stops: &[(f32, Cor)], a: Ponto, b: Ponto) -> Option<ID2D1LinearGradientBrush> {
    let st: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
    let gs = rt.CreateGradientStopCollection(&st, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
    rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: a, endPoint: b }, None, &gs).ok()
}
pub unsafe fn fill_poly(rt: &ID2D1RenderTarget, b: &ID2D1Brush, pts: &[Ponto]) {
    let Ok(g) = app2d::d2d().CreatePathGeometry() else { return };
    if let Ok(sk) = g.Open() {
        sk.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
        for p in &pts[1..] {
            sk.AddLine(*p);
        }
        sk.EndFigure(D2D1_FIGURE_END_CLOSED);
        let _ = sk.Close();
        rt.FillGeometry(&g, b, None);
    }
}
/// Tahoe: cápsula de vidro (sombra fraca, véu claro e fio de luz), como tahoe::Capsule do C++
pub unsafe fn capsule(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, r: RectF, dark: bool) {
    let rad = (r.bottom - r.top) / 2.0;
    fill_rr(rt, b, rf(r.left, r.top + 1.0, r.right, r.bottom + 1.5), rad, col(0.0, 0.0, 0.0, if dark { 0.22 } else { 0.045 }));
    fill_rr(rt, b, r, rad, if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.962, 0.965, 0.972, 0.94) });
    stroke_rr(rt, b, inflate(r, -0.5), rad - 0.5, if dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.06) }, 1.0);
}

// ---- ícones da barra de ferramentas: traço fino e pontas arredondadas, desenhados aqui mesmo
/// Leopard: os glifos pretos cheios da barra do Finder do 10.5
unsafe fn draw_tool_icon_leopard(rt: &ID2D1RenderTarget, k: usize, r: RectF, b: &ID2D1Brush) -> bool {
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let arrow = |ax: f32| fill_poly(rt, b, &[pt(ax - 3.5, cy - 1.8), pt(ax + 3.5, cy - 1.8), pt(ax, cy + 2.2)]);
    match k {
        TB_BACK => fill_poly(rt, b, &[pt(cx - 4.5, cy), pt(cx + 3.5, cy - 5.5), pt(cx + 3.5, cy + 5.5)]),
        TB_FWD => fill_poly(rt, b, &[pt(cx + 4.5, cy), pt(cx - 3.5, cy - 5.5), pt(cx - 3.5, cy + 5.5)]),
        TB_V_ICONS => {
            if r.right - r.left > 40.0 {
                return false; // recolhido: o desenho comum
            }
            for i in 0..4 {
                let (qx, qy) = (cx - 6.5 + (i % 2) as f32 * 7.5, cy - 6.5 + (i / 2) as f32 * 7.5);
                rt.DrawRectangle(&rf(qx + 0.75, qy + 0.75, qx + 5.5 - 0.75, qy + 5.5 - 0.75), b, 1.5, None);
            }
        }
        TB_V_LIST => {
            for i in 0..4 {
                rt.FillRectangle(&rf(cx - 7.0, cy - 6.0 + i as f32 * 3.6, cx + 7.0, cy - 6.0 + i as f32 * 3.6 + 1.5), b);
            }
        }
        TB_V_COLS => {
            rt.DrawRectangle(&rf(cx - 7.5, cy - 5.5, cx + 7.5, cy + 5.5), b, 1.6, None);
            rt.FillRectangle(&rf(cx - 2.8, cy - 5.5, cx - 1.6, cy + 5.5), b);
            rt.FillRectangle(&rf(cx + 1.6, cy - 5.5, cx + 2.8, cy + 5.5), b);
        }
        TB_V_GALLERY => {
            // Cover Flow: a moldura com as capas em pé
            rt.FillRectangle(&rf(cx - 8.5, cy - 5.0, cx - 6.5, cy + 5.0), b);
            rt.FillRectangle(&rf(cx + 6.5, cy - 5.0, cx + 8.5, cy + 5.0), b);
            for i in 0..4 {
                rt.FillRectangle(&rf(cx - 4.6 + i as f32 * 2.8, cy - 3.5, cx - 4.6 + i as f32 * 2.8 + 1.5, cy + 3.5), b);
            }
            rt.DrawRectangle(&rf(cx - 8.0, cy - 4.5, cx + 8.0, cy + 4.5), b, 1.0, None);
        }
        TB_GROUP => {
            // o olho: amêndoa preta, a íris branca e a pupila
            if let Ok(g) = app2d::d2d().CreatePathGeometry() {
                if let Ok(sk) = g.Open() {
                    sk.BeginFigure(pt(cx - 9.0, cy), D2D1_FIGURE_BEGIN_FILLED);
                    sk.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt(cx, cy - 9.0), point2: pt(cx + 9.0, cy) });
                    sk.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt(cx, cy + 9.0), point2: pt(cx - 9.0, cy) });
                    sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sk.Close();
                    rt.FillGeometry(&g, b, None);
                }
            }
            if let Ok(wb) = rt.CreateSolidColorBrush(&col(0.93, 0.93, 0.93, 1.0), None) {
                rt.FillEllipse(&ell(pt(cx, cy), 3.4, 3.4), &wb);
            }
            rt.FillEllipse(&ell(pt(cx, cy), 1.7, 1.7), b);
        }
        TB_ACTION => {
            // engrenagem preta cheia com o furo, e o ▾
            let (gx, gr) = (cx - 6.0, 5.3);
            for i in 0..8 {
                let a_ = i as f32 * std::f32::consts::PI / 4.0;
                rt.DrawLine(pt(gx + a_.cos() * gr, cy + a_.sin() * gr), pt(gx + a_.cos() * (gr + 2.8), cy + a_.sin() * (gr + 2.8)), b, 2.6, None);
            }
            rt.FillEllipse(&ell(pt(gx, cy), gr + 0.4, gr + 0.4), b);
            if let Ok(wb) = rt.CreateSolidColorBrush(&col(0.9, 0.9, 0.9, 1.0), None) {
                rt.FillEllipse(&ell(pt(gx, cy), 2.1, 2.1), &wb);
            }
            arrow(r.right - 10.0);
        }
        _ => return false,
    }
    true
}
pub unsafe fn draw_tool_icon(rt: &ID2D1RenderTarget, k: usize, r: RectF, b: &ID2D1Brush) {
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let leo = !s().tahoe && crate::leopard_theme();
    if leo && draw_tool_icon_leopard(rt, k, r, b) {
        return;
    }
    let l = |x1: f32, y1: f32, x2: f32, y2: f32, w_: f32| line(rt, b, x1, y1, x2, y2, w_);
    match k {
        TB_BACK => {
            polyline(rt, b, &[pt(cx + 3.0, cy - 6.0), pt(cx - 3.0, cy), pt(cx + 3.0, cy + 6.0)], 1.9, false);
        }
        TB_FWD => {
            polyline(rt, b, &[pt(cx - 3.0, cy - 6.0), pt(cx + 3.0, cy), pt(cx - 3.0, cy + 6.0)], 1.9, false);
        }
        TB_V_ICONS => {
            // grade 2x2 (com seta quando o seletor está recolhido)
            let collapsed = r.right - r.left > 40.0;
            let arrow = || {
                // Sequoia: ⌄; Tahoe: ⌃⌄ empilhados (menu de visões, como no macOS 26)
                let ax = r.right - 10.0;
                if s().tahoe {
                    polyline(rt, b, &[pt(ax - 2.6, cy - 1.6), pt(ax, cy - 4.2), pt(ax + 2.6, cy - 1.6)], 1.3, false);
                    polyline(rt, b, &[pt(ax - 2.6, cy + 1.6), pt(ax, cy + 4.2), pt(ax + 2.6, cy + 1.6)], 1.3, false);
                } else {
                    polyline(rt, b, &[pt(ax - 3.0, cy - 1.5), pt(ax, cy + 1.5), pt(ax + 3.0, cy - 1.5)], 1.4, false);
                }
            };
            if collapsed && s().view != View::Icons {
                // recolhido: mostra a visão atual
                let cur = match s().view {
                    View::List => TB_V_LIST,
                    View::Columns => TB_V_COLS,
                    _ => TB_V_GALLERY,
                };
                draw_tool_icon(rt, cur, rf(r.left, r.top, r.right - 12.0, r.bottom), b);
                arrow();
                return;
            }
            let (x, y) = (if collapsed { r.left + 8.0 } else { cx - 7.0 }, cy - 7.0);
            for i in 0..4 {
                let q = rf(x + (i % 2) as f32 * 8.0, y + (i / 2) as f32 * 8.0, x + (i % 2) as f32 * 8.0 + 6.0, y + (i / 2) as f32 * 8.0 + 6.0);
                rt.DrawRoundedRectangle(&rr(q, 1.5, 1.5), b, 1.3, None);
            }
            if collapsed {
                arrow();
            }
        }
        TB_V_LIST => {
            for i in -1..=1 {
                rt.FillEllipse(&ell(pt(cx - 6.5, cy + i as f32 * 5.0), 1.2, 1.2), b);
                l(cx - 2.5, cy + i as f32 * 5.0, cx + 7.5, cy + i as f32 * 5.0, 1.4);
            }
        }
        TB_V_COLS => {
            rt.DrawRoundedRectangle(&rr(rf(cx - 8.5, cy - 6.5, cx + 8.5, cy + 6.5), 2.0, 2.0), b, 1.3, None);
            l(cx - 2.8, cy - 6.0, cx - 2.8, cy + 6.0, 1.2);
            l(cx + 2.8, cy - 6.0, cx + 2.8, cy + 6.0, 1.2);
        }
        TB_V_GALLERY => {
            rt.DrawRoundedRectangle(&rr(rf(cx - 8.5, cy - 7.0, cx + 8.5, cy + 2.5), 2.0, 2.0), b, 1.3, None);
            for i in 0..4 {
                rt.FillRectangle(&rf(cx - 8.5 + i as f32 * 4.6, cy + 5.0, cx - 8.5 + i as f32 * 4.6 + 3.2, cy + 7.2), b);
            }
        }
        TB_GROUP => {
            // traços em cima + grade 3x2 + seta
            let (x, y) = (r.left + 6.5, cy - 3.0);
            for i in 0..3 {
                l(x + i as f32 * 6.6, cy - 7.0, x + i as f32 * 6.6 + 5.4, cy - 7.0, 1.1);
            }
            for i in 0..6 {
                let q = rf(x + (i % 3) as f32 * 6.6, y + (i / 3) as f32 * 5.6, x + (i % 3) as f32 * 6.6 + 5.4, y + (i / 3) as f32 * 5.6 + 4.2);
                rt.DrawRoundedRectangle(&rr(q, 1.0, 1.0), b, 1.1, None);
            }
            let ax = r.right - 10.0;
            polyline(rt, b, &[pt(ax - 3.0, cy - 1.5), pt(ax, cy + 1.5), pt(ax + 3.0, cy - 1.5)], 1.4, false);
        }
        TB_TRASH => {
            l(cx - 7.5, cy - 5.5, cx + 7.5, cy - 5.5, 1.4);
            polyline(rt, b, &[pt(cx - 2.5, cy - 5.5), pt(cx - 2.5, cy - 8.0), pt(cx + 2.5, cy - 8.0), pt(cx + 2.5, cy - 5.5)], 1.3, false);
            polyline(rt, b, &[pt(cx - 5.5, cy - 5.5), pt(cx - 4.5, cy + 8.0), pt(cx + 4.5, cy + 8.0), pt(cx + 5.5, cy - 5.5)], 1.4, false);
            l(cx - 1.8, cy - 2.5, cx - 1.6, cy + 5.0, 1.1);
            l(cx + 1.8, cy - 2.5, cx + 1.6, cy + 5.0, 1.1);
        }
        TB_TAG => {
            // etiqueta inclinada com furo
            let c = 0.7071;
            let p = |x: f32, y: f32| pt(cx + (x - y) * c, cy + (x + y) * c);
            let pts = [p(-8.0, 0.0), p(-3.0, -5.0), p(7.0, -5.0), p(7.0, 5.0), p(-3.0, 5.0)];
            polyline(rt, b, &pts, 1.4, true);
            rt.DrawEllipse(&ell(p(-2.5, 0.0), 1.3, 1.3), b, 1.2, None);
        }
        TB_SHARE => {
            // caixa aberta com seta para cima (square.and.arrow.up): cantos redondos e o traço de 1,4 dos outros botões
            let (lft, rgt, t, bt, rd, gap) = (cx - 6.0, cx + 6.0, cy - 2.5, cy + 7.5, 2.2, 2.6);
            if let Ok(g) = app2d::d2d().CreatePathGeometry() {
                if let Ok(sk) = g.Open() {
                    let arc = |x: f32, y: f32| sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(x, y), size: D2D_SIZE_F { width: rd, height: rd }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
                    sk.BeginFigure(pt(cx - gap, t), D2D1_FIGURE_BEGIN_HOLLOW);
                    sk.AddLine(pt(lft + rd, t));
                    arc(lft, t + rd);
                    sk.AddLine(pt(lft, bt - rd));
                    arc(lft + rd, bt);
                    sk.AddLine(pt(rgt - rd, bt));
                    arc(rgt, bt - rd);
                    sk.AddLine(pt(rgt, t + rd));
                    arc(rgt - rd, t);
                    sk.AddLine(pt(cx + gap, t));
                    sk.EndFigure(D2D1_FIGURE_END_OPEN);
                    sk.BeginFigure(pt(cx, cy + 2.5), D2D1_FIGURE_BEGIN_HOLLOW);
                    sk.AddLine(pt(cx, cy - 8.5));
                    sk.EndFigure(D2D1_FIGURE_END_OPEN);
                    sk.BeginFigure(pt(cx - 3.3, cy - 5.2), D2D1_FIGURE_BEGIN_HOLLOW);
                    sk.AddLine(pt(cx, cy - 8.5));
                    sk.AddLine(pt(cx + 3.3, cy - 5.2));
                    sk.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sk.Close();
                    rt.DrawGeometry(&g, b, 1.4, round_stroke().as_ref());
                }
            }
        }
        TB_ACTION => {
            if leo {
                let (gx, gr) = (cx - 6.0, 5.2);
                for i in 0..8 {
                    let a_ = i as f32 * std::f32::consts::PI / 4.0;
                    l(gx + a_.cos() * gr, cy + a_.sin() * gr, gx + a_.cos() * (gr + 2.6), cy + a_.sin() * (gr + 2.6), 2.2);
                }
                rt.DrawEllipse(&ell(pt(gx, cy), gr - 0.6, gr - 0.6), b, 2.0, None);
                let ax = r.right - 10.0;
                l(ax - 3.0, cy - 1.5, ax, cy + 1.5, 1.4);
                l(ax, cy + 1.5, ax + 3.0, cy - 1.5, 1.4);
                return;
            }
            let ox = cx - 7.5;
            rt.DrawEllipse(&ell(pt(ox, cy), 8.2, 8.2), b, 1.4, None);
            for i in -1..=1 {
                rt.FillEllipse(&ell(pt(ox + i as f32 * 4.0, cy), 1.3, 1.3), b);
            }
            let ax = r.right - 9.0;
            l(ax - 3.0, cy - 1.5, ax, cy + 1.5, 1.4);
            l(ax, cy + 1.5, ax + 3.0, cy - 1.5, 1.4);
        }
        TB_SEARCH => {
            rt.DrawEllipse(&ell(pt(cx - 1.5, cy - 1.5), 5.5, 5.5), b, 1.7, None);
            l(cx + 2.6, cy + 2.6, cx + 6.5, cy + 6.5, 1.9);
        }
        _ => {}
    }
}

// ---- pastas, documentos e discos
pub fn png_pixels(file: &std::path::Path) -> Option<(u32, u32, Vec<u8>)> {
    scaled_png_pixels(file, 0)
}
fn scaled_png_pixels(file: &std::path::Path, side: u32) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let p = wz(&file.to_string_lossy());
        let dec = f.CreateDecoderFromFilename(pc(&p), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = f.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        if side > 0 {
            let (mut width, mut height) = (0, 0);
            cv.GetSize(&mut width, &mut height).ok()?;
            if side < width && width == height {
                let scaler = f.CreateBitmapScaler().ok()?;
                scaler.Initialize(&cv, side, side, WICBitmapInterpolationModeFant).ok()?;
                let mut px = vec![0u8; (side * side * 4) as usize];
                scaler.CopyPixels(std::ptr::null(), side * 4, &mut px).ok()?;
                return Some((side, side, px));
            }
        }
        let (mut w_, mut h) = (0, 0);
        cv.GetSize(&mut w_, &mut h).ok()?;
        let pixels = w_.checked_mul(h)?;
        if pixels == 0 || pixels > 4096 * 4096 {
            return None;
        }
        let mut px = vec![0u8; pixels as usize * 4];
        cv.CopyPixels(std::ptr::null(), w_ * 4, &mut px).ok()?;
        Some((w_, h, px))
    }
}
const SIDEBAR_DIR: &str = "finder-sidebar";

fn pack_bitmap(rt: &ID2D1RenderTarget, dir: &str, name: &str) -> Option<ID2D1Bitmap> {
    let key = format!("{dir}\\{name}");
    if let Some(b) = s().pack_bmps.get(&key) {
        return b.clone();
    }
    let filename = format!("{name}.png");
    let custom = if dir == SIDEBAR_DIR {
        comum::ajustes::caminho_padrao().and_then(|settings| {
            png_pixels(&settings.with_file_name(dir).join(&filename))
        })
    } else {
        None
    };
    let b = custom
        .or_else(|| png_pixels(&install_dir().join("icones").join(dir).join(filename)))
        .and_then(|(w_, h, px)| unsafe { bitmap_bgra(rt, w_, h, &px) });
    s().pack_bmps.insert(key, b.clone());
    b
}
/// Leopard: desenha icones\leopard\<nome>.png em `box` (os PNGs têm 10 % de margem de cada lado). false se não existe.
pub unsafe fn draw_leo_png(rt: &ID2D1RenderTarget, name: &str, bx: RectF) -> bool {
    let Some(b) = pack_bitmap(rt, "leopard", name) else { return false };
    let g = (bx.right - bx.left) * 0.125;
    rt.DrawBitmap(&b, Some(&rf(bx.left - g, bx.top - g, bx.right + g, bx.bottom + g)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    true
}
/// Tahoe: as pastas são os PNG do tema em icones\tahoe, um por pasta especial; Leopard: as pastas azuis do 10.5
pub unsafe fn draw_tahoe_folder(rt: &ID2D1RenderTarget, bx: RectF, emblem: u16, leo: bool) -> bool {
    let name = match emblem {
        0xE7F4 => "folder desktop",
        0xE8A5 => "folder docs",
        0xE896 => "folder downloads",
        0xE91B => "folder pictures",
        0xE8D6 => "folder music",
        0xE714 => "folder videos",
        0xE80F => "folder home",
        0xE753 => "folder cloud",
        _ => "folder default",
    };
    let dir = if leo { "leopard" } else { "tahoe" };
    let b = pack_bitmap(rt, dir, name).or_else(|| pack_bitmap(rt, dir, "folder default"));
    let Some(b) = b else { return false };
    // o desenho do tema tem ~6% de margem em volta (as do Leopard, 10 %): amplia um pouco
    let g = (bx.right - bx.left) * if leo { 0.10 } else { 0.05 };
    rt.DrawBitmap(&b, Some(&rf(bx.left - g, bx.top - g, bx.right + g, bx.bottom + g)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    true
}
fn fmt_cached(cache: &mut HashMap<String, IDWriteTextFormat>, fam: &str, size: f32, weight: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    let key = format!("{fam}|{size}|{}", weight.0);
    cache
        .entry(key)
        .or_insert_with(|| {
            let f = cjk::format(app2d::dw(), fam, weight, DWRITE_FONT_STYLE_NORMAL, size, "pt-br").expect("fonte");
            unsafe {
                let _ = comum::cjk::alinhar(&f, DWRITE_TEXT_ALIGNMENT_CENTER);
                let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            }
            f
        })
        .clone()
}
/// Pasta própria: aba e fundo em azul forte, frente ciano-claro quase da altura toda, borda de baixo mais escura e
/// símbolo gravado (sombra clara por baixo do traço escuro)
pub unsafe fn draw_folder(rt: &ID2D1RenderTarget, bx: RectF, emblem: u16, b: &ID2D1SolidColorBrush) {
    if !s().tahoe && crate::system1_theme() {
        // System 1: a pasta própria em 1 bit (icones\system1, tools/icones-system1.py), sem suavização
        if let Some(bm) = pack_bitmap(rt, "system1", "folder default") {
            rt.DrawBitmap(&bm, Some(&bx), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
            return;
        }
    }
    if s().tahoe && draw_tahoe_folder(rt, bx, emblem, false) {
        return;
    }
    if !s().tahoe && crate::leopard_theme() && draw_tahoe_folder(rt, bx, emblem, true) {
        return;
    }
    let sz = bx.right - bx.left;
    let (x0, y0) = (bx.left, bx.top);
    let r = |a_: f32, b_: f32, c: f32, d: f32| rf(x0 + a_ * sz, y0 + b_ * sz, x0 + c * sz, y0 + d * sz);
    let rad = 0.06 * sz;
    fill_rr(rt, b, r(0.03, 0.08, 0.38, 0.2), 0.035 * sz, col(0.06, 0.49, 0.78, 1.0)); // aba
    fill_rr(rt, b, r(0.03, 0.13, 0.97, 0.9), rad, col(0.06, 0.49, 0.78, 1.0)); // fundo
    let front = r(0.03, 0.19, 0.97, 0.9);
    if let Some(g) = gradient(rt, &[(0.0, col(0.32, 0.78, 0.98, 1.0)), (1.0, col(0.14, 0.63, 0.87, 1.0))], pt(0.0, front.top), pt(0.0, front.bottom)) {
        rt.FillRoundedRectangle(&rr(front, rad, rad), &g);
    }
    fill_rr(rt, b, rf(front.left, front.bottom - 1.5f32.max(0.035 * sz), front.right, front.bottom), rad, col(0.18, 0.55, 0.76, 1.0)); // borda de baixo
    b.SetColor(&col(1.0, 1.0, 1.0, 0.28)); // brilho na borda de cima da frente
    rt.DrawLine(pt(front.left + rad, front.top + 0.6), pt(front.right - rad, front.top + 0.6), b, 1.0, None);
    if emblem != 0 {
        let size = (0.4 * sz).round().max(1.0);
        let fam = s().icon_family.clone();
        let tf = fmt_cached(&mut s().fmt_cache, &fam, size, DWRITE_FONT_WEIGHT_NORMAL);
        let er = r(0.03, 0.25, 0.97, 0.86);
        b.SetColor(&col(1.0, 1.0, 1.0, 0.35));
        draw_glyph(rt, emblem, rf(er.left, er.top + 0.9, er.right, er.bottom + 0.9), &br(b), Some(&tf));
        b.SetColor(&col(0.05, 0.42, 0.72, 0.9));
        draw_glyph(rt, emblem, er, &br(b), Some(&tf));
    }
}
/// Documento sem miniatura, no estilo do Mac: folha branca com o canto dobrado e, no meio, um símbolo do tipo (zíper,
/// linhas de texto, nota musical...) ou a extensão escrita.
pub unsafe fn draw_document(rt: &ID2D1RenderTarget, bx: RectF, name: &str, b: &ID2D1SolidColorBrush) {
    let sz = bx.right - bx.left;
    let (pw, ph) = (0.74 * sz, 0.94 * sz);
    let fold = 0.24 * pw;
    let r = 1f32.max(0.04 * sz);
    let cx = (bx.left + bx.right) / 2.0;
    let pg = rf(cx - pw / 2.0, bx.bottom - ph, cx + pw / 2.0, bx.bottom);
    let arcto = |sk: &ID2D1GeometrySink, x: f32, y: f32, dir: D2D1_SWEEP_DIRECTION| sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(x, y), size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: dir, arcSize: D2D1_ARC_SIZE_SMALL });
    let page = |dy: f32| -> Option<ID2D1PathGeometry> {
        let g = app2d::d2d().CreatePathGeometry().ok()?;
        let sk = g.Open().ok()?;
        let cw = D2D1_SWEEP_DIRECTION_CLOCKWISE;
        sk.BeginFigure(pt(pg.left, pg.top + r + dy), D2D1_FIGURE_BEGIN_FILLED);
        arcto(&sk, pg.left + r, pg.top + dy, cw);
        sk.AddLine(pt(pg.right - fold, pg.top + dy));
        sk.AddLine(pt(pg.right, pg.top + fold + dy));
        sk.AddLine(pt(pg.right, pg.bottom - r + dy));
        arcto(&sk, pg.right - r, pg.bottom + dy, cw);
        sk.AddLine(pt(pg.left + r, pg.bottom + dy));
        arcto(&sk, pg.left, pg.bottom - r + dy, cw);
        sk.EndFigure(D2D1_FIGURE_END_CLOSED);
        sk.Close().ok()?;
        Some(g)
    };
    if let Some(sh) = page(0.8) {
        b.SetColor(&col(0.0, 0.0, 0.0, 0.22));
        rt.FillGeometry(&sh, b, None);
    }
    if let Some(body) = page(0.0) {
        b.SetColor(&col(0.985, 0.985, 0.985, 1.0));
        rt.FillGeometry(&body, b, None);
        b.SetColor(&col(0.0, 0.0, 0.0, 0.18));
        rt.DrawGeometry(&body, b, 0.8, None);
    }
    // canto dobrado
    if let Ok(tri) = app2d::d2d().CreatePathGeometry() {
        if let Ok(sk) = tri.Open() {
            sk.BeginFigure(pt(pg.right - fold, pg.top), D2D1_FIGURE_BEGIN_FILLED);
            sk.AddLine(pt(pg.right - fold, pg.top + fold - r));
            arcto(&sk, pg.right - fold + r, pg.top + fold, D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE);
            sk.AddLine(pt(pg.right, pg.top + fold));
            sk.EndFigure(D2D1_FIGURE_END_CLOSED);
            let _ = sk.Close();
            b.SetColor(&col(0.86, 0.86, 0.87, 1.0));
            rt.FillGeometry(&tri, b, None);
            b.SetColor(&col(0.0, 0.0, 0.0, 0.18));
            rt.DrawGeometry(&tri, b, 0.8, None);
        }
    }
    // símbolo do tipo
    let ext = thumbs::ext(name);
    let is = |l: &[&str]| l.contains(&ext.as_str());
    let mx = (pg.left + pg.right) / 2.0;
    if is(&["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "cab", "iso"]) {
        // zíper
        let zw = 0.16 * pw;
        let zx = mx - zw / 2.0;
        let step = 2f32.max(0.05 * sz);
        b.SetColor(&col(0.55, 0.55, 0.57, 1.0));
        let (mut y, mut k) = (pg.top + step * 0.5, 0);
        while y < pg.top + 0.55 * ph {
            let left = k % 2 == 0; // dentes alternados
            rt.FillRectangle(&rf(if left { zx } else { mx }, y, if left { mx } else { zx + zw }, y + step * 0.55), b);
            y += step;
            k += 1;
        }
        let pull = rf(zx - 0.02 * sz, pg.top + 0.56 * ph, zx + zw + 0.02 * sz, pg.top + 0.72 * ph);
        rt.FillRoundedRectangle(&rr(pull, 0.02 * sz, 0.02 * sz), b);
        b.SetColor(&col(0.985, 0.985, 0.985, 1.0));
        rt.FillRectangle(&rf(mx - 0.025 * sz, pull.top + 0.04 * sz, mx + 0.025 * sz, pull.bottom - 0.03 * sz), b);
        return;
    }
    if is(&["txt", "md", "log", "json", "xml", "csv", "ini", "cfg", "yaml", "yml", "cpp", "c", "h", "hpp", "py", "js", "ts", "html", "css", "rtf", "cmd", "bat", "ps1", "sh", "toml", "rs"]) {
        // linhas de texto
        b.SetColor(&col(0.62, 0.62, 0.64, 1.0));
        let (lx, lw, lh, gap) = (pg.left + 0.16 * pw, pw * 0.68, 0.8f32.max(0.018 * sz), 0.065 * sz);
        let (mut y, mut lines) = (pg.top + 0.3 * ph, 0);
        while y < pg.bottom - 0.12 * ph {
            let ww = if lines % 4 == 3 { lw * 0.55 } else { lw };
            rt.FillRectangle(&rf(lx, y, lx + ww, y + lh), b);
            y += gap;
            lines += 1;
        }
        return;
    }
    let (mut glyph, mut gc) = (0u16, col(0.45, 0.45, 0.48, 1.0));
    if is(&["wav", "mp3", "flac", "aac", "m4a", "ogg", "aif", "aiff", "wma", "mid", "midi"]) {
        glyph = 0xE8D6;
        gc = col(0.93, 0.27, 0.45, 1.0);
    } else if is(&["mp4", "mov", "mkv", "avi", "webm", "wmv", "m4v"]) {
        glyph = 0xE714;
        gc = col(0.35, 0.45, 0.95, 1.0);
    } else if is(&["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "tif", "tiff", "svg", "ico"]) {
        glyph = 0xE91B;
        gc = col(0.25, 0.62, 0.95, 1.0);
    }
    // extensão escrita (até 4 letras), como o Finder faz com tipos sem ícone próprio
    let label: String = ext.chars().take(4).collect::<String>().to_uppercase();
    if ext == "pdf" {
        glyph = 0;
        gc = col(0.86, 0.22, 0.2, 1.0);
    }
    let fam = s().ui_family.clone();
    let tf_ext = fmt_cached(&mut s().fmt_cache, &fam, (0.15 * sz).max(6.0).round(), DWRITE_FONT_WEIGHT_BOLD);
    if glyph != 0 {
        let ifam = s().icon_family.clone();
        let tfg = fmt_cached(&mut s().fmt_cache, &ifam, (0.34 * sz).round().max(1.0), DWRITE_FONT_WEIGHT_NORMAL);
        b.SetColor(&gc);
        draw_glyph(rt, glyph, rf(pg.left, pg.top + 0.15 * ph, pg.right, pg.top + 0.65 * ph), &br(b), Some(&tfg));
    }
    if !label.is_empty() && sz >= 28.0 {
        b.SetColor(&if glyph != 0 { col(0.5, 0.5, 0.52, 1.0) } else { gc });
        let lr = if glyph != 0 { rf(pg.left, pg.top + 0.66 * ph, pg.right, pg.top + 0.86 * ph) } else { rf(pg.left, pg.top + 0.45 * ph, pg.right, pg.top + 0.75 * ph) };
        text(rt, &label, &tf_ext, lr, &br(b));
    }
}
/// System 1: a faixa do título de 20 pt em cima da janela inteira: listras de 1 pixel (só na janela ativa), a caixa de
/// fechar à esquerda, o nome no meio numa faixa branca e a linha preta embaixo
pub unsafe fn faixa_system1(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, title_f: &IDWriteTextFormat) {
    let (w_, _) = client_dip();
    let hh = 20.0;
    let px = 1.0 / s().scale.max(0.5);
    let (preto, branco) = (col(0.0, 0.0, 0.0, 1.0), col(1.0, 1.0, 1.0, 1.0));
    b.SetColor(&branco);
    rt.FillRectangle(&rf(0.0, 0.0, w_, hh), b);
    b.SetColor(&preto);
    rt.FillRectangle(&rf(0.0, hh - px, w_, hh), b);
    if s().win_active {
        for k in 0..6 {
            let y = 4.0 + 2.0 * k as f32;
            rt.FillRectangle(&rf(2.0, y, w_ - 2.0, y + px), b);
        }
    }
    semaforo::caixa_system1(rt, light_center(0), s().win_active, s().hover_lights, b);
    let title = current_title();
    let tw = (w_ - 200.0).max(20.0).min(text_width(&title, title_f));
    let x0 = ((w_ - tw) / 2.0 - 8.0).round();
    b.SetColor(&branco);
    rt.FillRectangle(&rf(x0, 0.0, x0 + tw + 16.0, hh - px), b);
    b.SetColor(&if s().win_active { preto } else { col(0.0, 0.0, 0.0, 0.5) });
    text(rt, &title, title_f, rf(x0 + 8.0, 0.0, x0 + 8.0 + tw + 2.0, hh), &br(b));
}
pub unsafe fn draw_lights(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush) {
    if !s().tahoe && crate::system1_theme() {
        return; // System 1: a caixa de fechar vai na faixa do título (faixa_system1)
    }
    // cores do macOS medidas na referência: preenchimento e aro de 0,5 pt um tom abaixo
    let fill = semaforo::pick([col(1.0, 0.373, 0.345, 1.0), col(0.996, 0.737, 0.18, 1.0), col(0.157, 0.784, 0.251, 1.0)], semaforo::Kind::Fill);
    let ring = semaforo::pick([col(0.886, 0.275, 0.247, 1.0), col(0.882, 0.631, 0.086, 1.0), col(0.071, 0.675, 0.157, 1.0)], semaforo::Kind::Ring);
    let gl = semaforo::pick([col(0.302, 0.0, 0.0, 1.0), col(0.6, 0.341, 0.0, 1.0), col(0.0, 0.396, 0.0, 1.0)], semaforo::Kind::Glyph);
    let lit = s().win_active || s().hover_lights;
    let dark = s().dark;
    let bb = br(b);
    for k in 0..3 {
        let c = light_center(k as i32);
        // "Apple Liquid Glass" (experimental): the button stretches when pulled
        let _puxa = comum::elastico::puxar(rt, s().hwnd, k as i32, c, 7.0);
        // issue #169: no Abrir/Salvar (modal) o minimizar fica apagado, como numa folha do Mac
        let lit = lit && !(k == 1 && s().pick.on);
        b.SetColor(&if lit {
            fill[k]
        } else {
            semaforo::apagado(dark)
        });
        rt.FillEllipse(&ell(c, 7.0, 7.0), b);
        semaforo::gloss(rt, c, 7.0, b);
        b.SetColor(&if lit {
            ring[k]
        } else if dark {
            col(0.0, 0.0, 0.0, 0.3)
        } else {
            col(0.729, 0.729, 0.737, 1.0)
        });
        rt.DrawEllipse(&ell(c, 6.75, 6.75), b, 0.5, None);
        if !s().hover_lights || !lit {
            continue;
        }
        b.SetColor(&gl[k]);
        match k {
            0 => {
                let a_ = 2.5;
                strokes(rt, &bb, &[(pt(c.x - a_, c.y - a_), pt(c.x + a_, c.y + a_)), (pt(c.x - a_, c.y + a_), pt(c.x + a_, c.y - a_))], 1.1);
            }
            1 => line(rt, &bb, c.x - 3.3, c.y, c.x + 3.3, c.y, 1.2),
            _ => {
                // tela cheia: dois triângulos nos cantos opostos, como no Sequoia
                for t in 0..2 {
                    let (sg, a_, b_) = (if t == 1 { 1.0 } else { -1.0 }, 3.1, 1.6);
                    fill_poly(rt, &bb, &[pt(c.x + sg * a_, c.y + sg * a_), pt(c.x - sg * b_, c.y + sg * a_), pt(c.x + sg * a_, c.y - sg * b_)]);
                }
            }
        }
    }
}
/// Tahoe: painel de vidro da barra lateral, solto das bordas; Golden Gate: até a borda, coluna de cor cheia
pub fn side_panel_rect() -> RectF {
    let (_, h) = client_dip();
    if crate::golden() {
        return rf(0.0, 0.0, s().lay.sidebar_w.floor(), h);
    }
    let m = 8.0;
    rf(m, m, s().lay.sidebar_w.floor() - 1.0, (h - m).floor())
}
pub fn side_panel_r() -> f32 {
    19.0
}
/// PR #343: os ícones do Google Drive e do OneDrive (traço fino, como os outros da barra lateral), em SVG
pub unsafe fn draw_sync(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, status: crate::nuvem::Estado, x: f32, y: f32) {
    use crate::nuvem::Estado::*;
    let bb = br(b);
    let white = rgb(255,255,255,1.0);
    let green = rgb(20,163,86,1.0);
    let bg = match status {
        Nuvem => rgb(138,138,143,1.0),
        Local | Fixo => green,
        Erro => rgb(226,59,54,1.0),
        Aviso | Pausa => rgb(225,144,14,1.0),
        Transferindo => rgb(20,123,238,1.0),
    };
    b.SetColor(&bg);
    rt.FillEllipse(&ell(pt(x,y),5.5,5.5),b);
    b.SetColor(&white);
    match status {
        Nuvem => {
            rt.FillEllipse(&ell(pt(x,y-0.6),2.1,2.1),b);
            fill_rr(rt,b,rf(x-3.6,y-1.0,x+3.6,y+1.9),1.45,white);
        }
        Local | Fixo => {
            if status == Local {
                rt.FillEllipse(&ell(pt(x,y),4.6,4.6),b);
                b.SetColor(&green);
            }
            polyline(rt,&bb,&[pt(x-2.6,y),pt(x-0.7,y+1.9),pt(x+2.7,y-1.8)],1.35,false);
        }
        Transferindo => for d in [-1.0,1.0] {
            polyline(rt,&bb,&[pt(x-2.8*d,y-1.3*d),pt(x+2.7*d,y-1.3*d),pt(x+1.1*d,y-3.0*d)],1.1,false);
        },
        Pausa => for d in [-1.4,1.4] { line(rt,&bb,x+d,y-2.2,x+d,y+2.2,1.4); },
        Erro | Aviso => {
            line(rt,&bb,x,y-2.9,x,y+0.6,1.35);
            rt.FillEllipse(&ell(pt(x,y+2.7),0.8,0.8),b);
        }
    }
}

unsafe fn draw_cloud_brand(rt: &ID2D1RenderTarget, cloud: u8, cx: f32, cy: f32, modern: bool) -> bool {
    if cloud == 4 {
        let Ok(b) = rt.CreateSolidColorBrush(&rgb(56,151,255,1.0),None) else {return false};
        for (x,y) in [(-3.7,-4.5),(3.7,-4.5),(-3.7,0.4),(3.7,0.4),(0.0,5.3)] {
            let (x,y) = (cx+x,cy+y);
            fill_poly(rt,&br(&b),&[pt(x-3.5,y),pt(x,y-2.2),pt(x+3.5,y),pt(x,y+2.2)]);
        }
        return true;
    }
    const GOOGLE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#3897FF" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"><path d="M 8.28,5.03 Q 8.90,3.95 10.15,3.95 L 13.85,3.95 Q 15.10,3.95 15.72,5.03 L 20.68,13.61 Q 21.30,14.69 20.68,15.77 L 18.82,18.98 Q 18.20,20.06 16.95,20.06 L 7.05,20.06 Q 5.80,20.06 5.18,18.98 L 3.32,15.77 Q 2.70,14.69 3.32,13.61 Z"/><path d="M 9.06,4.22 L 15.10,14.69"/><path d="M 5.96,19.79 L 12.00,9.32"/><path d="M 20.99,14.69 L 8.90,14.69"/></svg>"##;
    const ONEDRIVE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#3897FF" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round"><path d="M 6.45,18.40 A 4.45,4.45 0 1,1 6.69,9.51 A 5.75,5.75 0 0,1 17.83,11.02 A 3.70,3.70 0 1,1 18.25,18.40 Z"/><path d="M 6.69,9.51 Q 8.19,9.59 21.32,16.77"/><path d="M 2.94,16.69 Q 16.34,11.19 17.83,11.02"/></svg>"##;
    if cloud != 1 && cloud != 3 {
        return false;
    }
    let Ok(dc5) = rt.cast::<ID2D1DeviceContext5>() else { return false };
    let Ok(dev) = dc5.GetDevice() else { return false };
    thread_local! {
        static CACHE: std::cell::RefCell<(Option<ID2D1Device>, Option<ID2D1SvgDocument>, Option<ID2D1SvgDocument>)> = const { std::cell::RefCell::new((None, None, None)) };
    }
    let google = cloud == 3;
    let doc = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.0.as_ref() != Some(&dev) {
            *c = (Some(dev.clone()), None, None);
        }
        let slot = if google { &mut c.1 } else { &mut c.2 };
        if slot.is_none() {
            let txt = if google { GOOGLE } else { ONEDRIVE };
            if let Some(stream) = comum::windows::Win32::UI::Shell::SHCreateMemStream(Some(txt.as_bytes())) {
                *slot = dc5.CreateSvgDocument(&stream, D2D_SIZE_F { width: 24.0, height: 24.0 }).ok();
            }
        }
        slot.clone()
    });
    let Some(doc) = doc else { return false };
    let mut old = Default::default();
    rt.GetTransform(&mut old);
    // a largura visível dos dois SVGs igual à dos outros símbolos da barra lateral
    let k = if google { 0.72 } else { 0.67 } + if modern { 0.14 } else { 0.0 };
    let half = 12.0 * k;
    let m = comum::windows::Foundation::Numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: cx - half, M32: cy - half };
    rt.SetTransform(&(m * old));
    dc5.DrawSvgDocument(&doc);
    rt.SetTransform(&old);
    true
}
unsafe fn draw_sidebar_symbol(rt: &ID2D1RenderTarget, b: &ID2D1Brush, entry: &SideEntry, cx: f32, cy: f32) -> bool {
    let name = match entry.glyph {
        0xE823 => "recents",
        0xE71D => "applications",
        0xE7F4 if entry.tag == VIEW_COMPUTER => "computer",
        0xE7F4 => "desktop",
        0xE8A5 => "documents",
        0xE896 => "downloads",
        0xE91B => "pictures",
        0xE8D6 => "music",
        0xE714 => "movies",
        0xE80F => "home",
        0xE753 if entry.cloud == 2 => "icloud",
        0xEDA2 => "internal-drive",
        0xE88E => "external-drive",
        0xE968 => "remote-drive",
        0xE8B7 => "folder",
        _ => return false,
    };
    let Some(mask) = pack_bitmap(rt, SIDEBAR_DIR, name) else { return false };
    let size = mask.GetPixelSize();
    let scale = 24.0 / size.width.max(size.height) as f32;
    let (w, h) = (size.width as f32 * scale, size.height as f32 * scale);
    let dpi = s().scale;
    let left = ((cx - w / 2.0) * dpi).round() / dpi;
    let top = ((cy - h / 2.0) * dpi).round() / dpi;
    let dest = rf(left, top, left + w, top + h);
    let old = rt.GetAntialiasMode();
    rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
    rt.FillOpacityMask(&mask, b, D2D1_OPACITY_MASK_CONTENT_GRAPHICS, Some(&dest), None);
    rt.SetAntialiasMode(old);
    true
}
pub unsafe fn draw_sidebar(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    let tahoe = s().tahoe;
    let dx = if tahoe { 4.0 } else { 0.0 }; // Tahoe: conteúdo um pouco para dentro do painel
    let (_, ch) = client_dip();
    let sw = s().lay.sidebar_w;
    let srh = s().lay.side_row_h;
    let clip_top = SIDE_CLIP_TOP.get().unwrap_or(s().lay.side_top);
    rt.PushAxisAlignedClip(&rf(0.0, clip_top, sw, ch - if tahoe && !crate::golden() { 9.0 } else { 0.0 }), D2D1_ANTIALIAS_MODE_ALIASED);
    let bb = br(b);
    if s().side_insert >= 0 {
        // linha azul onde o favorito vai entrar
        let mut y = -1.0;
        for k in 0..s().side.len() {
            let e = &s().side[k];
            if e.fav < 0 || e.hidden {
                continue;
            }
            if e.fav == s().side_insert {
                y = side_row_top(k);
                break;
            }
            y = side_row_top(k) + srh;
        }
        if y >= 0.0 {
            b.SetColor(&pal.accent);
            rt.DrawLine(pt(22.0, y), pt(sw - 12.0, y), b, 2.0, None);
            rt.DrawEllipse(&ell(pt(18.0, y), 3.5, 3.5), b, 1.6, None);
        }
    }
    let leo_side = !tahoe && crate::leopard_theme();
    let dark = s().dark;
    let blue = tahoe && dark && matches!(crate::tema().accent.as_str(), "" | "azul");
    let icon_accent = if blue { rgb(16, 165, 255, 1.0) } else { crate::accent(dark) };
    let icon_neutral = if dark { rgb(196, 195, 197, 1.0) } else { col(pal.text.r, pal.text.g, pal.text.b, 0.70) };
    let modern_glyph = s().f.side_glyph.clone();
    let (side_f, hdr_f) = (s().f.side.clone(), s().f.side_hdr.clone());
    for k in 0..s().side.len() {
        let e = s().side[k].clone();
        if e.hidden {
            continue;
        }
        let y = side_row_top(k);
        if e.header {
            b.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.32) } else { col(0.0, 0.0, 0.0, 0.3) });
            if leo_side {
                // Leopard: "DISPOSITIVOS", "LOCAIS" em maiúsculas, negrito azul-acinzentado, e o triângulo
                b.SetColor(&rgb(96, 110, 128, 1.0));
                text(rt, &e.label.to_uppercase(), &hdr_f, rf(21.0 + dx, y + 8.0 + side_header_gap(k), sw - 30.0, y + side_row_h(k)), &bb);
                let (tcx, tcy) = (13.0 + dx, y + 14.0 + side_header_gap(k));
                b.SetColor(&col(0.42, 0.45, 0.5, 1.0));
                if e.collapsed {
                    fill_poly(rt, &bb, &[pt(tcx - 2.0, tcy - 4.0), pt(tcx + 3.0, tcy), pt(tcx - 2.0, tcy + 4.0)]);
                } else {
                    fill_poly(rt, &bb, &[pt(tcx - 4.0, tcy - 2.0), pt(tcx + 4.0, tcy - 2.0), pt(tcx, tcy + 3.0)]);
                }
                continue;
            }
            text(rt, &e.label, &hdr_f, rf(16.0 + dx, y + 8.0 + side_header_gap(k), sw - 30.0, y + side_row_h(k)), &bb);
            if k as i32 == s().hover_side {
                // seta para recolher/expandir, só ao passar o mouse
                let (cx, cy) = (sw - 20.0, y + 14.0 + side_header_gap(k));
                if e.collapsed {
                    polyline(rt, &bb, &[pt(cx - 1.5, cy - 3.5), pt(cx + 2.0, cy), pt(cx - 1.5, cy + 3.5)], 1.4, false);
                } else {
                    polyline(rt, &bb, &[pt(cx - 3.5, cy - 1.5), pt(cx, cy + 2.0), pt(cx + 3.5, cy - 1.5)], 1.4, false);
                }
            }
            continue;
        }
        let row = if tahoe { rf(13.5, y + 1.2, sw - 7.5, y + srh - 1.2) } else { rf(9.5, y + 1.2, sw - 11.0, y + srh - 1.2) };
        let row_r = if tahoe { 8.0 } else { 6.0 };
        let cur = (!e.path.is_empty() && s().tag_view < 0 && same_path(&e.path, &s().folder)) || (e.tag >= 0 && e.tag == s().tag_view);
        if leo_side && cur {
            let act = s().win_active;
            let full = rf(0.0, row.top, sw, row.bottom);
            if let Some(lb) = gradient(rt, &[(0.0, if act { col(0.43, 0.6, 0.85, 1.0) } else { col(0.68, 0.68, 0.7, 1.0) }), (1.0, if act { col(0.24, 0.44, 0.76, 1.0) } else { col(0.53, 0.53, 0.55, 1.0) })], pt(0.0, full.top), pt(0.0, full.bottom)) {
                rt.FillRectangle(&full, &lb);
            }
            b.SetColor(&if act { col(0.33, 0.52, 0.8, 1.0) } else { col(0.6, 0.6, 0.62, 1.0) });
            rt.FillRectangle(&rf(0.0, full.top, sw, full.top + 1.0), b);
        } else if cur || k as i32 == s().hover_side {
            fill_rr(rt, b, row, row_r, if cur {
                if tahoe {
                    if dark {
                        col(1.0, 1.0, 1.0, 0.09)
                    } else {
                        col(0.0, 0.0, 0.0, 0.07)
                    }
                } else if dark {
                    col(1.0, 1.0, 1.0, 0.14)
                } else {
                    col(0.0, 0.0, 0.0, 0.1)
                }
            } else {
                pal.hover
            });
        }
        if k as i32 == s().drop_side_row {
            stroke_rr(rt, b, row, row_r, pal.accent, 2.0); // vai receber o que está sendo arrastado
        }
        if s().side_dragging && k as i32 == s().side_press {
            fill_rr(rt, b, row, row_r, col(pal.hover.r, pal.hover.g, pal.hover.b, pal.hover.a * 1.5));
        }
        let cy = y + srh / 2.0;
        if e.tag_color != 0 {
            // etiqueta: bolinha colorida
            b.SetColor(&crate::rgb_u32(e.tag_color));
            rt.FillEllipse(&ell(pt(24.7 + dx, cy), 5.0, 5.0), b);
        } else {
            let color = if tahoe && (e.fav < 0 || e.glyph == 0xE80F) {
                icon_neutral
            } else if blue && cur {
                rgb(45, 179, 255, 1.0)
            } else {
                icon_accent
            };
            b.SetColor(&color);
            let pasta = [0xE7F4, 0xE8A5, 0xE896, 0xE91B, 0xE8D6, 0xE714, 0xE80F, 0xE8B7].contains(&e.glyph);
            let leo_icon = if leo_side {
                Some(if e.tag == VIEW_COMPUTER {
                    "side computador"
                } else if (VIEW_SMART..VIEW_SMART + 6).contains(&e.tag) {
                    if e.tag < VIEW_SMART + 3 {
                        "side recentes"
                    } else {
                        "side inteligente"
                    }
                } else {
                    match e.glyph {
                        0xE823 => "side recentes",
                        0xE71D => "side aplicativos",
                        0xE7F4 => "side mesa",
                        0xE8A5 => "side documentos",
                        0xE896 => "side downloads",
                        0xE91B => "side imagens",
                        0xE8D6 => "side musica",
                        0xE714 => "side videos",
                        0xE80F => "side casa",
                        0xE753 => "side rede",
                        0xEDA2 => "side disco",
                        0xE88E => "side removivel",
                        _ => "side pasta",
                    }
                })
            } else {
                None
            };
            let ib = rf(16.7 + dx, cy - 8.0, 32.7 + dx, cy + 8.0);
            let cx = 24.7 + dx;
            if draw_cloud_brand(rt, e.cloud, cx, cy, tahoe) || (tahoe && draw_sidebar_symbol(rt, &bb, &e, cx, cy)) {
            } else if leo_icon.map(|n| draw_leo_png(rt, n, ib)).unwrap_or(false) {
            } else if leo_side && pasta {
                draw_folder(rt, ib, if e.glyph == 0xE8B7 { 0 } else { e.glyph }, b);
            } else {
                if leo_side {
                    b.SetColor(&if cur { col(1.0, 1.0, 1.0, 1.0) } else { rgb(96, 110, 128, 1.0) });
                }
                let half = if tahoe { 10.0 } else { 9.0 };
                draw_glyph(rt, e.glyph, rf(cx - half, y, cx + half, y + srh), &bb, tahoe.then_some(&modern_glyph));
            }
        }
        b.SetColor(&if tahoe && cur {
            crate::accent(dark)
        } else if leo_side && cur {
            col(1.0, 1.0, 1.0, 1.0)
        } else {
            pal.text
        });
        text(rt, &e.label, &side_f, rf(40.0 + dx, y, sw - 12.0, y + srh), &bb);
    }
    rt.PopAxisAlignedClip();
}
/// Nome cortado no meio, como o Finder: começo + "…" + fim (a extensão e alguns caracteres antes dela), em vez de
/// perder a extensão com reticências no fim. `width` mede um texto; nome que cabe volta como está.
pub fn middle_trim(label: &str, max_w: f32, width: impl Fn(&str) -> f32) -> String {
    if label.is_empty() || max_w <= 0.0 || width(label) <= max_w {
        return label.to_string();
    }
    let ch: Vec<char> = label.chars().collect();
    let ext = match label.rfind('.') {
        Some(i) if i > 0 && label.len() - i <= 8 => label[i..].chars().count(),
        _ => 0,
    };
    let mut tail_len = (ext + 6).min(ch.len() / 2);
    loop {
        let tail: String = ch[ch.len() - tail_len..].iter().collect();
        let fits = |n: usize| {
            let t: String = ch[..n].iter().collect::<String>() + "\u{2026}" + &tail;
            width(&t) <= max_w
        };
        let most = ch.len() - tail_len;
        if fits(0) {
            // maior começo que cabe (a largura só cresce com n)
            let (mut lo, mut hi) = (0usize, most);
            while lo < hi {
                let mid = (lo + hi + 1) / 2;
                if fits(mid) {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            return ch[..lo].iter().collect::<String>().trim_end().to_string() + "\u{2026}" + &tail;
        }
        if tail_len == 0 {
            return "\u{2026}".to_string();
        }
        tail_len -= 1; // nem "…" + fim cabe: o fim encolhe
    }
}
/// nome de arquivo na lista e nas colunas (cortado no meio quando não cabe em `r`)
pub fn name_text(rt: &ID2D1RenderTarget, label: &str, tf: &IDWriteTextFormat, r: RectF, b: &ID2D1Brush) {
    let max_w = r.right - r.left;
    let shown = middle_trim(label, max_w, |t| text_width(t, tf));
    text(rt, &shown, tf, r, b);
}
pub fn text_width(t: &str, tf: &IDWriteTextFormat) -> f32 {
    unsafe {
        let Ok(l) = app2d::dw().CreateTextLayout(&w(t), tf, 4000.0, 40.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = l.GetMetrics(&mut m);
        m.widthIncludingTrailingWhitespace
    }
}
/// o estado da pílula dos modos de visão (Thumb do rust-glass)
#[derive(Default)]
struct SegLiq {
    thumb: comum::liquido::Thumb,
    rel: comum::liquido::Relogio,
    sel: Option<usize>,
    /// o último quadro: a gota e a forma dela, para a lente desenhada depois dos ícones
    quadro: Option<(RectF, comum::liquido::ThumbFrame)>,
    glow: comum::liquido::Spring,
    glow_at: comum::liquido::V2,
    glow_rel: comum::liquido::Relogio,
}
/// os ícones dos modos dentro da bolha: na cor de destaque e maiores com ela levantada (a máscara da TabBar)
unsafe fn icones_dentro(rt: &ID2D1RenderTarget, drop: RectF, cells: &[RectF], bb: &ID2D1Brush, lift: f32) {
    let rad = (drop.bottom - drop.top) / 2.0;
    let Ok(g) = rt.GetFactory().and_then(|f| f.CreateRoundedRectangleGeometry(&rr(drop, rad, rad))) else { return };
    let lp = D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(g.cast().unwrap())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: comum::util::mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
    rt.PushLayer(&lp, None);
    let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
    let mut old = comum::util::mat::ident();
    rt.GetTransform(&mut old);
    for (i, c) in cells.iter().enumerate() {
        let (cx, cy) = ((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0);
        rt.SetTransform(&comum::util::mat::mul(&comum::util::mat::scale(1.0 + 0.18 * lift, 1.0 + 0.18 * lift, cx, cy), &old));
        draw_tool_icon(rt, TB_V_ICONS + i, *c, bb);
    }
    rt.SetTransform(&old);
    rt.PopLayer();
}
/// a camada que só deixa desenhar fora da bolha (o retângulo grande menos a forma dela)
unsafe fn mascara_fora(rt: &ID2D1RenderTarget, d: RectF) -> Option<D2D1_LAYER_PARAMETERS> {
    let f = rt.GetFactory().ok()?;
    let rad = (d.bottom - d.top) / 2.0;
    let dentro = f.CreateRoundedRectangleGeometry(&rr(d, rad, rad)).ok()?;
    let tudo = f.CreateRectangleGeometry(&rf(d.left - 4000.0, d.top - 4000.0, d.right + 4000.0, d.bottom + 4000.0)).ok()?;
    let fora = f.CreatePathGeometry().ok()?;
    let sink = fora.Open().ok()?;
    tudo.CombineWithGeometry(&dentro, D2D1_COMBINE_MODE_EXCLUDE, None, 0.25, &sink).ok()?;
    sink.Close().ok()?;
    Some(D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(fora.cast().ok()?)), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: comum::util::mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE })
}
/// um vidro do rust-glass na barra do Finder: no contexto do Direct3D com o fundo desenhado à parte (a barra pode
/// estar numa camada); no HwndRenderTarget pelo palco do liquido_gpu
unsafe fn vidro_barra(rt: &ID2D1RenderTarget, v: &comum::liquido::Vidro, fundo: &mut dyn FnMut(&ID2D1DeviceContext)) -> bool {
    if let Ok(dc) = rt.cast::<ID2D1DeviceContext>() {
        if comum::liquido_gpu::disponivel(&dc) {
            return comum::liquido_gpu::desenhar(&dc, v, comum::liquido_gpu::Fundo::Desenhar(fundo), 0);
        }
    }
    comum::liquido_gpu::desenhar_sem_d3d(rt, v, fundo)
}
/// a seleção levantada vira a bolha clara da TabBar do rust-glass (Material::BLOB, forma esticada, luz do dedo) e
/// os ícones dentro dela ficam na cor de destaque e maiores; os ícones perto da borda da barra entortam
/// (BLOB_LABELS) só por dentro da barra
unsafe fn seg_lente(rt: &ID2D1RenderTarget, _b: &ID2D1SolidColorBrush, pal: &Palette, _sel: usize, dark: bool, icon_c: Cor) {
    use comum::liquido::{self, Corner, Material, Tuning, Vidro, V2};
    let Some((drop, f)) = SEG_LIQ.with(|st| st.borrow().quadro) else { return };
    let lift = f.lift.clamp(0.0, 1.0);
    let cells: Vec<RectF> = (0..4).map(|i| tool_rect(TB_V_ICONS + i)).collect();
    let bar = rf(cells[0].left - 3.0, drop.top.min(cells[0].top), cells[3].right + 3.0, drop.bottom.max(cells[0].bottom));
    // a luz do dedo: fica onde estava ao soltar e apaga ali (0,16 s acendendo, 0,5 s apagando)
    let pt_ = s().press_tool;
    let held = pt_ >= TB_V_ICONS as i32 && pt_ <= TB_V_GALLERY as i32 && comum::windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) as u16 & 0x8000 != 0;
    let (glow, glow_at) = SEG_LIQ.with(|st| {
        let mut st = st.borrow_mut();
        if held {
            let mut p = POINT::default();
            let _ = comum::windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p);
            let _ = comum::windows::Win32::Graphics::Gdi::ScreenToClient(s().hwnd, &mut p);
            let k = comum::windows::Win32::UI::HiDpi::GetDpiForWindow(s().hwnd) as f32 / 96.0;
            st.glow_at = V2 { x: (p.x as f32 / k).clamp(bar.left, bar.right), y: (p.y as f32 / k).clamp(bar.top, bar.bottom) };
        }
        // o tempo de verdade entre as pinturas: com 1/60 fixo a luz acendia 2,4× mais rápido numa tela de 144 Hz
        let dt = st.glow_rel.dt();
        let mexe = st.glow.step(held as u32 as f32, if held { Tuning::new(0.16, 1.0) } else { Tuning::new(0.5, 1.0) }, dt);
        if mexe {
            crate::invalidate();
        }
        (st.glow.value, st.glow_at)
    });
    if lift < 0.003 {
        return;
    }
    let round = Corner::Stretched { base: f.base, power: liquido::lerp(2.18, 2.3, lift) };
    let veil = liquido::veu_da_bolha();
    let mut m = Material::BLOB;
    m.refraction *= 1.0 - 0.55 * veil;
    m.pinch *= 1.0 - 0.6 * veil;
    m.dispersion *= 1.0 - 0.7 * veil;
    m.inner_glow += 0.10 * veil;
    let darkness = dark as u32 as f32;
    let mut lens = Vidro::new(drop, round, m).presence(lift).glow(glow_at, glow * liquido::lerp(0.45, 0.12, darkness)).darkness(darkness);
    lens.light_bend = f.bend;
    let accent = comum::kit::destaque();
    let _ = pal;
    comum::liquido_gpu::base(if dark { [0.16, 0.16, 0.17] } else { [0.97, 0.97, 0.98] });
    let icones = |dc: &ID2D1DeviceContext, cor: Cor| {
        if let Ok(bb) = dc.CreateSolidColorBrush(&cor, None) {
            let rt2: ID2D1RenderTarget = dc.cast().unwrap();
            let bb: ID2D1Brush = bb.cast().unwrap();
            // a cena atrás da bolha: os ícones só por fora dela (por dentro ainda não foram desenhados)
            let lp = mascara_fora(&rt2, drop);
            if let Some(lp) = &lp {
                rt2.PushLayer(lp, None);
            }
            for (i, c) in cells.iter().enumerate() {
                draw_tool_icon(&rt2, TB_V_ICONS + i, *c, &bb);
            }
            if let Some(lp) = lp {
                rt2.PopLayer();
                let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
            }
        }
    };
    let _ = vidro_barra(rt, &lens, &mut |dc| icones(dc, icon_c));
    // os ícones dentro da bolha: destaque e 18 % maiores com a bolha levantada
    if let Ok(bb) = rt.CreateSolidColorBrush(&accent, None) {
        icones_dentro(rt, drop, &cells, &bb.cast().unwrap(), lift);
    }
    // os rótulos entortam sozinhos, só por cima da barra (BLOB_LABELS)
    let mut m = Material::BLOB_LABELS;
    m.refraction *= 1.0 - 0.55 * veil;
    m.dispersion *= 1.0 - 0.7 * veil;
    let mut warp = Vidro::new(drop, round, m).presence(lift).darkness(darkness);
    warp.light_bend = f.bend;
    warp.clip = Some(rf(bar.left + 3.5, bar.top + 3.5, bar.right - 3.5, bar.bottom - 3.5));
    let _ = vidro_barra(rt, &warp, &mut |dc| {
        icones(dc, icon_c);
        if let (Ok(bb), Ok(rt2)) = (dc.CreateSolidColorBrush(&accent, None), dc.cast::<ID2D1RenderTarget>()) {
            icones_dentro(&rt2, drop, &cells, &bb.cast().unwrap(), lift);
        }
    });
    comum::liquido_gpu::base([0.0; 3]);
}
thread_local! {
    static SEG_LIQ: std::cell::RefCell<SegLiq> = std::cell::RefCell::new(SegLiq::default());
}
/// a pílula do modo atual andando entre os quatro botões (widgets/segmented.rs): toque = pulo para dentro da lente,
/// segurado = levantada e esticando, solta = assenta na mola. false = algum botão escondido (o desenho de sempre)
unsafe fn seg_liquido(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, pal: &Palette, sel: usize, dark: bool) -> bool {
    use comum::liquido::{v2, Tuning};
    let cells: Vec<RectF> = (0..4).map(|i| tool_rect(TB_V_ICONS + i)).collect();
    if cells.iter().any(|c| c.right <= c.left) {
        return false;
    }
    let ox = cells[0].left;
    let h = cells[0].bottom - cells[0].top;
    let k = h / 34.0;
    let cx = |i: usize| (cells[i].left + cells[i].right) * 0.5 - ox;
    let pt_ = s().press_tool;
    let held = pt_ >= TB_V_ICONS as i32 && pt_ <= TB_V_GALLERY as i32 && comum::windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) as u16 & 0x8000 != 0;
    let (pos, f) = SEG_LIQ.with(|st| {
        let mut st = st.borrow_mut();
        let dt = st.rel.dt();
        let mudou = st.sel.is_some_and(|x| x != sel);
        if st.sel.is_none() {
            st.thumb.pos.set(cx(sel.min(3)));
        }
        st.sel = Some(sel);
        if mudou && st.thumb.lift.value < 0.3 {
            st.thumb.lift.value = 0.31;
        }
        let cw = cells[sel.min(3)].right - cells[sel.min(3)].left;
        let inset = 0.5 * k;
        // a TabBar do rust-glass: a bolha estica ao pousar e assenta sem tremer (ThumbFlex::BLOB, mola 0,30 / 0,90)
        let flex = comum::liquido::ThumbFlex::BLOB.liquid(comum::liquido::Material::BLOB.liquidity);
        let f = st.thumb.step_flex(dt, cx(sel.min(3)), Tuning::new(0.30, 0.90), held, v2(cw, h - 2.0 * inset), v2(cw * 1.07 + 4.0 * k, h * 1.34), flex);
        if !f.movendo {
            st.rel.parar();
        }
        (st.thumb.pos.value, f)
    });
    if f.movendo {
        crate::invalidate();
    }
    let r = comum::liquido::thumb_rect(v2(ox + pos, (cells[0].top + cells[0].bottom) * 0.5), &f, 1.0);
    SEG_LIQ.with(|st| st.borrow_mut().quadro = Some((r, f)));
    let lift = f.lift.clamp(0.0, 1.0);
    // a seleção parada é um tom da barra (tab_bar.rs: some a 1,5 × lift); o leite vem com o véu da bolha
    let veil = comum::liquido::veu_da_bolha();
    let a_ = (if dark { 0.14 } else { 0.08 }) * (1.0 - lift * 1.5).max(0.0);
    let rd = (r.bottom - r.top) / 2.0;
    fill_rr(rt, b, r, rd, col(pal.hover.r, pal.hover.g, pal.hover.b, a_));
    // o leite da bolha levantada (mais com o vidro mais tingido)
    let g = if dark { 0.30 } else { 1.0 };
    fill_rr(rt, b, r, rd, col(g, g, g, 0.85 * veil * lift));
    true
}
pub unsafe fn draw_toolbar(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    let dark = s().dark;
    let dim = if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.18) };
    let icon_c = if dark { col(1.0, 1.0, 1.0, 0.78) } else { col(0.0, 0.0, 0.0, 0.68) };
    let sel_count = sel_count();
    let tahoe = s().tahoe;
    let leo = !tahoe && crate::leopard_theme();
    let cy0 = s().lay.tool_cy;
    let bb = br(b);
    let u = |a_: RectF, c: RectF| rf(a_.left.min(c.left), 0.0, a_.right.max(c.right), 0.0);
    let view_idx = || match s().view {
        View::Icons => 0,
        View::List => {
            if s().cover_flow {
                3
            } else {
                1
            }
        }
        View::Columns => 2,
        View::Gallery => 3,
    };
    if leo {
        // Leopard: botões com moldura de metal claro; Voltar/Avançar e os quatro modos são segmentados e o modo atual
        // fica afundado em cinza
        let bezel = |mut r: RectF| {
            if r.right <= r.left {
                return;
            }
            r.top = cy0 - 11.0;
            r.bottom = cy0 + 11.0;
            fill_rr(rt, b, rf(r.left, r.top + 1.0, r.right, r.bottom + 1.0), 4.0, col(1.0, 1.0, 1.0, 0.45));
            if let Some(lb) = gradient(rt, &[(0.0, col(0.99, 0.99, 0.99, 1.0)), (1.0, col(0.84, 0.84, 0.84, 1.0))], pt(0.0, r.top), pt(0.0, r.bottom)) {
                rt.FillRoundedRectangle(&rr(r, 4.0, 4.0), &lb);
            }
            stroke_rr(rt, b, inflate(r, -0.5), 3.5, col(0.0, 0.0, 0.0, 0.42), 1.0);
        };
        let divide = |a_: RectF| {
            b.SetColor(&col(0.0, 0.0, 0.0, 0.3));
            rt.DrawLine(pt(a_.right.floor() + 0.5, cy0 - 10.5), pt(a_.right.floor() + 0.5, cy0 + 10.5), b, 1.0, None);
        };
        bezel(u(tool_rect(TB_BACK), tool_rect(TB_FWD)));
        divide(tool_rect(TB_BACK));
        if wide_toolbar() {
            bezel(u(tool_rect(TB_V_ICONS), tool_rect(TB_V_GALLERY)));
            let cur = view_idx();
            let c = tool_rect(TB_V_ICONS + cur);
            if c.right > c.left {
                let q = rf(c.left + 0.5, cy0 - 10.5, c.right - 0.5, cy0 + 10.5);
                if let Some(lb) = gradient(rt, &[(0.0, col(0.42, 0.42, 0.42, 1.0)), (1.0, col(0.56, 0.56, 0.56, 1.0))], pt(0.0, q.top), pt(0.0, q.bottom)) {
                    let rd = if cur == 0 || cur == 3 { 3.0 } else { 0.0 };
                    rt.FillRoundedRectangle(&rr(q, rd, rd), &lb);
                }
            }
            for i in 0..3 {
                divide(tool_rect(TB_V_ICONS + i));
            }
        } else {
            bezel(tool_rect(TB_V_ICONS));
        }
        bezel(tool_rect(TB_GROUP));
        bezel(tool_rect(TB_SHARE));
        bezel(tool_rect(TB_TAG));
        bezel(tool_rect(TB_ACTION));
    }
    if tahoe {
        // Tahoe: os botões ficam em cápsulas de vidro soltas sobre o conteúdo
        let cap = |mut r: RectF, pad_x: f32, half: f32| {
            if r.right <= r.left {
                return;
            }
            r.left -= pad_x;
            r.right += pad_x;
            r.top = cy0 - half;
            r.bottom = cy0 + half;
            capsule(rt, b, r, dark);
        };
        cap(u(tool_rect(TB_BACK), tool_rect(TB_FWD)), 0.0, 18.0);
        // divisória fina entre Voltar e Avançar
        let x = tool_rect(TB_BACK).right.floor() + 0.5;
        b.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.12) });
        rt.FillRectangle(&rf(x - 0.5, cy0 - 8.0, x + 0.5, cy0 + 8.0), b);
        if wide_toolbar() {
            cap(u(tool_rect(TB_V_ICONS), tool_rect(TB_V_GALLERY)), if crate::golden() { 4.5 } else { 3.0 }, 18.0);
        } else {
            cap(tool_rect(TB_V_ICONS), 0.0, 18.0);
        }
        cap(tool_rect(TB_GROUP), 0.0, 18.0);
        // Compartilhar, Etiquetas e ⋯ juntos (na janela estreita só o ⋯)
        let sh = tool_rect(TB_SHARE);
        cap(if sh.right > sh.left { u(sh, tool_rect(TB_ACTION)) } else { tool_rect(TB_ACTION) }, 0.0, 18.0);
        if !search_expanded() {
            cap(tool_rect(TB_SEARCH), 0.0, if crate::golden() { 18.0 } else { 19.0 });
        }
    }
    let view = s().view;
    // "Animações líquidas": a pílula dos modos de visão anda como o Segmented do rust-glass (mola, pulo para a lente)
    let liq_seg = tahoe && !leo && wide_toolbar() && comum::liquido::ligado() && seg_liquido(rt, b, pal, view_idx(), dark);
    for k in 0..TB_COUNT {
        if k == TB_SEARCH && search_expanded() {
            continue;
        }
        let r = tool_rect(k);
        if r.right <= r.left {
            continue; // segmento escondido (janela estreita)
        }
        let enabled = match k {
            TB_BACK => s().searching || !s().back.is_empty(),
            TB_FWD => !s().fwd.is_empty(),
            TB_SHARE | TB_TRASH | TB_TAG => sel_count > 0, // pedem seleção
            _ => true,
        };
        let mut current = wide_toolbar() && ((k == TB_V_ICONS && view == View::Icons) || (k == TB_V_LIST && view == View::List) || (k == TB_V_COLS && view == View::Columns) || (k == TB_V_GALLERY && view == View::Gallery));
        if leo {
            current = wide_toolbar() && ((k == TB_V_ICONS && view == View::Icons) || (k == TB_V_LIST && view == View::List && !s().cover_flow) || (k == TB_V_COLS && view == View::Columns) || (k == TB_V_GALLERY && (view == View::Gallery || s().cover_flow)));
            if enabled && s().press_tool == k as i32 {
                fill_rr(rt, b, rf(r.left + 1.0, cy0 - 10.0, r.right - 1.0, cy0 + 10.0), 3.0, col(0.0, 0.0, 0.0, 0.18));
            }
            b.SetColor(&if current {
                col(1.0, 1.0, 1.0, 0.95)
            } else if enabled {
                col(0.05, 0.05, 0.05, 0.95)
            } else {
                col(0.0, 0.0, 0.0, 0.3)
            });
            draw_tool_icon(rt, k, r, &bb);
            continue;
        }
        if (current && !liq_seg) || (!current && enabled && s().hover_tool == k as i32) {
            let mut a_ = if current { 0.06 } else { pal.hover.a * if s().press_tool == k as i32 { 2.0 } else { 1.0 } };
            if tahoe && current {
                a_ = if dark { 0.14 } else { 0.08 }; // segmento escolhido: pílula dentro da cápsula
            }
            if crate::golden() && current {
                a_ = if dark { 0.16 } else { 0.075 };
            }
            let rd = if tahoe { (r.bottom - r.top) / 2.0 } else { 6.0 };
            fill_rr(rt, b, r, rd, col(pal.hover.r, pal.hover.g, pal.hover.b, a_));
        }
        b.SetColor(&if enabled { icon_c } else { dim });
        // com a bolha levantada, os ícones dos modos só aparecem fora dela (a máscara invertida da TabBar)
        let bolha = if liq_seg && (TB_V_ICONS..=TB_V_GALLERY).contains(&k) { SEG_LIQ.with(|st| st.borrow().quadro).filter(|q| q.1.lift > 0.003) } else { None };
        match bolha.and_then(|(d, _)| mascara_fora(rt, d)) {
            Some(lp) => {
                rt.PushLayer(&lp, None);
                draw_tool_icon(rt, k, r, &bb);
                rt.PopLayer();
                let _ = std::mem::ManuallyDrop::into_inner(lp.geometricMask);
            }
            None => draw_tool_icon(rt, k, r, &bb),
        }
    }
    if liq_seg {
        seg_lente(rt, b, pal, view_idx(), dark, icon_c);
    }
    if wide_toolbar() && (!tahoe || crate::golden()) && !leo {
        // divisória fina entre dois botões de visão quando nenhum dos dois é o atual
        let cur = view_idx().min(3) as i32;
        let cur = if view == View::List { 1 } else { cur };
        b.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.07) } else { col(0.0, 0.0, 0.0, 0.1) });
        for i in 0..3 {
            if i == cur || i + 1 == cur {
                continue;
            }
            let (a_, c) = (tool_rect(TB_V_ICONS + i as usize), tool_rect(TB_V_ICONS + i as usize + 1));
            if a_.right <= a_.left || c.right <= c.left {
                continue;
            }
            let x = ((a_.right + c.left) / 2.0).floor() + 0.5;
            rt.DrawLine(pt(x, cy0 - 8.0), pt(x, cy0 + 8.0), b, 1.0, None);
        }
    }
    let title_f = s().f.title.clone();
    if !tahoe && crate::system1_theme() {
        faixa_system1(rt, b, &title_f);
    } else if leo {
        // Leopard: a pastinha e o nome centralizados na linha do título (22 px), com relevo branco
        let title = current_title();
        let (sw, _) = client_dip();
        let tw = (sw - 200.0).min(text_width(&title, &title_f));
        let x0 = (sw - tw - 20.0) / 2.0;
        draw_folder(rt, rf(x0, 3.5, x0 + 15.0, 18.5), 0, b);
        b.SetColor(&col(1.0, 1.0, 1.0, 0.5));
        text(rt, &title, &title_f, rf(x0 + 20.0, 1.0, x0 + 20.0 + tw + 4.0, 23.0), &bb);
        b.SetColor(&col(0.0, 0.0, 0.0, if s().win_active { 0.85 } else { 0.45 }));
        text(rt, &title, &title_f, rf(x0 + 20.0, 0.0, x0 + 20.0 + tw + 4.0, 22.0), &bb);
        // a pílula oval de mostrar/ocultar a barra de ferramentas no canto direito do título
        let pr = rf(sw - 31.0, 6.0, sw - 9.0, 16.0);
        if let Some(lb) = gradient(rt, &[(0.0, col(0.99, 0.99, 0.99, 1.0)), (0.5, col(0.86, 0.86, 0.86, 1.0)), (1.0, col(0.97, 0.97, 0.97, 1.0))], pt(0.0, pr.top), pt(0.0, pr.bottom)) {
            rt.FillRoundedRectangle(&rr(pr, 5.0, 5.0), &lb);
        }
        stroke_rr(rt, b, inflate(pr, -0.5), 4.5, col(0.0, 0.0, 0.0, 0.45), 1.0);
    } else {
        // título; a pastinha só aparece com o mouse em cima (como no Sequoia) e empurra o nome
        let tx = tool_rect(TB_FWD).right + 12.0;
        if s().hover_title {
            draw_folder(rt, rf(tx, cy0 - 9.0, tx + 18.0, cy0 + 9.0), 0, b);
        }
        let title = current_title();
        let title_right = tool_rect(TB_V_ICONS).left - 12.0;
        b.SetColor(&pal.text);
        text(rt, &title, &title_f, rf(tx + if s().hover_title { 25.0 } else { 0.0 }, cy0 - 13.0, title_right, cy0 + 13.0), &bb);
    }
    if !search_expanded() {
        return;
    }
    let mut sr = tool_rect(TB_SEARCH); // campo de busca aberto
    if tahoe {
        let cr = rf(sr.left, cy0 - 18.0, sr.right, cy0 + 18.0);
        capsule(rt, b, cr, dark);
        if s().search_focus {
            stroke_rr(rt, b, inflate(cr, 1.5), 19.5, col(pal.accent.r, pal.accent.g, pal.accent.b, 0.55), 3.0);
        }
        sr.left += 4.0;
    } else if leo {
        // Leopard: a pílula branca afundada (sombra por dentro em cima e o contorno cinza), anel azul com o foco
        let rd = (sr.bottom - sr.top) / 2.0;
        if s().search_focus {
            stroke_rr(rt, b, inflate(sr, 1.5), rd + 1.5, col(0.36, 0.6, 0.95, 0.75), 3.0);
        }
        fill_rr(rt, b, sr, rd, col(1.0, 1.0, 1.0, 1.0));
        fill_rr(rt, b, rf(sr.left + 2.0, sr.top + 1.0, sr.right - 2.0, sr.top + 3.0), 1.0, col(0.0, 0.0, 0.0, 0.1));
        stroke_rr(rt, b, inflate(sr, -0.5), rd - 0.5, col(0.0, 0.0, 0.0, 0.45), 1.0);
    } else {
        fill_rr(rt, b, sr, 7.0, pal.field);
    }
    if s().search_focus && !tahoe && !leo {
        stroke_rr(rt, b, inflate(sr, 1.5), 8.5, col(pal.accent.r, pal.accent.g, pal.accent.b, 0.55), 3.0);
    }
    b.SetColor(&pal.text2);
    draw_tool_icon(rt, TB_SEARCH, rf(sr.left + 3.0, sr.top, sr.left + 27.0, sr.bottom), &bb);
    let trr = rf(sr.left + 28.0, sr.top, sr.right - 8.0, sr.bottom);
    if s().search.is_empty() && !s().search_focus {
        return;
    }
    let sf = s().f.search.clone();
    if s().search.is_empty() {
        text(rt, &tr("Buscar"), &sf, trr, &bb);
    }
    if let (Ok(sel), Ok(txt)) = (rt.CreateSolidColorBrush(&col(pal.accent.r, pal.accent.g, pal.accent.b, 0.3), None), rt.CreateSolidColorBrush(&pal.text, None)) {
        let (sel, txt): (ID2D1Brush, ID2D1Brush) = (sel.cast().unwrap(), txt.cast().unwrap());
        let caret = s().search_focus && s().caret_on;
        let mut f = std::mem::take(&mut s().search);
        f.draw(rt, app2d::dw(), &sf, trr, &txt, &sel, &txt, caret, false);
        s().search = f;
    }
}

// ---- ícones dos itens
pub fn thumb_bucket() -> i32 {
    if s().icon <= 64.0 {
        64
    } else if s().icon <= 112.0 {
        128
    } else {
        192
    }
}
pub fn is_app_file(e: &Entry) -> bool {
    ["exe", "msi", "lnk", "url", "appref-ms"].contains(&ext_of(e).as_str())
}
fn drive_asset(kind: u32, leopard: bool) -> &'static str {
    match kind {
        DRIVE_CDROM => "CD",
        DRIVE_REMOTE if leopard => "side rede",
        DRIVE_REMOVABLE if leopard => "side removivel",
        _ if leopard => "side disco",
        _ => "HD",
    }
}

fn tint_drive(px: &mut [u8], kind: u32) {
    let tint = match kind {
        DRIVE_REMOVABLE => [0.23, 0.76, 1.18],
        DRIVE_REMOTE => [1.15, 0.84, 0.36],
        _ => return,
    };
    for p in px.chunks_exact_mut(4) {
        let light = 0.11 * p[0] as f32 + 0.59 * p[1] as f32 + 0.30 * p[2] as f32;
        for (channel, factor) in tint.iter().enumerate() {
            let color = 0.2 * p[channel] as f32 + 0.8 * light * factor;
            p[channel] = color.round().min(p[3] as f32) as u8;
        }
    }
}

fn drive_bitmap(rt: &ID2D1RenderTarget, kind: u32, side: u32) -> Option<ID2D1Bitmap> {
    let key = format!("drive:{kind}:{side}");
    if let Some(bmp) = s().pack_bmps.get(&key) {
        return bmp.clone();
    }
    let file = install_dir().join("icones/sequoia").join(format!("{}.png", drive_asset(kind, false)));
    let bmp = scaled_png_pixels(&file, side).and_then(|(w, h, mut px)| {
        tint_drive(&mut px, kind);
        unsafe { bitmap_bgra(rt, w, h, &px) }
    });
    s().pack_bmps.insert(key, bmp.clone());
    bmp
}

unsafe fn draw_drive(rt: &ID2D1RenderTarget, kind: u32, bx: RectF, b: &ID2D1SolidColorBrush) {
    if !s().tahoe && crate::leopard_theme() && draw_leo_png(rt, drive_asset(kind, true), bx) {
        return;
    }
    let side = (bx.right - bx.left).min(bx.bottom - bx.top);
    let x = (bx.left + bx.right - side) * 0.5;
    let y = (bx.top + bx.bottom - side) * 0.5;
    let square = rf(x, y, x + side, y + side);
    let pixels = (side * s().scale).ceil().clamp(1.0, 256.0) as u32;
    let pixels = if pixels <= 64 { pixels } else { pixels.next_power_of_two() };
    if let Some(bmp) = drive_bitmap(rt, kind, pixels) {
        rt.DrawBitmap(&bmp, Some(&square), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    } else {
        draw_drive_fallback(rt, square, b);
    }
    if kind == DRIVE_REMOTE {
        let c = pt(x + side * 0.74, y + side * 0.74);
        let r = side * 0.22;
        let stroke = (r * 0.15).max(0.8);
        b.SetColor(&col(0.02, 0.36, 0.82, 1.0));
        rt.FillEllipse(&ell(c, r, r), b);
        b.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        rt.DrawEllipse(&ell(c, r, r), b, stroke, None);
        rt.DrawEllipse(&ell(c, r * 0.44, r), b, stroke, None);
        rt.DrawLine(pt(c.x - r, c.y), pt(c.x + r, c.y), b, stroke, None);
    }
}

unsafe fn draw_drive_fallback(rt: &ID2D1RenderTarget, bx: RectF, b: &ID2D1SolidColorBrush) {
    let w_ = bx.right - bx.left;
    let h = w_ * 0.62;
    let (cx, bottom) = ((bx.left + bx.right) / 2.0, bx.bottom - w_ * 0.08);
    let r = rf(cx - w_ * 0.46, bottom - h, cx + w_ * 0.46, bottom);
    let rad = w_ * 0.07;
    fill_rr(rt, b, rf(r.left, r.top + w_ * 0.02, r.right, r.bottom + w_ * 0.02), rad, col(0.0, 0.0, 0.0, 0.18));
    if let Some(lg) = gradient(rt, &[(0.0, col(0.93, 0.93, 0.94, 1.0)), (0.62, col(0.8, 0.8, 0.82, 1.0)), (1.0, col(0.62, 0.62, 0.65, 1.0))], pt(cx, r.top), pt(cx, r.bottom)) {
        rt.FillRoundedRectangle(&rr(r, rad, rad), &lg);
    }
    let band = r.top + h * 0.62; // frente mais escura
    b.SetColor(&col(0.36, 0.36, 0.39, 0.35));
    rt.DrawLine(pt(r.left + rad * 0.5, band), pt(r.right - rad * 0.5, band), b, 1f32.max(w_ * 0.012), None);
    b.SetColor(&col(0.3, 0.82, 0.4, 1.0));
    let led = 1.5f32.max(w_ * 0.025);
    rt.FillEllipse(&ell(pt(r.right - w_ * 0.1, (band + r.bottom) / 2.0), led, led), b);
    b.SetColor(&col(1.0, 1.0, 1.0, 0.6));
    rt.DrawLine(pt(r.left + rad, r.top + 1.0), pt(r.right - rad, r.top + 1.0), b, 1.0, None);
}
/// Miniatura chegando surge num fade curto (150 ms), como no Finder, em vez de "pipocar" na tela.
pub fn thumb_alpha(key: &str) -> f32 {
    if crate::modo_foto() {
        return 1.0;
    }
    let Some(&born) = s().img_born.get(key) else { return 1.0 };
    let a_ = (crate::now_ms() - born) as f32 / 150.0;
    if a_ >= 1.0 {
        s().img_born.remove(key);
        return 1.0;
    }
    s().thumb_fading = true;
    let a_ = a_.max(0.0);
    a_ * (2.0 - a_) // desacelera no fim
}
pub fn dim_color(mut c: D2D1_COLOR_F, hidden: bool, factor: f32) -> D2D1_COLOR_F {
    if hidden {
        c.a *= factor;
    }
    c
}
fn thumbnail_in_view(rect: RectF) -> bool {
    if s().thumb_frame.is_none() {
        return true;
    }
    let content = content_rect();
    rect.right > content.left && rect.left < content.right && rect.bottom > content.top && rect.top < content.bottom
}

unsafe fn draw_entry_icon_raw(rt: &ID2D1RenderTarget, e: &Entry, ir: RectF, b: &ID2D1SolidColorBrush) {
    let tahoe = s().tahoe;
    if e.dir && is_drive_root(&e.path) {
        draw_drive(rt, e.drive_type, ir, b);
        return;
    }
    if e.dir && pastacor::draw(rt, &e.path, ir, tahoe) {
        return; // cor e símbolo escolhidos (Personalizar Pasta)
    }
    if e.dir && e.emblem == 0 && tahoe && pastacor::draw_color(rt, crate::folder_color(), ir, tahoe) {
        return; // Aparência > Cor das pastas
    }
    if e.dir {
        draw_folder(rt, ir, e.emblem, b);
        return;
    }
    let icon = ir.right - ir.left;
    // Desligar a prévia do conteúdo mantém o ícone associado ao tipo.
    let key = if !s().show_thumbs && !is_app_file(e) { format!("{}|I", e.key()) } else { e.key() };
    if let Some(Some(bmp)) = crate::image_for(&key) {
        let sz = bmp.GetPixelSize();
        let k = (icon / sz.width as f32).min(icon / sz.height as f32);
        let (w_, h) = (sz.width as f32 * k, sz.height as f32 * k);
        let cx = (ir.left + ir.right) / 2.0;
        let mut dst = rf(cx - w_ / 2.0, ir.bottom - h, cx + w_ / 2.0, ir.bottom); // apoiado na base, como no Finder
        if s().view != View::Icons {
            let cy = (ir.top + ir.bottom) / 2.0;
            dst = rf(cx - w_ / 2.0, cy - h / 2.0, cx + w_ / 2.0, cy + h / 2.0);
        }
        rt.DrawBitmap(&bmp, Some(&dst), thumb_alpha(&key), D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    } else if let Some(kd) = s().kinds.get(&key).copied() {
        if kd == thumbs::Kind::Folder {
            draw_folder(rt, ir, 0, b);
        } else {
            if !tahoe && crate::leopard_theme() {
                let n = leopard::doc_icon(&e.name);
                if !n.is_empty() && draw_leo_png(rt, n, ir) { return; }
            }
            draw_document(rt, ir, &e.name, b);
        }
    } else {
        if thumbnail_in_view(ir) {
            crate::request_thumb(&e.path, &key, (thumb_bucket() as f32 * s().scale).round() as i32, false);
        }
        if s().thumbnail_cache {
            draw_document(rt, ir, &e.name, b);
        }
    }
}
pub unsafe fn draw_entry_icon(rt: &ID2D1RenderTarget, e: &Entry, ir: RectF, b: &ID2D1SolidColorBrush) {
    if e.hidden {
        let lp = D2D1_LAYER_PARAMETERS {
            contentBounds: rf(-1e7, -1e7, 1e7, 1e7),
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: mat::ident(),
            opacity: 0.5,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        rt.PushLayer(&lp, None);
        draw_entry_icon_raw(rt, e, ir, b);
        rt.PopLayer();
        return;
    }
    draw_entry_icon_raw(rt, e, ir, b);
}
/// Ícone grande (prévia das colunas e da galeria): pede uma miniatura em alta resolução à parte.
/// sem esmaecer os ocultos: o Quick Look mostra o arquivo em cheio (porte do GitHub PR #78)
pub unsafe fn draw_big_icon_raw(rt: &ID2D1RenderTarget, e: &Entry, bx: RectF, b: &ID2D1SolidColorBrush) {
    let tahoe = s().tahoe;
    if e.dir && is_drive_root(&e.path) {
        draw_drive(rt, e.drive_type, bx, b);
        return;
    }
    if e.dir && pastacor::draw(rt, &e.path, bx, tahoe) {
        return;
    }
    if e.dir && e.emblem == 0 && tahoe && pastacor::draw_color(rt, crate::folder_color(), bx, tahoe) {
        return;
    }
    if e.dir {
        draw_folder(rt, bx, e.emblem, b);
        return;
    }
    let big = format!("{}|G", e.key());
    // Quick Look: a foto na resolução da tela (até 2560 px), não a miniatura de 512 ampliada (ficava borrada). Enquanto
    // ela não chega, a de 512 fica no lugar; só uma fica guardada por vez (cada uma tem dezenas de MB)
    let i = crate::quicklook::ql_item();
    if s().ql && i >= 0 && s().items[i as usize].path == e.path && !s().kinds.contains_key(&e.key()) {
        let q = format!("{}|Q", e.key());
        if let Some(Some(bmp)) = crate::image_for(&q) {
            let sz = bmp.GetPixelSize();
            let k = ((bx.right - bx.left) / sz.width as f32).min((bx.bottom - bx.top) / sz.height as f32);
            let (w_, h) = (sz.width as f32 * k, sz.height as f32 * k);
            let (cx, cy) = ((bx.left + bx.right) / 2.0, (bx.top + bx.bottom) / 2.0);
            rt.DrawBitmap(&bmp, Some(&rf(cx - w_ / 2.0, cy - h / 2.0, cx + w_ / 2.0, cy + h / 2.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            return;
        }
        if !s().requested.contains(&q) && !s().kinds.contains_key(&q) {
            let old: Vec<_> = s().images.keys().filter(|k| k.ends_with("|Q")).cloned().collect();
            for key in old {
                s().images.remove(&key);
                s().img_born.remove(&key);
            }
            s().requested.retain(|k| !k.ends_with("|Q"));
            crate::request_thumb(&e.path, &q, 2560, true);
        }
    }
    if let Some(Some(bmp)) = crate::image_for(&big) {
        let sz = bmp.GetPixelSize();
        let k = ((bx.right - bx.left) / sz.width as f32).min((bx.bottom - bx.top) / sz.height as f32);
        let (w_, h) = (sz.width as f32 * k, sz.height as f32 * k);
        let (cx, cy) = ((bx.left + bx.right) / 2.0, (bx.top + bx.bottom) / 2.0);
        let a_ = thumb_alpha(&big);
        if a_ < 1.0 {
            draw_entry_icon_raw(rt, e, bx, b); // a grande entra por cima da pequena
        }
        rt.DrawBitmap(&bmp, Some(&rf(cx - w_ / 2.0, cy - h / 2.0, cx + w_ / 2.0, cy + h / 2.0)), a_, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        return;
    }
    draw_entry_icon_raw(rt, e, bx, b); // enquanto não chega (ou se não houver miniatura)
    let doc = matches!(s().kinds.get(&e.key()), Some(thumbs::Kind::Document | thumbs::Kind::Folder)) || s().kinds.contains_key(&big);
    if !doc && (s().ql || thumbnail_in_view(bx)) {
        crate::request_thumb(&e.path, &big, (512.0 * s().scale).round() as i32, true);
    }
}
pub unsafe fn draw_big_icon(rt: &ID2D1RenderTarget, e: &Entry, bx: RectF, b: &ID2D1SolidColorBrush) {
    if e.hidden {
        let lp = D2D1_LAYER_PARAMETERS {
            contentBounds: rf(-1e7, -1e7, 1e7, 1e7),
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: mat::ident(),
            opacity: 0.5,
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS_NONE,
        };
        rt.PushLayer(&lp, None);
        draw_big_icon_raw(rt, e, bx, b);
        rt.PopLayer();
        return;
    }
    draw_big_icon_raw(rt, e, bx, b);
}
/// bolinhas das etiquetas, sobrepostas como no Finder, com um anel da cor do fundo entre elas
pub fn tag_dots_width(mask: u32) -> f32 {
    let n = mask.count_ones();
    if n > 0 {
        9.0 + (n - 1) as f32 * 6.0
    } else {
        0.0
    }
}
pub unsafe fn draw_tag_dots(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, mut x: f32, cy: f32, mask: u32, ring: Cor) {
    for t in 0..tags::COUNT {
        if mask & (1 << t) == 0 {
            continue;
        }
        b.SetColor(&ring);
        rt.FillEllipse(&ell(pt(x + 4.5, cy), 5.6, 5.6), b);
        b.SetColor(&crate::rgb_u32(tags::color(t)));
        rt.FillEllipse(&ell(pt(x + 4.5, cy), 4.5, 4.5), b);
        x += 6.0;
    }
}
pub fn byte_size(n: u64) -> String {
    let mut b = [0u16; 64];
    unsafe {
        let _ = comum::windows::Win32::UI::Shell::StrFormatByteSizeW(n as i64, &mut b);
    }
    from_w(&b)
}
/// Espaço livre sempre com uma casa (issue #445: "140 GB" escondia o 140,3), nas mesmas unidades do Windows (1 GB =
/// 1024 MB), com a vírgula ou o ponto do Windows. Abaixo de 1 GB fica o texto do Windows.
pub fn free_size(n: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let v = n as f64;
    let (num, uni) = if v >= GB * 1024.0 { (v / (GB * 1024.0), "TB") } else if v >= GB { (v / GB, "GB") } else { return byte_size(n) };
    let mut sep = [0u16; 8];
    let k = unsafe { comum::windows::Win32::Globalization::GetLocaleInfoEx(comum::windows::core::PCWSTR::null(), 0x0E /* LOCALE_SDECIMAL */, Some(&mut sep)) };
    let dec = if k > 1 { from_w(&sep[..k as usize - 1]) } else { ".".into() };
    format!("{:.1} {uni}", num).replace('.', &dec)
}
/// Formata espaço livre/total já sondado (sem chamadas de disco na thread da UI).
pub fn format_drive_info(drive_type: u32, free_bytes: u64, total_bytes: u64, curto: bool) -> String {
    if (drive_type != 3 && drive_type != 2) || total_bytes == 0 {
        return String::new();
    }
    if curto {
        cf!(tr("%ls disponíveis"), free_size(free_bytes))
    } else {
        cf!(tr("%ls disponíveis de %ls"), free_size(free_bytes), byte_size(total_bytes))
    }
}
/// issue #60: o espaço dos discos ("120 GB disponíveis de 476 GB"). Só discos locais.
pub fn drive_info(path: &str) -> String {
    drive_info_k(path, false)
}
/// curto: só o livre (embaixo do ícone)
pub fn drive_info_k(path: &str, curto: bool) -> String {
    if !is_drive_root(path) || !path.ends_with('\\') {
        return String::new();
    }
    if !crate::modo_foto() && s_pronto() && !s().hwnd.0.is_null() {
        let Some(root) = crate::listing::normalize_drive_root(path) else { return String::new() };
        let now = unsafe { GetTickCount() };
        if let Some(meta) = s().drive_cache.get(&root) {
            if now.wrapping_sub(meta.probed_at_ms) > 15_000 {
                crate::listing::request_drive_probe(s().hwnd, &root, false);
            }
            if !meta.exists {
                return String::new();
            }
            return format_drive_info(meta.drive_type, meta.free_bytes, meta.total_bytes, curto);
        }
        crate::listing::request_drive_probe(s().hwnd, &root, false);
        return String::new();
    }
    let pw = wz(path);
    unsafe {
        let t = comum::windows::Win32::Storage::FileSystem::GetDriveTypeW(pc(&pw));
        if t != 3 && t != 2 {
            return String::new();
        }
        let (mut fr, mut total) = (0u64, 0u64);
        if comum::windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(pc(&pw), Some(&mut fr), Some(&mut total), None).is_err() || total == 0 {
            return String::new();
        }
        format_drive_info(t, fr, total, curto)
    }
}
pub fn size_text(e: &Entry) -> String {
    if e.dir {
        let d = drive_info(&e.path);
        if !d.is_empty() {
            return d;
        }
        if s().calc_folder_sizes {
            if let Some(&sz) = s().folder_sizes.get(&e.path.to_lowercase()) {
                return byte_size(sz);
            }
        }
        return "--".into();
    }
    byte_size(e.size)
}
/// "Hoje às 14:09", "Ontem às 10:30", "17 de jun. de 2024 às 20:33", como o Finder com datas relativas.
pub fn date_text(mtime: u64) -> String {
    const MONTHS: [&str; 12] = ["jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.", "dez."];
    let st = local_st(mtime);
    let now = unsafe { GetLocalTime() };
    let dn = |t: &SYSTEMTIME| {
        let mut f = FILETIME::default();
        unsafe {
            let _ = comum::windows::Win32::System::Time::SystemTimeToFileTime(t, &mut f);
        }
        ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) / (10_000_000 * 86400)
    };
    let (d, n) = (dn(&st), dn(&now));
    if s().rel_dates && d == n {
        cf!(tr("Hoje às %02d:%02d"), st.wHour, st.wMinute)
    } else if s().rel_dates && d + 1 == n {
        cf!(tr("Ontem às %02d:%02d"), st.wHour, st.wMinute)
    } else if idioma::pt() {
        format!("{} de {} de {} às {:02}:{:02}", st.wDay, MONTHS[(st.wMonth as usize).clamp(1, 12) - 1], st.wYear, st.wHour, st.wMinute)
    } else {
        idioma::date_time(&st, 0)
    }
}
/// cabeçalho da lista: Nome | Tamanho | Tipo | Data de Modificação, com a seta da ordenação
pub fn hit_header(p: Ponto) -> Option<SortCol> {
    if s().view != View::List || p.x < s().lay.sidebar_w || p.y < top_h() || p.y >= top_h() + s().lay.header_h {
        return None;
    }
    let k = cols();
    Some(if k.created && p.x >= k.cr_l - 6.0 {
        SortCol::Created
    } else if k.date && p.x >= k.date_l - 6.0 {
        SortCol::Date
    } else if k.kind && p.x >= k.kind_l - 6.0 {
        SortCol::Kind
    } else if k.size && p.x >= k.size_l - 6.0 {
        SortCol::Size
    } else {
        SortCol::Name
    })
}
#[allow(unused)]
fn _uso() {
    let _ = unsafe { GetTickCount() };
}

#[cfg(test)]
mod drive_tests {
    use super::*;
    use comum::windows::Win32::System::WindowsProgramming::DRIVE_FIXED;

    #[test]
    fn only_volume_roots_get_drive_icons() {
        for root in ["C:\\", "e:/", "T:\\"] {
            assert!(is_drive_root(root));
        }
        for path in ["", "C:", "C:x", "C:\\x", "1:\\", "\\\\server\\share"] {
            assert!(!is_drive_root(path));
        }
    }

    #[test]
    fn volumes_use_distinct_artwork() {
        assert_eq!(drive_asset(DRIVE_FIXED, false), "HD");
        assert_eq!(drive_asset(DRIVE_CDROM, false), "CD");
        assert_eq!(drive_asset(DRIVE_REMOTE, true), "side rede");
        assert_eq!(drive_asset(DRIVE_REMOVABLE, true), "side removivel");
        let pixel = [120, 120, 120, 128];
        let [fixed, usb, network] = [DRIVE_FIXED, DRIVE_REMOVABLE, DRIVE_REMOTE].map(|kind| {
            let mut result = pixel;
            tint_drive(&mut result, kind);
            assert_eq!(result[3], pixel[3]);
            assert!(result[..3].iter().all(|&c| c <= result[3]));
            result
        });
        assert_eq!(fixed, pixel);
        assert!(usb[2] > usb[1] && usb[1] > usb[0]);
        assert!(network[0] > network[1] && network[1] > network[2]);
    }
}

#[cfg(test)]
mod testes_nome {
    use super::middle_trim;
    // largura fingida: 7 px por caractere
    fn w(t: &str) -> f32 {
        t.chars().count() as f32 * 7.0
    }
    #[test]
    fn cabe_fica_igual() {
        assert_eq!(middle_trim("foto.png", 200.0, w), "foto.png");
    }
    #[test]
    fn corta_no_meio_e_guarda_a_extensao() {
        let n = "Relatorio anual de vendas da empresa para o conselho 2026.pdf";
        let r = middle_trim(n, 200.0, w);
        assert!(r.ends_with("2026.pdf"), "{r}");
        assert!(r.contains('\u{2026}') && r.starts_with("Relatorio"), "{r}");
        assert!(w(&r) <= 200.0, "{r}");
    }
    #[test]
    fn sem_extensao_guarda_o_fim() {
        let r = middle_trim("pasta sem ponto com nome absurdamente longo demais", 150.0, w);
        assert!(r.starts_with("pasta") && r.ends_with("demais"), "{r}");
        assert!(w(&r) <= 150.0, "{r}");
    }
    #[test]
    fn espaco_minusculo_nao_quebra() {
        assert_eq!(middle_trim("abcdefghij.txt", 3.0, w), "\u{2026}");
        assert!(w(&middle_trim("abcdefghij.txt", 30.0, w)) <= 30.0);
    }
    #[test]
    fn format_drive_info_skips_remote_and_formats_local() {
        assert_eq!(super::format_drive_info(4, 1024, 2048, false), "");
        assert_eq!(super::format_drive_info(3, 0, 0, true), "");
        let short = super::format_drive_info(3, 10 * 1024 * 1024 * 1024, 100 * 1024 * 1024 * 1024, true);
        assert!(!short.is_empty());
        let long = super::format_drive_info(2, 10 * 1024 * 1024 * 1024, 100 * 1024 * 1024 * 1024, false);
        assert!(long.len() > short.len());
    }
}
