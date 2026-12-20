//! Papel de parede dinâmico próprio (no espírito do Wallpaper Engine e do Lively), sem programa de fora.
//!
//! Como fica na tela: uma janela por monitor (classe WacOSPapelVivo) logo ABAIXO da mesa (SequoiaMesa). Enquanto ela
//! mostra o papel animado, a mesa entra no modo transparente que já existia para o Lively (set_live: só os ícones, em
//! camadas) e o vidro real captura as duas (a mesa e, atrás dela, esta janela, backdrop_rg.rs), então o Dock, a barra
//! de menus e os painéis refratam o papel que se mexe, no ritmo de "papel animado" do vidro (mesa::papel_animado()).
//!
//! Dois processos:
//! - o Shell (este arquivo): lê o Ajustes, decide a cada 0,5 s se o papel toca, pausa ou dorme, e mostra o quadro
//!   parado. Nada de vídeo, WebView2 ou decodificador fica no processo do Shell.
//! - o motor (`WacOSShell.exe --papel-motor`, papel_din_motor.rs): as janelas, o Media Engine, o Direct2D e o WebView2.
//!   Dormir = o processo sai e o Windows recebe a memória toda de volta (dentro do Shell ~170 MB ficavam presos depois
//!   do 1º vídeo: o heap e os pools do Media Foundation não devolvem). Um codec que quebre não derruba o Shell.
//!   Fala com o Shell por WM_COPYDATA para a janela de controle da mesa (SequoiaMesaControle); o Shell manda o estado
//!   por mensagens para a janela de mensagens dele (WacOSPapelMotor).
//!
//! Quadro parado: meio segundo depois do começo, o motor grava o quadro num PNG em %APPDATA%\Shell\papel-dinamico e a
//! mesa usa esse PNG como papel de parede (mesa::read_wall). Ele aparece quando o motor dorme e é o que o Mission
//! Control, a troca de mesas, a revelação circular e o fundo do vidro (papel_atual) mostram. HEIC dinâmico do macOS e
//! imagens paradas são só quadro parado (o HEIC escolhe a imagem pela hora, pelo Sol ou pelo tema e troca sozinho).
//!
//! Quando para (o PC do usuário já roda com muita memória ocupada):
//! - Pausado: um app cobre os monitores (sobra menos de 15% à vista), um jogo do Modo Jogo na frente ou a tela apagada:
//!   o vídeo para no quadro em que estava e nada é desenhado (0 ms de CPU, medido).
//! - Dormindo: pausado há 20 s, a economia de energia (leve::economia) ou "Pausar" no Ajustes: o motor sai; a mesa
//!   mostra o quadro parado. Ao acordar o vídeo volta de onde estava.
//! Desligado (o padrão, papel_dinamico vazio): nenhum temporizador, nenhum processo.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::papel_din_formatos::{self as fmt, Tipo};
use crate::papel_din_motor::{self as motor, Estado, Motor};
use crate::{log, shell};

pub const CLASSE: &str = "WacOSPapelVivo";
const CLASSE_MOTOR: &str = "WacOSPapelMotor";
const CLASSE_CTL: &str = "SequoiaMesaControle";
/// Shell -> motor (PostMessage): wParam = 0 tocar, 1 pausar, 2 dormir (o motor sai)
const WM_PD_ESTADO: u32 = WM_APP + 4;
/// Shell -> motor: a mesa mexeu (as janelas voltam para baixo dela)
const WM_PD_MESA: u32 = WM_APP + 3;
/// Shell -> motor (WM_COPYDATA): o som mudou ("1"/"0")
const K_SOM: usize = 1;
/// motor -> Shell (WM_COPYDATA, dwData = tipo | geração << 8)
pub const K_MOSTRANDO: usize = 1;
pub const K_PARADO: usize = 2;
pub const K_JANELAS: usize = 3;
pub const K_POS: usize = 4;
pub const K_FALHOU: usize = 5;
/// pausado há tanto tempo: o motor sai (a mesa mostra o quadro parado)
const DORMIR_DEPOIS: Duration = Duration::from_secs(20);
/// à vista menos que isto de cada monitor: a mesa está coberta
const COBERTA_FRACAO: f64 = 0.15;

pub static MOSTRANDO: AtomicBool = AtomicBool::new(false);
static PARADO: Mutex<String> = Mutex::new(String::new());
/// teste (--teste-papel): um "monitor" fora da tela e as janelas do próprio processo contam na cobertura
pub static TESTE: Mutex<Option<RECT>> = Mutex::new(None);
/// teste: os quadros parados vão para a pasta do relatório (nunca para o AppData de quem roda)
static PASTA: Mutex<String> = Mutex::new(String::new());
/// no motor: o pid do Shell e a geração (o Shell ignora avisos de um motor antigo)
static SHELL_PID: AtomicU32 = AtomicU32::new(0);
static GERACAO: AtomicU32 = AtomicU32::new(0);
static NO_MOTOR: AtomicBool = AtomicBool::new(false);

/// o papel animado está na tela (a mesa fica transparente por cima dele)
pub fn mostrando() -> bool {
    MOSTRANDO.load(Ordering::Relaxed)
}
/// o quadro parado que a mesa usa como papel de parede enquanto há um papel dinâmico escolhido
pub fn parado() -> Option<String> {
    let p = PARADO.lock().unwrap().clone();
    (!p.is_empty() && std::path::Path::new(&p).exists()).then_some(p)
}
pub fn e_classe(c: &str) -> bool {
    c == CLASSE
}
pub fn shell_pid() -> u32 {
    match SHELL_PID.load(Ordering::Relaxed) {
        0 => unsafe { GetCurrentProcessId() },
        p => p,
    }
}
pub fn pasta_dados() -> String {
    let t = PASTA.lock().unwrap().clone();
    let p = if t.is_empty() { comum::data_path("papel-dinamico").to_string_lossy().into_owned() } else { t };
    let _ = std::fs::create_dir_all(&p);
    p
}
fn hash(t: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in t.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
/// a identidade do arquivo escolhido (caminho + data): o nome dos quadros parados dele
pub fn id_fonte(caminho: &str) -> String {
    let m = std::fs::metadata(caminho).and_then(|m| m.modified()).map(|t| format!("{t:?}")).unwrap_or_default();
    format!("{:016x}", hash(&format!("{}|{m}", caminho.to_lowercase())))
}
/// apaga os quadros parados de outros papéis (sobra só o do atual)
fn limpar_parados(manter: &str) {
    if let Ok(rd) = std::fs::read_dir(pasta_dados()) {
        for e in rd.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.ends_with(".png") && !n.contains(manter) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

// ------------------------------------------------------------------ motor -> Shell
fn ctl_do_shell() -> HWND {
    let pid = shell_pid();
    let nome = wz(CLASSE_CTL);
    let mut h = HWND::default();
    unsafe {
        loop {
            h = FindWindowExW(HWND_MESSAGE, h, pc(&nome), PCWSTR::null()).unwrap_or_default();
            if h.0.is_null() {
                return h;
            }
            let mut p = 0;
            GetWindowThreadProcessId(h, Some(&mut p));
            if p == pid {
                return h;
            }
        }
    }
}
/// (no motor) avisa o Shell. `esperar`: só volta depois que o Shell tratou (a mesa já opaca, por exemplo)
pub fn avisar(tipo: usize, texto: &str, esperar: bool) {
    if !NO_MOTOR.load(Ordering::Relaxed) {
        return;
    }
    let h = ctl_do_shell();
    if h.0.is_null() {
        return;
    }
    let w: Vec<u16> = texto.encode_utf16().collect();
    let cd = COPYDATASTRUCT { dwData: tipo | (GERACAO.load(Ordering::Relaxed) as usize) << 8, cbData: (w.len() * 2) as u32, lpData: w.as_ptr() as *mut _ };
    unsafe {
        let _ = SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG | SMTO_NORMAL, if esperar { 800 } else { 300 }, None);
    }
}
pub fn avisar_janelas(v: Vec<isize>) {
    avisar(K_JANELAS, &v.iter().map(|h| h.to_string()).collect::<Vec<_>>().join(","), false);
}
/// troca o quadro parado (no motor: avisa o Shell; no Shell: a mesa relê o papel de parede)
pub fn definir_parado(p: &str) {
    let mudou = {
        let mut g = PARADO.lock().unwrap();
        let m = *g != p;
        *g = p.to_string();
        m
    };
    if NO_MOTOR.load(Ordering::Relaxed) {
        avisar(K_PARADO, p, false);
    } else if mudou {
        log!("papel dinâmico: quadro parado da mesa = {}", if p.is_empty() { "(nenhum: volta o papel de parede do Windows)" } else { p });
        crate::mesa::papel_din_mudou(false);
    }
}
/// o papel animado entrou ou saiu da tela. Ao sair, só volta depois que a mesa ficou opaca (senão as janelas do motor
/// somem antes e pisca o que está atrás)
pub fn mostrar(on: bool) {
    if MOSTRANDO.swap(on, Ordering::Relaxed) != on {
        if NO_MOTOR.load(Ordering::Relaxed) {
            avisar(K_MOSTRANDO, if on { "1" } else { "0" }, true);
        } else {
            log!("papel dinâmico: {}", if on { "na tela (a mesa fica transparente por cima)" } else { "fora da tela (a mesa mostra o quadro parado)" });
            crate::mesa::papel_din_mudou(!on);
        }
    }
}
/// (Shell, thread da interface, WM_COPYDATA da janela de controle da mesa) um aviso do motor
pub fn recebido(dw: usize, texto: &str) -> bool {
    let (tipo, geracao) = (dw & 0xFF, (dw >> 8) as u32);
    if geracao != GERACAO.load(Ordering::Relaxed) {
        return true; // de um motor antigo (o papel já foi trocado)
    }
    match tipo {
        K_MOSTRANDO => {
            let on = texto == "1";
            if MOSTRANDO.swap(on, Ordering::Relaxed) != on {
                log!("papel dinâmico: {}", if on { "na tela (a mesa fica transparente por cima)" } else { "fora da tela (a mesa mostra o quadro parado)" });
                crate::mesa::papel_din_aplicar_agora();
            }
        }
        K_PARADO => {
            if !texto.is_empty() {
                definir_parado(texto);
            }
        }
        K_JANELAS => crate::mesa::papel_din_janelas(texto.split(',').filter_map(|x| x.trim().parse().ok()).collect()),
        K_POS => {
            if let Ok(p) = texto.parse::<f64>() {
                ctrl().pos = p;
            }
        }
        K_FALHOU => {
            log!("papel dinâmico: o motor desistiu: {texto}");
            ctrl().falhou = true;
        }
        _ => return false,
    }
    true
}

// ------------------------------------------------------------------ o que o motor recebe
#[derive(Clone, Debug, Default)]
pub struct MotorCfg {
    pub caminho: String,
    pub som: bool,
    pub pos: f64,
    pub shell: u32,
    pub geracao: u32,
    pub teste: Option<RECT>,
    pub pasta: String,
}
fn hex(t: &str) -> String {
    t.bytes().map(|b| format!("{b:02x}")).collect()
}
fn de_hex(t: &str) -> String {
    let b: Vec<u8> = (0..t.len() / 2).filter_map(|i| u8::from_str_radix(t.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    String::from_utf8_lossy(&b).into_owned()
}
impl MotorCfg {
    fn texto(&self) -> String {
        let t = self.teste.map(|r| format!("{},{},{},{}", r.left, r.top, r.right, r.bottom)).unwrap_or_default();
        format!("caminho={}\nsom={}\npos={}\nshell={}\ngeracao={}\nteste={t}\npasta={}\n", self.caminho, self.som as u8, self.pos, self.shell, self.geracao, self.pasta)
    }
    fn ler(t: &str) -> MotorCfg {
        let mut c = MotorCfg::default();
        for l in t.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            match k {
                "caminho" => c.caminho = v.to_string(),
                "som" => c.som = v == "1",
                "pos" => c.pos = v.parse().unwrap_or(0.0),
                "shell" => c.shell = v.parse().unwrap_or(0),
                "geracao" => c.geracao = v.parse().unwrap_or(0),
                "teste" => {
                    let n: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                    if n.len() == 4 {
                        c.teste = Some(RECT { left: n[0], top: n[1], right: n[2], bottom: n[3] });
                    }
                }
                "pasta" => c.pasta = v.to_string(),
                _ => {}
            }
        }
        c
    }
}

// ------------------------------------------------------------------ o processo do motor
/// os pedidos do Shell que a janela de mensagens do motor recebeu
static PEDIDO_ESTADO: AtomicU32 = AtomicU32::new(u32::MAX);
static PEDIDO_MESA: AtomicBool = AtomicBool::new(false);
static PEDIDO_SOM: AtomicU32 = AtomicU32::new(u32::MAX);
unsafe extern "system" fn motor_msg_proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_PD_ESTADO => {
            PEDIDO_ESTADO.store(wp.0 as u32, Ordering::Relaxed);
            LRESULT(0)
        }
        WM_PD_MESA => {
            PEDIDO_MESA.store(true, Ordering::Relaxed);
            LRESULT(0)
        }
        WM_COPYDATA => {
            let cd = &*(l.0 as *const COPYDATASTRUCT);
            if cd.dwData == K_SOM && !cd.lpData.is_null() {
                let t = String::from_utf16_lossy(std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2));
                PEDIDO_SOM.store((t == "1") as u32, Ordering::Relaxed);
            }
            LRESULT(1)
        }
        _ => DefWindowProcW(h, m, wp, l),
    }
}
/// WacOSShell.exe --papel-motor --cfg=<hex>: toca até o Shell mandar dormir ou o Shell sumir. 0 = dormiu, 2 = desistiu
pub fn motor_processo(args: &[String]) -> i32 {
    let Some(cfg) = args.iter().find_map(|a| a.strip_prefix("--cfg=")).map(|h| MotorCfg::ler(&de_hex(h))) else { return 1 };
    unsafe {
        use comum::windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // o laço que entrega os quadros na hora certa: na classe "Playback" do agendador multimídia (MMCSS), como os
        // tocadores de vídeo; sem ela, acima do normal. Com o PC ocupado a thread acordava atrasada e o vídeo engasgava
        let mut tarefa = 0u32;
        if AvSetMmThreadCharacteristicsW(w!("Playback"), &mut tarefa).is_err() {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
        }
    }
    NO_MOTOR.store(true, Ordering::Relaxed);
    SHELL_PID.store(cfg.shell, Ordering::Relaxed);
    GERACAO.store(cfg.geracao, Ordering::Relaxed);
    *TESTE.lock().unwrap() = cfg.teste;
    *PASTA.lock().unwrap() = cfg.pasta.clone();
    let log_dir = if cfg.pasta.is_empty() { shell::dir() } else { cfg.pasta.clone() };
    shell::log_anexar(&format!("{log_dir}\\papel-dinamico.log"));
    log!("papel dinâmico (motor): começou (Shell {}, geração {})", cfg.shell, cfg.geracao);
    motor::registrar_classe();
    let msg_wnd = unsafe {
        let hi = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        let nome = wz(CLASSE_MOTOR);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(motor_msg_proc), hInstance: hi, lpszClassName: pc(&nome), ..Default::default() });
        CreateWindowExW(WINDOW_EX_STYLE(0), pc(&nome), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hi, None).unwrap_or_default()
    };
    // o Shell sumiu (fechou, caiu): o motor sai junto
    let shell_h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, cfg.shell).unwrap_or_default() };
    let timer = unsafe { CreateWaitableTimerExW(None, PCWSTR::null(), CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0).unwrap_or_default() };
    let mut m = Motor::new(cfg);
    m.comandar(Estado::Tocando);
    let mut codigo = 0;
    loop {
        if m.falhou {
            avisar(K_FALHOU, "o arquivo não toca (formato, codec ou WebView2)", false);
            codigo = 2;
            break;
        }
        let espera = m.espera_ms();
        unsafe {
            let mut hs: Vec<HANDLE> = Vec::new();
            if !shell_h.is_invalid() {
                hs.push(shell_h);
            }
            let tempo = if !timer.is_invalid() {
                let due = -(espera as i64 * 10_000);
                let _ = SetWaitableTimer(timer, &due, 0, None, None, false);
                hs.push(timer);
                INFINITE
            } else {
                espera
            };
            let r = MsgWaitForMultipleObjectsEx(Some(&hs), tempo, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            if !shell_h.is_invalid() && r.0 == 0 {
                log!("papel dinâmico (motor): o Shell saiu; saindo");
                break;
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let s = PEDIDO_SOM.swap(u32::MAX, Ordering::Relaxed);
        if s != u32::MAX {
            m.mudar_som(s == 1);
        }
        if PEDIDO_MESA.swap(false, Ordering::Relaxed) {
            m.reposicionar();
        }
        match PEDIDO_ESTADO.swap(u32::MAX, Ordering::Relaxed) {
            0 => m.comandar(Estado::Tocando),
            1 => m.comandar(Estado::Pausado),
            2 => break,
            _ => {}
        }
        m.passo();
    }
    m.dormir();
    drop(m);
    unsafe {
        let _ = DestroyWindow(msg_wnd);
        if !shell_h.is_invalid() {
            let _ = CloseHandle(shell_h);
        }
        if !timer.is_invalid() {
            let _ = CloseHandle(timer);
        }
    }
    log!("papel dinâmico (motor): saiu ({codigo})");
    shell::log_descarrega();
    codigo
}
/// WacOSShell.exe --papel-heic --cfg=<hex>: grava uma imagem do HEIC (reduzida para a tela) e sai. À parte porque o
/// HEIF de 6016x6016 do macOS ocupa ~150 MB decodificado: no processo do Shell o heap ficaria com eles
pub fn heic_processo(args: &[String]) -> i32 {
    let Some(t) = args.iter().find_map(|a| a.strip_prefix("--cfg=")).map(de_hex) else { return 1 };
    let v: Vec<&str> = t.split('\n').collect();
    if v.len() < 5 {
        return 1;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let (arq, i, w, h, saida) = (v[0], v[1].parse().unwrap_or(0), v[2].parse().unwrap_or(1920), v[3].parse().unwrap_or(1080), v[4]);
    match fmt::imagem_cobrindo(arq, i, w, h) {
        Some((iw, ih, px)) if fmt::salvar_png(saida, iw, ih, &px) => 0,
        _ => 2,
    }
}

// ------------------------------------------------------------------ o controle (Shell, thread da interface)
#[derive(Clone, PartialEq, Debug, Default)]
struct Config {
    caminho: String,
    som: bool,
    pausar_cobertura: bool,
    pausar_economia: bool,
    pausado: bool,
    escuro: bool,
    lat: f64,
    lon: f64,
}
struct Ctrl {
    cfg: Option<Config>,
    fonte: Option<fmt::Fonte>,
    id: String,
    falhou: bool,
    filho: Option<std::process::Child>,
    motor_wnd: HWND,
    enviado: Estado,
    pausado_desde: Option<Instant>,
    pos: f64,
    timer: usize,
    timer_ms: u32,
    heic_at: Option<Instant>,
    heic_i: Option<usize>,
    heic_gerando: bool,
    ultimo_desejado: Option<Estado>,
    /// o motor caiu (código que não é 0 nem 2): na 3ª vez seguida desiste até trocar de papel
    quedas: u32,
}
static CTRL: Global<Option<Ctrl>> = Global::new(None);
static HEIC_META: Mutex<Option<(u32, fmt::Heic)>> = Mutex::new(None);
/// uma imagem do HEIC está sendo gravada (num processo à parte): nada de abrir outro
static HEIC_OCUPADO: AtomicBool = AtomicBool::new(false);
/// a imagem que não deu para ler (não tenta de novo até trocar de papel)
static HEIC_FALHOU: AtomicU32 = AtomicU32::new(u32::MAX);
fn ctrl() -> &'static mut Ctrl {
    CTRL.get().get_or_insert_with(|| Ctrl {
        cfg: None,
        fonte: None,
        id: String::new(),
        falhou: false,
        filho: None,
        motor_wnd: HWND::default(),
        enviado: Estado::Dormindo,
        pausado_desde: None,
        pos: 0.0,
        timer: 0,
        timer_ms: 0,
        heic_at: None,
        heic_i: None,
        heic_gerando: false,
        ultimo_desejado: None,
        quedas: 0,
    })
}
fn ler_config() -> Config {
    let num = |k: &str| shell::setting(k, "").trim().replace(',', ".").parse::<f64>().ok();
    Config {
        caminho: shell::setting("papel_dinamico", "").trim().to_string(),
        som: shell::setting("papel_dinamico_som", "0") == "1",
        pausar_cobertura: shell::setting("papel_dinamico_pausar_cobertura", "1") != "0",
        pausar_economia: shell::setting("papel_dinamico_pausar_economia", "1") != "0",
        pausado: shell::setting("papel_dinamico_pausado", "0") == "1",
        escuro: crate::ui::dark(),
        lat: num("tempoLat").unwrap_or(0.0),
        // sem cidade no Tempo: a longitude sai do fuso horário (15° por hora)
        lon: num("tempoLon").unwrap_or_else(|| unsafe {
            let mut tz = comum::windows::Win32::System::Time::TIME_ZONE_INFORMATION::default();
            comum::windows::Win32::System::Time::GetTimeZoneInformation(&mut tz);
            -(tz.Bias as f64) / 60.0 * 15.0
        }),
    }
}
fn precisa_motor(t: Option<Tipo>) -> bool {
    matches!(t, Some(Tipo::Video | Tipo::Animada | Tipo::Web | Tipo::App))
}
/// (thread da interface) os ajustes mudaram ou o Shell abriu: liga, desliga ou reconfigura o papel dinâmico
pub fn ajustes_mudaram() {
    if shell::foto() {
        return;
    }
    aplicar_config(ler_config());
}
fn aplicar_config(c: Config) {
    let st = ctrl();
    if st.cfg.as_ref() == Some(&c) {
        return;
    }
    let antes = st.cfg.replace(c.clone()).unwrap_or_default();
    if antes.caminho != c.caminho {
        // outro papel (ou desligado): o motor antigo sai, a mesa volta a ser opaca antes dele sumir
        GERACAO.fetch_add(1, Ordering::Relaxed);
        if MOSTRANDO.swap(false, Ordering::Relaxed) {
            crate::mesa::papel_din_aplicar_agora();
        }
        parar_motor();
        st.fonte = None;
        st.falhou = false;
        st.pos = 0.0;
        st.heic_at = None;
        st.heic_i = None;
        st.ultimo_desejado = None;
        st.quedas = 0;
        if c.caminho.is_empty() {
            log!("papel dinâmico: desligado");
            definir_parado("");
        } else {
            match fmt::resolver(&c.caminho) {
                Ok(f) => {
                    log!("papel dinâmico: {:?} {} ({})", f.tipo, f.arquivo, f.titulo);
                    st.id = id_fonte(&f.arquivo);
                    limpar_parados(&st.id);
                    // o quadro parado de antes (mesmo arquivo), a prévia do projeto ou a própria imagem
                    let antigo = format!("{}\\parado-{}.png", pasta_dados(), st.id);
                    if f.tipo == Tipo::Imagem {
                        definir_parado(&f.arquivo);
                    } else if std::path::Path::new(&antigo).exists() {
                        definir_parado(&antigo);
                    } else if !f.previa.is_empty() && f.tipo != Tipo::Heic {
                        definir_parado(&f.previa);
                    } else {
                        definir_parado("");
                    }
                    if f.tipo == Tipo::Heic {
                        // os metadados (o arquivo inteiro é lido uma vez) numa thread
                        let (arq, ger) = (f.arquivo.clone(), GERACAO.load(Ordering::Relaxed));
                        *HEIC_META.lock().unwrap() = None;
                        HEIC_FALHOU.store(u32::MAX, Ordering::Relaxed);
                        st.heic_gerando = true;
                        std::thread::spawn(move || {
                            unsafe {
                                let _ = CoInitializeEx(None, COINIT_MULTITHREADED); // o WIC conta as imagens do arquivo
                            }
                            let h = fmt::heic(&arq);
                            if h.is_none() {
                                log!("papel dinâmico: o HEIC não tem os metadados de papel dinâmico do macOS; fica a 1ª imagem");
                            }
                            *HEIC_META.lock().unwrap() = Some((ger, h.unwrap_or(fmt::Heic { modo: fmt::ModoHeic::Aparencia(0, 0), quadros: 1 })));
                            crate::mesa::papel_din_tique();
                        });
                    }
                    st.fonte = Some(f);
                }
                Err(e) => {
                    log!("papel dinâmico: não deu para usar \"{}\": {e}", c.caminho);
                    st.falhou = true;
                    definir_parado("");
                }
            }
        }
    } else {
        if antes.som != c.som {
            enviar_som(c.som);
        }
        if antes.escuro != c.escuro {
            st.heic_at = None; // o HEIC claro/escuro confere de novo
        }
        if antes.pausado != c.pausado {
            log!("papel dinâmico: {}", if c.pausado { "pausado no Ajustes" } else { "pausa do Ajustes desligada" });
        }
    }
    tique();
}
/// a mesa mudou de lugar na pilha ou foi recriada: as janelas do motor voltam para baixo dela
pub fn mesa_mexeu() {
    let st = ctrl();
    if st.filho.is_some() {
        let h = janela_motor();
        if !h.0.is_null() {
            unsafe {
                let _ = PostMessageW(h, WM_PD_MESA, WPARAM(0), LPARAM(0));
            }
        }
    }
}
/// o Shell vai fechar: o motor sai (ele também sai sozinho se o Shell sumir)
pub fn parar() {
    MOSTRANDO.store(false, Ordering::Relaxed);
    parar_motor();
}
fn janela_motor() -> HWND {
    let st = ctrl();
    let Some(pid) = st.filho.as_ref().map(|c| c.id()) else { return HWND::default() };
    if !st.motor_wnd.0.is_null() && unsafe { IsWindow(st.motor_wnd).as_bool() } {
        return st.motor_wnd;
    }
    let nome = wz(CLASSE_MOTOR);
    let mut h = HWND::default();
    unsafe {
        loop {
            h = FindWindowExW(HWND_MESSAGE, h, pc(&nome), PCWSTR::null()).unwrap_or_default();
            if h.0.is_null() {
                break;
            }
            let mut p = 0;
            GetWindowThreadProcessId(h, Some(&mut p));
            if p == pid {
                break;
            }
        }
    }
    st.motor_wnd = h;
    h
}
fn enviar_estado(e: Estado) -> bool {
    let h = janela_motor();
    if h.0.is_null() {
        return false;
    }
    let w = match e {
        Estado::Tocando => 0,
        Estado::Pausado => 1,
        Estado::Dormindo => 2,
    };
    unsafe { PostMessageW(h, WM_PD_ESTADO, WPARAM(w), LPARAM(0)).is_ok() }
}
fn enviar_som(som: bool) {
    let h = janela_motor();
    if h.0.is_null() {
        return;
    }
    let w: Vec<u16> = (if som { "1" } else { "0" }).encode_utf16().collect();
    let cd = COPYDATASTRUCT { dwData: K_SOM, cbData: (w.len() * 2) as u32, lpData: w.as_ptr() as *mut _ };
    unsafe {
        let _ = SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG | SMTO_NORMAL, 300, None);
    }
}
/// pede para o motor sair; se ele não sair em 2 s, encerra
fn parar_motor() {
    let st = ctrl();
    let Some(mut ch) = st.filho.take() else { return };
    let h = janela_motor_de(ch.id());
    if !h.0.is_null() {
        unsafe {
            let _ = PostMessageW(h, WM_PD_ESTADO, WPARAM(2), LPARAM(0));
        }
    }
    st.motor_wnd = HWND::default();
    st.enviado = Estado::Dormindo;
    std::thread::spawn(move || {
        for _ in 0..40 {
            if ch.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = ch.kill();
        let _ = ch.wait();
    });
}
fn janela_motor_de(pid: u32) -> HWND {
    let nome = wz(CLASSE_MOTOR);
    let mut h = HWND::default();
    unsafe {
        loop {
            h = FindWindowExW(HWND_MESSAGE, h, pc(&nome), PCWSTR::null()).unwrap_or_default();
            if h.0.is_null() {
                return h;
            }
            let mut p = 0;
            GetWindowThreadProcessId(h, Some(&mut p));
            if p == pid {
                return h;
            }
        }
    }
}
fn iniciar_motor() -> bool {
    let st = ctrl();
    let Some(c) = st.cfg.clone() else { return false };
    let teste = *TESTE.lock().unwrap();
    let mc = MotorCfg { caminho: c.caminho.clone(), som: c.som, pos: st.pos, shell: unsafe { GetCurrentProcessId() }, geracao: GERACAO.load(Ordering::Relaxed), teste, pasta: PASTA.lock().unwrap().clone() };
    let Ok(exe) = std::env::current_exe() else { return false };
    match std::process::Command::new(exe).arg("--papel-motor").arg(format!("--cfg={}", hex(&mc.texto()))).spawn() {
        Ok(ch) => {
            log!("papel dinâmico: motor aberto (pid {}, desde {:.1} s)", ch.id(), st.pos);
            st.filho = Some(ch);
            st.motor_wnd = HWND::default();
            st.enviado = Estado::Tocando;
            st.pausado_desde = None;
            true
        }
        Err(e) => {
            log!("papel dinâmico: não deu para abrir o motor: {e}");
            st.falhou = true;
            false
        }
    }
}
fn ajustar_timer(ms: u32) {
    let st = ctrl();
    if st.timer_ms == ms {
        return;
    }
    unsafe {
        if st.timer != 0 {
            let _ = KillTimer(None, st.timer);
            st.timer = 0;
        }
        if ms > 0 {
            st.timer = SetTimer(None, 0, ms, Some(tique_timer));
        }
    }
    st.timer_ms = ms;
}
unsafe extern "system" fn tique_timer(_: HWND, _: u32, _: usize, _: u32) {
    tique();
}
/// o que o papel deve fazer agora
fn desejado(c: &Config, falhou: bool) -> Estado {
    if falhou || c.pausado || (c.pausar_economia && crate::leve::economia()) {
        Estado::Dormindo
    } else if (c.pausar_cobertura && (crate::jogo::vidro_pausado() || (coberta() && !crate::revelar::active()))) || crate::leve::tela_apagada() {
        Estado::Pausado
    } else {
        Estado::Tocando
    }
}
/// (thread da interface) a cada 0,5 s enquanto há um papel que se mexe; a cada 30 s com um HEIC
pub fn tique() {
    let st = ctrl();
    let Some(c) = st.cfg.clone() else { return };
    let tipo = st.fonte.as_ref().map(|f| f.tipo);
    // o motor saiu (dormiu, desistiu ou caiu)
    if let Some(ch) = st.filho.as_mut() {
        if let Ok(Some(s)) = ch.try_wait() {
            log!("papel dinâmico: motor saiu ({:?})", s.code());
            match s.code() {
                Some(0) => st.quedas = 0,
                Some(2) => st.falhou = true,
                _ => {
                    st.quedas += 1;
                    if st.quedas >= 3 {
                        log!("papel dinâmico: o motor caiu {} vezes seguidas; fica o quadro parado até trocar de papel", st.quedas);
                        st.falhou = true;
                    }
                }
            }
            st.filho = None;
            st.motor_wnd = HWND::default();
            st.enviado = Estado::Dormindo;
            if MOSTRANDO.swap(false, Ordering::Relaxed) {
                crate::mesa::papel_din_aplicar_agora(); // caiu sem avisar
            }
            crate::mesa::papel_din_janelas(Vec::new());
        }
    }
    if c.caminho.is_empty() || tipo.is_none() {
        ajustar_timer(0);
        return;
    }
    if tipo == Some(Tipo::Heic) {
        ajustar_timer(30_000);
        heic_tique(&c);
        return;
    }
    if !precisa_motor(tipo) {
        ajustar_timer(0);
        return;
    }
    let d = desejado(&c, st.falhou);
    if st.ultimo_desejado != Some(d) {
        log!("papel dinâmico: {}", match d {
            Estado::Tocando => "tocar",
            Estado::Pausado => "pausar (mesa coberta, jogo na frente ou tela apagada)",
            Estado::Dormindo => "dormir (pausado no Ajustes, economia de energia ou erro)",
        });
        st.ultimo_desejado = Some(d);
    }
    match d {
        Estado::Tocando => {
            st.pausado_desde = None;
            if st.filho.is_none() {
                if !st.falhou {
                    iniciar_motor();
                }
            } else if st.enviado != Estado::Tocando && enviar_estado(Estado::Tocando) {
                st.enviado = Estado::Tocando;
            }
        }
        Estado::Pausado => {
            if st.filho.is_some() {
                if st.enviado == Estado::Tocando {
                    if enviar_estado(Estado::Pausado) {
                        st.enviado = Estado::Pausado;
                        st.pausado_desde = Some(Instant::now());
                    }
                } else if st.enviado == Estado::Pausado && st.pausado_desde.is_some_and(|t| t.elapsed() >= DORMIR_DEPOIS) {
                    log!("papel dinâmico: pausado há {} s; o motor sai e solta a memória", DORMIR_DEPOIS.as_secs());
                    if enviar_estado(Estado::Dormindo) {
                        st.enviado = Estado::Dormindo;
                    }
                }
            }
        }
        Estado::Dormindo => {
            if st.filho.is_some() && st.enviado != Estado::Dormindo && enviar_estado(Estado::Dormindo) {
                st.enviado = Estado::Dormindo;
            }
        }
    }
    // pausado no Ajustes ou desistiu, e já sem motor: nada a conferir até os ajustes mudarem
    let parado_de_vez = (c.pausado || st.falhou) && st.filho.is_none();
    ajustar_timer(if parado_de_vez { 0 } else if st.filho.is_some() { 500 } else { 1000 });
}
/// HEIC dinâmico: a imagem da hora (ou do Sol, ou do tema); a nova sai num processo à parte
fn heic_tique(c: &Config) {
    let st = ctrl();
    let ger = GERACAO.load(Ordering::Relaxed);
    let meta = HEIC_META.lock().unwrap().clone();
    let Some((g, h)) = meta else { return };
    st.heic_gerando = false;
    if g != ger || HEIC_OCUPADO.load(Ordering::Relaxed) {
        return;
    }
    let Some(f) = st.fonte.clone() else { return };
    let i = fmt::heic_indice(&h, c.escuro, c.lat, c.lon);
    if (st.heic_i == Some(i) && parado().is_some()) || HEIC_FALHOU.load(Ordering::Relaxed) == i as u32 {
        return;
    }
    let (w, hh) = Motor::monitores().iter().fold((0u32, 0u32), |(w, h), r| (w.max((r.right - r.left) as u32), h.max((r.bottom - r.top) as u32)));
    let p = format!("{}\\heic-{}-{}-{}x{}.png", pasta_dados(), st.id, i, w, hh);
    st.heic_at = Some(Instant::now());
    if std::path::Path::new(&p).exists() {
        st.heic_i = Some(i);
        st.heic_gerando = false;
        definir_parado(&p);
        return;
    }
    st.heic_gerando = true;
    let cfg = hex(&format!("{}\n{i}\n{w}\n{hh}\n{p}", f.arquivo));
    let Ok(exe) = std::env::current_exe() else { return };
    HEIC_OCUPADO.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        let t0 = Instant::now();
        let ok = std::process::Command::new(exe).arg("--papel-heic").arg(format!("--cfg={cfg}")).status().map(|s| s.success()).unwrap_or(false);
        if ok && GERACAO.load(Ordering::Relaxed) == ger {
            log!("papel dinâmico: HEIC imagem {i} pronta em {} ms", t0.elapsed().as_millis());
            *PARADO.lock().unwrap() = p;
            crate::mesa::papel_din_mudou(false);
        } else if !ok {
            log!("papel dinâmico: imagem {i} do HEIC ilegível (falta a extensão HEIF/HEVC do Windows?)");
            HEIC_FALHOU.store(i as u32, Ordering::Relaxed);
        }
        HEIC_OCUPADO.store(false, Ordering::Relaxed);
        crate::mesa::papel_din_tique();
    });
    st.heic_i = Some(i);
}
/// (thread da interface) depois que uma thread terminou algo (metadados do HEIC, imagem gravada)
pub fn tique_depois() {
    tique();
}
/// (thread da interface) a mesa vai aparecer (Win+D, clique no vazio da mesa): o papel volta a tocar já, sem esperar o
/// próximo tique (até 1 s com o motor dormindo). As janelas ainda estão saindo: com a mesa revelada ela não conta como
/// coberta
pub fn mesa_vai_aparecer() {
    if ctrl().cfg.as_ref().is_some_and(|c| !c.caminho.is_empty()) {
        tique();
    }
}

// ------------------------------------------------------------------ cobertura
/// a mesa está coberta? Junta as janelas de cima (até a mesa) e mede quanto de cada monitor sobra à vista
fn coberta() -> bool {
    let mons = Motor::monitores();
    if mons.is_empty() {
        return false;
    }
    struct Cx {
        me: u32,
        teste: bool,
        cob: HRGN,
        tmp: HRGN,
    }
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let cx = &mut *(l.0 as *mut Cx);
        let c = shell::class_name(h);
        if c == CLASSE || (!cx.teste && (c == "SequoiaMesa" || c == "Progman" || c == "WorkerW")) {
            return FALSE; // chegou na mesa: o resto está atrás dela
        }
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return TRUE;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        // as peças do Shell (barra de menus, Dock, painéis de vidro) deixam o papel à vista
        if pid == cx.me && !cx.teste {
            return TRUE;
        }
        let mut cloak = 0u32;
        if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloak as *mut _ as *mut _, 4).is_ok() && cloak != 0 {
            return TRUE;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TRANSPARENT.0 != 0 || (ex & WS_EX_LAYERED.0 != 0 && ex & WS_EX_NOACTIVATE.0 != 0) {
            return TRUE;
        }
        // sem a borda invisível das janelas do Windows 10/11 (a moldura estendida do DWM, quando ela vem)
        let mut r = RECT::default();
        let _ = GetWindowRect(h, &mut r);
        let mut d = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut d as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_ok() && d.right - d.left >= 8 && d.bottom - d.top >= 8 {
            r = d;
        }
        if r.right - r.left < 8 || r.bottom - r.top < 8 {
            return TRUE;
        }
        let _ = SetRectRgn(cx.tmp, r.left, r.top, r.right, r.bottom);
        CombineRgn(cx.cob, cx.cob, cx.tmp, RGN_OR);
        TRUE
    }
    unsafe {
        let mut cx = Cx { me: GetCurrentProcessId(), teste: TESTE.lock().unwrap().is_some(), cob: CreateRectRgn(0, 0, 0, 0), tmp: CreateRectRgn(0, 0, 0, 0) };
        let _ = EnumWindows(Some(cb), LPARAM(&mut cx as *mut _ as isize));
        let mut todas = true;
        for m in &mons {
            let _ = SetRectRgn(cx.tmp, m.left, m.top, m.right, m.bottom);
            CombineRgn(cx.tmp, cx.tmp, cx.cob, RGN_DIFF);
            let area_mon = ((m.right - m.left) as f64 * (m.bottom - m.top) as f64).max(1.0);
            if area_regiao(cx.tmp) / area_mon >= COBERTA_FRACAO {
                todas = false;
                break;
            }
        }
        let _ = DeleteObject(cx.cob);
        let _ = DeleteObject(cx.tmp);
        todas
    }
}
unsafe fn area_regiao(r: HRGN) -> f64 {
    let n = GetRegionData(r, 0, None);
    if n == 0 {
        return 0.0;
    }
    let mut buf = vec![0u8; n as usize];
    if GetRegionData(r, n, Some(buf.as_mut_ptr() as *mut RGNDATA)) == 0 {
        return 0.0;
    }
    let cab = &*(buf.as_ptr() as *const RGNDATAHEADER);
    let rects = std::slice::from_raw_parts(buf.as_ptr().add(cab.dwSize as usize) as *const RECT, cab.nCount as usize);
    rects.iter().map(|q| (q.right - q.left) as f64 * (q.bottom - q.top) as f64).sum()
}

// ------------------------------------------------------------------ teste sem o Shell aberto
/// WacOSShell.exe --teste-papel=<arquivo ou pasta> [--saida=<pasta>]: faz o papel do Shell (o mesmo controle, a mesma
/// janela de controle que recebe os avisos) e abre o motor de verdade (--papel-motor) com um "monitor" fora da tela.
/// Confere: o 1º quadro aparece, anima (a captura de janela do vidro recebe quadros diferentes), pausa com uma janela
/// por cima (sem quadros, CPU do motor parada), volta, dorme pelo Ajustes (o motor sai, sobra o quadro parado), acorda
/// de onde estava e desliga. HEIC e imagem parada: o quadro escolhido. Relatório em <saida>\relatorio.txt.
pub fn teste(caminho: &str, saida: &str) -> i32 {
    let _ = std::fs::create_dir_all(saida);
    let mut rel = String::new();
    let mut ok = true;
    macro_rules! anota {
        ($($t:tt)*) => {{ let l = format!($($t)*); log!("{l}"); rel.push_str(&l); rel.push('\n'); }};
    }
    unsafe {
        use comum::windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    // fora da tela; com --na-tela, no fundo de tudo dentro da tela (atrás da mesa): programas GDI (tipo App) não pintam
    // fora de qualquer monitor
    let x0 = if std::env::args().any(|a| a == "--na-tela") { 100 } else { -3000 };
    let area = RECT { left: x0, top: 100, right: x0 + 1280, bottom: 100 + 534 };
    *TESTE.lock().unwrap() = Some(area);
    *PASTA.lock().unwrap() = saida.to_string();
    // a janela de controle (a da mesa no Shell): recebe os avisos do motor
    unsafe extern "system" fn ctl(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_COPYDATA {
            let cd = &*(l.0 as *const COPYDATASTRUCT);
            let t = if cd.lpData.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(cd.lpData as *const u16, cd.cbData as usize / 2)) };
            return LRESULT(recebido(cd.dwData, &t) as isize);
        }
        DefWindowProcW(h, m, wp, l)
    }
    unsafe {
        let hi = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        let nome = wz(CLASSE_CTL);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ctl), hInstance: hi, lpszClassName: pc(&nome), ..Default::default() });
        let _ = CreateWindowExW(WINDOW_EX_STYLE(0), pc(&nome), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, HWND_MESSAGE, None, hi, None);
    }
    let bomba = |ms: u64| {
        let fim = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < fim {
            unsafe {
                let _ = MsgWaitForMultipleObjectsEx(None, 20, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    };
    let espera = |f: &dyn Fn() -> bool, ms: u64| -> u128 {
        let t0 = Instant::now();
        while !f() && t0.elapsed() < Duration::from_millis(ms) {
            bomba(30);
            tique_depois();
        }
        t0.elapsed().as_millis()
    };
    // dentro da tela as janelas de verdade cobrem a área de teste: a pausa por cobertura não vale
    let base = Config { caminho: caminho.to_string(), som: false, pausar_cobertura: x0 < 0, pausar_economia: false, pausado: false, escuro: false, lat: -23.5, lon: -46.6 };
    aplicar_config(base.clone());
    let Some(tipo) = ctrl().fonte.as_ref().map(|f| f.tipo) else {
        anota!("FALHA: formato não reconhecido: {caminho}");
        let _ = std::fs::write(format!("{saida}\\relatorio.txt"), rel);
        return 2;
    };
    anota!("arquivo: {caminho}\ntipo: {tipo:?}");
    if !precisa_motor(Some(tipo)) {
        let ms = espera(&|| parado().is_some() && !ctrl().heic_gerando && !HEIC_OCUPADO.load(Ordering::Relaxed), 20_000);
        anota!("quadro parado em {ms} ms: {:?}", parado());
        ok &= parado().is_some();
        if tipo == Tipo::Heic {
            let antes = parado();
            anota!("HEIC: metadados {:?}, imagem {:?} (tema claro)", HEIC_META.lock().unwrap().as_ref().map(|m| m.1.modo.clone()), ctrl().heic_i);
            let mut c2 = base.clone();
            c2.escuro = true;
            aplicar_config(c2);
            let ms = espera(&|| parado() != antes && !HEIC_OCUPADO.load(Ordering::Relaxed), 20_000);
            anota!("HEIC no tema escuro em {ms} ms: imagem {:?}, quadro {:?}", ctrl().heic_i, parado());
            if matches!(HEIC_META.lock().unwrap().as_ref().map(|m| &m.1.modo), Some(fmt::ModoHeic::Aparencia(l, d)) if l != d) {
                ok &= parado() != antes;
            }
        }
        aplicar_config(Config::default());
        anota!("{}", if ok { "OK" } else { "FALHA" });
        let _ = std::fs::write(format!("{saida}\\relatorio.txt"), rel);
        return if ok { 0 } else { 1 };
    }
    let filho_pid = || ctrl().filho.as_ref().map(|c| c.id()).unwrap_or(0);
    let filho_h = |pid: u32| unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid).unwrap_or_default() };
    let cpu = |h: HANDLE| unsafe {
        let (mut a, mut b, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        let _ = GetProcessTimes(h, &mut a, &mut b, &mut k, &mut u);
        ((k.dwHighDateTime as u64) << 32 | k.dwLowDateTime as u64) + ((u.dwHighDateTime as u64) << 32 | u.dwLowDateTime as u64)
    };
    let mem = |h: HANDLE| unsafe {
        use comum::windows::Win32::System::ProcessStatus::*;
        let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
        let _ = GetProcessMemoryInfo(h, &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32);
        (c.PrivateUsage as f64 / 1048576.0, c.WorkingSetSize as f64 / 1048576.0)
    };
    // 1. toca (a página web espera o WebView2 abrir: segundos na 1ª vez)
    let ms = espera(&mostrando, 20_000);
    let pid = filho_pid();
    let hp = filho_h(pid);
    anota!("1. motor pid {pid}; 1º quadro na tela em {ms} ms (mostrando {})", mostrando());
    ok &= mostrando();
    let janela = {
        struct Cx(u32, HWND);
        unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
            let cx = &mut *(l.0 as *mut Cx);
            let mut p = 0;
            GetWindowThreadProcessId(h, Some(&mut p));
            if p == cx.0 && shell::class_name(h) == CLASSE {
                cx.1 = h;
                return FALSE;
            }
            TRUE
        }
        let mut cx = Cx(pid, HWND::default());
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut cx as *mut _ as isize));
        }
        cx.1
    };
    // a captura do vidro (Windows.Graphics.Capture da janela, como o backdrop_rg faz com a mesa)
    let capturas = Arc::new(AtomicU32::new(0));
    let ultimo: Arc<Mutex<Option<(u32, u32, Vec<u32>)>>> = Arc::new(Mutex::new(None));
    let sessao = (!janela.0.is_null()).then(|| capturar(janela, capturas.clone(), ultimo.clone())).flatten();
    anota!("   captura de janela do vidro: {}", if sessao.is_some() { "aberta" } else { "NÃO abriu" });
    bomba(1000);
    let a = ultimo.lock().unwrap().clone();
    let c0 = capturas.load(Ordering::Relaxed);
    let cpu0 = cpu(hp);
    bomba(1000);
    let cpu1 = cpu(hp);
    let b = ultimo.lock().unwrap().clone();
    let c1 = capturas.load(Ordering::Relaxed);
    let dif = diferenca(&a, &b);
    let (priv1, ws1) = mem(hp);
    anota!("2. anima: {:.1}% dos pixels mudaram em 1 s; a captura do vidro recebeu {} quadros/s; CPU do motor {:.1} ms/s; memória do motor {priv1:.0} MB privada, {ws1:.0} MB em uso", dif * 100.0, c1 - c0, (cpu1 - cpu0) as f64 / 10_000.0);
    if let Some((w, h, px)) = &a {
        anota!("   quadro capturado {w}x{h}");
        fmt::salvar_png(&format!("{saida}\\quadro-a.png"), *w, *h, px);
    }
    if let Some((w, h, px)) = &b {
        fmt::salvar_png(&format!("{saida}\\quadro-b.png"), *w, *h, px);
    }
    ok &= dif > 0.001 && c1 - c0 >= 5;
    // 3. uma janela por cima de tudo ("tela cheia" no monitor de teste)
    let cobre = unsafe {
        let hi = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("Static"), w!("cobre"), WS_POPUP | WS_VISIBLE, area.left, area.top, area.right - area.left, area.bottom - area.top, None, None, hi, None).unwrap_or_default()
    };
    bomba(1200);
    let (c2, cpu2) = (capturas.load(Ordering::Relaxed), cpu(hp));
    bomba(1500);
    let (c3, cpu3) = (capturas.load(Ordering::Relaxed), cpu(hp));
    let pausa_cpu = (cpu3 - cpu2) as f64 / 10_000.0 / 1.5;
    anota!("3. coberta: o controle mandou {:?}; em 1,5 s a captura recebeu {} quadros; CPU do motor {pausa_cpu:.1} ms/s", ctrl().enviado, c3 - c2);
    ok &= ctrl().enviado == Estado::Pausado && c3 - c2 <= 1;
    unsafe {
        let _ = DestroyWindow(cobre);
    }
    // 4. descoberta
    bomba(1500);
    let c4 = capturas.load(Ordering::Relaxed);
    bomba(1000);
    let c5 = capturas.load(Ordering::Relaxed);
    anota!("4. descoberta: {:?}; a captura voltou a receber {} quadros/s", ctrl().enviado, c5 - c4);
    ok &= ctrl().enviado == Estado::Tocando && c5 - c4 >= 5;
    drop(sessao);
    // 5. "Pausar" no Ajustes: o motor sai
    let mut c = base.clone();
    c.pausado = true;
    aplicar_config(c);
    let ms = espera(&|| ctrl().filho.is_none(), 4000);
    let codigo = unsafe {
        let mut x = 0u32;
        let _ = GetExitCodeProcess(hp, &mut x);
        x
    };
    anota!("5. pausado no Ajustes: o motor saiu em {ms} ms (código {codigo}); mostrando {}; quadro parado {:?}; posição guardada {:.2} s", mostrando(), parado(), ctrl().pos);
    ok &= ctrl().filho.is_none() && !mostrando() && parado().is_some() && (tipo != Tipo::Video || ctrl().pos > 0.0);
    unsafe {
        let _ = CloseHandle(hp);
    }
    // 6. volta: um motor novo, de onde parou
    aplicar_config(base.clone());
    let ms = espera(&mostrando, 20_000);
    let hp2 = filho_h(filho_pid());
    bomba(1000);
    let (priv2, _) = mem(hp2);
    anota!("6. acordou: 1º quadro em {ms} ms, desde {:.2} s; memória do motor {priv2:.0} MB", ctrl().pos);
    ok &= mostrando();
    // 7. desligado
    aplicar_config(Config::default());
    let t7 = Instant::now();
    let _ = espera(&|| ctrl().filho.is_none() && !mostrando(), 4000);
    let _ = espera(&|| unsafe { WaitForSingleObject(hp2, 0) == WAIT_OBJECT_0 }, 3000);
    let vivo = unsafe { WaitForSingleObject(hp2, 0) != WAIT_OBJECT_0 };
    anota!("7. desligado: o processo do motor saiu em {} ms (ainda rodando: {vivo}); quadro parado {:?}", t7.elapsed().as_millis(), parado());
    ok &= !vivo && parado().is_none();
    unsafe {
        let _ = CloseHandle(hp2);
    }
    anota!("{}", if ok { "OK" } else { "FALHA" });
    let _ = std::fs::write(format!("{saida}\\relatorio.txt"), rel);
    if ok {
        0
    } else {
        1
    }
}
fn diferenca(a: &Option<(u32, u32, Vec<u32>)>, b: &Option<(u32, u32, Vec<u32>)>) -> f64 {
    match (a, b) {
        (Some((_, _, x)), Some((_, _, y))) if x.len() == y.len() && !x.is_empty() => {
            let d = x.iter().zip(y).filter(|(p, q)| {
                let dd = |s: u32| (((*p >> s) & 0xFF) as i32 - ((*q >> s) & 0xFF) as i32).abs();
                dd(0) + dd(8) + dd(16) > 24
            });
            d.count() as f64 / x.len() as f64
        }
        _ => 0.0,
    }
}
/// conta os quadros que a captura de janela (a mesma do vidro real) entrega para esta janela e guarda o último
type Captura = (comum::windows::Graphics::Capture::GraphicsCaptureSession, comum::windows::Graphics::Capture::Direct3D11CaptureFramePool);
fn capturar(h: HWND, n: Arc<AtomicU32>, ultimo: Arc<Mutex<Option<(u32, u32, Vec<u32>)>>>) -> Option<Captura> {
    use comum::windows::Foundation::TypedEventHandler;
    use comum::windows::Graphics::Capture::*;
    use comum::windows::Graphics::DirectX::DirectXPixelFormat;
    use comum::windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use comum::windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
    use comum::windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    unsafe {
        let d3d = comum::gpu::criar_na_tela()?;
        let dx: IDXGIDevice = d3d.cast().ok()?;
        let wdev: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dx).ok()?.cast().ok()?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().ok()?;
        let item: GraphicsCaptureItem = interop.CreateForWindow(h).ok()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&wdev, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, item.Size().ok()?).ok()?;
        let s = pool.CreateCaptureSession(&item).ok()?;
        let _ = s.SetIsBorderRequired(false);
        let _ = s.SetIsCursorCaptureEnabled(false);
        pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |p, _| {
            if let Some(p) = p.as_ref() {
                if let Ok(f) = p.TryGetNextFrame() {
                    n.fetch_add(1, Ordering::Relaxed);
                    let px = f.Surface().ok().and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>().ok()).and_then(|a| a.GetInterface::<ID3D11Texture2D>().ok()).and_then(|t| motor::ler_textura(&d3d, &t));
                    if px.is_some() {
                        *ultimo.lock().unwrap() = px;
                    }
                    let _ = f.Close();
                }
            }
            Ok(())
        }))
        .ok()?;
        s.StartCapture().ok()?;
        Some((s, pool))
    }
}
