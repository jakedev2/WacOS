//! Safari do WacOS: um navegador de verdade (motor do WebView2, Chromium) com a interface do Safari novo, em três
//! visuais que seguem o tema dos Ajustes: Sequoia (Safari 18), Tahoe (Safari 26, Liquid Glass) e Golden Gate
//! (macOS 27). A moldura, as abas, a barra lateral, a Página Inicial, a Visão Geral das Abas e os Ajustes são
//! desenhados com Direct2D (comum::app2d); cada aba é um controlador do WebView2 dentro da janela.
//! Dados em %APPDATA%\Shell\Safari (dados.rs); cache e cookies do Chromium em %LOCALAPPDATA%\WacOS\Safari.
//! Teste: WacOSSafari.exe --foto saida.png --estilo sequoia|tahoe|golden --tema claro|escuro [--vista inicio|abas|ajustes|historico|lateral] [url]
#![windows_subsystem = "windows"]

mod chrome;
mod dados;
mod extensoes;
mod extras;
mod padrao;
mod pdf;
mod rapido;
mod senhas;
mod sincronia;
mod texto;
mod traducao;
mod liq;
mod ui;
mod web;
mod webapp;

use std::collections::HashMap;

use comum::app2d::{self, *};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::Controls::MARGINS;
use comum::windows::Win32::UI::HiDpi::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use texto::t;
use webview2_com::Microsoft::Web::WebView2::Win32::*;

pub const WM_WEB: u32 = WM_APP + 40;
pub const WM_CMD: u32 = WM_APP + 41;
const WM_FIELDLOST: u32 = WM_APP + 77;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tema {
    Sequoia,
    Tahoe,
    Golden,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vista {
    Pagina,
    VisaoAbas,
    Ajustes,
    Historico,
    /// Bookmarks > Edit Bookmarks
    Favoritos,
    /// Anotar e assinar PDF (pdf.rs)
    Pdf,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Secao {
    Abas,
    Grupos,
    Favoritos,
    Leitura,
    Historico,
}

#[derive(Default)]
pub struct Aba {
    pub id: u32,
    pub url: String,
    pub titulo: String,
    pub ctl: Option<ICoreWebView2Controller>,
    pub wv: Option<ICoreWebView2>,
    pub criando: bool,
    pub carregando: bool,
    pub voltar: bool,
    pub avancar: bool,
    /// mostrando a Página Inicial (sem página carregada)
    pub inicio: bool,
    pub icone: Option<Vec<u8>>,
    pub miniatura: Option<Vec<u8>>,
    pub cor: Option<Cor>,
    pub zoom: f64,
    pub leitor: bool,
    pub pendente: Option<String>,
    /// tocando som / muda (o alto-falante na aba)
    pub som: bool,
    pub mudo: bool,
    /// aba fixada: só o ícone, à esquerda, abre em toda janela nova
    pub fixada: bool,
    /// o idioma da página (lang do <html>) e a tradução dela (traducao::NADA, OFERECIDA...)
    pub idioma: String,
    pub traducao: u8,
    /// Economia de memória: quando a aba foi vista pela última vez (tick) e se está suspensa
    pub visto: u32,
    pub suspensa: bool,
    /// Visualizar > Aumentar o Texto (1 = normal; 0 = nunca mexido)
    pub escala_texto: f64,
    /// Containers (como os do Firefox): a aba numa identidade com cookies próprios ("" = a do perfil)
    pub container: String,
}

pub struct Download {
    pub op: Option<ICoreWebView2DownloadOperation>,
    pub caminho: String,
    pub recebido: i64,
    pub total: i64,
    /// 0 baixando, 1 pronto, 2 interrompido
    pub estado: i32,
    pub pausado: bool,
}

#[derive(Default)]
pub struct Busca {
    pub texto: String,
    pub total: i32,
    pub atual: i32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    /// o botão de Ajustes (engrenagem) da barra de ferramentas
    Ajustes,
    Fechar,
    Minimizar,
    Ampliar,
    Lateral,
    Grupos,
    Voltar,
    Avancar,
    Endereco,
    MenuPagina,
    Recarregar,
    Compartilhar,
    NovaAba,
    VisaoAbas,
    Downloads,
    Aba(usize),
    FecharAba(usize),
    Link(u8, usize),
    Secao(Secao),
    Personalizar,
    BuscaAnterior,
    BuscaProxima,
    BuscaFim,
    BuscaCampo,
    Ajuste(u16),
    Perfil,
    PadraoNavegador,
    LimparHistorico,
    /// a aba dos Ajustes (Geral, Abas, Busca...)
    PainelAjustes(u8),
    /// botão de extensão na barra (índice em a().extensoes)
    Extensao(usize),
    /// faixa da Chrome Web Store: instalar a extensão da página
    InstalarExt,
    Som(usize),
    Sugestao(usize),
    /// uma pasta de favoritos (abre o menu com os itens)
    Pasta(usize),
    /// o campo de busca do Histórico
    BuscaHistorico,
    /// a faixa de tradução: traduzir, mostrar o original, fechar
    Traduzir,
    MostrarOriginal,
    FecharTraducao,
    /// o painel "Salvar senha?" (com as animações líquidas)
    SenhaSalvar,
    SenhaAgoraNao,
    SenhaNunca,
    /// os botões do PDF (ferramentas, cores, desfazer, salvar, o quadro da assinatura)
    Pdf(u8),
    /// os painéis de vidro (QR, Resumo, Tarefas): fechar (clique fora), copiar o resumo, encerrar um processo
    FecharSobre,
    CopiarResumo,
    EncerrarProcesso(u32),
    /// Visão Geral das Abas > Buscar nas Abas
    BuscaAbas,
    /// abrir a janela pop-up que foi bloqueada
    AbrirPopup,
    /// trocar para o grupo de abas (índice; usize::MAX = sem grupo)
    Grupo(usize),
    /// Editar Favoritos: (operação, índice) 0 abrir, 1 renomear, 2 mover, 3 apagar, 4 subir
    Fav(u8, usize),
    /// Editar Favoritos: 0 pasta nova, 1 importar, 2 exportar, 1000+k renomear a pasta k, 2000+k apagar
    FavGeral(u16),
    Nada,
}

pub struct App {
    pub hwnd: HWND,
    pub tema: Tema,
    pub abas: Vec<Aba>,
    pub atual: usize,
    prox_id: u32,
    pub fechadas: Vec<String>,
    pub ajustes: dados::Ajustes,
    pub privado: bool,
    pub perfil: String,
    pub secao: Secao,
    /// a seção da barra lateral está aberta (clicar nela de novo recolhe)
    pub secao_aberta: bool,
    pub vista: Vista,
    pub busca: Option<Busca>,
    pub hits: Vec<(RectF, Acao)>,
    pub mouse: (f32, f32),
    pub ativo: bool,
    pub luzes: bool,
    pub tf: HashMap<&'static str, IDWriteTextFormat>,
    pub env: Option<ICoreWebView2Environment>,
    pub erro_motor: bool,
    pub downloads: Vec<Download>,
    pub favoritos: Vec<dados::Link>,
    pub leitura: Vec<dados::Link>,
    pub historico: Vec<dados::Link>,
    pub bitmaps: HashMap<(u32, u8), (usize, usize, ID2D1Bitmap)>,
    pub icones_dom: HashMap<String, Vec<u8>>,
    pub rolagem: f32,
    pub rolagem_total: f32,
    pub filtro: String,
    pub hmenu: HMENU,
    pub editando: bool,
    /// tela cheia de verdade (View > Enter Full Screen): a barra some e volta com o mouse no alto
    pub tela_cheia: bool,
    pub barra_revelada: bool,
    /// um vídeo da página pediu tela cheia (e se fomos nós que entramos em tela cheia por ele)
    pub video_cheio: bool,
    /// a aba que pôs o vídeo em tela cheia (só ela pode tirar)
    pub video_cheio_aba: u32,
    pub cheia_pelo_video: bool,
    pub posicao_antes: WINDOWPLACEMENT,
    /// sugestões do campo de endereço e a selecionada (-1: nenhuma)
    pub sugestoes: Vec<ui::Sugestao>,
    pub sug_sel: i32,
    /// arrastando uma aba (índice atual dela)
    pub arrastando: Option<usize>,
    pub fechadas_titulos: Vec<String>,
    /// extensões do perfil (o motor diz quais; o resto vem do manifest)
    pub extensoes: Vec<extensoes::Ext>,
    pub ext_carregadas: bool,
    /// ids da loja sendo baixados e o último erro
    pub instalando: Vec<String>,
    pub aviso_ext: String,
    /// a aba dos Ajustes: 0 Geral, 1 Abas, 2 Busca, 3 Privacidade, 4 Perfis, 5 Extensões, 6 Sincronização, 7 Avançado
    pub painel: u8,
    pub chrome_perfis: Vec<chrome::PerfilChrome>,
    pub aviso_import: String,
    /// Sincronizar entre computadores: quando foi a última vez
    pub aviso_sync: String,
    /// até quando (GetTickCount) ignorar abas novas pedidas logo depois de instalar extensões importadas
    pub silencio_ate: u32,
    /// a última janela pop-up bloqueada (o campo mostra o aviso; clicar abre)
    pub popup_bloqueado: String,
    /// o Grupo de Abas desta janela ("" = sem grupo)
    pub grupo: String,
    /// Divisão de tela: a outra aba à vista e se ela é o painel lateral estreito (true) ou a metade da página
    pub dividida: Option<(u32, bool)>,
    /// os painéis de vidro sobre a página (QR, Resumo, Gerenciador de Tarefas): aberto, esperando a foto, sem a foto
    pub sobre: Option<extras::Sobre>,
    pub sobre_espera: Option<(u32, extras::Sobre)>,
    pub sobre_sem_foto: bool,
    /// o pedido de salvar senha aberto no painel de vidro: (site, usuário, senha)
    pub senha_pedido: Option<(String, String, String)>,
    /// o pedido esperando a foto da página (aba): o painel abre quando ela chega, para a página não sumir antes
    pub senha_espera: Option<(u32, (String, String, String))>,
    /// o painel abriu sem a foto (ela não chegou a tempo): a página fica à vista, com um buraco onde está o painel
    pub senha_sem_foto: bool,
    /// web app (Arquivo > Adicionar ao Dock, `--app <endereço>`): a janela só do site, sem abas nem campo; "" = normal
    pub app_web: String,
    /// as abas "sem grupo" desta janela enquanto ela mostra um grupo. Ficam na memória da janela: no arquivo
    /// do perfil, a última janela a fechar apagava as das outras
    pub sem_grupo: Vec<String>,
    /// as fixadas como estavam no arquivo da última vez que esta janela leu ou gravou
    pub fixadas_lidas: Vec<String>,
    /// rolagem da barra de abas (muitas abas)
    pub rolagem_abas: f32,
}
static A: Global<Option<App>> = Global::new(None);
pub fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
impl App {
    pub fn aba(&self, id: u32) -> Option<&Aba> {
        self.abas.iter().find(|t| t.id == id)
    }
    pub fn aba_mut(&mut self, id: u32) -> Option<&mut Aba> {
        self.abas.iter_mut().find(|t| t.id == id)
    }
    pub fn cur(&mut self) -> &mut Aba {
        let i = self.atual.min(self.abas.len().saturating_sub(1));
        &mut self.abas[i]
    }
    /// o ProfileName do WebView2: cada perfil do Safari tem cookies e dados próprios
    pub fn perfil_motor(&self) -> String {
        let mut p: String = self.perfil.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        // nome só com ASCII: o mesmo nome de sempre (quem já usa o perfil não perde login nem cookies).
        // Com acento ou outro alfabeto ("José", "工作") o filtro juntava perfis diferentes (até no "Personal"):
        // entra um código do nome inteiro (FNV-1a), que o motor aceita (letras e dígitos, até 64)
        if !self.perfil.is_ascii() {
            let mut h: u32 = 0x811c_9dc5;
            for b in self.perfil.bytes() {
                h = (h ^ b as u32).wrapping_mul(0x0100_0193);
            }
            p.truncate(40);
            p.push_str(&format!("x{h:08x}"));
        }
        if p.is_empty() {
            "Personal".into()
        } else {
            p
        }
    }
}
pub fn tf(n: &str) -> &'static IDWriteTextFormat {
    &a().tf[n]
}
pub fn escuro() -> bool {
    app2d::dark()
}
pub fn invalidar() {
    app2d::invalidate();
}

// ------------------------------------------------------------------ tema
fn tema_atual() -> Tema {
    let s = semaforo::ler(false);
    if s.liquid && s.aqua {
        Tema::Golden
    } else if s.liquid {
        Tema::Tahoe
    } else {
        Tema::Sequoia
    }
}

// ------------------------------------------------------------------ abas
pub fn nova_aba(url: Option<&str>, ir: bool) -> usize {
    // Ajustes > Geral: janelas e abas novas abrem com a página inicial escolhida
    let home = a().ajustes.homepage.clone();
    let url = if url.is_none() && a().ajustes.abrir_aba == "home" && !home.is_empty() && !app2d::modo_foto() { Some(home.as_str()) } else { url };
    let id = a().prox_id;
    a().prox_id += 1;
    let mut t = Aba { id, inicio: url.is_none(), zoom: a().ajustes.zoom, ..Default::default() };
    if let Some(u) = url {
        t.url = u.to_string();
        t.pendente = Some(u.to_string());
        t.carregando = true;
    }
    let fix = a().abas.iter().take_while(|t| t.fixada).count();
    let i = if a().abas.is_empty() { 0 } else { (a().atual + 1).max(fix) };
    let i = i.min(a().abas.len());
    a().abas.insert(i, t);
    if url.is_some() {
        web::criar(id);
    }
    if ir {
        mostrar_aba(i);
    }
    reconstruir_menu();
    i
}

/// o campo de endereço aberto é da aba que saiu: fecha sem navegar (como o Esc). Senão a aba que volta aparecia com
/// o campo vazio e o cursor piscando, sem o endereço dela (fechar a aba nova da Página Inicial)
fn fechar_edicao() {
    if a().editando {
        ui::fechar_campo(0);
        if !app2d::s().field.h.0.is_null() {
            field_close();
        }
        a().editando = false;
    }
}

pub fn mostrar_aba(i: usize) {
    if i >= a().abas.len() {
        return;
    }
    let antes = a().atual;
    if i != antes {
        fechar_edicao();
    }
    if let Some(t) = a().abas.get(antes) {
        if let (Some(wv), false) = (t.wv.clone(), t.inicio) {
            web::capturar(t.id, &wv);
        }
    }
    // Tela dividida: a outra aba da divisão troca de lugar com a atual; uma terceira aba desfaz a divisão
    if let Some((outra, painel)) = a().dividida {
        if a().abas[i].id == outra {
            let id_antes = a().abas.get(antes).map(|t| t.id).unwrap_or(0);
            a().dividida = Some((id_antes, painel));
        } else if i != antes {
            a().dividida = None;
        }
    }
    // Picture in Picture automático: o vídeo da aba que sai continua numa janelinha; a que volta sai dela
    if i != antes && a().vista == Vista::Pagina {
        if let Some(t) = a().abas.get(antes) {
            extras::pip_ao_sair(t);
        }
        extras::pip_ao_voltar(&a().abas[i]);
    }
    a().atual = i;
    a().vista = Vista::Pagina;
    // a barra de busca é da aba que saiu: fecha também o campo dela (senão ele fica solto na tela)
    if a().busca.take().is_some() {
        field_close();
    }
    posicionar();
    invalidar();
}

pub fn fechar_aba(i: usize) {
    if i >= a().abas.len() {
        return;
    }
    let t = a().abas.remove(i);
    // a aba fechada estava na tela dividida (de um lado ou do outro): a divisão acaba
    if a().dividida.is_some_and(|d| d.0 == t.id) || (a().dividida.is_some() && a().atual == i) {
        a().dividida = None;
    }
    if !t.url.is_empty() && !a().privado {
        a().fechadas.push(t.url.clone());
        a().fechadas_titulos.push(if t.titulo.is_empty() { dados::dominio(&t.url) } else { t.titulo.clone() });
    }
    if t.fixada {
        salvar_fixadas();
    }
    if let Some(c) = &t.ctl {
        web::fechar(c);
    }
    a().bitmaps.retain(|k, _| k.0 != t.id);
    // a aba do vídeo em tela cheia fechou: o evento de saída dela nunca vai chegar
    if a().video_cheio && a().video_cheio_aba == t.id {
        a().video_cheio = false;
        a().video_cheio_aba = 0;
        if std::mem::take(&mut a().cheia_pelo_video) && !a().abas.is_empty() {
            tela_cheia(false);
        }
    }
    if a().abas.is_empty() {
        unsafe {
            let _ = DestroyWindow(a().hwnd);
        }
        return;
    }
    let era_atual = a().atual == i;
    if era_atual {
        fechar_edicao();
    }
    if a().atual >= i && a().atual > 0 {
        a().atual -= 1;
    }
    a().atual = a().atual.min(a().abas.len() - 1);
    if era_atual {
        mostrar_aba(a().atual);
    } else {
        // fechar uma aba de fundo (pelo X dela, pela Visão de Abas ou pelo window.close() da página) não tira
        // o usuário de onde ele está: a vista, a busca e a aba da frente ficam como estão
        posicionar();
        invalidar();
    }
    reconstruir_menu();
}

/// abre o endereço (ou a busca) na aba atual
pub fn ir_para(texto: &str) {
    let url = dados::para_url(texto, &a().ajustes.motor);
    if url.is_empty() {
        return;
    }
    let t = a().cur();
    t.inicio = false;
    t.url = url.clone();
    t.carregando = true;
    t.leitor = false;
    if let Some(wv) = t.wv.clone() {
        web::navegar_wv(&wv, &url);
    } else {
        t.pendente = Some(url);
        let id = t.id;
        web::criar(id);
    }
    a().vista = Vista::Pagina;
    posicionar();
    invalidar();
}

/// o retângulo da página (DIP) e as bordas da janela-filha do WebView2
pub fn posicionar() {
    let l = ui::layout();
    let s_ = sc();
    // no modo --foto a janela fica escondida, mas o controlador continua "visível" para o Chromium desenhar a
    // página (a imagem vem do DevTools e é pintada no lugar da janela-filha)
    // a janela do motor some enquanto algo do Safari fica por cima da página (sugestões, o painel de senha, o zoom da
    // aba): no lugar dela vai a foto da página
    let mostra_web = a().vista == Vista::Pagina && a().sugestoes.is_empty() && !pagina_coberta();
    let atual = a().atual;
    // Tela dividida: a aba atual numa área e a outra na outra
    // a barra lateral fechando: a página já ocupa o lugar final (o painel sai deslizando por cima dela); abrindo, a
    // página fica como estava e só encolhe no fim
    let fechando_lateral = ui::anim_rodando("lateral") && !a().ajustes.barra_lateral;
    let pagina_l = if fechando_lateral && !a().ajustes.lateral_sobre { rf(0.0, l.pagina.top, l.pagina.right, l.pagina.bottom) } else { l.pagina };
    let (area_atual, area_outra) = areas_divididas(pagina_l);
    let outra = a().dividida.map(|d| d.0);
    for (i, t) in a().abas.iter_mut().enumerate() {
        let e_outra = Some(t.id) == outra && area_outra.is_some();
        let vis = (mostra_web && (i == atual || e_outra) && !t.inicio) || (app2d::modo_foto() && !t.inicio && i == atual);
        // Economia de memória: a aba à vista pede memória normal; as escondidas, pouca
        extras::nivel_de_memoria(t, vis);
        let Some(c) = &t.ctl else { continue };
        let area = if e_outra { area_outra.unwrap_or(area_atual) } else { area_atual };
        // a barra lateral animando: a página fica onde está e muda de tamanho uma vez no fim (ui::tique_anim)
        let segura = vis && ui::anim_rodando("lateral") && !fechando_lateral && c_ja_posta(t.id);
        unsafe {
            if vis && !segura {
                // com cantos: a página fica 1 px (2 no escuro) para dentro, deixando o fio da borda da janela à vista
                let k = margem_borda();
                let w = (l.w * s_).round() as i32;
                let hh = (l.h * s_).round() as i32;
                let mut r = RECT {
                    left: (area.left * s_).round() as i32,
                    top: (area.top * s_).round() as i32,
                    right: (area.right * s_).round() as i32,
                    bottom: (area.bottom * s_).round() as i32,
                };
                r.left = r.left.max(k);
                r.right = r.right.min(w - k);
                r.bottom = r.bottom.min(hh - k);
                let _ = c.SetBounds(r);
                if i == atual {
                    let s = s_.max(0.01);
                    *PAGINA_POSTA.lock().unwrap_or_else(|e| e.into_inner()) = (t.id, rf(r.left as f32 / s, r.top as f32 / s, r.right as f32 / s, r.bottom as f32 / s));
                }
            }
            let _ = c.SetIsVisible(vis);
            if i == atual {
                WEB_VISIVEL.store(vis, std::sync::atomic::Ordering::Relaxed);
                // no safari.log só quando muda: os limites e a visibilidade da aba atual e por que ela está escondida
                let mut b = RECT::default();
                let _ = c.Bounds(&mut b);
                let mut v = BOOL(0);
                let _ = c.IsVisible(&mut v);
                let estado = format!(
                    "aba atual {} ({}): visível={} limites=({},{} {}x{}) vista={:?} sugestões={} coberta={} início={} janela={}x{}",
                    t.id, i, v.as_bool(), b.left, b.top, b.right - b.left, b.bottom - b.top, a_vista(), a_sugestoes(), pagina_coberta_motivo(), t.inicio, l.w as i32, l.h as i32
                );
                static ULTIMO: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
                if let Ok(mut u) = ULTIMO.lock() {
                    if *u != estado {
                        log(&estado);
                        *u = estado;
                    }
                }
            }
        }
    }
    recortar_paginas();
    // o motor move a janela dele depois (SetBounds é assíncrono): o recorte arredondado é refeito logo em seguida, senão
    // ficava na posição antiga e o canto da página aparecia quadrado
    unsafe {
        SetTimer(a().hwnd, 14, 80, None);
        // a barra lateral sobre a página: a foto embaixo do vidro é renovada enquanto ela está aberta
        if ui::lateral_sobre_aberta().is_some() {
            SetTimer(a().hwnd, 15, 700, None);
        } else {
            let _ = KillTimer(a().hwnd, 15);
        }
    }
}
/// onde a janela do motor da aba atual foi posta por último (aba, retângulo em DIPs)
static PAGINA_POSTA: std::sync::Mutex<(u32, RectF)> = std::sync::Mutex::new((0, RectF { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 }));
pub fn pagina_posta() -> RectF {
    let p = PAGINA_POSTA.lock().map(|p| *p).unwrap_or((0, rf(0.0, 0.0, 0.0, 0.0)));
    if p.0 == a().cur().id { p.1 } else { rf(0.0, 0.0, 0.0, 0.0) }
}
fn c_ja_posta(id: u32) -> bool {
    PAGINA_POSTA.lock().map(|p| p.0 == id && p.1.right > p.1.left).unwrap_or(false)
}
/// a janela do motor da aba atual está à vista (o desenho só abre a área da página quando ela está lá embaixo:
/// aberta sem ela, aparecia o que está atrás da janela por um quadro ao trocar de vista)
static WEB_VISIVEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn web_visivel() -> bool {
    WEB_VISIVEL.load(std::sync::atomic::Ordering::Relaxed)
}
fn a_vista() -> Vista {
    a().vista
}
fn a_sugestoes() -> usize {
    a().sugestoes.len()
}
/// por que a página está coberta (para o log): "não" ou os motivos
fn pagina_coberta_motivo() -> String {
    let mut m = Vec::new();
    if a().senha_pedido.is_some() && !a().senha_sem_foto {
        m.push("senha");
    }
    if a().sobre.is_some() && !a().sobre_sem_foto {
        m.push("painel");
    }
    if liq::senha_fechando() {
        m.push("senha fechando");
    }
    if liq::zoom_ativo() {
        m.push("zoom da aba");
    }
    if m.is_empty() { "não".into() } else { m.join("+") }
}

/// o painel de senha, um painel de vidro (QR, Resumo, Tarefas) ou o zoom da aba estão por cima da página
pub fn pagina_coberta() -> bool {
    (a().senha_pedido.is_some() && !a().senha_sem_foto) || (a().sobre.is_some() && !a().sobre_sem_foto) || liq::senha_fechando() || liq::zoom_ativo()
}
/// abre um painel de vidro sobre a página: com a foto da página no lugar dela (tirada antes; se não chegar em 300 ms,
/// o painel abre mesmo assim num buraco da janela do motor, como o de salvar senha)
pub fn abrir_sobre(s: extras::Sobre) {
    if a().vista == Vista::Pagina && !a().cur().inicio {
        if let Some(wv) = wv_atual() {
            let id = a().cur().id;
            a().sobre_espera = Some((id, s));
            web::capturar(id, &wv);
            unsafe {
                SetTimer(a().hwnd, 12, 300, None);
            }
            return;
        }
    }
    a().sobre_sem_foto = false;
    a().sobre = Some(s);
    posicionar();
    invalidar();
}
pub fn fechar_sobre() {
    // fechar o painel cancela o resumo em andamento (o CLI é encerrado)
    extras::cancelar_resumo();
    a().sobre = None;
    a().sobre_espera = None;
    a().sobre_sem_foto = false;
    posicionar();
    invalidar();
}

// ------------------------------------------------------------------ Containers
/// as identidades (nome, cor) de "Nova Aba em Container" (cada uma com cookies e logins próprios)
pub const CONTAINERS: [(&str, (u8, u8, u8)); 5] = [("Personal", (0, 122, 255)), ("Work", (255, 149, 0)), ("Banking", (52, 199, 89)), ("Shopping", (255, 45, 85)), ("Social", (175, 82, 222))];
pub fn cor_container(nome: &str) -> Option<Cor> {
    CONTAINERS.iter().find(|c| c.0 == nome).map(|c| rgb(c.1 .0 as i32, c.1 .1 as i32, c.1 .2 as i32, 1.0))
}
/// uma aba nova no container `nome` (o motor da aba usa um perfil próprio do container)
pub fn nova_aba_em_container(url: Option<&str>, nome: &str) {
    if a().privado {
        nova_aba(url, true);
        return;
    }
    // a aba nasce sem motor (página inicial) e ganha o container antes de criar o dela
    let i = nova_aba(None, true);
    a().abas[i].container = nome.to_string();
    if let Some(u) = url {
        let t = &mut a().abas[i];
        t.inicio = false;
        t.url = u.to_string();
        t.pendente = Some(u.to_string());
        t.carregando = true;
        web::criar(t.id);
    } else {
        editar_endereco();
    }
    invalidar();
}

// ------------------------------------------------------------------ Divisão de tela
/// Janela > Abrir em Tela Dividida (metade) ou no Painel Lateral (estreito, à direita): a aba `i` com a vizinha (ou
/// uma cópia dela, se for a única). De novo = fecha a divisão
pub fn dividir(i: usize, painel: bool) {
    if a().dividida.is_some() {
        a().dividida = None;
        posicionar();
        invalidar();
        return;
    }
    if i >= a().abas.len() || a().abas[i].inicio {
        return;
    }
    let esta = a().abas[i].id;
    let outra = if i + 1 < a().abas.len() && !a().abas[i + 1].inicio {
        a().abas[i + 1].id
    } else if i > 0 && !a().abas[i - 1].inicio {
        a().abas[i - 1].id
    } else {
        let u = a().abas[i].url.clone();
        let k = nova_aba(Some(&u), false);
        a().abas[k].id
    };
    a().atual = a().abas.iter().position(|t| t.id == esta).unwrap_or(0);
    a().dividida = Some((outra, painel));
    posicionar();
    invalidar();
}
/// as duas áreas da página com a tela dividida: (a da aba atual, a da outra)
pub fn areas_divididas(p: RectF) -> (RectF, Option<RectF>) {
    let Some((outra, painel)) = a().dividida else { return (p, None) };
    let Some(j) = a().abas.iter().position(|t| t.id == outra) else { return (p, None) };
    if painel {
        let w = 380.0f32.min((p.right - p.left) * 0.45);
        return (rf(p.left, p.top, p.right - w - 6.0, p.bottom), Some(rf(p.right - w, p.top, p.right, p.bottom)));
    }
    let meio = (p.left + p.right) / 2.0;
    let (esq, dir) = (rf(p.left, p.top, meio - 3.0, p.bottom), rf(meio + 3.0, p.top, p.right, p.bottom));
    // na metade, a ordem das abas decide o lado
    if j > a().atual {
        (esq, Some(dir))
    } else {
        (dir, Some(esq))
    }
}
/// fecha o painel de senha (a forma volta para o campo com as animações líquidas)
fn fechar_pedido_senha() {
    a().senha_pedido = None;
    // sem a foto a página está à vista: fecha direto (a forma voltando ficaria atrás da página)
    if !std::mem::take(&mut a().senha_sem_foto) {
        liq::senha_fechar(ui::ret_senha());
    }
    posicionar();
    invalidar();
}

/// quantos px a página fica para dentro da borda da janela (0 ampliada/tela cheia)
pub fn margem_borda() -> i32 {
    let h = a().hwnd;
    if h.0.is_null() || app2d::modo_foto() || a().tela_cheia || unsafe { IsZoomed(h).as_bool() } {
        0
    } else if escuro() {
        2
    } else {
        1
    }
}

/// as janelas-filhas do WebView2 (a página) ganham o mesmo canto da janela por dentro do fio: sem isso, nos cantos de
/// baixo a página cobria a borda e a curva ficava serrilhada
pub fn recortar_paginas() {
    let h = a().hwnd;
    if h.0.is_null() || app2d::modo_foto() {
        return;
    }
    let k = margem_borda();
    unsafe {
        let mut wr = RECT::default();
        let _ = GetClientRect(h, &mut wr);
        let raio = ((ui::raio_janela() * sc()).round() as i32 - k).max(0);
        // o painel de senha aberto sem a foto da página: um buraco nela, onde ele fica (px da janela)
        let s_ = sc();
        // a barra lateral sobre a página: a janela do motor não fica embaixo dela (os cliques são da barra)
        // (só com a barra parada: animando, o painel é desenhado por cima da página e o recorte no lugar antigo
        // aparecia como um retângulo preto)
        let buraco_lateral = ui::lateral_sobre_aberta().filter(|_| !ui::anim_rodando("lateral")).map(|r| RECT { left: (r.left * s_) as i32, top: (r.top * s_) as i32, right: (r.right * s_).ceil() as i32 + 1, bottom: (r.bottom * s_).ceil() as i32 });
        let buraco = if (a().senha_pedido.is_some() && a().senha_sem_foto) || (a().sobre.is_some() && a().sobre_sem_foto) {
            let r = if a().sobre.is_some() && a().sobre_sem_foto { ui::ret_sobre() } else { ui::ret_senha() };
            (r.right > r.left).then(|| RECT { left: (r.left * s_) as i32, top: (r.top * s_) as i32, right: (r.right * s_).ceil() as i32, bottom: (r.bottom * s_).ceil() as i32 })
        } else {
            None
        };
        let mut f = GetWindow(h, GW_CHILD).unwrap_or_default();
        while !f.0.is_null() {
            // só as do motor: o campo de endereço também é janela-filha (recortado, ele sumia)
            let mut cls = [0u16; 64];
            let n = GetClassNameW(f, &mut cls);
            if String::from_utf16_lossy(&cls[..n.max(0) as usize]).starts_with("Chrome_WidgetWin") {
                if k == 0 && buraco.is_none() && buraco_lateral.is_none() {
                    let _ = SetWindowRgn(f, None, true);
                } else {
                    let mut cr = RECT::default();
                    let _ = GetWindowRect(f, &mut cr);
                    let mut pt0 = POINT { x: cr.left, y: cr.top };
                    let _ = ScreenToClient(h, &mut pt0);
                    let rg = if k == 0 {
                        CreateRectRgn(0, 0, cr.right - cr.left, cr.bottom - cr.top)
                    } else {
                        let rg = regiao_squircle(wr.right - 2 * k, wr.bottom - 2 * k, raio);
                        let _ = OffsetRgn(rg, k - pt0.x, k - pt0.y);
                        rg
                    };
                    for b in buraco.iter().chain(buraco_lateral.iter()) {
                        let fura = CreateRectRgn(b.left - pt0.x, b.top - pt0.y, b.right - pt0.x, b.bottom - pt0.y);
                        let _ = CombineRgn(rg, rg, fura, RGN_DIFF);
                        let _ = DeleteObject(fura);
                    }
                    let _ = SetWindowRgn(f, rg, true);
                }
            }
            f = GetWindow(f, GW_HWNDNEXT).unwrap_or_default();
        }
    }
}

// ------------------------------------------------------------------ comandos (menus, atalhos, botões)
pub mod cmd {
    pub const NOVA_JANELA: u16 = 100;
    pub const JANELA_PRIVADA: u16 = 101;
    pub const NOVA_ABA: u16 = 102;
    pub const ABRIR_LOCAL: u16 = 103;
    pub const FECHAR_ABA: u16 = 104;
    pub const FECHAR_JANELA: u16 = 105;
    pub const IMPRIMIR: u16 = 107;
    pub const COMPARTILHAR: u16 = 108;
    pub const REABRIR: u16 = 109;
    pub const ABRIR_ARQUIVO: u16 = 110;
    pub const EXPORTAR_PDF: u16 = 111;
    pub const DESFAZER: u16 = 200;
    pub const REFAZER: u16 = 201;
    pub const RECORTAR: u16 = 202;
    pub const COPIAR: u16 = 203;
    pub const COLAR: u16 = 204;
    pub const TUDO: u16 = 205;
    pub const BUSCAR: u16 = 210;
    pub const BUSCAR_PROX: u16 = 211;
    pub const BUSCAR_ANT: u16 = 212;
    pub const LATERAL: u16 = 301;
    pub const VISAO_ABAS: u16 = 302;
    pub const LEITOR: u16 = 303;
    pub const ZOOM_MAIS: u16 = 304;
    pub const ZOOM_MENOS: u16 = 305;
    pub const ZOOM_REAL: u16 = 306;
    pub const RECARREGAR: u16 = 307;
    pub const PARAR: u16 = 308;
    pub const BARRA_FAVORITOS: u16 = 309;
    pub const SEMPRE_ABAS: u16 = 310;
    pub const TELA_CHEIA: u16 = 311;
    pub const DOWNLOADS: u16 = 312;
    pub const LAYOUT_COMPACTO: u16 = 313;
    pub const CODIGO: u16 = 314;
    pub const RECARREGAR_LIMPO: u16 = 315;
    pub const TRADUZIR: u16 = 316;
    pub const ADD_DOCK: u16 = 318;
    pub const CAPTURA_PAGINA: u16 = 319;
    pub const QR_CODE: u16 = 320;
    pub const RESUMO: u16 = 321;
    pub const DIVIDIR: u16 = 322;
    pub const GERENCIADOR: u16 = 323;
    pub const LEGENDAS: u16 = 324;
    pub const TEXTO_MAIOR: u16 = 325;
    pub const TEXTO_MENOR: u16 = 326;
    pub const TEXTO_NORMAL: u16 = 327;
    pub const PAINEL_LATERAL: u16 = 328;
    pub const PAUSAR_MIDIA: u16 = 329;
    pub const PDF_ABRIR: u16 = 330;
    pub const PDF_ANOTAR: u16 = 331;
    pub const BOTAO_AJUSTES: u16 = 332;
    pub const COLAR_ESTILO: u16 = 206;
    pub const ABA_SOM: u16 = 3200; // 3200..3219: Janela > Abas Tocando Som
    pub const CONTAINER: u16 = 3300; // 3300..3309: Arquivo > Nova Aba em Container
    pub const DESTAQUE_ITEM: u16 = 3400; // 3400..3429: Favoritos > Destaques
    pub const VOLTAR: u16 = 401;
    pub const AVANCAR: u16 = 402;
    pub const INICIO: u16 = 403;
    pub const HISTORICO: u16 = 404;
    pub const LIMPAR_HIST: u16 = 405;
    pub const HIST_ITEM: u16 = 420; // 420..449
    pub const ADD_FAVORITO: u16 = 501;
    pub const ADD_LEITURA: u16 = 502;
    pub const VER_FAVORITOS: u16 = 503;
    pub const VER_LEITURA: u16 = 504;
    pub const FAV_ITEM: u16 = 2000; // 2000..2999
    pub const JUNTAR: u16 = 806;
    pub const JANELA_ITEM: u16 = 3000; // 3000..3019
    pub const EDITAR_FAVORITOS: u16 = 505;
    pub const IMPORTAR_HTML: u16 = 506;
    pub const EXPORTAR_HTML: u16 = 507;
    pub const FAVORITAR_ABAS: u16 = 508;
    pub const ABA_ANT: u16 = 601;
    pub const ABA_PROX: u16 = 602;
    pub const ABA_N: u16 = 610; // 610..618 (Ctrl+1..9)
    pub const ABA_ITEM: u16 = 630; // 630..699
    pub const AJUDA: u16 = 701;
    pub const AJUSTES: u16 = 702;
    pub const PADRAO: u16 = 703;
    pub const MINIMIZAR: u16 = 801;
    pub const AMPLIAR: u16 = 802;
    pub const FIXAR_ABA: u16 = 803;
    pub const MUDO_ABA: u16 = 804;
    pub const MOVER_ABA: u16 = 805;
    pub const INSPETOR: u16 = 810;
    pub const LIMPAR_CACHE: u16 = 811;
    pub const SESSAO: u16 = 820;
    pub const IMPORTAR_CHROME: u16 = 821;
    pub const SINCRONIZAR: u16 = 822;
    pub const EXTENSOES: u16 = 823;
    pub const FECHADA_ITEM: u16 = 830; // 830..849
    pub const ABA_REMOTA: u16 = 3100; // 3100..3199: Histórico > Abas de Outros Computadores
    pub const SYNC_AGORA: u16 = 850;
}

pub fn ctrl_pressionado() -> bool {
    ctrl()
}
// GetAsyncKeyState: com o foco na página (janela do motor) o estado do teclado desta thread (GetKeyState) não via o
// Ctrl, e os atalhos do Safari não funcionavam com a página em foco
fn tecla(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000) != 0 }
}
fn ctrl() -> bool {
    tecla(VK_CONTROL)
}
fn shift() -> bool {
    tecla(VK_SHIFT)
}
fn alt() -> bool {
    tecla(VK_MENU)
}
/// AltGr (teclados ABNT2, alemão, polonês...) chega como Ctrl+Alt: com ele apertado a tecla é um caractere
/// (? ° { [ ] }), nunca um atalho
pub fn altgr() -> bool {
    tecla(VK_RMENU)
}

/// a tecla vira comando (o ⌘ do Mac é o Ctrl aqui)
pub fn atalho(vk: u16) -> Option<u16> {
    use cmd::*;
    let (c, s, al) = (ctrl(), shift(), alt());
    if vk == VK_F5.0 {
        // Ctrl+F5 / Shift+F5: recarregar sem o cache (como no Chrome e no Edge)
        return Some(if c || s { RECARREGAR_LIMPO } else { RECARREGAR });
    }
    // as teclas que todo navegador do Windows tem: F12 (Inspetor), F3 / Shift+F3 (buscar de novo), Alt+Home (início)
    // Shift+Esc: o Gerenciador de Tarefas do navegador (como no Chrome)
    if vk == VK_ESCAPE.0 && s && !c && !al {
        return Some(GERENCIADOR);
    }
    if vk == VK_F12.0 {
        return Some(INSPETOR);
    }
    if vk == VK_F3.0 && a().busca.is_some() {
        return Some(if s { BUSCAR_ANT } else { BUSCAR_PROX });
    }
    if al && !c && vk == VK_HOME.0 {
        return Some(INICIO);
    }
    if vk == VK_F11.0 {
        return Some(TELA_CHEIA);
    }
    if vk == VK_ESCAPE.0 && a().tela_cheia && !a().video_cheio && a().busca.is_none() && !a().editando {
        return Some(TELA_CHEIA);
    }
    if vk == VK_F6.0 {
        return Some(ABRIR_LOCAL);
    }
    if al && !c && vk == VK_LEFT.0 {
        return Some(VOLTAR);
    }
    if al && !c && vk == VK_RIGHT.0 {
        return Some(AVANCAR);
    }
    if vk == VK_ESCAPE.0 && a().busca.is_some() {
        return Some(BUSCAR);
    }
    if !c || altgr() {
        return None;
    }
    if vk == VK_TAB.0 {
        return Some(if s { ABA_ANT } else { ABA_PROX });
    }
    // Ctrl+PageUp / PageDown: aba anterior / seguinte; Ctrl+Shift+Delete: limpar o histórico
    if vk == VK_PRIOR.0 {
        return Some(ABA_ANT);
    }
    if vk == VK_NEXT.0 {
        return Some(ABA_PROX);
    }
    if vk == VK_DELETE.0 && s {
        return Some(LIMPAR_HIST);
    }
    Some(match vk as u8 {
        b'T' if s => REABRIR,
        b'T' => NOVA_ABA,
        b'N' if s => JANELA_PRIVADA,
        b'N' => NOVA_JANELA,
        b'W' if s => FECHAR_JANELA,
        b'W' => FECHAR_ABA,
        b'L' if s => LATERAL,
        b'L' if al => DOWNLOADS,
        b'L' => ABRIR_LOCAL,
        b'R' if s => LEITOR,
        b'R' if al => RECARREGAR_LIMPO, // ⌥⌘R: Recarregar a Página da Origem
        b'R' => RECARREGAR,
        b'F' if al => TELA_CHEIA, // ⌃⌘F
        b'F' => BUSCAR,
        // ⌥⌘I; Ctrl+Shift+I e Ctrl+Shift+J do Chrome. Ctrl+J/H/U/K/E sozinhos ficam com a página: os editores
        // (Docs, Word online, e-mail) usam para sublinhado, link, justificar, substituir
        b'I' if al || s => INSPETOR,
        b'J' if s => INSPETOR,
        b'E' if al => LIMPAR_CACHE,
        b'M' if !s => MINIMIZAR,
        b'G' if s => BUSCAR_ANT,
        b'G' => BUSCAR_PROX,
        b'Y' => HISTORICO,
        b'D' if s => ADD_LEITURA,
        b'D' => ADD_FAVORITO,
        b'B' if al && s => VER_FAVORITOS,
        b'B' if s => BARRA_FAVORITOS,
        b'B' if al => EDITAR_FAVORITOS,
        b'H' if s => INICIO,
        b'A' if s && !al => ABRIR_LOCAL, // Ctrl+Shift+A: buscar nas abas (o campo mostra "Ir para a Aba")
        b'S' if s && !al => CAPTURA_PAGINA,
        b'V' if s && al => COLAR_ESTILO,
        b'P' => IMPRIMIR,
        b'O' => ABRIR_ARQUIVO,
        b'U' if al => CODIGO,
        b'1'..=b'9' => ABA_N + (vk - b'1' as u16),
        _ => match vk {
            0xDC if s => VISAO_ABAS, // \
            0xDB if s => ABA_ANT,    // [
            0xDD if s => ABA_PROX,   // ]
            0xDB => VOLTAR,
            0xDD => AVANCAR,
            // ⌥⌘+ / ⌥⌘- / ⌥⌘0: só o texto
            0xBB | 0x6B if al => TEXTO_MAIOR,
            0xBD | 0x6D if al => TEXTO_MENOR,
            0x30 | 0x60 if al => TEXTO_NORMAL,
            0xBB | 0x6B => ZOOM_MAIS,  // = +
            0xBD | 0x6D => ZOOM_MENOS, // -
            0x30 | 0x60 => ZOOM_REAL,
            0xBC => AJUSTES, // , (o menu Safari > Ajustes… da barra manda Ctrl+,)
            0xBE => PARAR,   // .
            _ => return None,
        },
    })
}

fn wv_atual() -> Option<ICoreWebView2> {
    let t = a().cur();
    if t.inicio {
        None
    } else {
        t.wv.clone()
    }
}

fn exec(js: &str) {
    if let Some(wv) = wv_atual() {
        web::script(&wv, js, |_| {});
    }
}

/// a sessão desta janela fica gravada enquanto ela está aberta (a cada página carregada): se o Safari ou o Windows
/// cair, a 1ª janela da próxima abertura acha o arquivo e "Reabrir Todas as Janelas da Última Sessão" traz as abas
/// (fechar de propósito, com outras janelas abertas, continua apagando o arquivo no WM_DESTROY)
fn guardar_sessao_viva() {
    if a().privado || app2d::modo_foto() || !a().app_web.is_empty() {
        return;
    }
    let v: Vec<String> = a().abas.iter().filter(|t| !t.fixada && !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect();
    dados::salvar_sessao_janela(std::process::id(), &v);
}

/// solta a aba numa outra janela do Safari do mesmo perfil (arrastar a aba para a barra de outra janela)
fn janela_safari_em(c: POINT) -> Option<HWND> {
    unsafe {
        let w = WindowFromPoint(c);
        if w.0.is_null() {
            return None;
        }
        let raiz = GetAncestor(w, GA_ROOT);
        if raiz.0.is_null() || raiz == a().hwnd {
            return None;
        }
        let mut cls = [0u16; 32];
        let n = GetClassNameW(raiz, &mut cls);
        let p = wz("SafariPerfil");
        let marca = GetPropW(raiz, pc(&p)).0 as isize;
        (String::from_utf16_lossy(&cls[..n.max(0) as usize]) == "SafariJanela" && marca == marca_perfil()).then_some(raiz)
    }
}

/// limpa o histórico (e os dados dos sites) a partir de `desde` (segundos; 0 = tudo)
pub fn limpar_historico_desde(desde: i64) {
    if desde <= 0 {
        if message_box(&t("Clear all history? This also removes cookies and other website data."), "Safari", MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
            return;
        }
        dados::limpar_historico();
        web::limpar_dados();
    } else {
        dados::limpar_historico_desde(desde);
        web::limpar_dados_desde(desde);
    }
    HIST_MENU.get().take();
    a().historico = dados::historico();
    reconstruir_menu();
    invalidar();
}

fn abrir_janela(args: &str) {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    shell_open(&exe, Some(args));
}

/// o que uma janela nova aberta a partir desta precisa herdar: a privacidade e o perfil
pub fn args_desta_janela() -> String {
    if a().privado {
        "--privado".into()
    } else if a().perfil != "Personal" {
        format!("--perfil \"{}\"", a().perfil)
    } else {
        String::new()
    }
}

pub fn comando(c: u16) {
    use cmd::*;
    let atual = a().atual;
    match c {
        NOVA_JANELA => abrir_janela(&if a().perfil != "Personal" { format!("--perfil \"{}\"", a().perfil) } else { String::new() }),
        JANELA_PRIVADA => abrir_janela("--privado"),
        // web app: Nova Aba abre uma janela do Safari de sempre (o app não tem abas)
        NOVA_ABA if !a().app_web.is_empty() => abrir_janela(&args_desta_janela()),
        NOVA_ABA => {
            nova_aba(None, true);
            editar_endereco();
        }
        ADD_DOCK => webapp::adicionar(),
        CAPTURA_PAGINA => extras::capturar_pagina(),
        QR_CODE => extras::qr(),
        RESUMO => extras::resumir(),
        GERENCIADOR => extras::tarefas(),
        LEGENDAS => extras::legendas(),
        TEXTO_MAIOR => extras::texto(1),
        TEXTO_MENOR => extras::texto(-1),
        TEXTO_NORMAL => extras::texto(0),
        COLAR_ESTILO => extras::colar_estilo(),
        PAUSAR_MIDIA => extras::pausar_tudo(),
        PDF_ABRIR => pdf::escolher(),
        PDF_ANOTAR => pdf::da_pagina(),
        DIVIDIR => dividir(atual, false),
        PAINEL_LATERAL => dividir(atual, true),
        x if (ABA_SOM..ABA_SOM + 20).contains(&x) => {
            let com_som: Vec<usize> = a().abas.iter().enumerate().filter(|(_, t)| t.som).map(|(i, _)| i).collect();
            if let Some(i) = com_som.get((x - ABA_SOM) as usize) {
                mostrar_aba(*i);
            }
        }
        x if (CONTAINER..CONTAINER + CONTAINERS.len() as u16).contains(&x) => {
            let nome = CONTAINERS[(x - CONTAINER) as usize].0.to_string();
            nova_aba_em_container(None, &nome);
        }
        x if (DESTAQUE_ITEM..DESTAQUE_ITEM + 30).contains(&x) => {
            if let Some((u, _)) = dados::destaques().get((x - DESTAQUE_ITEM) as usize) {
                nova_aba(Some(&u.clone()), true);
            }
        }
        ABRIR_LOCAL => {
            a().vista = Vista::Pagina;
            posicionar();
            editar_endereco();
        }
        FECHAR_ABA => {
            // como no Safari: ⌘W numa aba fixada não fecha, vai para a primeira aba comum
            if a().abas.get(atual).is_some_and(|t| t.fixada) {
                if let Some(i) = a().abas.iter().position(|t| !t.fixada) {
                    mostrar_aba(i);
                } else {
                    nova_aba(None, true);
                }
            } else {
                fechar_aba(atual);
            }
        }
        EXPORTAR_PDF => {
            let t = a().cur();
            if let Some(wv) = t.wv.clone().filter(|_| !t.inicio) {
                let nome: String = if t.titulo.is_empty() { dados::dominio(&t.url) } else { t.titulo.clone() }.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) { '-' } else { c }).collect();
                if let Some(f) = pick_file(true, &[("PDF", "*.pdf")], Some("pdf"), Some(&format!("{nome}.pdf"))) {
                    web::exportar_pdf(&wv, &f);
                }
            }
        }
        MINIMIZAR => unsafe {
            let _ = ShowWindow(a().hwnd, SW_MINIMIZE);
        },
        AMPLIAR => unsafe {
            let h = a().hwnd;
            // em tela cheia o duplo clique só sai dela (sair já devolve o tamanho de antes)
            if a().tela_cheia {
                tela_cheia(false);
                return;
            }
            let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
        },
        FIXAR_ABA => fixar_aba(atual),
        MUDO_ABA => alternar_mudo(atual),
        MOVER_ABA => {
            let url = a().cur().url.clone();
            if !url.is_empty() && a().abas.len() > 1 {
                // a janela nova herda a privacidade e o perfil (sem isso a aba privada ia para o perfil comum)
                abrir_janela(format!("{} \"{url}\"", args_desta_janela()).trim_start());
                fechar_aba(atual);
            }
        }
        INSPETOR => {
            if let Some(wv) = wv_atual() {
                web::inspetor(&wv);
            }
        }
        LIMPAR_CACHE => web::limpar_cache(),
        IMPORTAR_CHROME | EXTENSOES => {
            a().vista = Vista::Ajustes;
            a().painel = if c == EXTENSOES { 5 } else { 4 };
            a().chrome_perfis = chrome::perfis();
            a().rolagem = 0.0;
            posicionar();
            invalidar();
        }
        SINCRONIZAR => {
            // lê o Chrome numa thread (copiar o History e o SQLite levam tempo); o que foi lido volta por WM_WEB e
            // a janela junta e grava. A thread não usa o perfil global nem grava nos arquivos do perfil
            let vinculo = dados::vinculo();
            let ja = extensoes::ids_instalados();
            let destino = dados::perfil_atual();
            let h = a().hwnd.0 as isize;
            std::thread::spawn(move || {
                if let Some(l) = chrome::ler_vinculado(&vinculo, &ja, &destino) {
                    web::postar_em(HWND(h as *mut _), web::Ev::Sincronizado(Box::new(l)));
                }
            });
        }
        SESSAO => {
            for u in dados::sessao() {
                nova_aba(Some(&u), true);
            }
            dados::limpar_sessao();
        }
        x if (FECHADA_ITEM..FECHADA_ITEM + 20).contains(&x) => {
            let k = (x - FECHADA_ITEM) as usize;
            let n = a().fechadas.len();
            if k < n {
                let idx = n - 1 - k;
                let u = a().fechadas.remove(idx);
                if idx < a().fechadas_titulos.len() {
                    a().fechadas_titulos.remove(idx);
                }
                nova_aba(Some(&u), true);
                reconstruir_menu();
            }
        }
        FECHAR_JANELA => unsafe {
            let _ = DestroyWindow(a().hwnd);
        },
        IMPRIMIR => exec("window.print()"),
        COMPARTILHAR => ui::menu_compartilhar(),
        REABRIR => {
            if let Some(u) = a().fechadas.pop() {
                a().fechadas_titulos.pop();
                nova_aba(Some(&u), true);
            }
        }
        ABRIR_ARQUIVO => {
            if let Some(f) = pick_file(false, &[("Web", "*.htm;*.html;*.pdf;*.svg;*.txt"), ("*", "*.*")], None, None) {
                ir_para(&f);
            }
        }
        DESFAZER => exec("document.execCommand('undo')"),
        REFAZER => exec("document.execCommand('redo')"),
        RECORTAR => exec("document.execCommand('cut')"),
        COPIAR => exec("document.execCommand('copy')"),
        COLAR => exec("document.execCommand('paste')"),
        TUDO => exec("document.execCommand('selectAll')"),
        BUSCAR => {
            if a().busca.is_some() {
                a().busca = None;
                exec("getSelection().removeAllRanges()");
                field_close();
            } else if wv_atual().is_some() {
                ui::animar("busca", 180);
                a().busca = Some(Busca::default());
                posicionar();
                ui::editar_busca();
            }
            posicionar();
            invalidar();
        }
        BUSCAR_PROX | BUSCAR_ANT => buscar_de_novo(c == BUSCAR_ANT, false),
        LATERAL => {
            ui::animar("lateral", 260);
            a().ajustes.barra_lateral = !a().ajustes.barra_lateral;
            dados::salvar_ajustes(&a().ajustes);
            posicionar();
            invalidar();
        }
        VISAO_ABAS => {
            if a().vista == Vista::VisaoAbas {
                a().vista = Vista::Pagina;
            } else {
                capturar_todas();
                // Animações líquidas: a foto da página encolhe até o cartão dela na grade
                // sem foto da aba, a troca é direta
                if a().vista == Vista::Pagina && !a().cur().inicio && a().cur().miniatura.is_some() {
                    liq::zoom_fechar(a().cur().id, ui::layout().pagina);
                }
                ui::animar("vista", 220);
                ui::limpar_busca_abas();
                liq::cartoes_de_novo();
                a().vista = Vista::VisaoAbas;
                a().rolagem = 0.0;
            }
            posicionar();
            invalidar();
        }
        LEITOR => {
            let esc = escuro();
            let t = a().cur();
            if let Some(wv) = t.wv.clone().filter(|_| !t.inicio) {
                t.leitor = !t.leitor;
                web::leitor(&wv, t.leitor, esc);
                invalidar();
            }
        }
        ZOOM_MAIS | ZOOM_MENOS | ZOOM_REAL => {
            const PASSOS: [f64; 13] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
            let t = a().cur();
            let z = t.zoom.max(0.25);
            let n = match c {
                ZOOM_REAL => 1.0,
                ZOOM_MAIS => *PASSOS.iter().find(|p| **p > z + 0.001).unwrap_or(&3.0),
                _ => *PASSOS.iter().rev().find(|p| **p < z - 0.001).unwrap_or(&0.5),
            };
            t.zoom = n;
            if let Some(ctl) = &t.ctl {
                unsafe {
                    let _ = ctl.SetZoomFactor(n);
                }
            }
            // o Safari lembra o zoom de cada site
            let dom = dados::dominio(&t.url);
            if !dom.is_empty() && !a().privado {
                dados::guardar_zoom(&dom, n);
            }
            invalidar();
        }
        RECARREGAR => {
            if let Some(wv) = wv_atual() {
                unsafe {
                    let _ = wv.Reload();
                }
            }
        }
        RECARREGAR_LIMPO => {
            // Recarregar a Página da Origem: sem o cache
            if let Some(wv) = wv_atual() {
                web::cdp(&wv, "Page.reload", r#"{"ignoreCache":true}"#);
            }
        }
        // Traduzir a página para o idioma do WacOS: no lugar, pelo serviço dos Ajustes (sem ele, pelo Google Tradutor)
        TRADUZIR => traducao::traduzir(a().cur().id),
        FAVORITAR_ABAS => {
            // Favoritos > Adicionar Favoritos para Estas Abas: uma pasta nova com todas as abas abertas
            let abas: Vec<(String, String)> = a().abas.iter().filter(|t| !t.inicio && t.url.starts_with("http")).map(|t| (t.titulo.clone(), t.url.clone())).collect();
            if !abas.is_empty() {
                let pastas = dados::pastas(&a().favoritos);
                let mut n = 1;
                while pastas.contains(&format!("{} {n}", t("Tabs"))) {
                    n += 1;
                }
                let pasta = format!("{} {n}", t("Tabs"));
                for (tt, u) in abas {
                    let titulo = if tt.is_empty() { dados::dominio(&u) } else { tt };
                    a().favoritos.push(dados::Link { titulo, url: u, pasta: pasta.clone(), ..Default::default() });
                }
                dados::salvar_favoritos(&a().favoritos);
                reconstruir_menu();
                invalidar();
            }
        }
        PARAR => {
            if let Some(wv) = wv_atual() {
                unsafe {
                    let _ = wv.Stop();
                }
            }
        }
        BOTAO_AJUSTES => {
            // o botão de Ajustes na barra: entra e sai com a cápsula andando
            a().ajustes.botao_ajustes = !a().ajustes.botao_ajustes;
            dados::salvar_ajustes(&a().ajustes);
            ui::animar("engrenagem", 420);
            reconstruir_menu();
            invalidar();
        }
        BARRA_FAVORITOS => {
            a().ajustes.barra_favoritos = !a().ajustes.barra_favoritos;
            dados::salvar_ajustes(&a().ajustes);
            posicionar();
            invalidar();
        }
        SEMPRE_ABAS => {
            a().ajustes.sempre_barra_abas = !a().ajustes.sempre_barra_abas;
            dados::salvar_ajustes(&a().ajustes);
            posicionar();
            invalidar();
        }
        LAYOUT_COMPACTO => {
            a().ajustes.layout = if a().ajustes.layout == "compacto" { "separado".into() } else { "compacto".into() };
            dados::salvar_ajustes(&a().ajustes);
            posicionar();
            invalidar();
        }
        TELA_CHEIA => {
            let on = !a().tela_cheia;
            a().cheia_pelo_video = false;
            // saindo com um vídeo em tela cheia: o vídeo sai também (senão a barra continuava escondida)
            if !on && a().video_cheio {
                let id = a().video_cheio_aba;
                if let Some(wv) = a().aba(id).and_then(|t| t.wv.clone()) {
                    web::script(&wv, "document.fullscreenElement&&document.exitFullscreen()", |_| {});
                }
                a().video_cheio = false;
                a().video_cheio_aba = 0;
            }
            tela_cheia(on);
        }
        CODIGO => {
            let u = a().cur().url.clone();
            if !u.is_empty() {
                nova_aba(Some(&format!("view-source:{u}")), true);
            }
        }
        DOWNLOADS => ui::menu_downloads(),
        VOLTAR => {
            if let Some(wv) = wv_atual() {
                unsafe {
                    let _ = wv.GoBack();
                }
            }
        }
        AVANCAR => {
            if let Some(wv) = wv_atual() {
                unsafe {
                    let _ = wv.GoForward();
                }
            }
        }
        INICIO => {
            let t = a().cur();
            t.inicio = true;
            t.url.clear();
            t.titulo.clear();
            t.leitor = false;
            a().vista = Vista::Pagina;
            posicionar();
            invalidar();
        }
        HISTORICO => {
            a().historico = dados::historico();
            ui::animar("vista", 200);
            a().vista = if a().vista == Vista::Historico { Vista::Pagina } else { Vista::Historico };
            a().rolagem = 0.0;
            a().filtro.clear();
            posicionar();
            invalidar();
        }
        // como no Safari: escolhe o período (última hora, hoje, hoje e ontem, tudo)
        LIMPAR_HIST => ui::menu_limpar_historico(),
        x if (HIST_ITEM..HIST_ITEM + 30).contains(&x) => {
            if let Some(l) = hist_menu().get((x - HIST_ITEM) as usize) {
                ir_para(&l.url.clone());
            }
        }
        ADD_FAVORITO => {
            let (tt, u) = (a().cur().titulo.clone(), a().cur().url.clone());
            if !u.is_empty() && !a().favoritos.iter().any(|f| f.url == u) {
                a().favoritos.push(dados::Link { titulo: if tt.is_empty() { dados::dominio(&u) } else { tt }, url: u, quando: 0, ..Default::default() });
                dados::salvar_favoritos(&a().favoritos);
                reconstruir_menu();
                invalidar();
            }
        }
        ADD_LEITURA => {
            let (tt, u) = (a().cur().titulo.clone(), a().cur().url.clone());
            if !u.is_empty() && !a().leitura.iter().any(|f| f.url == u) {
                a().leitura.insert(0, dados::Link { titulo: tt, url: u.clone(), quando: dados::agora(), ..Default::default() });
                dados::salvar_leitura(&a().leitura);
                // Ajustes > Avançado: guarda a página para ler offline
                if a().ajustes.leitura_offline && !a().privado {
                    if let Some(wv) = wv_atual() {
                        let u2 = u.clone();
                        web::guardar_offline(&wv, &u, move |caminho| {
                            reler_listas();
                            if let Some(l) = a().leitura.iter_mut().find(|l| l.url == u2) {
                                l.offline = caminho;
                            }
                            dados::salvar_leitura(&a().leitura);
                        });
                    }
                }
                invalidar();
            }
        }
        VER_FAVORITOS | VER_LEITURA => {
            a().ajustes.barra_lateral = true;
            a().secao = if c == VER_FAVORITOS { Secao::Favoritos } else { Secao::Leitura };
            a().secao_aberta = true;
            posicionar();
            invalidar();
        }
        JUNTAR => juntar_janelas(),
        x if (JANELA_ITEM..JANELA_ITEM + 20).contains(&x) => {
            if let Some((h, _, _)) = outras_janelas().get((x - JANELA_ITEM) as usize) {
                unsafe {
                    if IsIconic(*h).as_bool() {
                        let _ = ShowWindow(*h, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(*h);
                }
            }
        }
        EDITAR_FAVORITOS => {
            ui::animar("vista", 200);
            a().vista = if a().vista == Vista::Favoritos { Vista::Pagina } else { Vista::Favoritos };
            a().rolagem = 0.0;
            posicionar();
            invalidar();
        }
        IMPORTAR_HTML => {
            if let Some(f) = pick_file(false, &[("HTML", "*.html;*.htm"), ("*", "*.*")], None, None) {
                if let Ok(s) = std::fs::read_to_string(&f) {
                    let n = dados::juntar_favoritos(&dados::importar_html(&s));
                    a().favoritos = dados::favoritos();
                    reconstruir_menu();
                    message_box(&format!("{n} {}", t("bookmarks")), "Safari", MB_OK | MB_ICONINFORMATION);
                    invalidar();
                }
            }
        }
        EXPORTAR_HTML => {
            if let Some(f) = pick_file(true, &[("HTML", "*.html")], Some("html"), Some("Safari Bookmarks.html")) {
                let _ = std::fs::write(&f, dados::exportar_html(&a().favoritos));
            }
        }
        x if (FAV_ITEM..FAV_ITEM + 1000).contains(&x) => {
            if let Some(l) = a().favoritos.get((x - FAV_ITEM) as usize) {
                ir_para(&l.url.clone());
            }
        }
        ABA_ANT | ABA_PROX => {
            let n = a().abas.len();
            let i = if c == ABA_PROX { (atual + 1) % n } else { (atual + n - 1) % n };
            mostrar_aba(i);
        }
        x if (ABA_REMOTA..ABA_REMOTA + 100).contains(&x) => {
            let k = (x - ABA_REMOTA) as usize;
            if let Some((_, u)) = sincronia::abas_remotas().into_iter().flat_map(|(_, v)| v).nth(k) {
                nova_aba(Some(&u), true);
            }
        }
        SYNC_AGORA => sincronia::sincronizar(true),
        x if (ABA_N..ABA_N + 9).contains(&x) => {
            let k = (x - ABA_N) as usize;
            // Cmd+9 é a última aba, como no Safari
            mostrar_aba(if k == 8 { a().abas.len() - 1 } else { k });
        }
        x if (ABA_ITEM..ABA_ITEM + 70).contains(&x) => mostrar_aba((x - ABA_ITEM) as usize),
        AJUDA => {
            nova_aba(Some("https://support.apple.com/guide/safari/welcome/mac"), true);
        }
        AJUSTES => {
            a().chrome_perfis = chrome::perfis();
            ui::animar("vista", 200);
            a().vista = if a().vista == Vista::Ajustes { Vista::Pagina } else { Vista::Ajustes };
            // sair dos Ajustes tranca a lista de senhas de novo; abrir lê o cofre de novo (outra janela pode ter mudado)
            if a().vista != Vista::Ajustes {
                senhas::trancar();
            } else {
                senhas::esquecer_cache();
            }
            a().rolagem = 0.0;
            posicionar();
            invalidar();
        }
        PADRAO => padrao::tornar_padrao(),
        x if x == ui::cmd_destaques() => ui::mostrar_destaques(),
        _ => {}
    }
}

/// tela cheia de verdade: a janela cobre o monitor inteiro (por cima da barra de menus e do Dock) e a barra do
/// Safari some; ela volta quando o mouse encosta no alto da tela
pub fn tela_cheia(on: bool) {
    let h = a().hwnd;
    if on == a().tela_cheia {
        return;
    }
    unsafe {
        if on {
            let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut wp);
            a().posicao_antes = wp;
            a().tela_cheia = true;
            a().barra_revelada = false;
            if IsZoomed(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let st = GetWindowLongW(h, GWL_STYLE) as u32;
            SetWindowLongW(h, GWL_STYLE, (st & !WS_THICKFRAME.0) as i32);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
            let m = mi.rcMonitor;
            let _ = SetWindowPos(h, HWND_TOPMOST, m.left, m.top, m.right - m.left, m.bottom - m.top, SWP_FRAMECHANGED | SWP_SHOWWINDOW);
            SetTimer(h, 4, 120, None);
        } else {
            a().tela_cheia = false;
            a().barra_revelada = false;
            let _ = KillTimer(h, 4);
            let st = GetWindowLongW(h, GWL_STYLE) as u32;
            SetWindowLongW(h, GWL_STYLE, (st | WS_THICKFRAME.0) as i32);
            let _ = SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED);
            let wp = a().posicao_antes;
            if wp.length != 0 {
                let _ = SetWindowPlacement(h, &wp);
            }
        }
    }
    reconstruir_menu();
    aplicar_cantos();
    posicionar();
    invalidar();
}

/// a barra está escondida (tela cheia sem o mouse no alto, ou um vídeo em tela cheia)
pub fn barra_oculta() -> bool {
    a().video_cheio || (a().tela_cheia && !a().barra_revelada && !a().editando && a().busca.is_none())
}

fn vigiar_tela_cheia() {
    if !a().tela_cheia || a().video_cheio {
        return;
    }
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        let mut r = RECT::default();
        let _ = GetWindowRect(a().hwnd, &mut r);
        let y = (p.y - r.top) as f32 / sc();
        let ativo = GetForegroundWindow() == a().hwnd || GetAncestor(GetForegroundWindow(), GA_ROOT) == a().hwnd;
        let l = ui::layout_cheio();
        let rev = if a().barra_revelada { y < l + 24.0 && y >= -2.0 } else { y <= 2.0 && y >= -2.0 && p.x >= r.left && p.x < r.right };
        let rev = rev && ativo;
        if rev != a().barra_revelada {
            a().barra_revelada = rev;
            posicionar();
            invalidar();
        }
    }
}

/// os cantos da janela como no Mac (canto contínuo): Sequoia 10 pt, Tahoe 26 pt (janela com barra), Golden Gate 16 pt
/// (MEDIDAS.md). O DWM só arredonda 8 px: a janela ganha um recorte (SetWindowRgn, que corta também a página do
/// WebView2) e o fio da borda é desenhado por nós (ui::borda_janela). Ampliada ou em tela cheia: sem recorte.
/// sem a borda fina do DWM: a janela desenha o próprio contorno (ui::borda_janela). A borda do Windows voltava para a
/// padrão depois de criada a janela e, com a janela ativa, virava um arco branco nos cantos de baixo (onde a página
/// arredondada deixa o canto aberto). Reposta ao ativar e ao mudar o tema, não só ao criar
pub fn sem_borda_dwm() {
    let h = a().hwnd;
    if h.0.is_null() || app2d::modo_foto() {
        return;
    }
    unsafe {
        let none: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &none as *const _ as _, 4);
    }
}
pub fn aplicar_cantos() {
    let h = a().hwnd;
    if h.0.is_null() || app2d::modo_foto() {
        return;
    }
    sem_borda_dwm();
    unsafe {
        let sem = IsZoomed(h).as_bool() || a().tela_cheia || IsIconic(h).as_bool();
        let mut wr = RECT::default();
        let _ = GetWindowRect(h, &mut wr);
        let (w, hh) = (wr.right - wr.left, wr.bottom - wr.top);
        let chave = if sem { if IsZoomed(h).as_bool() && !a().tela_cheia { (w, hh, -1) } else { (0, 0, 0) } } else { (w, hh, (ui::raio_janela() * sc()).round() as i32) };
        if *CANTOS.get() == chave {
            return;
        }
        *CANTOS.get() = chave;
        if sem {
            if IsZoomed(h).as_bool() && !a().tela_cheia {
                // ampliada: a janela passa da área útil pela moldura; com o vidro (DWM na janela inteira) essa sobra
                // aparecia cinza-clara pela barra de menus e pelo Dock. Recorta exatamente na área do cliente.
                let dpi = GetDpiForWindow(h);
                let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
                let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
                let _ = SetWindowRgn(h, CreateRectRgn(fx, fy, w - fx, hh - fy), true);
                *CANTOS.get() = (w, hh, -1);
            } else {
                let _ = SetWindowRgn(h, None, true);
            }
            let p = DWMNCRP_USEWINDOWSTYLE;
            let _ = DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY, &p as *const _ as _, 4);
            let c = if a().tela_cheia { DWMWCP_DONOTROUND } else { DWMWCP_ROUND };
            let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &c as *const _ as _, 4);
            return;
        }
        // sem o quadro do DWM: senão ele ainda desenha a borda e o fundo do retângulo inteiro por fora do recorte
        let c = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &c as *const _ as _, 4);
        let p = DWMNCRP_DISABLED;
        let _ = DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY, &p as *const _ as _, 4);
        let _ = SetWindowRgn(h, regiao_squircle(w, hh, chave.2), true);
    }
}
static CANTOS: Global<(i32, i32, i32)> = Global::new((0, 0, 0));

/// recorte w × h com os quatro cantos contínuos de raio r (px), linha por linha (o CreateRoundRectRgn do Windows é um
/// arco simples e não é simétrico); o pixel entra quando o centro dele está dentro da curva
fn regiao_squircle(w: i32, h: i32, r: i32) -> HRGN {
    let rr = comum::squircle::sq_raio(r as f32, w as f32 / 2.0, h as f32 / 2.0);
    let pf = comum::squircle::perfil_sq(rr);
    let e = if rr > 0.0 { pf.p } else { 0.0 };
    let ei = e.ceil() as i32;
    // quantos pixels ficam de fora no começo da linha (y a partir da borda mais perto)
    let recuo = |yy: i32| -> i32 {
        if rr <= 0.0 || yy as f32 >= e {
            return 0;
        }
        let dy = yy as f32 + 0.5;
        // a curva: na distância dx da borda esquerda ela está na altura y_at(dx); o pixel entra quando dy >= y_at(dx)
        let mut k = 0;
        while k < ei && dy < pf.y_at(k as f32 + 0.5) {
            k += 1;
        }
        k
    };
    let mut rows: Vec<RECT> = Vec::new();
    let mut y = 0;
    while y < h {
        if y >= ei && y < h - ei {
            rows.push(RECT { left: 0, top: y, right: w, bottom: h - ei });
            y = h - ei;
            continue;
        }
        let yy = if y < ei { y } else { h - 1 - y };
        let k = recuo(yy);
        if 2 * k < w {
            rows.push(RECT { left: k, top: y, right: w - k, bottom: y + 1 });
        }
        y += 1;
    }
    let hdr = std::mem::size_of::<RGNDATAHEADER>();
    let n = rows.len() * std::mem::size_of::<RECT>();
    let mut buf = vec![0u8; hdr + n];
    unsafe {
        let rd = buf.as_mut_ptr() as *mut RGNDATAHEADER;
        *rd = RGNDATAHEADER { dwSize: hdr as u32, iType: RDH_RECTANGLES, nCount: rows.len() as u32, nRgnSize: n as u32, rcBound: RECT { left: 0, top: 0, right: w, bottom: h } };
        std::ptr::copy_nonoverlapping(rows.as_ptr() as *const u8, buf.as_mut_ptr().add(hdr), n);
        ExtCreateRegion(None, buf.len() as u32, buf.as_ptr() as *const RGNDATA)
    }
}

// ------------------------------------------------------------------ várias janelas
const WM_JUNTAR: u32 = WM_APP + 60;
const COPIA_JUNTAR: usize = 0x5AF1;
/// COPYDATASTRUCT (o crate não traz o módulo DataExchange)
#[repr(C)]
#[allow(non_snake_case)]
struct COPYDATASTRUCT {
    dwData: usize,
    cbData: u32,
    lpData: *mut core::ffi::c_void,
}
/// um número do perfil (as janelas só se juntam com as do mesmo perfil)
fn marca_perfil() -> isize {
    // web app: uma marca que nenhuma janela comum tem (não entra em Juntar Janelas nem recebe abas arrastadas)
    if !a().app_web.is_empty() {
        return 1;
    }
    let mut h: u32 = 2166136261;
    for b in a().perfil.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    (h & 0x7FFF_FFFF) as isize | if a().privado { 0 } else { 1 << 31 }
}
pub fn marcar_janela() {
    unsafe {
        let p = wz("SafariPerfil");
        let _ = SetPropW(a().hwnd, pc(&p), HANDLE(marca_perfil() as *mut _));
    }
}
/// cada janela é um processo com a sua cópia das listas: antes de mexer nelas, pega o que as outras gravaram. Sem isto,
/// salvar aqui apagava o favorito que tinha acabado de entrar na outra janela
fn reler_listas() {
    static LIDAS: Global<[Option<std::time::SystemTime>; 2]> = Global::new([None, None]);
    let em = dados::listas_em();
    if em == *LIDAS.get() {
        return;
    }
    let (f, l) = (dados::favoritos(), dados::leitura());
    if (f.is_empty() && !dados::lista_vazia("favoritos.txt")) || (l.is_empty() && em[1].is_some() && !dados::lista_vazia("leitura.txt")) {
        return; // outra janela está gravando: fica para a próxima
    }
    *LIDAS.get() = em;
    a().favoritos = f;
    a().leitura = l;
    reconstruir_menu();
    invalidar();
}
/// (janela, título, dá para juntar) das outras janelas do Safari
fn outras_janelas() -> Vec<(HWND, String, bool)> {
    let mut v: Vec<(HWND, String, bool)> = Vec::new();
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<(HWND, String, bool)>);
        let mut c = [0u16; 32];
        let n = GetClassNameW(h, &mut c);
        if String::from_utf16_lossy(&c[..n.max(0) as usize]) == "SafariJanela" && h != a().hwnd && IsWindowVisible(h).as_bool() {
            let mut t_ = [0u16; 256];
            let k = GetWindowTextW(h, &mut t_);
            let p = wz("SafariPerfil");
            let marca = GetPropW(h, pc(&p)).0 as isize;
            v.push((h, String::from_utf16_lossy(&t_[..k.max(0) as usize]), marca == marca_perfil() && !a().privado));
        }
        TRUE
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}
/// Window > Merge All Windows: as outras janelas do mesmo perfil mandam as abas para cá e fecham
fn juntar_janelas() {
    for (h, _, ok) in outras_janelas() {
        if ok {
            unsafe {
                SendMessageW(h, WM_JUNTAR, WPARAM(a().hwnd.0 as usize), LPARAM(0));
            }
        }
    }
}
/// a outra janela pediu: manda os endereços das abas (WM_COPYDATA) e fecha
fn mandar_abas(para: HWND) {
    // as fixadas são do perfil e a outra janela já tem as mesmas: mandar de novo duplicava
    let urls: Vec<String> = a().abas.iter().filter(|t| !t.fixada && !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect();
    let s = urls.join("\n");
    let w_: Vec<u16> = s.encode_utf16().collect();
    let cd = COPYDATASTRUCT { dwData: COPIA_JUNTAR, cbData: (w_.len() * 2) as u32, lpData: w_.as_ptr() as *mut _ };
    unsafe {
        SendMessageW(para, WM_COPYDATA, WPARAM(a().hwnd.0 as usize), LPARAM(&cd as *const _ as isize));
        let _ = PostMessageW(a().hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

// ------------------------------------------------------------------ Grupos de Abas
fn urls_da_janela() -> Vec<String> {
    a().abas.iter().filter(|t| !t.fixada && !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect()
}
/// guarda as abas da janela no grupo atual (ou na lista "sem grupo")
pub fn guardar_grupo_atual() {
    if a().privado {
        return;
    }
    let urls = urls_da_janela();
    if a().grupo.is_empty() {
        a().sem_grupo = urls;
    } else {
        let mut g = dados::grupos();
        if let Some(x) = g.iter_mut().find(|x| x.0 == a().grupo) {
            x.1 = urls;
        }
        dados::salvar_grupos(&g);
    }
}
/// troca o conteúdo da janela pelo grupo k (usize::MAX = sem grupo), como o Safari
pub fn trocar_grupo(k: usize) {
    // a janela privada não usa grupos (o menu já desliga; aqui vale para a barra lateral e qualquer outro caminho)
    if a().privado {
        return;
    }
    let grupos = dados::grupos();
    let novo = if k == usize::MAX { String::new() } else { grupos.get(k).map(|g| g.0.clone()).unwrap_or_default() };
    if novo == a().grupo {
        return;
    }
    guardar_grupo_atual();
    let urls = if novo.is_empty() { std::mem::take(&mut a().sem_grupo) } else { grupos.get(k).map(|g| g.1.clone()).unwrap_or_default() };
    // fecha as abas comuns (as fixadas ficam), sem mandar para "fechadas recentemente"
    let fix = a().abas.iter().take_while(|t| t.fixada).count();
    while a().abas.len() > fix {
        let t = a().abas.pop().unwrap();
        if let Some(c) = &t.ctl {
            web::fechar(c);
        }
        a().bitmaps.retain(|kk, _| kk.0 != t.id);
    }
    a().grupo = novo;
    a().atual = fix.saturating_sub(1);
    if urls.is_empty() {
        nova_aba(None, true);
    } else {
        for u in &urls {
            nova_aba(Some(u), false);
            a().atual = a().abas.len() - 1;
        }
        mostrar_aba(fix);
    }
    let titulo = if a().grupo.is_empty() { "Safari".to_string() } else { a().grupo.clone() };
    unsafe {
        let w_ = wz(&titulo);
        let _ = SetWindowTextW(a().hwnd, pc(&w_));
    }
    reconstruir_menu();
    posicionar();
    invalidar();
}

/// o último tema aplicado (visual, grafite, escuro)
static TEMA_VISTO: Global<(Tema, bool, bool)> = Global::new((Tema::Sequoia, false, false));
/// troca o visual na hora quando o WacOS muda de tema (os Ajustes nem sempre avisam as janelas)
fn conferir_tema() {
    // "Animações líquidas" e Reduzir movimento mudados nos Ajustes do WacOS valem na hora
    let liq_antes = (comum::liquido::ligado(), comum::liquido::reduzir_movimento());
    comum::liquido::recarregar();
    if liq_antes != (comum::liquido::ligado(), comum::liquido::reduzir_movimento()) {
        invalidar();
    }
    let agora = (tema_atual(), semaforo::grafite(), escuro());
    let antes = *TEMA_VISTO.get();
    if agora == antes {
        return;
    }
    *TEMA_VISTO.get() = agora;
    a().tema = agora.0;
    if agora.2 != antes.2 {
        // claro/escuro: a moldura do Windows e as páginas (prefers-color-scheme)
        unsafe {
            let d = BOOL::from(agora.2);
            let _ = DwmSetWindowAttribute(a().hwnd, DWMWINDOWATTRIBUTE(20), &d as *const _ as _, 4);
        }
        sem_borda_dwm();
        web::esquema_de_cor(agora.2);
        a().bitmaps.clear();
    }
    aplicar_cantos();
    ui::vidro_tema();
    ui::vidro_dos_menus();
    reconstruir_menu();
    posicionar();
    invalidar();
}

fn salvar_fixadas() {
    if a().privado {
        return;
    }
    let v: Vec<String> = a().abas.iter().filter(|t| t.fixada && !t.url.is_empty()).map(|t| t.url.clone()).collect();
    dados::salvar_fixadas(&v);
    a().fixadas_lidas = dados::fixadas();
}

/// Window > Pin Tab / Unpin Tab: a aba fixada vai para o bloco da esquerda
pub fn fixar_aba(i: usize) {
    if i >= a().abas.len() || (a().abas[i].inicio && !a().abas[i].fixada) {
        return;
    }
    let id_atual = a().cur().id;
    let mut t = a().abas.remove(i);
    t.fixada = !t.fixada;
    let fix = a().abas.iter().take_while(|t| t.fixada).count();
    a().abas.insert(fix.min(a().abas.len()), t);
    a().atual = a().abas.iter().position(|t| t.id == id_atual).unwrap_or(0);
    salvar_fixadas();
    reconstruir_menu();
    posicionar();
    invalidar();
}

/// deixa a aba muda (ou devolve o som)
pub fn alternar_mudo(i: usize) {
    let Some(t) = a().abas.get_mut(i) else { return };
    t.mudo = !t.mudo;
    if let Some(wv) = t.wv.clone() {
        web::mudo(&wv, t.mudo);
    }
    reconstruir_menu();
    invalidar();
}

/// arrastar a aba muda a ordem (sem trocar fixada com comum)
fn arrastar_aba_para(x: f32, y: f32) {
    let Some(i) = a().arrastando else { return };
    let alvo = a().hits.iter().find_map(|(r, ac)| match ac {
        Acao::Aba(j) if x >= r.left && x < r.right && (y >= r.top - 30.0 && y < r.bottom + 30.0) => Some(*j),
        _ => None,
    });
    let Some(j) = alvo else { return };
    if j == i || j >= a().abas.len() || a().abas[j].fixada != a().abas[i].fixada {
        return;
    }
    let id_atual = a().cur().id;
    let t = a().abas.remove(i);
    a().abas.insert(j, t);
    a().atual = a().abas.iter().position(|t| t.id == id_atual).unwrap_or(0);
    a().arrastando = Some(j);
    if a().abas[j].fixada {
        salvar_fixadas();
    }
    reconstruir_menu();
    invalidar();
}

/// --medir: grava os tempos da abertura em %TEMP%\safari-tempo.log
/// safari.log (na pasta do exe; sem permissão, na pasta temporária): o ambiente do motor, as navegações e os erros,
/// e os rastreadores bloqueados. Começa de novo quando passa de 2 MB
pub fn log(s: &str) {
    use std::io::Write;
    // o arquivo fica aberto: abrir, medir e fechar a cada linha pesava numa página com muitos rastreadores bloqueados
    static ARQ: std::sync::OnceLock<Option<std::sync::Mutex<(std::fs::File, u32)>>> = std::sync::OnceLock::new();
    let arq = ARQ.get_or_init(|| {
        let abre = |p: &std::path::Path| std::fs::OpenOptions::new().create(true).append(true).open(p).ok();
        std::env::current_exe()
            .ok()
            .and_then(|e| abre(&e.with_file_name("safari.log")))
            .or_else(|| abre(&std::env::temp_dir().join("safari.log")))
            .map(|f| std::sync::Mutex::new((f, 0)))
    });
    let Some(arq) = arq else { return };
    let mut g = arq.lock().unwrap_or_else(|e| e.into_inner());
    // de 256 em 256 linhas (a primeira também): passou de 2 MB, recomeça
    if g.1 % 256 == 0 && g.0.metadata().is_ok_and(|m| m.len() > 2 * 1024 * 1024) {
        let _ = g.0.set_len(0);
    }
    g.1 = g.1.wrapping_add(1);
    let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
    // uma escrita só por linha: as outras janelas do Safari escrevem no mesmo arquivo
    let linha = format!("{:02}:{:02}:{:02}.{:03} [{}] {s}\n", st.wHour, st.wMinute, st.wSecond, st.wMilliseconds, std::process::id());
    let _ = g.0.write_all(linha.as_bytes());
}

pub fn medir(etapa: &str) {
    use std::io::Write;
    static INICIO: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let i = INICIO.get_or_init(std::time::Instant::now);
    if tem_arg("--medir") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("safari-tempo.log")) {
            let _ = writeln!(f, "{:6} ms  {etapa}", i.elapsed().as_millis());
        }
    }
}

fn teste_log(s: &str) {
    use std::io::Write;
    if tem_arg("--testar-sugestao") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("safari-teste.log")) {
            let _ = writeln!(f, "{s}");
        }
    }
}

/// ms desde o início do processo, no relógio fino. O GetTickCount anda de 15,6 em 15,6 ms: as animações liam o
/// mesmo tempo em dois quadros seguidos e pulavam o dobro no seguinte (o "travado")
pub fn tick() -> u32 {
    static INICIO: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    INICIO.get_or_init(std::time::Instant::now).elapsed().as_millis() as u32
}

/// os quadros pintados e o pior tempo de pintura (µs) desde o último relatório no safari.log
static PINTURA: std::sync::Mutex<(u32, u64, u64)> = std::sync::Mutex::new((0, 0, 0));
fn pintar_medindo() {
    let t = std::time::Instant::now();
    ui::pintar();
    let us = t.elapsed().as_micros() as u64;
    if let Ok(mut p) = PINTURA.lock() {
        p.0 += 1;
        p.1 += us;
        p.2 = p.2.max(us);
    }
}
/// a cada 10 s, se algo animou: quadros por segundo das molas, pior quadro e o custo da pintura
fn relatorio_de_ritmo() {
    let pint = PINTURA.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or_default();
    // (comum::liquido::ritmo agora vem por animação: arquivo:linha de quem anda no relógio, as mais lentas primeiro)
    let rit = comum::liquido::ritmo();
    if !rit.is_empty() {
        let media = if pint.0 > 0 { pint.1 as f64 / pint.0 as f64 / 1000.0 } else { 0.0 };
        let lista: Vec<String> = rit.iter().take(6).map(|(nome, n, fps, pior)| format!("{nome} ×{n} {fps:.0} qps (pior {pior:.1} ms)")).collect();
        log(&format!("ritmo: {}; pintura: {} quadros, média {media:.1} ms, pior {:.1} ms", lista.join("; "), pint.0, pint.2 as f64 / 1000.0));
    }
}

/// o menu do botão direito da página no vidro do WacOS, com os itens do motor (e das extensões)
fn menu_da_pagina(pm: web::PedidoMenu) {
    use comum::ctxmenu::Item;
    let mut cmds: Vec<i32> = Vec::new();
    let develop = a().ajustes.menu_develop;
    fn montar(v: &[web::ItemMotor], cmds: &mut Vec<i32>, develop: bool) -> Vec<Item> {
        let mut out: Vec<Item> = Vec::new();
        for it in v {
            // "Inspecionar" só com os recursos de desenvolvedor ligados (como o Safari)
            if it.nome == "inspectElement" && !develop {
                continue;
            }
            if it.tipo == 3 {
                if out.last().is_some_and(|x| !x.separator) {
                    out.push(Item::sep());
                }
                continue;
            }
            let mut x = if it.tipo == 4 {
                Item::new(it.rotulo.clone(), 0).sub(montar(&it.filhos, cmds, develop))
            } else {
                cmds.push(it.cmd);
                // os nomes e atalhos do Safari para os itens que ele também tem
                let (rot, atalho) = match it.nome.as_str() {
                    "back" => (t("Back"), "Ctrl+[".to_string()),
                    "forward" => (t("Forward"), "Ctrl+]".to_string()),
                    "reload" => (t("Reload Page"), "Ctrl+R".to_string()),
                    "saveAs" => (t("Save Page As…"), "Ctrl+S".to_string()),
                    "print" => (t("Print Page…"), "Ctrl+P".to_string()),
                    "inspectElement" => (t("Inspect Element"), String::new()),
                    "openLinkInNewWindow" => (t("Open Link in New Tab"), String::new()),
                    "copyLinkLocation" => (t("Copy Link"), String::new()),
                    "openImageInNewWindow" => (t("Open Image in New Tab"), String::new()),
                    "copyImage" => (t("Copy Image"), String::new()),
                    "saveImageAs" => (t("Save Image As…"), String::new()),
                    "copy" => (t("Copy"), "Ctrl+C".to_string()),
                    "paste" => (t("Paste"), "Ctrl+V".to_string()),
                    "cut" => (t("Cut"), "Ctrl+X".to_string()),
                    "selectAll" => (t("Select All"), "Ctrl+A".to_string()),
                    _ => (it.rotulo.clone(), it.atalho.replace("Left arrow", "←").replace("Right arrow", "→")),
                };
                // os símbolos do menu (como os do Tahoe), da Segoe Fluent Icons
                let g: u16 = match it.nome.as_str() {
                    "back" => 0xE72B,
                    "forward" => 0xE72A,
                    "reload" => 0xE72C,
                    "saveAs" | "saveImageAs" | "saveLinkAs" => 0xE74E,
                    "print" => 0xE749,
                    "inspectElement" => 0xE943,
                    "openLinkInNewWindow" | "openImageInNewWindow" => 0xE8A7,
                    "copyLinkLocation" => 0xE71B,
                    "copy" | "copyImage" => 0xE8C8,
                    "paste" | "pasteAndMatchStyle" => 0xE77F,
                    "cut" => 0xE8C6,
                    "selectAll" => 0xE8B3,
                    "share" => 0xE72D,
                    "emoji" => 0xE76E,
                    _ => 0,
                };
                Item::new(rot, cmds.len() as i32).disabled(!it.ativo).checked(it.marcado).shortcut(atalho).icon(g)
            };
            // o ícone do item: o do motor ou, nos itens das extensões, o da própria extensão
            let png = it.icone.clone().or_else(|| {
                let r = it.rotulo.to_lowercase();
                a().extensoes.iter().find(|e| !e.nome.is_empty() && (r.contains(&e.nome.to_lowercase()) || e.nome.to_lowercase().contains(&r))).and_then(|e| e.icone.clone())
            });
            if let Some(px) = png.as_ref().and_then(|p| ui::png_bgra(p, 32)) {
                x.img_px = px;
                x.img = 32;
                x.icon = 0;
            }
            out.push(x);
        }
        while out.last().is_some_and(|x| x.separator) {
            out.pop();
        }
        out
    }
    let mut itens = montar(&pm.itens, &mut cmds, develop);
    // Destaques: com texto selecionado, "Destacar" marca o trecho (e ele volta marcado na próxima visita)
    let selecao = unsafe {
        let mut tem = BOOL(0);
        let mut s = String::new();
        if let Ok(alvo) = pm.args.ContextMenuTarget() {
            if alvo.HasSelection(&mut tem).is_ok() && tem.as_bool() {
                let mut p = comum::windows::core::PWSTR::null();
                if alvo.SelectionText(&mut p).is_ok() && !p.is_null() {
                    s = p.to_string().unwrap_or_default();
                }
            }
        }
        s
    };
    const DESTACAR: i32 = 9000;
    if !selecao.trim().is_empty() && selecao.len() < 600 && !a().privado {
        itens.insert(0, Item::sep());
        itens.insert(0, Item::new(t("Highlight"), DESTACAR).icon(0xE7E6));
    }
    if tem_arg("--testar-menu") {
        // teste: grava o menu montado em vez de abrir
        let linhas: Vec<String> = itens.iter().map(|x| if x.separator { "---".into() } else { format!("{} | {} | sub={} | icone={}", x.label, x.shortcut, x.sub.len(), x.img) }).collect();
        let _ = std::fs::write(std::env::temp_dir().join("safari-menu.txt"), linhas.join("\r\n"));
        unsafe {
            let _ = pm.adiar.Complete();
        }
        return;
    }
    let id = if itens.is_empty() { 0 } else { ui::mostrar_menu(POINT { x: pm.x, y: pm.y }, &itens) };
    if id == DESTACAR {
        let url = a().cur().url.clone();
        let txt = selecao.trim().to_string();
        dados::guardar_destaque(&url, &txt);
        if let Some(wv) = wv_atual() {
            web::script(&wv, "(()=>{const s=getSelection();if(!s.rangeCount)return;const m=document.createElement('mark');m.className='__sf_dest';m.style.cssText='background:#ffe066;color:inherit;border-radius:3px';try{s.getRangeAt(0).surroundContents(m)}catch(e){}s.removeAllRanges()})()", |_| {});
        }
        reconstruir_menu();
        unsafe {
            let _ = pm.adiar.Complete();
        }
        invalidar();
        return;
    }
    unsafe {
        if id > 0 {
            if let Some(c) = cmds.get((id - 1) as usize) {
                let _ = pm.args.SetSelectedCommandId(*c);
            }
        }
        let _ = pm.adiar.Complete();
    }
    invalidar();
}

/// "12 bookmarks, 300 history items and 2 extensions imported."
/// os Destaques guardados desta página: cada trecho achado num nó de texto ganha a marca amarela
fn aplicar_destaques(wv: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2, url: &str) {
    let v: Vec<String> = dados::destaques().into_iter().filter(|(u, _)| u == url).map(|x| x.1).collect();
    if v.is_empty() || a().privado {
        return;
    }
    let js = format!(
        "((v)=>{{const w=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);const nos=[];while(w.nextNode())nos.push(w.currentNode);for(const t of v){{for(const n of nos){{const i=n.nodeValue.indexOf(t);if(i<0||n.parentElement.classList.contains('__sf_dest'))continue;const r=document.createRange();r.setStart(n,i);r.setEnd(n,i+t.length);const m=document.createElement('mark');m.className='__sf_dest';m.style.cssText='background:#ffe066;color:inherit;border-radius:3px';try{{r.surroundContents(m)}}catch(e){{}}break}}}}}})({})",
        serde_json::to_string(&v).unwrap_or_default()
    );
    web::script(wv, &js, |_| {});
}

pub fn resumo_import(r: &chrome::Resumo) -> String {
    format!("{} {}, {} {}, {} {}.", r.favoritos, t("bookmarks"), r.historico, t("history items"), r.extensoes, t("extensions"))
}

fn buscar_de_novo(voltar: bool, novo: bool) {
    let Some(b) = &a().busca else { return };
    let termo = b.texto.clone();
    if let Some(wv) = wv_atual() {
        web::buscar(&wv, &termo, voltar, novo);
    }
}
pub fn busca_mudou(texto: String, enter: bool) {
    if let Some(b) = &mut a().busca {
        b.texto = texto;
    }
    buscar_de_novo(shift() && enter, !enter);
    invalidar();
}

fn capturar_todas() {
    for t in &a().abas {
        if let (Some(wv), false) = (&t.wv, t.inicio) {
            web::capturar(t.id, wv);
        }
    }
}

pub fn editar_endereco() {
    a().editando = true;
    invalidar();
    unsafe {
        let _ = UpdateWindow(a().hwnd);
    }
    ui::abrir_campo_endereco();
}

// ------------------------------------------------------------------ menu da barra global (MacJanelaMenu)
fn item(m: HMENU, id: u16, texto: &str, atalho: &str) {
    let s = if atalho.is_empty() { texto.to_string() } else { format!("{texto}\t{atalho}") };
    append_menu(m, MF_STRING, id as usize, &s);
}
fn sep(m: HMENU) {
    unsafe {
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
    }
}
fn sub(bar: HMENU, titulo: &str, f: impl FnOnce(HMENU)) {
    unsafe {
        if let Ok(m) = CreatePopupMenu() {
            f(m);
            let w_ = wz(titulo);
            let _ = AppendMenuW(bar, MF_POPUP, m.0 as usize, pc(&w_));
        }
    }
}
/// os 15 últimos sites do menu History (lidos uma vez; anotar_visita só acrescenta)
static HIST_MENU: Global<Option<Vec<dados::Link>>> = Global::new(None);
fn hist_menu() -> Vec<dados::Link> {
    HIST_MENU
        .get()
        .get_or_insert_with(|| {
            let h = dados::historico();
            let mut vistos = std::collections::HashSet::new();
            h.into_iter().filter(|l| vistos.insert(l.url.clone())).take(15).collect()
        })
        .clone()
}

pub fn reconstruir_menu() {
    use cmd::*;
    unsafe {
        let Ok(bar) = CreateMenu() else { return };
        sub(bar, &t("File"), |m| {
            item(m, NOVA_JANELA, &t("New Window"), "Ctrl+N");
            item(m, JANELA_PRIVADA, &t("New Private Window"), "Ctrl+Shift+N");
            item(m, NOVA_ABA, &t("New Tab"), "Ctrl+T");
            // Containers: abas com cookies e logins separados (como os do Firefox)
            if !a().privado {
                if let Ok(sm) = CreatePopupMenu() {
                    for (k, (nome, _)) in CONTAINERS.iter().enumerate() {
                        item(sm, CONTAINER + k as u16, &t(nome), "");
                    }
                    let w_ = wz(&t("New Tab in Container"));
                    let _ = AppendMenuW(m, MF_POPUP, sm.0 as usize, pc(&w_));
                }
            }
            item(m, ABRIR_ARQUIVO, &t("Open File…"), "Ctrl+O");
            item(m, ABRIR_LOCAL, &t("Open Location…"), "Ctrl+L");
            sep(m);
            append_menu(m, MF_STRING | if chrome::instalado() { MF_ENABLED } else { MF_GRAYED }, IMPORTAR_CHROME as usize, &t("Import From Google Chrome…"));
            item(m, IMPORTAR_HTML, &t("Import Bookmarks HTML File…"), "");
            item(m, EXPORTAR_HTML, &t("Export Bookmarks…"), "");
            sep(m);
            item(m, FECHAR_JANELA, &t("Close Window"), "Ctrl+Shift+W");
            item(m, FECHAR_ABA, &t("Close Tab"), "Ctrl+W");
            item(m, REABRIR, &t("Reopen Last Closed Tab"), "Ctrl+Shift+T");
            sep(m);
            item(m, COMPARTILHAR, &t("Share…"), "");
            item(m, EXPORTAR_PDF, &t("Export as PDF…"), "");
            item(m, CAPTURA_PAGINA, &t("Take Screenshot of Page…"), "Ctrl+Shift+S");
            item(m, PDF_ABRIR, &t("Open PDF to Sign or Annotate…"), "");
            item(m, PDF_ANOTAR, &t("Annotate or Sign This PDF"), "");
            item(m, QR_CODE, &t("Show QR Code for Page"), "");
            append_menu(m, MF_STRING | if a().privado || a().cur().inicio || !a().cur().url.starts_with("http") { MF_GRAYED } else { MF_ENABLED }, ADD_DOCK as usize, &t("Add to Dock…"));
            item(m, IMPRIMIR, &t("Print…"), "Ctrl+P");
        });
        sub(bar, &t("Edit"), |m| {
            item(m, DESFAZER, &t("Undo"), "Ctrl+Z");
            item(m, REFAZER, &t("Redo"), "Ctrl+Shift+Z");
            sep(m);
            item(m, RECORTAR, &t("Cut"), "Ctrl+X");
            item(m, COPIAR, &t("Copy"), "Ctrl+C");
            item(m, COLAR, &t("Paste"), "Ctrl+V");
            item(m, COLAR_ESTILO, &t("Paste and Match Style"), "Ctrl+Shift+Alt+V");
            item(m, TUDO, &t("Select All"), "Ctrl+A");
            sep(m);
            item(m, BUSCAR, &t("Find…"), "Ctrl+F");
            item(m, BUSCAR_PROX, &t("Find Next"), "Ctrl+G");
            item(m, BUSCAR_ANT, &t("Find Previous"), "Ctrl+Shift+G");
        });
        sub(bar, &t("View"), |m| {
            item(m, LAYOUT_COMPACTO, &if a().ajustes.layout == "compacto" { t("Use Separate Tab Layout") } else { t("Use Compact Tab Layout") }, "");
            item(m, SEMPRE_ABAS, &if a().ajustes.sempre_barra_abas { t("Hide Tab Bar") } else { t("Always Show Tab Bar") }, "");
            item(m, BARRA_FAVORITOS, &if a().ajustes.barra_favoritos { t("Hide Favorites Bar") } else { t("Show Favorites Bar") }, "Ctrl+Shift+B");
            append_menu(m, MF_STRING | if a().ajustes.botao_ajustes { MF_CHECKED } else { MF_UNCHECKED }, BOTAO_AJUSTES as usize, &t("Show Settings Button in Toolbar"));
            item(m, LATERAL, &if a().ajustes.barra_lateral { t("Hide Sidebar") } else { t("Show Sidebar") }, "Ctrl+Shift+L");
            item(m, VISAO_ABAS, &t("Show Tab Overview"), "Ctrl+Shift+\\");
            item(m, DOWNLOADS, &t("Show Downloads"), "Ctrl+Alt+L");
            sep(m);
            item(m, PARAR, &t("Stop"), "Ctrl+.");
            item(m, RECARREGAR, &t("Reload Page"), "Ctrl+R");
            item(m, RECARREGAR_LIMPO, &t("Reload Page From Origin"), "Ctrl+Alt+R");
            sep(m);
            item(m, TRADUZIR, &t("Translate Page"), "");
            item(m, LEITOR, &t("Show Reader"), "Ctrl+Shift+R");
            item(m, RESUMO, &t("Summarize Page"), "");
            item(m, LEGENDAS, &t("Live Captions"), "Win+Ctrl+L");
            item(m, ZOOM_REAL, &t("Actual Size"), "Ctrl+0");
            item(m, ZOOM_MAIS, &t("Zoom In"), "Ctrl++");
            item(m, ZOOM_MENOS, &t("Zoom Out"), "Ctrl+-");
            item(m, TEXTO_MAIOR, &t("Make Text Bigger"), "Ctrl+Alt+=");
            item(m, TEXTO_MENOR, &t("Make Text Smaller"), "Ctrl+Alt+-");
            item(m, TEXTO_NORMAL, &t("Make Text Normal Size"), "Ctrl+Alt+0");
            sep(m);
            item(m, CODIGO, &t("Show Page Source"), "Ctrl+Alt+U");
            item(m, TELA_CHEIA, &if a().tela_cheia { t("Exit Full Screen") } else { t("Enter Full Screen") }, "Ctrl+Alt+F");
        });
        sub(bar, &t("History"), |m| {
            item(m, VOLTAR, &t("Back"), "Ctrl+[");
            item(m, AVANCAR, &t("Forward"), "Ctrl+]");
            item(m, INICIO, &t("Home"), "Ctrl+Shift+H");
            sep(m);
            item(m, REABRIR, &t("Reopen Last Closed Tab"), "Ctrl+Shift+T");
            if let Ok(rc) = CreatePopupMenu() {
                for (k, tt) in a().fechadas_titulos.iter().rev().take(20).enumerate() {
                    item(rc, FECHADA_ITEM + k as u16, &tt.chars().take(60).collect::<String>().replace('&', "&&"), "");
                }
                let w_ = wz(&t("Recently Closed"));
                let _ = AppendMenuW(m, MF_POPUP | if a().fechadas.is_empty() { MF_GRAYED } else { MF_ENABLED }, rc.0 as usize, pc(&w_));
            }
            append_menu(m, MF_STRING | if a().privado || dados::sessao().is_empty() { MF_GRAYED } else { MF_ENABLED }, SESSAO as usize, &t("Reopen All Windows from Last Session"));
            // as abas abertas nos outros computadores (Sincronizar entre computadores)
            let remotas = sincronia::abas_remotas();
            if !remotas.is_empty() {
                if let Ok(rc) = CreatePopupMenu() {
                    let mut k = 0u16;
                    for (pc_, abas) in &remotas {
                        append_menu(rc, MF_STRING | MF_GRAYED, 0, pc_);
                        for (tt, u) in abas {
                            if k >= 100 {
                                break;
                            }
                            let nome = if tt.is_empty() { dados::dominio(u) } else { tt.chars().take(60).collect() };
                            item(rc, ABA_REMOTA + k, &nome.replace('&', "&&"), "");
                            k += 1;
                        }
                    }
                    let w_ = wz(&t("Tabs from Other Computers"));
                    let _ = AppendMenuW(m, MF_POPUP, rc.0 as usize, pc(&w_));
                }
            }
            sep(m);
            let h = hist_menu();
            let mut vistos = std::collections::HashSet::new();
            for (k, l) in h.iter().filter(|l| vistos.insert(l.url.clone())).take(15).enumerate() {
                let tt = if l.titulo.is_empty() { dados::dominio(&l.url) } else { l.titulo.chars().take(60).collect() };
                item(m, HIST_ITEM + k as u16, &tt.replace('&', "&&"), "");
            }
            sep(m);
            item(m, HISTORICO, &t("Show All History"), "Ctrl+Y");
            item(m, LIMPAR_HIST, &t("Clear History…"), "");
        });
        sub(bar, &t("Bookmarks"), |m| {
            item(m, VER_FAVORITOS, &t("Show Bookmarks"), "Ctrl+Shift+Alt+B");
            item(m, VER_LEITURA, &t("Show Reading List"), "");
            item(m, ADD_FAVORITO, &t("Add Bookmark…"), "Ctrl+D");
            item(m, ADD_LEITURA, &t("Add to Reading List"), "Ctrl+Shift+D");
            item(m, EDITAR_FAVORITOS, &t("Edit Bookmarks"), "Ctrl+Alt+B");
            // os trechos destacados (abre a página deles)
            let ds = dados::destaques();
            if !ds.is_empty() {
                if let Ok(sm) = CreatePopupMenu() {
                    for (k, (u, txt)) in ds.iter().take(30).enumerate() {
                        let nome = format!("“{}” — {}", txt.chars().take(40).collect::<String>(), dados::dominio(u));
                        item(sm, DESTAQUE_ITEM + k as u16, &nome.replace('&', "&&"), "");
                    }
                    let w_ = wz(&t("Highlights"));
                    let _ = AppendMenuW(m, MF_POPUP, sm.0 as usize, pc(&w_));
                }
            }
            item(m, FAVORITAR_ABAS, &t("Add Bookmarks for These Tabs…"), "");
            sep(m);
            // os soltos e uma subpasta por pasta
            for (k, f) in a().favoritos.iter().enumerate().take(1000) {
                if f.pasta.is_empty() {
                    item(m, FAV_ITEM + k as u16, &f.titulo.replace('&', "&&"), "");
                }
            }
            for p in dados::pastas(&a().favoritos) {
                if let Ok(sm) = CreatePopupMenu() {
                    for (k, f) in a().favoritos.iter().enumerate().take(1000) {
                        if f.pasta == p {
                            item(sm, FAV_ITEM + k as u16, &f.titulo.replace('&', "&&"), "");
                        }
                    }
                    let w_ = wz(&p.replace('&', "&&"));
                    let _ = AppendMenuW(m, MF_POPUP, sm.0 as usize, pc(&w_));
                }
            }
        });
        if a().ajustes.menu_develop {
        sub(bar, &t("Develop"), |m| {
            item(m, INSPETOR, &t("Show Web Inspector"), "Ctrl+Alt+I");
            item(m, CODIGO, &t("Show Page Source"), "Ctrl+Alt+U");
            sep(m);
            item(m, LIMPAR_CACHE, &t("Empty Caches"), "Ctrl+Alt+E");
        });
        }
        sub(bar, &t("Window"), |m| {
            item(m, MINIMIZAR, &t("Minimize"), "Ctrl+M");
            item(m, AMPLIAR, &t("Zoom"), "");
            sep(m);
            item(m, ABA_ANT, &t("Show Previous Tab"), "Ctrl+Shift+[");
            item(m, ABA_PROX, &t("Show Next Tab"), "Ctrl+Shift+]");
            item(m, VISAO_ABAS, &t("Show Tab Overview"), "Ctrl+Shift+\\");
            item(m, MOVER_ABA, &t("Move Tab to New Window"), "");
            sep(m);
            let fix = a().abas.get(a().atual).is_some_and(|t| t.fixada);
            item(m, FIXAR_ABA, &if fix { t("Unpin Tab") } else { t("Pin Tab") }, "");
            let mudo = a().abas.get(a().atual).is_some_and(|t| t.mudo);
            item(m, MUDO_ABA, &if mudo { t("Unmute Tab") } else { t("Mute Tab") }, "");
            sep(m);
            let div = a().dividida;
            item(m, DIVIDIR, &if div.is_some_and(|d| !d.1) { t("Close Split View") } else { t("Open in Split View") }, "");
            item(m, PAINEL_LATERAL, &if div.is_some_and(|d| d.1) { t("Close Side Panel") } else { t("Open Next Tab in Side Panel") }, "");
            // as abas tocando som e pausar tudo (como o controle de mídia do Chrome)
            let com_som: Vec<(usize, String)> = a().abas.iter().enumerate().filter(|(_, t)| t.som).map(|(i, t)| (i, if t.titulo.is_empty() { dados::dominio(&t.url) } else { t.titulo.clone() })).collect();
            if let Ok(sm) = CreatePopupMenu() {
                for (k, (_, nome)) in com_som.iter().take(20).enumerate() {
                    item(sm, ABA_SOM + k as u16, &nome.chars().take(60).collect::<String>().replace('&', "&&"), "");
                }
                let w_ = wz(&t("Tabs Playing Audio"));
                let _ = AppendMenuW(m, MF_POPUP | if com_som.is_empty() { MF_GRAYED } else { MF_ENABLED }, sm.0 as usize, pc(&w_));
            }
            append_menu(m, MF_STRING | if com_som.is_empty() { MF_GRAYED } else { MF_ENABLED }, PAUSAR_MIDIA as usize, &t("Pause All Media"));
            sep(m);
            item(m, GERENCIADOR, &t("Browser Task Manager"), "Shift+Esc");
            sep(m);
            for (k, tb) in a().abas.iter().take(70).enumerate() {
                let tt = if tb.inicio { t("Start Page") } else if tb.titulo.is_empty() { dados::dominio(&tb.url) } else { tb.titulo.chars().take(60).collect() };
                append_menu(m, MF_STRING | if k == a().atual { MF_CHECKED } else { MF_UNCHECKED }, (ABA_ITEM + k as u16) as usize, &tt.replace('&', "&&"));
            }
            // as outras janelas do Safari (cada uma é um processo) e Juntar Todas as Janelas
            let outras = outras_janelas();
            sep(m);
            append_menu(m, MF_STRING | if outras.iter().any(|x| x.2) { MF_ENABLED } else { MF_GRAYED }, JUNTAR as usize, &t("Merge All Windows"));
            for (k, (_, titulo, _)) in outras.iter().enumerate().take(20) {
                append_menu(m, MF_STRING, (JANELA_ITEM + k as u16) as usize, &titulo.chars().take(60).collect::<String>().replace('&', "&&"));
            }
        });
        sub(bar, &t("Help"), |m| {
            item(m, AJUDA, &t("Safari Help"), "");
            item(m, AJUSTES, &t("Settings…"), "Ctrl+,");
            item(m, EXTENSOES, &t("Extensions…"), "");
            item(m, PADRAO, &t("Set Safari as Default Browser"), "");
        });
        let velho = a().hmenu;
        a().hmenu = bar;
        let p = wz("MacJanelaMenu");
        let _ = SetPropW(a().hwnd, pc(&p), HANDLE(bar.0));
        if !velho.0.is_null() {
            let _ = DestroyMenu(velho);
        }
    }
}

// ------------------------------------------------------------------ eventos do motor
fn ao_evento(e: web::Ev) {
    use web::Ev;
    match e {
        Ev::Pronto => {
            medir("motor pronto (1ª aba)");
            posicionar();
        }
        Ev::Navegando(id, u) => {
            if let Some(t) = a().aba_mut(id) {
                t.carregando = true;
                // página nova: a tradução da anterior não vale (a faixa volta a oferecer se precisar)
                if t.traducao != traducao::NADA {
                    t.traducao = traducao::NADA;
                    posicionar();
                }
                if !u.is_empty() && !u.starts_with("about:") {
                    t.url = u;
                }
                t.leitor = false;
            }
            invalidar();
        }
        Ev::Fonte(id, u) => {
            if let Some(t) = a().aba_mut(id) {
                if !u.is_empty() && u != "about:blank" {
                    t.url = u;
                    t.inicio = false;
                }
            }
            invalidar();
        }
        Ev::Titulo(id, s) => {
            if let Some(t) = a().aba_mut(id) {
                t.titulo = s;
            }
            if a().aba(id).is_some_and(|t| t.id == a().cur().id) {
                let tt = a().cur().titulo.clone();
                let w_ = wz(if tt.is_empty() { "Safari" } else { &tt });
                unsafe {
                    let _ = SetWindowTextW(a().hwnd, pc(&w_));
                }
            }
            reconstruir_menu();
            invalidar();
        }
        Ev::Historico(id, b, f) => {
            if let Some(t) = a().aba_mut(id) {
                t.voltar = b;
                t.avancar = f;
            }
            invalidar();
        }
        Ev::Concluido(id, _ok) => {
            medir("página carregada");
            guardar_sessao_viva();
            // Senhas: o site tem usuário e senha guardados? preenche
            if let Some((wv, url)) = a().aba(id).and_then(|t| t.wv.clone().map(|w| (w, t.url.clone()))) {
                senhas::preencher(&wv, &url);
            }
            // Tradução: a página está em outro idioma? a faixa oferece
            traducao::detectar(id);
            // o tamanho do texto da aba e os Destaques do site voltam na página nova
            if let Some((wv, url, k)) = a().aba(id).and_then(|t| t.wv.clone().map(|w| (w, t.url.clone(), t.escala_texto))) {
                if k > 0.0 && (k - 1.0).abs() > 0.01 {
                    extras::aplicar_texto(&wv, k);
                }
                aplicar_destaques(&wv, &url);
            }
            // teste: --testar-sugestao abre o campo, escreve "git" e clica na 1ª sugestão (timer 7)
            if tem_arg("--testar-sugestao") {
                static FEITO2: std::sync::Once = std::sync::Once::new();
                FEITO2.call_once(|| unsafe {
                    editar_endereco();
                    teste_log(&format!("campo aberto: {}", ui::campo_ativo()));
                    ui::campo_definir("git");
                    SetTimer(a().hwnd, 7, 900, None);
                });
            }
            // teste: --rolar N rola a página (para ver o efeito da borda de rolagem na foto)
            if let Some(n) = arg_valor("--rolar") {
                if let Some(wv) = a().aba(id).and_then(|t| t.wv.clone()) {
                    web::script(&wv, &format!("window.scrollTo(0,{n})"), |_| {});
                }
            }
            // teste: --testar-menu simula um clique direito na página (DevTools) para conferir o nosso menu
            if tem_arg("--testar-menu") {
                static FEITO: std::sync::Once = std::sync::Once::new();
                if let Some(wv) = a().aba(id).and_then(|t| t.wv.clone()) {
                    FEITO.call_once(|| {
                        for tipo in ["mousePressed", "mouseReleased"] {
                            web::cdp(&wv, "Input.dispatchMouseEvent", &format!(r#"{{"type":"{tipo}","x":300,"y":200,"button":"right","clickCount":1}}"#));
                        }
                    });
                }
            }
            // a janela-filha do motor só existe depois da 1ª página: recorta agora
            recortar_paginas();
            a().popup_bloqueado.clear();
            // por site: o zoom lembrado e o Leitor automático
            if let Some(t) = a().aba_mut(id) {
                let dom = dados::dominio(&t.url);
                if let Some((_, z)) = dados::zoom_sites().into_iter().find(|x| x.0 == dom) {
                    t.zoom = z;
                    if let Some(c) = &t.ctl {
                        unsafe {
                            let _ = c.SetZoomFactor(z);
                        }
                    }
                }
                if !t.leitor && !dom.is_empty() && dados::leitor_sites().contains(&dom) {
                    if let Some(wv) = t.wv.clone() {
                        t.leitor = true;
                        web::leitor(&wv, true, escuro());
                    }
                }
            }
            let privado = a().privado;
            if let Some(t) = a().aba_mut(id) {
                t.carregando = false;
                if !privado && !t.inicio {
                    dados::anotar_visita(&t.titulo, &t.url);
                    let l = dados::Link { titulo: t.titulo.clone(), url: t.url.clone(), quando: dados::agora(), ..Default::default() };
                    if let Some(v) = HIST_MENU.get().as_mut() {
                        v.retain(|x| x.url != l.url);
                        v.insert(0, l);
                        v.truncate(15);
                    }
                }
                if let Some(wv) = t.wv.clone() {
                    if app2d::modo_foto() {
                        web::capturar(id, &wv);
                    }
                }
            }
            reconstruir_menu();
            invalidar();
        }
        Ev::Icone(id, png) => {
            let dom = a().aba(id).map(|t| dados::dominio(&t.url)).unwrap_or_default();
            if !dom.is_empty() && !a().privado {
                let p = dados::pasta().join("icones");
                let _ = std::fs::create_dir_all(&p);
                let _ = std::fs::write(p.join(format!("{dom}.png")), &png);
                a().icones_dom.insert(dom, png.clone());
            }
            if let Some(t) = a().aba_mut(id) {
                t.icone = Some(png);
            }
            a().bitmaps.remove(&(id, 0));
            invalidar();
        }
        Ev::Cor(id, s) => {
            if let Some(t) = a().aba_mut(id) {
                t.cor = ui::cor_css(&s);
            }
            invalidar();
        }
        Ev::Foco(id) => {
            // Tela dividida (metade): clicar na outra página faz dela a atual (a barra mostra o endereço dela)
            if let Some((outra, false)) = a().dividida {
                if outra == id {
                    if let Some(i) = a().abas.iter().position(|t| t.id == id) {
                        let antes = a().cur().id;
                        a().atual = i;
                        a().dividida = Some((antes, false));
                        reconstruir_menu();
                        invalidar();
                    }
                }
            }
        }
        Ev::NovaJanela(u, origem) => {
            // Containers: o link aberto de uma aba num container fica no mesmo container
            let container = a().aba(origem).map(|t| t.container.clone()).unwrap_or_default();
            // web app: um link para outra janela abre no Safari de sempre
            // (extensões vindas do Chrome abrem a página de boas-vindas ao instalar: lá já foram vistas)
            if !container.is_empty() && a().app_web.is_empty() {
                web::soltar_janela(origem);
                nova_aba_em_container(Some(&u), &container);
            } else if !a().app_web.is_empty() {
                web::soltar_janela(origem);
                abrir_janela(format!("{} \"{u}\"", args_desta_janela()).trim_start());
            } else if tick() >= a().silencio_ate {
                let i = nova_aba(Some(&u), true);
                if let Some(nova) = a().abas.get(i).map(|t| t.id) {
                    web::janela_para_aba(origem, nova);
                }
            } else {
                web::soltar_janela(origem);
            }
        }
        Ev::Busca(n, i) => {
            if let Some(b) = &mut a().busca {
                b.total = n;
                b.atual = i;
            }
            invalidar();
        }
        Ev::Captura(id, png) => {
            if let Some(t) = a().aba_mut(id) {
                t.miniatura = Some(png);
            }
            a().bitmaps.remove(&(id, 1));
            // um painel de vidro esperava esta foto
            if a().sobre_espera.as_ref().is_some_and(|x| x.0 == id) {
                unsafe {
                    let _ = KillTimer(a().hwnd, 12);
                }
                a().sobre_sem_foto = false;
                a().sobre = a().sobre_espera.take().map(|x| x.1);
                posicionar();
            }
            // o painel de senha esperava esta foto
            if a().senha_espera.as_ref().is_some_and(|x| x.0 == id) {
                unsafe {
                    let _ = KillTimer(a().hwnd, 11);
                }
                a().senha_sem_foto = false;
                a().senha_pedido = a().senha_espera.take().map(|x| x.1);
                posicionar();
            }
            invalidar();
        }
        Ev::Download => {
            unsafe {
                SetTimer(a().hwnd, 2, 500, None);
            }
            invalidar();
        }
        Ev::Som(id, tocando, mudo) => {
            if let Some(t) = a().aba_mut(id) {
                t.som = tocando;
                t.mudo = mudo;
            }
            reconstruir_menu();
            invalidar();
        }
        Ev::TelaCheia(id, on) => {
            // entrar: só a aba da frente; sair: só a aba que entrou (uma aba de fundo saindo não mexe na da frente)
            let da_frente = a().aba(id).is_some_and(|t| t.id == a().cur().id);
            if (on && da_frente) || (!on && a().video_cheio && a().video_cheio_aba == id) {
                a().video_cheio = on;
                a().video_cheio_aba = if on { id } else { 0 };
                if on && !a().tela_cheia {
                    tela_cheia(true);
                    a().cheia_pelo_video = true;
                } else if !on && a().cheia_pelo_video {
                    a().cheia_pelo_video = false;
                    tela_cheia(false);
                }
                posicionar();
                invalidar();
            }
        }
        Ev::ExtBaixada(id, pasta, ok) => {
            if ok {
                extensoes::adicionar_pasta(&pasta);
            } else {
                a().instalando.retain(|x| *x != id);
                a().aviso_ext = t("The extension couldn't be downloaded from the Chrome Web Store.");
            }
            invalidar();
        }
        Ev::Menu(pm) => menu_da_pagina(*pm),
        Ev::Permissao(pp) => unsafe {
            // como a folha do Safari: "“site” quer usar a sua câmera"
            let nome = match pp.tipo.as_str() {
                "microphone" => t("your microphone"),
                "camera" => t("your camera"),
                "location" => t("your current location"),
                "notifications" => t("to send you notifications"),
                "clipboard" => t("your clipboard"),
                "downloads" => t("to download multiple files"),
                _ => t("a feature of your computer"),
            };
            let q = format!("“{}” {} {}", pp.dominio, t("would like to use"), nome);
            let sim = message_box(&q, "Safari", MB_YESNO | MB_ICONQUESTION) == IDYES;
            if a().privado {
                dados::guardar_permissao_sessao(&pp.dominio, &pp.tipo, sim);
            } else {
                dados::guardar_permissao(&pp.dominio, &pp.tipo, sim);
            }
            let _ = pp.args.SetState(if sim { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY });
            let _ = pp.adiar.Complete();
        },
        Ev::ExtAtualizada(id, pasta, nova) => extensoes::trocar_versao(&id, &pasta, &nova),
        Ev::PopupBloqueado(u) => {
            a().popup_bloqueado = u;
            invalidar();
        }
        Ev::PerguntarDownload(pd) => unsafe {
            let caminho = pd.sugerido.clone();
            let nome = std::path::Path::new(&caminho).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            match pick_file(true, &[("*", "*.*")], None, Some(&nome)) {
                Some(f) => {
                    let w_ = wz(&f);
                    let _ = pd.args.SetResultFilePath(pc(&w_));
                    if let Ok(op) = pd.args.DownloadOperation() {
                        a().downloads.push(Download { op: Some(op), caminho: f, recebido: 0, total: 0, estado: 0, pausado: false });
                        SetTimer(a().hwnd, 2, 500, None);
                    }
                }
                None => {
                    let _ = pd.args.SetCancel(true);
                }
            }
            let _ = pd.adiar.Complete();
            invalidar();
        },
        Ev::PdfPagina(g, i, w, h, img, total) => pdf::chegou(g, i, w, h, img, total),
        Ev::PdfErro(g, e) => pdf::erro(g, &e),
        Ev::ResumoIA(g, titulo, r) => {
            // o painel ainda espera este resumo (fechado ou trocado: descarta)
            if g == extras::RESUMO_GERACAO.load(std::sync::atomic::Ordering::SeqCst) {
                let s = match r {
                    Ok((linhas, origem)) => extras::Sobre::Resumo(titulo, linhas, origem),
                    Err(e) => extras::Sobre::Resumo(titulo, e.lines().map(str::to_string).collect(), format!("!{}", t("The page couldn't be summarized."))),
                };
                if matches!(a().sobre, Some(extras::Sobre::Resumindo(..))) {
                    a().sobre = Some(s);
                    invalidar();
                } else if a().sobre_espera.as_ref().is_some_and(|x| matches!(x.1, extras::Sobre::Resumindo(..))) {
                    if let Some(x) = a().sobre_espera.as_mut() {
                        x.1 = s;
                    }
                } else {
                    abrir_sobre(s);
                }
            }
        }
        Ev::SincronizadoPasta(l, avisar) => sincronia::juntar(&l, avisar),
        Ev::Traduzido(id, i0, v, fim) => traducao::aplicar(id, i0, &v, fim),
        Ev::ErroTraducao(id) => traducao::erro(id),
        // com as animações líquidas, o balão de vidro saindo do campo (como no Safari); senão a caixa do Windows
        Ev::SalvarSenha(site, usuario, senha) => {
            if liq::ligado() && a().vista == Vista::Pagina {
                // a foto da página fica no lugar dela enquanto o painel está aberto: tira primeiro, abre quando chegar
                if let Some(wv) = wv_atual() {
                    let id = a().cur().id;
                    a().senha_espera = Some((id, (site, usuario, senha)));
                    web::capturar(id, &wv);
                    // a foto não chegou em 300 ms (ou o motor falhou): abre mesmo assim, com a página à vista
                    unsafe {
                        SetTimer(a().hwnd, 11, 300, None);
                    }
                } else {
                    a().senha_sem_foto = true;
                    a().senha_pedido = Some((site, usuario, senha));
                    posicionar();
                    invalidar();
                }
            } else {
                senhas::perguntar_salvar(&site, &usuario, &senha);
            }
        }
        Ev::Desbloqueio(ok, l_, t_, r_, b_) => senhas::resposta_desbloqueio(ok, rf(l_, t_, r_, b_)),
        Ev::Sincronizado(l) => {
            let r = chrome::aplicar_sincronizacao(&l);
            a().favoritos = dados::favoritos();
            a().historico = dados::historico();
            HIST_MENU.get().take();
            extensoes::instalar_pendentes();
            a().aviso_import = resumo_import(&r);
            reconstruir_menu();
            invalidar();
        }
        Ev::Pdf(caminho, ok) => {
            if !ok {
                message_box(&t("The PDF couldn't be saved."), "Safari", MB_OK | MB_ICONWARNING);
            } else {
                let _ = caminho;
            }
        }
        Ev::Fechar(id) => {
            if let Some(i) = a().abas.iter().position(|t| t.id == id) {
                fechar_aba(i);
            }
        }
    }
}

fn atualizar_downloads() {
    let mut ativo = false;
    for d in &mut a().downloads {
        let Some(op) = &d.op else { continue };
        unsafe {
            let _ = op.BytesReceived(&mut d.recebido);
            let _ = op.TotalBytesToReceive(&mut d.total);
            let mut st = COREWEBVIEW2_DOWNLOAD_STATE::default();
            let _ = op.State(&mut st);
            d.estado = if st == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
                1
            } else if st == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                2
            } else {
                0
            };
        }
        if d.estado == 0 {
            ativo = true;
        }
    }
    if !ativo {
        unsafe {
            let _ = KillTimer(a().hwnd, 2);
        }
    }
    invalidar();
}

// ------------------------------------------------------------------ janela
fn criar_janela() -> Option<HWND> {
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).ok()?.into();
        let cls = wz("SafariJanela");
        let icone = LoadIconW(inst, comum::windows::core::PCWSTR(1 as *const u16)).unwrap_or_default();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc_),
            hInstance: inst,
            lpszClassName: pc(&cls),
            hIcon: icone,
            hIconSm: icone,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        });
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(mon, &mut mi);
        // a escala do monitor onde a janela abre (com monitores de escalas diferentes, a do sistema errava o tamanho)
        let (mut dx, mut dy) = (0u32, 0u32);
        let dpi = if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 { dx } else { GetDpiForSystem() };
        let k = dpi as f32 / 96.0;
        let wk = mi.rcWork;
        let (ww, hh) = if app2d::modo_foto() {
            (arg_valor("--largura").and_then(|v| v.parse::<f32>().ok()).unwrap_or(1108.0), arg_valor("--altura").and_then(|v| v.parse::<f32>().ok()).unwrap_or(690.0))
        } else {
            (1180.0f32.min((wk.right - wk.left) as f32 / k - 60.0), 800.0f32.min((wk.bottom - wk.top) as f32 / k - 40.0))
        };
        let (ww, hh) = ((ww * k) as i32, (hh * k) as i32);
        let titulo = wz("Safari");
        let h = CreateWindowExW(
            WS_EX_APPWINDOW,
            pc(&cls),
            pc(&titulo),
            WS_POPUP | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_CLIPCHILDREN,
            wk.left + (wk.right - wk.left - ww) / 2,
            wk.top + (wk.bottom - wk.top - hh) / 2,
            ww,
            hh,
            None,
            None,
            inst,
            None,
        )
        .ok()?;
        app2d::s().wnd = h;
        let d = BOOL::from(escuro());
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &d as *const _ as _, 4);
        let _ = DwmExtendFrameIntoClientArea(h, &MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 });
        let canto = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &canto as *const _ as _, 4);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        if !app2d::modo_foto() {
            app2d::lembrar(h);
        }
        Some(h)
    }
}

unsafe fn hit_test(h: HWND, l: LPARAM) -> LRESULT {
    let p = screen_to_client(h, l);
    let mut rc = RECT::default();
    let _ = GetClientRect(h, &mut rc);
    let s_ = GetDpiForWindow(h).max(96) as f32 / 96.0;
    let b = (6.0 * s_) as i32;
    if a().tela_cheia {
        return LRESULT(HTCLIENT as isize);
    }
    if !IsZoomed(h).as_bool() {
        let e = match (p.y < b, p.y >= rc.bottom - b, p.x < b, p.x >= rc.right - b) {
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
        if e != HTCLIENT {
            return LRESULT(e as isize);
        }
    }
    let (x, y) = (p.x as f32 / s_, p.y as f32 / s_);
    let l = ui::layout();
    let controle = a().hits.iter().any(|(r, _)| in_rect(r, x, y));
    let arrasta = !controle && (y < l.barra.bottom || (l.abas.bottom > l.abas.top && in_rect(&l.abas, x, y) && !a().hits.iter().any(|(r, ac)| matches!(ac, Acao::Aba(_)) && in_rect(r, x, y))));
    LRESULT(if arrasta && x >= l.barra.left - 300.0 { HTCAPTION } else { HTCLIENT } as isize)
}

fn clique(x: f32, y: f32, direito: bool, duplo: bool) {
    let hits = a().hits.clone();
    // botão direito na barra de ferramentas (fora do campo de endereço): personalizar, como no Mac
    if direito && y < ui::BARRA && !hits.iter().any(|(r, ac)| matches!(ac, Acao::Endereco) && in_rect(r, x, y)) {
        ui::menu_barra(x, y);
        return;
    }
    // clicar fora do botão da extensão fecha o popup aberto (o botão abre/fecha ele mesmo)
    if !hits.iter().any(|(r, ac)| matches!(ac, Acao::Extensao(_)) && in_rect(r, x, y)) {
        extensoes::fechar_popup();
    }
    let Some((r, ac)) = hits.iter().rev().find(|(r, _)| in_rect(r, x, y)).copied() else {
        if duplo {
            comando(cmd::AMPLIAR);
        }
        return;
    };
    let h = a().hwnd;
    let luz = match ac {
        Acao::Fechar => 0,
        Acao::Minimizar => 1,
        Acao::Ampliar => 2,
        _ => -1,
    };
    if luz >= 0 && !comum::elastico::segurar(h, luz) {
        return;
    }
    unsafe {
        match ac {
            Acao::Fechar => {
                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            Acao::Minimizar => {
                let _ = ShowWindow(h, SW_MINIMIZE);
            }
            Acao::Ampliar => comando(if a().tela_cheia { cmd::TELA_CHEIA } else { cmd::AMPLIAR }),
            Acao::Lateral => comando(cmd::LATERAL),
            Acao::Grupos => ui::menu_grupos(r),
            Acao::Voltar => comando(cmd::VOLTAR),
            Acao::Avancar => comando(cmd::AVANCAR),
            Acao::Endereco => editar_endereco(),
            Acao::MenuPagina => ui::menu_pagina(r),
            Acao::Recarregar => comando(if a().cur().carregando { cmd::PARAR } else { cmd::RECARREGAR }),
            Acao::Compartilhar => ui::menu_compartilhar(),
            Acao::Ajustes => comando(cmd::AJUSTES),
            Acao::NovaAba => comando(cmd::NOVA_ABA),
            Acao::VisaoAbas => comando(cmd::VISAO_ABAS),
            Acao::Downloads => ui::menu_downloads(),
            Acao::Som(i) => alternar_mudo(i),
            Acao::Pasta(k) => ui::menu_pasta(k, r),
            Acao::BuscaHistorico => ui::editar_busca_historico(r),
            Acao::BuscaAbas => ui::editar_busca_abas(),
            Acao::Traduzir => traducao::traduzir(a().cur().id),
            Acao::MostrarOriginal => traducao::original(a().cur().id),
            Acao::FecharTraducao => traducao::dispensar(a().cur().id),
            Acao::Grupo(k) => trocar_grupo(k),
            Acao::AbrirPopup => {
                let u = std::mem::take(&mut a().popup_bloqueado);
                if !u.is_empty() {
                    nova_aba(Some(&u), true);
                }
            }
            Acao::Fav(op, i) => ui::editar_favorito(op, i, r),
            Acao::FavGeral(op) => ui::favoritos_geral(op, r),
            Acao::PainelAjustes(k) => {
                a().painel = k;
                a().rolagem = 0.0;
                if k == 4 || k == 6 {
                    a().chrome_perfis = chrome::perfis();
                }
                if k == 5 {
                    extensoes::listar();
                }
                invalidar();
            }
            Acao::Extensao(i) => {
                let s_ = sc();
                let p = to_screen(h, (r.left * s_) as i32, (r.bottom * s_) as i32);
                let dir = to_screen(h, (r.right * s_) as i32, 0).x;
                let tem_popup = a().extensoes.get(i).is_some_and(|e| e.popup.is_some());
                if direito || !tem_popup {
                    ui::menu_extensao(i, r);
                } else {
                    extensoes::abrir_popup(i, p.x, p.y, dir);
                }
            }
            Acao::InstalarExt => {
                if let Some(id) = extensoes::id_da_loja(&a().cur().url.clone()) {
                    extensoes::instalar_da_loja(&id);
                }
            }
            Acao::Sugestao(k) => {
                teste_log(&format!("clique na sugestão {k} de {}", a().sugestoes.len()));
                if let Some(sg) = a().sugestoes.get(k).cloned() {
                    teste_log(&format!("indo para {}", sg.url));
                    a().sugestoes.clear();
                    if rapido::usar(&sg.url) {
                        ui::fechar_campo(0);
                    } else {
                        ir_para(&sg.url);
                    }
                }
            }
            Acao::SenhaSalvar => {
                if let Some((site, usuario, senha)) = a().senha_pedido.clone() {
                    senhas::guardar(&site, &usuario, &senha);
                }
                fechar_pedido_senha();
            }
            Acao::SenhaAgoraNao => fechar_pedido_senha(),
            Acao::FecharSobre => fechar_sobre(),
            Acao::Pdf(id) => pdf::botao(id, r),
            Acao::CopiarResumo => {
                if let Some(extras::Sobre::Resumo(_, frases, _)) = a().sobre.clone() {
                    let _ = clipboard_set_text(a().hwnd, &frases.join("\n\n"));
                }
                fechar_sobre();
            }
            Acao::EncerrarProcesso(pid) => extras::encerrar(pid),
            Acao::SenhaNunca => {
                if let Some((site, _, _)) = a().senha_pedido.clone() {
                    dados::marcar_senha_nunca(&site);
                }
                fechar_pedido_senha();
            }
            Acao::Aba(i) => {
                if direito {
                    ui::menu_aba(i);
                } else if a().vista == Vista::VisaoAbas && liq::ligado() && i < a().abas.len() && a().abas[i].miniatura.is_some() {
                    // Animações líquidas: a foto da aba cresce do cartão até a página numa mola; a janela do motor
                    // só aparece quando ela assenta
                    liq::zoom_abrir(a().abas[i].id, r, r);
                    mostrar_aba(i);
                    liq::zoom_alvo(ui::layout().pagina);
                } else if a().vista == Vista::VisaoAbas || i != a().atual {
                    mostrar_aba(i);
                } else if a().ajustes.layout == "compacto" {
                    editar_endereco();
                }
            }
            Acao::FecharAba(i) => fechar_aba(i),
            Acao::Link(k, i) => ui::abrir_link(k, i, direito),
            Acao::Secao(s) => {
                // clicar na seção aberta recolhe (a setinha ao lado do nome)
                a().secao_aberta = !(a().secao == s && a().secao_aberta);
                a().secao = s;
                if s == Secao::Historico {
                    a().historico = dados::historico();
                }
                invalidar();
            }
            Acao::Personalizar => ui::menu_personalizar(r),
            Acao::BuscaAnterior => buscar_de_novo(true, false),
            Acao::BuscaProxima => buscar_de_novo(false, false),
            Acao::BuscaFim => comando(cmd::BUSCAR),
            Acao::BuscaCampo => ui::editar_busca(),
            Acao::Ajuste(k) => ui::mudar_ajuste(k, r),
            Acao::Perfil => ui::menu_perfis(r),
            Acao::PadraoNavegador => padrao::tornar_padrao(),
            Acao::LimparHistorico => comando(cmd::LIMPAR_HIST),
            Acao::Nada => {}
        }
    }
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_NCCALCSIZE if w_.0 != 0 => {
                if IsZoomed(h).as_bool() {
                    let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                    let dpi = GetDpiForWindow(h);
                    let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let x = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
                    let y = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
                    p.rgrc[0].left += x;
                    p.rgrc[0].right -= x;
                    p.rgrc[0].top += y;
                    p.rgrc[0].bottom -= y;
                }
                return LRESULT(0);
            }
            WM_NCHITTEST => return hit_test(h, l),
            WM_NCLBUTTONDBLCLK if w_.0 == HTCAPTION as usize => {
                comando(cmd::AMPLIAR);
                return LRESULT(0);
            }
            WM_NCACTIVATE => {
                a().ativo = w_.0 != 0;
                sem_borda_dwm();
                invalidar();
                return LRESULT(1);
            }
            WM_PAINT => return wm_paint(h, pintar_medindo),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                on_size(l);
                ui::vidro_tamanho();
                aplicar_cantos();
                posicionar();
                if let Some(ctl) = a().abas.get(a().atual).and_then(|t| t.ctl.clone()) {
                    let _ = ctl.NotifyParentWindowPositionChanged();
                }
                return LRESULT(0);
            }
            WM_MOVE => {
                for t in &a().abas {
                    if let Some(c) = &t.ctl {
                        let _ = c.NotifyParentWindowPositionChanged();
                    }
                }
            }
            WM_DPICHANGED => {
                on_dpi(w_, l);
                posicionar();
                return LRESULT(0);
            }
            WM_GETMINMAXINFO => {
                let i = &mut *(l.0 as *mut MINMAXINFO);
                let s_ = GetDpiForWindow(h).max(96) as f32 / 96.0;
                i.ptMinTrackSize.x = (560.0 * s_) as i32;
                i.ptMinTrackSize.y = (360.0 * s_) as i32;
                // janela WS_POPUP maximiza no monitor inteiro (por cima da barra de menus e do Dock): limita à área de
                // trabalho, com a borda que o WM_NCCALCSIZE tira de volta quando ampliada
                let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let dpi = GetDpiForWindow(h);
                    let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
                    let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad;
                    let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad;
                    let (wk, mo) = (mi.rcWork, mi.rcMonitor);
                    i.ptMaxPosition = POINT { x: wk.left - mo.left - fx, y: wk.top - mo.top - fy };
                    i.ptMaxSize = POINT { x: wk.right - wk.left + 2 * fx, y: wk.bottom - wk.top + 2 * fy };
                    i.ptMaxTrackSize = POINT { x: i.ptMaxSize.x.max(i.ptMaxTrackSize.x), y: i.ptMaxSize.y.max(i.ptMaxTrackSize.y) };
                }
                return LRESULT(0);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if !app2d::modo_foto() {
                    semaforo::ler(true);
                    conferir_tema();
                }
                sem_borda_dwm();
                invalidar();
            }
            WM_ACTIVATE => {
                if a().tela_cheia {
                    // em tela cheia fica por cima da barra de menus e do Dock só enquanto está na frente
                    let _ = SetWindowPos(h, if loword(w_.0) != 0 { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                if loword(w_.0) != 0 {
                    reler_listas();
                    if let Some(ctl) = a().abas.get(a().atual).and_then(|t| t.ctl.clone()) {
                        if !a().cur().inicio && a().vista == Vista::Pagina && !a().editando {
                            let _ = ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                        }
                    }
                }
            }
            WM_CTLCOLOREDIT => return ui::cor_campo(HDC(w_.0 as *mut _)),
            WM_FIELDLOST => {
                let fh = app2d::s().field.h;
                if !fh.0.is_null() && GetFocus() != fh {
                    field_close();
                }
                return LRESULT(0);
            }
            WM_COMMAND => {
                let id = loword(w_.0) as u16;
                // EN_CHANGE do campo de busca na página
                if hiword(w_.0) == 0x0300 {
                    if a().vista == Vista::Historico && (l.0 as *mut std::ffi::c_void) == app2d::s().field.h.0 {
                        let mut b = [0u16; 512];
                        let n = GetWindowTextW(app2d::s().field.h, &mut b) as usize;
                        a().filtro = String::from_utf16_lossy(&b[..n]);
                        a().rolagem = 0.0;
                        invalidar();
                        return LRESULT(0);
                    }
                    if a().busca.is_some() && (l.0 as *mut std::ffi::c_void) == app2d::s().field.h.0 {
                        let mut b = [0u16; 512];
                        let n = GetWindowTextW(app2d::s().field.h, &mut b) as usize;
                        busca_mudou(String::from_utf16_lossy(&b[..n]), false);
                    }
                    return LRESULT(0);
                }
                if l.0 == 0 {
                    comando(id);
                }
                return LRESULT(0);
            }
            WM_CMD => {
                comando(w_.0 as u16);
                return LRESULT(0);
            }
            WM_WEB => {
                let e = *Box::from_raw(l.0 as *mut web::Ev);
                ao_evento(e);
                return LRESULT(0);
            }
            WM_TIMER => {
                if w_.0 == 15 {
                    if ui::lateral_sobre_aberta().is_some() {
                        if let Some(wv) = wv_atual() {
                            web::capturar(a().cur().id, &wv);
                        }
                    } else {
                        let _ = KillTimer(h, 15);
                    }
                }
                if w_.0 == 14 {
                    let _ = KillTimer(h, 14);
                    recortar_paginas();
                }
                if w_.0 == 12 {
                    // o painel de vidro esperou a foto da página e ela não veio: abre sem cobrir a página
                    let _ = KillTimer(h, 12);
                    if let Some((_, s)) = a().sobre_espera.take() {
                        a().sobre_sem_foto = true;
                        a().sobre = Some(s);
                        posicionar();
                        invalidar();
                    }
                }
                if w_.0 == 13 {
                    extras::economizar();
                }
                if w_.0 == 11 {
                    // o painel de senha esperou a foto da página e ela não veio: abre sem cobrir a página
                    let _ = KillTimer(h, 11);
                    if let Some((_, pedido)) = a().senha_espera.take() {
                        a().senha_sem_foto = true;
                        a().senha_pedido = Some(pedido);
                        posicionar();
                        invalidar();
                    }
                }
                if w_.0 == 2 {
                    atualizar_downloads();
                }
                if w_.0 == 4 {
                    vigiar_tela_cheia();
                }
                if w_.0 == 5 && ui::tique_anim() {
                    posicionar();
                }
                if w_.0 == 6 {
                    ui::vigiar_menu();
                }
                if w_.0 == 8 {
                    let _ = KillTimer(h, 8);
                    invalidar();
                }
                if w_.0 == 9 {
                    // o cursor do campo pisca
                    invalidar();
                }
                if w_.0 == 10 {
                    static SEG: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                    if SEG.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 10 == 9 {
                        relatorio_de_ritmo();
                    }
                    // teste: --testar-temas passa por Golden Gate, Tahoe, Sequoia e volta ao Golden Gate (1 por segundo)
                    if tem_arg("--testar-temas") {
                        static PASSO: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                        let k = PASSO.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let (liquid, aqua) = match k {
                            0 => (true, true),
                            1 => (true, false),
                            2 => (false, false),
                            _ => (true, true),
                        };
                        semaforo::forcar(semaforo::Estado { liquid, aqua, ..Default::default() });
                    }
                    conferir_tema();
                }
                if w_.0 == 7 {
                    let _ = KillTimer(h, 7);
                    let c = ui::ret_campo();
                    teste_log(&format!("sugestões: {}  editando: {}  campo: {}", a().sugestoes.len(), a().editando, ui::campo_ativo()));
                    let s_ = sc();
                    let (x, y) = (((c.left + c.right) / 2.0 * s_) as isize, ((c.bottom + 51.0) * s_) as isize);
                    let _ = PostMessageW(h, WM_LBUTTONDOWN, WPARAM(1), LPARAM((y << 16) | x));
                    let _ = PostMessageW(h, WM_LBUTTONUP, WPARAM(0), LPARAM((y << 16) | x));
                }
                if w_.0 == 3 {
                    // a linha de carregamento anda enquanto a aba carrega
                    if !a().abas.iter().any(|t| t.carregando && !t.inicio) {
                        let _ = KillTimer(h, 3);
                    }
                    invalidar();
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let s_ = sc();
                let p = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                if a().arrastando.is_some() && w_.0 & 1 != 0 {
                    arrastar_aba_para(p.0, p.1);
                }
                if ui::campo_ativo() && w_.0 & 1 != 0 {
                    ui::arrastar_campo(p.0, false);
                }
                if a().vista == Vista::Pdf && w_.0 & 1 != 0 {
                    pdf::mover(p.0, p.1);
                }
                if p != a().mouse {
                    a().mouse = p;
                    let luzes = p.1 < 40.0 && p.0 < 90.0;
                    if luzes != a().luzes {
                        a().luzes = luzes;
                    }
                    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut tme);
                    invalidar();
                }
                return LRESULT(0);
            }
            0x02A3 => {
                // WM_MOUSELEAVE
                ui::esconder_previa();
                a().mouse = (-1.0, -1.0);
                a().luzes = false;
                invalidar();
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let l = ui::layout();
                let (mx, my) = a().mouse;
                if in_rect(&l.abas, mx, my) || (a().ajustes.layout == "compacto" && my < ui::BARRA) {
                    a().rolagem_abas = (a().rolagem_abas - wheel_delta(w_) / 120.0 * 60.0).max(0.0);
                    invalidar();
                    return LRESULT(0);
                }
                if a().vista != Vista::Pagina || a().cur().inicio {
                    let mx = (a().rolagem_total).max(0.0);
                    a().rolagem = (a().rolagem - wheel_delta(w_) / 120.0 * 60.0).clamp(0.0, mx);
                    invalidar();
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDBLCLK => {
                let s0 = sc();
                let (cx, cy) = (get_x_lparam(l) as f32 / s0, get_y_lparam(l) as f32 / s0);
                // clique dentro do campo aberto: só mexe no cursor
                if ui::campo_ativo() && m != WM_RBUTTONUP && ui::campo_contem(cx, cy) {
                    ui::clique_campo(cx, (w_.0 & 4) != 0, m == WM_LBUTTONDBLCLK);
                    SetCapture(h);
                    return LRESULT(0);
                }
                // o PDF aberto: a caneta, o marca-texto, o texto e a assinatura começam aqui
                if m == WM_LBUTTONDOWN && pdf::baixo(cx, cy) {
                    SetCapture(h);
                    invalidar();
                    return LRESULT(0);
                }
                // o clique numa sugestão: fechar o campo apagava a lista antes de o clique ser lido
                let sugestoes = a().sugestoes.clone();
                ui::fechar_campo(0);
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                a().sugestoes = sugestoes;
                a().editando = false;
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                clique(x, y, m == WM_RBUTTONUP, m == WM_LBUTTONDBLCLK);
                a().sugestoes.clear();
                if m == WM_LBUTTONDOWN && !a().editando {
                    if let Some((_, Acao::Aba(i))) = a().hits.clone().iter().rev().find(|(r, _)| in_rect(r, x, y)) {
                        a().arrastando = Some(*i);
                        SetCapture(h);
                    }
                }
                posicionar();
                invalidar();
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                if a().vista == Vista::Pdf {
                    pdf::cima();
                    let _ = ReleaseCapture();
                }
                if ui::campo_ativo() {
                    let _ = ReleaseCapture();
                    ui::arrastar_campo(get_x_lparam(l) as f32 / sc(), true);
                }
                if let Some(i) = a().arrastando.take() {
                    let _ = ReleaseCapture();
                    // soltou longe da barra (fora da janela): a aba vira uma janela nova, como no Safari
                    let mut c = POINT::default();
                    let mut wr = RECT::default();
                    let _ = GetCursorPos(&mut c);
                    let _ = GetWindowRect(h, &mut wr);
                    let longe = (60.0 * sc()) as i32;
                    let fora = c.y < wr.top - longe || c.y > wr.top + (ui::layout().abas.bottom * sc()) as i32 + longe * 2 || c.x < wr.left - longe || c.x > wr.right + longe;
                    if fora && a().abas.len() > 1 && i < a().abas.len() && !a().abas[i].inicio {
                        if let Some(alvo) = janela_safari_em(c).filter(|_| !a().abas[i].fixada) {
                            // em cima de outra janela do mesmo perfil: a aba passa para ela (como no Safari)
                            let w_: Vec<u16> = a().abas[i].url.encode_utf16().collect();
                            let cd = COPYDATASTRUCT { dwData: COPIA_JUNTAR, cbData: (w_.len() * 2) as u32, lpData: w_.as_ptr() as *mut _ };
                            SendMessageW(alvo, WM_COPYDATA, WPARAM(h.0 as usize), LPARAM(&cd as *const _ as isize));
                            let _ = SetForegroundWindow(alvo);
                            fechar_aba(i);
                        } else {
                            a().atual = i;
                            comando(cmd::MOVER_ABA);
                        }
                    }
                }
                return LRESULT(0);
            }
            WM_MBUTTONUP => {
                let s_ = sc();
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                if let Some((_, Acao::Aba(i))) = a().hits.clone().iter().rev().find(|(r, _)| in_rect(r, x, y)) {
                    fechar_aba(*i);
                }
                return LRESULT(0);
            }
            WM_CHAR if ui::campo_ativo() => {
                ui::caracter(w_.0 as u32);
                return LRESULT(0);
            }
            WM_KILLFOCUS if ui::campo_ativo() => {
                // a página (ou outro app) pegou o foco: fecha o campo, como o Safari
                ui::fechar_campo(0);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if ui::campo_ativo() && ui::tecla_campo(w_.0 as u16) {
                    return LRESULT(0);
                }
                if let Some(c) = atalho(w_.0 as u16) {
                    comando(c);
                    return LRESULT(0);
                }
            }
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                return LRESULT(0);
            }
            WM_QUERYENDSESSION => return LRESULT(1),
            WM_ENDSESSION if w_.0 != 0 => {
                // o Windows vai desligar: todas as janelas guardam as abas (voltam juntas)
                if !a().privado && a().app_web.is_empty() {
                    let v: Vec<String> = a().abas.iter().filter(|t| !t.fixada && !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect();
                    dados::salvar_sessao_janela(std::process::id(), &v);
                    guardar_grupo_atual();
                }
                return LRESULT(0);
            }
            WM_JUNTAR => {
                // só junta com o mesmo perfil (e nunca a janela privada)
                if !a().privado {
                    mandar_abas(HWND(w_.0 as *mut _));
                }
                return LRESULT(0);
            }
            WM_COPYDATA => {
                let cd = &*(l.0 as *const COPYDATASTRUCT);
                if cd.dwData == COPIA_JUNTAR && !cd.lpData.is_null() {
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2));
                    for u in s.lines().filter(|x| !x.is_empty()) {
                        nova_aba(Some(u), false);
                        a().atual = a().abas.len() - 1;
                    }
                    // a última que chegou fica na frente (com o motor no lugar)
                    mostrar_aba(a().abas.len() - 1);
                    reconstruir_menu();
                    invalidar();
                }
                return LRESULT(1);
            }
            WM_DESTROY => {
                if !a().privado && !app2d::modo_foto() && a().app_web.is_empty() {
                    guardar_grupo_atual();
                    // a sessão: se ficaram outras janelas, esta foi fechada de propósito (não volta); se é a última,
                    // as abas dela ficam para a próxima abertura junto com as das que fecharam ao sair do Windows
                    let v: Vec<String> = a().abas.iter().filter(|t| !t.fixada && !t.inicio && !t.url.is_empty()).map(|t| t.url.clone()).collect();
                    if outras_janelas().iter().any(|x| x.2) {
                        dados::apagar_sessao_janela(std::process::id());
                    } else {
                        dados::salvar_sessao_janela(std::process::id(), &v);
                    }
                    // Sincronizar entre computadores: o arquivo deste PC com o que ficou
                    sincronia::gravar_este_pc();
                    // Apagar cookies e dados dos sites ao fechar: a última janela do perfil marca; a próxima abertura
                    // apaga antes de carregar as páginas (e já tenta agora)
                    if a().ajustes.limpar_ao_fechar && !outras_janelas().iter().any(|x| x.2) {
                        dados::marcar_limpeza(true);
                        web::limpar_sites();
                    }
                    // grava as fixadas (com o endereço em que cada uma está) só se nenhuma outra janela mexeu nelas
                    // depois: uma janela aberta antes de um pin desfazia o pin ao fechar
                    if dados::fixadas() == a().fixadas_lidas {
                        salvar_fixadas();
                    }
                }
                for t in &a().abas {
                    if let Some(c) = &t.ctl {
                        web::fechar(c);
                    }
                }
                PostQuitMessage(0);
                return LRESULT(0);
            }
        // tema trocado nos Ajustes (comum::tema::avisar)
            _ if comum::tema::mudou(m) => return proc_(h, WM_SETTINGCHANGE, WPARAM(0), LPARAM(0)),
            _ => {}
        }
        DefWindowProcW(h, m, w_, l)
    }
}

fn main() {
    medir("início");
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--listar-motores") {
        web::listar_motores();
        return;
    }
    if args.iter().any(|x| x == "--registrar") {
        padrao::registrar();
        return;
    }
    if app2d::modo_foto() {
        if let Some(e) = arg_valor("--estilo") {
            semaforo::forcar(semaforo::Estado { liquid: e == "tahoe" || e == "golden", aqua: e == "golden", grafite: tem_arg("--grafite"), ..Default::default() });
        }
    }
    // teste: só lê os perfis do Chrome e conta o que daria para importar (não grava nada no Safari)
    if let Some(saida) = arg_valor("--checar-chrome") {
        let mut o = String::new();
        for p in chrome::perfis() {
            o.push_str(&format!("{} | {} | favoritos={} historico={} extensoes={}\r\n", p.pasta, p.nome, chrome::favoritos(&p).len(), chrome::historico(&p, 0).len(), chrome::extensoes(&p).iter().map(|x| x.0.clone()).collect::<Vec<_>>().join(",")));
        }
        let _ = std::fs::write(saida, o);
        return;
    }
    if !app2d::init() {
        std::process::exit(1);
    }
    // a URL vinda do Windows (navegador padrão) ou da linha de comando
    let mut pula = false;
    let mut urls: Vec<String> = Vec::new();
    for x in &args {
        if pula {
            pula = false;
            continue;
        }
        if ["--app", "--foto", "--estilo", "--tema", "--vista", "--perfil", "--foto-espera", "--largura", "--altura", "--painel", "--instalar-ext", "--checar-chrome", "--importar-chrome", "--abrir-popup", "--rolar", "--mouse"].contains(&x.as_str()) {
            pula = true;
            continue;
        }
        if x.starts_with("--") {
            continue;
        }
        urls.push(x.clone());
    }
    let ajustes = dados::ajustes();
    let perfil = arg_valor("--perfil").unwrap_or_else(|| "Personal".into());
    // favoritos, histórico e o resto são de cada perfil
    dados::usar_perfil(&perfil);
    if !app2d::modo_foto() {
        dados::podar_historico(ajustes.remover_hist_dias);
    }
    *A.get() = Some(App {
        hwnd: HWND::default(),
        tema: tema_atual(),
        abas: Vec::new(),
        atual: 0,
        prox_id: 1,
        fechadas: Vec::new(),
        ajustes,
        privado: tem_arg("--privado"),
        perfil,
        secao: Secao::Abas,
        secao_aberta: true,
        vista: Vista::Pagina,
        busca: None,
        hits: Vec::new(),
        mouse: (-1.0, -1.0),
        ativo: true,
        luzes: false,
        tf: HashMap::new(),
        env: None,
        erro_motor: false,
        downloads: Vec::new(),
        favoritos: dados::favoritos(),
        leitura: dados::leitura(),
        historico: Vec::new(),
        bitmaps: HashMap::new(),
        icones_dom: HashMap::new(),
        rolagem: 0.0,
        rolagem_total: 0.0,
        filtro: String::new(),
        hmenu: HMENU::default(),
        editando: false,
        tela_cheia: false,
        barra_revelada: false,
        video_cheio: false,
        video_cheio_aba: 0,
        cheia_pelo_video: false,
        posicao_antes: WINDOWPLACEMENT::default(),
        sugestoes: Vec::new(),
        sug_sel: -1,
        arrastando: None,
        fechadas_titulos: Vec::new(),
        extensoes: Vec::new(),
        ext_carregadas: false,
        instalando: Vec::new(),
        aviso_ext: String::new(),
        painel: 0,
        chrome_perfis: Vec::new(),
        aviso_import: String::new(),
        aviso_sync: String::new(),
        silencio_ate: 0,
        popup_bloqueado: String::new(),
        grupo: String::new(),
        app_web: arg_valor("--app").unwrap_or_default(),
        senha_pedido: None,
        dividida: None,
        sobre: None,
        sobre_espera: None,
        sobre_sem_foto: false,
        senha_espera: None,
        senha_sem_foto: false,
        sem_grupo: Vec::new(),
        fixadas_lidas: Vec::new(),
        rolagem_abas: 0.0,
    });
    ui::fontes();
    ui::carregar_icones();
    ui::vidro_dos_menus();
    let Some(h) = criar_janela() else { std::process::exit(1) };
    a().hwnd = h;
    marcar_janela();
    aplicar_cantos();
    // as abas fixadas abrem em toda janela nova (menos na privada e nas fotos)
    // web app: a janela tem o AppUserModelID do atalho fixado no Dock e abre só o site (sem sessão nem fixadas)
    if !a().app_web.is_empty() {
        webapp::marcar_janela(h, &a().app_web.clone());
        urls = vec![a().app_web.clone()];
    }
    if !a().privado && !app2d::modo_foto() && a().app_web.is_empty() {
        if !outras_janelas().iter().any(|x| x.2) {
            dados::virar_sessao_anterior();
        }
        a().fixadas_lidas = dados::fixadas();
        dados::limpar_restos_antigos();
        // a migração do bloqueio de rastreadores pode ter mudado o arquivo: a janela segue o que ficou gravado
        a().ajustes.bloquear_rastreadores = dados::ajustes().bloquear_rastreadores;
        // Sincronizar entre computadores: traz o que os outros PCs gravaram na pasta da nuvem
        sincronia::sincronizar(false);
        for u in a().fixadas_lidas.clone() {
            let i = nova_aba(Some(&u), false);
            a().abas[i].fixada = true;
            a().atual = i;
        }
    }
    let url = urls.first().cloned();
    match &url {
        Some(u) => {
            // a 1ª URL na aba ativa; as outras em abas ao lado (o Windows manda uma por vez, os testes mandam várias)
            let base = nova_aba(None, true);
            ir_para(u);
            for (k, o) in urls.iter().enumerate().skip(1) {
                a().atual = base + k - 1;
                nova_aba(Some(o), false);
            }
            a().atual = base;
        }
        None => {
            // Ajustes > Geral > "O Safari abre com": as janelas da última sessão ou uma janela nova
            // a 1ª janela pega a sessão (as outras abertas depois começam novas)
            let sessao = if a().ajustes.abrir_com == "sessao" && !a().privado && !app2d::modo_foto() && !outras_janelas().iter().any(|x| x.2) { dados::sessao() } else { Vec::new() };
            if !sessao.is_empty() {
                dados::limpar_sessao();
            }
            if sessao.is_empty() {
                nova_aba(None, true);
            } else {
                let base = a().abas.len();
                for u in &sessao {
                    nova_aba(Some(u), false);
                    a().atual = a().abas.len() - 1;
                }
                a().atual = base;
            }
        }
    }
    match arg_valor("--vista").as_deref() {
        Some("abas") => {
            // a Visão Geral com algumas abas de exemplo (as miniaturas chegam pelo motor)
            for u in ["https://www.apple.com/", "https://www.wikipedia.org/", "https://github.com/renzyxreal/WacOS"] {
                nova_aba(Some(u), false);
            }
            nova_aba(None, false);
            a().vista = Vista::VisaoAbas;
        }
        Some("ajustes") => {
            a().vista = Vista::Ajustes;
            a().painel = arg_valor("--painel").and_then(|v| v.parse().ok()).unwrap_or(0);
            a().chrome_perfis = chrome::perfis();
        }
        Some("historico") => {
            a().historico = dados::historico();
            a().vista = Vista::Historico;
        }
        Some("lateral") => {
            a().ajustes.barra_lateral = true;
            a().secao = Secao::Favoritos;
            a().secao_aberta = true;
        }
        Some("fixada") => {
            // a 1ª aba fixada e a 2ª tocando som (para conferir o desenho)
            for u in ["https://www.youtube.com/", "https://www.apple.com/"] {
                nova_aba(Some(u), false);
            }
            let n = a().abas.len();
            a().abas[n - 1].fixada = true;
            let t = a().abas.remove(n - 1);
            a().abas.insert(0, t);
            a().abas[2].som = true;
            a().atual = 1;
        }
        Some("sugestoes") => {
            a().historico = dados::historico();
            a().favoritos.push(dados::Link { titulo: "Wikipedia, the free encyclopedia".into(), url: "https://www.wikipedia.org/".into(), quando: 0, ..Default::default() });
            a().historico.push(dados::Link { titulo: "Wikimedia Commons".into(), url: "https://commons.wikimedia.org/".into(), quando: 0, ..Default::default() });
            a().historico.push(dados::Link { titulo: "WikiHow".into(), url: "https://www.wikihow.com/".into(), quando: 0, ..Default::default() });
            a().editando = true;
            let q = "wiki";
            let links = dados::sugestoes(q, &a().favoritos, &a().historico, 7);
            let mut v = Vec::new();
            for (k, l) in links.iter().enumerate() {
                if k == 0 {
                    v.push(ui::Sugestao { tipo: 0, titulo: l.titulo.clone(), url: l.url.clone() });
                    v.push(ui::Sugestao { tipo: 1, titulo: q.into(), url: dados::url_de_busca(q, &a().ajustes.motor) });
                } else {
                    v.push(ui::Sugestao { tipo: 2, titulo: l.titulo.clone(), url: l.url.clone() });
                }
            }
            a().sugestoes = v;
            a().sug_sel = 0;
            ui::campo_foto("wikipedia.org", 4);
        }
        Some("favoritos") => a().vista = Vista::Favoritos,
        Some("busca") => {
            a().busca = Some(Busca { texto: "Safari".into(), total: 3, atual: 1 });
        }
        _ => {}
    }
    // teste: importa um perfil do Chrome (a pasta dele) para o perfil desta janela
    if let Some(pc_) = arg_valor("--importar-chrome") {
        if let Some(c) = chrome::perfis().into_iter().find(|x| x.pasta == pc_) {
            let r = chrome::importar(&c, &a().perfil.clone(), true, true, true);
            a().aviso_import = resumo_import(&r);
            a().favoritos = dados::favoritos();
        }
    }
    if let Some(id) = arg_valor("--instalar-ext") {
        extensoes::instalar_da_loja(&id);
    }
    // foto: o mouse parado num ponto (para ver o realce dos botões)
    if let Some(m) = arg_valor("--mouse") {
        let v: Vec<f32> = m.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if v.len() == 2 {
            a().mouse = (v[0], v[1]);
        }
    }
    reconstruir_menu();
    if web::tem_runtime() {
        web::iniciar();
    } else {
        a().erro_motor = true;
    }
    medir("antes de mostrar");
    app2d::show(h, SW_SHOWNORMAL);
    // o tema do WacOS (visual, cor de destaque, claro/escuro) muda com a janela aberta: confere a cada segundo
    if !app2d::modo_foto() {
        *TEMA_VISTO.get() = (a().tema, semaforo::grafite(), escuro());
        // timers a 1 ms (o de 15 ms das animações caía em 31 ms, ~32 qps) e os shaders do vidro já compilados
        comum::liquido::ritmo_fino();
        unsafe {
            SetTimer(h, 10, 1000, None);
            // Economia de memória: a cada minuto olha as abas de fundo paradas
            SetTimer(h, 13, 60_000, None);
        }
    }
    medir("janela na tela");
    posicionar();
    // perfil vinculado a um perfil do Chrome: puxa o que é novo lá (depois de a janela aparecer)
    if !a().privado && !app2d::modo_foto() && !dados::vinculo().pasta.is_empty() {
        unsafe {
            let _ = PostMessageW(h, WM_CMD, WPARAM(cmd::SINCRONIZAR as usize), LPARAM(0));
        }
    }
    if url.is_none() && !app2d::modo_foto() && a().vista == Vista::Pagina && a().cur().inicio {
        editar_endereco();
    }
    std::process::exit(run());
}
