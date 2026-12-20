//! App Store: a App Store do macOS (Descobrir, Arcade, Criar, Trabalhar, Jogar, Desenvolver, Categorias,
//! Atualizações, conta, página do app com capturas, notas e "Obter"/"Abrir"/barra de progresso) com o catálogo da
//! Microsoft Store por trás. A Store em si é empacotada e isolada (não dá para redesenhar por dentro): este app é
//! nosso, desenhado com Direct2D, e só o catálogo é dela (loja.rs). Instalar/atualizar/desinstalar vai pelo winget
//! (winget.rs); app pago ou que pede conta abre na Store original (ms-windows-store://pdp/?productid=). Sem login.
//!
//! Três visuais, pelo tema do ajustes.txt: Sequoia (barra lateral inteira, faixa de título do Mac por cima), Tahoe
//! (barra lateral flutuante de vidro, botões em cápsula) e Golden Gate (barra de ferramentas unificada do macOS 27).
//!
//! Teste: --foto x.png [--foto-espera ms] [--estilo sequoia|tahoe|golden] [--tema claro|escuro]
//!        [--tela aba:N | produto:ID | busca:texto | categoria:N | conta]
#![windows_subsystem = "windows"]

mod loja;
mod winget;

use std::collections::{HashMap, HashSet};

use comum::app2d::{self, *};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use loja::{Pedido, Produto, CATEGORIAS};
use winget::Acao;

const CLASSE: &str = "AppStoreJanela";
/// a página de um produto pedida por outra instância (ms-windows-store:... ou --tela)
const COPIA_TELA: usize = 0x4150_5354;

// ---- abas da barra lateral (o símbolo do Segoe Fluent Icons; o SF Symbol quando existe em icones\simbolos)
const ABAS: [(&str, &str, &str); 8] = [
    ("Descobrir", "\u{E734}", ""),
    ("Arcade", "\u{E7FC}", "gamecontroller.fill"),
    ("Criar", "\u{E790}", ""),
    ("Trabalhar", "\u{E724}", ""),
    ("Jogar", "\u{E768}", ""),
    ("Desenvolver", "\u{E943}", ""),
    ("Categorias", "\u{F0E2}", "square.grid.2x2"),
    ("Atualizações", "\u{E896}", "arrow.down.circle.fill"),
];

/// uma prateleira: título, lista do catálogo, tipo, categoria
struct Prat {
    titulo: &'static str,
    lista: &'static str,
    midia: &'static str,
    cat: &'static str,
}
const fn p(titulo: &'static str, lista: &'static str, midia: &'static str, cat: &'static str) -> Prat {
    Prat { titulo, lista, midia, cat }
}
fn prateleiras(aba: usize) -> Vec<Prat> {
    match aba {
        0 => vec![p("Apps em alta", "toptrending", "Apps", ""), p("Apps grátis essenciais", "TopFree", "Apps", ""), p("Mais bem avaliados", "BestRated", "Apps", ""), p("Apps pagos populares", "TopPaid", "Apps", ""), p("Jogos em alta", "toptrending", "Games", "")],
        1 => vec![p("Jogos em alta", "toptrending", "Games", ""), p("Mais bem avaliados", "BestRated", "Games", ""), p("Jogos grátis", "TopFree", "Games", "")],
        2 => vec![p("Design gráfico", "TopFree", "Apps", "Multimedia design"), p("Foto e vídeo", "TopFree", "Apps", "Photo & video"), p("Música", "TopFree", "Apps", "Music"), p("Para profissionais", "TopPaid", "Apps", "Multimedia design")],
        3 => vec![p("Produtividade", "TopFree", "Apps", "Productivity"), p("Negócios", "TopFree", "Apps", "Business"), p("Utilitários", "TopFree", "Apps", "Utilities & tools"), p("Apps pagos para trabalhar", "TopPaid", "Apps", "Productivity")],
        4 => vec![p("Jogos grátis", "TopFree", "Games", ""), p("Jogos pagos populares", "TopPaid", "Games", ""), p("Mais bem avaliados", "BestRated", "Games", "")],
        5 => vec![p("Ferramentas de desenvolvedor", "TopFree", "Apps", "Developer tools"), p("Mais bem avaliadas", "BestRated", "Apps", "Developer tools"), p("Pagas", "TopPaid", "Apps", "Developer tools")],
        _ => Vec::new(),
    }
}
fn prat_categoria(i: usize) -> Vec<Prat> {
    let c = CATEGORIAS[i.min(CATEGORIAS.len() - 1)].0;
    vec![p("Grátis em destaque", "TopFree", "Apps", c), p("Mais bem avaliados", "BestRated", "Apps", c), p("Pagos populares", "TopPaid", "Apps", c)]
}
fn chave(pr: &Prat) -> String {
    format!("{}|{}|{}", pr.lista, pr.midia, pr.cat)
}

#[derive(Clone, PartialEq, Debug)]
enum Tela {
    Aba(usize),
    Categoria(usize),
    Lista(String, String),
    Busca(String),
    Produto(String),
    Conta,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum K {
    Aba,
    Busca,
    Voltar,
    Produto,
    Botao,
    VerTudo,
    Categoria,
    CapEsq,
    CapDir,
    Mais,
    Link,
    AtualizarTudo,
    AtualizarUm,
    Conta,
    Store,
    Menu,
    Recarregar,
}
#[derive(Clone)]
struct Hit {
    k: K,
    arg: String,
    r: RectF,
}

struct Img {
    px: Option<(u32, u32, Vec<u8>)>,
    bmp: Option<ID2D1Bitmap>,
    /// cantos opacos: a imagem já é o ícone inteiro (sem a placa por baixo)
    cheia: bool,
}

#[derive(Default)]
struct App {
    tela: Option<Tela>,
    voltar: Vec<(Tela, f32)>,
    listas: HashMap<String, Vec<Produto>>,
    pedidas: HashSet<String>,
    falhas: HashSet<String>,
    produtos: HashMap<String, Produto>,
    imgs: HashMap<String, Img>,
    rt_atual: usize,
    instalados: HashSet<String>,
    pfns: HashSet<String>,
    programas: HashSet<String>,
    nomes_inst: Vec<(String, String)>,
    atualizacoes: Vec<winget::Atualizacao>,
    estado_ok: bool,
    estado_lendo: bool,
    ops: HashMap<String, (f32, String)>,
    feitas: HashSet<String>,
    busca: String,
    scroll: f32,
    max_scroll: f32,
    hits: Vec<Hit>,
    hover: Option<(K, String)>,
    cap_ini: usize,
    desc_aberta: bool,
    tf: HashMap<&'static str, IDWriteTextFormat>,
    sb: f32,
    tick: u32,
    /// o último desenho mostrou "Carregando…" (o modo foto espera a resposta)
    carregando: bool,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
fn tf(n: &str) -> &'static IDWriteTextFormat {
    &a().tf[n]
}
fn hit(k: K, arg: &str, r: RectF) {
    a().hits.push(Hit { k, arg: arg.to_string(), r });
}
fn tela() -> Tela {
    a().tela.clone().unwrap_or(Tela::Aba(0))
}
fn quente(k: K, arg: &str) -> bool {
    a().hover.as_ref().map(|(hk, ha)| *hk == k && ha == arg).unwrap_or(false)
}

// ---- tema
#[derive(Clone, Copy, PartialEq)]
enum Visual {
    Sequoia,
    Tahoe,
    Golden,
}
fn visual() -> Visual {
    if bar() > 0.0 || semaforo::aqua() {
        Visual::Golden
    } else if semaforo::liquid() {
        Visual::Tahoe
    } else {
        Visual::Sequoia
    }
}
struct Cores {
    fundo: Cor,
    texto: Cor,
    cinza: Cor,
    linha: Cor,
    azul: Cor,
    botao: Cor,
    placa: Cor,
}
fn cores() -> Cores {
    let d = dark();
    Cores {
        fundo: if d { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) },
        texto: if d { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) },
        cinza: if d { rgb(152, 152, 157, 1.0) } else { rgb(134, 134, 139, 1.0) },
        linha: if d { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.09) },
        azul: if semaforo::grafite() { if d { rgb(152, 152, 157, 1.0) } else { rgb(99, 99, 102, 1.0) } } else if d { rgb(10, 132, 255, 1.0) } else { rgb(0, 113, 227, 1.0) },
        botao: if d { rgb(255, 255, 255, 0.12) } else { rgb(0, 0, 0, 0.06) },
        placa: if d { rgb(58, 58, 60, 1.0) } else { rgb(242, 242, 247, 1.0) },
    }
}

// ---- dados
fn pedir_lista(pr: &Prat, n: u32) {
    let k = chave(pr);
    if a().pedidas.insert(k.clone()) {
        loja::pedir(Pedido::Lista(k, pr.lista, pr.midia, pr.cat.to_string(), n));
    }
}
fn pedir_produto(id: &str) {
    let k = format!("produto:{id}");
    if a().pedidas.insert(k) {
        loja::pedir(Pedido::Produto(id.to_string()));
    }
}
fn produto(id: &str) -> Option<Produto> {
    if let Some(p) = a().produtos.get(id) {
        return Some(p.clone());
    }
    for l in a().listas.values() {
        if let Some(p) = l.iter().find(|p| p.id == id) {
            return Some(p.clone());
        }
    }
    None
}
fn guarda_produto(p: &Produto) {
    let e = a().produtos.entry(p.id.clone()).or_insert_with(|| p.clone());
    if p.detalhado || !e.detalhado {
        *e = p.clone();
    }
}

/// o bitmap (pede ao catálogo na primeira vez; os bitmaps são do render target atual)
fn img(url: &str, lado: u32) -> Option<(ID2D1Bitmap, bool)> {
    if url.is_empty() {
        return None;
    }
    let k = format!("{url}#{lado}");
    let ap = a();
    match ap.imgs.get_mut(&k) {
        None => {
            ap.imgs.insert(k, Img { px: None, bmp: None, cheia: false });
            loja::pedir(Pedido::Imagem(url.to_string(), lado));
            None
        }
        Some(im) => {
            if im.bmp.is_none() {
                if let Some((w, h, px)) = &im.px {
                    im.bmp = unsafe { bitmap_bgra(app2d::rt(), *w, *h, px) };
                    if im.bmp.is_some() {
                        im.px = None;
                    }
                }
            }
            im.bmp.clone().map(|b| (b, im.cheia))
        }
    }
}
fn cantos_opacos(w: u32, h: u32, px: &[u8]) -> bool {
    if w < 8 || h < 8 {
        return true;
    }
    let al = |x: u32, y: u32| px[((y * w + x) * 4 + 3) as usize];
    let (m, n) = (w / 16, h / 16);
    al(m, n) > 200 && al(w - 1 - m, n) > 200 && al(m, h - 1 - n) > 200 && al(w - 1 - m, h - 1 - n) > 200
}

// ---- desenho: peças
fn draw_bitmap_round(b: &ID2D1Bitmap, r: RectF, rad: f32, cobrir: bool) {
    unsafe {
        let sz = b.GetSize();
        if sz.width <= 0.0 || sz.height <= 0.0 {
            return;
        }
        let (dw, dh) = (r.right - r.left, r.bottom - r.top);
        let k = if cobrir { (dw / sz.width).max(dh / sz.height) } else { (dw / sz.width).min(dh / sz.height) };
        let (ox, oy) = (r.left + (dw - sz.width * k) / 2.0, r.top + (dh - sz.height * k) / 2.0);
        let bp = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR };
        let bpr = D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: comum::windows::Foundation::Numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: ox, M32: oy } };
        let Ok(br) = app2d::rt().CreateBitmapBrush(b, Some(&bp), Some(&bpr)) else { return };
        let alvo = if cobrir { r } else { rf(ox.max(r.left), oy.max(r.top), (ox + sz.width * k).min(r.right), (oy + sz.height * k).min(r.bottom)) };
        if rad > 0.0 {
            app2d::rt().FillRoundedRectangle(&rr(alvo, rad, rad), &br);
        } else {
            app2d::rt().FillRectangle(&alvo, &br);
        }
    }
}
fn cor_hex(h: &str) -> Option<Cor> {
    let h = h.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(rgb((v >> 16 & 255) as i32, (v >> 8 & 255) as i32, (v & 255) as i32, 1.0))
}
/// o ícone do app no formato da Apple: placa arredondada; o logo da Store em cima (cheio quando já é quadrado)
fn icone(p: &Produto, r: RectF) {
    let c = cores();
    let lado = r.right - r.left;
    let rad = lado * 0.225;
    let px = if lado > 90.0 { 256 } else { 128 };
    let im = img(&p.icone, px);
    let fundo = cor_hex(&p.fundo_icone);
    match im {
        Some((b, true)) => draw_bitmap_round(&b, r, rad, true),
        Some((b, false)) => {
            fill(r, fundo.unwrap_or(if dark() { rgb(44, 44, 46, 1.0) } else { rgb(255, 255, 255, 1.0) }), rad);
            let ins = lado * 0.14;
            draw_bitmap_round(&b, rf(r.left + ins, r.top + ins, r.right - ins, r.bottom - ins), 0.0, false);
        }
        None => fill(r, fundo.unwrap_or(c.placa), rad),
    }
    stroke_rect(rf(r.left + 0.25, r.top + 0.25, r.right - 0.25, r.bottom - 0.25), if dark() { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.08) }, rad, 0.5);
}
fn simbolo(nome: &str, glifo: &str, r: RectF, cor: Cor, fmt_glifo: &str) {
    if !nome.is_empty() {
        unsafe {
            br().SetColor(&cor);
            let b: ID2D1Brush = br().cast().unwrap();
            if comum::simbolo::draw(app2d::rt(), nome, r, &b) {
                return;
            }
        }
    }
    text(glifo, tf(fmt_glifo), r, cor);
}
fn estrelas(x: f32, cy: f32, tam: f32, nota: f32, cor: Cor) {
    let f = if tam > 14.0 { "estrela_g" } else { "estrela" };
    for i in 0..5 {
        let r = rf(x + i as f32 * (tam + 1.0), cy - tam / 2.0 - 1.0, x + i as f32 * (tam + 1.0) + tam, cy + tam / 2.0 + 1.0);
        text("\u{E734}", tf(f), r, cor);
        let fr = (nota - i as f32).clamp(0.0, 1.0);
        if fr > 0.0 {
            push_clip(rf(r.left, r.top, r.left + (r.right - r.left) * fr, r.bottom));
            text("\u{E735}", tf(f), r, cor);
            pop_clip();
        }
    }
}
fn texto_alto(t: &str, f: &IDWriteTextFormat, larg: f32) -> f32 {
    unsafe {
        let v = w(t);
        let Ok(l) = dw().CreateTextLayout(&v, f, larg.max(1.0), 100000.0) else { return 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        if l.GetMetrics(&mut m).is_ok() {
            m.height
        } else {
            0.0
        }
    }
}

/// instalado: pelo id da Store no winget, pela família do pacote (o mesmo registro que a Store lê) ou, para os apps
/// Win32 da Store, pelo nome em Programas e Recursos
fn instalado(p: &Produto) -> bool {
    let ap = a();
    ap.instalados.contains(&p.id.to_uppercase())
        || p.pfn.iter().any(|f| ap.pfns.contains(&f.to_lowercase()))
        || (p.pfn.is_empty() && !p.titulo.is_empty() && ap.programas.contains(&p.titulo.to_lowercase()))
}
#[derive(PartialEq)]
enum EstadoBotao {
    Obter,
    Preco(String),
    Abrir,
    Atualizar,
    Fila,
    Progresso(f32),
}
fn estado_botao(p: &Produto) -> EstadoBotao {
    let id = p.id.to_uppercase();
    if let Some((f, _)) = a().ops.get(&id) {
        return EstadoBotao::Progresso(*f);
    }
    if winget::na_fila().iter().any(|i| i.eq_ignore_ascii_case(&id)) {
        return EstadoBotao::Fila;
    }
    if instalado(p) {
        if a().atualizacoes.iter().any(|u| u.id.eq_ignore_ascii_case(&id)) {
            return EstadoBotao::Atualizar;
        }
        return EstadoBotao::Abrir;
    }
    if p.preco > 0.0 {
        return EstadoBotao::Preco(p.preco_txt.clone());
    }
    EstadoBotao::Obter
}
/// arco de a0 a a1 (radianos, 0 = no alto, sentido do relógio), pontas redondas; volta inteira = círculo
fn arco(c: Ponto, r: f32, a0: f32, a1: f32, cor: Cor, larg: f32) {
    unsafe {
        br().SetColor(&cor);
        let tau = std::f32::consts::TAU;
        if a1 - a0 >= tau - 0.001 {
            app2d::rt().DrawEllipse(&ell(c, r, r), br(), larg, None);
            return;
        }
        let p = |a: f32| pt(c.x + r * a.sin(), c.y - r * a.cos());
        let Ok(g) = d2d().CreatePathGeometry() else { return };
        let Ok(s) = g.Open() else { return };
        s.BeginFigure(p(a0), comum::windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_HOLLOW);
        s.AddArc(&D2D1_ARC_SEGMENT {
            point: p(a1),
            size: comum::windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F { width: r, height: r },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if a1 - a0 > std::f32::consts::PI { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
        });
        s.EndFigure(comum::windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_OPEN);
        let _ = s.Close();
        let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, ..Default::default() };
        let ss = d2d().CreateStrokeStyle(&props, None).ok();
        app2d::rt().DrawGeometry(&g, br(), larg, ss.as_ref());
    }
}
/// o botão "Obter"/"Abrir"/preço; com operação em andamento vira o anel de progresso
fn botao_app(p: &Produto, r: RectF, grande: bool) {
    let c = cores();
    let v = visual();
    let e = estado_botao(p);
    let rad = (r.bottom - r.top) / 2.0;
    let hot = quente(K::Botao, &p.id);
    let rotulo = match &e {
        EstadoBotao::Obter => tr("Obter"),
        EstadoBotao::Preco(t) => t.clone(),
        EstadoBotao::Abrir => tr("Abrir"),
        EstadoBotao::Atualizar => tr_pick("Atualizar", "Update"),
        EstadoBotao::Fila => tr("Aguardando"),
        EstadoBotao::Progresso(_) => String::new(),
    };
    let f = if grande { "btng" } else { "btn" };
    if matches!(e, EstadoBotao::Progresso(_) | EstadoBotao::Fila) {
        // como na App Store do Mac: o botão some e no lugar fica um anel. Esperando (fila, preparando, removendo):
        // um arco curto girando. Baixando/instalando com número: trilho cinza, arco na cor de destaque enchendo no
        // sentido do relógio a partir do alto e o quadradinho de parar no meio
        let fr = if let EstadoBotao::Progresso(f) = e { f } else { -1.0 };
        let d = (r.bottom - r.top).min(if grande { 28.0 } else { 24.0 });
        let cx = (r.left + r.right) / 2.0;
        let cy = (r.top + r.bottom) / 2.0;
        let raio = d / 2.0 - 1.25;
        let trilho = if dark() { rgb(255, 255, 255, 0.16) } else { rgb(0, 0, 0, 0.12) };
        let tau = std::f32::consts::TAU;
        if fr >= 0.0 {
            arco(pt(cx, cy), raio, 0.0, tau, trilho, 2.5);
            if fr > 0.0 {
                arco(pt(cx, cy), raio, 0.0, tau * fr.min(1.0), c.azul, 2.5);
            }
            let q = d * 0.3;
            fill(rf(cx - q / 2.0, cy - q / 2.0, cx + q / 2.0, cy + q / 2.0), c.azul, 1.5);
        } else {
            let giro = (a().tick % 30) as f32 / 30.0 * tau;
            arco(pt(cx, cy), raio, giro, giro + tau * 0.28, c.cinza, 2.0);
        }
        hit(K::Botao, &p.id, rf(cx - d / 2.0, cy - d / 2.0, cx + d / 2.0, cy + d / 2.0));
        return;
    }
    let primario = grande && matches!(e, EstadoBotao::Obter | EstadoBotao::Preco(_) | EstadoBotao::Atualizar);
    match v {
        Visual::Golden | Visual::Tahoe if !primario => {
            // cápsula de vidro do macOS 26/27
            glass_button(r, dark(), hot);
        }
        _ => {
            // o fundo (e o realce ao passar o mouse) vêm do kit; o texto segue abaixo
            let papel = if primario { comum::kit::Papel::Principal } else { comum::kit::Papel::Cores { fundo: c.botao, texto: c.azul } };
            comum::kit::Botao::novo(r, "", papel).hover(hot).destaque(c.azul).raio(rad).tema(dark(), false).desenhar();
        }
    }
    let tc = if primario { rgb(255, 255, 255, 1.0) } else if e == EstadoBotao::Fila { c.cinza } else { c.azul };
    text(&rotulo, tf(f), r, tc);
    hit(K::Botao, &p.id, r);
}

/// uma linha da prateleira: ícone, nome, categoria, botão
fn linha_app(p: &Produto, r: RectF, sep: bool) {
    let c = cores();
    let ic = 64.0f32.min(r.bottom - r.top - 12.0);
    let cy = (r.top + r.bottom) / 2.0;
    let ir = rf(r.left, cy - ic / 2.0, r.left + ic, cy + ic / 2.0);
    icone(p, ir);
    let bw = 72.0;
    let br_ = rf(r.right - bw, cy - 12.0, r.right, cy + 12.0);
    let tx = ir.right + 12.0;
    let sub = if p.categoria.is_empty() { p.editora.clone() } else { p.categoria.clone() };
    text(&p.titulo, tf("nome"), rf(tx, cy - 20.0, br_.left - 10.0, cy - 2.0), c.texto);
    text(&sub, tf("sub"), rf(tx, cy - 2.0, br_.left - 10.0, cy + 15.0), c.cinza);
    if p.nota > 0.0 {
        estrelas(tx, cy + 22.0, 9.0, p.nota, c.cinza);
        text(&p.n_notas, tf("mini"), rf(tx + 52.0, cy + 15.0, br_.left - 10.0, cy + 29.0), c.cinza);
    }
    if sep {
        fill(rf(tx, r.bottom - 0.5, r.right, r.bottom), c.linha, 0.0);
    }
    hit(K::Produto, &p.id, rf(r.left, r.top, br_.left - 4.0, r.bottom));
    botao_app(p, br_, false);
    if p.iap && !instalado(p) {
        text(&tr("Compras no app"), tf("mini_c"), rf(br_.left - 20.0, br_.bottom + 1.0, br_.right + 20.0, br_.bottom + 13.0), c.cinza);
    }
}

/// os cartões grandes do alto (a captura de tela do app, o nome por cima)
fn destaques(itens: &[Produto], x: f32, y: f32, larg: f32, rotulo: &str) -> f32 {
    let c = cores();
    let com_foto: Vec<&Produto> = itens.iter().filter(|p| !p.capturas.is_empty()).take(2).collect();
    if com_foto.is_empty() {
        return y;
    }
    let n = if larg > 760.0 { com_foto.len() } else { 1 };
    let gap = 20.0;
    let cw = (larg - gap * (n as f32 - 1.0)) / n as f32;
    let ch = (cw * 0.5).clamp(200.0, 330.0);
    for (i, p) in com_foto.iter().take(n).enumerate() {
        let r = rf(x + i as f32 * (cw + gap), y + 22.0, x + i as f32 * (cw + gap) + cw, y + 22.0 + ch);
        text(&rotulo.to_uppercase(), tf("tag"), rf(r.left, y, r.right, y + 18.0), c.cinza);
        match img(&p.capturas[0], 900) {
            Some((b, _)) => draw_bitmap_round(&b, r, 12.0, true),
            None => fill(r, c.placa, 12.0),
        }
        // o degradê escuro embaixo para o texto
        unsafe {
            if let Some(g) = linear(app2d::rt(), &[(0.0, rgb(0, 0, 0, 0.0)), (1.0, rgb(0, 0, 0, 0.62))], pt(0.0, r.bottom - 110.0), pt(0.0, r.bottom)) {
                app2d::rt().FillRoundedRectangle(&rr(rf(r.left, r.bottom - 110.0, r.right, r.bottom), 12.0, 12.0), &g);
            }
        }
        let ir = rf(r.left + 18.0, r.bottom - 66.0, r.left + 66.0, r.bottom - 18.0);
        icone(p, ir);
        let br_ = rf(r.right - 18.0 - 72.0, r.bottom - 54.0, r.right - 18.0, r.bottom - 30.0);
        text(&p.titulo, tf("hero_t"), rf(ir.right + 12.0, ir.top + 2.0, br_.left - 10.0, ir.top + 26.0), rgb(255, 255, 255, 1.0));
        let sub = if p.categoria.is_empty() { p.editora.clone() } else { p.categoria.clone() };
        text(&sub, tf("hero_s"), rf(ir.right + 12.0, ir.top + 26.0, br_.left - 10.0, ir.bottom), rgb(255, 255, 255, 0.8));
        hit(K::Produto, &p.id, r);
        // o botão por cima (branco, como no Mac)
        let e = estado_botao(p);
        if matches!(e, EstadoBotao::Progresso(_) | EstadoBotao::Fila) {
            // o anel sobre a captura: num disco branco (o lugar do botão branco)
            circle(pt((br_.left + br_.right) / 2.0, (br_.top + br_.bottom) / 2.0), 16.0, rgb(255, 255, 255, 0.95), true, 1.0);
            botao_app(p, br_, false);
        } else {
            fill(br_, rgb(255, 255, 255, if quente(K::Botao, &p.id) { 0.85 } else { 0.95 }), 12.0);
            let t = match e {
                EstadoBotao::Abrir => tr("Abrir"),
                EstadoBotao::Atualizar => tr_pick("Atualizar", "Update"),
                EstadoBotao::Preco(t) => t,
                EstadoBotao::Fila => tr("Aguardando"),
                _ => tr("Obter"),
            };
            text(&t, tf("btn"), br_, c.azul);
            hit(K::Botao, &p.id, br_);
        }
    }
    y + 22.0 + ch + 34.0
}

/// título da seção e "Ver Tudo"
fn cabecalho(t: &str, x: f32, y: f32, larg: f32, ver_tudo: Option<(&str, &str)>) -> f32 {
    let c = cores();
    text(t, tf("sec"), rf(x, y, x + larg - 90.0, y + 28.0), c.texto);
    if let Some((k, titulo)) = ver_tudo {
        let r = rf(x + larg - 90.0, y + 4.0, x + larg, y + 26.0);
        let f = tf("link_r");
        text(&tr("Ver Tudo"), f, r, if quente(K::VerTudo, k) { rgb((c.azul.r * 200.0) as i32, (c.azul.g * 200.0) as i32, (c.azul.b * 200.0) as i32, 1.0) } else { c.azul });
        hit(K::VerTudo, &format!("{k}\u{1}{titulo}"), r);
    }
    y + 38.0
}
/// a grade de linhas (colunas conforme a largura); devolve o y de baixo
fn grade(itens: &[Produto], x: f32, y: f32, larg: f32, max_linhas: usize) -> f32 {
    let cols = ((larg + 24.0) / 330.0).floor().clamp(1.0, 4.0) as usize;
    let gap = 24.0;
    let cw = (larg - gap * (cols as f32 - 1.0)) / cols as f32;
    let rh = 88.0;
    let n = itens.len().min(cols * max_linhas);
    let linhas = n.div_ceil(cols);
    for (i, p) in itens.iter().take(n).enumerate() {
        let (col_, lin) = (i % cols, i / cols);
        let r = rf(x + col_ as f32 * (cw + gap), y + lin as f32 * rh, x + col_ as f32 * (cw + gap) + cw, y + (lin + 1) as f32 * rh);
        if r.bottom > -100.0 && r.top < 4000.0 {
            linha_app(p, r, lin + 1 < linhas);
        }
    }
    y + linhas as f32 * rh
}
fn carregando(x: f32, y: f32, larg: f32, k: &str) -> f32 {
    let c = cores();
    if !a().falhas.contains(k) {
        a().carregando = true;
    }
    let t = if a().falhas.contains(k) { tr("Não foi possível carregar. Verifique a conexão.") } else { tr("Carregando…") };
    text(&t, tf("sub_c"), rf(x, y, x + larg, y + 60.0), c.cinza);
    y + 60.0
}

// ---- telas
fn titulo_tela(t: &str, x: f32, y: f32, larg: f32) -> f32 {
    text(t, tf("titulo"), rf(x, y, x + larg, y + 40.0), cores().texto);
    y + 52.0
}
fn tela_prateleiras(titulo: &str, prats: &[Prat], x: f32, mut y: f32, larg: f32, hero: bool) -> f32 {
    y = titulo_tela(titulo, x, y, larg);
    for (i, pr) in prats.iter().enumerate() {
        pedir_lista(pr, 30);
        let k = chave(pr);
        let itens = a().listas.get(&k).cloned();
        if i == 0 && hero {
            if let Some(it) = &itens {
                y = destaques(it, x, y, larg, &tr(if titulo == tr("Descobrir") { "Em destaque" } else { pr.titulo }));
            }
        }
        y = cabecalho(&tr(pr.titulo), x, y, larg, Some((&k, &tr(pr.titulo))));
        y = match itens {
            Some(it) if it.is_empty() => {
                text(&tr("Nada por aqui."), tf("sub"), rf(x, y, x + larg, y + 30.0), cores().cinza);
                y + 30.0
            }
            Some(it) => grade(&it, x, y, larg, 3),
            None => carregando(x, y, larg, &k),
        };
        y += 34.0;
    }
    y
}
fn tela_lista(titulo: &str, k: &str, x: f32, mut y: f32, larg: f32) -> f32 {
    y = titulo_tela(titulo, x, y, larg);
    match a().listas.get(k).cloned() {
        Some(it) if it.is_empty() => {
            text(&tr("Nenhum resultado."), tf("sub"), rf(x, y, x + larg, y + 30.0), cores().cinza);
            y + 30.0
        }
        Some(it) => grade(&it, x, y, larg, 100),
        None => carregando(x, y, larg, k),
    }
}
fn tela_categorias(x: f32, mut y: f32, larg: f32) -> f32 {
    let c = cores();
    y = titulo_tela(&tr("Categorias"), x, y, larg);
    let cols = ((larg + 16.0) / 230.0).floor().clamp(2.0, 5.0) as usize;
    let gap = 16.0;
    let cw = (larg - gap * (cols as f32 - 1.0)) / cols as f32;
    let th = 64.0;
    const TONS: [(i32, i32, i32); 10] = [(0, 122, 255), (255, 149, 0), (88, 86, 214), (52, 199, 89), (255, 45, 85), (90, 200, 250), (175, 82, 222), (255, 59, 48), (48, 176, 199), (162, 132, 94)];
    for (i, (_, nome, glifo)) in CATEGORIAS.iter().enumerate() {
        let (cx, ly) = (i % cols, i / cols);
        let r = rf(x + cx as f32 * (cw + gap), y + ly as f32 * (th + gap), x + cx as f32 * (cw + gap) + cw, y + ly as f32 * (th + gap) + th);
        let k = i.to_string();
        fill(r, if quente(K::Categoria, &k) { c.botao } else { col(c.botao.r, c.botao.g, c.botao.b, c.botao.a * 0.6) }, 12.0);
        let t = TONS[i % TONS.len()];
        let ir = rf(r.left + 14.0, r.top + 14.0, r.left + 50.0, r.bottom - 14.0);
        unsafe {
            if let Some(g) = linear(app2d::rt(), &[(0.0, rgb((t.0 + 40).min(255), (t.1 + 40).min(255), (t.2 + 40).min(255), 1.0)), (1.0, rgb(t.0, t.1, t.2, 1.0))], pt(0.0, ir.top), pt(0.0, ir.bottom)) {
                app2d::rt().FillRoundedRectangle(&rr(ir, 9.0, 9.0), &g);
            }
        }
        text(glifo, tf("icon"), ir, rgb(255, 255, 255, 1.0));
        text(&tr(nome), tf("nome"), rf(ir.right + 12.0, r.top, r.right - 8.0, r.bottom), c.texto);
        hit(K::Categoria, &k, r);
    }
    y + CATEGORIAS.len().div_ceil(cols) as f32 * (th + gap)
}
fn tela_atualizacoes(x: f32, mut y: f32, larg: f32) -> f32 {
    let c = cores();
    y = titulo_tela(&tr("Atualizações"), x, y, larg);
    let rec = rf(x + larg - 34.0, y - 46.0, x + larg, y - 16.0);
    text("\u{E72C}", tf("icon"), rec, if quente(K::Recarregar, "") { c.texto } else { c.cinza });
    hit(K::Recarregar, "", rec);
    if !a().estado_ok {
        text(&tr("Procurando atualizações…"), tf("sub_c"), rf(x, y, x + larg, y + 60.0), c.cinza);
        return y + 60.0;
    }
    let ats = a().atualizacoes.clone();
    if ats.is_empty() {
        text(&tr("Todos os apps estão atualizados."), tf("sub_c"), rf(x, y + 30.0, x + larg, y + 90.0), c.cinza);
        return y + 100.0;
    }
    let algum_livre = ats.iter().any(|u| !a().ops.contains_key(&u.id.to_uppercase()));
    text(&cf!(tr("%d atualizações disponíveis"), ats.len() as i32), tf("sec"), rf(x, y, x + larg - 160.0, y + 28.0), c.texto);
    let bt = rf(x + larg - 140.0, y + 2.0, x + larg, y + 26.0);
    if algum_livre {
        if visual() == Visual::Sequoia {
            fill(bt, if quente(K::AtualizarTudo, "") { c.botao } else { col(c.botao.r, c.botao.g, c.botao.b, c.botao.a * 0.7) }, 12.0);
        } else {
            glass_button(bt, dark(), quente(K::AtualizarTudo, ""));
        }
        text(&tr("Atualizar Tudo"), tf("btn"), bt, c.azul);
        hit(K::AtualizarTudo, "", bt);
    }
    y += 40.0;
    for (i, u) in ats.iter().enumerate() {
        let r = rf(x, y, x + larg, y + 76.0);
        let cy = (r.top + r.bottom) / 2.0;
        let ir = rf(x, cy - 28.0, x + 56.0, cy + 28.0);
        // o ícone: o do catálogo para os apps da Store; a placa com a inicial para os outros
        let eh_store = u.fonte.eq_ignore_ascii_case("msstore") || u.id.len() == 12 && (u.id.starts_with("9") || u.id.starts_with("XP"));
        let pr = if eh_store { pedir_produto(&u.id); produto(&u.id) } else { None };
        match &pr {
            Some(p) => icone(p, ir),
            None if !u.icone.is_empty() => icone(&Produto { icone: format!("file:{}", u.icone), ..Default::default() }, ir),
            None => {
                fill(ir, c.placa, 13.0);
                let ini = u.nome.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
                text(&ini, tf("ini"), ir, c.cinza);
            }
        }
        let bw = 92.0;
        let b = rf(r.right - bw, cy - 12.0, r.right, cy + 12.0);
        text(&u.nome, tf("nome"), rf(ir.right + 14.0, cy - 20.0, b.left - 12.0, cy - 2.0), c.texto);
        text(&format!("{} → {}  ·  {}", u.versao, u.disponivel, if u.fonte.is_empty() { "winget".into() } else { u.fonte.clone() }), tf("sub"), rf(ir.right + 14.0, cy, b.left - 12.0, cy + 18.0), c.cinza);
        let fake = Produto { id: u.id.clone(), titulo: u.nome.clone(), ..Default::default() };
        if a().ops.contains_key(&u.id.to_uppercase()) || winget::na_fila().iter().any(|q| q.eq_ignore_ascii_case(&u.id)) {
            botao_app(&fake, b, false);
        } else {
            if visual() == Visual::Sequoia {
                fill(b, c.botao, 12.0);
            } else {
                glass_button(b, dark(), quente(K::AtualizarUm, &u.id));
            }
            text(&tr_pick("Atualizar", "Update"), tf("btn"), b, c.azul);
            hit(K::AtualizarUm, &format!("{}\u{1}{}", u.id, u.fonte), b);
        }
        if let Some(p) = pr {
            hit(K::Produto, &p.id, rf(r.left, r.top, b.left - 6.0, r.bottom));
        }
        if i + 1 < ats.len() {
            fill(rf(ir.right + 14.0, r.bottom - 0.5, r.right, r.bottom), c.linha, 0.0);
        }
        y += 76.0;
    }
    y
}
/// o nome completo da conta (como no Ajustes: GetUserNameEx NameDisplay; sem ele, o nome de login)
fn usuario() -> String {
    if app2d::modo_foto() {
        return "Alex".into(); // as fotos (vídeo, guia) com um perfil de exemplo, nunca a conta de verdade
    }
    static N: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    N.get_or_init(|| unsafe {
        let mut b = [0u16; 256];
        let mut n = 256u32;
        if comum::windows::Win32::Security::Authentication::Identity::GetUserNameExW(comum::windows::Win32::Security::Authentication::Identity::NameDisplay, PWSTR(b.as_mut_ptr()), &mut n).as_bool() && b[0] != 0 {
            return from_w(&b);
        }
        let mut b = [0u16; 128];
        let mut n = 128u32;
        let _ = comum::windows::Win32::System::WindowsProgramming::GetUserNameW(PWSTR(b.as_mut_ptr()), &mut n);
        from_w(&b)
    })
    .clone()
}
/// a foto da conta do Windows (a mesma do Ajustes: HKLM\...\AccountPicture\Users\<SID>\Image448...); vazio se não houver
fn foto_conta() -> String {
    use comum::windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use comum::windows::Win32::Security::*;
    use comum::windows::Win32::System::Registry::*;
    use comum::windows::Win32::System::Threading::*;
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(|| unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return String::new();
        }
        let mut buf = [0u8; 256];
        let mut n = 0u32;
        let mut path = String::new();
        if GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as *mut _), 256, &mut n).is_ok() {
            let tu = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut sid = PWSTR::null();
            if ConvertSidToStringSidW(tu.User.Sid, &mut sid).is_ok() {
                let key = wz(&format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users\\{}", sid.to_string().unwrap_or_default()));
                for img in ["Image448", "Image240", "Image192", "Image208"] {
                    let v = wz(img);
                    let mut b = [0u16; 520];
                    let mut tam = (b.len() * 2) as u32;
                    if RegGetValueW(HKEY_LOCAL_MACHINE, pc(&key), pc(&v), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as *mut _), Some(&mut tam)).is_ok() {
                        let p = from_w(&b);
                        if !p.is_empty() && std::path::Path::new(&p).exists() {
                            path = p;
                            break;
                        }
                    }
                }
                let _ = LocalFree(HLOCAL(sid.0 as *mut _));
            }
        }
        let _ = CloseHandle(tok);
        path
    })
    .clone()
}
/// a foto num círculo (sem foto: o círculo cinza com o símbolo de pessoa, como no Ajustes)
fn avatar(c: Ponto, r: f32) {
    if app2d::modo_foto() {
        // o perfil de exemplo: a inicial num círculo colorido, nunca a foto da conta
        circle(c, r, rgb(89, 143, 250, 1.0), true, 1.0);
        text("A", tf(if r > 20.0 { "ini_g" } else { "ini_p" }), rf(c.x - r, c.y - r, c.x + r, c.y + r), rgb(255, 255, 255, 1.0));
        return;
    }
    let f = foto_conta();
    let b = if f.is_empty() { None } else { img(&format!("file:{f}"), if r > 20.0 { 256 } else { 96 }) };
    match b {
        Some((b, _)) => draw_bitmap_round(&b, rf(c.x - r, c.y - r, c.x + r, c.y + r), r, true),
        None => {
            circle(c, r, if dark() { col(0.55, 0.55, 0.58, 1.0) } else { col(0.62, 0.62, 0.65, 1.0) }, true, 1.0);
            text("\u{E77B}", tf(if r > 20.0 { "ini_g" } else { "icon" }), rf(c.x - r, c.y - r, c.x + r, c.y + r), rgb(255, 255, 255, 1.0));
        }
    }
}
fn tela_conta(x: f32, mut y: f32, larg: f32) -> f32 {
    let c = cores();
    y = titulo_tela(&tr("Conta"), x, y, larg);
    let nome = usuario();
    avatar(pt(x + 32.0, y + 32.0), 32.0);
    text(&nome, tf("ptitulo"), rf(x + 84.0, y + 2.0, x + larg, y + 34.0), c.texto);
    text(&tr("Sem conta: os apps grátis são instalados pelo winget. Os pagos abrem na Microsoft Store."), tf("sub"), rf(x + 84.0, y + 36.0, x + larg, y + 56.0), c.cinza);
    y += 84.0;
    let b = rf(x, y, x + 220.0, y + 28.0);
    if visual() == Visual::Sequoia {
        fill(b, c.botao, 14.0);
    } else {
        glass_button(b, dark(), quente(K::Store, ""));
    }
    text(&tr("Abrir a Microsoft Store"), tf("btn"), b, c.azul);
    hit(K::Store, "", b);
    y += 52.0;
    y = cabecalho(&tr("Apps da Microsoft Store neste PC"), x, y, larg, None);
    if !a().estado_ok {
        return carregando(x, y, larg, "estado");
    }
    let lista = a().nomes_inst.clone();
    let cols = ((larg + 24.0) / 330.0).floor().clamp(1.0, 3.0) as usize;
    let cw = (larg - 24.0 * (cols as f32 - 1.0)) / cols as f32;
    for (i, (id, nome)) in lista.iter().enumerate() {
        let (cx, ly) = (i % cols, i / cols);
        let r = rf(x + cx as f32 * (cw + 24.0), y + ly as f32 * 64.0, x + cx as f32 * (cw + 24.0) + cw, y + (ly + 1) as f32 * 64.0);
        pedir_produto(id);
        let pr = produto(id).unwrap_or(Produto { id: id.clone(), titulo: nome.clone(), ..Default::default() });
        let cy = (r.top + r.bottom) / 2.0;
        icone(&pr, rf(r.left, cy - 24.0, r.left + 48.0, cy + 24.0));
        let b = rf(r.right - 72.0, cy - 12.0, r.right, cy + 12.0);
        text(&pr.titulo, tf("nome"), rf(r.left + 60.0, cy - 18.0, b.left - 8.0, cy), c.texto);
        text(&pr.editora, tf("sub"), rf(r.left + 60.0, cy, b.left - 8.0, cy + 18.0), c.cinza);
        hit(K::Produto, id, rf(r.left, r.top, b.left - 4.0, r.bottom));
        botao_app(&pr, b, false);
    }
    y + lista.len().div_ceil(cols) as f32 * 64.0
}

fn tamanho_txt(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.1} GB", b as f64 / 1e9)
    } else if b >= 1_000_000 {
        format!("{:.0} MB", b as f64 / 1e6)
    } else if b > 0 {
        format!("{:.0} KB", b as f64 / 1e3)
    } else {
        "—".into()
    }
}
fn nota_txt(n: f32) -> String {
    let s = format!("{n:.1}");
    if comum::idioma::en() {
        s
    } else {
        s.replace('.', ",")
    }
}
fn tela_produto(id: &str, x: f32, mut y: f32, larg: f32) -> f32 {
    let c = cores();
    pedir_produto(id);
    let Some(p) = produto(id) else {
        return carregando(x, y + 40.0, larg, &format!("produto:{id}"));
    };
    // cabeçalho: ícone, nome, categoria, editora, botão
    let ir = rf(x, y, x + 128.0, y + 128.0);
    icone(&p, ir);
    let tx = ir.right + 24.0;
    text(&p.titulo, tf("ptitulo"), rf(tx, y + 6.0, x + larg, y + 40.0), c.texto);
    let sub = if p.categoria.is_empty() { String::new() } else { p.categoria.clone() };
    text(&sub, tf("psub"), rf(tx, y + 40.0, x + larg, y + 62.0), c.cinza);
    text(&p.editora, tf("sub"), rf(tx, y + 62.0, x + larg, y + 80.0), c.azul);
    let b = rf(tx, y + 92.0, tx + 96.0, y + 120.0);
    botao_app(&p, b, true);
    if p.iap {
        text(&tr("Compras no app"), tf("mini"), rf(b.right + 12.0, b.top, b.right + 200.0, b.bottom), c.cinza);
    }
    let mr = rf(x + larg - 30.0, b.top, x + larg, b.bottom);
    if visual() != Visual::Sequoia {
        glass_button(mr, dark(), quente(K::Menu, ""));
    } else {
        circle(pt((mr.left + mr.right) / 2.0, (mr.top + mr.bottom) / 2.0), 14.0, c.botao, true, 1.0);
    }
    text("\u{E712}", tf("icon_p"), mr, c.azul);
    hit(K::Menu, &p.id, mr);
    y += 150.0;
    // a faixa de informações (avaliações, idade, categoria, editora, tamanho)
    fill(rf(x, y, x + larg, y + 0.5), c.linha, 0.0);
    let cols: Vec<(String, String, String)> = vec![
        (if p.n_notas.is_empty() { tr("AVALIAÇÕES") } else { cf!(tr("%s AVALIAÇÕES"), p.n_notas.as_str()) }, if p.nota > 0.0 { nota_txt(p.nota) } else { "—".into() }, "★".into()),
        (tr("IDADE"), if p.idade.is_empty() { "—".into() } else { p.idade.clone() }, tr("Classificação")),
        (tr("CATEGORIA"), "\u{E8FD}".into(), if p.categoria.is_empty() { "—".into() } else { p.categoria.clone() }),
        (tr("DESENVOLVEDOR"), "\u{E77B}".into(), p.editora.clone()),
        (tr("TAMANHO"), tamanho_txt(p.tamanho).split(' ').next().unwrap_or("").to_string(), tamanho_txt(p.tamanho).split(' ').nth(1).unwrap_or("").to_string()),
    ];
    let n = if larg > 640.0 { cols.len() } else { 3 };
    let cw = larg / n as f32;
    for (i, (k, v, s)) in cols.iter().take(n).enumerate() {
        let cx = x + i as f32 * cw;
        if i > 0 {
            fill(rf(cx, y + 18.0, cx + 0.5, y + 72.0), c.linha, 0.0);
        }
        text(k, tf("strip_k"), rf(cx + 4.0, y + 12.0, cx + cw - 4.0, y + 28.0), c.cinza);
        let glifo = v.starts_with('\u{E000}') || v.chars().next().map(|ch| ('\u{E000}'..'\u{F900}').contains(&ch)).unwrap_or(false);
        text(v, tf(if glifo { "icon_strip" } else { "strip_v" }), rf(cx + 4.0, y + 28.0, cx + cw - 4.0, y + 56.0), c.cinza);
        if i == 0 && p.nota > 0.0 {
            let sw = 5.0 * 11.0;
            estrelas(cx + (cw - sw) / 2.0, y + 66.0, 10.0, p.nota, c.cinza);
        } else {
            text(s, tf("strip_s"), rf(cx + 4.0, y + 56.0, cx + cw - 4.0, y + 74.0), c.cinza);
        }
    }
    y += 90.0;
    fill(rf(x, y, x + larg, y + 0.5), c.linha, 0.0);
    y += 24.0;
    // capturas de tela
    if !p.capturas.is_empty() {
        let ch = 300.0f32.min(larg * 0.42);
        let mut cx = x;
        let ini = a().cap_ini.min(p.capturas.len() - 1);
        a().cap_ini = ini;
        push_clip(rf(x - 2.0, y - 2.0, x + larg + 2.0, y + ch + 2.0));
        let mut ultimo_cabe = ini;
        for (k, u) in p.capturas.iter().enumerate().skip(ini) {
            let (bw, bh) = match img(u, 900) {
                Some((b, _)) => unsafe {
                    let s = b.GetSize();
                    (s.width, s.height)
                },
                None => (16.0, 9.0),
            };
            let cw = ch * bw / bh.max(1.0);
            let r = rf(cx, y, cx + cw, y + ch);
            match img(u, 900) {
                Some((b, _)) => draw_bitmap_round(&b, r, 10.0, true),
                None => fill(r, c.placa, 10.0),
            }
            stroke_rect(r, c.linha, 10.0, 0.5);
            if r.right <= x + larg + 1.0 {
                ultimo_cabe = k;
            }
            cx = r.right + 16.0;
            if cx > x + larg {
                break;
            }
        }
        pop_clip();
        let cy = y + ch / 2.0;
        if ini > 0 {
            let r = rf(x - 14.0, cy - 16.0, x + 18.0, cy + 16.0);
            glass_button(r, dark(), quente(K::CapEsq, ""));
            text("\u{E76B}", tf("icon_p"), r, c.texto);
            hit(K::CapEsq, "", r);
        }
        if ultimo_cabe + 1 < p.capturas.len() {
            let r = rf(x + larg - 18.0, cy - 16.0, x + larg + 14.0, cy + 16.0);
            glass_button(r, dark(), quente(K::CapDir, ""));
            text("\u{E76C}", tf("icon_p"), r, c.texto);
            hit(K::CapDir, "", r);
        }
        y += ch + 28.0;
        fill(rf(x, y, x + larg, y + 0.5), c.linha, 0.0);
        y += 22.0;
    }
    // descrição (4 linhas e "mais")
    if !p.descricao.is_empty() {
        let f = tf("desc");
        let alto = texto_alto(&p.descricao, f, larg);
        let max = if a().desc_aberta { alto } else { alto.min(4.0 * 19.0) };
        push_clip(rf(x, y, x + larg, y + max));
        text_opt(&p.descricao, f, rf(x, y, x + larg, y + alto + 4.0), c.texto, D2D1_DRAW_TEXT_OPTIONS_NONE);
        pop_clip();
        y += max + 4.0;
        if alto > max + 1.0 {
            let r = rf(x + larg - 60.0, y - 20.0, x + larg, y);
            fill(rf(r.left - 30.0, r.top, r.right, r.bottom), c.fundo, 0.0);
            text(&tr("mais"), tf("link_r"), r, c.azul);
            hit(K::Mais, "", r);
        }
        y += 24.0;
        fill(rf(x, y, x + larg, y + 0.5), c.linha, 0.0);
        y += 22.0;
    }
    // avaliações e notas
    if p.nota > 0.0 {
        y = cabecalho(&tr("Avaliações e Notas"), x, y, larg, None);
        text(&nota_txt(p.nota), tf("nota"), rf(x, y, x + 110.0, y + 60.0), c.texto);
        text(&tr("de 5"), tf("sub"), rf(x + 4.0, y + 58.0, x + 110.0, y + 76.0), c.cinza);
        estrelas(x + 130.0, y + 22.0, 16.0, p.nota, c.texto);
        text(&cf!(tr("%s avaliações"), p.n_notas.as_str()), tf("sub"), rf(x + 130.0, y + 38.0, x + larg, y + 58.0), c.cinza);
        y += 96.0;
        fill(rf(x, y, x + larg, y + 0.5), c.linha, 0.0);
        y += 22.0;
    }
    // informações
    y = cabecalho(&tr("Informações"), x, y, larg, None);
    let mut info: Vec<(String, String, Option<String>)> = vec![
        (tr("Editora"), p.editora.clone(), None),
        (tr("Tamanho"), tamanho_txt(p.tamanho), None),
        (tr("Categoria"), p.categoria.clone(), None),
        (tr("Classificação etária"), p.idade.clone(), None),
        (tr("Atualizado em"), p.atualizado.clone(), None),
        (tr("Lançado em"), p.lancado.clone(), None),
        (tr("Preço"), if p.preco_txt.is_empty() { tr("Grátis") } else { p.preco_txt.clone() }, None),
        (tr("Compras no app"), if p.iap { tr("Sim") } else { tr("Não") }, None),
    ];
    if !p.idiomas.is_empty() {
        info.push((tr("Idiomas"), p.idiomas.iter().take(4).cloned().collect::<Vec<_>>().join(", "), None));
    }
    if !p.site.is_empty() {
        info.push((tr("Site do desenvolvedor"), tr("Abrir"), Some(p.site.clone())));
    }
    if !p.privacidade.is_empty() {
        info.push((tr("Política de privacidade"), tr("Abrir"), Some(p.privacidade.clone())));
    }
    let ncol = if larg > 700.0 { 3 } else { 2 };
    let cw = larg / ncol as f32;
    for (i, (k, v, link)) in info.iter().filter(|i| !i.1.is_empty()).enumerate() {
        let (cx, ly) = (i % ncol, i / ncol);
        let r = rf(x + cx as f32 * cw, y + ly as f32 * 56.0, x + (cx + 1) as f32 * cw - 16.0, y + ly as f32 * 56.0 + 50.0);
        text(k, tf("sub"), rf(r.left, r.top, r.right, r.top + 18.0), c.cinza);
        text(v, tf("info_v"), rf(r.left, r.top + 18.0, r.right, r.top + 40.0), if link.is_some() { c.azul } else { c.texto });
        if let Some(l) = link {
            hit(K::Link, l, rf(r.left, r.top + 18.0, r.left + text_w(tf("info_v"), v) + 4.0, r.top + 40.0));
        }
        fill(rf(r.left, r.bottom + 2.0, r.right, r.bottom + 2.5), c.linha, 0.0);
    }
    y + info.iter().filter(|i| !i.1.is_empty()).count().div_ceil(ncol) as f32 * 56.0 + 20.0
}

// ---- barra lateral e barra de cima
fn paint_lateral(h: f32) {
    let c = cores();
    let v = visual();
    let sb = a().sb;
    let d = dark();
    let (painel, top, x0, x1) = match v {
        Visual::Tahoe => {
            // a barra lateral flutuante de vidro do macOS 26
            let r = rf(8.0, 8.0, sb - 4.0, h - 8.0);
            for k in (1..=4).rev() {
                let k = k as f32;
                fill(rf(r.left - k * 0.5, r.top + k * 0.6, r.right + k * 0.5, r.bottom + k * 1.2), col(0.0, 0.0, 0.0, if d { 0.10 } else { 0.03 }), 18.0 + k);
            }
            fill(r, if d { rgb(44, 44, 46, 0.97) } else { rgb(246, 246, 248, 0.98) }, 18.0);
            stroke_rect(rf(r.left + 0.25, r.top + 0.25, r.right - 0.25, r.bottom - 0.25), if d { rgb(255, 255, 255, 0.12) } else { rgb(0, 0, 0, 0.07) }, 17.75, 0.5);
            (r, r.top + 12.0, r.left + 10.0, r.right - 10.0)
        }
        Visual::Golden => {
            let r = rf(0.0, 0.0, sb, h);
            fill(r, sidebar_color(), 0.0);
            fill(rf(sb - 0.5, 0.0, sb, h), if d { rgb(0, 0, 0, 0.5) } else { rgb(0, 0, 0, 0.08) }, 0.0);
            (r, 58.0, 10.0, sb - 10.0)
        }
        Visual::Sequoia => {
            let r = rf(0.0, 0.0, sb, h);
            fill(r, sidebar_color(), 0.0);
            fill(rf(sb - 1.0, 0.0, sb, h), if d { rgb(0, 0, 0, 0.5) } else { rgb(0, 0, 0, 0.1) }, 0.0);
            (r, 12.0, 10.0, sb - 10.0)
        }
    };
    let mut y = top;
    // o campo de busca no alto da lateral (no Golden Gate ele fica na barra de cima)
    if v != Visual::Golden {
        let f = rf(x0, y, x1, y + 28.0);
        if v == Visual::Tahoe {
            fill(f, if d { rgb(255, 255, 255, 0.08) } else { rgb(0, 0, 0, 0.05) }, 14.0);
        } else {
            fill(f, if d { rgb(255, 255, 255, 0.08) } else { rgb(0, 0, 0, 0.06) }, 7.0);
        }
        icon_search(pt(f.left + 16.0, (f.top + f.bottom) / 2.0), c.cinza, 0.8);
        let s = a().busca.clone();
        let ph = tr("Buscar");
        text(if s.is_empty() { &ph } else { &s }, tf("side"), rf(f.left + 28.0, f.top, f.right - 8.0, f.bottom), if s.is_empty() { c.cinza } else { c.texto });
        hit(K::Busca, "", f);
        y += 40.0;
    }
    let t = tela();
    let sel = match t {
        Tela::Aba(i) => Some(i),
        Tela::Categoria(_) => Some(6),
        _ => None,
    };
    let rad = if v == Visual::Sequoia { 6.0 } else { 9.0 };
    for (i, (nome, glifo, sf)) in ABAS.iter().enumerate() {
        let r = rf(x0, y, x1, y + 32.0);
        let on = sel == Some(i);
        if on {
            fill(r, if d { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.07) }, rad);
        } else if quente(K::Aba, &i.to_string()) {
            fill(r, if d { rgb(255, 255, 255, 0.05) } else { rgb(0, 0, 0, 0.035) }, rad);
        }
        simbolo(sf, glifo, rf(r.left + 6.0, r.top + 7.0, r.left + 26.0, r.bottom - 7.0), c.azul, "icon");
        text(&tr(nome), tf(if on { "sideb" } else { "side" }), rf(r.left + 34.0, r.top, r.right - 30.0, r.bottom), c.texto);
        if i == 7 && !a().atualizacoes.is_empty() {
            let n = a().atualizacoes.len().to_string();
            let bw = text_w(tf("mini_c"), &n) + 12.0;
            let br_ = rf(r.right - 6.0 - bw.max(18.0), r.top + 7.0, r.right - 6.0, r.bottom - 7.0);
            fill(br_, if d { rgb(255, 255, 255, 0.14) } else { rgb(0, 0, 0, 0.10) }, 9.0);
            text(&n, tf("mini_c"), br_, c.cinza);
        }
        hit(K::Aba, &i.to_string(), r);
        y += 34.0;
    }
    // a conta embaixo
    let cy = painel.bottom - 30.0;
    let r = rf(x0, cy - 20.0, x1, cy + 20.0);
    if tela() == Tela::Conta {
        fill(r, if d { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.07) }, rad);
    }
    // como no rodapé da lateral da App Store do Mac: só a foto da conta e o nome
    avatar(pt(r.left + 18.0, cy), 13.0);
    text(&usuario(), tf("side"), rf(r.left + 38.0, r.top, r.right - 6.0, r.bottom), c.texto);
    hit(K::Conta, "", r);
}

/// semaforos_direita=1: os três botões da janela ficam no canto direito da barra unificada (a WacOSWindow.dll os
/// desenha a 26, 49 e 72 pt da borda). O que a barra tem encostado à direita recua esta faixa, como a da esquerda.
fn recuo_dir() -> f32 {
    if semaforo::direita() {
        84.0
    } else {
        0.0
    }
}

/// a barra unificada do macOS 27 (Golden Gate): voltar e a busca
fn paint_barra_golden(sz: (f32, f32)) {
    let c = cores();
    let sb = a().sb;
    let tb = bar();
    let d = dark();
    fill(rf(sb, 0.0, sz.0, tb), c.fundo, 0.0);
    fill(rf(sb, tb - 0.5, sz.0, tb), c.linha, 0.0);
    if !a().voltar.is_empty() {
        let b = rf(sb + 12.0, 8.0, sb + 48.0, 44.0);
        glass_button(b, d, quente(K::Voltar, ""));
        simbolo("chevron.left", "\u{E76B}", rf(b.left + 11.0, b.top + 11.0, b.right - 11.0, b.bottom - 11.0), c.texto, "icon_p");
        bar_button(b);
        hit(K::Voltar, "", b);
    }
    let rd = recuo_dir();
    let f = rf(sz.0 - CAMPO_BARRA_DIR - 200.0 - rd, 8.0, sz.0 - CAMPO_BARRA_DIR - rd, 44.0);
    glass_field(f, d);
    icon_search(pt(f.left + 18.0, 26.0), c.cinza, 0.85);
    let s = a().busca.clone();
    let ph = tr("Buscar");
    text(if s.is_empty() { &ph } else { &s }, tf("side"), rf(f.left + 30.0, f.top, f.right - 10.0, f.bottom), if s.is_empty() { c.cinza } else { c.texto });
    bar_button(f);
    hit(K::Busca, "", f);
}

fn paint() {
    if !begin_paint() {
        return;
    }
    a().carregando = false;
    // os bitmaps são do render target: trocou (foto, recriação), refaz
    let rp = app2d::s().rt.as_ref().map(|r| r.as_raw() as usize).unwrap_or(0);
    if rp != a().rt_atual {
        a().rt_atual = rp;
        a().imgs.retain(|_, im| im.px.is_some());
        for im in a().imgs.values_mut() {
            im.bmp = None;
        }
    }
    a().hits.clear();
    let c = cores();
    let sz = size();
    let v = visual();
    clear(c.fundo);
    let sb = a().sb;
    let topo = if v == Visual::Golden { bar() } else { 0.0 };
    let x0 = sb + if v == Visual::Tahoe { 28.0 } else { 32.0 };
    let larg = (sz.width - x0 - 32.0).min(1240.0).max(200.0);
    // conteúdo (rolável)
    push_clip(rf(sb, topo, sz.width, sz.height));
    let y0 = topo + 22.0 - a().scroll;
    let mut y = y0;
    // voltar (Sequoia e Tahoe: no alto do conteúdo)
    if v != Visual::Golden && !a().voltar.is_empty() {
        let b = rf(x0 - 6.0, y - 4.0, x0 + 70.0, y + 22.0);
        let ant = match &a().voltar.last().unwrap().0 {
            Tela::Aba(i) => tr(ABAS[*i].0),
            Tela::Categoria(i) => tr(CATEGORIAS[*i].1),
            Tela::Busca(_) => tr("Buscar"),
            Tela::Conta => tr("Conta"),
            Tela::Lista(_, t) => t.clone(),
            Tela::Produto(id) => produto(id).map(|p| p.titulo).unwrap_or_default(),
        };
        let wv = text_w(tf("link"), &ant).min(220.0);
        let b = rf(b.left, b.top, b.left + 22.0 + wv, b.bottom);
        text("\u{E76B}", tf("icon_p"), rf(b.left, b.top, b.left + 16.0, b.bottom), c.azul);
        text(&ant, tf("link"), rf(b.left + 18.0, b.top, b.right, b.bottom), c.azul);
        hit(K::Voltar, "", b);
        y += 30.0;
    }
    let fim = match tela() {
        Tela::Aba(6) => tela_categorias(x0, y, larg),
        Tela::Aba(7) => tela_atualizacoes(x0, y, larg),
        Tela::Aba(i) => tela_prateleiras(&tr(ABAS[i].0), &prateleiras(i), x0, y, larg, true),
        Tela::Categoria(i) => tela_prateleiras(&tr(CATEGORIAS[i].1), &prat_categoria(i), x0, y, larg, false),
        Tela::Lista(k, t) => tela_lista(&t, &k, x0, y, larg),
        Tela::Busca(q) => tela_lista(&cf!(tr("Resultados para “%s”"), q.as_str()), &format!("busca:{q}"), x0, y, larg),
        Tela::Produto(id) => tela_produto(&id, x0, y, larg),
        Tela::Conta => tela_conta(x0, y, larg),
    };
    pop_clip();
    a().max_scroll = (fim - y0 + 40.0 - (sz.height - topo)).max(0.0);
    paint_lateral(sz.height);
    if v == Visual::Golden {
        paint_barra_golden((sz.width, sz.height));
    }
    end_paint();
}

// ---- ações
fn ir(t: Tela) {
    if a().tela.as_ref() == Some(&t) {
        a().scroll = 0.0;
        invalidate();
        return;
    }
    let atual = tela();
    let sc_ = a().scroll;
    // as abas não empilham (como na barra lateral do Mac); as páginas de dentro sim
    let raiz = matches!(t, Tela::Aba(_) | Tela::Conta);
    if raiz {
        a().voltar.clear();
    } else {
        a().voltar.push((atual, sc_));
    }
    a().tela = Some(t.clone());
    a().scroll = 0.0;
    a().cap_ini = 0;
    a().desc_aberta = false;
    if matches!(t, Tela::Aba(7) | Tela::Conta) && !a().estado_lendo {
        ler_estado();
    }
    invalidate();
}
fn voltar() {
    if let Some((t, s)) = a().voltar.pop() {
        a().tela = Some(t);
        a().scroll = s;
        a().cap_ini = 0;
        a().desc_aberta = false;
        invalidate();
    }
}
fn ler_estado() {
    a().estado_lendo = true;
    winget::atualizar_estado();
}
fn buscar(q: &str) {
    let q = q.trim().to_string();
    if q.is_empty() {
        return;
    }
    a().busca = q.clone();
    let k = format!("busca:{q}");
    if a().pedidas.insert(k) {
        loja::pedir(Pedido::Busca(q.clone()));
    }
    ir(Tela::Busca(q));
}
/// a página na Microsoft Store de verdade (app pago, conta): o Shell deixa passar (a App Store marcou a janela)
fn abrir_na_store(id: &str) {
    unsafe {
        let p = wz("WacOSLojaPassar");
        let _ = SetPropW(wnd(), pc(&p), HANDLE((GetTickCount() | 1) as usize as *mut _));
    }
    let u = if id.is_empty() { "ms-windows-store://home".to_string() } else { format!("ms-windows-store://pdp/?productid={id}") };
    shell_open(&u, None);
}
fn clicou_botao(id: &str) {
    let Some(p) = produto(id).or_else(|| a().atualizacoes.iter().find(|u| u.id.eq_ignore_ascii_case(id)).map(|u| Produto { id: u.id.clone(), titulo: u.nome.clone(), ..Default::default() })) else { return };
    match estado_botao(&p) {
        EstadoBotao::Obter => {
            if p.instalador.is_empty() && !p.detalhado {
                pedir_produto(id);
            }
            a().ops.insert(p.id.to_uppercase(), (-1.0, String::new()));
            winget::pedir(&p.id, "msstore", Acao::Instalar);
            a().feitas.insert(p.id.to_uppercase());
            timer_animacao();
        }
        EstadoBotao::Preco(_) => abrir_na_store(&p.id),
        EstadoBotao::Abrir => winget::abrir(p.id.clone(), p.pfn.clone(), p.titulo.clone()),
        EstadoBotao::Atualizar => atualizar_um(&p.id, "msstore"),
        _ => {}
    }
    invalidate();
}
fn atualizar_um(id: &str, fonte: &str) {
    a().ops.insert(id.to_uppercase(), (-1.0, String::new()));
    winget::pedir(id, fonte, Acao::Atualizar);
    timer_animacao();
}
fn timer_animacao() {
    unsafe {
        SetTimer(wnd(), 2, 33, None);
    }
}
fn menu_produto(id: &str, r: RectF) {
    let Some(p) = produto(id) else { return };
    let inst = instalado(&p);
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        append_menu(m, MF_STRING, 1, &tr("Abrir na Microsoft Store"));
        append_menu(m, MF_STRING, 2, &tr("Copiar Link"));
        if inst {
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            append_menu(m, MF_STRING, 3, &tr("Desinstalar…"));
        }
        let s_ = sc();
        let scr = to_screen(wnd(), (r.left * s_) as i32, (r.bottom * s_) as i32);
        let c = TrackPopupMenu(m, TPM_RETURNCMD, scr.x, scr.y, 0, wnd(), None).0;
        let _ = DestroyMenu(m);
        match c {
            1 => abrir_na_store(&p.id),
            2 => {
                clipboard_set_text(wnd(), &format!("https://apps.microsoft.com/detail/{}", p.id.to_lowercase()));
            }
            3 => {
                let r = message_box(&cf!(tr("Desinstalar “%s”?"), p.titulo.as_str()), &tr("App Store"), MB_OKCANCEL | MB_ICONQUESTION);
                if r == IDOK {
                    a().ops.insert(p.id.to_uppercase(), (-1.0, "remover".into()));
                    winget::pedir(&p.id, "msstore", Acao::Desinstalar);
                    timer_animacao();
                }
            }
            _ => {}
        }
    }
    invalidate();
}
fn abrir_busca(r: RectF) {
    let s0 = a().busca.clone();
    let x0 = if visual() == Visual::Golden { 30.0 } else { 28.0 };
    field_open(rf(r.left + x0, r.top + 4.0, r.right - (x0 - 20.0), r.bottom - 4.0), &s0, 12.0, false, |q, key| {
        if key == VK_RETURN.0 as i32 {
            buscar(&q);
        } else if key == VK_ESCAPE.0 as i32 {
            a().busca.clear();
        }
        invalidate();
    });
}
fn clique(x: f32, y: f32) {
    for ht in a().hits.clone().iter().rev() {
        if !in_rect(&ht.r, x, y) {
            continue;
        }
        match ht.k {
            K::Aba => ir(Tela::Aba(ht.arg.parse().unwrap_or(0))),
            K::Conta => ir(Tela::Conta),
            K::Voltar => voltar(),
            K::Busca => abrir_busca(ht.r),
            K::Produto => ir(Tela::Produto(ht.arg.clone())),
            K::Botao => clicou_botao(&ht.arg),
            K::VerTudo => {
                let (k, t) = ht.arg.split_once('\u{1}').unwrap_or((&ht.arg, ""));
                ir(Tela::Lista(k.to_string(), t.to_string()));
            }
            K::Categoria => ir(Tela::Categoria(ht.arg.parse().unwrap_or(0))),
            K::CapEsq => a().cap_ini = a().cap_ini.saturating_sub(1),
            K::CapDir => a().cap_ini += 1,
            K::Mais => a().desc_aberta = true,
            K::Link => {
                shell_open(&ht.arg, None);
            }
            K::AtualizarTudo => {
                for u in a().atualizacoes.clone() {
                    if !a().ops.contains_key(&u.id.to_uppercase()) && !winget::na_fila().iter().any(|q| q.eq_ignore_ascii_case(&u.id)) {
                        winget::pedir(&u.id, &u.fonte, Acao::Atualizar);
                    }
                }
                timer_animacao();
            }
            K::AtualizarUm => {
                let (id, f) = ht.arg.split_once('\u{1}').unwrap_or((&ht.arg, ""));
                atualizar_um(id, f);
            }
            K::Store => abrir_na_store(""),
            K::Menu => menu_produto(&ht.arg, ht.r),
            K::Recarregar => {
                a().estado_ok = false;
                ler_estado();
            }
        }
        invalidate();
        return;
    }
}

fn recarregar() {
    // esquece o que veio do catálogo (o cache em disco vale 6 h; Ctrl+R pede de novo o que estiver na tela)
    let _ = std::fs::read_dir(loja::pasta()).map(|d| {
        for e in d.flatten() {
            if e.path().extension().map(|x| x == "json").unwrap_or(false) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    });
    a().listas.clear();
    a().pedidas.clear();
    a().falhas.clear();
    a().produtos.retain(|_, p| !p.detalhado);
    ler_estado();
    invalidate();
}

// ---- menu global (a barra do Shell lê MacJanelaMenu)
mod cmd {
    pub const BUSCAR: u16 = 100;
    pub const RECARREGAR: u16 = 101;
    pub const ATUALIZACOES: u16 = 102;
    pub const CONTA: u16 = 103;
    pub const STORE: u16 = 104;
    pub const VOLTAR: u16 = 105;
    pub const FECHAR: u16 = 106;
    pub const ABA0: u16 = 110;
    pub const AJUDA: u16 = 120;
}
fn menu_global() {
    use cmd::*;
    let item = |m: HMENU, id: u16, t: &str, atalho: &str| {
        let s = if atalho.is_empty() { t.to_string() } else { format!("{t}\t{atalho}") };
        append_menu(m, MF_STRING, id as usize, &s);
    };
    unsafe {
        let Ok(bar) = CreateMenu() else { return };
        if let Ok(m) = CreatePopupMenu() {
            item(m, FECHAR, &tr("Fechar Janela"), "Ctrl+W");
            append_menu(bar, MF_POPUP, m.0 as usize, &tr("Arquivo"));
        }
        if let Ok(m) = CreatePopupMenu() {
            item(m, BUSCAR, &tr("Buscar"), "Ctrl+F");
            item(m, RECARREGAR, &tr("Recarregar Página"), "Ctrl+R");
            item(m, VOLTAR, &tr("Voltar"), "Alt+←");
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            for (i, (nome, _, _)) in ABAS.iter().enumerate() {
                item(m, ABA0 + i as u16, &tr(nome), &format!("Ctrl+{}", i + 1));
            }
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            item(m, ATUALIZACOES, &tr("Ver Atualizações"), "");
            item(m, CONTA, &tr("Ver Minha Conta"), "");
            item(m, STORE, &tr("Abrir a Microsoft Store"), "");
            append_menu(bar, MF_POPUP, m.0 as usize, &tr("Loja"));
        }
        if let Ok(m) = CreatePopupMenu() {
            item(m, AJUDA, &tr("Ajuda da App Store"), "");
            append_menu(bar, MF_POPUP, m.0 as usize, &tr("Ajuda"));
        }
        let p = wz("MacJanelaMenu");
        let _ = SetPropW(wnd(), pc(&p), HANDLE(bar.0));
    }
}
fn comando(id: u16) {
    use cmd::*;
    match id {
        BUSCAR => {
            let r = if visual() == Visual::Golden { rf(size().width - 208.0, 8.0, size().width - 8.0, 44.0) } else { rf(10.0, 12.0, a().sb - 10.0, 40.0) };
            abrir_busca(r);
        }
        RECARREGAR => recarregar(),
        VOLTAR => voltar(),
        ATUALIZACOES => ir(Tela::Aba(7)),
        CONTA => ir(Tela::Conta),
        STORE => abrir_na_store(""),
        FECHAR => unsafe {
            let _ = DestroyWindow(wnd());
        },
        AJUDA => {
            shell_open("https://support.microsoft.com/windows/microsoft-store", None);
        }
        i if (ABA0..ABA0 + 8).contains(&i) => ir(Tela::Aba((i - ABA0) as usize)),
        _ => {}
    }
}

/// "produto:ID", "aba:N", "busca:texto", "categoria:N", "conta" ou um link ms-windows-store:
fn tela_de(s: &str) -> Option<Tela> {
    let s = s.trim();
    let low = s.to_lowercase();
    if low.starts_with("ms-windows-store:") {
        // ms-windows-store://pdp/?productid=9NKSQGP7F2NH  |  ...://search/?query=x  |  ...://downloadsandupdates
        let q = |k: &str| -> Option<String> {
            // a posição vem do texto original: o to_lowercase muda o tamanho em bytes de letras como "İ"
            let i = s.find(&format!("{k}=")).or_else(|| s.to_ascii_lowercase().find(&format!("{k}=")))?;
            let v = s.get(i + k.len() + 1..)?;
            let f = v.find('&').unwrap_or(v.len());
            Some(v[..f].replace("%20", " ").replace('+', " "))
        };
        if let Some(id) = q("productid").or_else(|| q("pfn").and(None)) {
            return Some(Tela::Produto(id.to_uppercase()));
        }
        if let Some(t) = q("query") {
            return Some(Tela::Busca(t));
        }
        if low.contains("updates") {
            return Some(Tela::Aba(7));
        }
        return Some(Tela::Aba(0));
    }
    let (k, v) = s.split_once(':').unwrap_or((s, ""));
    match k {
        "produto" => Some(Tela::Produto(v.to_uppercase())),
        "aba" => Some(Tela::Aba(v.parse().unwrap_or(0).min(7))),
        "busca" => Some(Tela::Busca(v.to_string())),
        "categoria" => Some(Tela::Categoria(v.parse().unwrap_or(0).min(CATEGORIAS.len() - 1))),
        "conta" => Some(Tela::Conta),
        _ => None,
    }
}
fn ir_para(t: Tela) {
    if let Tela::Busca(q) = &t {
        buscar(q);
        return;
    }
    ir(t);
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                on_size(l);
                return LRESULT(0);
            }
            WM_DPICHANGED => {
                on_dpi(w_, l);
                return LRESULT(0);
            }
            WM_SETTINGCHANGE => {
                app2d::update_family();
                invalidate();
                return LRESULT(0);
            }
            WM_CTLCOLOREDIT => {
                let c = cores();
                let bg = if visual() == Visual::Golden { if dark() { colorref(55, 55, 57) } else { colorref(249, 249, 251) } } else {
                    let sbc = sidebar_color();
                    let k = if dark() { 0.08 } else { -0.05 };
                    colorref(((sbc.r + k) * 255.0) as u8, ((sbc.g + k) * 255.0) as u8, ((sbc.b + k) * 255.0) as u8)
                };
                let _ = c;
                return field_colors(comum::windows::Win32::Graphics::Gdi::HDC(w_.0 as *mut _), bg);
            }
            x if x == WM_APP + 77 => {
                field_close();
                return LRESULT(0);
            }
            WM_TIMER => {
                if w_.0 == 9 {
                    let _ = DestroyWindow(h);
                    return LRESULT(0);
                }
                if w_.0 == 2 {
                    a().tick = a().tick.wrapping_add(1);
                    if a().ops.is_empty() && winget::na_fila().is_empty() {
                        let _ = KillTimer(h, 2);
                    }
                    if a().ops.values().any(|o| o.0 < 0.0) || !winget::na_fila().is_empty() {
                        invalidate();
                    }
                }
                return LRESULT(0);
            }
            loja::WM_LOJA => {
                let r = *Box::from_raw(l.0 as *mut loja::Resposta);
                match r {
                    loja::Resposta::Lista { chave, itens } => {
                        for p in &itens {
                            if !a().produtos.contains_key(&p.id) {
                                a().produtos.insert(p.id.clone(), p.clone());
                            }
                        }
                        a().listas.insert(chave, itens);
                    }
                    loja::Resposta::Produto(p) => guarda_produto(&p),
                    loja::Resposta::Imagem { url, w, h: hh, px } => {
                        let cheia = cantos_opacos(w, hh, &px);
                        a().imgs.insert(url, Img { px: Some((w, hh, px)), bmp: None, cheia });
                    }
                    loja::Resposta::Falhou { chave } => {
                        a().falhas.insert(chave);
                    }
                }
                invalidate();
                return LRESULT(0);
            }
            winget::WM_WINGET => {
                let r = *Box::from_raw(l.0 as *mut winget::Resposta);
                teste_anota(&r);
                match r {
                    winget::Resposta::Estado { instalados, nomes, atualizacoes, pfns, programas } => {
                        a().instalados = instalados;
                        a().pfns = pfns;
                        a().programas = programas;
                        a().nomes_inst = nomes;
                        a().atualizacoes = atualizacoes;
                        a().estado_ok = true;
                        a().estado_lendo = false;
                    }
                    winget::Resposta::Progresso { id, frac, fase } => {
                        a().ops.insert(id.to_uppercase(), (frac, fase));
                        timer_animacao();
                    }
                    winget::Resposta::Fim { id, acao, ok, msg } => {
                        let idu = id.to_uppercase();
                        a().ops.remove(&idu);
                        // 0x8A15002B: "já instalado e sem atualização" (o winget tenta atualizar o que já existe): é sucesso
                        let ok = ok || (acao == Acao::Instalar && msg.contains("0x8A15002B"));
                        if ok {
                            match acao {
                                Acao::Instalar => {
                                    a().instalados.insert(idu.clone());
                                }
                                Acao::Atualizar => a().atualizacoes.retain(|u| !u.id.eq_ignore_ascii_case(&id)),
                                Acao::Desinstalar => {
                                    a().instalados.remove(&idu);
                                    a().nomes_inst.retain(|(i, _)| i != &idu);
                                }
                            }
                        } else if !modo_foto() {
                            let nome = produto(&id).map(|p| p.titulo).unwrap_or(id.clone());
                            let texto = match acao {
                                Acao::Instalar => cf!(tr("Não foi possível instalar “%s” sem a Microsoft Store (o app pode pedir uma conta). Abrir a página dele na Microsoft Store?"), nome.as_str()),
                                Acao::Atualizar => cf!(tr("Não foi possível atualizar “%s”."), nome.as_str()),
                                Acao::Desinstalar => cf!(tr("Não foi possível desinstalar “%s”."), nome.as_str()),
                            };
                            let texto = if msg.is_empty() { texto } else { format!("{texto}\n\nwinget: {msg}") };
                            if acao == Acao::Instalar {
                                if message_box(&texto, &tr("App Store"), MB_YESNO | MB_ICONINFORMATION) == IDYES {
                                    abrir_na_store(&id);
                                }
                            } else {
                                message_box(&texto, &tr("App Store"), MB_OK | MB_ICONINFORMATION);
                            }
                        }
                        // o winget diz o que mudou de verdade (atualizações que vieram junto, por exemplo)
                        if winget::na_fila().is_empty() {
                            ler_estado();
                        }
                    }
                    winget::Resposta::Aberto { id, ok } => {
                        if !ok {
                            // não achou no menu Iniciar: a página da Store tem o botão Abrir
                            abrir_na_store(&id);
                        }
                    }
                }
                invalidate();
                return LRESULT(0);
            }
            WM_COPYDATA => {
                let cd = &*(l.0 as *const COPYDATASTRUCT);
                if cd.dwData == COPIA_TELA && cd.cbData >= 2 {
                    let v = std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2);
                    if let Some(t) = tela_de(&from_w(v)) {
                        ir_para(t);
                    }
                }
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
                return LRESULT(1);
            }
            WM_COMMAND => {
                comando((w_.0 & 0xFFFF) as u16);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let dlt = wheel_delta(w_);
                comum::liquido::rolar_campo(&mut a().scroll, -dlt / 120.0 * 90.0, a().max_scroll, h); // rolagem com mola e elástico (Animações líquidas)
                invalidate();
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                let novo = a().hits.iter().rev().find(|ht| in_rect(&ht.r, x, y) && ht.k != K::Produto).map(|ht| (ht.k, ht.arg.clone()));
                if novo != a().hover {
                    a().hover = novo;
                    invalidate();
                }
                let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut tme);
                return LRESULT(0);
            }
            0x02A3 /* WM_MOUSELEAVE */ => {
                if a().hover.take().is_some() {
                    invalidate();
                }
                return LRESULT(0);
            }
            WM_SETCURSOR => {
                if (l.0 & 0xFFFF) as u32 == HTCLIENT && a().hover.as_ref().map(|(k, _)| *k != K::Busca).unwrap_or(false) {
                    let _ = SetCursor(LoadCursorW(None, IDC_HAND).unwrap_or_default());
                    return LRESULT(1);
                }
            }
            WM_LBUTTONDOWN => {
                let s_ = sc();
                clique(get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                return LRESULT(0);
            }
            WM_XBUTTONDOWN => {
                voltar();
                return LRESULT(1);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let ctrl = key_down(VK_CONTROL.0);
                let alt = key_down(VK_MENU.0);
                let k = w_.0 as u16;
                if ctrl && k == 'W' as u16 {
                    let _ = DestroyWindow(h);
                } else if ctrl && k == 'F' as u16 {
                    comando(cmd::BUSCAR);
                } else if ctrl && k == 'R' as u16 || k == VK_F5.0 {
                    recarregar();
                } else if ctrl && (b'1' as u16..=b'8' as u16).contains(&k) {
                    ir(Tela::Aba((k - b'1' as u16) as usize));
                } else if (alt && k == VK_LEFT.0) || k == VK_BACK.0 || k == VK_ESCAPE.0 || k == VK_BROWSER_BACK.0 {
                    voltar();
                } else if k == VK_DOWN.0 || k == VK_NEXT.0 || k == VK_SPACE.0 {
                    a().scroll = (a().scroll + if k == VK_DOWN.0 { 60.0 } else { size().height * 0.8 }).min(a().max_scroll);
                    invalidate();
                } else if k == VK_UP.0 || k == VK_PRIOR.0 {
                    a().scroll = (a().scroll - if k == VK_UP.0 { 60.0 } else { size().height * 0.8 }).max(0.0);
                    invalidate();
                } else if k == VK_HOME.0 {
                    a().scroll = 0.0;
                    invalidate();
                } else if m == WM_SYSKEYDOWN {
                    return DefWindowProcW(h, m, w_, l);
                }
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

/// --teste-acao instalar:ID | atualizar:ID | desinstalar:ID (teste): faz o mesmo que o botão e anota cada passo em
/// %LOCALAPPDATA%\WacOS\AppStore\teste-acao.txt; com --fechar, fecha quando o winget termina
fn teste_acao() {
    // --foto-progresso ID:0.45 (só para a foto): o botão desse app na barra de progresso
    if let Some((id, f)) = arg_valor("--foto-progresso").as_deref().and_then(|v| v.split_once(':')) {
        a().ops.insert(id.to_uppercase(), (f.parse().unwrap_or(-1.0), "instalar".into()));
    }
    let Some(v) = arg_valor("--teste-acao") else { return };
    let (acao, id) = v.split_once(':').unwrap_or(("", ""));
    let id = id.to_uppercase();
    let _ = std::fs::write(loja::pasta().join("teste-acao.txt"), format!("{} inicio {acao} {id}\r\n", unsafe { GetTickCount() }));
    match acao {
        "instalar" => {
            a().ops.insert(id.clone(), (-1.0, String::new()));
            winget::pedir(&id, "msstore", Acao::Instalar);
        }
        "atualizar" => atualizar_um(&id, "msstore"),
        "desinstalar" => {
            a().ops.insert(id.clone(), (-1.0, "remover".into()));
            winget::pedir(&id, "msstore", Acao::Desinstalar);
        }
        _ => return,
    }
    timer_animacao();
}
fn teste_anota(r: &winget::Resposta) {
    if arg_valor("--teste-acao").is_none() {
        return;
    }
    let t = match r {
        winget::Resposta::Progresso { id, frac, fase } => format!("progresso {id} {frac:.3} {fase}"),
        winget::Resposta::Fim { id, acao, ok, msg } => format!("fim {id} {acao:?} ok={ok} {msg}"),
        winget::Resposta::Estado { instalados, atualizacoes, .. } => format!("estado {} instalados, {} atualizações", instalados.len(), atualizacoes.len()),
        winget::Resposta::Aberto { id, ok } => format!("aberto {id} {ok}"),
    };
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(loja::pasta().join("teste-acao.txt")) {
        let _ = write!(f, "{} {t}\r\n", unsafe { GetTickCount() });
    }
    if matches!(r, winget::Resposta::Fim { .. }) && tem_arg("--fechar") {
        unsafe {
            SetTimer(wnd(), 9, 1500, None);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // o primeiro argumento que não é opção: um link ms-windows-store: ou "produto:ID"...
    // (o que vem depois de uma opção "--x" é o valor dela, não um link)
    let arg = (1..args.len()).find(|&i| !args[i].starts_with("--") && !args[i - 1].starts_with("--")).map(|i| args[i].clone()).or_else(|| arg_valor("--tela")).unwrap_or_default();
    if !app2d::modo_foto() {
        if let Some(outra) = find_window(CLASSE) {
            unsafe {
                if !arg.is_empty() {
                    let t = wz(&arg);
                    let cd = COPYDATASTRUCT { dwData: COPIA_TELA, cbData: (t.len() * 2) as u32, lpData: t.as_ptr() as *mut _ };
                    let mut r = 0usize;
                    SendMessageTimeoutW(outra, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut r));
                } else {
                    if IsIconic(outra).as_bool() {
                        let _ = ShowWindow(outra, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(outra);
                }
            }
            return;
        }
    }
    if !app2d::init() {
        std::process::exit(1);
    }
    // --estilo sequoia|tahoe|golden (teste): o tema fica fixo, sem ler o ajustes.txt da pessoa
    if let Some(e) = arg_valor("--estilo") {
        let (liquid, golden) = match e.as_str() {
            "golden" => (true, true),
            "tahoe" => (true, false),
            _ => (false, false),
        };
        semaforo::forcar(semaforo::Estado { grafite: false, aqua: liquid && golden, liquid, leopard: false, ..Default::default() });
    }
    *A.get() = Some(App { sb: 220.0, ..Default::default() });
    let disp = if has_font("SF Pro Display") { "SF Pro Display".to_string() } else { family() };
    let ic = icon_family();
    use DWRITE_TEXT_ALIGNMENT_CENTER as C;
    use DWRITE_TEXT_ALIGNMENT_LEADING as L;
    use DWRITE_TEXT_ALIGNMENT_TRAILING as T;
    let f = |s: f32, w_: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, fam: Option<&str>| fmt_full(s, w_, al, false, fam);
    let n = DWRITE_FONT_WEIGHT_NORMAL;
    let sbd = DWRITE_FONT_WEIGHT_SEMI_BOLD;
    let bd = DWRITE_FONT_WEIGHT_BOLD;
    let desc = fmt_full(13.0, n, L, true, None);
    unsafe {
        let _ = desc.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = desc.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 19.0, 15.0);
    }
    let t = &mut a().tf;
    for (k, v) in [
        ("side", f(13.0, n, L, None)),
        ("sideb", f(13.0, sbd, L, None)),
        ("titulo", f(26.0, bd, L, Some(&disp))),
        ("sec", f(19.0, bd, L, Some(&disp))),
        ("nome", f(13.0, sbd, L, None)),
        ("sub", f(12.0, n, L, None)),
        ("sub_c", f(13.0, n, C, None)),
        ("mini", f(10.0, n, L, None)),
        ("mini_c", f(10.0, sbd, C, None)),
        ("btn", f(12.0, bd, C, None)),
        ("btng", f(14.0, bd, C, None)),
        ("btng_n", f(12.0, sbd, C, None)),
        ("link", f(13.0, n, L, None)),
        ("link_r", f(13.0, n, T, None)),
        ("tag", f(11.0, sbd, L, None)),
        ("hero_t", f(19.0, bd, L, Some(&disp))),
        ("hero_s", f(13.0, n, L, None)),
        ("ptitulo", f(26.0, bd, L, Some(&disp))),
        ("psub", f(15.0, n, L, None)),
        ("strip_k", f(10.0, sbd, C, None)),
        ("strip_v", f(19.0, bd, C, Some(&disp))),
        ("strip_s", f(11.0, n, C, None)),
        ("info_v", f(13.0, n, L, None)),
        ("nota", f(52.0, bd, L, Some(&disp))),
        ("ini", f(22.0, sbd, C, None)),
        ("ini_g", f(28.0, sbd, C, None)),
        ("ini_p", f(13.0, sbd, C, None)),
        ("icon", f(15.0, n, C, Some(&ic))),
        ("icon_p", f(13.0, n, C, Some(&ic))),
        ("icon_strip", f(19.0, n, C, Some(&ic))),
        ("estrela", f(9.0, n, L, Some(&ic))),
        ("estrela_g", f(16.0, n, L, Some(&ic))),
    ] {
        t.insert(k, v);
    }
    a().tf.insert("desc", desc);
    set_bar_wanted(52.0);
    let Some(h) = create_main(CLASSE, &tr("App Store"), proc_, 1180, 760) else { std::process::exit(1) };
    loja::janela(h);
    winget::janela(h);
    menu_global();
    let inicial = if arg.is_empty() { Tela::Aba(0) } else { tela_de(&arg).unwrap_or(Tela::Aba(0)) };
    a().tela = Some(Tela::Aba(0));
    ir_para(inicial);
    if !a().estado_lendo {
        ler_estado();
    }
    teste_acao();
    // modo foto: a busca e as listas vêm da rede; a foto espera sair o "Carregando…" e as imagens pedidas (até 15 s)
    app2d::foto_aguardar(|| a().carregando || a().imgs.values().any(|i| i.px.is_none() && i.bmp.is_none()));
    show(h, SW_SHOWNORMAL);
    std::process::exit(run());
}
