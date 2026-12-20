//! Anotar e assinar PDF (o visualizador do motor só mostra e preenche formulários): um visualizador próprio.
//!
//! - as páginas são desenhadas pelo Windows (Windows.Data.Pdf) numa thread, a 1400 px de largura, e chegam aos poucos;
//! - as anotações ficam em pontos do PDF (1/72"): caneta, marca-texto, texto e a assinatura (desenhada num quadro ou
//!   digitada, em letra cursiva), posta com um clique na página;
//! - Salvar grava um PDF novo com as anotações dentro do conteúdo das páginas (lopdf): traços, texto em Helvetica e a
//!   assinatura digitada em Times Itálico (as fontes padrão do PDF, sem embutir nada), o marca-texto com transparência;
//! - abre pelo Arquivo (um PDF do computador) ou pela página aberta, se ela for um PDF (o motor baixa o arquivo pela
//!   própria sessão, com os cookies dela).
//! A barra de ferramentas é uma cápsula de vidro do rust-glass; o quadro da assinatura sai dela (Surgir).

use comum::app2d::*;
use comum::windows::Win32::Foundation::HWND;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::texto::t;
use crate::ui::hit;
use crate::{a, web, Acao, Vista};

#[derive(Clone, Debug)]
enum Anot {
    /// traço em pontos do PDF (origem no alto à esquerda da página), cor, largura, marca-texto
    Traco { pag: usize, pts: Vec<(f32, f32)>, cor: [f32; 3], larg: f32, marca: bool },
    /// texto (x, y = canto de cima), tamanho; `cursiva` = a assinatura digitada
    Texto { pag: usize, x: f32, y: f32, texto: String, tam: f32, cor: [f32; 3], cursiva: bool },
}
#[derive(Clone, Debug, Default)]
enum Assinatura {
    #[default]
    Nenhuma,
    /// traços num quadro 0..1 × 0..1 (largura 3 × altura)
    Desenhada(Vec<Vec<(f32, f32)>>),
    Digitada(String),
}
#[derive(Default)]
struct Pagina {
    /// tamanho em pontos do PDF
    w: f32,
    h: f32,
    img: Option<Vec<u8>>,
}
#[derive(Default)]
struct Pdf {
    caminho: String,
    nome: String,
    geracao: u32,
    total: usize,
    paginas: Vec<Pagina>,
    anots: Vec<Anot>,
    /// 0 nada (rolar), 1 caneta, 2 marca-texto, 3 texto, 4 assinatura
    ferramenta: u8,
    cor: [f32; 3],
    /// o traço sendo desenhado
    traco: Option<Anot>,
    assinatura: Assinatura,
    /// o quadro da assinatura aberto e os traços dele
    quadro: bool,
    quadro_tracos: Vec<Vec<(f32, f32)>>,
    quadro_desenhando: bool,
    /// onde cada página está na tela (para o mouse)
    telas: Vec<(usize, RectF, f32)>,
    quadro_ret: RectF,
    mudou: bool,
}
static PDF: Global<Option<Pdf>> = Global::new(None);
static GERACAO: Global<u32> = Global::new(0);
const CORES: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [0.04, 0.36, 0.86], [0.85, 0.12, 0.12], [0.1, 0.6, 0.25]];

pub fn aberto() -> bool {
    PDF.get().is_some() && a().vista == Vista::Pdf
}

// ------------------------------------------------------------------ abrir
/// Arquivo > Abrir PDF para Assinar ou Anotar…
pub fn escolher() {
    if let Some(f) = pick_file(false, &[("PDF", "*.pdf")], Some("pdf"), None) {
        abrir(&f);
    }
}
/// Visualizar > Anotar Este PDF: a página aberta (um PDF), pelo arquivo ou baixada pela sessão da aba
pub fn da_pagina() {
    let tb = a().cur();
    if tb.inicio {
        return;
    }
    let url = tb.url.clone();
    if let Some(p) = url.strip_prefix("file:///") {
        let p = p.replace('/', "\\");
        let p = decodificar(&p);
        if p.to_lowercase().ends_with(".pdf") {
            abrir(&p);
            return;
        }
    }
    let Some(wv) = tb.wv.clone() else { return };
    let js = "(async()=>{if(document.contentType!=='application/pdf'&&!/\\.pdf($|[?#])/i.test(location.href))return '';const r=await fetch(location.href,{credentials:'include'});const b=await r.blob();return await new Promise(ok=>{const f=new FileReader();f.onload=()=>ok(f.result);f.readAsDataURL(b)})})()";
    let pedido = serde_json::json!({ "expression": js, "awaitPromise": true, "returnByValue": true }).to_string();
    let nome = url.rsplit('/').next().unwrap_or("documento.pdf").split(['?', '#']).next().unwrap_or("documento.pdf").to_string();
    web::cdp_resposta(&wv, "Runtime.evaluate", &pedido, move |r| {
        let v: serde_json::Value = serde_json::from_str(&r).unwrap_or_default();
        let dados = v.pointer("/result/value").and_then(|x| x.as_str()).and_then(|d| d.split_once(";base64,")).and_then(|(_, b)| crate::webapp::base64(b));
        let Some(dados) = dados.filter(|d| d.starts_with(b"%PDF")) else {
            message_box(&t("This page isn't a PDF."), "Safari", MB_OK | MB_ICONINFORMATION);
            return;
        };
        let nome = if nome.to_lowercase().ends_with(".pdf") { nome } else { format!("{nome}.pdf") };
        let f = std::env::temp_dir().join(format!("safari-{}", decodificar(&nome)));
        if std::fs::write(&f, dados).is_ok() {
            abrir(&f.to_string_lossy());
        }
    });
}
fn decodificar(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}
pub fn abrir(caminho: &str) {
    let g = GERACAO.get();
    *g += 1;
    let geracao = *g;
    let nome = std::path::Path::new(caminho).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    *PDF.get() = Some(Pdf { caminho: caminho.to_string(), nome, geracao, cor: CORES[1], ..Default::default() });
    a().vista = Vista::Pdf;
    a().rolagem = 0.0;
    crate::posicionar();
    crate::invalidar();
    let caminho = caminho.to_string();
    let h = a().hwnd.0 as isize;
    std::thread::spawn(move || {
        let r = renderizar(&caminho, geracao, HWND(h as *mut _));
        if let Err(e) = r {
            web::postar_em(HWND(h as *mut _), web::Ev::PdfErro(geracao, e));
        }
    });
}
/// desenha as páginas (Windows.Data.Pdf) e manda uma a uma
fn renderizar(caminho: &str, geracao: u32, h: HWND) -> std::result::Result<(), String> {
    use comum::windows::core::{Interface, HSTRING};
    use comum::windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
    use comum::windows::Storage::Streams::{DataReader, IRandomAccessStream, InMemoryRandomAccessStream};
    use comum::windows::Storage::StorageFile;
    unsafe {
        let _ = comum::windows::Win32::System::Com::CoInitializeEx(None, comum::windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    let erro = |e: comum::windows::core::Error| format!("{} ({:08X})", t("The PDF couldn't be opened."), e.code().0 as u32);
    let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(caminho)).and_then(|op| op.get()).map_err(erro)?;
    let doc = PdfDocument::LoadFromFileAsync(&f).and_then(|op| op.get()).map_err(erro)?;
    let n = doc.PageCount().map_err(erro)? as usize;
    web::postar_em(h, web::Ev::PdfPagina(geracao, n, 0.0, 0.0, Vec::new(), true));
    for i in 0..n.min(400) {
        let Ok(p) = doc.GetPage(i as u32) else { continue };
        let tam = p.Size().unwrap_or_default();
        let opts = PdfPageRenderOptions::new().map_err(erro)?;
        let _ = opts.SetDestinationWidth(1400);
        let st = InMemoryRandomAccessStream::new().map_err(erro)?;
        let s2: IRandomAccessStream = st.cast().map_err(erro)?;
        if p.RenderWithOptionsToStreamAsync(&s2, &opts).and_then(|op| op.get()).is_err() {
            continue;
        }
        let tam_bytes = st.Size().unwrap_or(0) as u32;
        let leitor = DataReader::CreateDataReader(&st.GetInputStreamAt(0).map_err(erro)?).map_err(erro)?;
        let _ = leitor.LoadAsync(tam_bytes).and_then(|op| op.get());
        let mut img = vec![0u8; tam_bytes as usize];
        let _ = leitor.ReadBytes(&mut img);
        // o tamanho em DIPs (1/96") vira pontos do PDF (1/72")
        web::postar_em(h, web::Ev::PdfPagina(geracao, i, tam.Width * 0.75, tam.Height * 0.75, img, false));
        let _ = p.Close();
    }
    Ok(())
}
/// uma página desenhada chegou (ou o total, `so_total`)
pub fn chegou(geracao: u32, i: usize, w: f32, h: f32, img: Vec<u8>, so_total: bool) {
    let Some(p) = PDF.get().as_mut().filter(|p| p.geracao == geracao) else { return };
    if so_total {
        p.total = i;
        p.paginas.resize_with(i.min(400), Pagina::default);
    } else if let Some(pg) = p.paginas.get_mut(i) {
        *pg = Pagina { w, h, img: Some(img) };
    }
    crate::invalidar();
}
pub fn erro(geracao: u32, e: &str) {
    if PDF.get().as_ref().is_some_and(|p| p.geracao == geracao) {
        fechar_ja();
        message_box(e, "Safari", MB_OK | MB_ICONWARNING);
    }
}
/// sair do PDF (pergunta se há anotações não salvas)
pub fn fechar() {
    if PDF.get().as_ref().is_some_and(|p| p.mudou) && message_box(&t("Close without saving the annotations?"), "Safari", MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
        return;
    }
    fechar_ja();
}
fn fechar_ja() {
    *PDF.get() = None;
    a().vista = Vista::Pagina;
    a().rolagem = 0.0;
    crate::posicionar();
    crate::invalidar();
}

// ------------------------------------------------------------------ desenhar
const BMP_BASE: u32 = 0xE000_0000;
/// a área da página do Safari vira o PDF: as páginas numa coluna, a barra de ferramentas de vidro em cima
pub fn desenhar(area: RectF) {
    let Some(p) = PDF.get().as_mut() else { return };
    let e = crate::escuro();
    fill(area, if e { rgb(40, 40, 42, 1.0) } else { rgb(228, 228, 232, 1.0) }, 0.0);
    let larg = (area.right - area.left - 80.0).clamp(200.0, 900.0);
    let x0 = (area.left + area.right) / 2.0 - larg / 2.0;
    let mut y = area.top + 64.0 - a().rolagem;
    p.telas.clear();
    push_clip(rf(area.left, area.top + 52.0, area.right, area.bottom));
    for (i, pg) in p.paginas.iter().enumerate() {
        let (w, h) = if pg.w > 0.0 { (pg.w, pg.h) } else { (612.0, 792.0) };
        let k = larg / w;
        let r = rf(x0, y, x0 + larg, y + h * k);
        if r.bottom > area.top && r.top < area.bottom {
            fill(rf(r.left + 1.0, r.top + 2.0, r.right + 1.0, r.bottom + 3.0), col(0.0, 0.0, 0.0, 0.18), 2.0);
            fill(r, rgb(255, 255, 255, 1.0), 0.0);
            if let Some(b) = pg.img.as_ref().and_then(|img| crate::ui::bitmap_pdf((BMP_BASE + p.geracao.wrapping_mul(1000) + i as u32, 9), img)) {
                crate::ui::desenhar_bitmap(&b, r);
            } else {
                text(&t("Loading…"), tf_("corpoC"), r, rgb(120, 120, 125, 1.0));
            }
            // as anotações desta página
            for an in p.anots.iter().chain(p.traco.iter()) {
                desenhar_anot(an, i, r, k);
            }
        }
        p.telas.push((i, r, k));
        y = r.bottom + 18.0;
    }
    pop_clip();
    a().rolagem_total = (y + a().rolagem - area.top - (area.bottom - area.top) + 40.0).max(0.0);
    barra(area, e);
    if p.quadro {
        quadro_assinatura(area, e);
    }
}
fn tf_(n: &str) -> &'static comum::windows::Win32::Graphics::DirectWrite::IDWriteTextFormat {
    crate::tf(n)
}
fn desenhar_anot(an: &Anot, i: usize, r: RectF, k: f32) {
    match an {
        Anot::Traco { pag, pts, cor, larg, marca } if *pag == i && pts.len() > 1 => {
            let c = if *marca { col(1.0, 0.85, 0.1, 0.38) } else { col(cor[0], cor[1], cor[2], 1.0) };
            let ps: Vec<Ponto> = pts.iter().map(|(x, y)| pt(r.left + x * k, r.top + y * k)).collect();
            polyline(&ps, c, larg * k, false);
        }
        Anot::Texto { pag, x, y, texto, tam, cor, cursiva } if *pag == i => {
            let f = if *cursiva { tf_("assinatura") } else { tf_("corpo") };
            // o texto no tamanho da página: escala pelo k (o formato é de 13 pt / 26 pt)
            let base = if *cursiva { 26.0 } else { 13.0 };
            let s = tam * k / base;
            unsafe {
                let mut old = comum::windows::Foundation::Numerics::Matrix3x2::identity();
                rt().GetTransform(&mut old);
                let (ox, oy) = (r.left + x * k, r.top + y * k);
                let m = comum::windows::Foundation::Numerics::Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: ox, M32: oy };
                rt().SetTransform(&m);
                let wl = text_w(f, texto) + 8.0;
                text(texto, f, rf(0.0, 0.0, wl, base * 1.6), col(cor[0], cor[1], cor[2], 1.0));
                rt().SetTransform(&old);
            }
        }
        _ => {}
    }
}
/// a cápsula de ferramentas: caneta, marca-texto, texto, assinatura, cores, desfazer, salvar, fechar
fn barra(area: RectF, e: bool) {
    let Some(p) = PDF.get().as_ref() else { return };
    let botoes: [(&str, u8); 9] = [("\u{E76D}", 1), ("\u{E7E6}", 2), ("\u{E8D2}", 3), ("\u{EE56}", 4), ("", 40), ("\u{E7A7}", 10), ("\u{E74E}", 11), ("\u{E711}", 12), ("", 0)];
    let n = botoes.iter().filter(|b| !b.0.is_empty()).count() as f32;
    let w = n * 40.0 + 4.0 * 26.0 + 40.0;
    let cx = (area.left + area.right) / 2.0;
    let cap = rf(cx - w / 2.0, area.top + 10.0, cx + w / 2.0, area.top + 46.0);
    if !crate::liq::capsula(cap, e) {
        fill(cap, if e { rgb(58, 58, 62, 0.96) } else { rgb(252, 252, 253, 0.96) }, 18.0);
        stroke_rect(cap, col(0.0, 0.0, 0.0, 0.12), 18.0, 0.5);
    }
    hit(cap, Acao::Nada);
    let tc = if e { rgb(236, 236, 238, 1.0) } else { rgb(40, 40, 42, 1.0) };
    let mut x = cap.left + 8.0;
    for (g, id) in botoes {
        if id == 40 {
            // as cores da caneta e do texto
            for (k, c) in CORES.iter().enumerate() {
                let b = rf(x, cap.top + 8.0, x + 20.0, cap.top + 28.0);
                let sel = p.cor == *c;
                if sel {
                    stroke_rect(inflate(b, 2.0), crate::ui::azul(), 12.0, 1.5);
                }
                fill(b, col(c[0], c[1], c[2], 1.0), 10.0);
                hit(b, Acao::Pdf(30 + k as u8));
                x += 26.0;
            }
            x += 6.0;
            continue;
        }
        if g.is_empty() {
            continue;
        }
        let b = rf(x, cap.top + 2.0, x + 36.0, cap.bottom - 2.0);
        if p.ferramenta == id && id <= 4 {
            fill(inflate(b, -2.0), col(crate::ui::azul().r, crate::ui::azul().g, crate::ui::azul().b, 0.22), 14.0);
        } else if crate::ui::quente_pub(&b) {
            fill(inflate(b, -2.0), if e { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) }, 14.0);
        }
        text(g, tf_("i14"), b, tc);
        hit(b, Acao::Pdf(id));
        x += 40.0;
    }
    // o nome do arquivo à esquerda
    text(&p.nome, tf_("corpo"), rf(area.left + 16.0, cap.top, cap.left - 12.0, cap.bottom), if e { rgb(180, 180, 185, 1.0) } else { rgb(90, 90, 95, 1.0) });
}
/// o quadro da assinatura: desenhar com o mouse (ou digitar), Limpar, Usar
fn quadro_assinatura(area: RectF, e: bool) {
    let Some(p) = PDF.get().as_mut() else { return };
    let (w, h) = (480.0, 250.0);
    let cx = (area.left + area.right) / 2.0;
    let cheio = rf(cx - w / 2.0, area.top + 60.0, cx + w / 2.0, area.top + 60.0 + h);
    let origem = rf(cx - 20.0, area.top + 10.0, cx + 20.0, area.top + 46.0);
    hit(rf(0.0, 0.0, 10000.0, 10000.0), Acao::Pdf(23));
    hit(cheio, Acao::Nada);
    let fundo = if e { rgb(44, 44, 46, 0.98) } else { rgb(250, 250, 252, 0.98) };
    let (forma, raio, mostrar) = match crate::liq::surgir("assinatura", true, origem, cheio) {
        Some(q) => {
            if !crate::liq::corpo_popup(&q, e) {
                fill(q.shape, fundo, q.raio);
            }
            (q.shape, q.raio, q.show)
        }
        None => {
            fill(cheio, fundo, 16.0);
            (cheio, 16.0, 1.0)
        }
    };
    stroke_rect(inflate(forma, -0.5), col(0.0, 0.0, 0.0, 0.12), raio - 0.5, 1.0);
    push_clip(forma);
    crate::liq::camada_inicio(mostrar);
    let tc = if e { rgb(236, 236, 238, 1.0) } else { rgb(29, 29, 31, 1.0) };
    text(&t("Sign with the mouse or trackpad"), tf_("corpoB"), rf(cheio.left + 16.0, cheio.top + 12.0, cheio.right - 16.0, cheio.top + 34.0), tc);
    // o quadro branco (3:1) com a linha da assinatura
    let q = rf(cheio.left + 20.0, cheio.top + 44.0, cheio.right - 20.0, cheio.top + 44.0 + (cheio.right - cheio.left - 40.0) / 3.0);
    fill(q, rgb(255, 255, 255, 1.0), 10.0);
    stroke_rect(q, col(0.0, 0.0, 0.0, 0.15), 10.0, 1.0);
    fill(rf(q.left + 20.0, q.bottom - 28.0, q.right - 20.0, q.bottom - 27.0), col(0.0, 0.0, 0.0, 0.25), 0.0);
    p.quadro_ret = q;
    let (qw, qh) = (q.right - q.left, q.bottom - q.top);
    for tr in &p.quadro_tracos {
        let ps: Vec<Ponto> = tr.iter().map(|(x, y)| pt(q.left + x * qw, q.top + y * qh)).collect();
        if ps.len() > 1 {
            polyline(&ps, col(p.cor[0], p.cor[1], p.cor[2], 1.0), 2.4, false);
        }
    }
    if let Assinatura::Digitada(s) = &p.assinatura {
        if p.quadro_tracos.is_empty() {
            text(s, tf_("assinatura"), q, col(p.cor[0], p.cor[1], p.cor[2], 1.0));
        }
    }
    // Limpar, Digitar, Usar
    let mut x = cheio.right - 16.0;
    for (rot, id, principal) in [(t("Use Signature"), 22u8, true), (t("Type Instead"), 21, false), (t("Clear"), 20, false)] {
        let tw = text_w(tf_("corpoC"), &rot) + 28.0;
        let b = rf(x - tw, cheio.bottom - 42.0, x, cheio.bottom - 14.0);
        let rb = (b.bottom - b.top) / 2.0;
        if principal {
            fill(b, crate::ui::azul(), rb);
            text(&rot, tf_("corpoC"), b, rgb(255, 255, 255, 1.0));
        } else {
            if !crate::liq::botao(b, rb, e) {
                fill(b, if e { rgb(70, 70, 74, 1.0) } else { rgb(236, 236, 240, 1.0) }, rb);
            }
            text(&rot, tf_("corpoC"), b, tc);
        }
        hit(b, Acao::Pdf(id));
        x = b.left - 8.0;
    }
    crate::liq::camada_fim(mostrar);
    pop_clip();
}

// ------------------------------------------------------------------ mouse e botões
/// a página sob o ponto: (página, x, y em pontos do PDF)
fn no_pdf(p: &Pdf, x: f32, y: f32) -> Option<(usize, f32, f32)> {
    p.telas.iter().find(|(_, r, _)| in_rect(r, x, y)).map(|(i, r, k)| (*i, (x - r.left) / k, (y - r.top) / k))
}
/// botão do mouse desceu: true = o PDF usou (começa um traço, põe a assinatura, abre o campo de texto)
pub fn baixo(x: f32, y: f32) -> bool {
    if !aberto() {
        return false;
    }
    // os botões (a barra, o quadro) ficam com o clique de sempre
    if a().hits.iter().any(|(r, ac)| in_rect(r, x, y) && !matches!(ac, Acao::Nada | Acao::Pdf(23))) {
        return false;
    }
    let Some(p) = PDF.get().as_mut() else { return false };
    if p.quadro {
        let q = p.quadro_ret;
        if in_rect(&q, x, y) {
            p.quadro_tracos.push(vec![((x - q.left) / (q.right - q.left), (y - q.top) / (q.bottom - q.top))]);
            p.quadro_desenhando = true;
            return true;
        }
        return false;
    }
    let Some((pag, px, py)) = no_pdf(p, x, y) else { return false };
    match p.ferramenta {
        1 | 2 => {
            let marca = p.ferramenta == 2;
            p.traco = Some(Anot::Traco { pag, pts: vec![(px, py)], cor: p.cor, larg: if marca { 12.0 } else { 1.8 }, marca });
            true
        }
        3 => {
            // o campo de texto no lugar do clique
            let (k, cor) = (p.telas.iter().find(|x| x.0 == pag).map(|x| x.2).unwrap_or(1.0), p.cor);
            field_open(rf(x, y - 2.0, x + 260.0, y + 13.0 * k * 1.6), "", 13.0 * k, false, move |texto, tecla| {
                if tecla == 0x0D && !texto.trim().is_empty() {
                    if let Some(p) = PDF.get().as_mut() {
                        p.anots.push(Anot::Texto { pag, x: px, y: py, texto, tam: 13.0, cor, cursiva: false });
                        p.mudou = true;
                    }
                    crate::invalidar();
                }
            });
            true
        }
        4 => {
            // a assinatura escolhida, num quadro de 180 × 60 pt a partir do clique
            let (lw, lh) = (180.0, 60.0);
            match p.assinatura.clone() {
                Assinatura::Desenhada(tracos) => {
                    for tr in tracos {
                        let pts: Vec<(f32, f32)> = tr.iter().map(|(u, v)| (px + u * lw, py + v * lh)).collect();
                        p.anots.push(Anot::Traco { pag, pts, cor: p.cor, larg: 1.6, marca: false });
                    }
                }
                Assinatura::Digitada(s) => p.anots.push(Anot::Texto { pag, x: px, y: py, texto: s, tam: 26.0, cor: p.cor, cursiva: true }),
                Assinatura::Nenhuma => {
                    p.quadro = true;
                    crate::invalidar();
                    return true;
                }
            }
            p.mudou = true;
            crate::invalidar();
            true
        }
        _ => false,
    }
}
pub fn mover(x: f32, y: f32) {
    let Some(p) = PDF.get().as_mut() else { return };
    if p.quadro_desenhando {
        let q = p.quadro_ret;
        if let Some(tr) = p.quadro_tracos.last_mut() {
            tr.push((((x - q.left) / (q.right - q.left)).clamp(0.0, 1.0), ((y - q.top) / (q.bottom - q.top)).clamp(0.0, 1.0)));
        }
        crate::invalidar();
        return;
    }
    let Some(Anot::Traco { pag, pts, .. }) = p.traco.as_mut() else { return };
    let pag = *pag;
    if let Some((_, r, k)) = p.telas.iter().find(|x| x.0 == pag) {
        pts.push((((x - r.left) / k).clamp(0.0, (r.right - r.left) / k), ((y - r.top) / k).clamp(0.0, (r.bottom - r.top) / k)));
    }
    crate::invalidar();
}
pub fn cima() {
    let Some(p) = PDF.get().as_mut() else { return };
    p.quadro_desenhando = false;
    if let Some(tr) = p.traco.take() {
        if matches!(&tr, Anot::Traco { pts, .. } if pts.len() > 1) {
            p.anots.push(tr);
            p.mudou = true;
        }
    }
    crate::invalidar();
}
/// os botões do PDF (Acao::Pdf)
pub fn botao(id: u8, r: RectF) {
    let Some(p) = PDF.get().as_mut() else { return };
    match id {
        1..=4 => {
            p.ferramenta = if p.ferramenta == id { 0 } else { id };
            if id == 4 && p.ferramenta == 4 && matches!(p.assinatura, Assinatura::Nenhuma) {
                p.quadro = true;
            }
        }
        10 => {
            p.anots.pop();
        }
        11 => salvar(),
        12 => {
            fechar();
            return;
        }
        20 => {
            p.quadro_tracos.clear();
            p.assinatura = Assinatura::Nenhuma;
        }
        21 => {
            // digitar o nome: vira a assinatura em letra cursiva
            let q = p.quadro_ret;
            field_open(rf(q.left + 20.0, q.top + 20.0, q.right - 20.0, q.top + 56.0), "", 22.0, false, |texto, tecla| {
                if tecla == 0x0D && !texto.trim().is_empty() {
                    if let Some(p) = PDF.get().as_mut() {
                        p.quadro_tracos.clear();
                        p.assinatura = Assinatura::Digitada(texto.trim().to_string());
                    }
                    crate::invalidar();
                }
            });
            let _ = r;
        }
        22 => {
            if !p.quadro_tracos.is_empty() {
                p.assinatura = Assinatura::Desenhada(p.quadro_tracos.clone());
            }
            if !matches!(p.assinatura, Assinatura::Nenhuma) {
                p.quadro = false;
                p.ferramenta = 4;
                crate::liq::esquecer("assinatura");
            }
        }
        23 => {
            p.quadro = false;
            crate::liq::esquecer("assinatura");
            if matches!(p.assinatura, Assinatura::Nenhuma) {
                p.ferramenta = 0;
            }
        }
        30..=33 => p.cor = CORES[(id - 30) as usize],
        _ => {}
    }
    crate::invalidar();
}

// ------------------------------------------------------------------ salvar (lopdf)
fn salvar() {
    let Some(p) = PDF.get().as_ref() else { return };
    if p.anots.is_empty() {
        return;
    }
    let base = p.nome.trim_end_matches(".pdf").trim_end_matches(".PDF").to_string();
    let Some(destino) = pick_file(true, &[("PDF", "*.pdf")], Some("pdf"), Some(&format!("{base} ({}).pdf", t("signed")))) else { return };
    match gravar(&p.caminho, &destino, &p.anots) {
        Ok(()) => {
            if let Some(p) = PDF.get().as_mut() {
                p.mudou = false;
            }
            // abre o arquivo salvo numa aba (o visualizador do motor mostra as anotações dentro do PDF)
            crate::nova_aba(Some(&format!("file:///{}", destino.replace('\\', "/"))), false);
            message_box(&t("The PDF was saved with your annotations."), "Safari", MB_OK | MB_ICONINFORMATION);
        }
        Err(e) => {
            message_box(&format!("{}\n\n{e}", t("The PDF couldn't be saved.")), "Safari", MB_OK | MB_ICONWARNING);
        }
    }
}
/// texto para o PDF (fontes padrão, WinAnsi): o que não cabe vira "?"
fn literal(s: &str) -> Vec<u8> {
    let mut o = vec![b'('];
    for c in s.chars() {
        let b = match c as u32 {
            0x20..=0x7E | 0xA0..=0xFF => c as u32 as u8,
            0x2019 => 0x92,
            0x201C => 0x93,
            0x201D => 0x94,
            0x2013 => 0x96,
            0x2014 => 0x97,
            0x20AC => 0x80,
            _ => b'?',
        };
        if matches!(b, b'(' | b')' | b'\\') {
            o.push(b'\\');
        }
        o.push(b);
    }
    o.push(b')');
    o
}
fn gravar(origem: &str, destino: &str, anots: &[Anot]) -> std::result::Result<(), String> {
    use lopdf::{dictionary, Dictionary, Document, Object};
    let mut doc = Document::load(origem).map_err(|e| e.to_string())?;
    if doc.is_encrypted() {
        return Err(t("This PDF is protected and can't be changed."));
    }
    let fonte = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
    let cursiva = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Times-Italic", "Encoding" => "WinAnsiEncoding" });
    let gs = doc.add_object(dictionary! { "Type" => "ExtGState", "CA" => 0.38, "ca" => 0.38 });
    let paginas = doc.get_pages();
    for (num, id) in paginas {
        let i = (num - 1) as usize;
        let minhas: Vec<&Anot> = anots.iter().filter(|an| matches!(an, Anot::Traco { pag, .. } | Anot::Texto { pag, .. } if *pag == i)).collect();
        if minhas.is_empty() {
            continue;
        }
        // a caixa da página (a área que o Windows desenhou): CropBox, senão MediaBox, herdadas dos pais
        let caixa = herdado(&doc, id, b"CropBox").or_else(|| herdado(&doc, id, b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let (llx, lly, alt) = (caixa[0].min(caixa[2]), caixa[1].min(caixa[3]), (caixa[3] - caixa[1]).abs());
        let px = |x: f32| llx + x;
        let py = |y: f32| lly + alt - y;
        let mut ops = String::from("\nq\n");
        for an in minhas {
            match an {
                Anot::Traco { pts, cor, larg, marca, .. } => {
                    ops.push_str("q\n");
                    if *marca {
                        ops.push_str("/GSsf gs 1 0.85 0.1 RG\n");
                    } else {
                        ops.push_str(&format!("{:.3} {:.3} {:.3} RG\n", cor[0], cor[1], cor[2]));
                    }
                    ops.push_str(&format!("{:.2} w 1 J 1 j\n", larg));
                    for (k, (x, y)) in pts.iter().enumerate() {
                        ops.push_str(&format!("{:.2} {:.2} {}\n", px(*x), py(*y), if k == 0 { "m" } else { "l" }));
                    }
                    ops.push_str("S\nQ\n");
                }
                Anot::Texto { x, y, texto, tam, cor, cursiva: c, .. } => {
                    let f = if *c { "/FsfI" } else { "/Fsf" };
                    ops.push_str(&format!("BT {f} {tam:.1} Tf {:.3} {:.3} {:.3} rg {:.2} {:.2} Td ", cor[0], cor[1], cor[2], px(*x), py(*y + tam * 0.95)));
                    ops.push_str(&String::from_utf8_lossy(&literal(texto)).replace('\u{FFFD}', "?"));
                    // o literal pode ter bytes 0x80-0xFF: vai pelos bytes, não pelo texto
                    ops.push_str(" Tj ET\n");
                }
            }
        }
        ops.push_str("Q\n");
        // os bytes do conteúdo: o literal do texto em WinAnsi (não em UTF-8)
        let mut bytes_ops = Vec::new();
        for an_txt in ops.split_inclusive('\n') {
            bytes_ops.extend_from_slice(an_txt.as_bytes());
        }
        let mut corrigido = Vec::new();
        {
            // troca cada literal escrito em texto pelo literal em bytes WinAnsi
            let minhas_txt: Vec<&Anot> = anots.iter().filter(|an| matches!(an, Anot::Texto { pag, .. } if *pag == i)).collect();
            let mut resto = &bytes_ops[..];
            for an in minhas_txt {
                if let Anot::Texto { texto, .. } = an {
                    let lit_txt = String::from_utf8_lossy(&literal(texto)).replace('\u{FFFD}', "?").into_bytes();
                    if let Some(pos) = resto.windows(lit_txt.len().max(1)).position(|w| w == lit_txt.as_slice()) {
                        corrigido.extend_from_slice(&resto[..pos]);
                        corrigido.extend_from_slice(&literal(texto));
                        resto = &resto[pos + lit_txt.len()..];
                    }
                }
            }
            corrigido.extend_from_slice(resto);
        }
        let antigo = doc.get_page_content(id).map_err(|e| e.to_string())?;
        let mut novo = b"q\n".to_vec();
        novo.extend_from_slice(&antigo);
        novo.extend_from_slice(b"\nQ");
        novo.extend_from_slice(&corrigido);
        // os recursos da página (fontes e o estado de transparência), copiados para ela mesma
        let mut res: Dictionary = {
            let (direto, ids) = doc.get_page_resources(id).map_err(|e| e.to_string())?;
            direto.cloned().or_else(|| ids.first().and_then(|r| doc.get_dictionary(*r).ok().cloned())).unwrap_or_default()
        };
        let sub = |chave: &[u8]| -> Dictionary {
            match res.get(chave) {
                Ok(Object::Dictionary(d)) => d.clone(),
                Ok(Object::Reference(r)) => doc.get_dictionary(*r).cloned().unwrap_or_default(),
                _ => Dictionary::new(),
            }
        };
        let mut fontes = sub(b"Font");
        let mut estados = sub(b"ExtGState");
        fontes.set("Fsf", Object::Reference(fonte));
        fontes.set("FsfI", Object::Reference(cursiva));
        estados.set("GSsf", Object::Reference(gs));
        res.set("Font", Object::Dictionary(fontes));
        res.set("ExtGState", Object::Dictionary(estados));
        doc.change_page_content(id, novo).map_err(|e| e.to_string())?;
        doc.get_dictionary_mut(id).map_err(|e| e.to_string())?.set("Resources", Object::Dictionary(res));
    }
    doc.save(destino).map_err(|e| e.to_string())?;
    Ok(())
}
/// uma caixa da página (CropBox/MediaBox), procurando nos pais (Parent) quando a página não tem
fn herdado(doc: &lopdf::Document, mut id: lopdf::ObjectId, chave: &[u8]) -> Option<[f32; 4]> {
    for _ in 0..16 {
        let d = doc.get_dictionary(id).ok()?;
        if let Ok(o) = d.get(chave) {
            let o = match o {
                lopdf::Object::Reference(r) => doc.get_object(*r).ok()?,
                o => o,
            };
            let v = o.as_array().ok()?;
            let n: Vec<f32> = v.iter().filter_map(|x| x.as_float().ok().or_else(|| x.as_i64().ok().map(|i| i as f32))).collect();
            if n.len() == 4 {
                return Some([n[0], n[1], n[2], n[3]]);
            }
        }
        id = d.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

#[cfg(test)]
mod testes {
    #[test]
    fn salvar_anotacoes() {
        use lopdf::content::{Content, Operation};
        use lopdf::{dictionary, Document, Object, Stream};
        // um PDF de uma página (A4 em pontos) com um texto, como os de verdade
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Courier" });
        let resources_id = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font_id } });
        let content = Content { operations: vec![Operation::new("BT", vec![]), Operation::new("Tf", vec!["F1".into(), 24.into()]), Operation::new("Td", vec![100.into(), 600.into()]), Operation::new("Tj", vec![Object::string_literal("Contrato")]), Operation::new("ET", vec![])] };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages_id, "Contents" => content_id });
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page_id.into()], "Count" => 1, "Resources" => resources_id, "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()] }));
        let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog_id);
        let dir = std::env::temp_dir();
        let (origem, destino) = (dir.join("safari-teste-pdf.pdf"), dir.join("safari-teste-pdf-assinado.pdf"));
        doc.save(&origem).unwrap();
        let anots = vec![
            super::Anot::Traco { pag: 0, pts: vec![(10.0, 10.0), (50.0, 40.0)], cor: [0.0, 0.0, 0.0], larg: 1.8, marca: false },
            super::Anot::Texto { pag: 0, x: 100.0, y: 700.0, texto: "José da Silva".into(), tam: 26.0, cor: [0.0, 0.0, 0.5], cursiva: true },
            super::Anot::Traco { pag: 0, pts: vec![(100.0, 240.0), (300.0, 240.0)], cor: [0.0; 3], larg: 12.0, marca: true },
        ];
        super::gravar(&origem.to_string_lossy(), &destino.to_string_lossy(), &anots).unwrap();
        let lido = Document::load(&destino).unwrap();
        let pid = *lido.get_pages().get(&1).unwrap();
        let c = lido.get_page_content(pid).unwrap();
        let s = String::from_utf8_lossy(&c);
        // o conteúdo antigo continua, e o novo traz o traço (y invertido: 842 - 10 = 832), a assinatura e o marca-texto
        assert!(s.contains("Contrato"));
        assert!(s.contains("10.00 832.00 m"));
        assert!(s.contains("/FsfI 26.0 Tf"));
        assert!(c.windows(5).any(|w| w == b"Jos\xE9 d".get(..5).unwrap_or(b"") || w == &[b'J', b'o', b's', 0xE9, b' ']));
        assert!(s.contains("/GSsf gs"));
        let (res, _) = lido.get_page_resources(pid).unwrap();
        let res = res.unwrap();
        assert!(res.get(b"Font").unwrap().as_dict().unwrap().has(b"F1"));
        assert!(res.get(b"Font").unwrap().as_dict().unwrap().has(b"FsfI"));
        // o Windows abre e desenha o PDF salvo (o visualizador usa o mesmo caminho)
        assert!(super::renderizar(&destino.to_string_lossy(), 1, comum::windows::Win32::Foundation::HWND::default()).is_ok());
        let _ = std::fs::remove_file(origem);
        let _ = std::fs::remove_file(destino);
    }
    #[test]
    fn literal() {
        assert_eq!(super::literal("a(b)\\é"), b"(a\\(b\\)\\\\\xE9)".to_vec());
        assert_eq!(super::literal("日"), b"(?)".to_vec());
    }
}
