//! Teste sem tela do vidro do rust-glass (comum::liquido_gpu) no mesmo caminho do vidro real do Shell: o dispositivo
//! da placa da tela, uma superfície de desenho do Windows.UI.Composition (BeginDraw) e o fundo montado numa textura
//! do mesmo dispositivo (Fundo::Textura). Grava o painel desenhado num BMP e diz se saiu alguma coisa.
//!   WacOSLiquidoTeste.exe [saida.bmp]
use comum::windows::core::*;
use comum::windows::Foundation::Numerics::Matrix3x2;
use comum::windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
use comum::windows::Graphics::SizeInt32;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Dxgi::*;
use comum::windows::Win32::System::WinRT::Composition::*;
use comum::windows::Win32::System::WinRT::*;
use comum::windows::UI::Composition::*;

const W: u32 = 360;
const H: u32 = 420;

unsafe fn salvar_bmp(caminho: &str, px: &[u8], w: u32, h: u32) {
    let mut f = Vec::new();
    let tam = 54 + px.len() as u32;
    f.extend_from_slice(b"BM");
    f.extend_from_slice(&tam.to_le_bytes());
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&54u32.to_le_bytes());
    f.extend_from_slice(&40u32.to_le_bytes());
    f.extend_from_slice(&(w as i32).to_le_bytes());
    f.extend_from_slice(&(-(h as i32)).to_le_bytes());
    f.extend_from_slice(&1u16.to_le_bytes());
    f.extend_from_slice(&32u16.to_le_bytes());
    f.extend_from_slice(&[0; 24]);
    f.extend_from_slice(px);
    let _ = std::fs::write(caminho, f);
}

/// lê w x h a partir de (x, y) de uma textura do dispositivo
unsafe fn ler(d3d: &ID3D11Device, tex: &ID3D11Texture2D, x: u32, y: u32) -> Result<Vec<u8>> {
    let ctx = d3d.GetImmediateContext()?;
    let mut d = D3D11_TEXTURE2D_DESC::default();
    tex.GetDesc(&mut d);
    let sd = D3D11_TEXTURE2D_DESC { Width: W, Height: H, MipLevels: 1, ArraySize: 1, Format: d.Format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0 };
    let mut st = None;
    d3d.CreateTexture2D(&sd, None, Some(&mut st))?;
    let st = st.unwrap();
    let caixa = D3D11_BOX { left: x, top: y, front: 0, right: x + W, bottom: y + H, back: 1 };
    ctx.CopySubresourceRegion(&st, 0, 0, 0, 0, tex, 0, Some(&caixa));
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
    let mut v = Vec::with_capacity((W * H * 4) as usize);
    for row in 0..H {
        v.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add((row * m.RowPitch) as usize), (W * 4) as usize));
    }
    ctx.Unmap(&st, 0);
    Ok(v)
}

fn resumo(nome: &str, px: &[u8]) {
    let n = px.len() / 4;
    let opacos = px.chunks(4).filter(|p| p[3] > 8).count();
    let media: [u64; 4] = px.chunks(4).fold([0; 4], |mut a, p| {
        for i in 0..4 {
            a[i] += p[i] as u64;
        }
        a
    });
    println!("{nome}: {:.1} % com alfa, média BGRA = {:?}", opacos as f64 * 100.0 / n as f64, media.map(|x| x / n as u64));
}

fn main() -> Result<()> {
    let saida = std::env::args().nth(1).unwrap_or("liquido_teste.bmp".into());
    unsafe {
        let d3d = comum::gpu::criar_na_tela().ok_or(Error::from(E_FAIL))?;
        if let Ok(mt) = d3d.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        let dx: IDXGIDevice = d3d.cast()?;
        let fac: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let d2d = fac.CreateDevice(&dx)?;
        let util = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        // a "tela montada": listras coloridas, opaca
        let (tw, th) = (1600u32, 1000u32);
        let nd = D3D11_TEXTURE2D_DESC { Width: tw, Height: th, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, ..Default::default() };
        let mut tela = None;
        d3d.CreateTexture2D(&nd, None, Some(&mut tela))?;
        let tela = tela.unwrap();
        let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, colorContext: std::mem::ManuallyDrop::new(None) };
        let alvo_tela = util.CreateBitmapFromDxgiSurface(&tela.cast::<IDXGISurface>()?, Some(&bp))?;
        util.SetTarget(&alvo_tela);
        util.BeginDraw();
        let branco = std::env::args().any(|a| a == "--branco");
        util.Clear(Some(&if branco { D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 } } else { D2D1_COLOR_F { r: 0.1, g: 0.3, b: 0.7, a: 1.0 } }));
        let br = util.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 0.6, b: 0.1, a: 1.0 }, None)?;
        for i in 0..if branco { 0 } else { 40 } {
            let x = i as f32 * 40.0;
            util.FillRectangle(&D2D_RECT_F { left: x, top: 0.0, right: x + 16.0, bottom: th as f32 }, &br);
        }
        util.EndDraw(None, None)?;
        util.SetTarget(None);

        let o = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
        let _dq = CreateDispatcherQueueController(o)?;
        let comp = Compositor::new()?;
        let gfx = comp.cast::<ICompositorInterop>()?.CreateGraphicsDevice(&d2d)?;
        if std::env::args().any(|a| a == "--atlas") {
            // as superfícies pequenas da Composição dividem uma textura (atlas)? um vidro que passa da borda da sua
            // escreve na vizinha
            let mut v = Vec::new();
            for i in 0..4 {
                let s2 = gfx.CreateDrawingSurface2(SizeInt32 { Width: 300 + i * 10, Height: 80 }, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
                let si2: ICompositionDrawingSurfaceInterop = s2.cast()?;
                let mut o2 = POINT::default();
                let d2: ID2D1DeviceContext = si2.BeginDraw(None, &mut o2)?;
                let t: ID2D1Bitmap1 = d2.GetTarget()?.cast()?;
                let tx: ID3D11Texture2D = t.GetSurface()?.cast()?;
                let mut dd = D3D11_TEXTURE2D_DESC::default();
                tx.GetDesc(&mut dd);
                println!("superfície {i}: atlas {:?} {}x{}, deslocamento {:?}", tx.as_raw(), dd.Width, dd.Height, (o2.x, o2.y));
                d2.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                si2.EndDraw()?;
                v.push(s2);
            }
            // um vidro que ocupa a superfície 1 inteira (com a sombra do material passando da borda, como o do Dock)
            let si1: ICompositionDrawingSurfaceInterop = v[1].cast()?;
            let mut o1 = POINT::default();
            let d1: ID2D1DeviceContext = si1.BeginDraw(None, &mut o1)?;
            d1.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
            let recorta = std::env::args().any(|a| a == "--recortar");
            if recorta {
                d1.PushAxisAlignedClip(&comum::rf(o1.x as f32, o1.y as f32, o1.x as f32 + 310.0, o1.y as f32 + 80.0), D2D1_ANTIALIAS_MODE_ALIASED);
            }
            d1.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: o1.x as f32, M32: o1.y as f32 });
            let g1 = comum::liquido::Vidro::new(comum::rf(4.0, 4.0, 306.0, 76.0), comum::liquido::Corner::Radius(20.0), comum::liquido::Material::REGULAR);
            let ok1 = comum::liquido_gpu::desenhar(&d1, &g1, comum::liquido_gpu::Fundo::Textura { tex: &tela, desvio: (100.0 - o1.x as f32, 100.0 - o1.y as f32) }, 0);
            if recorta {
                d1.PopAxisAlignedClip();
            }
            d1.Flush(None, None)?;
            let t: ID2D1Bitmap1 = d1.GetTarget()?.cast()?;
            let tx: ID3D11Texture2D = t.GetSurface()?.cast()?;
            // o que caiu na superfície 0 (à esquerda) e na 3 (embaixo), que estavam transparentes
            let viz0 = ler(&d3d, &tx, 0, 0)?;
            let n0 = viz0.chunks(4).enumerate().filter(|(i, p)| (i % W as usize) < 300 && (i / W as usize) >= 2 && (i / W as usize) < 82 && p[3] > 0).count();
            let n3 = viz0.chunks(4).enumerate().filter(|(i, p)| (i % W as usize) < 300 && (i / W as usize) >= 84 && (i / W as usize) < 164 && p[3] > 0).count();
            si1.EndDraw()?;
            println!("vidro na superfície 1 (desenhar = {ok1}, recorte = {recorta}): {n0} px escritos na superfície 0, {n3} px na superfície 3");
        }
        if std::env::args().any(|a| a == "--dock") {
            // o Dock: uma superfície grande (maior que o atlas) com a margem da sombra, redesenhada várias vezes,
            // com uma superfície pequena (a dica, um botão) redesenhada entre uma e outra
            let (dw, dh, m) = (1500i32, 170i32, 41.0f32);
            let sd = gfx.CreateDrawingSurface2(SizeInt32 { Width: dw, Height: dh }, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
            let sp = gfx.CreateDrawingSurface2(SizeInt32 { Width: 120, Height: 40 }, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
            for vez in 0..12 {
                let si: ICompositionDrawingSurfaceInterop = sd.cast()?;
                let mut o = POINT::default();
                let d: ID2D1DeviceContext = si.BeginDraw(None, &mut o)?;
                d.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                d.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: o.x as f32, M32: o.y as f32 });
                let g = comum::liquido::Vidro::new(comum::rf(m, m, dw as f32 - m, dh as f32 - m), comum::liquido::Corner::Radius(26.0), comum::liquido::Material::REGULAR);
                let ok = comum::liquido_gpu::desenhar(&d, &g, comum::liquido_gpu::Fundo::Textura { tex: &tela, desvio: (50.0 - o.x as f32, 800.0 - o.y as f32) }, 0);
                d.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
                d.Flush(None, None)?;
                let t: ID2D1Bitmap1 = d.GetTarget()?.cast()?;
                let tx: ID3D11Texture2D = t.GetSurface()?.cast()?;
                let mut dd = D3D11_TEXTURE2D_DESC::default();
                tx.GetDesc(&mut dd);
                // a primeira linha opaca na coluna 200 da superfície
                let ctx = d3d.GetImmediateContext()?;
                let sdsc = D3D11_TEXTURE2D_DESC { Width: 1, Height: dd.Height, MipLevels: 1, ArraySize: 1, Format: dd.Format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0 };
                let mut st = None;
                d3d.CreateTexture2D(&sdsc, None, Some(&mut st))?;
                let st = st.unwrap();
                ctx.CopySubresourceRegion(&st, 0, 0, 0, 0, &tx, 0, Some(&D3D11_BOX { left: o.x as u32 + 200, top: 0, front: 0, right: o.x as u32 + 201, bottom: dd.Height, back: 1 }));
                let mut mp = D3D11_MAPPED_SUBRESOURCE::default();
                ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut mp))?;
                let col_todo: Vec<u8> = (0..dd.Height as usize).map(|y| *(mp.pData as *const u8).add(y * mp.RowPitch as usize + 3)).collect();
                ctx.Unmap(&st, 0);
                si.EndDraw()?;
                let no_atlas: Vec<usize> = col_todo.iter().enumerate().filter(|(_, a)| **a > 200).map(|(y, _)| y).collect();
                println!("   no atlas inteiro: linhas opacas {:?}..{:?}", no_atlas.first(), no_atlas.last());
                let col: Vec<u8> = col_todo[o.y as usize..(o.y + dh) as usize].to_vec();
                let topo = col.iter().position(|a| *a > 200);
                let fundo_ = col.iter().rposition(|a| *a > 200);
                println!("dock {vez}: desenhar={ok} atlas {}x{} desl {:?} vidro de {:?} a {:?}", dd.Width, dd.Height, (o.x, o.y), topo, fundo_);
                // a superfície pequena entre um quadro e outro
                let si2: ICompositionDrawingSurfaceInterop = sp.cast()?;
                let mut o2 = POINT::default();
                let d2: ID2D1DeviceContext = si2.BeginDraw(None, &mut o2)?;
                d2.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
                d2.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: o2.x as f32, M32: o2.y as f32 });
                let g2 = comum::liquido::Vidro::new(comum::rf(4.0, 4.0, 116.0, 36.0), comum::liquido::Corner::Radius(16.0), comum::liquido::Material::REGULAR);
                let _ = comum::liquido_gpu::desenhar(&d2, &g2, comum::liquido_gpu::Fundo::Textura { tex: &tela, desvio: (900.0 - o2.x as f32, 700.0 - o2.y as f32) }, 0);
                si2.EndDraw()?;
            }
        }
        let surf = gfx.CreateDrawingSurface2(SizeInt32 { Width: W as i32, Height: H as i32 }, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
        let si: ICompositionDrawingSurfaceInterop = surf.cast()?;
        let mut off = POINT::default();
        let dc: ID2D1DeviceContext = si.BeginDraw(None, &mut off)?;
        let mut dpi = (0.0f32, 0.0f32);
        dc.GetDpi(&mut dpi.0, &mut dpi.1);
        let mut m0 = Matrix3x2::default();
        dc.GetTransform(&mut m0);
        println!("superfície: deslocamento {:?}, dpi {:?}, transformação {:?}", (off.x, off.y), dpi, (m0.M11, m0.M31, m0.M32));
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        let (ox, oy) = (off.x as f32, off.y as f32);
        let (wx, wy) = (300.0f32, 200.0f32); // a janela na tela
        let px = 1.25f32;
        dc.SetTransform(&Matrix3x2 { M11: px, M12: 0.0, M21: 0.0, M22: px, M31: ox, M32: oy });
        // como a Central: vários blocos na mesma superfície, cada um com a chave da medida, dois quadros seguidos
        let r = comum::rf(8.0, 8.0, W as f32 / px - 8.0, H as f32 / px - 8.0);
        let v = comum::liquido::Vidro::new(r, comum::liquido::Corner::Radius(26.0), comum::liquido::Material::THICK);
        let mut feito = true;
        // a interface do Shell: outro dispositivo do D2D (outra fábrica) no mesmo D3D, desenhando o vidro por cima do
        // que já está no alvo (Fundo::Alvo) entre um quadro e outro, como a Central e o Dock fazem
        let fac2: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let ui_dc = fac2.CreateDevice(&dx)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let ui_bmp = ui_dc.CreateBitmap(D2D_SIZE_U { width: 200, height: 120 }, None, 0, &bp)?;
        let intercalar = std::env::args().any(|a| a == "--ui");
        if std::env::args().any(|a| a == "--estado") {
            // o que o Mission Control (palco_gpu) e o gênio deixam no contexto imediato: mistura pré-multiplicada,
            // rasterizador próprio, a entrada e os buffers deles
            let ctx = d3d.GetImmediateContext()?;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC { BlendEnable: TRUE, SrcBlend: D3D11_BLEND_ONE, DestBlend: D3D11_BLEND_INV_SRC_ALPHA, BlendOp: D3D11_BLEND_OP_ADD, SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8 };
            let mut bs = None;
            d3d.CreateBlendState(&bd, Some(&mut bs))?;
            let mut rs = None;
            d3d.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: if std::env::args().any(|a| a == "--recorte") { D3D11_CULL_BACK } else { D3D11_CULL_NONE }, ScissorEnable: std::env::args().any(|a| a == "--recorte").into(), MultisampleEnable: TRUE, ..Default::default() }, Some(&mut rs))?;
            if !std::env::args().any(|a| a == "--sem-mistura") {
                ctx.OMSetBlendState(bs.as_ref(), Some(&[0.0; 4]), 0xFFFF_FFFF);
            }
            ctx.RSSetState(rs.as_ref());
            ctx.RSSetScissorRects(Some(&[RECT { left: 0, top: 0, right: 4, bottom: 4 }]));
            ctx.IASetPrimitiveTopology(comum::windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            println!("estado sujo no contexto imediato (mistura, recorte de 4 px, triângulos em faixa)");
        }
        for quadro in 0..12 {
            std::thread::sleep(std::time::Duration::from_millis(16));
            if intercalar {
                ui_dc.SetTarget(&ui_bmp);
                ui_dc.BeginDraw();
                ui_dc.Clear(Some(&D2D1_COLOR_F { r: 0.5, g: 0.2, b: 0.2, a: 1.0 }));
                let l = comum::liquido::Vidro::new(comum::rf(10.0, 10.0, 90.0, 50.0), comum::liquido::Corner::Radius(20.0), comum::liquido::Material::REGULAR);
                let okui = comum::liquido_gpu::desenhar(&ui_dc, &l, comum::liquido_gpu::Fundo::Alvo, 0);
                let _ = comum::liquido_gpu::desfocar(&ui_dc, comum::rf(100.0, 10.0, 190.0, 100.0), 12.0, 8.0, 0.5);
                let fim = ui_dc.EndDraw(None, None);
                ui_dc.SetTarget(None);
                if quadro == 0 {
                    println!("interface: desenhar = {okui}, EndDraw = {fim:?}");
                }
            }
            for i in 0..6u64 {
                let (cx, cy) = ((i % 2) as f32 * 130.0 + 12.0, (i / 2) as f32 * 100.0 + 12.0);
                let escuro = std::env::args().nth(2).and_then(|x| x.parse::<f32>().ok()).unwrap_or(0.0);
                let t = comum::liquido::Vidro::new(comum::rf(cx, cy, cx + 118.0, cy + 86.0), comum::liquido::Corner::Radius(18.0), if i == 0 { comum::liquido::Material::THICK } else { comum::liquido::Material::REGULAR }).darkness(escuro);
                let ok = comum::liquido_gpu::desenhar(&dc, &t, comum::liquido_gpu::Fundo::Textura { tex: &tela, desvio: (wx - ox, wy - oy) }, 0x5100 + i);
                if !ok {
                    println!("quadro {quadro} bloco {i}: falhou ({})", comum::liquido_gpu::erro());
                }
                feito &= ok;
            }
        }
        let _ = &v;
        println!("desenhar = {feito}, erro = {:?}, medida 0 = {:?}", comum::liquido_gpu::erro(), comum::liquido_gpu::medida(0x5100));
        dc.SetTransform(&m0);
        // lê a superfície antes do EndDraw (o atlas é do mesmo dispositivo)
        let alvo: ID2D1Bitmap1 = dc.GetTarget()?.cast()?;
        dc.Flush(None, None)?;
        let at: ID3D11Texture2D = alvo.GetSurface()?.cast()?;
        let pxs = ler(&d3d, &at, off.x as u32, off.y as u32)?;
        si.EndDraw()?;
        resumo("composição", &pxs);
        salvar_bmp(&saida, &pxs, W, H);

        // o mesmo num bitmap comum (sem a composição)
        let bmp = dc.CreateBitmap(D2D_SIZE_U { width: W, height: H }, None, 0, &bp)?;
        util.SetTarget(&bmp);
        util.BeginDraw();
        util.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        util.SetTransform(&Matrix3x2 { M11: px, M12: 0.0, M21: 0.0, M22: px, M31: 0.0, M32: 0.0 });
        let feito2 = comum::liquido_gpu::desenhar(&util, &v, comum::liquido_gpu::Fundo::Textura { tex: &tela, desvio: (wx, wy) }, 0);
        util.EndDraw(None, None)?;
        util.SetTarget(None);
        let t2: ID3D11Texture2D = bmp.GetSurface()?.cast()?;
        let p2 = ler(&d3d, &t2, 0, 0)?;
        println!("bitmap comum: desenhar = {feito2}");
        resumo("bitmap comum", &p2);
        salvar_bmp(&saida.replace(".bmp", "-comum.bmp"), &p2, W, H);
    }
    Ok(())
}
