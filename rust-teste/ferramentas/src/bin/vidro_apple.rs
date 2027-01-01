//! Draws the glass off screen, the one of today and the experimental Apple Liquid Glass side by side, over a few
//! backgrounds, and writes one BMP. It also checks the Apple one against the published numbers over solid colours.
//!   WacOSVidroApple.exe [out.bmp] [slider 0..1]
use comum::liquido::{self, Corner, Material, Vidro};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Dxgi::*;
use comum::{col, rf, Ponto};

const S: f32 = 2.0; // pixels per point
const PW: f32 = 400.0;
const PH: f32 = 300.0;

struct Tela {
    d3d: ID3D11Device,
    tex: ID3D11Texture2D,
    dc: ID2D1DeviceContext,
    w: u32,
    h: u32,
}
impl Tela {
    unsafe fn nova(w: u32, h: u32) -> Result<Self> {
        let d3d = comum::gpu::criar_na_tela().ok_or(Error::from(E_FAIL))?;
        let fac: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dc = fac.CreateDevice(&d3d.cast::<IDXGIDevice>()?)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, ..Default::default() };
        let mut t = None;
        d3d.CreateTexture2D(&desc, None, Some(&mut t))?;
        let tex = t.unwrap();
        let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, colorContext: std::mem::ManuallyDrop::new(None) };
        dc.SetTarget(&dc.CreateBitmapFromDxgiSurface(&tex.cast::<IDXGISurface>()?, Some(&bp))?);
        dc.SetDpi(96.0 * S, 96.0 * S);
        Ok(Tela { d3d, tex, dc, w, h })
    }
    unsafe fn ler(&self) -> Result<Vec<u8>> {
        let ctx = self.d3d.GetImmediateContext()?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        self.tex.GetDesc(&mut d);
        (d.Usage, d.BindFlags, d.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
        let mut st = None;
        self.d3d.CreateTexture2D(&d, None, Some(&mut st))?;
        let st = st.unwrap();
        ctx.CopyResource(&st, &self.tex);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        let mut v = Vec::with_capacity((self.w * self.h * 4) as usize);
        for y in 0..self.h as usize {
            v.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), self.w as usize * 4));
        }
        ctx.Unmap(&st, 0);
        Ok(v)
    }
}
fn salvar(caminho: &str, px: &[u8], w: u32, h: u32) {
    let mut f = Vec::with_capacity(54 + px.len());
    f.extend_from_slice(b"BM");
    for v in [54 + px.len() as u32, 0, 54, 40, w, (-(h as i32)) as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        f.extend_from_slice(&v.to_le_bytes());
    }
    f.extend_from_slice(px);
    let _ = std::fs::write(caminho, f);
}
/// 0 stripes and circles, 1 dark photo-like gradient, 2 text on white, 3 colour blocks
unsafe fn fundo(dc: &ID2D1DeviceContext, x: f32, y: f32, tipo: usize) -> Result<()> {
    let b = |c| dc.CreateSolidColorBrush(&c, None);
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| rf(x + x0, y + y0, x + x1, y + y1);
    match tipo {
        0 => {
            dc.FillRectangle(&r(0.0, 0.0, PW, PH), &b(col(0.96, 0.95, 0.92, 1.0))?);
            for i in 0..20 {
                let c = [col(0.95, 0.35, 0.25, 1.0), col(0.15, 0.55, 0.95, 1.0), col(0.1, 0.1, 0.12, 1.0), col(0.98, 0.75, 0.15, 1.0)][i % 4];
                dc.FillRectangle(&r(i as f32 * 20.0, 0.0, i as f32 * 20.0 + 9.0, PH), &b(c)?);
            }
        }
        1 => {
            for i in 0..60 {
                let t = i as f32 / 60.0;
                dc.FillRectangle(&r(0.0, t * PH, PW, (t + 1.0 / 60.0) * PH + 0.5), &b(col(0.05 + 0.35 * t, 0.08 + 0.10 * t, 0.25 + 0.25 * (1.0 - t), 1.0))?);
            }
            for i in 0..26 {
                let (a, k) = ((i * 73 % 400) as f32, (i * 131 % 300) as f32);
                dc.FillEllipse(&D2D1_ELLIPSE { point: Ponto { x: x + a, y: y + k }, radiusX: 3.0 + (i % 5) as f32 * 4.0, radiusY: 3.0 + (i % 5) as f32 * 4.0 }, &b(col(1.0, 0.6 + 0.02 * i as f32, 0.35, 0.8))?);
            }
        }
        2 => {
            dc.FillRectangle(&r(0.0, 0.0, PW, PH), &b(col(1.0, 1.0, 1.0, 1.0))?);
            let k = b(col(0.15, 0.15, 0.17, 1.0))?;
            for l in 0..25 {
                let mut a = 8.0;
                let mut i = l * 7;
                while a < PW - 30.0 {
                    let w = 8.0 + (i * 37 % 29) as f32;
                    dc.FillRectangle(&r(a, l as f32 * 12.0 + 3.0, a + w, l as f32 * 12.0 + 8.0), &k);
                    a += w + 5.0;
                    i += 1;
                }
            }
        }
        _ => {
            for i in 0..8 {
                for j in 0..6 {
                    let h = ((i * 5 + j * 3) % 12) as f32 / 12.0 * std::f32::consts::TAU;
                    let c = col(0.5 + 0.45 * h.cos(), 0.5 + 0.45 * (h - 2.1).cos(), 0.5 + 0.45 * (h + 2.1).cos(), 1.0);
                    dc.FillRectangle(&r(i as f32 * 50.0, j as f32 * 50.0, i as f32 * 50.0 + 50.0, j as f32 * 50.0 + 50.0), &b(c)?);
                }
            }
        }
    }
    Ok(())
}
unsafe fn vidros(dc: &ID2D1DeviceContext, x: f32, y: f32, escuro: f32) -> bool {
    let v = |l: f32, t: f32, w: f32, h: f32, c: Corner, m: Material| Vidro::new(rf(x + l, y + t, x + l + w, y + t + h), c, m).darkness(escuro);
    [
        v(40.0, 20.0, 320.0, 64.0, Corner::Radius(22.0), Material::REGULAR), // a Dock
        v(40.0, 110.0, 170.0, 165.0, Corner::Radius(24.0), Material::THICK), // a panel
        v(235.0, 110.0, 130.0, 44.0, Corner::Capsule, Material::REGULAR),    // a capsule
        v(235.0, 172.0, 44.0, 44.0, Corner::Capsule, Material::REGULAR),     // a round button
        v(300.0, 172.0, 64.0, 44.0, Corner::Capsule, Material::CLEAR),       // clear glass
        v(235.0, 234.0, 130.0, 40.0, Corner::Capsule, Material::REGULAR.tinted(liquido::cor4(0.0, 0.48, 1.0, 0.86))),
    ]
    .iter()
    .all(|g| comum::liquido_gpu::desenhar(dc, g, comum::liquido_gpu::Fundo::Alvo, 0))
}
/// a close button pulled to the right, then down and left, and let go: one frame every 30 ms, top to bottom in rows
unsafe fn botoes(saida: &str) -> Result<()> {
    let t = Tela::nova(1600, 480)?;
    let (r, z) = (7.0f32, 2.5f32); // the radius in points, drawn larger to see it
    t.dc.BeginDraw();
    t.dc.Clear(Some(&col(0.93, 0.93, 0.94, 1.0)));
    let (b, aro) = (t.dc.CreateSolidColorBrush(&col(1.0, 0.373, 0.341, 1.0), None)?, t.dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.25), None)?);
    for (linha, puxa) in [liquido::v2(30.0, 0.0), liquido::v2(-14.0, 22.0)].into_iter().enumerate() {
        let mut g = comum::elastico::Gota::default();
        for quadro in 0..20 {
            let preso = quadro < 9;
            for _ in 0..4 {
                let p = puxa * ((quadro as f32 + 1.0) / 6.0).min(1.0);
                g.passo(preso.then_some(p), p, r, 0.0075);
            }
            let c = liquido::v2(20.0 + quadro as f32 * 39.0, 55.0 + linha as f32 * 110.0);
            let m = g.forma(r).matriz(liquido::V2::ZERO);
            let m = comum::windows::Foundation::Numerics::Matrix3x2 { M11: m.M11 * z, M12: m.M12 * z, M21: m.M21 * z, M22: m.M22 * z, M31: c.x + m.M31 * z, M32: c.y + m.M32 * z };
            t.dc.DrawEllipse(&D2D1_ELLIPSE { point: Ponto { x: c.x, y: c.y }, radiusX: r * z, radiusY: r * z }, &aro, 0.5, None);
            t.dc.SetTransform(&m);
            t.dc.FillEllipse(&D2D1_ELLIPSE { point: Ponto { x: 0.0, y: 0.0 }, radiusX: r, radiusY: r }, &b);
            t.dc.SetTransform(&comum::windows::Foundation::Numerics::Matrix3x2::identity());
        }
    }
    t.dc.EndDraw(None, None)?;
    salvar(saida, &t.ler()?, t.w, t.h);
    Ok(())
}
fn main() -> Result<()> {
    let saida = std::env::args().nth(1).unwrap_or("vidro_apple.bmp".into());
    // the place of the slider in the picture (0 Clear .. 1 Tinted); without it, the one set in Settings
    let posicao = std::env::args().nth(2).and_then(|v| v.parse::<f32>().ok());
    unsafe {
        // columns: today light, Apple light, today dark, Apple dark; rows: the backgrounds
        let (w, h) = ((PW * 4.0 * S) as u32, (PH * 4.0 * S) as u32);
        let t = Tela::nova(w, h)?;
        let mut ok = true;
        for coluna in 0..4usize {
            liquido::forcar_apple(Some(coluna % 2 == 1), posicao);
            for linha in 0..4usize {
                let (x, y) = (coluna as f32 * PW, linha as f32 * PH);
                t.dc.BeginDraw();
                t.dc.PushAxisAlignedClip(&rf(x, y, x + PW, y + PH), D2D1_ANTIALIAS_MODE_ALIASED);
                fundo(&t.dc, x, y, linha)?;
                t.dc.PopAxisAlignedClip();
                ok &= vidros(&t.dc, x, y, (coluna / 2) as f32);
                t.dc.EndDraw(None, None)?;
            }
        }
        botoes(&saida.replace(".bmp", "_botoes.bmp"))?;
        println!("drawn: {ok} {}", comum::liquido_gpu::erro());
        salvar(&saida, &t.ler()?, w, h);

        // the face over solid colours against the published formula, in the middle of a 90 pt glass
        let t = Tela::nova(400, 400)?;
        let mut pior = 0.0f32;
        // (slider; light: transmittance, chroma; dark: transmittance small and large, lift, chroma)
        for (pos, lt, lk, dp, dg, dl, dk) in [(0.0f32, 0.592f32, 1.17f32, 0.597f32, 0.447f32, 1.0f32, 1.02f32), (0.25, 0.530, 1.076, 0.5965, 0.3965, 1.29, 0.9875), (0.5, 0.468, 0.982, 0.596, 0.346, 1.58, 0.955), (1.0, 0.286, 0.751, 0.295, 0.195, 1.13, 0.572)] {
        liquido::forcar_apple(Some(true), Some(pos));
        for escuro in [0.0f32, 1.0] {
            for c in [[0.0f32, 0.0, 0.0], [1.0, 1.0, 1.0], [0.5, 0.5, 0.5], [0.2, 0.5, 0.8], [0.7, 0.45, 0.3]] {
                t.dc.BeginDraw();
                t.dc.Clear(Some(&col(c[0], c[1], c[2], 1.0)));
                let g = Vidro::new(rf(20.0, 55.0, 180.0, 145.0), Corner::Radius(24.0), Material::REGULAR).darkness(escuro);
                let feito = comum::liquido_gpu::desenhar(&t.dc, &g, comum::liquido_gpu::Fundo::Alvo, 0);
                t.dc.EndDraw(None, None)?;
                let px = t.ler()?;
                let i = (200 * 400 + 200) * 4;
                let saiu = [px[i + 2] as f32, px[i + 1] as f32, px[i] as f32];
                let b = c.map(|v| (v * 255.0).round() / 255.0);
                let yy = 0.2126 * b[0] + 0.7152 * b[1] + 0.0722 * b[2];
                let (e, tt, lift, k) = if pos == 0.0 { (0.126, 0.954, 0.0, 1.057) } else if escuro < 0.5 { ((1.0 - lt) * 0.99, lt, 0.13, lk) } else { (32.0 / 255.0, dp + (dg - dp) * liquido::smoothstep(75.0, 105.0, 90.0), dl, dk) };
                let quer = b.map(|v| ((e + tt * (yy + lift * yy * (1.0 - yy)) + k * (v - yy)).clamp(0.0, 1.0)) * 255.0);
                let dif = (0..3).map(|j| (saiu[j] - quer[j]).abs()).fold(0.0, f32::max);
                pior = pior.max(dif);
                println!("{pos} {} {c:?}: drawn {saiu:?}, formula {:?}{}", if escuro > 0.5 { "dark " } else { "light" }, quer.map(|v| v.round()), if feito { "" } else { " NOT DRAWN" });
            }
        }
        }
        println!("face: worst difference {pior:.1}/255");
        // the blur: a black/white edge under a large glass; the distance between 16 % and 84 % of the step is 2 sigma
        for (pos, lift, pede) in [(0.0f32, 0.0f32, 0.35f32), (0.25, 0.13, 1.6 * 4.0 * 0.25f32.exp())] {
        liquido::forcar_apple(Some(true), Some(pos));
        let t = Tela::nova(1200, 1000)?;
        t.dc.BeginDraw();
        t.dc.Clear(Some(&col(0.0, 0.0, 0.0, 1.0)));
        t.dc.FillRectangle(&rf(300.0, 0.0, 600.0, 500.0), &t.dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None)?);
        let g = Vidro::new(rf(50.0, 50.0, 550.0, 450.0), Corner::Radius(24.0), Material::THICK).darkness(0.0);
        comum::liquido_gpu::desenhar(&t.dc, &g, comum::liquido_gpu::Fundo::Alvo, 0);
        t.dc.EndDraw(None, None)?;
        let px = t.ler()?;
        let linha: Vec<f32> = (400..800).map(|x| px[(500 * 1200 + x) * 4] as f32).collect();
        let (lo, hi) = (linha[0], linha[399]);
        // undo the face's lift: L = Y + a Y (1 - Y)
        let y: Vec<f32> = linha.iter().map(|v| ((v - lo) / (hi - lo)).clamp(0.0, 1.0)).map(|l| if lift == 0.0 { l } else { (1.0 + lift - ((1.0 + lift) * (1.0 + lift) - 4.0 * lift * l).sqrt()) / (2.0 * lift) }).collect();
        let passa = |k: f32| y.iter().position(|v| *v >= k).unwrap_or(0) as f32;
        println!("blur at {pos}: sigma {:.1} px measured, {:.1} px asked for", (passa(0.841) - passa(0.159)) / 2.0, pede * S);
        }
    }
    Ok(())
}
