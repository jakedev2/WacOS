//! Porte de src\comum\semaforo.h: o tema (Golden Gate/"Aqua", Liquid Glass, Leopard, destaque grafite) e o
//! desenho dos três botões da janela (gel do Leopard, imagem do macOS 27, degradê do Sequoia).

use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::SystemInformation::GetTickCount;

use crate::{col, ell, linear, radial, rf, Cor, Global, Ponto};

static MAC27_2X: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mac27_2x.bin"));
static MAC27_1X: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/mac27_1x.bin"));

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fill,
    Ring,
    Glyph,
}

#[derive(Default, Clone, Copy)]
pub struct Estado {
    pub grafite: bool,
    pub aqua: bool,
    pub liquid: bool,
    pub leopard: bool,
}

struct Cache {
    st: Estado,
    ultimo_check: u32,
    escrita: Option<std::time::SystemTime>,
}
static C: Global<Cache> = Global::new(Cache { st: Estado { grafite: false, aqua: false, liquid: false, leopard: false }, ultimo_check: 0, escrita: None });

fn reler(c: &mut Cache) {
    let Some(p) = crate::ajustes::caminho_padrao() else { return };
    let Ok(meta) = std::fs::metadata(&p) else { return };
    let mt = meta.modified().ok();
    if mt.is_some() && mt == c.escrita {
        return;
    }
    c.escrita = mt;
    let Ok(m) = crate::ajustes::ler(&p) else { return };
    let v = |k: &str| m.get(k).map(String::as_str).unwrap_or("");
    let liquid = v("liquid_glass").starts_with('1');
    let golden = v("golden_gate").starts_with('1');
    let leo = v("leopard").starts_with('1');
    c.st = Estado { grafite: v("destaque").starts_with("grafite"), aqua: liquid && golden, liquid, leopard: leo && !liquid };
}

static FORCADO: Global<Option<Estado>> = Global::new(None);
/// SEMAFORO_SEM_ESPERA do C++ (a DLL das janelas, que roda na thread da janela dos outros programas): o tema vem de
/// fora (uma thread dela relê o arquivo) e ler() nunca espera o disco. Bits: 1 ligado, 2 grafite, 4 aqua, 8 liquid,
/// 16 leopard.
static EXTERNO: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub fn definir_externo(e: Estado) {
    let b = 1 | (e.grafite as u8) << 1 | (e.aqua as u8) << 2 | (e.liquid as u8) << 3 | (e.leopard as u8) << 4;
    EXTERNO.store(b, std::sync::atomic::Ordering::SeqCst);
}
/// lê o ajustes.txt agora (quem chama está fora da interface: a thread da DLL)
pub fn ler_do_arquivo() -> Estado {
    let mut c = Cache { st: Estado::default(), ultimo_check: 0, escrita: None };
    reler(&mut c);
    c.st
}
/// Modo foto (--foto --tema=...): o tema fica fixo na memória, sem olhar o ajustes.txt da pessoa
pub fn forcar(e: Estado) {
    *FORCADO.get() = Some(e);
}
/// Ler(force): relê no máximo a cada 500 ms (ou já, com force)
pub fn ler(force: bool) -> Estado {
    if let Some(e) = *FORCADO.get() {
        return e;
    }
    let b = EXTERNO.load(std::sync::atomic::Ordering::SeqCst);
    if b & 1 != 0 {
        return Estado { grafite: b & 2 != 0, aqua: b & 4 != 0, liquid: b & 8 != 0, leopard: b & 16 != 0 };
    }
    let c = C.get();
    let agora = unsafe { GetTickCount() };
    if c.ultimo_check != 0 && agora.wrapping_sub(c.ultimo_check) < 500 && !force {
        return c.st;
    }
    c.ultimo_check = agora | 1;
    reler(c);
    c.st
}
pub fn grafite() -> bool {
    ler(false).grafite
}
pub fn aqua() -> bool {
    ler(false).aqua
}
pub fn liquid() -> bool {
    ler(false).liquid
}
pub fn leopard() -> bool {
    ler(false).leopard
}

/// semaforos_direita=1 no ajustes.txt do Shell: os três botões da janela no canto DIREITO da barra, na ordem do
/// Windows (minimizar, ampliar, fechar), com o fechar na ponta. Vale nos apps do próprio WacOS (que desenham a barra)
/// e na barra da WacOSWindow.dll. Lido do arquivo no máximo a cada 500 ms: o desenho chama isto a cada quadro.
static DIR: Global<(u32, bool)> = Global::new((0, false));
pub fn direita() -> bool {
    let c = DIR.get();
    let agora = unsafe { GetTickCount() };
    if c.0 != 0 && agora.wrapping_sub(c.0) < 500 {
        return c.1;
    }
    let v = crate::ajustes::caminho_padrao()
        .and_then(|p| crate::ajustes::ler(&p).ok())
        .and_then(|m| m.get("semaforos_direita").map(|s| s.starts_with('1')))
        .unwrap_or(false);
    *c = (agora | 1, v);
    v
}
/// centro (pt) do botão k (0 vermelho/fechar, 1 amarelo/minimizar, 2 verde/ampliar) numa barra de `largura` pt: na
/// posição do projeto, x0 + k * passo; com semaforos_direita=1, espelhado da borda direita (o fechar na ponta, o verde
/// um passo para dentro, o amarelo dois). O desenho e o clique dos apps usam esta conta.
pub fn luz_x(k: i32, largura: f32, x0: f32, passo: f32) -> f32 {
    if !direita() {
        return x0 + k as f32 * passo;
    }
    let s = [0.0, 2.0, 1.0][k.clamp(0, 2) as usize];
    largura - x0 - s * passo
}
/// espaço (pt) que a barra precisa deixar livre no canto dos botões: do centro do botão da ponta até o outro, mais o
/// raio. Com semaforos_direita=1 o conteúdo da barra ancorado à direita recua isto.
pub fn faixa_botoes(x0: f32, passo: f32, raio: f32) -> f32 {
    x0 + 2.0 * passo + raio
}
/// largura (pt) que a barra do app deixa à esquerda para os três botões: 79, a faixa deles. Com semaforos_direita=1
/// eles estão à direita e a faixa da esquerda não existe: o que a barra punha depois dela volta para a margem de sempre
/// e o espaço não fica aberto (a WacOSWindow.dll só cobre a faixa quando os botões estão à esquerda).
pub fn faixa_esq() -> f32 {
    if direita() {
        0.0
    } else {
        faixa_botoes(26.0, 23.0, 7.0)
    }
}

fn c255(r: i32, g: i32, b: i32, a: f32) -> Cor {
    col(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a)
}

pub unsafe fn draw_gel(rt: &ID2D1RenderTarget, k: i32, c: Ponto, r: f32, dark: f32) {
    const EDGE: [[i32; 3]; 4] = [[184, 43, 44], [207, 131, 59], [99, 153, 62], [190, 190, 190]];
    const CORE: [[i32; 3]; 4] = [[255, 128, 126], [255, 226, 130], [190, 232, 128], [222, 222, 222]];
    const RING: [[i32; 3]; 4] = [[140, 42, 44], [165, 83, 34], [53, 88, 35], [163, 163, 163]];
    let k = k.clamp(0, 3) as usize;
    let d = 1.0 - dark.clamp(0.0, 0.6);
    let m = |v: &[i32; 3], a: f32| c255((v[0] as f32 * d) as i32, (v[1] as f32 * d) as i32, (v[2] as f32 * d) as i32, a);
    let disc = ell(c, r, r);
    {
        let a = m(&CORE[k], 1.0);
        let b = m(&EDGE[k], 1.0);
        let meio = col((a.r + b.r) / 2.0, (a.g + b.g) / 2.0, (a.b + b.b) / 2.0, 1.0);
        if let Some(rb) = radial(rt, &[(0.0, a), (0.55, meio), (1.0, b)], Ponto { x: c.x, y: c.y + r * 0.55 }, Ponto { x: 0.0, y: 0.0 }, r * 1.05, r * 1.15) {
            rt.FillEllipse(&disc, &rb);
        }
    }
    if let Some(b) = crate::brush(rt, m(&RING[k], 0.95)) {
        rt.DrawEllipse(&ell(c, r - 0.35, r - 0.35), &b, 0.7, None);
    }
    {
        let hl = ell(Ponto { x: c.x, y: c.y - r * 0.50 }, r * 0.55, r * 0.36);
        if let Some(lb) = linear(rt, &[(0.0, col(1.0, 1.0, 1.0, 0.95 * d)), (1.0, col(1.0, 1.0, 1.0, 0.08))], Ponto { x: c.x, y: c.y - r * 0.88 }, Ponto { x: c.x, y: c.y + r * 0.02 }) {
            rt.FillEllipse(&hl, &lb);
        }
    }
    if let Some(lb) = linear(rt, &[(0.0, col(1.0, 1.0, 1.0, 0.0)), (1.0, col(1.0, 1.0, 1.0, 0.45))], Ponto { x: c.x, y: c.y + r * 0.3 }, Ponto { x: c.x, y: c.y + r }) {
        rt.DrawEllipse(&ell(c, r - 1.1, r - 1.1), &lb, 0.8, None);
    }
}

pub unsafe fn draw_mac27(rt: &ID2D1RenderTarget, k: usize, c: Ponto, r: f32, dark: f32) {
    let (mut dx, mut dy) = (96.0f32, 96.0f32);
    rt.GetDpi(&mut dx, &mut dy);
    let k1 = dx / 96.0;
    let size_px = 2.0 * r * 36.0 / 28.0 * k1;
    let one = size_px < 27.0;
    let n: u32 = if one { 18 } else { 36 };
    let tam = (n * n * 4) as usize;
    let dados = if one { &MAC27_1X[k * tam..(k + 1) * tam] } else { &MAC27_2X[k * tam..(k + 1) * tam] };
    let bp = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: dx,
        dpiY: dy,
    };
    let Ok(bmp) = rt.CreateBitmap(D2D_SIZE_U { width: n, height: n }, Some(dados.as_ptr() as *const _), n * 4, &bp) else { return };
    let h = r * 36.0 / 28.0;
    let mut dst = rf(c.x - h, c.y - h, c.x + h, c.y + h);
    if (size_px - n as f32).abs() < 0.6 {
        let x0 = ((c.x - h) * k1).round() / k1;
        let y0 = ((c.y - h) * k1).round() / k1;
        dst = rf(x0, y0, x0 + n as f32 / k1, y0 + n as f32 / k1);
    }
    rt.DrawBitmap(&bmp, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    if dark > 0.01 {
        if let Some(b) = crate::brush(rt, col(0.0, 0.0, 0.0, dark)) {
            rt.FillEllipse(&ell(c, r, r), &b);
        }
    }
}

/// O brilho do botão (Golden Gate / Leopard) sobre o círculo já pintado com `fill`
pub unsafe fn gloss(rt: &ID2D1RenderTarget, c: Ponto, r: f32, fill: &ID2D1SolidColorBrush) {
    if !(aqua() || leopard()) {
        return;
    }
    let base = fill.GetColor();
    let solid = base.a >= 0.9;
    let mx = base.r.max(base.g.max(base.b));
    let tipo = || -> i32 {
        let (nr, ng, nb) = (base.r / mx, base.g / mx, base.b / mx);
        if nr > 0.9 && ng < 0.5 {
            0
        } else if nr > 0.9 && ng >= 0.5 && nb < 0.5 {
            1
        } else if ng > 0.9 && nr < 0.45 {
            2
        } else {
            -1
        }
    };
    const REF: [f32; 3] = [1.0, 0.996, 0.784];
    if leopard() {
        if solid && mx > 0.5 {
            let k = tipo();
            if k >= 0 {
                draw_gel(rt, k, c, r, (1.0 - mx / REF[k as usize]).clamp(0.0, 0.6));
                return;
            }
        }
        draw_gel(rt, 3, c, r, 0.0);
        return;
    }
    if solid && mx > 0.5 {
        let k = tipo();
        if k >= 0 {
            draw_mac27(rt, k as usize, c, r, (1.0 - mx / REF[k as usize]).clamp(0.0, 0.6));
            return;
        }
    }
    let dark_ui = if solid { (0.2126 * base.r + 0.7152 * base.g + 0.0722 * base.b) < 0.5 } else { base.r > 0.5 };
    draw_mac27(rt, if dark_ui { 4 } else { 3 }, c, r, 0.0);
}

/// Pick(normal, kind): as cores do botão (grafite troca tudo por cinza; Aqua/Leopard não têm aro)
pub fn pick(normal: [Cor; 3], k: Kind) -> [Cor; 3] {
    let zero = col(0.0, 0.0, 0.0, 0.0);
    if k == Kind::Ring && (aqua() || leopard()) {
        return [zero; 3];
    }
    if !grafite() {
        return normal;
    }
    match k {
        Kind::Fill => [col(0.58, 0.58, 0.59, 1.0); 3],
        Kind::Ring => [col(0.47, 0.47, 0.48, 1.0); 3],
        Kind::Glyph => [col(0.20, 0.20, 0.21, 1.0); 3],
    }
}

/// issue #523: a cor das luzes com a janela inativa, uma só para o sistema todo. Medido no macOS (Finder e Ajustes do
/// Sistema, as duas janelas inativas): branco a ~15 % por cima do material no escuro; no claro, preto a ~12 %
/// (o cinza 0,84 sobre o fundo claro). Antes cada app tinha a sua (Ajustes 18 %, Finder cinza 0,24, Safari RGB 86).
pub fn apagada(dark: bool) -> Cor {
    if dark {
        col(1.0, 1.0, 1.0, 0.15)
    } else {
        col(0.0, 0.0, 0.0, 0.12)
    }
}
pub fn close() -> Cor {
    pick([col(1.0, 0.373, 0.341, 1.0), col(0.0, 0.0, 0.0, 0.0), col(0.0, 0.0, 0.0, 0.0)], Kind::Fill)[0]
}

