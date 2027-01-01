// macjanela.cpp, parte 1: estado por janela, medidas, recorte arredondado, faixa filha por DirectComposition, desenho
// da faixa (botões e título), cor da barra, moldura dos cantos e sombra.

pub static G_MOD: AtomicIsize = AtomicIsize::new(0);
pub fn g_mod() -> HINSTANCE {
    HINSTANCE(G_MOD.load(Ordering::SeqCst) as *mut _)
}
pub const PROP: PCWSTR = w!("MacJanela"); // janela já tratada
pub const PROP_MENU: PCWSTR = w!("MacJanelaMenu"); // a barra de menus guardada (a barra do Shell lê daqui)
/// o ponteiro para o Info desta cópia da DLL. O nome leva o endereço do módulo: cada instalação deixa outra cópia
/// carregada nos apps abertos (o Ableton tinha 6) e, com um nome só, uma versão lia o Info de outra com o layout
/// errado (lixo numa String do diagnóstico: o Ableton caía em memcpy e por falta de memória, 05/12/2026)
pub fn prop_info() -> PCWSTR {
    static NOME: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    PCWSTR(NOME.get_or_init(|| comum::util::wz(&format!("MacJanelaInfo-{:x}", g_mod().0 as usize))).as_ptr())
}
pub const SUBCLASS_ID: usize = 0x4D41434A;
pub static G_MSG_TILE: AtomicU32 = AtomicU32::new(0); // "MacJanelaEncaixar"
/// carregada pelo próprio app do WacOS (WacOSPropria, barra_mac.h), não pelo gancho do Shell
pub static G_PROPRIO: AtomicBool = AtomicBool::new(false);
pub static G_MSG_UNDO: AtomicU32 = AtomicU32::new(0);
pub static G_MSG_ZOOM: AtomicU32 = AtomicU32::new(0);
/// barra própria: ler a tela custa ~5,5 ms e a foto do app até ~30 ms, na thread da janela DELE (não baixar sem medir)
pub const RELE_COR_MS: u32 = 33; // logo depois de ativar/trocar o tema: a cor do app lida a cada quadro (antes 100 ms)
/// os primeiros 250 ms depois do evento (ativar, aba, tema), quando o app repinta na cor nova: uma volta do relógio do
/// Windows (~15,6 ms; o SetTimer arredonda para cima, 16 virava 31 ms). Depois, RELE_COR_MS
pub const RELE_COR_1_MS: u32 = 10;
pub const REFOTO_MS: u32 = 250;
pub const CLR_INVALID: u32 = 0xFFFF_FFFF;

/// fábricas e formatos de texto (uma vez por processo; só a thread das janelas usa)
pub struct Fab {
    pub d2d: ID2D1Factory,
    pub dw: IDWriteFactory,
    pub tf: Option<IDWriteTextFormat>,
    pub tf_integrada: Option<IDWriteTextFormat>,
    /// Leopard: o título em Lucida 13 normal
    pub tf_leo: Option<IDWriteTextFormat>,
    /// título das janelas de plug-in (menor, normal)
    pub tf_tool: Option<IDWriteTextFormat>,
    /// System 1: o título em negrito na fonte do tema
    pub tf_s1: Option<IDWriteTextFormat>,
}
pub static FAB: Global<Option<Fab>> = Global::new(None);
pub fn fab() -> Option<&'static Fab> {
    FAB.get().as_ref()
}

pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
pub fn get_r(c: u32) -> u8 {
    c as u8
}
pub fn get_g(c: u32) -> u8 {
    (c >> 8) as u8
}
pub fn get_b(c: u32) -> u8 {
    (c >> 16) as u8
}
pub fn cor_d2d(c: u32, a: f32) -> Cor {
    col(get_r(c) as f32 / 255.0, get_g(c) as f32 / 255.0, get_b(c) as f32 / 255.0, a)
}

pub struct Info {
    pub owner: HWND,
    pub overlay: HWND,
    /// estilo original
    pub style: i32,
    /// barra de menus original
    pub menu: HMENU,
    pub active: bool,
    pub hover_lights: bool,
    pub dark: bool,
    pub press: i32,
    /// cor da barra lida do próprio app (o topo da área dele)
    pub cap: u32,
    /// última leitura (só guarda a cor lida duas vezes igual)
    pub last_read: u32,
    /// até quando reler a cada quadro (logo depois de aparecer ou ativar)
    pub fast_until: u32,
    /// ainda não leu a cor de verdade desta janela
    pub need_color: bool,
    /// ampliada pelo botão verde (ocupa a área de trabalho, mas não está "maximizada")
    pub zoomed: bool,
    pub max_corrigida: bool,
    /// tamanho de antes de ampliar
    pub before: RECT,
    /// encaixada numa metade/quarto da tela
    pub tiled: bool,
    /// a classe pedia a sombra antiga do Windows (CS_DROPSHADOW): desligada enquanto tratamos
    pub drop_shadow: bool,
    pub attached_at: u32,
    /// arrastando/redimensionando agora
    pub moving: bool,
    pub move_start: RECT,
    pub last_start_at: u32,
    /// retângulo no começo do último arrasto (o "antes" quando o Shell encaixa)
    pub last_start: RECT,
    /// sombra grande do Mac, logo abaixo da janela
    pub shadow: sombra::Sombra,
    // modo "barra própria" (Chrome, Discord, VS Code...): o app desenha a barra e os botões dele
    pub custom: bool,
    /// A janela aceita a barra integrada. O lado continua sendo um ajuste ao vivo.
    pub aceita_integrada: bool,
    /// largura dos botões do app (pt); 0 = ainda não medida (PATCH_R)
    pub patch_r: f32,
    pub cor_canto_at: u32,
    /// sempre false desde 22/11/2026: as capas dos cantos do Finder saíram
    pub capas: bool,
    // o grupo de ícones do começo da linha (as setas do Discord), levado para depois dos botões do Mac
    pub chunk_w: i32,
    pub chunk_h: i32,
    pub chunk_src: i32,
    pub chunk_dst: i32,
    pub chunk_top: i32,
    pub th_grupo: isize,
    /// barra própria: a faixa é uma janela FILHA do app (move junto, no mesmo quadro)
    pub filho: bool,
    pub minis: HWND,
    // a faixa filha desenha por DirectComposition
    pub dc_target: Option<IDCompositionTarget>,
    pub dc_visual: Option<IDCompositionVisual>,
    pub dc_surface: Option<IDCompositionSurface>,
    pub dc_w: i32,
    pub dc_h: i32,
    pub img_grupo: Vec<u32>,
    pub img_seta: Vec<u32>,
    // o grupo de botões do app logo antes dos botões do Windows, levado para a borda direita
    pub gr_w: i32,
    pub gr_h: i32,
    pub gr_src: i32,
    pub gr_top: i32,
    pub img_grupo_r: Vec<u32>,
    pub recap_ate: u32,
    pub recap_on: bool,
    // Chrome com o gancho: o ˅ da busca de abas na ponta direita da linha
    pub seta_x: i32,
    pub seta_y: i32,
    pub seta_w: i32,
    pub seta_h: i32,
    pub th_seta: isize,
    /// medida do ˅ que contradiz a forma atual (apareceu/sumiu), esperando a confirmação de uma segunda (como a
    /// recusa, issue #497): uma foto só não faz a cópia aparecer nem sumir
    pub seta_pend: [i32; 4],
    pub seta_pend_n: u8,
    /// ajuste candidato esperando a segunda medida igual; e quantas vezes o ajuste já trocou nesta janela (4 trocas
    /// em 2 min congelam o ajuste por 30 s, como a recusa)
    pub seta_aj_pend: f32,
    pub seta_aj_n: u8,
    pub seta_trocas: u8,
    pub seta_troca_at: u32,
    pub seta_pausa_ate: u32,
    /// Edge: o vazio da linha das abas que ele não desenha (preto puro na foto), em px a partir da esquerda do
    /// quadro; a faixa pinta o fundo da linha por cima dele. 0 = nenhum
    pub vazio_x0: i32,
    pub vazio_x1: i32,
    /// o vazio está escondido agora (botão esquerdo apertado com o ponteiro na barra: arrastando uma aba)
    pub vazio_oculto: bool,
    /// gancho das abas (Chrome 159): px a mais que a faixa da esquerda cobre além de patch_left, até passar o traço
    /// separador que o Chrome desenha logo depois do ˅ escondido (o traço ficava como a borda de uma caixa em volta dos
    /// botões). 0 sem traço
    pub sep_ext: i32,
    pub sep_pl: i32,
    /// gancho das abas: a cor da linha de 1 px que o Chrome desenha no topo da janela (BGR da tela; CLR_INVALID quando é
    /// a mesma do fundo). A faixa a desenha também, senão a linha parava na faixa
    pub borda_topo: u32,
    /// abas verticais (Chrome/Edge): a coluna da esquerda é a barra lateral das abas; a faixa da esquerda sai na
    /// cor dela (não na da linha das ferramentas) e não há ˅ para copiar
    pub vert: bool,
    /// medida que contradiz o vert atual, esperando a confirmação de uma segunda (como a recusa, issue #497)
    pub vert_pend_n: u8,
    /// borda direita da barra lateral (px a partir da esquerda do quadro); 0 = sem barra lateral
    pub vert_x: i32,
    /// Largura útil em pontos da coluna recolhida do Chrome. Zero usa os botões normais.
    pub coluna_pt: u8,
    pub coluna_saindo: bool,
    /// o mouse está em cima de: 1 o grupo movido, 2 o ˅, 3 o grupo da direita (repassado ao app)
    pub sobre: i32,
    pub bar_glyph: i32,
    pub lp_h_log: (i32, i32, i32),
    pub bar_cor: i32,
    /// a faixa cobriria desenho do app: a janela fica com a barra do próprio app
    pub recusa: bool,
    /// medida que contradiz a recusa atual, esperando a confirmação (issue #497)
    pub recusa_n: u8,
    /// quantas vezes a recusa já trocou nesta janela
    pub recusa_trocas: u8,
    /// quando foi a última troca confirmada (as trocas zeram 2 min depois) e até quando a faixa fica recusada depois de 4
    pub recusa_troca_at: u32,
    pub recusa_pausa_ate: u32,
    /// último desenho da barra por mudança de título (WM_SETTEXT)
    pub titulo_at: u32,
    pub capas_vis: RECT,
    pub capas_at: u32,
    pub layout_at: u32,
    pub cor_gravada: u32,
    pub size_at: u32,
    pub remedir: bool,
    pub last_pos: POINT,
    /// janela de ferramenta com barra (plug-ins VST): barra escura compacta
    pub tool: bool,
    /// animação do "ampliar" em curso: a janela está escondida (cloak) mudando de tamanho
    pub transit: bool,
    pub color_freeze_until: u32,
    /// quando o app pintou a janela (WM_PAINT) ou ela já estava à mostra ao ser pega: a cor só é lida da tela depois
    pub pintou_at: u32,
    /// altura da barra do app (px), medida na tela
    pub bar_h: i32,
    pub left_color: u32,
    pub right_color: u32,
    /// estado (ativa 1, inativa 0) em que a cor da barra foi pedida à foto do app (-1: nenhum); a tela estava coberta
    pub cor_foto_ativa: i32,
    /// barra própria de um app que não é Chromium (WinUI 3, UWP, Terminal, Office, Firefox): não aceita mouse repassado,
    /// então nada de grupo movido; com o lado esquerdo ocupado pelo app, os botões vão para a direita (direita)
    pub cromo: bool,
    /// o Discord novo (GPUI): a faixa é uma janela solta, e as cores vêm só da foto do app
    pub phoenix: bool,
    pub direita: bool,
    /// a última medida achou à esquerda algo que não anda (só para o shell.log não repetir)
    pub sobra_avisada: bool,
    /// a briga pela ordem das filhas com o WinUI: quantas vezes a faixa voltou ao topo neste segundo e desde quando
    pub topo_n: u32,
    pub topo_at: u32,
    pub topo_avisado: bool,
    /// a última altura da barra medida pela esquerda que foi para o log (WhatsApp)
    pub bar_h_esq_avisada: i32,
    /// já houve uma medida da barra (as seguintes só mudam a recusa confirmada por uma segunda)
    pub medida_feita: bool,
    /// diagnóstico (linhas "barra:" a cada 5 s com atividade): pinturas, pinturas iguais à anterior (não enviadas à
    /// composição), fotos da janela e o motivo da última
    pub n_pint: u32,
    pub n_igual: u32,
    pub n_foto: u32,
    /// as cópias (grupo, ˅, grupo da direita) mudaram de lugar ou tamanho
    pub n_geo: u32,
    /// x (px da faixa) do ponteiro em cima de uma cópia: o véu do realce vai no botão debaixo dele
    pub sobre_x: i32,
    /// altura (px) dos botões do Windows que o app desenha embaixo da faixa, pelo hit-test dele (HTCLOSE); 0 = não medida
    pub botoes_h: i32,
    /// Zen Browser sem botões nativos do Windows à direita (zen.view.experimental-no-window-controls / userChrome):
    /// não pinta a faixa da direita por cima da página web e não recusa por falta dos botões da direita
    pub sem_botoes_dir: bool,
    /// Zen Browser em Compact Mode com a barra lateral recolhida: esconde os semáforos até a barra aparecer
    pub oculto_compact: bool,
    pub n_cor: u32,
    /// os botões do WinUI escondidos de novo (o app tirou a região) e a faixa posta de volta no topo das filhas
    pub n_regiao: u32,
    pub n_topo: u32,
    /// a última troca de cor: esquerda antes/depois, direita antes/depois, altura antes/depois (sem String: nada no
    /// heap só para o diagnóstico)
    pub cor_ult: [u32; 6],
    pub diag_at: u32,
    pub foto_motivo: &'static str,
    pub ultimo_hash: u64,
    /// a cor da barra do app por estado e tema do Windows (índice cores_k: inativa/ativa + 2 no escuro): esquerda e
    /// direita. Lembrada no Registro por programa e classe, a faixa já abre, troca de estado e de tema na cor certa,
    /// sem esperar a leitura da tela
    pub cores_mem: [(u32, u32); 4],
    pub cores_ok: [bool; 4],
    /// a cor por título da janela (a aba da frente no Chromium), só na memória: trocar de aba já põe a cor dela no
    /// quadro do WM_SETTEXT, antes de o app repintar. Chave: hash do título, estado e tema
    pub cores_titulo: Vec<(u64, (u32, u32))>,
    /// o último evento que pode trocar a cor (ativar, desativar, aba, tema): quando e qual, para a medida no log
    pub ativou_at: u32,
    pub cor_evento: &'static str,
    /// a última troca de título que pediu a releitura rápida (no máximo uma a cada 1,5 s)
    pub aba_at: u32,
    pub cor_mudou_at: u32,
    pub cor_conferida: bool,
    /// tamanho com que o recorte arredondado foi feito (0 = sem recorte)
    pub rgn: SIZE,
    pub il: i32,
    pub it: i32,
    pub ir: i32,
    pub ib: i32,
    /// prévia do encaixe enquanto arrasta
    pub preview: HWND,
    pub preview_for: RECT,
    /// moldura: cantos suaves e contorno do Mac
    pub corner: [HWND; 1],
    /// cor do app junto aos cantos de baixo e de cima
    pub bottom: [u32; 2],
    pub topc: [u32; 2],
    pub corner_key: [u32; 10],
    // a última imagem da barra e da moldura: entram na foto do Window Wobble (issue #26)
    pub foto_barra: Vec<u32>,
    pub foto_moldura: Vec<u32>,
    pub foto_barra_sz: SIZE,
    pub foto_moldura_sz: SIZE,
    /// até quando o pisca do Windows (o app pediu atenção) não acende e apaga os botões: com "Pular quando chega uma
    /// notificação" desligado o Shell avisa (ShellJanelaPiscou) e os botões ficam como estavam
    pub pisca_ate: u32,
}
impl Info {
    pub fn new(owner: HWND) -> Self {
        Info {
            owner,
            overlay: HWND::default(),
            style: 0,
            menu: HMENU::default(),
            active: true,
            hover_lights: false,
            dark: false,
            press: -1,
            cap: CLR_INVALID,
            last_read: CLR_INVALID,
            fast_until: 0,
            need_color: true,
            zoomed: false,
            max_corrigida: false,
            before: RECT::default(),
            tiled: false,
            drop_shadow: false,
            attached_at: unsafe { GetTickCount() },
            moving: false,
            move_start: RECT::default(),
            last_start_at: 0,
            last_start: RECT::default(),
            shadow: sombra::Sombra::default(),
            custom: false,
            aceita_integrada: false,
            patch_r: 0.0,
            cor_canto_at: 0,
            capas: false,
            chunk_w: 0,
            chunk_h: 0,
            chunk_src: 0,
            chunk_dst: 0,
            chunk_top: 0,
            th_grupo: 0,
            filho: false,
            minis: HWND::default(),
            dc_target: None,
            dc_visual: None,
            dc_surface: None,
            dc_w: 0,
            dc_h: 0,
            img_grupo: Vec::new(),
            img_seta: Vec::new(),
            gr_w: 0,
            gr_h: 0,
            gr_src: 0,
            gr_top: 0,
            img_grupo_r: Vec::new(),
            recap_ate: 0,
            recap_on: false,
            seta_x: 0,
            seta_y: 0,
            seta_w: 0,
            seta_h: 0,
            th_seta: 0,
            seta_pend: [0; 4],
            seta_pend_n: 0,
            seta_aj_pend: 0.0,
            seta_aj_n: 0,
            seta_trocas: 0,
            seta_troca_at: 0,
            seta_pausa_ate: 0,
            vazio_x0: 0,
            vazio_x1: 0,
            vazio_oculto: false,
            sep_ext: 0,
            sep_pl: 0,
            borda_topo: CLR_INVALID,
            vert: false,
            vert_pend_n: 0,
            vert_x: 0,
            coluna_pt: 0,
            coluna_saindo: false,
            sobre: 0,
            bar_glyph: 0,
            lp_h_log: (0, 0, 0),
            bar_cor: 0,
            recusa: false,
            recusa_n: 0,
            recusa_trocas: 0,
            recusa_troca_at: 0,
            recusa_pausa_ate: 0,
            titulo_at: 0,
            capas_vis: RECT::default(),
            capas_at: 0,
            layout_at: 0,
            cor_gravada: CLR_INVALID,
            size_at: 0,
            remedir: false,
            last_pos: POINT { x: i32::MIN, y: i32::MIN },
            tool: false,
            transit: false,
            color_freeze_until: 0,
            pintou_at: 0,
            bar_h: 0,
            left_color: rgb(32, 32, 32),
            right_color: rgb(32, 32, 32),
            cor_foto_ativa: -1,
            cromo: false,
            phoenix: false,
            direita: false,
            sobra_avisada: false,
            topo_n: 0,
            topo_at: 0,
            topo_avisado: false,
            bar_h_esq_avisada: 0,
            medida_feita: false,
            n_pint: 0,
            n_igual: 0,
            n_foto: 0,
            n_geo: 0,
            sobre_x: 0,
            botoes_h: 0,
            sem_botoes_dir: false,
            oculto_compact: false,
            n_cor: 0,
            n_regiao: 0,
            n_topo: 0,
            cor_ult: [0; 6],
            diag_at: 0,
            foto_motivo: "",
            ultimo_hash: 0,
            cores_mem: [(0, 0); 4],
            cores_ok: [false; 4],
            cores_titulo: Vec::new(),
            ativou_at: 0,
            cor_evento: "ativar",
            aba_at: 0,
            cor_mudou_at: 0,
            cor_conferida: true,
            rgn: SIZE::default(),
            il: -1,
            it: 0,
            ir: 0,
            ib: 0,
            preview: HWND::default(),
            preview_for: RECT::default(),
            corner: [HWND::default()],
            bottom: [CLR_INVALID; 2],
            topc: [CLR_INVALID; 2],
            corner_key: [0; 10],
            foto_barra: Vec::new(),
            foto_moldura: Vec::new(),
            foto_barra_sz: SIZE::default(),
            foto_moldura_sz: SIZE::default(),
            pisca_ate: 0,
        }
    }
}
/// o Info guardado na janela (propriedade "MacJanelaInfo")
pub fn info_of(h: HWND) -> Option<&'static mut Info> {
    let p = unsafe { GetPropW(h, prop_info()) }.0 as *mut Info;
    if p.is_null() {
        None
    } else {
        Some(unsafe { &mut *p })
    }
}
pub fn tick() -> u32 {
    unsafe { GetTickCount() }
}
pub fn class_name(h: HWND) -> String {
    let mut c = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut c) };
    String::from_utf16_lossy(&c[..n.max(0) as usize])
}
pub fn win_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}
pub fn client_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(h, &mut r);
    }
    r
}
pub fn client_origin(h: HWND) -> POINT {
    let mut c = POINT { x: 0, y: 0 };
    unsafe {
        let _ = ClientToScreen(h, &mut c);
    }
    c
}
pub fn visible(h: HWND) -> bool {
    !h.0.is_null() && unsafe { IsWindowVisible(h) }.as_bool()
}
pub fn zoomed(h: HWND) -> bool {
    unsafe { IsZoomed(h) }.as_bool()
}
pub fn iconic(h: HWND) -> bool {
    unsafe { IsIconic(h) }.as_bool()
}
pub fn get_style(h: HWND) -> i32 {
    unsafe { GetWindowLongW(h, GWL_STYLE) }
}
pub fn get_ex(h: HWND) -> i32 {
    unsafe { GetWindowLongW(h, GWL_EXSTYLE) }
}
pub fn owner_of(h: HWND) -> HWND {
    unsafe { GetWindow(h, GW_OWNER) }.unwrap_or_default()
}

// ---- App travado (issue #8): a sombra, a moldura e a barra são janelas da mesma thread do app e param junto com ele.
// Uma thread vigia olha a cada 700 ms; com o dono travado, esconde as nossas pelo DWM (cloak: não manda mensagem) e
// mostra de novo quando ele volta.
unsafe extern "system" fn vigia_uma(w_: HWND, _: LPARAM) -> BOOL {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda(FALSE, || {
        let mut pid = 0u32;
        GetWindowThreadProcessId(w_, Some(&mut pid));
        if pid != GetCurrentProcessId() {
            return TRUE;
        }
        let c = class_name(w_);
        let dono = if c == "MacJanelaSombra" {
            HWND(GetPropW(w_, w!("MacSombraDono")).0)
        } else if c == "MacJanelaCanto" || c == "MacJanelaBarra" {
            owner_of(w_)
        } else {
            HWND::default()
        };
        if dono.0.is_null() {
            return TRUE;
        }
        let escondida = !GetPropW(w_, w!("MacTravadaOculta")).0.is_null();
        // sem a janela-fantasma do Windows (sem_fantasma) a janela travada fica no lugar, com o nosso desenho parado por
        // cima, igual a ela: nada a esconder (só a devolver, se estava escondida de antes)
        let travado = !SEM_FANTASMA.load(Ordering::SeqCst) && IsWindow(dono).as_bool() && IsHungAppWindow(dono).as_bool();
        if travado && !escondida && IsWindowVisible(w_).as_bool() {
            let on: i32 = 1;
            if DwmSetWindowAttribute(w_, DWMWA_CLOAK, &on as *const _ as *const _, 4).is_ok() {
                let _ = SetPropW(w_, w!("MacTravadaOculta"), HANDLE(1 as *mut _));
            }
        } else if !travado && escondida {
            let off: i32 = 0;
            let _ = DwmSetWindowAttribute(w_, DWMWA_CLOAK, &off as *const _ as *const _, 4);
            let _ = RemovePropW(w_, w!("MacTravadaOculta"));
            if IsWindow(dono).as_bool() {
                let _ = PostMessageW(dono, WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
        TRUE
    })
}
static VIGIA: AtomicBool = AtomicBool::new(false);
/// Aba ou app travado: o Windows troca a janela pela "fantasma" (Não está respondendo), desenhada por ele com a barra do
/// Windows, onde a DLL não entra. Pedido do usuário (27/11/2026): nos programas com a barra do Mac, sem a fantasma; a
/// janela travada fica como estava (com a barra do Mac) até voltar. Vale para o processo inteiro, uma vez.
pub static SEM_FANTASMA: AtomicBool = AtomicBool::new(false);
pub fn sem_fantasma() {
    if !SEM_FANTASMA.swap(true, Ordering::SeqCst) {
        unsafe { DisableProcessWindowsGhosting() };
    }
}
pub fn vigia_travadas() {
    if VIGIA.swap(true, Ordering::SeqCst) {
        return;
    }
    let r = std::thread::Builder::new().stack_size(64 * 1024).spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_millis(700));
        unsafe {
            if !velha() {
                let _ = EnumWindows(Some(vigia_uma), LPARAM(0)); // cópia velha: a nova vigia
            }
        }
    });
    if r.is_err() {
        VIGIA.store(false, Ordering::SeqCst);
    }
}

// Regra da DLL: na thread da janela do app, nada que espere disco ou Registro. A primeira leitura do processo é direta;
// as outras vão para outra thread (Discord, Claude e Chrome paravam segundos quando o disco engasgava).
pub fn no_pool(f: fn(), lendo: &'static AtomicBool) {
    if lendo.swap(true, Ordering::SeqCst) {
        return; // uma leitura por vez
    }
    if std::thread::Builder::new()
        .spawn(move || {
            f();
            lendo.store(false, Ordering::SeqCst);
        })
        .is_err()
    {
        lendo.store(false, Ordering::SeqCst);
    }
}
static G_ECONOMIA: AtomicBool = AtomicBool::new(false);
static ECONOMIA_AT: AtomicU32 = AtomicU32::new(0);
/// na bateria ou com a Economia de Energia do Windows (issue #490): a releitura da cor da barra vai mais devagar. Lido no
/// máximo a cada 10 s (GetSystemPowerStatus não espera disco)
pub fn economia() -> bool {
    let now = tick() | 1;
    let at = ECONOMIA_AT.load(Ordering::Relaxed);
    if at == 0 || now.wrapping_sub(at) > 10000 {
        ECONOMIA_AT.store(now, Ordering::Relaxed);
        let mut ps = SYSTEM_POWER_STATUS::default();
        let eco = unsafe { GetSystemPowerStatus(&mut ps) }.is_ok() && (ps.ACLineStatus == 0 || ps.SystemStatusFlag == 1);
        G_ECONOMIA.store(eco, Ordering::Relaxed);
    }
    G_ECONOMIA.load(Ordering::Relaxed)
}
static G_ESCURO: AtomicBool = AtomicBool::new(false);
static LENDO_ESCURO: AtomicBool = AtomicBool::new(false);
static ESCURO_AT: AtomicU32 = AtomicU32::new(0);
fn ler_escuro() {
    let mut v = 1u32;
    let mut cb = 4u32;
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut cb));
    }
    G_ESCURO.store(v == 0, Ordering::SeqCst);
}
/// force: o tema do Windows acabou de mudar
pub fn dark_f(force: bool) -> bool {
    let now = tick() | 1;
    let at = ESCURO_AT.load(Ordering::SeqCst);
    if at == 0 || force {
        ESCURO_AT.store(now, Ordering::SeqCst);
        ler_escuro();
    } else if now.wrapping_sub(at) > 2000 {
        ESCURO_AT.store(now, Ordering::SeqCst);
        no_pool(ler_escuro, &LENDO_ESCURO);
    }
    G_ESCURO.load(Ordering::SeqCst)
}
pub fn dark() -> bool {
    dark_f(false)
}
pub fn scale(h: HWND) -> f32 {
    unsafe { GetDpiForWindow(h) as f32 / 96.0 }.max(0.5)
}
/// O menu que fica na janela (owner-draw, como no Sublime Text) também é área não cliente.
/// A faixa e a pintura da moldura precisam parar na mesma borda, mesmo com várias linhas de menu.
fn fim_titulo(h: HWND, topo: i32, cliente: i32) -> i32 {
    unsafe {
        let menu = GetMenu(h);
        if menu.0.is_null() || cliente <= topo {
            return cliente;
        }
        let mut barra = MENUBARINFO { cbSize: std::mem::size_of::<MENUBARINFO>() as u32, ..Default::default() };
        if GetMenuBarInfo(h, OBJID_MENU, 0, &mut barra).is_ok() && barra.rcBar.top > topo && barra.rcBar.top < cliente {
            return barra.rcBar.top;
        }
        let mut item = RECT::default();
        if GetMenuItemRect(h, menu, 0, &mut item).is_ok() && item.top > topo && item.top < cliente {
            return item.top;
        }
        cliente
    }
}
/// faixa da barra de título na tela, acima do menu ou da área do programa
pub fn caption_rect(h: HWND) -> RECT {
    let wr = win_rect(h);
    let c = client_origin(h);
    let cr = client_rect(h);
    let side = c.x - wr.left; // borda (com a parte invisível de redimensionar)
    let top = if zoomed(h) { wr.top + side } else { wr.top + 1 };
    RECT { left: c.x, top, right: c.x + cr.right, bottom: fim_titulo(h, top, c.y) }
}

/// barra unificada (macOS 27, apps do WacOS): o app desenha a barra de ferramentas nos primeiros N pt da área dele
pub fn unified_bar(h: HWND) -> i32 {
    unsafe { GetPropW(h, w!("WacOSBarraUnificada")) }.0 as isize as i32
}
/// janela auxiliar do Google Chrome (o seletor de perfis, MR !20): fica com a moldura nativa. Só o Chrome da Google: o
/// Helium, o Thorium, o Chromium e outros também rodam como chrome.exe, mas o título deles termina em " - Helium" etc.,
/// e a regra tirava os botões do Mac de todas as janelas deles (Discord, 14/12/2026, build-70)
pub fn chromium_native_frame(h: HWND) -> bool {
    exe_name() == "chrome.exe" && chrome_da_google() && !window_text(h).ends_with(" - Google Chrome")
}
/// o chrome.exe deste processo é o da Google (pasta ...\Google\Chrome\..., inclusive Beta/Dev/Canary)
fn chrome_da_google() -> bool {
    static G: AtomicI32 = AtomicI32::new(-1);
    if G.load(Ordering::Relaxed) < 0 {
        let mut p = [0u16; 260];
        let n = unsafe { GetModuleFileNameW(None, &mut p) } as usize;
        let s = String::from_utf16_lossy(&p[..n]).to_lowercase();
        G.store((s.contains("\\google\\chrome") || s.contains("\\google\\chrome sxs")) as i32, Ordering::Relaxed);
    }
    G.load(Ordering::Relaxed) == 1
}

// Durante a criação o Spotify pode ainda anunciar a altura de uma barra do Windows.
// Retirar WS_SYSMENU nesse instante muda a origem do cliente antes da primeira pintura.
fn spotify_em_transicao(cls: &str, exe: &str, estilo: u32) -> bool {
    let principal = WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0;
    cls == "Chrome_WidgetWin_1" && exe == "spotify.exe" && estilo & principal == principal
}

#[test]
fn spotify_preserva_origem_do_cliente() {
    let estilo = WS_THICKFRAME.0 | WS_MAXIMIZEBOX.0 | WS_CAPTION.0;
    assert!(spotify_em_transicao("Chrome_WidgetWin_1", "spotify.exe", estilo));
    assert!(!spotify_em_transicao("Chrome_WidgetWin_1", "spotify.exe", WS_CAPTION.0));
    assert!(!spotify_em_transicao("#32770", "spotify.exe", estilo));
    assert!(!spotify_em_transicao("Chrome_WidgetWin_1", "chrome.exe", estilo));
}

/// 0: não mexe; 1: barra padrão do Windows; 2: barra desenhada pelo próprio app (Chromium/Electron e afins).
/// showing: chamada no WM_SHOWWINDOW, antes de ficar visível
pub fn mode(h: HWND, showing: bool) -> i32 {
    unsafe {
        if GetAncestor(h, GA_ROOT) != h || (!showing && !visible(h)) || !GetPropW(h, PROP).0.is_null() {
            return 0;
        }
    }
    let (st, ex) = (get_style(h) as u32, get_ex(h) as u32);
    // janelas de sobreposição sem foco ou vazadas ao clique (ex. overlay oculto do Electron/Eagle com WS_CAPTION):
    // nunca recebem a barra do Mac nem sombra
    if st & WS_CHILD.0 != 0 || ex & (WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0) != 0 {
        return 0;
    }
    // A faixa destas janelas contém abas e comandos do documento, inclusive
    // quando anunciam WS_CAPTION. Cada aplicativo mantém seus próprios diálogos.
    static BARRA_DOCUMENTOS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *BARRA_DOCUMENTOS.get_or_init(|| jogos::barra_de_documentos(&exe_name())) {
        return 0;
    }
    // O preview de vídeo do REAPER reutiliza a mesma janela ao entrar em tela cheia.
    // A moldura do WacOS deixava o recorte do tamanho antigo e a sombra sobre o vídeo (#984).
    if class_name(h) == "REAPERVideoMainwnd" {
        return 0;
    }
    // diálogo de progresso (WinRAR, 7-Zip, instaladores: issue #491, a extração congelava): fica o do Windows
    if class_name(h) == "#32770" && unsafe { FindWindowExW(h, None, w!("msctls_progress32"), None) }.is_ok_and(|c| !c.0.is_null()) {
        return 0;
    }
    // Paint.NET guarda cada painel (Werkzeuge, Farben, Verlauf, Ebenen) na própria janela, presa à principal: a barra do
    // Mac ia parar em cima do cabeçalho de cada painel e sobrava no desktop quando a janela principal saía (28/12/2026).
    // Painel = janela com dono ou sem o fechar; só a janela principal do programa ganha a barra
    if exe_name() == "paintdotnet.exe" && (!owner_of(h).0.is_null() || st & WS_SYSMENU.0 == 0) {
        return 0;
    }
    // janela de ferramenta: só a que tem barra de título e dono (plug-in do Ableton) ou, sem dono, com o fechar (Cubase)
    let caption = st & WS_CAPTION.0 == WS_CAPTION.0;
    if ex & WS_EX_TOOLWINDOW.0 != 0 && (!caption || (owner_of(h).0.is_null() && st & WS_SYSMENU.0 == 0)) {
        return 0;
    }
    if class_name(h) == "Chrome_WidgetWin_1" && chromium_native_frame(h) {
        return 0;
    }
    let wr = win_rect(h);
    let c = client_origin(h);
    let sc = scale(h);
    // maximizada: o topo do retângulo fica acima da tela (borda invisível); a barra começa depois dela
    let top = if zoomed(h) { wr.top + (c.x - wr.left) } else { wr.top };
    let cap = c.y - top;
    // o Office desenha botões próprios na barra de título: os semáforos cobriam o Salvar do Word e, sem os botões
    // do Windows, a direita ficava vazia. Fica a barra do Windows (o mesmo do quadro UWP, 07/12/2026)
    if caption && !jogos::classe_office(&class_name(h)) && cap as f32 >= 20.0 * sc && cap as f32 <= 90.0 * sc {
        if spotify_em_transicao(&class_name(h), &exe_name(), st) {
            return 0; // reavaliada na próxima enumeração, quando a faixa própria estiver pronta
        }
        return 1;
    }
    if caption && unified_bar(h) > 0 {
        return 1; // barra unificada: a faixa é do app
    }
    // barra própria (Chrome, Discord, Electron): os três botões do Mac à esquerda e a faixa da cor da barra por cima
    // dos botões do Windows, SEM converter o maximizar (o F11 continua o dele) e sem recorte. barra_mac_propria=1 liga.
    // interface da direita para a esquerda (Spotify em árabe): o Chromium espelha a janela inteira (WS_EX_LAYOUTRTL), a
    // faixa filha e as cópias saíam no lado errado e o app parava de responder aos cliques. Fica a barra do app
    if (cap as f32) < 20.0 * sc && ex & WS_EX_LAYOUTRTL.0 == 0 && barra_propria() && ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0 && !fullscreen(h) {
        let cls = class_name(h);
        // Zen Browser: diálogos com barra própria sem redimensionar (ex. Zen Settings = MozillaDialogClass, resizable=no) também ganham os semáforos do Mac
        let zen_dialog = matches!(cls.as_str(), "MozillaWindowClass" | "MozillaDialogClass") && exe_name() == "zen.exe" && ex & WS_EX_TOPMOST.0 == 0 && wr.right - wr.left >= 400 && wr.bottom - wr.top >= 300;
        let redim = st & WS_THICKFRAME.0 != 0 && st & WS_MAXIMIZEBOX.0 != 0;
        if ((redim && ((cls == "Chrome_WidgetWin_1" && processo_chromium()) || jogos::classe_barra_propria(&cls) || jogos::discord_phoenix(&cls, &exe_name()))) || zen_dialog) && wr.right - wr.left >= 300 && wr.bottom - wr.top >= 200 {
            return 2;
        }
    }
    0
}
/// modo barra própria: a faixa cobre o topo visível da janela (sem a borda invisível); vale a interseção da área do
/// app com o retângulo visível do DWM (o DWM às vezes informa a janela inteira)
pub fn frame_rect(h: HWND) -> RECT {
    let c = client_origin(h);
    let cr = client_rect(h);
    let cli = RECT { left: c.x, top: c.y, right: c.x + cr.right, bottom: c.y + cr.bottom };
    unsafe {
        let aware = GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(h)) != DPI_AWARENESS_UNAWARE;
        let mut r = RECT::default();
        if !aware || DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            return cli;
        }
        let x = RECT { left: r.left.max(cli.left), top: r.top.min(cli.top), right: r.right.min(cli.right), bottom: r.bottom.min(cli.bottom) };
        if x.right > x.left && x.bottom > x.top {
            x
        } else {
            cli
        }
    }
}
/// a janela pediu ao DWM um fundo de sistema (DWMWA_SYSTEMBACKDROP_TYPE: 2 Mica, 3 Acrylic, 4 Mica com abas). O
/// recorte e o quadro do DWM desligado (o caminho das janelas comuns) apagavam esse fundo: a janela perdia a
/// transparência e ficava com uma borda escura (Yagämi, valenve). Nelas os cantos e a borda são os do DWM, como na barra
/// própria
pub fn fundo_dwm(h: HWND) -> bool {
    let mut v = 0i32;
    unsafe { DwmGetWindowAttribute(h, DWMWINDOWATTRIBUTE(38), &mut v as *mut _ as *mut _, 4) }.is_ok() && (2..=4).contains(&v)
}
/// Alguns apps (NanaZip) aplicam Mica a toda janela criada na thread, inclusive as nossas janelas auxiliares.
/// Limpa o fundo e a extensão do quadro só nas auxiliares, para que o DWM respeite a transparência delas.
pub fn limpa_fundo_auxiliar(h: HWND) {
    if h.0.is_null() || !fundo_dwm(h) {
        return;
    }
    unsafe {
        let _ = DwmSetWindowAttribute(h, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_NONE as *const _ as *const _, std::mem::size_of_val(&DWMSBT_NONE) as u32);
        let _ = DwmExtendFrameIntoClientArea(h, &MARGINS::default());
    }
}
/// GTK (GIMP 3, Inkscape) e quem desenha pela placa de vídeo (Windows Terminal, WinUI): a barra que o PaintNC pinta com
/// GDI não aparece; a faixa pinta a cor dela (issues #20 e #26)
pub fn pinta_barra_na_faixa(h: HWND) -> bool {
    if fundo_dwm(h) {
        return false; // a barra é a Mica/Acrylic que o DWM desenha: a faixa põe só os botões e o título
    }
    if get_ex(h) as u32 & WS_EX_NOREDIRECTIONBITMAP.0 != 0 {
        return true;
    }
    class_name(h).starts_with("gdkWindow")
}
/// WinUI com a filha dos botões do Windows (iCloud, 14/12/2026): o título à esquerda e o fechar à direita são
/// compostos pelo WinUI na superfície da janela, não pintados pela filha — a região vazia de botoes_winui tira o
/// clique, mas o desenho continua aparecendo pela faixa transparente. A faixa pinta a cor da barra por cima (só a
/// pintura da faixa: o resto do caminho do pinta_barra_na_faixa, moldura dos cantos inclusa, não vale aqui)
pub fn winui_caption_child(h: HWND) -> bool {
    !fundo_dwm(h) && class_name(h) == "WinUIDesktopWin32WindowClass" && filha_classe(h, "ReunionWindowingCaptionControls").is_some()
}

// ---- Window Wobble (mod do Windhawk): tira a foto da janela com PrintWindow e balança a foto. As nossas janelas por
// cima não saem nela (issue #26): o PrintWindow que o mod importa passa por aqui e desenhamos a barra e a moldura nela.
type PrintWindowFn = unsafe extern "system" fn(HWND, HDC, u32) -> BOOL;
static G_PRINT_WINDOW: AtomicIsize = AtomicIsize::new(0);
unsafe fn desenha_foto(dc: HDC, janela: HWND, px: &[u32], sz: SIZE, wr: &RECT) {
    if !visible(janela) || sz.cx <= 0 || sz.cy <= 0 || px.len() != (sz.cx * sz.cy) as usize {
        return;
    }
    let mut r = RECT::default();
    if GetWindowRect(janela, &mut r).is_err() {
        return;
    }
    let mem = CreateCompatibleDC(dc);
    let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: sz.cx, biHeight: -sz.cy, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
    let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
    if let Ok(bmp) = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, px.len());
            let old = SelectObject(mem, bmp);
            let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
            let _ = GdiAlphaBlend(dc, r.left - wr.left, r.top - wr.top, sz.cx, sz.cy, mem, 0, 0, sz.cx, sz.cy, bf);
            SelectObject(mem, old);
        }
        let _ = DeleteObject(bmp);
    }
    let _ = DeleteDC(mem);
}
unsafe extern "system" fn print_window_nosso(h: HWND, dc: HDC, f: u32) -> BOOL {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda(FALSE, || {
        let p = G_PRINT_WINDOW.load(Ordering::SeqCst);
        let ok = if p != 0 { std::mem::transmute::<isize, PrintWindowFn>(p)(h, dc, f) } else { FALSE };
        if ok.as_bool() {
            // (o C++ protege com __try: um erro aqui não pode derrubar o app)
            let _ = std::panic::catch_unwind(|| desenha_nossas_na_foto(h, dc));
        }
        ok
    })
}
/// troca o PrintWindow na tabela de importação do módulo do Window Wobble (só dele)
unsafe fn patch_iat(m: HMODULE) -> bool {
    use comum::windows::Win32::System::Diagnostics::Debug::*;
    use comum::windows::Win32::System::SystemServices::*;
    let base = m.0 as *const u8;
    let dos = &*(base as *const IMAGE_DOS_HEADER);
    if dos.e_magic != IMAGE_DOS_SIGNATURE {
        return false;
    }
    #[cfg(target_pointer_width = "64")]
    let nt = &*(base.add(dos.e_lfanew as usize) as *const IMAGE_NT_HEADERS64);
    #[cfg(target_pointer_width = "32")]
    let nt = &*(base.add(dos.e_lfanew as usize) as *const IMAGE_NT_HEADERS32);
    let dir = nt.OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT.0 as usize];
    if dir.VirtualAddress == 0 {
        return false;
    }
    let mut done = false;
    let mut imp = base.add(dir.VirtualAddress as usize) as *const IMAGE_IMPORT_DESCRIPTOR;
    while (*imp).Name != 0 {
        let nome = std::ffi::CStr::from_ptr(base.add((*imp).Name as usize) as *const i8).to_string_lossy().to_lowercase();
        if nome == "user32.dll" {
            let mut thunk = base.add((*imp).FirstThunk as usize) as *mut usize;
            let oft = (*imp).Anonymous.OriginalFirstThunk;
            let mut orig = if oft != 0 { base.add(oft as usize) as *const usize } else { thunk as *const usize };
            while *orig != 0 {
                let ordinal_flag: usize = 1 << (usize::BITS - 1);
                if *orig & ordinal_flag == 0 {
                    let by_name = base.add(*orig) as *const IMAGE_IMPORT_BY_NAME;
                    let fname = std::ffi::CStr::from_ptr((*by_name).Name.as_ptr() as *const i8);
                    if fname.to_bytes() == b"PrintWindow" {
                        if *thunk == print_window_nosso as *const () as usize {
                            return true;
                        }
                        let mut old = PAGE_PROTECTION_FLAGS(0);
                        if VirtualProtect(thunk as *const _, std::mem::size_of::<usize>(), PAGE_READWRITE, &mut old).is_err() {
                            return false;
                        }
                        if G_PRINT_WINDOW.load(Ordering::SeqCst) == 0 {
                            G_PRINT_WINDOW.store(*thunk as isize, Ordering::SeqCst);
                        }
                        std::ptr::write_volatile(thunk, print_window_nosso as *const () as usize);
                        let _ = VirtualProtect(thunk as *const _, std::mem::size_of::<usize>(), old, &mut old);
                        done = true;
                    }
                }
                orig = orig.add(1);
                thunk = thunk.add(1);
            }
        }
        imp = imp.add(1);
    }
    done
}
static WOBBLE_AT: AtomicU32 = AtomicU32::new(0);
static WOBBLE_FEITO: AtomicBool = AtomicBool::new(false);
/// procura o módulo do Window Wobble (window-wobble_<versão>_<n>.dll) no processo; no máximo a cada 3 s
pub fn patch_wobble() {
    let at = WOBBLE_AT.load(Ordering::SeqCst);
    if WOBBLE_FEITO.load(Ordering::SeqCst) || (at != 0 && tick().wrapping_sub(at) < 3000) {
        return;
    }
    WOBBLE_AT.store(tick() | 1, Ordering::SeqCst);
    unsafe {
        let mut mods = [HMODULE::default(); 512];
        let mut need = 0u32;
        if K32EnumProcessModules(GetCurrentProcess(), mods.as_mut_ptr(), std::mem::size_of_val(&mods) as u32, &mut need).as_bool() == false && need == 0 {
            return;
        }
        let n = (need as usize / std::mem::size_of::<HMODULE>()).min(512);
        for m in &mods[..n] {
            let mut nome = [0u16; 260];
            let k = K32GetModuleBaseNameW(GetCurrentProcess(), *m, &mut nome) as usize;
            if k == 0 {
                continue;
            }
            if String::from_utf16_lossy(&nome[..k]).to_lowercase().starts_with("window-wobble_") && patch_iat(*m) {
                WOBBLE_FEITO.store(true, Ordering::SeqCst);
            }
        }
    }
}

// ---- canto contínuo da Apple ("squircle", corner smoothing de 60%): o recorte, a moldura suavizada, a faixa e a prévia
// do encaixe usam a mesma curva (squircle.h, o mesmo do Finder)
/// até onde a curva vai (px) a partir da quina
pub fn sq_ext(r: f32, hw: f32, hh: f32) -> f32 {
    let rr = sq::sq_raio(r, hw, hh);
    if rr > 0.0 {
        sq::perfil_sq(rr).p
    } else {
        0.0
    }
}
/// distância (px) até a borda de um retângulo de cantos contínuos centrado em 0 (meias medidas hw × hh, raio r); < 0
/// dentro. qx/qy > 0 nos dois: o ponto está na área do canto. `p`: o perfil do raio (fora dos laços)
pub fn sq_sdf(x: f32, y: f32, hw: f32, hh: f32, p: Option<&sq::SqPerfil>) -> (f32, f32, f32) {
    let (dx, dy) = (hw - x.abs(), hh - y.abs());
    let Some(pp) = p else { return (-dx.min(dy), -1.0, -1.0) };
    let (qx, qy) = (pp.p - dx, pp.p - dy);
    if dx >= pp.p || dy >= pp.p {
        return (-dx.min(dy), qx, qy);
    }
    // fora da borda reta mas ainda na zona do canto: a distância é até a curva (senão sobrava um quadradinho: #26)
    if dx < 0.0 || dy < 0.0 {
        return (pp.dist(dx.max(0.0), dy.max(0.0)) + (-dx).max(-dy), qx, qy);
    }
    let dist = pp.dist(dx, dy);
    (if dy > pp.y_at(dx) { -dist } else { dist }, qx, qy)
}
pub fn perfil_para(r: f32, hw: f32, hh: f32) -> Option<sq::SqPerfil> {
    let rr = sq::sq_raio(r, hw, hh);
    (rr > 0.0).then(|| sq::perfil_sq(rr))
}
/// a curva de um canto (D2D) com extensão e: no de cima à esquerda (dir = false) de (cx - e, cy) até (cx, cy - e); no de
/// cima à direita (dir = true) de (cx, cy - e) até (cx + e, cy). O ponto de partida já tem de estar na figura.
pub unsafe fn sq_canto(sk: &ID2D1GeometrySink, cx: f32, cy: f32, e: f32, dir: bool) {
    if e <= 0.0 {
        return;
    }
    let p = sq::perfil_sq(e / 1.6);
    let k = e / p.p;
    let n = p.xs.len();
    for i in 1..n {
        let j = if dir { i } else { n - 1 - i };
        let (dx, dy) = (p.xs[j] * k, p.ys[j] * k);
        if dir {
            sk.AddLine(pt(cx + e - dx, cy - e + dy));
        } else {
            sk.AddLine(pt(cx - e + dx, cy - e + dy));
        }
    }
}
/// recorte arredondado [x0, x1) × [y0, y1) com raio r (px), simétrico e sempre por dentro do arco da moldura suavizada
/// (o CreateRoundRectRgn do Windows não é simétrico e sobravam "cantinhos" claros)
pub fn round_rgn(x0: i32, y0: i32, x1: i32, y1: i32, r: i32) -> HRGN {
    let (w_, h) = (x1 - x0, y1 - y0);
    let r = r.clamp(0, (w_.min(h) / 2).max(0));
    let rr = sq::sq_raio(r as f32, w_ as f32 / 2.0, h as f32 / 2.0);
    let perfil = (rr > 0.0).then(|| sq::perfil_sq(rr));
    let e = perfil.as_ref().map(|p| p.p).unwrap_or(0.0);
    let ei = e.ceil() as i32;
    // quantos pixels ficam de fora no começo da linha y (0 = topo): o centro do pixel 0,5 px para dentro
    let inset = |y: i32| -> i32 {
        let yy = if y < ei { y } else { h - 1 - y };
        let Some(p) = &perfil else { return 0 };
        if yy as f32 >= e {
            return 0;
        }
        let dy = yy as f32 + 0.5;
        for k in 0..=ei {
            let dx = k as f32 + 0.5;
            let d = if dx >= p.p {
                -dx.min(dy)
            } else {
                let dist = p.dist(dx, dy);
                if dy > p.y_at(dx) {
                    -dist
                } else {
                    dist
                }
            };
            if d <= -0.45 {
                return k; // (folga: na 1ª linha o centro fica a 0,5 px exatos da borda)
            }
        }
        -1 // linha inteira fora da curva
    };
    let mut rows: Vec<RECT> = Vec::new();
    let mut y = 0;
    while y < h {
        let k = inset(y);
        if k < 0 || 2 * k >= w_ {
            y += 1;
            continue;
        }
        if y >= ei && y < h - ei {
            rows.push(RECT { left: x0, top: y0 + y, right: x1, bottom: y0 + h - ei }); // o meio de uma vez
            y = h - ei;
            continue;
        }
        rows.push(RECT { left: x0 + k, top: y0 + y, right: x1 - k, bottom: y0 + y + 1 });
        y += 1;
    }
    let hdr = std::mem::size_of::<RGNDATAHEADER>();
    let mut buf = vec![0u8; hdr + rows.len() * std::mem::size_of::<RECT>()];
    unsafe {
        let rd = buf.as_mut_ptr() as *mut RGNDATAHEADER;
        *rd = RGNDATAHEADER { dwSize: hdr as u32, iType: RDH_RECTANGLES, nCount: rows.len() as u32, nRgnSize: (rows.len() * std::mem::size_of::<RECT>()) as u32, rcBound: RECT { left: x0, top: y0, right: x1, bottom: y1 } };
        std::ptr::copy_nonoverlapping(rows.as_ptr() as *const u8, buf.as_mut_ptr().add(hdr), rows.len() * std::mem::size_of::<RECT>());
        ExtCreateRegion(None, buf.len() as u32, buf.as_ptr() as *const RGNDATA)
    }
}
/// pt: botões do Mac / os três botões do app (46 pt cada no Windows)
pub const PATCH_L: f32 = 80.0;
pub const PATCH_R: f32 = 3.0 * 46.0 + 6.0;
/// a medida do app, quando já se sabe (e o grupo levado para a borda direita, coberto)
pub fn patch_r(i: &Info) -> f32 {
    if i.sem_botoes_dir {
        // Zen com semaforos_direita=1: a faixa cobre o canto direito do topo, como a do canto esquerdo
        return if lights_right(i) { patch_l(i) } else { 0.0 };
    }
    let mut b = if i.patch_r > 0.0 { i.patch_r } else { PATCH_R };
    if i.gr_w > 0 {
        let f = frame_rect(i.owner);
        b = b.max((f.right - f.left - i.gr_src) as f32 / scale(i.owner) + 2.0);
    }
    b
}
/// apps do Windows (barra padrão, mais alta que a do Mac): os botões 4 pt mais para dentro (Reddit, 20/11/2026)
pub fn win_app_inset(i: &Info) -> f32 {
    if i.custom || i.tool || own_app() || unified_bar(i.owner) != 0 || leopard::on() {
        0.0
    } else {
        4.0
    }
}
/// posição dos três botões (pt): centro do 1º, passo entre centros e raio; o desenho e o clique usam esta
pub fn lights_layout(i: &Info) -> (f32, f32, f32) {
    if barra_integrada(i) {
        return (16.0, 20.0, 6.0);
    }
    if i.coluna_pt != 0 && !lights_right(i) {
        let w = f32::from(i.coluna_pt);
        let passo = (w / 3.0).floor().min(23.0);
        return (w / 2.0 - passo, passo, (passo / 3.0).min(7.0));
    }
    let (mut lx0, mut lpitch, mut lr) = if i.tool { (14.0, 20.0, 6.0) } else { (19.0, 23.0, 7.0) };
    // Tahoe (guia, seção 9.1): só título = 14×14 com centro em 16, 23 entre eles; utilitário = 10×10, centro 13, 17
    if tema_tahoe() {
        (lx0, lpitch, lr) = if i.tool { (13.0, 17.0, 5.0) } else { (16.0, 23.0, 7.0) };
    }
    let u = unified_bar(i.owner);
    if u != 0 {
        // macOS 27: com barra de ferramentas 26, 49, 72; só título 16, 39, 62
        (lx0, lpitch, lr) = (if u > 40 { 26.0 } else { 16.0 }, 23.0, 7.0);
    }
    if leopard::on() && !i.tool && u == 0 {
        (lx0, lpitch, lr) = (14.5, 21.0, 7.0); // Leopard (medido)
    }
    // barra própria (Chrome e afins): como o Chrome do Mac; Zen sem botões à direita usa o espaçamento compacto do macOS
    if i.custom && !i.tool && !leopard::on() {
        if i.sem_botoes_dir {
            (lx0, lpitch, lr) = (16.0, 20.0, 6.0);
        } else {
            (lx0, lpitch, lr) = (19.0, 23.0, 7.0);
        }
    }
    (lx0 + win_app_inset(i), lpitch, lr)
}
/// pedido no Discord (Tymari, 28/11/2026): quem vem do Windows tem na memória os botões à direita. Com
/// semaforos_direita=1 os três ficam no canto direito na ordem do Windows (minimizar, ampliar, fechar: amarelo, verde,
/// vermelho), o fechar na ponta como lá. Vale na barra padrão, na barra própria (Chrome, Discord...) e no Zen, que
/// esconde os botões do Windows (sem_botoes_dir): nele a faixa da direita cobre o canto do topo
pub fn lights_right(i: &Info) -> bool {
    tema_tahoe();
    // o ajuste vale na barra padrão, na unificada do macOS 27 (os apps do WacOS) e nos apps com barra própria
    // (barra_mac_propria=1: Chrome, Discord, Zen...): os três botões vão para o canto direito, na ordem do Windows.
    // Com ele, a faixa pintada passa a ser a da direita (patch_left devolve 0) e o mj4 não leva mais grupos do app
    // para o lado dos botões: o que o app desenha à esquerda fica onde está
    G_DIREITA.load(Ordering::SeqCst)
}
/// semaforos_direita=1 (Ajustes > Experimental): o mj4 não move o que o app desenha na barra, os botões do Mac
/// ocupam a faixa da direita
pub fn semaforos_direita() -> bool {
    G_DIREITA.load(Ordering::SeqCst)
}
/// centro (pt) do botão k (0 vermelho, 1 amarelo, 2 verde) numa barra de ww pt; o desenho e o clique usam esta
pub fn light_x(i: &Info, k: usize, ww: f32) -> f32 {
    let (lx0, lpitch, _) = lights_layout(i);
    if lights_right(i) {
        // distância da borda direita em passos: vermelho 0, verde 1, amarelo 2
        let s = [0.0, 2.0, 1.0][k.min(2)];
        return ww - lx0 - s * lpitch;
    }
    lx0 + k as f32 * lpitch
}
/// largura (pt) da faixa da esquerda na barra própria: só até 6 pt depois do verde
pub fn patch_l(i: &Info) -> f32 {
    let (lx0, lp, lr) = lights_layout(i);
    let w = lx0 + 2.0 * lp + lr + 6.0;
    if i.coluna_pt != 0 && !lights_right(i) { w.min(f32::from(i.coluna_pt)) } else { w }
}
/// a faixa da esquerda pintada: os botões e, quando há, o grupo movido para depois deles
pub fn patch_left(i: &Info) -> f32 {
    if lights_right(i) {
        return 0.0; // os botões (e a faixa pintada) estão na faixa da direita
    }
    let sc = scale(i.owner);
    let mut w_ = patch_l(i);
    if i.coluna_pt != 0 {
        return w_; // uma cópia da medição anterior não pode cobrir o Voltar
    }
    if i.chunk_w != 0 {
        w_ = w_.max((i.chunk_dst + i.chunk_w) as f32 / sc + 4.0);
    }
    if i.seta_w != 0 {
        w_ = w_.max((i.seta_x + i.seta_w) as f32 / sc + 1.0); // o ˅ de verdade, escondido
    }
    w_
}
/// onde a linha das abas começa (gancho do Chrome)
pub fn lead_w(i: &Info) -> f32 {
    if lights_right(i) {
        return 0.0; // a linha das abas começa na borda: os botões do Mac não estão à esquerda
    }
    let (lx0, lp, lr) = lights_layout(i);
    lx0 + 2.0 * lp + lr + 4.0
}
/// o fundo do vazio das abas (Edge) está à mostra: some enquanto o botão esquerdo está apertado com o ponteiro na
/// barra, que é quando uma aba arrastada passa por cima dele
pub fn vazio_a_mostra(i: &mut Info) -> bool {
    i.vazio_x1 > i.vazio_x0 && !(unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0 && ponteiro_na_barra(i))
}
/// altura (pt) da área desenhada da barra própria, reservando a última linha de 1 px para o separador inferior
pub fn bar_content_h(i: &Info, hh: f32) -> f32 {
    bar_content_h_pt(i.custom, i.bar_h, scale(i.owner), hh)
}
fn bar_content_h_pt(custom: bool, bar_h: i32, sc: f32, hh: f32) -> f32 {
    if custom && bar_h > 1 {
        ((bar_h - 1) as f32 / sc).min(hh)
    } else {
        hh
    }
}
/// altura (pt) do centro dos botões: no meio da barra do app (a linha das abas no Chrome, como no Mac)
pub fn lights_y(i: &Info, hh: f32) -> f32 {
    if i.custom && i.bar_h != 0 {
        return bar_content_h(i, hh) / 2.0;
    }
    hh / 2.0
}
pub fn bar_rect(i: &mut Info) -> RECT {
    let u = unified_bar(i.owner);
    if u != 0 {
        // a faixa de cima da área do app
        let c = client_origin(i.owner);
        let cr = client_rect(i.owner);
        return RECT { left: c.x, top: c.y, right: c.x + cr.right, bottom: c.y + (u as f32 * scale(i.owner)).round() as i32 };
    }
    if !i.custom {
        let mut r = caption_rect(i.owner);
        // tamanho fixo (diálogos): o recorte pega a janela inteira; a barra vai até o recorte (sobrava uma faixa lisa)
        if (i.rgn.cx != 0 || winui_caption_child(i.owner)) && !zoomed(i.owner) {
            let (l, t, rr, _b) = insets(i);
            let wr = win_rect(i.owner);
            r.left = r.left.min(wr.left + l);
            r.right = r.right.max(wr.right - rr);
            r.top = r.top.min(wr.top + t);
        }
        if winui_caption_child(i.owner) && !zoomed(i.owner) {
            // a faixa cobre o quadro visível inteiro (o retângulo estendido do DWM, 1 px mais largo de cada lado
            // que a área do cliente no iCloud): com a largura do cliente, a superfície da janela aparecia 1 px
            // por fora do arco da faixa nos cantos (14/12/2026)
            let mut f = RECT::default();
            if unsafe { DwmGetWindowAttribute(i.owner, DWMWA_EXTENDED_FRAME_BOUNDS, &mut f as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32) }.is_ok() && f.right > f.left {
                r.left = r.left.min(f.left);
                r.right = r.right.max(f.right);
                r.top = r.top.min(f.top);
            }
        }
        return r;
    }
    let mut f = frame_rect(i.owner);
    let sc = scale(i.owner);
    // nunca mais baixa que os botões do Windows do app: o Claude tem a barra de 35 px e o Fechar de 36; na linha de baixo
    // o mouse de verdade chegava ao Fechar (dica "Close" e o vermelho)
    let mut h = if i.bar_h != 0 { i.bar_h } else { (32.0 * sc) as i32 }.max(i.botoes_h);
    // a cópia de uma aba levada (Windows Terminal) vai até o pé da barra, abaixo dos botões do app: a faixa também
    if i.custom && i.chunk_w != 0 {
        h = h.max(i.chunk_top + i.chunk_h);
    }
    if i.capas {
        f.left = i.capas_vis.left;
        f.right = i.capas_vis.right;
    }
    RECT { left: f.left, top: f.top, right: f.right, bottom: f.top + h }
}

// ---- a faixa filha por DirectComposition. O Chrome e o Electron desenham tudo pela placa de vídeo: uma filha desenhada
// pelo GDI ou em camadas não aparece neles. A faixa filha tem o próprio alvo de DirectComposition; o D3D11 e o
// DirectComposition só são carregados na primeira faixa filha.
struct DcDev {
    d3d: ID3D11Device,
    dev: IDCompositionDevice,
}
unsafe impl Send for DcDev {}
static DC_DEV: Mutex<Option<DcDev>> = Mutex::new(None);
static DC_TENTOU: AtomicBool = AtomicBool::new(false);
fn dc_iniciar() -> bool {
    let mut g = DC_DEV.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_some() {
        return true;
    }
    if DC_TENTOU.swap(true, Ordering::SeqCst) {
        return false;
    }
    unsafe {
        let mut dev: Option<ID3D11Device> = None;
        if D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None).is_err() {
            dev = None;
            if D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None).is_err() {
                return false;
            }
        }
        let Some(d3d) = dev else { return false };
        let Ok(dx) = d3d.cast::<IDXGIDevice>() else { return false };
        let Ok(cdev) = DCompositionCreateDevice::<_, IDCompositionDevice>(&dx) else { return false };
        *g = Some(DcDev { d3d, dev: cdev });
    }
    true
}
/// o desenho (BGRA pré-multiplicado, de cima para baixo) na faixa filha
pub fn dc_faixa(i: &mut Info, bits: *const core::ffi::c_void, ww: i32, hh: i32) -> bool {
    if !dc_iniciar() {
        return false;
    }
    let g = DC_DEV.lock().unwrap_or_else(|e| e.into_inner());
    let Some(d) = g.as_ref() else { return false };
    unsafe {
        let r = (|| -> Result<()> {
            if i.dc_target.is_none() {
                let t = d.dev.CreateTargetForHwnd(i.overlay, true)?;
                let v = d.dev.CreateVisual()?;
                t.SetRoot(&v)?;
                i.dc_target = Some(t);
                i.dc_visual = Some(v);
            }
            if i.dc_surface.is_none() || i.dc_w != ww || i.dc_h != hh {
                i.dc_surface = None;
                let s = d.dev.CreateSurface(ww as u32, hh as u32, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?;
                i.dc_w = ww;
                i.dc_h = hh;
                i.dc_visual.as_ref().unwrap().SetContent(&s)?;
                i.dc_surface = Some(s);
            }
            let s = i.dc_surface.as_ref().unwrap();
            let mut off = POINT::default();
            let sf: IDXGISurface = s.BeginDraw(None, &mut off)?;
            let mut ok = false;
            if let Ok(tx) = sf.cast::<ID3D11Texture2D>() {
                if let Ok(cx) = d.d3d.GetImmediateContext() {
                    let bx = D3D11_BOX { left: off.x as u32, top: off.y as u32, front: 0, right: (off.x + ww) as u32, bottom: (off.y + hh) as u32, back: 1 };
                    cx.UpdateSubresource(&tx, 0, Some(&bx), bits, (ww * 4) as u32, 0);
                    ok = true;
                }
            }
            drop(sf);
            s.EndDraw()?;
            if ok {
                d.dev.Commit()?;
                Ok(())
            } else {
                Err(E_FAIL.into())
            }
        })();
        r.is_ok()
    }
}
pub fn dc_soltar(i: &mut Info) {
    let g = DC_DEV.lock().unwrap_or_else(|e| e.into_inner());
    let Some(d) = g.as_ref() else { return };
    i.dc_surface = None;
    i.dc_visual = None;
    if let Some(t) = i.dc_target.take() {
        unsafe {
            let _ = t.SetRoot(None);
        }
    }
    i.dc_w = 0;
    i.dc_h = 0;
    unsafe {
        let _ = d.dev.Commit();
    }
}
/// espessura da borda fina desenhada pelo DWM (px) quando a faixa solta (!i.filho) fica por cima dela
fn dwm_border_px(i: &Info) -> i32 {
    if !(i.phoenix || (!i.filho && !i.capas)) || zoomed(i.owner) {
        return 0;
    }
    let mut v = 0u32;
    let ok = unsafe { DwmGetWindowAttribute(i.owner, DWMWINDOWATTRIBUTE(37), &mut v as *mut _ as *mut _, 4).is_ok() }; // VISIBLE_FRAME_BORDER_THICKNESS
    (if ok { v.clamp(1, 4) } else { 1 }) as i32
}
/// as miniaturas ao vivo (DWM) da própria janela na faixa: o grupo movido e o ˅ do Chrome na ponta direita
pub fn minis(i: &mut Info) {
    unsafe {
        if i.filho {
            // faixa filha: o grupo e o ˅ vão desenhados nela (img_grupo/img_seta), sem miniatura
            if i.th_grupo != 0 {
                let _ = DwmUnregisterThumbnail(i.th_grupo);
                i.th_grupo = 0;
            }
            if i.th_seta != 0 {
                let _ = DwmUnregisterThumbnail(i.th_seta);
                i.th_seta = 0;
            }
            return;
        }
        let ov = i.overlay;
        if ov.0.is_null() {
            return;
        }
        let r = bar_rect(i);
        let f = frame_rect(i.owner);
        let wr = win_rect(i.owner);
        let owner = i.owner;
        let put = |th: &mut isize, want: bool, src: RECT, dst: RECT| {
            if !want {
                if *th != 0 {
                    let _ = DwmUnregisterThumbnail(*th);
                    *th = 0;
                }
                return;
            }
            if *th == 0 {
                match DwmRegisterThumbnail(ov, owner) {
                    Ok(t) => *th = t,
                    Err(_) => return,
                }
            }
            let t = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_RECTSOURCE | DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY, rcSource: src, rcDestination: dst, fVisible: TRUE, opacity: 255, fSourceClientAreaOnly: FALSE };
            let _ = DwmUpdateThumbnailProperties(*th, &t);
        };
        let borda_px = dwm_border_px(i);
        let ct = i.chunk_top.max(borda_px);
        let ch = (i.chunk_h - (ct - i.chunk_top)).max(0);
        let (fx, fy, ox, oy) = (f.left - wr.left, f.top - wr.top, f.left - r.left, f.top - r.top);
        put(
            &mut i.th_grupo,
            i.chunk_w > 0 && ch > 0,
            RECT { left: fx + i.chunk_src, top: fy + ct, right: fx + i.chunk_src + i.chunk_w, bottom: fy + ct + ch },
            RECT { left: ox + i.chunk_dst, top: oy + ct, right: ox + i.chunk_dst + i.chunk_w, bottom: oy + ct + ch },
        );
        let ww = r.right - r.left;
        let m = (8.0 * scale(owner)).round() as i32;
        put(
            &mut i.th_seta,
            i.seta_w > 0,
            RECT { left: fx + i.seta_x, top: fy + i.seta_y, right: fx + i.seta_x + i.seta_w, bottom: fy + i.seta_y + i.seta_h },
            RECT { left: ww - m - i.seta_w, top: oy + i.seta_y, right: ww - m, bottom: oy + i.seta_y + i.seta_h },
        );
    }
}
pub fn desenha_nossas_na_foto(h: HWND, dc: HDC) {
    let Some(i) = info_of(h) else { return };
    if i.owner != h || i.custom {
        return;
    }
    let wr = win_rect(h);
    unsafe {
        // o mod tira o recorte com um arco fixo de 8 px e põe o resto opaco: os quatro cantos levam a cor da janela ali
        // antes da moldura (que desenha o arco por cima)
        let mut bx = RECT::default();
        if !zoomed(h) && GetWindowRgnBox(h, &mut bx) != GDI_REGION_TYPE(0) {
            let s = sq_ext(corner_radius(h) as f32, (bx.right - bx.left) as f32 / 2.0, (bx.bottom - bx.top) as f32 / 2.0).ceil() as i32 + 1;
            let cap = cap_color(i);
            let cor = [cap, cap, if i.bottom[0] != CLR_INVALID { i.bottom[0] } else { cap }, if i.bottom[1] != CLR_INVALID { i.bottom[1] } else { cap }];
            let q = [
                RECT { left: bx.left, top: bx.top, right: bx.left + s, bottom: bx.top + s },
                RECT { left: bx.right - s, top: bx.top, right: bx.right, bottom: bx.top + s },
                RECT { left: bx.left, top: bx.bottom - s, right: bx.left + s, bottom: bx.bottom },
                RECT { left: bx.right - s, top: bx.bottom - s, right: bx.right, bottom: bx.bottom },
            ];
            for k in 0..4 {
                let br = CreateSolidBrush(COLORREF(cor[k]));
                FillRect(dc, &q[k], br);
                let _ = DeleteObject(br);
            }
        }
        desenha_foto(dc, i.corner[0], &i.foto_moldura, i.foto_moldura_sz, &wr);
        desenha_foto(dc, i.overlay, &i.foto_barra, i.foto_barra_sz, &wr);
    }
}
unsafe fn geo(build: impl FnOnce(&ID2D1GeometrySink)) -> Option<ID2D1PathGeometry> {
    let f = fab()?;
    let g = f.d2d.CreatePathGeometry().ok()?;
    let sk = g.Open().ok()?;
    build(&sk);
    sk.Close().ok()?;
    Some(g)
}
fn arc(x: f32, y: f32, r: f32) -> D2D1_ARC_SEGMENT {
    D2D1_ARC_SEGMENT { point: pt(x, y), size: D2D_SIZE_F { width: r, height: r }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL }
}
pub fn window_text(h: HWND) -> String {
    let mut t = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut t) };
    String::from_utf16_lossy(&t[..n.max(0) as usize])
}
/// desenha a faixa (janela em camadas, alfa por pixel; ou a faixa filha por DirectComposition)
pub fn paint(i: &mut Info) {
    let Some(f) = fab() else { return };
    if i.overlay.0.is_null() {
        return;
    }
    let r = bar_rect(i);
    let (w_, h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
    let sc = scale(i.owner);
    i.vazio_oculto = i.vazio_x1 > i.vazio_x0 && !vazio_a_mostra(i);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            // sem memória para a imagem: pinta na próxima
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return;
        };
        let old = SelectObject(mem, bmp);
        // o alvo de desenho é reaproveitado (um por thread e escala): criar um a cada pintura custava mais que o desenho
        thread_local! {
            static ALVO: std::cell::RefCell<Option<(u32, ID2D1DCRenderTarget)>> = const { std::cell::RefCell::new(None) };
        }
        let alvo = ALVO.with(|a| {
            let mut a = a.borrow_mut();
            if let Some((k, t)) = a.as_ref() {
                if *k == sc.to_bits() {
                    return Some(t.clone());
                }
            }
            let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0 * sc, dpiY: 96.0 * sc, ..Default::default() };
            let t = f.d2d.CreateDCRenderTarget(&props).ok()?;
            *a = Some((sc.to_bits(), t.clone()));
            Some(t)
        });
        if let Some(dcrt) = alvo {
            let brc = RECT { left: 0, top: 0, right: w_, bottom: h };
            let _ = dcrt.BindDC(mem, &brc);
            let rt: ID2D1RenderTarget = dcrt.cast().unwrap();
            rt.BeginDraw();
            rt.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
            if let Ok(b) = rt.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) {
                paint_conteudo(i, &rt, &b, &r, w_ as f32 / sc, h as f32 / sc, sc);
            }
            if rt.EndDraw(None, None).is_err() {
                ALVO.with(|a| *a.borrow_mut() = None); // (alvo perdido: outro na próxima pintura)
            }
        }
        let (dst, src, sz) = (POINT { x: r.left, y: r.top }, POINT { x: 0, y: 0 }, SIZE { cx: w_, cy: h });
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        if i.filho {
            // filha: o desenho pela composição; o lugar (na área do app) e o topo entre as filhas dele pelo SetWindowPos
            let mut c = dst;
            let _ = ScreenToClient(i.owner, &mut c);
            let _ = GdiFlush();
            i.n_pint += 1;
            if !bits.is_null() {
                // igual à última (o mesmo desenho, do mesmo tamanho): não vai para a composição. Cada envio era um quadro
                // novo do DWM, e o mouse passando pela barra mandava vários por segundo
                let px = std::slice::from_raw_parts(bits as *const u64, (w_ * h / 2) as usize);
                let mut hs = 0xcbf2_9ce4_8422_2325u64 ^ ((w_ as u64) << 32 | h as u64);
                for v in px {
                    hs = (hs ^ v).wrapping_mul(0x100_0000_01b3);
                }
                if hs == i.ultimo_hash && i.dc_w == w_ && i.dc_h == h {
                    i.n_igual += 1;
                } else {
                    i.ultimo_hash = hs;
                    dc_faixa(i, bits, w_, h);
                }
            }
            diag_barra(i);
            // só quando muda de lugar/tamanho ou não está no topo das filhas (a cada movimento o app redesenhava à toa)
            let cur = win_rect(i.overlay);
            let mut cc = POINT { x: cur.left, y: cur.top };
            let _ = ScreenToClient(i.owner, &mut cc);
            if cc.x != c.x || cc.y != c.y || cur.right - cur.left != w_ || cur.bottom - cur.top != h || !faixa_no_topo(i) {
                i.n_topo += 1;
                let _ = SetWindowPos(i.overlay, HWND_TOP, c.x, c.y, w_, h, SWP_NOACTIVATE);
            }
            // a faixa filha só onde ela desenha (PR #263). O Chromium desenha a linha das abas numa filha IRMÃ
            // ("Intermediate D3D Window"), e o Windows corta da irmã de baixo o que a filha de cima cobre: a faixa da
            // largura toda deixava a linha inteira escura (Edge: abas ou a barra de endereço sumidas). Agora a região é
            // só o canto dos botões do Mac, o canto dos botões do app e as cópias (grupo, seta); o resto é do app.
            if i.custom {
                let f = frame_rect(i.owner);
                let (ox, oy) = (f.left - r.left, f.top - r.top);
                let abas = !GetPropW(i.owner, w!("MacJanelaAbas")).0.is_null();
                let pl = w_.min((patch_left(i) * sc).ceil() as i32);
                // Chrome com o gancho: o "pé" curvo da 1ª aba (embaixo, ~8 pt de altura) entra na área reservada antes
                // dela e a faixa cortava a curva num degrau quadrado (07/12/2026). Embaixo, abaixo do ˅ escondido, a
                // faixa só vai até o fim do verde; o resto é do Chrome (mesma cor da linha, sem degrau)
                let (lx0, lp, lr) = lights_layout(i);
                let fim_verde = ((lx0 + 2.0 * lp + lr + 1.0) * sc).ceil() as i32;
                let pe = if abas && i.bar_h > 0 && fim_verde < pl {
                    let mut t0 = oy + i.bar_h - (10.0 * sc).ceil() as i32;
                    if i.seta_w > 0 {
                        t0 = t0.max(oy + i.seta_y + i.seta_h);
                    }
                    t0.clamp(0, h)
                } else {
                    h
                };
                let rg = CreateRectRgn(0, 0, pl, pe);
                if pe < h {
                    let p = CreateRectRgn(0, pe, fim_verde, h);
                    let _ = CombineRgn(rg, rg, p, RGN_OR);
                    let _ = DeleteObject(p);
                }
                let add = |l: i32, t: i32, rr: i32, bb: i32| {
                    let (l, t, rr, bb) = (l.max(0), t.max(0), rr.min(w_), bb.min(h));
                    if rr <= l || bb <= t {
                        return;
                    }
                    let p = CreateRectRgn(l, t, rr, bb);
                    let _ = CombineRgn(rg, rg, p, RGN_OR);
                    let _ = DeleteObject(p);
                };
                // a da direita: só a linha das abas no Chrome com o gancho; nos outros, a altura toda da faixa (os botões
                // do Windows desenhados pelo app vão até embaixo, e a ponta vermelha do Fechar aceso aparecia por baixo)
                // (no Chrome, até o fim do Fechar dele: sobrava a linha de baixo do Fechar aceso, um risco vermelho)
                let pr = patch_r(i);
                if pr > 0.0 {
                    add(w_ - (pr * sc).ceil() as i32, 0, w_, if i.bar_h > 0 && abas { h.min(i.bar_h.max(i.botoes_h)) } else { h });
                }
                if i.chunk_w > 0 {
                    add(ox + i.chunk_dst, oy + i.chunk_top, ox + i.chunk_dst + i.chunk_w, oy + i.chunk_top + i.chunk_h);
                }
                if i.seta_w > 0 {
                    let x0 = w_ - (8.0 * sc).round() as i32 - i.seta_w;
                    add(x0, oy + i.seta_y, x0 + i.seta_w, oy + i.seta_y + i.seta_h);
                }
                if i.gr_w > 0 {
                    let x0 = w_ - (10.0 * sc).round() as i32 - i.gr_w;
                    add(x0, oy + i.gr_top, x0 + i.gr_w, oy + i.gr_top + i.gr_h);
                }
                if vazio_a_mostra(i) {
                    // o vazio das abas do Edge pintado com o fundo da linha (ver paint_conteudo)
                    add(ox + i.vazio_x0, oy, ox + i.vazio_x1, oy + if i.bar_h > 0 { i.bar_h } else { h });
                }
                let old = CreateRectRgn(0, 0, 0, 0);
                let same = GetWindowRgn(i.overlay, old) != GDI_REGION_TYPE(0) && EqualRgn(old, rg).as_bool();
                let _ = DeleteObject(old);
                if same {
                    let _ = DeleteObject(rg);
                } else {
                    let _ = SetWindowRgn(i.overlay, rg, true); // o Windows fica com a região
                }
            }
            if !i.minis.0.is_null() {
                let _ = SetWindowPos(i.minis, None, dst.x, dst.y, w_, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        } else {
            let _ = UpdateLayeredWindow(i.overlay, screen, Some(&dst), Some(&sz), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
            let _ = GdiFlush();
            if !bits.is_null() {
                i.foto_barra = std::slice::from_raw_parts(bits as *const u32, (w_ * h) as usize).to_vec();
                i.foto_barra_sz = sz;
            }
        }
        if i.custom {
            minis(i);
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
    }
}
unsafe fn line(rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, x1: f32, y1: f32, x2: f32, y2: f32, w_: f32) {
    rt.DrawLine(pt(x1, y1), pt(x2, y2), b, w_, None);
}
/// o conteúdo da faixa (pt): o fundo da barra própria, o metal do Leopard, a barra das janelas pela placa de vídeo, os
/// três botões e o título
unsafe fn paint_conteudo(i: &mut Info, rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, r: &RECT, ww: f32, hh: f32, sc: f32) {
    let Some(f) = fab() else { return };
    let owner = i.owner;
    if i.custom {
        // Faixa solta (!i.filho, ex.: Discord novo ou fallback sem DirectComposition): fica por cima da borda fina e dos
        // cantos que o DWM desenha (a filha fica por baixo deles): deixa a borda à mostra e acompanha o canto dos dois lados
        let borda = dwm_border_px(i) as f32 / sc;
        // fundo da cor da barra do app atrás dos botões do Mac, e por cima dos botões do app (cantos da janela)
        let fill = |c: u32, rr_: RectF, left_corner: bool| {
            b.SetColor(&cor_d2d(c, 1.0));
            // maximizada: canto reto; com as capas, o raio do Finder
            let rad = if zoomed(owner) {
                0.0
            } else if i.capas {
                corner_radius(owner) as f32 / sc
            } else if i.phoenix {
                18.0 // a curva da borda dele mede ~16 pt: com folga, o que sobra no canto e o fundo do proprio app
            } else if leopard::on() {
                (4.0 - borda).max(0.0)
            } else {
                (8.0 - borda).max(0.0)
            };
            let sqc = i.capas && rad > 0.0;
            let e = if sqc { sq_ext(rad, 1e6, hh) } else { rad };
            if let Some(g) = geo(|sk| {
                if left_corner {
                    sk.BeginFigure(pt(rr_.left, rr_.bottom), D2D1_FIGURE_BEGIN_FILLED);
                    sk.AddLine(pt(rr_.left, rr_.top + e));
                    if sqc {
                        sq_canto(sk, rr_.left + e, rr_.top + e, e, false);
                    } else {
                        sk.AddArc(&arc(rr_.left + rad, rr_.top, rad));
                    }
                    sk.AddLine(pt(rr_.right, rr_.top));
                    sk.AddLine(pt(rr_.right, rr_.bottom));
                } else {
                    sk.BeginFigure(pt(rr_.left, rr_.bottom), D2D1_FIGURE_BEGIN_FILLED);
                    sk.AddLine(pt(rr_.left, rr_.top));
                    sk.AddLine(pt(rr_.right - e, rr_.top));
                    if sqc {
                        sq_canto(sk, rr_.right - e, rr_.top + e, e, true);
                    } else {
                        sk.AddArc(&arc(rr_.right, rr_.top + rad, rad));
                    }
                    sk.AddLine(pt(rr_.right, rr_.bottom));
                }
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
            }) {
                rt.FillGeometry(&g, b, None);
            }
        };
        let ch = bar_content_h(i, hh);
        if !i.sem_botoes_dir && patch_left(i) > 0.0 {
            // gancho das abas: até depois do traço separador do Chrome, e com a linha de 1 px do topo dele por cima,
            // para a faixa não parecer uma caixa à parte na linha das abas
            let pl = patch_left(i) + i.sep_ext.max(0) as f32 / sc;
            if i.borda_topo != CLR_INVALID && i.borda_topo != i.left_color && borda == 0.0 {
                fill(i.borda_topo, rf(borda, borda, pl, ch), true);
                fill(i.left_color, rf(borda, borda + 1.0 / sc, pl, ch), true);
            } else {
                fill(i.left_color, rf(borda, borda, pl, ch), true);
            }
        }
        // por cima dos botões do Windows: canto reto. Quem arredonda a janela é o DWM; o nosso arco de 8 pt não casava com o
        // dele e a ponta do Fechar aceso (vermelho) aparecia no canto (Chrome, 06/12/2026)
        let pr = patch_r(i);
        if pr > 0.0 {
            // Zen sem botões do Windows à direita: a cor do próprio topo é a medida à esquerda
            let c = if i.sem_botoes_dir { i.left_color } else { i.right_color };
            if borda > 0.0 {
                fill(c, rf(ww - pr, borda, ww - borda, ch), false);
            } else {
                b.SetColor(&cor_d2d(c, 1.0));
                rt.FillRectangle(&rf(ww - pr, 0.0, ww, ch), b);
            }
        }
        // Edge: o vazio da linha das abas entre o "+" e a faixa da direita ele não desenha (preto puro, medido na
        // foto): a faixa pinta o fundo da linha ali, só até o pé da linha. O clique atravessa (HTTRANSPARENT)
        if vazio_a_mostra(i) {
            let fr = frame_rect(owner);
            let ox = (fr.left - r.left) as f32 / sc;
            b.SetColor(&cor_d2d(i.left_color, 1.0));
            rt.FillRectangle(&rf(ox + i.vazio_x0 as f32 / sc, 0.0, ox + i.vazio_x1 as f32 / sc, ch), b);
        }
        if i.filho {
            // o grupo movido e o ˅ (cópias da foto do app), no lugar deles na faixa
            let fr = frame_rect(owner);
            let (ox, oy) = ((fr.left - r.left) as f32 / sc, (fr.top - r.top) as f32 / sc);
            // realce do mouse: o app não acende o botão com o mouse repassado por mensagem; a faixa põe um véu claro
            // (no Chromium, nas cópias da direita, nada: o mouse não vai mais para o app ali e o véu era a única coisa que
            // aparecia ao passar o mouse no canto do Claude; a cópia fica igual ao app parado)
            let dark_ = i.dark;
            let sobre_x = i.sobre_x as f32 / sc;
            let img = |px: &[u32], iw: i32, ih: i32, dx: f32, dy: f32, realce: bool| {
                if iw <= 0 || ih <= 0 || px.len() != (iw * ih) as usize {
                    return;
                }
                let bp = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0 * sc, dpiY: 96.0 * sc };
                let Ok(bm) = rt.CreateBitmap(D2D_SIZE_U { width: iw as u32, height: ih as u32 }, Some(px.as_ptr() as *const _), (iw * 4) as u32, &bp) else { return };
                rt.DrawBitmap(&bm, Some(&rf(dx, dy, dx + iw as f32 / sc, dy + ih as f32 / sc)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None);
                if realce {
                    b.SetColor(&if dark_ { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.07) });
                    let (x0, x1) = if iw as f32 / sc <= 44.0 {
                        (dx + 1.0, dx + iw as f32 / sc - 1.0)
                    } else {
                        // grupo largo (o ⤢ e o ▭ do Claude): só o botão debaixo do ponteiro, ~28 pt
                        let c = sobre_x.clamp(dx + 14.0, dx + iw as f32 / sc - 14.0);
                        (c - 14.0, c + 14.0)
                    };
                    rt.FillRoundedRectangle(&rr(rf(x0, dy + 1.0, x1, dy + ih as f32 / sc - 1.0), 6.0, 6.0), b);
                }
            };
            if i.chunk_w > 0 {
                img(&i.img_grupo, i.chunk_w, i.chunk_h, ox + i.chunk_dst as f32 / sc, oy + i.chunk_top as f32 / sc, false);
            }
            if i.seta_w > 0 {
                img(&i.img_seta, i.seta_w, i.seta_h, ww - 8.0 - i.seta_w as f32 / sc, oy + i.seta_y as f32 / sc, i.sobre == 2 && !i.cromo);
            }
            if i.gr_w > 0 {
                img(&i.img_grupo_r, i.gr_w, i.gr_h, ww - 10.0 - i.gr_w as f32 / sc, oy + i.gr_top as f32 / sc, i.sobre == 3 && !i.cromo);
            }
        }
        if i.capas && !zoomed(owner) {
            // o fio da borda do DWM, que as faixas cobrem nos lados
            let fundo = GetPropW(owner, w!("MacJanelaFundo")).0 as isize;
            let dk = if fundo != 0 { fundo == 2 } else { dark() };
            b.SetColor(&if dk { col(0x4A as f32 / 255.0, 0x4A as f32 / 255.0, 0x4D as f32 / 255.0, 1.0) } else { col(0xC2 as f32 / 255.0, 0xC2 as f32 / 255.0, 0xC5 as f32 / 255.0, 1.0) });
            let rr_ = corner_radius(owner) as f32 / sc;
            let (o, lw) = (0.5 / sc, 1.0 / sc);
            let ef = sq_ext(rr_, 1e6, hh);
            let ei = (ef - o).max(0.0); // o fio corre meio pixel por dentro
            for side in 0..2 {
                let pl = patch_left(i);
                let pr = patch_r(i);
                if (side == 0 && pl <= 0.0) || (side == 1 && pr <= 0.0) {
                    continue;
                }
                if let Some(g) = geo(|sk| {
                    if side == 0 {
                        sk.BeginFigure(pt(o, hh), D2D1_FIGURE_BEGIN_HOLLOW);
                        sk.AddLine(pt(o, ef));
                        sq_canto(sk, ef, ef, ei, false);
                        sk.AddLine(pt(pl, o));
                    } else {
                        sk.BeginFigure(pt(ww - pr, o), D2D1_FIGURE_BEGIN_HOLLOW);
                        sk.AddLine(pt(ww - ef, o));
                        sq_canto(sk, ww - ef, ef, ei, true);
                        sk.AddLine(pt(ww - o, hh));
                    }
                    sk.EndFigure(D2D1_FIGURE_END_OPEN);
                }) {
                    rt.DrawGeometry(&g, b, lw, None);
                }
            }
        }
    }
    // Leopard: a barra de título padrão vira o metal cinza do 10.5 de ponta a ponta (com os cantos de cima da janela)
    let u = unified_bar(owner);
    let leo = leopard::on() && !i.custom && !i.tool && u == 0;
    if leo {
        leopard::metal(rt, rf(0.0, 0.0, ww, hh), i.active, i.dark, true, if zoomed(owner) { 0.0 } else { corner_radius(owner) as f32 / sc });
    } else if !i.custom && !i.tool && u == 0 && (pinta_barra_na_faixa(owner) || winui_caption_child(owner)) {
        // janela que desenha tudo pela placa de vídeo (Windows Terminal, GTK): a barra que o PaintNC pinta não aparece e,
        // com o recorte, ficava transparente (issues #20 e #26): a cor da barra vai aqui, com os cantos de cima
        b.SetColor(&cor_d2d(cap_color(i), 1.0));
        // WinUI com a filha dos botões: quem arredonda é o DWM (a região não corta a superfície composta dele e o
        // canto quadrado da janela aparecia por fora do squircle da faixa, iCloud 14/12/2026). A faixa acompanha o
        // arco do DWM: 8 px do Windows, ou o raio do tema com o ajudante de cantos ligado (cantos_dwm=1, 16 pt no
        // Tahoe) — com 8 fixo o canto de cima ficava menor que o de baixo, que o DWM já arredondava com 16
        let winui = winui_caption_child(owner);
        let rad = if zoomed(owner) {
            0.0
        } else if winui {
            dwm_corner_radius(owner) as f32 / sc
        } else {
            corner_radius(owner) as f32 / sc
        };
        rt.PushAxisAlignedClip(&rf(0.0, 0.0, ww, hh), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        if rad > 0.0 {
            let e = if winui { rad } else { sq_ext(rad, 1e6, hh + rad) };
            if let Some(g) = geo(|sk| {
                sk.BeginFigure(pt(0.0, hh + 1.0), D2D1_FIGURE_BEGIN_FILLED);
                sk.AddLine(pt(0.0, e));
                if winui {
                    sk.AddArc(&arc(e, 0.0, e));
                } else {
                    sq_canto(sk, e, e, e, false);
                }
                sk.AddLine(pt(ww - e, 0.0));
                if winui {
                    sk.AddArc(&arc(ww, e, e));
                } else {
                    sq_canto(sk, ww - e, e, e, true);
                }
                sk.AddLine(pt(ww, hh + 1.0));
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
            }) {
                rt.FillGeometry(&g, b, None);
            }
        } else {
            rt.FillRoundedRectangle(&rr(rf(0.0, 0.0, ww, hh + rad + 1.0), rad, rad), b);
        }
        rt.PopAxisAlignedClip();
    }
    if semaforo::system1() && !i.custom && !i.tool && u == 0 {
        paint_system1(i, rt, b, f, ww, hh, sc);
        return;
    }
    // os três botões no tamanho padrão do projeto: 14 pt, 23 pt entre centros
    let on = semaforo::pick([col(1.0, 0.373, 0.341, 1.0), col(0.996, 0.737, 0.18, 1.0), col(0.157, 0.784, 0.251, 1.0)], semaforo::Kind::Fill);
    let st = i.style as u32;
    let can = [true, st & WS_MINIMIZEBOX.0 != 0, st & WS_MAXIMIZEBOX.0 != 0];
    let (_, _, lr) = lights_layout(i);
    let clip_lights = i.custom && i.bar_h > 1;
    if clip_lights {
        rt.PushAxisAlignedClip(&rf(0.0, 0.0, ww, bar_content_h(i, hh)), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    }
    for k in 0..3 {
        let c = pt(light_x(i, k, ww), lights_y(i, hh));
        let lit = (i.active || i.hover_lights) && can[k];
        // "Apple Liquid Glass" (experimental): the button stretches when pulled
        let _puxa = comum::elastico::puxar_com(rt, i.overlay, k as i32, c, lr, can[k] && G_APPLE.load(Ordering::SeqCst), G_PARADO.load(Ordering::SeqCst), Some(repinta_faixa));
        b.SetColor(&if lit {
            on[k]
        } else if i.dark {
            col(1.0, 1.0, 1.0, 0.22)
        } else {
            col(0.0, 0.0, 0.0, 0.18)
        });
        // Golden Gate: a imagem do botão já traz a borda; o disco liso por baixo e o aro escuro por cima apareciam na
        // borda semitransparente dela (contorno escuro, "anti-aliasing errado" no Chrome)
        let gg = semaforo::aqua() && !leopard::on();
        if !gg {
            rt.FillEllipse(&ell(c, lr, lr), b);
        }
        semaforo::gloss(rt, c, lr, b);
        if !gg {
            b.SetColor(&col(0.0, 0.0, 0.0, 0.12));
            rt.DrawEllipse(&ell(c, lr - 0.25, lr - 0.25), b, 0.5, None);
        }
        if !i.hover_lights || !can[k] {
            continue;
        }
        b.SetColor(&col(0.0, 0.0, 0.0, 0.55));
        let a = 2.6;
        if k == 0 {
            comum::draw_strokes(rt, b, &[(pt(c.x - a, c.y - a), pt(c.x + a, c.y + a)), (pt(c.x - a, c.y + a), pt(c.x + a, c.y - a))], 1.2, None);
        } else if k == 1 {
            line(rt, b, c.x - 3.2, c.y, c.x + 3.2, c.y, 1.3);
        } else if tema_tahoe() && !i.tool {
            // Tahoe: setas diagonais da tela cheia (o "+" é a variante do ⌥)
            let (s, o) = (3.6f32, 0.6f32);
            if let Some(g) = geo(|sk| {
                sk.BeginFigure(pt(c.x - s, c.y - s), D2D1_FIGURE_BEGIN_FILLED);
                sk.AddLine(pt(c.x + s - o * 2.0, c.y - s));
                sk.AddLine(pt(c.x - s, c.y + s - o * 2.0));
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                sk.BeginFigure(pt(c.x + s, c.y + s), D2D1_FIGURE_BEGIN_FILLED);
                sk.AddLine(pt(c.x - s + o * 2.0, c.y + s));
                sk.AddLine(pt(c.x + s, c.y - s + o * 2.0));
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
            }) {
                rt.FillGeometry(&g, b, None);
            }
        } else {
            comum::draw_strokes(rt, b, &[(pt(c.x - 3.2, c.y), pt(c.x + 3.2, c.y)), (pt(c.x, c.y - 3.2), pt(c.x, c.y + 3.2))], 1.3, None);
        }
    }
    if clip_lights {
        rt.PopAxisAlignedClip();
    }
    // título centralizado
    let t = window_text(owner);
    let tw = w(&t);
    if barra_integrada(i) {
        let left = patch_l(i) + 4.0;
        let right = ww - 12.0;
        if !t.is_empty() && right > left {
            if let Some(tf) = f.tf_integrada.as_ref().or(f.tf.as_ref()) {
                let v = if i.dark { 1.0 } else { 0.0 };
                b.SetColor(&col(v, v, v, if i.active { 0.88 } else { 0.52 }));
                rt.DrawText(&tw, tf, &rf(left, 0.0, right, hh), b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
        }
    } else if i.tool && !t.is_empty() {
        if let Some(tf) = &f.tf_tool {
            // plug-in: título cinza, menor, no meio
            b.SetColor(&col(1.0, 1.0, 1.0, if i.active { 0.62 } else { 0.38 }));
            rt.DrawText(&tw, tf, &rf(70.0, 0.0, ww - 70.0, hh), b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    } else if !t.is_empty() && !i.custom && !((semaforo::aqua() || unified_bar(i.owner) > 0) && own_app()) {
        // macOS 27, e os nossos apps de barra unificada em qualquer tema (Tahoe, Clima no Sequoia): sem o título
        if let Some(tf) = &f.tf {
            let tfl = if leo { f.tf_leo.as_ref().unwrap_or(tf) } else { tf };
            if leo && !i.dark {
                // Leopard: o título em relevo (sombra branca 1 pt abaixo)
                b.SetColor(&col(1.0, 1.0, 1.0, if i.active { 0.55 } else { 0.35 }));
                rt.DrawText(&tw, tfl, &rf(80.0, 1.0, ww - 80.0, hh + 1.0), b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            }
            b.SetColor(&if i.dark { col(1.0, 1.0, 1.0, if i.active { 0.86 } else { 0.42 }) } else { col(0.0, 0.0, 0.0, if i.active { 0.85 } else { 0.40 }) });
            rt.DrawText(&tw, tfl, &rf(80.0, 0.0, ww - 80.0, hh), b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }
}
/// System 1 (barra padrão): a barra branca com as listras horizontais (só na janela ativa), o título no meio numa faixa
/// branca, a caixa de fechar quadrada à esquerda e a linha preta embaixo. Desenho próprio, em preto e branco
unsafe fn paint_system1(i: &Info, rt: &ID2D1RenderTarget, b: &ID2D1SolidColorBrush, f: &Fab, ww: f32, hh: f32, sc: f32) {
    let px = 1.0 / sc;
    let (preto, branco) = (col(0.0, 0.0, 0.0, 1.0), col(1.0, 1.0, 1.0, 1.0));
    b.SetColor(&branco);
    rt.FillRectangle(&rf(0.0, 0.0, ww, hh), b);
    b.SetColor(&preto);
    rt.FillRectangle(&rf(0.0, hh - px, ww, hh), b);
    let cy = lights_y(i, hh);
    let topo = (cy - 5.5).round();
    if i.active {
        // seis listras de 1 pixel, uma linha sim e outra não, de borda a borda (2 pt das pontas)
        for k in 0..6 {
            let y = topo + 2.0 * k as f32;
            rt.FillRectangle(&rf(2.0, y, ww - 2.0, y + px), b);
        }
    }
    // a caixa de fechar: um quadrado de 11 pt com um vão branco em volta, por cima das listras
    let cx = light_x(i, 0, ww);
    let caixa = rf((cx - 5.5).round(), topo, (cx - 5.5).round() + 11.0, topo + 11.0);
    if i.active {
        b.SetColor(&branco);
        rt.FillRectangle(&rf(caixa.left - 2.0, caixa.top - 1.0, caixa.right + 2.0, caixa.bottom + 1.0), b);
        b.SetColor(&preto);
        rt.DrawRectangle(&rf(caixa.left + px / 2.0, caixa.top + px / 2.0, caixa.right - px / 2.0, caixa.bottom - px / 2.0), b, px, None);
        if i.hover_lights {
            // apertando/passando: o X dentro da caixa
            comum::draw_strokes(rt, b, &[(pt(caixa.left + 3.0, caixa.top + 3.0), pt(caixa.right - 3.0, caixa.bottom - 3.0)), (pt(caixa.left + 3.0, caixa.bottom - 3.0), pt(caixa.right - 3.0, caixa.top + 3.0))], px, None);
        }
    }
    // o título no meio, numa faixa branca que corta as listras
    let t = window_text(i.owner);
    if t.is_empty() {
        return;
    }
    let Some(tf) = f.tf_s1.as_ref().or(f.tf.as_ref()) else { return };
    let tw = w(&t);
    let larg = f.dw.CreateTextLayout(&tw, tf, (ww - 120.0).max(10.0), hh).ok().and_then(|l| {
        let mut m = DWRITE_TEXT_METRICS::default();
        l.GetMetrics(&mut m).ok().map(|_| m.width)
    });
    let larg = larg.unwrap_or(ww * 0.4).min(ww - 120.0);
    let x0 = ((ww - larg) / 2.0 - 8.0).round();
    b.SetColor(&branco);
    rt.FillRectangle(&rf(x0, 0.0, ww - x0, hh - px), b);
    b.SetColor(&if i.active { preto } else { col(0.0, 0.0, 0.0, 0.5) });
    let aa = rt.GetTextAntialiasMode();
    rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_ALIASED);
    rt.DrawText(&tw, tf, &rf(60.0, 0.0, ww - 60.0, hh), b, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
    rt.SetTextAntialiasMode(aa);
}
pub fn hit_light(i: &mut Info, client_pt: POINT) -> i32 {
    let sc = scale(i.owner);
    let r = bar_rect(i);
    let hh = (r.bottom - r.top) as f32 / sc;
    let (x, y) = (client_pt.x as f32 / sc, client_pt.y as f32 / sc);
    let ww = (r.right - r.left) as f32 / sc;
    // System 1: só a caixa de fechar (os outros dois não aparecem na barra)
    if semaforo::system1() && !i.custom && !i.tool && unified_bar(i.owner) == 0 {
        return if (x - light_x(i, 0, ww)).abs() <= 9.0 && (y - lights_y(i, hh)).abs() <= 8.0 { 0 } else { -1 };
    }
    botao_em(i, x, y, ww, hh)
}

fn botao_em(i: &Info, x: f32, y: f32, ww: f32, hh: f32) -> i32 {
    if (y - lights_y(i, hh)).abs() > 8.0 {
        return -1;
    }
    let compacto = i.coluna_pt != 0 && !lights_right(i);
    let raio = if compacto { (lights_layout(i).1 / 2.0).min(9.0) } else { 9.0 };
    (0..3).find(|&k| {
        let dx = x - light_x(i, k as usize, ww);
        if compacto { dx >= -raio && dx < raio } else { dx.abs() <= raio }
    }).unwrap_or(-1)
}
/// bordas invisíveis de redimensionar (fora da parte visível da janela), em px da janela: (l, t, r, b)
pub fn frame_insets(h: HWND) -> (i32, i32, i32, i32) {
    let wr = win_rect(h);
    unsafe {
        let aware = GetAwarenessFromDpiAwarenessContext(GetWindowDpiAwarenessContext(h)) != DPI_AWARENESS_UNAWARE;
        let mut fb = RECT::default();
        if aware && DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_ok() {
            return (fb.left - wr.left, fb.top - wr.top, wr.right - fb.right, wr.bottom - fb.bottom);
        }
        let dpi = GetDpiForWindow(h);
        let b = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        (b, 0, b, b)
    }
}
/// cantos mais arredondados que os 8 px do Windows: rente à área do app nos lados e embaixo; em cima, a barra inteira
/// (barra padrão) ou nada (barra própria)
pub fn insets(i: &mut Info) -> (i32, i32, i32, i32) {
    let wr = win_rect(i.owner);
    if i.custom {
        let f = frame_rect(i.owner);
        return (f.left - wr.left, f.top - wr.top, wr.right - f.right, wr.bottom - f.bottom);
    }
    let c = client_origin(i.owner);
    let cr = client_rect(i.owner);
    let (mut l, mut rr_, mut b) = (c.x - wr.left, wr.right - (c.x + cr.right), wr.bottom - (c.y + cr.bottom));
    let t = if i.custom || controles::is_alert(i.owner) {
        c.y - wr.top
    } else if zoomed(i.owner) {
        l
    } else {
        0
    };
    // tamanho fixo (diálogos) e janelas de plug-in: o retângulo inteiro vira a janela
    if !i.custom && !i.tool && get_style(i.owner) as u32 & WS_THICKFRAME.0 == 0 && !zoomed(i.owner) {
        l = 0;
        rr_ = 0;
        b = 0;
    }
    (l, t, rr_, b)
}
// ---- cor da barra lembrada por programa (HKCU\Software\ShellProprio\MacJanela\Cores): a janela já abre na cor certa
pub const COLORS_KEY: PCWSTR = w!("Software\\ShellProprio\\MacJanela\\Cores");
pub fn exe_name() -> String {
    let mut p = [0u16; 260];
    let n = unsafe { GetModuleFileNameW(None, &mut p) } as usize;
    let s = String::from_utf16_lossy(&p[..n]);
    s.rsplit('\\').next().unwrap_or("").to_lowercase()
}
/// por janela: o programa e, nas janelas secundárias (com dono), o título
pub fn color_key(h: HWND) -> String {
    let mut k = exe_name();
    if !h.0.is_null() && !owner_of(h).0.is_null() {
        let t = window_text(h);
        let t: String = t.chars().take(79).collect();
        if !t.is_empty() {
            k += &format!("|{t}");
        }
    }
    k
}
pub fn saved_color(h: HWND) -> u32 {
    let mut v = 0u32;
    let mut cb = 4u32;
    unsafe {
        if RegGetValueW(HKEY_CURRENT_USER, COLORS_KEY, pc(&wz(&color_key(h))), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut cb)).is_ok() {
            return v;
        }
    }
    if !h.0.is_null() && !owner_of(h).0.is_null() {
        return saved_color(HWND::default()); // diálogo novo: a do programa por enquanto
    }
    CLR_INVALID
}
/// índice de cores_mem: o estado (ativa) e o tema do Windows (o Chromium segue o claro/escuro do sistema)
pub fn cores_k(ativa: bool, escuro: bool) -> usize {
    ativa as usize + 2 * escuro as usize
}
/// barra própria: as duas cores (esquerda, direita) da barra do app ativa ou inativa, por programa, classe e tema
/// (o nome sem tema é o de antes; vale só na falta do novo)
fn cores_nome(h: HWND, ativa: bool, escuro: Option<bool>) -> String {
    let tema = match escuro {
        Some(true) => "-escuro",
        Some(false) => "-claro",
        None => "",
    };
    format!("{}|{}|{}{}", exe_name(), class_name(h), if ativa { "propria-ativa" } else { "propria-inativa" }, tema)
}
pub fn cores_lidas(h: HWND, ativa: bool, escuro: bool) -> Option<(u32, u32)> {
    let ler = |nome: String| {
        let mut v = 0u64;
        let mut cb = 8u32;
        unsafe { RegGetValueW(HKEY_CURRENT_USER, COLORS_KEY, pc(&wz(&nome)), RRF_RT_REG_QWORD, None, Some(&mut v as *mut _ as *mut _), Some(&mut cb)) }
            .is_ok()
            .then_some(((v >> 32) as u32, v as u32))
    };
    // a lembrada sem tema (builds de antes) só vale para o tema de agora: no outro ela é de antes da troca
    ler(cores_nome(h, ativa, Some(escuro))).or_else(|| if escuro == dark() { ler(cores_nome(h, ativa, None)) } else { None })
}
pub fn cores_gravar(h: HWND, ativa: bool, escuro: bool, c: (u32, u32)) {
    let nome = cores_nome(h, ativa, Some(escuro));
    let _ = std::thread::Builder::new().spawn(move || unsafe {
        let v = ((c.0 as u64) << 32 | c.1 as u64).to_le_bytes();
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, COLORS_KEY, pc(&wz(&nome)), REG_QWORD.0, Some(v.as_ptr() as *const _), 8);
    });
}
/// barra própria: um evento que pode trocar a cor da barra do app (ativar, desativar, aba, tema). A medida do log (quanto
/// tempo até a faixa ficar na cor certa) conta a partir daqui
pub fn evento_cor(i: &mut Info, qual: &'static str) {
    i.ativou_at = tick() | 1;
    i.cor_evento = qual;
    i.cor_mudou_at = 0;
    i.cor_conferida = false;
}
/// a cor lembrada do estado `ativa` (no tema de agora) vai já para a faixa (abrir, ativar, desativar, trocar de tema):
/// false se não há. A do título de agora (a aba da frente) vale mais que a do estado
pub fn cores_do_estado(i: &mut Info, ativa: bool) -> bool {
    let escuro = dark();
    let (l, r) = if let Some(c) = cor_do_titulo(i, &window_text(i.owner), ativa, escuro) {
        c
    } else {
        let k = cores_k(ativa, escuro);
        if !i.cores_ok[k] {
            return false;
        }
        i.cores_mem[k]
    };
    i.left_color = l;
    i.right_color = r;
    i.dark = luma_escura_(l);
    true
}
fn chave_titulo(t: &str, ativa: bool, escuro: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hs = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut hs);
    ativa.hash(&mut hs);
    escuro.hash(&mut hs);
    hs.finish()
}
pub fn cor_do_titulo(i: &Info, t: &str, ativa: bool, escuro: bool) -> Option<(u32, u32)> {
    if t.is_empty() {
        return None;
    }
    let k = chave_titulo(t, ativa, escuro);
    i.cores_titulo.iter().find(|e| e.0 == k).map(|e| e.1)
}
/// guarda a cor assentada do título de agora (no máximo 64 títulos por janela; sai o mais antigo)
pub fn lembra_cor_titulo(i: &mut Info, ativa: bool, escuro: bool, c: (u32, u32)) {
    let t = window_text(i.owner);
    if t.is_empty() {
        return;
    }
    let k = chave_titulo(&t, ativa, escuro);
    if let Some(p) = i.cores_titulo.iter().position(|e| e.0 == k) {
        if i.cores_titulo[p].1 == c {
            return;
        }
        i.cores_titulo.remove(p);
    } else if i.cores_titulo.len() >= 64 {
        i.cores_titulo.remove(0);
    }
    i.cores_titulo.push((k, c));
}
fn luma_escura_(c: u32) -> bool {
    (get_r(c) as u32 * 299 + get_g(c) as u32 * 587 + get_b(c) as u32 * 114) / 1000 < 128
}
/// uma linha "barra:" a cada 5 s com atividade: quantas pinturas (e quantas iguais à anterior, que não foram para a
/// composição) e fotos da janela, com o motivo da última foto
pub fn diag_barra(i: &mut Info) {
    let agora = tick() | 1;
    if i.diag_at == 0 {
        i.diag_at = agora;
        return;
    }
    if agora.wrapping_sub(i.diag_at) < 5000 {
        return;
    }
    if i.n_pint + i.n_foto + i.n_regiao + i.n_topo > 0 {
        conta(
            i.owner,
            &format!(
                "5 s: {} pinturas ({} iguais, não enviadas), {} fotos da janela{}, {} trocas de cor{}, {} vezes as cópias mudaram de lugar, {} botões do WinUI escondidos de novo, {} vezes a faixa de volta ao topo",
                i.n_pint,
                i.n_igual,
                i.n_foto,
                if i.n_foto > 0 { format!(" (última: {})", i.foto_motivo) } else { String::new() },
                i.n_cor,
                if i.n_cor > 0 {
                    let c = i.cor_ult;
                    format!(" (última: esq {:06X}->{:06X} dir {:06X}->{:06X} altura {}->{})", c[0], c[1], c[2], c[3], c[4], c[5])
                } else {
                    String::new()
                },
                i.n_geo,
                i.n_regiao,
                i.n_topo
            ),
        );
    }
    i.n_cor = 0;
    i.n_regiao = 0;
    i.n_topo = 0;
    i.n_pint = 0;
    i.n_igual = 0;
    i.n_foto = 0;
    i.n_geo = 0;
    i.diag_at = agora;
}
/// grava em outra thread: escrever no Registro também espera o disco
pub fn save_color(h: HWND, c: u32) {
    let nome = color_key(h);
    let _ = std::thread::Builder::new().spawn(move || unsafe {
        let v = c.to_le_bytes();
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, COLORS_KEY, pc(&wz(&nome)), REG_DWORD.0, Some(v.as_ptr() as *const _), 4);
    });
}
pub fn cap_color(i: &Info) -> u32 {
    if i.cap != CLR_INVALID {
        return i.cap;
    }
    if dark() {
        rgb(0x2D, 0x2D, 0x2F)
    } else {
        rgb(0xE9, 0xE9, 0xEA)
    }
}
/// com o recorte o Windows desenha a barra no estilo clássico: pintamos nós a área fora do programa, lisa, na cor da
/// barra (os botões e o título vêm da faixa por cima)
pub fn paint_nc(i: &Info) {
    if i.custom || i.rgn.cx == 0 {
        return;
    }
    let h = i.owner;
    unsafe {
        let dc = GetWindowDC(h);
        if dc.is_invalid() {
            return;
        }
        let wr = win_rect(h);
        let c = client_origin(h);
        let cr = client_rect(h);
        let topo = fim_titulo(h, wr.top, c.y);
        let _ = ExcludeClipRect(dc, c.x - wr.left, topo - wr.top, c.x - wr.left + cr.right, c.y - wr.top + cr.bottom);
        let b = CreateSolidBrush(COLORREF(cap_color(i)));
        let all = RECT { left: 0, top: 0, right: wr.right - wr.left, bottom: wr.bottom - wr.top };
        FillRect(dc, &all, b);
        let _ = DeleteObject(b);
        ReleaseDC(h, dc);
    }
}
/// tela cheia do próprio app (Ableton Ctrl+Shift+F, vídeos...): nada de cantos, contorno, faixa ou sombra, como no Mac
pub fn fullscreen(h: HWND) -> bool {
    if iconic(h) {
        return false;
    }
    let cr = client_rect(h);
    let a = client_origin(h);
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
            return false;
        }
        let m = mi.rcMonitor;
        let cobre = a.x <= m.left && a.y <= m.top && a.x + cr.right >= m.right && a.y + cr.bottom >= m.bottom
            || comum::ampliacao::tela_cheia_com_menu(h, m, RECT { left: a.x, top: a.y, right: a.x + cr.right, bottom: a.y + cr.bottom });
        // maximizada: o Chrome entra no F11 a partir do maximizado; conta como tela cheia se cobre o monitor inteiro, além
        // da área de trabalho
        if zoomed(h) {
            return cobre && mi.rcWork != mi.rcMonitor;
        }
        // Players e jogos entram em tela cheia sem tirar o estilo da barra de título (WS_CAPTION), então o estilo não
        // exclui mais (issue #101): o que manda é cobrir o monitor inteiro. Uma janela com barra de verdade não chega a
        // isso pelo caminho comum (a área de trabalho limita); quem se dimensiona assim quer a tela toda.
        cobre
    }
}
static OWN: AtomicI32 = AtomicI32::new(-1);
/// um dos apps do próprio WacOS (WacOS*.exe): no macOS 27 a barra deles não tem título
pub fn own_app() -> bool {
    if OWN.load(Ordering::SeqCst) < 0 {
        let mut p = [0u16; 260];
        let n = unsafe { GetModuleFileNameW(None, &mut p) } as usize;
        let s = String::from_utf16_lossy(&p[..n]);
        let nome = s.rsplit('\\').next().unwrap_or("").to_lowercase();
        OWN.store(nome.starts_with("wacos") as i32, Ordering::SeqCst);
    }
    OWN.load(Ordering::SeqCst) == 1
}
static G_GOLDEN: AtomicBool = AtomicBool::new(false);
/// experimental (22/11/2026): só com barra_mac_propria=1
static G_PROPRIA: AtomicBool = AtomicBool::new(false);
static G_TAHOE: AtomicBool = AtomicBool::new(false);
/// semaforos_direita=1 (lights_right)
static G_DIREITA: AtomicBool = AtomicBool::new(false);
/// cantos_dwm=1: o ajudante elevado troca o raio do DWM pelo do tema (comum::cantos_dwm)
static G_CANTOS_DWM: AtomicBool = AtomicBool::new(false);
static LENDO_TEMA: AtomicBool = AtomicBool::new(false);
static TEMA_AT: AtomicU32 = AtomicU32::new(0);
/// o Chrome de teste conta como ligado: as provas continuam
pub fn barra_propria() -> bool {
    tema_tahoe();
    G_PROPRIA.load(Ordering::SeqCst) || prova_abas()
}
static G_INTEGRADA: AtomicBool = AtomicBool::new(false);
fn opcoes_barra(texto: &str) -> (bool, bool) {
    let ajustes = comum::ajustes::interpretar(texto);
    let ligada = |k: &str| ajustes.get(k).is_some_and(|v| v == "1");
    let direita = ligada("semaforos_direita");
    (direita, !direita && ligada("barra_integrada"))
}
#[test]
fn integrada_exige_opcao_explicita() {
    for texto in ["", "barra_integrada=0", "barra_integrada=10", "outra=barra_integrada=1", "barra_integrada=1\nbarra_integrada=0"] {
        assert!(!opcoes_barra(texto).1);
    }
    assert_eq!(opcoes_barra("barra_integrada=1"), (false, true));
    assert_eq!(opcoes_barra("barra_integrada=1\nsemaforos_direita=1"), (true, false));
}
fn barra_integrada(i: &Info) -> bool {
    i.aceita_integrada && !lights_right(i) && G_INTEGRADA.load(Ordering::SeqCst)
}
pub fn tema_golden() -> bool {
    tema_tahoe() && G_GOLDEN.load(Ordering::SeqCst)
}
/// %APPDATA%\Shell\ajustes.txt. Num app empacotado (o Notepad da Store, por exemplo) o APPDATA aponta para a pasta
/// privada do pacote, sem o ajustes.txt: o de verdade fica em %USERPROFILE%\AppData\Roaming\Shell. Sem este segundo
/// caminho o app lia "nenhum ajuste" e ficava sempre com os valores de fábrica (os botões presos à esquerda)
fn caminho_ajustes() -> Option<std::path::PathBuf> {
    let mut c: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(ad) = std::env::var("APPDATA") {
        c.push(std::path::Path::new(&ad).join("Shell").join("ajustes.txt"));
    }
    if let Ok(up) = std::env::var("USERPROFILE") {
        let p = std::path::Path::new(&up).join("AppData").join("Roaming").join("Shell").join("ajustes.txt");
        if !c.contains(&p) {
            c.push(p);
        }
    }
    c.into_iter().find(|p| p.exists())
}
/// espera o disco
fn ler_tema() {
    let Some(caminho) = caminho_ajustes() else { return };
    let Ok(buf) = std::fs::read(caminho) else { return };
    if buf.is_empty() {
        return; // o Shell está gravando (arquivo vazio por um instante): fica o que valia
    }
    let (direita, integrada) = opcoes_barra(&String::from_utf8_lossy(&buf));
    G_INTEGRADA.store(integrada, Ordering::SeqCst);
    let n = buf.len().min(8191);
    let s = String::from_utf8_lossy(&buf[..n]);
    G_TAHOE.store(s.contains("liquid_glass=1"), Ordering::SeqCst);
    G_GOLDEN.store(s.contains("golden_gate=1"), Ordering::SeqCst);
    G_PROPRIA.store(s.contains("barra_mac_propria=1"), Ordering::SeqCst);
    G_DIREITA.store(direita, Ordering::SeqCst);
    G_CANTOS_DWM.store(s.contains("cantos_dwm=1"), Ordering::SeqCst);
    G_APPLE.store(s.contains("vidro_apple=1") && s.contains("liquid_glass=1"), Ordering::SeqCst);
    G_PARADO.store(s.contains("reduzir_movimento=1"), Ordering::SeqCst);
    // O pool de leitura e os ganchos da DLL só compartilham a decisão para este processo.
    G_MENU_NATIVO.store(usa_menu_nativo(&String::from_utf8_lossy(&buf), &exe_name()), Ordering::SeqCst);
    // os controles do Mac dentro das janelas (controles.rs): controles_mac=0 desliga em todos, native_controls_apps
    // deixa os controles do Windows só nos programas da lista; destaque= é a cor de destaque dos Ajustes
    let (ligado, nativo, destaque) = opcoes_controles(&String::from_utf8_lossy(&buf), &exe_name());
    G_CTL_LIGADO.store(ligado, Ordering::SeqCst);
    G_CTL_NATIVO.store(nativo, Ordering::SeqCst);
    G_CTL_DESTAQUE.store(destaque, Ordering::SeqCst);
    // o tema dos botões (semaforo.h com SEMAFORO_SEM_ESPERA): lido aqui, fora da thread da janela
    semaforo::definir_externo(semaforo::ler_do_arquivo());
}
/// "Apple Liquid Glass" (experimental) and the reduced motion setting, read with the rest and never on the window's thread
static G_APPLE: AtomicBool = AtomicBool::new(false);
static G_PARADO: AtomicBool = AtomicBool::new(false);
static G_MENU_NATIVO: AtomicBool = AtomicBool::new(false);
static G_CTL_LIGADO: AtomicBool = AtomicBool::new(true);
static G_CTL_NATIVO: AtomicBool = AtomicBool::new(false);
/// COLORREF da cor de destaque escolhida, ou u32::MAX no azul/multicor (cada tema fica com o próprio azul)
static G_CTL_DESTAQUE: AtomicU32 = AtomicU32::new(u32::MAX);
/// (controles_mac ligado, este exe em native_controls_apps, destaque em COLORREF ou u32::MAX)
fn opcoes_controles(config: &str, exe: &str) -> (bool, bool, u32) {
    let ajustes = comum::ajustes::interpretar(config);
    let ligado = ajustes.get("controles_mac").map_or(true, |v| v != "0");
    let nativo = !exe.is_empty() && ajustes.get("native_controls_apps").is_some_and(|l| l.split('|').any(|n| n.trim().eq_ignore_ascii_case(exe)));
    const CORES: [(&str, u32); 8] = [("roxo", 0x953D96), ("rosa", 0xF74F9E), ("vermelho", 0xE0383E), ("laranja", 0xF7821B), ("amarelo", 0xFCB827), ("verde", 0x62BA46), ("grafite", 0x8C8C8C), ("lavanda", 0x98A8D9)];
    let d = ajustes.get("destaque").map(String::as_str).unwrap_or("azul");
    let destaque = CORES.iter().find(|(n, _)| *n == d).map_or(u32::MAX, |(_, c)| (c >> 16) & 255 | ((c >> 8) & 255) << 8 | (c & 255) << 16);
    (ligado, nativo, destaque)
}
#[test]
fn opcoes_dos_controles() {
    assert_eq!(opcoes_controles("", "notepad.exe"), (true, false, u32::MAX));
    assert_eq!(opcoes_controles("controles_mac=0", "notepad.exe").0, false);
    assert!(opcoes_controles("native_controls_apps=foo.exe|Notepad.exe", "notepad.exe").1);
    assert!(!opcoes_controles("native_controls_apps=foo.exe", "notepad.exe").1);
    assert_eq!(opcoes_controles("destaque=vermelho", "x.exe").2, 0x3E38E0);
}
/// os controles do Mac valem neste programa agora (controles_mac e native_controls_apps; relido a cada 3 s fora da
/// thread da janela)
pub fn controles_ligados() -> bool {
    let _ = tema_tahoe_f(false);
    G_CTL_LIGADO.load(Ordering::SeqCst) && !G_CTL_NATIVO.load(Ordering::SeqCst)
}
pub fn controles_destaque() -> u32 {
    G_CTL_DESTAQUE.load(Ordering::SeqCst)
}
fn usa_menu_nativo(config: &str, exe: &str) -> bool {
    let config = config.trim_start_matches('\u{feff}');
    !exe.is_empty() && config.lines().rev().find_map(|l| l.strip_prefix("native_menu_apps=")).is_some_and(|lista| {
        lista.trim_end_matches(' ').split('|').any(|nome| nome == exe)
    })
}
/// o exe deste programa está em native_menu_apps: a DLL não toca nos menus dele
pub fn menu_nativo_app() -> bool {
    let _ = tema_tahoe_f(false); // relê o ajustes.txt no ritmo de sempre
    G_MENU_NATIVO.load(Ordering::SeqCst)
}
/// tema Tahoe (liquid_glass=1 no ajustes.txt do Shell), lido no máximo a cada 3 s fora da thread da janela
pub fn tema_tahoe_f(force: bool) -> bool {
    let now = tick() | 1;
    let at = TEMA_AT.load(Ordering::SeqCst);
    if at == 0 || force {
        TEMA_AT.store(now, Ordering::SeqCst);
        ler_tema();
    } else if now.wrapping_sub(at) >= 3000 {
        TEMA_AT.store(now, Ordering::SeqCst);
        no_pool(ler_tema, &LENDO_TEMA);
    }
    G_TAHOE.load(Ordering::SeqCst)
}
pub fn tema_tahoe() -> bool {
    tema_tahoe_f(false)
}
/// Tahoe e Golden Gate: 16 pt; Sequoia: 12 pt
pub fn corner_radius(h: HWND) -> i32 {
    ((if tema_tahoe() { 16.0 } else { 12.0 }) * scale(h)).round() as i32
}
/// o raio com que o DWM arredonda a janela: 8 px do Windows, ou o do tema com o ajudante de cantos ligado
/// (cantos_dwm=1; o mesmo de comum::cantos_dwm::raio_do_tema)
pub fn dwm_corner_radius(h: HWND) -> i32 {
    tema_tahoe();
    if G_CANTOS_DWM.load(Ordering::SeqCst) {
        corner_radius(h)
    } else {
        (8.0 * scale(h)).round() as i32
    }
}
/// moldura e prévia: transparentes para cliques. A moldura confere sozinha (timer) se a janela dela ainda existe, está
/// visível e ainda a reconhece como moldura: senão some
/// o dono some da captura (o "ocultar as janelas ao gravar" do OBS, SetWindowDisplayAffinity): as janelas que o WacOS
/// põe por cima dele (faixa, moldura, sombra, prévia) herdam a mesma regra, senão ficam na gravação com a janela do
/// app escondida. A marca "MacCaptura" lembra o valor posto, para desfazer se o dono voltar a aparecer
pub fn espelha_captura(dono: HWND, w: HWND) {
    if dono.0.is_null() || w.0.is_null() {
        return;
    }
    unsafe {
        let mut af = WDA_NONE.0;
        if GetWindowDisplayAffinity(dono, &mut af).is_err() {
            return;
        }
        if af == GetPropW(w, w!("MacCaptura")).0 as isize as u32 {
            return;
        }
        if SetWindowDisplayAffinity(w, WINDOW_DISPLAY_AFFINITY(af)).is_ok() {
            let _ = SetPropW(w, w!("MacCaptura"), HANDLE(af as isize as *mut _));
        }
    }
}
pub unsafe extern "system" fn corner_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda(LRESULT(0), || {
        if m == WM_NCHITTEST {
            return LRESULT(HTTRANSPARENT as isize);
        }
        if m == WM_TIMER {
            let target = HWND(comum::util::get_wlp(h, GWLP_USERDATA) as *mut _);
            if target.0.is_null() {
                return LRESULT(0);
            }
            // sem a marca "MacJanela" a janela já voltou ao Windows: sobravam 4 arcos brancos por fora dos cantos
            if !IsWindow(target).as_bool() || GetPropW(target, w!("MacJanelaMoldura")).0 != h.0 || GetPropW(target, PROP).0.is_null() {
                let _ = DestroyWindow(h);
                return LRESULT(0);
            }
            espelha_captura(target, h);
            if !IsWindowVisible(target).as_bool() || IsIconic(target).as_bool() {
                let _ = ShowWindow(h, SW_HIDE);
            }
            return LRESULT(0);
        }
        DefWindowProcW(h, m, w_, l)
    })
}
/// o contorno da janela, de cada tema (px da tela; larguras fracionárias viram meio-tom na borda)
pub struct Borda {
    pub out_w: f32,
    pub out_a: f32,
    pub in_w: f32,
    pub in_a: f32,
    pub id: i32,
}
fn borda_para(dark: bool, sc: f32, leopard: bool, golden: bool, tahoe: bool) -> Borda {
    if leopard {
        return Borda { out_w: 1.0, out_a: if dark { 0.60 } else { 0.38 }, in_w: 0.0, in_a: 0.0, id: 3 };
    }
    if golden {
        return Borda { out_w: (0.5 * sc).clamp(0.75, 1.0), out_a: if dark { 0.95 } else { 0.20 }, in_w: if dark { sc } else { 0.0 }, in_a: if dark { 0.10 } else { 0.0 }, id: 2 };
    }
    Borda { out_w: 1.0, out_a: if dark { 0.55 } else { 0.22 }, in_w: if dark { sc.max(1.0) } else { 0.0 }, in_a: if dark { 0.16 } else { 0.0 }, id: if tahoe { 1 } else { 0 } }
}
pub fn borda_do_tema(dark: bool, sc: f32) -> Borda {
    let leo = leopard::on();
    let golden = !leo && tema_golden();
    let tahoe = !leo && !golden && tema_tahoe();
    borda_para(dark, sc, leo, golden, tahoe)
}
#[cfg(test)]
mod testes_borda {
    use super::*;

    #[test]
    fn sequoia_e_tahoe_escalam_borda_interna_escura_por_dpi() {
        let seq_1x = borda_para(true, 1.0, false, false, false);
        assert_eq!((seq_1x.out_w, seq_1x.in_w, seq_1x.in_a, seq_1x.id), (1.0, 1.0, 0.16, 0));

        let seq_light = borda_para(false, 2.0, false, false, false);
        assert_eq!((seq_light.out_w, seq_light.in_w, seq_light.in_a, seq_light.id), (1.0, 0.0, 0.0, 0));

        let seq_2x = borda_para(true, 2.0, false, false, false);
        assert_eq!((seq_2x.out_w, seq_2x.in_w, seq_2x.id), (1.0, 2.0, 0));

        let seq_25x = borda_para(true, 2.5, false, false, false);
        assert_eq!((seq_25x.out_w, seq_25x.in_w, seq_25x.id), (1.0, 2.5, 0));

        let tahoe_2x = borda_para(true, 2.0, false, false, true);
        assert_eq!((tahoe_2x.out_w, tahoe_2x.in_w, tahoe_2x.in_a, tahoe_2x.id), (1.0, 2.0, 0.16, 1));

        let seq_low_dpi = borda_para(true, 0.75, false, false, false);
        assert_eq!(seq_low_dpi.in_w, 1.0);

        let golden_2x = borda_para(true, 2.0, false, true, true);
        assert_eq!((golden_2x.out_w, golden_2x.in_w, golden_2x.id), (1.0, 2.0, 2));

        let leo_2x = borda_para(true, 2.0, true, false, false);
        assert_eq!((leo_2x.out_w, leo_2x.in_w, leo_2x.in_a, leo_2x.id), (1.0, 0.0, 0.0, 3));
    }
}
pub fn hide_corners(i: &mut Info) {
    for c in i.corner {
        if !c.0.is_null() {
            unsafe {
                let _ = ShowWindow(c, SW_HIDE);
            }
        }
    }
    if i.capas {
        i.capas = false;
        i.capas_at = 0;
    }
}
/// a moldura por cima da janela (camadas, transparente para cliques, do tamanho da parte visível + 1 px): o arco dos
/// cantos suavizado na cor da própria janela ali e o contorno do Mac (só as faixas das bordas são calculadas)
pub fn update_corners(i: &mut Info, vis: RECT) {
    let h = i.owner;
    // GTK: a moldura é quem pinta as bordas; escondida no arraste, os lados ficavam transparentes
    if i.rgn.cx == 0 || (i.moving && !(!i.custom && pinta_barra_na_faixa(h))) || !visible(h) || iconic(h) || zoomed(h) || fullscreen(h) {
        hide_corners(i);
        return;
    }
    let r = corner_radius(h);
    let (hw0, hh0) = ((vis.right - vis.left) as f32 / 2.0, (vis.bottom - vis.top) as f32 / 2.0);
    let s = sq_ext(r as f32, hw0, hh0).ceil() as i32 + 2;
    // GTK e quem desenha pela placa de vídeo: as bordas que o PaintNC pinta também não aparecem; a moldura pinta na cor
    // da barra e a tela nem é lida
    let nc_pinta = !i.custom && pinta_barra_na_faixa(h);
    // cada GetPixel da tela espera o compositor (~5 ms): a cor dos cantos é lida no máximo 4 vezes por segundo
    let agora = tick() | 1;
    let le = i.cor_canto_at == 0 || agora.wrapping_sub(i.cor_canto_at) >= 250;
    if le {
        i.cor_canto_at = agora;
    }
    unsafe {
        let screen = if le { GetDC(None) } else { HDC::default() };
        if le && !nc_pinta {
            for k in 0..2 {
                let p = POINT { x: if k == 1 { vis.right - 4 } else { vis.left + 3 }, y: vis.bottom - s - 2 };
                let at = WindowFromPoint(p);
                if !at.0.is_null() && GetAncestor(at, GA_ROOT) == h {
                    let c = GetPixel(screen, p.x, p.y).0;
                    if c != CLR_INVALID {
                        i.bottom[k] = c;
                    }
                }
            }
        }
        if nc_pinta {
            let c = cap_color(i);
            i.bottom = [c, c];
        }
        // em cima, cada canto com a cor dele quando é o app que desenha ali (barra unificada dos apps do WacOS)
        if le {
            for k in 0..2 {
                i.topc[k] = CLR_INVALID;
                if unified_bar(h) == 0 {
                    continue;
                }
                let p = POINT { x: if k == 1 { vis.right - 4 } else { vis.left + 3 }, y: vis.top + s + 2 };
                let at = WindowFromPoint(p);
                if !at.0.is_null() && GetAncestor(at, GA_ROOT) == h {
                    i.topc[k] = GetPixel(screen, p.x, p.y).0;
                }
            }
        }
        if !screen.is_invalid() {
            ReleaseDC(None, screen);
        }
        if !i.corner[0].0.is_null() && !IsWindow(i.corner[0]).as_bool() {
            i.corner[0] = HWND::default(); // a moldura se fechou sozinha (corner_proc)
            i.corner_key = [0; 10];
        }
        if i.corner[0].0.is_null() {
            let mut wc = WNDCLASSW::default();
            if GetClassInfoW(g_mod(), w!("MacJanelaCanto"), &mut wc).is_err() {
                RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(corner_proc), hInstance: g_mod(), lpszClassName: w!("MacJanelaCanto"), ..Default::default() });
            }
            let fw = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("MacJanelaCanto"), w!(""), WS_POPUP, 0, 0, 1, 1, h, None, g_mod(), None).unwrap_or_default();
            if fw.0.is_null() {
                return;
            }
            limpa_fundo_auxiliar(fw);
            comum::util::set_wlp(fw, GWLP_USERDATA, h.0 as isize);
            let _ = SetPropW(h, w!("MacJanelaMoldura"), HANDLE(fw.0));
            SetTimer(fw, 1, 500, None);
            i.corner[0] = fw;
        }
        let fw = i.corner[0];
        const M: i32 = 1; // margem para o contorno de fora
        let (ww, hh) = (vis.right - vis.left + 2 * M, vis.bottom - vis.top + 2 * M);
        if ww <= 2 * s || hh <= 2 * s || ww > 16384 || hh > 16384 {
            hide_corners(i);
            return;
        }
        // nada mudou além do lugar: só move (antes refazia a cada 1,5 s um bitmap do tamanho da janela inteira)
        let pos = POINT { x: vis.left - M, y: vis.top - M };
        let top = cap_color(i);
        let bd = borda_do_tema(i.dark, scale(h));
        let key = [ww as u32, hh as u32, r as u32, top, i.bottom[0], i.bottom[1], i.dark as u32, i.topc[0], i.topc[1], bd.id as u32];
        if key == i.corner_key && IsWindowVisible(fw).as_bool() {
            let _ = UpdateLayeredWindow(fw, None, Some(&pos), None, None, None, COLORREF(0), None, UPDATE_LAYERED_WINDOW_FLAGS(0));
            return;
        }
        i.corner_key = [0; 10]; // só vale depois de desenhar de verdade
        let mem = CreateCompatibleDC(None);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: ww, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            return;
        }; // começa zerado (transparente)
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (ww * hh) as usize);
        let (outer_a, inner_a, out_w, in_w) = (bd.out_a, bd.in_a, bd.out_w, bd.in_w);
        let (hw, hh2) = ((vis.right - vis.left) as f32 / 2.0, (vis.bottom - vis.top) as f32 / 2.0);
        let (cxm, cym) = (M as f32 + hw, M as f32 + hh2);
        let perfil = perfil_para(r as f32, hw, hh2);
        let cov = |d: f32| (0.5 - d).clamp(0.0, 1.0); // fração do pixel com distância <= 0
        let mut cl = RECT::default(); // área do app (fora dela, abaixo da barra, é borda: pintada quando nc_pinta)
        if nc_pinta {
            let _ = GetClientRect(h, &mut cl);
            let mut pts = [POINT { x: cl.left, y: cl.top }, POINT { x: cl.right, y: cl.bottom }];
            MapWindowPoints(h, None, &mut pts);
            cl = RECT { left: pts[0].x - (vis.left - M), top: pts[0].y - (vis.top - M), right: pts[1].x - (vis.left - M), bottom: pts[1].y - (vis.top - M) };
        }
        let (topc, bottomc) = (i.topc, i.bottom);
        let mut pixel = |x: i32, y: i32| {
            let (d, qx, qy) = sq_sdf(x as f32 + 0.5 - cxm, y as f32 + 0.5 - cym, hw, hh2, perfil.as_ref()); // < 0 dentro
            let (mut rr_, mut gg, mut bb, mut aa) = (0f32, 0f32, 0f32, 0f32); // pré-multiplicado
            let mut over = |cr: f32, cg: f32, cb: f32, a: f32| {
                rr_ = cr * a + rr_ * (1.0 - a);
                gg = cg * a + gg * (1.0 - a);
                bb = cb * a + bb * (1.0 - a);
                aa = a + aa * (1.0 - a);
            };
            if nc_pinta && d < 0.5 && y >= cl.top && (x < cl.left || x >= cl.right || y >= cl.bottom) {
                over(get_r(top) as f32 / 255.0, get_g(top) as f32 / 255.0, get_b(top) as f32 / 255.0, cov(d));
            }
            // arco suavizado: só nos cantos, na faixa junto ao arco (o recorte corta um pouco por dentro)
            if qx > 0.0 && qy > 0.0 && d > -2.5 {
                let lado = (x >= ww / 2) as usize;
                let mut c = if y < hh / 2 { if topc[lado] != CLR_INVALID { topc[lado] } else { top } } else { bottomc[lado] };
                if c == CLR_INVALID {
                    c = top;
                }
                over(get_r(c) as f32 / 255.0, get_g(c) as f32 / 255.0, get_b(c) as f32 / 255.0, cov(d));
            }
            if inner_a > 0.0 {
                over(1.0, 1.0, 1.0, inner_a * (cov(d) - cov(d + in_w))); // brilho: por dentro da borda
            }
            over(0.0, 0.0, 0.0, outer_a * (cov(d - out_w) - cov(d))); // contorno: por fora
            if aa <= 0.0 {
                return;
            }
            px[(y * ww + x) as usize] = ((aa * 255.0).round() as u32) << 24 | ((rr_ * 255.0).round() as u32) << 16 | ((gg * 255.0).round() as u32) << 8 | (bb * 255.0).round() as u32;
        };
        let mut band = s + M + 1;
        if nc_pinta {
            band = band.max(cl.left.max(ww - cl.right).max(hh - cl.bottom) + 1);
        }
        for y in 0..hh {
            if y < band || y >= hh - band {
                for x in 0..ww {
                    pixel(x, y);
                }
            } else {
                for x in 0..band.min(ww) {
                    pixel(x, y);
                }
                for x in (ww - band).max(0)..ww {
                    pixel(x, y);
                }
            }
        }
        let old = SelectObject(mem, bmp);
        let (zero, size) = (POINT { x: 0, y: 0 }, SIZE { cx: ww, cy: hh });
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        if UpdateLayeredWindow(fw, None, Some(&pos), Some(&size), mem, Some(&zero), COLORREF(0), Some(&bf), ULW_ALPHA).is_ok() {
            i.corner_key = key;
        }
        let _ = GdiFlush();
        i.foto_moldura = px.to_vec();
        i.foto_moldura_sz = size;
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        if !IsWindowVisible(fw).as_bool() {
            let _ = ShowWindow(fw, SW_SHOWNOACTIVATE);
            keep_above(i); // nasce no topo da tela: desce para junto da janela
        }
    }
}
/// janela de abrir/salvar que o Shell está trocando pelo Finder (marcada por ele): nada nosso aparece em volta dela
pub fn taken_by_shell(h: HWND) -> bool {
    !unsafe { GetPropW(h, w!("ShellDialogoPorFora")) }.0.is_null()
}
/// sombra na parte visível (com o recorte, sem a borda invisível); os cantos suaves vão junto. Apps de barra própria:
/// o canto é o do DWM, sem nada por cima (as capas saíram em 22/11/2026)
pub fn update_shadow(i: &mut Info) {
    espelha_captura(i.owner, i.shadow.wnd);
    if i.transit {
        return; // ampliando: nada em volta da janela escondida
    }
    unsafe {
        if !GetPropW(i.owner, w!("MacJanelaPintando")).0.is_null() {
            return; // aparecendo: a sombra espera a janela pintar
        }
    }
    if taken_by_shell(i.owner) {
        if !i.shadow.wnd.0.is_null() {
            unsafe {
                let _ = ShowWindow(i.shadow.wnd, SW_HIDE);
            }
        }
        hide_corners(i);
        return;
    }
    i.shadow.tahoe = tema_tahoe();
    i.shadow.dark = dark(); // Tahoe: sombra medida no macOS 26
    if i.custom {
        let f = frame_rect(i.owner);
        i.shadow.update(i.active, Some(f)); // rente à parte visível
        hide_corners(i);
        return;
    }
    if i.rgn.cx == 0 {
        // WinUI com a filha dos botões: sem recorte (cantos do DWM), a sombra segue a parte visível como nas de
        // barra própria; o retângulo estendido inclui a borda invisível e a sombra saía 8 px deslocada
        if winui_caption_child(i.owner) {
            i.shadow.update(i.active, Some(frame_rect(i.owner)));
        } else {
            i.shadow.update(i.active, None);
        }
        hide_corners(i);
        return;
    }
    let (l, t, rr_, b) = insets(i);
    let wr = win_rect(i.owner);
    let mut vis = RECT { left: wr.left + l, top: wr.top + t, right: wr.right - rr_, bottom: wr.bottom - b };
    // sombra e cantos seguem o recorte exato (as bordas medidas podem não bater em diálogos)
    let mut bx = RECT::default();
    if unsafe { GetWindowRgnBox(i.owner, &mut bx) } != GDI_REGION_TYPE(0) {
        vis = RECT { left: wr.left + bx.left, top: wr.top + bx.top, right: wr.left + bx.right, bottom: wr.top + bx.bottom };
    }
    i.shadow.update(i.active, Some(vis));
    update_corners(i, vis);
}

/// diagnóstico: conta ao Shell (shell.log, linhas "barra:") uma mudança da barra nesta janela. Só em mudanças de estado
/// (pegar, soltar, recusar, lado, animação presa), por WM_COPYDATA com 50 ms de limite: nada de disco aqui
pub fn conta(h: HWND, t: &str) {
    let Some(sh) = find_window("ShellMensagens") else { return };
    let s = format!("{} {:x} [{}] {}", exe_name(), h.0 as usize, class_name(h), t);
    let w: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let cd = COPYDATASTRUCT { dwData: 0x474F_4C4A, cbData: (w.len() * 2) as u32, lpData: w.as_ptr() as *mut _ }; // 'JLOG'
    unsafe {
        let _ = SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 50, None);
    }
}
/// medindo os botões do app: o owner_proc devolve o hit-test real dele
pub static MEDINDO_BOTOES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// barra própria: até onde vão os botões do Windows que o app desenha (o Fechar no canto direito), pelo hit-test dele
pub fn medir_botoes(i: &mut Info) {
    if !i.custom || zoomed(i.owner) && fullscreen(i.owner) {
        return;
    }
    let f = frame_rect(i.owner);
    let sc = scale(i.owner);
    let x = f.right - (12.0 * sc) as i32;
    let max = (64.0 * sc) as i32;
    let mut fim = 0;
    let mut y = 0;
    // o hit-test do próprio app: com a faixa à mostra, o owner_proc troca os botões por "barra de título" e a medida
    // voltava 0 (a faixa encolhia de novo e a última linha do Fechar do Chrome aparecia vermelha)
    MEDINDO_BOTOES.store(true, std::sync::atomic::Ordering::SeqCst);
    while y < max {
        let l = LPARAM(((x as u16 as u32) | (((f.top + y) as u16 as u32) << 16)) as i32 as isize);
        let ht = unsafe { SendMessageW(i.owner, WM_NCHITTEST, WPARAM(0), l) }.0 as u32;
        if ht == HTCLOSE {
            fim = y + 1;
        } else if fim > 0 {
            break;
        }
        y += 1;
    }
    MEDINDO_BOTOES.store(false, std::sync::atomic::Ordering::SeqCst);
    let sem_dir = fim == 0 && exe_name() == "zen.exe";
    if fim != i.botoes_h || sem_dir != i.sem_botoes_dir {
        i.botoes_h = fim;
        i.sem_botoes_dir = sem_dir;
        if sem_dir {
            i.patch_r = 0.0;
            i.bar_glyph = 0;
            i.chunk_w = 0;
            i.img_grupo.clear();
            // o teste do Compact Mode (80 ms) só na janela principal do Zen: o diálogo de Ajustes não tem barra lateral
            if !i.overlay.0.is_null() && class_name(i.owner) == "MozillaWindowClass" {
                unsafe {
                    SetTimer(i.overlay, 13, 80, None); // 13: o 12 é o do menu do ˅ do Chromium
                }
            }
        } else if !i.overlay.0.is_null() {
            unsafe {
                let _ = KillTimer(i.overlay, 13);
            }
            i.oculto_compact = false;
        }
        place_overlay(i);
    }
}
/// Zen Browser (Compact Mode): testa se a barra lateral (região arrastável HTCAPTION) está visível sob os semáforos.
/// Quando recolhida no Compact Mode, o ponto cai na página web (HTCLIENT) e escondemos os semáforos; ao passar o mouse
/// na borda esquerda e a barra reaparecer, os semáforos voltam junto com ela.
pub fn zen_compact_check(i: &mut Info) {
    if !i.custom || !i.sem_botoes_dir || i.hover_lights || i.press >= 0 || class_name(i.owner) != "MozillaWindowClass" {
        return;
    }
    // semaforos_direita=1: os semáforos saíram do canto da barra lateral, nada a esconder quando ela recolhe
    if lights_right(i) {
        if i.oculto_compact {
            i.oculto_compact = false;
            place_overlay(i);
        }
        return;
    }
    if !visible(i.owner) || iconic(i.owner) || fullscreen(i.owner) {
        return;
    }
    let f = frame_rect(i.owner);
    let sc = scale(i.owner);
    let x = f.left + (36.0 * sc) as i32;
    let ht = |dy: f32| -> u32 {
        let y = f.top + (dy * sc) as i32;
        let l = LPARAM(((x as u16 as u32) | ((y as u16 as u32) << 16)) as i32 as isize);
        unsafe { SendMessageW(i.owner, WM_NCHITTEST, WPARAM(0), l) }.0 as u32
    };
    let oculto = ht(18.0) != HTCAPTION && ht(26.0) != HTCAPTION;
    if oculto != i.oculto_compact {
        i.oculto_compact = oculto;
        place_overlay(i);
    }
}

#[cfg(test)]
mod testes_menu_local {
    use super::*;

    unsafe extern "system" fn janela(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if m == WM_MEASUREITEM && wp.0 == 0 {
            let item = &mut *(lp.0 as *mut MEASUREITEMSTRUCT);
            item.itemWidth = 80;
            item.itemHeight = 24;
            return LRESULT(1);
        }
        if m == WM_NCPAINT {
            return LRESULT(42); // identifica a pintura que chegou ao programa
        }
        DefWindowProcW(h, m, wp, lp)
    }

    // Exercita a mesma mensagem da moldura na janela de teste oculta.
    unsafe fn pintura_chega_ao_programa(h: HWND) -> bool {
        let mut info = Info::new(h);
        info.rgn.cx = 1;
        info.cap = 0;
        let p = &mut info as *mut Info;
        SetPropW(h, prop_info(), HANDLE(p.cast())).unwrap();
        assert!(SetWindowSubclass(h, Some(owner_proc), SUBCLASS_ID, p as usize).as_bool());
        let r = SendMessageW(h, WM_NCPAINT, WPARAM(1), LPARAM(0));
        assert!(RemoveWindowSubclass(h, Some(owner_proc), SUBCLASS_ID).as_bool());
        RemovePropW(h, prop_info()).unwrap();
        r == LRESULT(42)
    }

    #[test]
    fn menu_sem_titulos_fica_na_janela() {
        unsafe {
            let menu = CreateMenu().unwrap();
            assert!(!menu_com_texto(menu));
            AppendMenuW(menu, MF_SEPARATOR, 0, None).unwrap();
            assert!(!menu_com_texto(menu));
            AppendMenuW(menu, MF_STRING, 1, w!("Arquivo")).unwrap();
            assert!(menu_com_texto(menu));
            DestroyMenu(menu).unwrap();
        }
    }

    #[test]
    fn titulo_respeita_menu_owner_draw_e_volta_ao_normal_sem_menu() {
        unsafe {
            let classe = w!("WacOSTesteMenuLocal");
            let inst = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            assert_ne!(RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(janela), hInstance: inst, lpszClassName: classe, ..Default::default() }), 0);
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), classe, w!(""), WS_OVERLAPPEDWINDOW, 20, 30, 1200, 500, None, None, inst, None).unwrap();
            let sem_menu = caption_rect(h).bottom;
            assert_eq!(sem_menu, client_origin(h).y);
            let menu = CreateMenu().unwrap();
            for id in 1..=10 {
                AppendMenuW(menu, MF_OWNERDRAW, id, None).unwrap();
            }
            assert!(!menu_com_texto(menu));
            SetMenu(h, menu).unwrap();
            for largura in [1200, 400, 1200] {
                SetWindowPos(h, None, 0, 0, largura, 500, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED).unwrap();
                let mut primeiro = RECT::default();
                let mut ultimo = RECT::default();
                GetMenuItemRect(h, menu, 0, &mut primeiro).unwrap();
                GetMenuItemRect(h, menu, 9, &mut ultimo).unwrap();
                assert_eq!(ultimo.top > primeiro.top, largura == 400);
                assert_eq!(caption_rect(h).bottom, primeiro.top);
                assert!(primeiro.top < client_origin(h).y);
                assert!(pintura_chega_ao_programa(h));
            }
            SetMenu(h, None).unwrap();
            assert_eq!(caption_rect(h).bottom, sem_menu);
            assert!(!pintura_chega_ao_programa(h));
            DestroyMenu(menu).unwrap();
            DestroyWindow(h).unwrap();
            UnregisterClassW(classe, inst).unwrap();
        }
    }

    #[test]
    fn mode_ignora_overlay_noactivate_e_transparent() {
        unsafe {
            let classe = w!("WacOSTesteOverlayMode");
            let inst = HINSTANCE(GetModuleHandleW(None).unwrap().0);
            assert_ne!(RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(janela), hInstance: inst, lpszClassName: classe, ..Default::default() }), 0);
            let normal = CreateWindowExW(WINDOW_EX_STYLE(0), classe, w!(""), WS_CAPTION | WS_SYSMENU, 0, 0, 480, 440, None, None, inst, None).unwrap();
            let noact = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_LAYERED, classe, w!(""), WS_CAPTION, 0, 0, 480, 440, None, None, inst, None).unwrap();
            let transp = CreateWindowExW(WS_EX_TRANSPARENT | WS_EX_LAYERED, classe, w!(""), WS_CAPTION, 0, 0, 480, 440, None, None, inst, None).unwrap();
            let eagle_like = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_WINDOWEDGE, classe, w!(""), WS_CAPTION | WS_CLIPSIBLINGS | WS_CLIPCHILDREN, 0, 0, 483, 442, None, None, inst, None).unwrap();
            assert_eq!(mode(normal, true), 1);
            assert_eq!(mode(noact, true), 0);
            assert_eq!(mode(transp, true), 0);
            assert_eq!(mode(eagle_like, true), 0);
            DestroyWindow(eagle_like).unwrap();
            DestroyWindow(transp).unwrap();
            DestroyWindow(noact).unwrap();
            DestroyWindow(normal).unwrap();
            UnregisterClassW(classe, inst).unwrap();
        }
    }

    #[test]
    fn bar_content_h_reserva_separador_de_1px() {
        // 150% scaling: bar_h = 42 px (28 pt), botoes_h = 44 px (29.33 pt) -> conteúdo fica em 41 px (27.33 pt)
        let ch = bar_content_h_pt(true, 42, 1.5, 44.0 / 1.5);
        assert!((ch * 1.5 - 41.0).abs() < 0.01);
        // 100% scaling: bar_h = 32 px, hh = 32 pt -> 31 px
        assert!((bar_content_h_pt(true, 32, 1.0, 32.0) - 31.0).abs() < 0.01);
        // não passa de hh quando a janela já é mais baixa
        assert!((bar_content_h_pt(true, 48, 1.5, 28.0) - 28.0).abs() < 0.01);
        // barras nativas (não custom) e bar_h <= 1 ficam inalteradas
        assert!((bar_content_h_pt(false, 42, 1.5, 44.0 / 1.5) - 44.0 / 1.5).abs() < 0.01);
        assert!((bar_content_h_pt(true, 0, 1.5, 32.0) - 32.0).abs() < 0.01);
    }
}
