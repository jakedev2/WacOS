//! spotlight.cpp: o Spotlight (Win+Espaço ou a lupa da barra). Campo de vidro no alto da tela; digitando, o painel
//! cresce numa coluna: o melhor resultado num cartão, Aplicativos, Ajustes do Sistema (e os do Windows), Documentos,
//! Pastas, Imagens (miniaturas), Músicas e Filmes, Outros, Siri e Sugestões do Google, com o trecho digitado em negrito.
//! Tahoe: a cápsula com os quatro círculos de modo (a gosma), o painel Apps (grade de 7, editar/arrastar/ocultar),
//! Arquivos (Recentes) e Ações; Golden Gate: barra escura de 520 e o painel separado; Leopard: o menu do 10.5.
//! Aprende o que é aberto (spotlight-uso.txt) e usa a contagem do Windows (UserAssist).
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};

use comum::ctxmenu::{self, Item as MItem};
use comum::windows::core::*;
use comum::windows::Foundation::Numerics::Matrix3x2;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, ScreenToClient, DEVMODEW, ENUM_CURRENT_SETTINGS, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY, PAINTSTRUCT};
use comum::windows::Win32::Networking::WinHttp::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::*;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::System::Ole::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::SystemInformation::{GetTickCount, GetTickCount64};
use comum::windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use comum::windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Input::Ime::ISC_SHOWUICOMPOSITIONWINDOW;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::Common::ITEMIDLIST;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::composicao::Composicao;
use crate::siri;
use crate::indice;
use crate::voz;
use crate::launchpad;
use crate::quicklook;
use crate::{anim, apps, backdrop, dock, log, menubar, shell, ui, vidro};

#[path = "apps_grade.rs"]
mod grade;
#[path = "spotlight_smart.rs"]
mod smart;

// ---- medidas (pt): Sequoia 720 × 60; Tahoe 640 × 56 (seções 39 e 56); Golden Gate barra de 520 × 85 e painel separado
const RADIUS: f32 = 22.0;
const PAD: f32 = 12.0;
const ROW_H: f32 = 36.0;
const HEAD_H: f32 = 28.0;
const TILE: f32 = 86.0;
const TILE_GAP: f32 = 10.0;
const MAX_LIST_H: f32 = 470.0;
/// space kept between the panel and the edges of the free area (menu bar, Dock)
const EDGE_GAP: f32 = 12.0;
/// The tallest list that fits a free area of `free_h` with `head` above the list. Issue #1328: on a small screen the full
/// height didn't fit between the menu bar and the Dock, and the Apps panel covered the Dock
fn list_height_that_fits(free_h: f32, head: f32) -> f32 {
    (free_h - head - 2.0 * EDGE_GAP).clamp(160.0, MAX_LIST_H)
}
#[cfg(test)]
mod list_height_tests {
    use super::*;

    #[test]
    fn the_panel_stays_between_the_menu_bar_and_the_dock() {
        let head = 97.0; // Golden Gate: the field, the line and the gap
        assert_eq!(list_height_that_fits(900.0, head), MAX_LIST_H);
        // 1366 x 768 at 125 %: 614 pt high, less the menu bar and the Dock
        let free = 614.0 - 26.0 - 74.0;
        let list = list_height_that_fits(free, head);
        assert!(list < MAX_LIST_H && head + list + 2.0 * EDGE_GAP <= free);
        assert_eq!(list_height_that_fits(100.0, head), 160.0); // still usable on an absurdly small area
    }
}
const CHIPS_H: f32 = 42.0;
const GG_BAR_W: f32 = 520.0;
const LEO_ROW: f32 = 20.0;
const LEO_COL: f32 = 112.0;
const APP_CELL_H: f32 = 92.0;
const APP_ICON: f32 = 77.0;
const APP_COLS: f32 = 7.0;
const APP_ICON_TOP: f32 = 1.0;
/// GitHub #15: no Tahoe e no Golden Gate o Launchpad abre esta grade (Apps), que não lia o "Tamanho dos ícones do
/// Launchpad" (launchpad_icones: 1 grande, 0,85 médio, 0,7 pequeno). A grade fica; o ícone encolhe no centro do lugar dele.
fn app_icon() -> f32 {
    APP_ICON * shell::setting("launchpad_icones", "1").replace(',', ".").parse::<f32>().unwrap_or(1.0).clamp(0.6, 1.0)
}
fn app_icon_top() -> f32 {
    APP_ICON_TOP + (APP_ICON - app_icon()) / 2.0
}
const APP_NAME_TOP: f32 = 76.0;
const WM_SP_FILES: u32 = WM_APP + 60;
const WM_SP_ICON: u32 = WM_APP + 61;
const WM_SP_APPS: u32 = WM_APP + 62;
const WM_SP_FRAME: u32 = WM_APP + 63;
const WM_SP_SUGG: u32 = WM_APP + 64;
const WM_SP_FORA: u32 = WM_APP + 65;
const WM_SP_VOZ: u32 = WM_APP + 66; // voz.rs: o texto falado (ditado pelo microfone do campo)
const WM_SP_COMMIT: u32 = WM_APP + 67; // backdrop::after_commit: o quadro no vidro já foi entregue ao compositor

#[derive(Clone, PartialEq, Eq)]
struct BackdropKey {
    mode: u8,
    w: u32,
    h: u32,
    pw: u32,
    tint: [u32; 4],
    reveal: bool,
    broken: u32,
    fg: [u32; 2],
}

static QUADRO_ADIADO: AtomicBool = AtomicBool::new(false);
static COMMIT_PENDENTE: AtomicBool = AtomicBool::new(false);
static COMMIT_AT: Global<f64> = Global::new(0.0);
static LAST_GLASS_PAINT: Global<f64> = Global::new(0.0);
static LAST_FADE: Global<(f32, f32, f32, f32)> = Global::new((-1.0, -1.0, -1.0, -1.0));
static LAST_BACKDROP: Global<Option<BackdropKey>> = Global::new(None);
static MON_CACHE: Global<(isize, f64)> = Global::new((0, 16.0));

/// período real (ms) do monitor onde o painel está aberto (evita inundar o CompositionDrawingSurface a 240 Hz num monitor de 60–75 Hz)
fn mon_period_ms(h: HWND) -> f64 {
    unsafe {
        let hm = MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY);
        let key = hm.0 as isize;
        let cached = *MON_CACHE.get();
        if cached.0 == key && cached.1 > 0.0 {
            return cached.1;
        }
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut period = 1000.0 / 60.0;
        if GetMonitorInfoW(hm, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
            if EnumDisplaySettingsW(PCWSTR(mi.szDevice.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool() && dm.dmDisplayFrequency >= 30 {
                period = 1000.0 / (dm.dmDisplayFrequency.min(360) as f64);
            }
        }
        *MON_CACHE.get() = (key, period);
        period
    }
}
const T_SEARCH: usize = 1;
const T_CARET: usize = 2;
const T_ICONS: usize = 3;
const T_REGRAB: usize = 4;
// issue #321: clicar no campo de texto de outro app às vezes não desativa o Spotlight (o Windows não manda o
// WM_ACTIVATE): enquanto aberto, confere a janela da frente e fecha quando ela é de outro programa
const T_FRENTE: usize = 9;
const T_HOLD: usize = 5;
const T_VOZ: usize = 6;
const WIN_PREFIXO: &str = "win:";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Kind {
    App = 0,
    Setting = 1,
    Doc = 2,
    Folder = 3,
    Image = 4,
    Media = 5,
    Other = 6,
    Calc = 7,
    Web = 8,
    Ai = 9,
    Timer = 10,
}
const KINDS: [Kind; 11] = [Kind::App, Kind::Setting, Kind::Doc, Kind::Folder, Kind::Image, Kind::Media, Kind::Other, Kind::Calc, Kind::Web, Kind::Ai, Kind::Timer];
#[derive(Clone)]
struct Res {
    kind: Kind,
    name: String,
    target: String,
    detail: String,
    score: i32,
}
fn res(kind: Kind, name: &str, target: &str, detail: &str, score: i32) -> Res {
    Res { kind, name: name.into(), target: target.into(), detail: detail.into(), score }
}
#[derive(Clone, Copy, PartialEq)]
enum RowType {
    Head,
    Card,
    Row,
    Tile,
    App,
    Mode,
}
#[derive(Clone)]
struct Row {
    head: String,
    res: i32,
    ty: RowType,
    r: RectF,
    sect: i32,
}
fn row(head: &str, res: i32, ty: RowType) -> Row {
    Row { head: head.into(), res, ty, r: rf(0.0, 0.0, 0.0, 0.0), sect: -1 }
}
#[derive(Clone, Default)]
struct LApp {
    name: String,
    parsing: String,
    lower: String,
    usage: i32,
    words: String,
}
const SETTINGS: &[(&str, &str, &str)] = &[
    ("Wi‑Fi", "wifi rede sem fio internet wireless network", "wifi"),
    ("Bluetooth", "fone mouse teclado dispositivos headphones devices pairing", "bluetooth"),
    ("Rede", "ethernet internet ip firewall vpn proxy network internet connection", "rede"),
    ("Energia", "bateria economia repouso power battery sleep", "energia"),
    ("Geral", "sobre atualização armazenamento data hora idioma início general about software update storage date time language startup login", "geral"),
    ("Acessibilidade", "narrador lupa legendas accessibility narrator magnifier captions", "acessibilidade"),
    ("Aparência", "tema escuro claro destaque cor appearance theme dark light mode accent color", "aparencia"),
    ("Apple Intelligence e Siri", "copilot fala voz assistente voice speech assistant", "inteligencia"),
    ("Central de Controle", "barra de menus relógio ícones control center menu bar clock tray icons", "central"),
    ("Mesa e Dock", "dock tamanho ampliação ocultar janelas desktop dock size magnification autohide windows", "dock"),
    ("Telas", "monitor brilho resolução escala night shift display screen brightness resolution scale night", "telas"),
    ("Protetor de Tela", "proteção de tela screen saver screensaver", "protetor"),
    ("Spotlight", "pesquisa busca índice search index", "spotlight"),
    ("Imagem de Fundo", "papel de parede wallpaper background desktop picture", "fundo"),
    ("Notificações", "avisos alertas notifications alerts", "notificacoes"),
    ("Som", "volume saída entrada alto-falante microfone sound audio speaker output input microphone", "som"),
    ("Foco", "não incomodar focus do not disturb", "foco"),
    ("Tempo de Uso", "família limites screen time family", "tempo"),
    ("Tela Bloqueada", "bloqueio senha protetor lock screen password", "bloqueio"),
    ("Privacidade e Segurança", "localização câmera microfone permissões segurança privacy security location camera microphone permissions", "privacidade"),
    ("Touch ID e Senha", "windows hello digital pin senha password fingerprint sign-in", "senha"),
    ("Usuários e Grupos", "contas usuários users accounts", "usuarios"),
    ("Contas de Internet", "email e-mail contas internet accounts mail", "contas"),
    ("Game Center", "jogos xbox games", "jogos"),
    ("iCloud", "onedrive nuvem backup cloud", "nuvem"),
    ("Teclado", "repetição teclas digitação teclado de toque touch keyboard tabtip keyboard typing repeat", "teclado"),
    ("Mouse", "rastreamento clique rolagem pointer scroll tracking", "mouse"),
    ("Trackpad", "touchpad gestos gestures", "trackpad"),
    ("Impressoras e Scanners", "imprimir scanner printers print", "impressoras"),
];
/// ajustes e ferramentas do Windows: (pt, en, abre, ícone, apelidos)
const WIN_TOOLS: &[(&str, &str, &str, &str, &str)] = &[
    ("Configurações do Windows", "Windows Settings", "ms-settings:", "", "settings configuracoes ajustes do windows pc settings"),
    ("Gerenciador de Dispositivos", "Device Manager", "devmgmt.msc", "", "devmgmt drivers driver hardware dispositivos devices"),
    ("Adicionar ou remover programas", "Add or remove programs", "ms-settings:appsfeatures", "", "uninstall desinstalar apps aplicativos instalados installed features recursos"),
    ("Programas e Recursos", "Programs and Features", "appwiz.cpl", "", "appwiz uninstall desinstalar programs programas"),
    ("Painel de Controle", "Control Panel", "control.exe", "control.exe", "classic settings painel controle"),
    ("Gerenciamento de Disco", "Disk Management", "diskmgmt.msc", "", "diskmgmt partition particao format formatar drive hd ssd"),
    ("Serviços", "Services", "services.msc", "", "services servicos windows"),
    ("Gerenciamento do Computador", "Computer Management", "compmgmt.msc", "", "compmgmt"),
    ("Visualizador de Eventos", "Event Viewer", "eventvwr.msc", "", "eventvwr logs eventos errors erros"),
    ("Agendador de Tarefas", "Task Scheduler", "taskschd.msc", "", "taskschd scheduled tasks tarefas agendadas"),
    ("Gerenciador de Tarefas do Windows", "Windows Task Manager", "taskmgr.exe", "taskmgr.exe", "task manager taskmgr processos processes"),
    ("Editor do Registro", "Registry Editor", "regedit.exe", "regedit.exe", "regedit registry registro"),
    ("Editor de Política de Grupo", "Edit Group Policy", "gpedit.msc", "", "gpedit local group policy editor politica"),
    ("Configuração do Sistema", "System Configuration", "msconfig.exe", "msconfig.exe", "msconfig boot safe mode modo de seguranca"),
    ("Informações do Sistema", "System Information", "msinfo32.exe", "msinfo32.exe", "msinfo32 specs especificacoes"),
    ("Monitor de Recursos", "Resource Monitor", "resmon.exe", "resmon.exe", "resmon disk cpu network memoria"),
    ("Monitor de Desempenho", "Performance Monitor", "perfmon.exe", "perfmon.exe", "perfmon performance"),
    ("Limpeza de Disco", "Disk Cleanup", "cleanmgr.exe", "cleanmgr.exe", "cleanmgr clean temp limpar"),
    ("Desfragmentar e Otimizar Unidades", "Defragment and Optimize Drives", "dfrgui.exe", "dfrgui.exe", "defrag trim optimize otimizar"),
    ("Diagnóstico de Memória", "Windows Memory Diagnostic", "mdsched.exe", "mdsched.exe", "mdsched ram memory test"),
    ("Diagnóstico do DirectX", "DirectX Diagnostic Tool", "dxdiag.exe", "dxdiag.exe", "dxdiag directx gpu"),
    ("Versão do Windows", "About Windows", "winver.exe", "winver.exe", "winver version versao build"),
    ("Mapa de Caracteres", "Character Map", "charmap.exe", "charmap.exe", "charmap symbols simbolos"),
    ("Propriedades do Sistema", "System Properties", "sysdm.cpl", "", "sysdm advanced avancado computer name nome do computador"),
    ("Variáveis de Ambiente", "Environment Variables", "rundll32.exe|sysdm.cpl,EditEnvironmentVariables", "SystemPropertiesAdvanced.exe", "env path environment variaveis"),
    ("Ponto de Restauração", "System Restore Point", "SystemPropertiesProtection.exe", "SystemPropertiesProtection.exe", "restore restauracao protection protecao"),
    ("Opções de Desempenho", "Performance Options", "SystemPropertiesPerformance.exe", "SystemPropertiesPerformance.exe", "visual effects pagefile memoria virtual efeitos"),
    ("Conexões de Rede", "Network Connections", "ncpa.cpl", "", "ncpa adapter adaptador ethernet ip"),
    ("Painel de Som", "Sound Control Panel", "mmsys.cpl", "", "mmsys playback recording reproducao gravacao audio devices"),
    ("Propriedades do Mouse", "Mouse Properties", "main.cpl", "", "pointer cursor ponteiro mouse"),
    ("Propriedades da Internet", "Internet Options", "inetcpl.cpl", "", "inetcpl internet proxy"),
    ("Data e Hora clássico", "Date and Time control panel", "timedate.cpl", "", "timedate clock relogio"),
    ("Opções de Energia", "Power Options", "powercfg.cpl", "", "powercfg power plan plano de energia"),
    ("Região clássico", "Region control panel", "intl.cpl", "", "intl region format regiao"),
    ("Controladores de Jogo", "Game Controllers", "joy.cpl", "", "joystick controle gamepad calibrate"),
    ("Firewall do Windows", "Windows Firewall", "wf.msc", "", "firewall ports portas defender"),
    ("Dispositivos e Impressoras", "Devices and Printers", "control.exe|printers", "", "printers impressoras devices"),
    ("Conexão de Área de Trabalho Remota", "Remote Desktop Connection", "mstsc.exe", "mstsc.exe", "rdp mstsc remote remoto"),
    ("Recursos do Windows", "Turn Windows features on or off", "OptionalFeatures.exe", "OptionalFeatures.exe", "optional features wsl hyper-v net framework recursos"),
    ("Segurança do Windows", "Windows Security", "windowsdefender:", "", "defender antivirus virus seguranca"),
    ("Windows Update", "Windows Update", "ms-settings:windowsupdate", "", "updates atualizacao atualizar"),
    ("Histórico de atualizações", "Update history", "ms-settings:windowsupdate-history", "", "updates kb atualizacoes"),
    ("Sobre o PC", "About your PC", "ms-settings:about", "", "specs especificacoes rename pc renomear system sistema"),
    ("Configurações de Tela", "Display settings", "ms-settings:display", "", "resolution resolucao scale escala monitor hdr refresh rate hz taxa"),
    ("Tela avançada", "Advanced display", "ms-settings:display-advanced", "", "refresh rate hz taxa de atualizacao monitor"),
    ("Gráficos", "Graphics settings", "ms-settings:display-advancedgraphics", "", "gpu graphics placa de video graficos"),
    ("Luz noturna", "Night light", "ms-settings:nightlight", "", "blue light luz azul"),
    ("Configurações de Som", "Sound settings", "ms-settings:sound", "", "audio volume microphone microfone"),
    ("Misturador de Volume", "Volume mixer", "ms-settings:apps-volume", "", "mixer volume por app audio"),
    ("Notificações do Windows", "Windows notifications", "ms-settings:notifications", "", "notifications avisos toast"),
    ("Energia e Suspensão", "Power and sleep", "ms-settings:powersleep", "", "battery bateria sleep suspender screen off"),
    ("Armazenamento", "Storage settings", "ms-settings:storagesense", "", "storage sense espaco disk space"),
    ("Discos e Volumes", "Disks and volumes", "ms-settings:disksandvolumes", "", "disk ssd drive volume"),
    ("Multitarefa", "Multitasking", "ms-settings:multitasking", "", "snap alt tab virtual desktops"),
    ("Para Desenvolvedores", "For developers", "ms-settings:developers", "", "developer mode desenvolvedor terminal"),
    ("Ativação", "Activation", "ms-settings:activation", "", "license licenca product key chave"),
    ("Solução de Problemas", "Troubleshoot", "ms-settings:troubleshoot", "", "troubleshooter fix corrigir problemas"),
    ("Recuperação", "Recovery", "ms-settings:recovery", "", "reset restaurar advanced startup bios uefi"),
    ("Área de Transferência", "Clipboard settings", "ms-settings:clipboard", "", "clipboard history historico copiar"),
    ("Área de Trabalho Remota", "Remote Desktop settings", "ms-settings:remotedesktop", "", "rdp remote remoto"),
    ("Dispositivos Bluetooth", "Bluetooth devices", "ms-settings:bluetooth", "", "pair parear add device adicionar dispositivo"),
    ("Dispositivos conectados", "Connected devices", "ms-settings:connecteddevices", "", "devices dispositivos"),
    ("Configurações de Impressoras", "Printers and scanners", "ms-settings:printers", "", "printer scanner impressora"),
    ("Configurações do Mouse", "Mouse settings", "ms-settings:mousetouchpad", "", "mouse speed velocidade scroll"),
    ("Configurações do Touchpad", "Touchpad settings", "ms-settings:devices-touchpad", "", "touchpad gestures gestos"),
    ("Digitação", "Typing settings", "ms-settings:typing", "", "keyboard teclado autocorrect"),
    ("Teclado de Toque do Windows", "Windows Touch Keyboard", "touchkeyboard:", "", "touch keyboard teclado de toque tabtip on-screen keyboard"),
    ("Reprodução Automática", "AutoPlay settings", "ms-settings:autoplay", "", "autoplay usb"),
    ("Status da Rede", "Network status", "ms-settings:network-status", "", "internet rede network"),
    ("Configurações de Wi-Fi", "Wi-Fi settings", "ms-settings:network-wifi", "", "wifi wireless rede sem fio"),
    ("Ethernet", "Ethernet settings", "ms-settings:network-ethernet", "", "cabo lan ip dns"),
    ("VPN", "VPN settings", "ms-settings:network-vpn", "", "vpn"),
    ("Proxy", "Proxy settings", "ms-settings:network-proxy", "", "proxy"),
    ("Hotspot Móvel", "Mobile hotspot", "ms-settings:network-mobilehotspot", "", "hotspot roteador compartilhar internet"),
    ("Modo Avião", "Airplane mode", "ms-settings:network-airplanemode", "", "airplane aviao"),
    ("Personalização", "Personalization", "ms-settings:personalization", "", "personalize personalizar theme"),
    ("Plano de Fundo do Windows", "Windows background", "ms-settings:personalization-background", "", "wallpaper papel de parede"),
    ("Cores do Windows", "Windows colors", "ms-settings:colors", "", "dark mode modo escuro accent transparency transparencia"),
    ("Temas do Windows", "Windows themes", "ms-settings:themes", "", "themes temas desktop icons"),
    ("Fontes", "Fonts", "ms-settings:fonts", "", "fonts fontes"),
    ("Aplicativos Padrão", "Default apps", "ms-settings:defaultapps", "", "default browser navegador padrao file association"),
    ("Aplicativos de Inicialização", "Startup apps", "ms-settings:startupapps", "", "startup inicializacao autostart iniciar com o windows"),
    ("Recursos Opcionais", "Optional features", "ms-settings:optionalfeatures", "", "optional features recursos"),
    ("Suas Informações", "Your info", "ms-settings:yourinfo", "", "account conta foto"),
    ("Opções de Entrada", "Sign-in options", "ms-settings:signinoptions", "", "pin password senha hello login"),
    ("Outros Usuários", "Other users", "ms-settings:otherusers", "", "accounts contas family usuario"),
    ("Data e Hora", "Date and time settings", "ms-settings:dateandtime", "", "clock time zone fuso horario relogio"),
    ("Idioma e Região", "Language and region", "ms-settings:regionlanguage", "", "language idioma keyboard layout teclado"),
    ("Modo de Jogo do Windows", "Windows Game Mode", "ms-settings:gaming-gamemode", "", "game mode jogo"),
    ("Barra de Jogo", "Game Bar", "ms-settings:gaming-gamebar", "", "xbox game bar"),
    ("Tamanho do Texto", "Text size", "ms-settings:easeofaccess-display", "", "text size acessibilidade fonte"),
    ("Efeitos Visuais", "Visual effects", "ms-settings:easeofaccess-visualeffects", "", "animations animacoes transparency transparencia"),
    ("Privacidade do Windows", "Windows privacy", "ms-settings:privacy", "", "privacy permissions permissoes"),
    ("Permissão da Câmera", "Camera privacy", "ms-settings:privacy-webcam", "", "camera webcam permission"),
    ("Permissão do Microfone", "Microphone privacy", "ms-settings:privacy-microphone", "", "microphone microfone permission"),
    ("Permissão de Localização", "Location privacy", "ms-settings:privacy-location", "", "location localizacao gps"),
    ("Criptografia do Dispositivo", "Device encryption", "ms-settings:deviceencryption", "", "bitlocker encryption criptografia"),
];
#[derive(Clone)]
struct WinItem {
    pt: String,
    en: String,
    target: String,
    busca: String,
}
/// o que é lido nas threads (apps, ajustes do Windows)
struct Dados {
    apps: Vec<LApp>,
    win_items: Vec<WinItem>,
    win_icone: HashMap<String, String>,
    win_id: HashMap<String, Vec<u8>>,
}
static DADOS: Mutex<Option<Dados>> = Mutex::new(None);
fn with_dados<R>(f: impl FnOnce(&mut Dados) -> R) -> R {
    let mut g = DADOS.lock().unwrap();
    f(g.get_or_insert_with(|| Dados { apps: Vec::new(), win_items: Vec::new(), win_icone: HashMap::new(), win_id: HashMap::new() }))
}
// ---- ícones: chave → pixels; bitmaps da GPU criados ao desenhar
#[derive(Default)]
struct Icon {
    w: u32,
    h: u32,
    px: Vec<u8>,
    loading: bool,
    lowres: bool,
    failed: bool,
    mac: bool,
}
struct IconJob {
    r: Res,
    key: String,
    px: i32,
    /// ícone da grade de Apps: a medida e a chave de quem não tem ícone
    grade: Option<(grade::Medida, String)>,
}
struct Icons {
    map: HashMap<String, Icon>,
    q: VecDeque<IconJob>,
    workers: i32,
}
static ICONS: Mutex<Option<Icons>> = Mutex::new(None);
static ICON_CV: Condvar = Condvar::new();
fn with_icons<R>(f: impl FnOnce(&mut Icons) -> R) -> R {
    let mut g = ICONS.lock().unwrap();
    f(g.get_or_insert_with(|| Icons { map: HashMap::new(), q: VecDeque::new(), workers: 0 }))
}
/// o estado da tela (só da thread da interface)
struct S {
    wnd: HWND,
    back: HWND,
    glass: bool,
    open: bool,
    visible: bool,
    w: f32,
    field_h: f32,
    card_h: f32,
    win_h: f32,
    /// the tallest the list can be on this monitor
    list_max: f32,
    circ_gap: f32,
    gg_gap: f32,
    h: f32,
    sel_top: f32,
    sel_bot: f32,
    scroll_now: f32,
    key_nav: bool,
    panel_in_at: f64,
    open_at: f64,
    close_at: f64,
    last_frame: f64,
    frame_active: bool,
    s: ui::GpuSurface,
    tf: Option<[IDWriteTextFormat; 7]>,
    query: String,
    sel_all: bool,
    caret_on: bool,
    /// cursor e seleção dentro do campo
    cur: crate::spot_cursor::Cursor,
    /// o mouse está selecionando texto
    arrasta_texto: bool,
    /// onde o texto do campo começa (coordenadas da janela) e a fonte dele
    campo_x: f32,
    campo_tf: Option<IDWriteTextFormat>,
    closed_at: u32,
    prev_fg: HWND,
    regrabs: i32,
    res: Vec<Res>,
    rows: Vec<Row>,
    sel: i32,
    scroll: f32,
    /// rolagem da roda em andamento: (alvo, o valor que o passo escreveu por último). GitHub #5: a roda pulava
    /// 72 pt de uma vez e a grade de Apps (o Launchpad do Tahoe) parecia travar; agora anda até o alvo a cada quadro
    rola: Option<(f32, f32)>,
    files: Vec<Res>,
    calc: String,
    sugg: Vec<String>,
    sugg_for: String,
    more: BTreeSet<i32>,
    can_more: BTreeSet<i32>,
    mode: i32,
    chip: i32,
    pill: f32,
    list_in: f64,
    apps_list: bool,
    chip_r: Vec<RectF>,
    more_r: RectF,
    mic_r: RectF,
    edit: bool,
    edit_at: f64,
    press: i32,
    press_was_sel: bool,
    dragging: bool,
    down_pt: Ponto,
    drag_pt: Ponto,
    cell_at: HashMap<String, Ponto>,
    fpress: i32,
    file_drag: bool,
    reveal: bool,
    sp_hover: Ponto,
    sp_luz: vidro::LuzSegue,
    reveal_at: f64,
    broken: u32,
    fundo_lum: f32,
    bmps: HashMap<String, Option<ID2D1Bitmap>>,
    bmp_rt: usize,
    uploads: i32,
    upload_frame: f64,
    /// ícones da grade que faltavam num quadro já mostrado, e quando cada um chegou (aparecem aos poucos)
    falta: BTreeSet<String>,
    chegou: HashMap<String, f64>,
    /// o último desenho foi dentro do vidro: abrindo e fechando, só a escala e a opacidade dele mudam
    no_vidro: bool,
    /// o último passo mexeu no conteúdo (e não só na abertura)
    mexeu: bool,
    comp: Composicao,
    shown_sel: i32,
    shown_rows: usize,
    /// modo foto: onde o Spotlight estaria (px de tela)
    foto: Option<(f32, f32)>,
    /// atalho de palavra-chave ativo ("kl" + Tab: encerrar processo; os outros em Ajustes > Spotlight)
    kw: Option<palavras::Atalho>,
    /// modo encerrar: (pids, detalhe original) de cada resultado, pelo índice em res
    kill: Vec<(Vec<u32>, String)>,
    /// resultado armado pelo primeiro Enter (o segundo encerra); -1 = nenhum
    kill_armed: i32,
    /// cache curto da lista de processos enquanto o usuário digita no modo `kl`
    kill_procs: Vec<Proc>,
    kill_procs_at: f64,
    /// histórico recente de buscas nesta sessão (Alt+↑/↓)
    history: Vec<String>,
    hist_idx: Option<usize>,
    hist_draft: String,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S {
        wnd: HWND::default(),
        back: HWND::default(),
        glass: false,
        open: false,
        visible: false,
        w: 720.0,
        field_h: 60.0,
        card_h: 66.0,
        win_h: 60.0 + 1.0 + MAX_LIST_H,
        list_max: MAX_LIST_H,
        circ_gap: 12.0,
        gg_gap: 0.0,
        h: 60.0,
        sel_top: -1.0,
        sel_bot: -1.0,
        scroll_now: 0.0,
        key_nav: false,
        panel_in_at: -1e9,
        open_at: 0.0,
        close_at: 0.0,
        last_frame: 0.0,
        frame_active: false,
        s: ui::GpuSurface::default(),
        tf: None,
        query: String::new(),
        sel_all: false,
        caret_on: true,
        cur: Default::default(),
        arrasta_texto: false,
        campo_x: 0.0,
        campo_tf: None,
        closed_at: 0,
        prev_fg: HWND::default(),
        regrabs: 0,
        res: Vec::new(),
        rows: Vec::new(),
        sel: -1,
        scroll: 0.0,
        rola: None,
        files: Vec::new(),
        calc: String::new(),
        sugg: Vec::new(),
        sugg_for: String::new(),
        more: BTreeSet::new(),
        can_more: BTreeSet::new(),
        mode: 0,
        chip: 0,
        pill: -1.0,
        list_in: 0.0,
        apps_list: false,
        chip_r: Vec::new(),
        more_r: rf(0.0, 0.0, 0.0, 0.0),
        mic_r: rf(0.0, 0.0, 0.0, 0.0),
        edit: false,
        edit_at: 0.0,
        press: -1,
        press_was_sel: false,
        dragging: false,
        down_pt: pt(0.0, 0.0),
        drag_pt: pt(0.0, 0.0),
        cell_at: HashMap::new(),
        fpress: -1,
        file_drag: false,
        reveal: false,
        sp_hover: pt(-1.0, -1.0),
        sp_luz: vidro::LuzSegue::default(),
        reveal_at: -1e9,
        broken: 0,
        fundo_lum: 0.0,
        bmps: HashMap::new(),
        bmp_rt: 0,
        uploads: 0,
        upload_frame: 0.0,
        falta: BTreeSet::new(),
        chegou: HashMap::new(),
        no_vidro: false,
        mexeu: true,
        comp: Composicao::default(),
        shown_sel: -2,
        shown_rows: 0,
        foto: None,
        kw: None,
        kill: Vec::new(),
        kill_armed: -1,
        kill_procs: Vec::new(),
        kill_procs_at: 0.0,
        history: Vec::new(),
        hist_idx: None,
        hist_draft: String::new(),
    })
}
static GEN: AtomicI32 = AtomicI32::new(0);
static WND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
fn post(m: u32, w: usize, l: isize) -> bool {
    let h = WND.load(Ordering::Relaxed);
    h != 0 && unsafe { PostMessageW(HWND(h as *mut c_void), m, WPARAM(w), LPARAM(l)).is_ok() }
}
const TF_FIELD: usize = 0;
const TF_ROW: usize = 1;
const TF_HEAD: usize = 2;
const TF_TITLE: usize = 3;
const TF_SUB: usize = 4;
const TF_CELL: usize = 5;
const TF_CHIP: usize = 6;
fn tf(i: usize) -> IDWriteTextFormat {
    s().tf.as_ref().unwrap()[i].clone()
}
fn metricas() {
    let st = s();
    let t = liquid::on();
    st.w = if t {
        if st.mode == 1 {
            764.0
        } else {
            640.0
        }
    } else {
        720.0
    };
    st.field_h = if t { 56.0 } else { 60.0 };
    st.card_h = if t { 57.0 } else { 66.0 };
    st.circ_gap = if t { 8.0 } else { 12.0 };
    st.gg_gap = 0.0;
    if t && liquid::golden() {
        st.w = if st.mode == 1 { 842.0 } else { GG_BAR_W };
        st.field_h = 85.0;
        st.card_h = 63.5;
        st.gg_gap = 11.0;
    }
    if liquid::leopard() {
        st.w = 380.0;
        st.field_h = 34.0;
        st.card_h = 20.0;
    }
    let head = st.field_h + 1.0 + st.gg_gap;
    st.list_max = if st.foto.is_some() { MAX_LIST_H } else { list_height_that_fits(free_height(), head) };
    st.win_h = head + st.list_max;
}
/// the height, in points, between the menu bar and the Dock on the monitor where the panel opens (the one of the pointer)
fn free_height() -> f32 {
    unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let hm = MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(hm, &mut mi).as_bool() {
            return f32::MAX;
        }
        (mi.rcWork.bottom - mi.rcWork.top) as f32 / ui::scale_mon(hm)
    }
}
// ---- texto
/// sem acentos, para "configuracoes" achar "Configurações"
pub fn fold(t: &str) -> String {
    smart::fold(t)
}
fn eh_win(target: &str) -> bool {
    target.starts_with(WIN_PREFIXO)
}
fn nome_win() -> String {
    tr_pick("Configurações do Windows", "Windows Settings")
}
/// todas as palavras digitadas começam alguma palavra do ajuste, em qualquer ordem ("or", "de" e afins não contam)
fn palavras_casam(busca: &str, q: &str) -> bool {
    if q.chars().count() < 3 {
        return false;
    }
    let mut alguma = false;
    for p in q.split(' ').filter(|p| !p.is_empty()) {
        if ["or", "and", "the", "to", "of", "de", "do", "da", "ou", "e", "&"].contains(&p) {
            continue;
        }
        alguma = true;
        let mut ok = false;
        let mut from = 0;
        while let Some(k) = busca[from..].find(p) {
            let at = from + k;
            if at == 0 || !busca[..at].chars().last().is_some_and(|c| c.is_alphanumeric()) {
                ok = true;
                break;
            }
            from = at + p.len();
        }
        if !ok {
            return false;
        }
    }
    alguma
}
/// atalhos que não são apps (desinstaladores, manuais, sites)
fn skip(n: &str, parsing: &str) -> bool {
    let l = n.to_lowercase();
    if ["remover ", "readme", "leia-me", "read me", "website", "manual", "documentation", "documentação", "release notes", "license", "licença"].iter().any(|w| l.contains(w)) {
        return true;
    }
    // desinstalador se reconhece pelo alvo do atalho: pelo nome, "Revo Uninstaller" (o app) sumia da busca
    apps::atalho_desinstalador(n, parsing)
}
// ---- o que o usuário mais usa (spotlight-uso.txt + UserAssist)
#[derive(Clone, Default)]
struct Learned {
    opens: i32,
    last: i64,
    queries: Vec<String>,
}
static LEARN: Mutex<BTreeMap<String, Learned>> = Mutex::new(BTreeMap::new());
const MAX_QUERIES: usize = 8;
fn learn_file() -> String {
    menubar::known_folder(&FOLDERID_RoamingAppData) + "\\Shell\\spotlight-uso.txt"
}
fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}
/// substitui o que está na memória; cada app guarda no máximo 8 textos diferentes (um arquivo inchado é consertado)
fn load_learned() {
    let Ok(b) = std::fs::read(learn_file()) else { return };
    let txt = String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b)).into_owned();
    let mut got = BTreeMap::new();
    let mut repaired = false;
    for line in txt.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 3 || f[0].is_empty() {
            continue;
        }
        let mut qs: Vec<String> = Vec::new();
        for q in &f[3..] {
            if q.is_empty() || q.chars().count() > 256 || qs.len() >= MAX_QUERIES || qs.iter().any(|x| x == q) {
                repaired |= !q.is_empty();
                continue;
            }
            qs.push(q.to_string());
        }
        got.insert(f[0].to_string(), Learned { opens: f[1].parse().unwrap_or(0), last: f[2].parse().unwrap_or(0), queries: qs });
    }
    *LEARN.lock().unwrap() = got;
    if repaired {
        save_learned();
        log!("spotlight: spotlight-uso.txt consertado (textos repetidos de versões antigas)");
    }
}
fn save_learned() {
    if shell::foto() {
        return;
    }
    static GRAVANDO: Mutex<()> = Mutex::new(());
    let _g = GRAVANDO.lock().unwrap();
    let file = learn_file();
    let tmp = format!("{file}.tmp");
    let mut out = String::from("\u{FEFF}");
    for (t, l) in LEARN.lock().unwrap().iter() {
        out += &format!("{t}\t{}\t{}", l.opens, l.last);
        for q in l.queries.iter().take(MAX_QUERIES) {
            out += &format!("\t{q}");
        }
        out.push('\n');
    }
    if std::fs::write(&tmp, out.as_bytes()).is_ok() && std::fs::rename(&tmp, &file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}
/// abriu `target` depois de digitar `q` (já sem acento); o mesmo texto não fica "ensinado" para dois apps
fn learn(target: &str, q: &str) {
    {
        let mut m = LEARN.lock().unwrap();
        let l = m.entry(target.into()).or_default();
        l.opens += 1;
        l.last = now_secs();
        if !q.is_empty() {
            l.queries.retain(|x| x != q);
            l.queries.insert(0, q.into());
            l.queries.truncate(MAX_QUERIES);
        }
        for (t, o) in m.iter_mut() {
            if t != target {
                o.queries.retain(|x| x != q);
            }
        }
    }
    save_learned();
}
/// bônus de quem casa: uso geral (até +30) e texto já usado para abrir este app (+60)
fn learned_bonus(a: &LApp, q: &str) -> i32 {
    let mut bonus = 30.min((7.0 * (1.0 + a.usage as f64).log2()).round() as i32);
    if let Some(l) = LEARN.lock().unwrap().get(&a.parsing) {
        if l.queries.iter().any(|lq| lq.starts_with(q) || (q.len() >= lq.len() && q.starts_with(lq.as_str()))) {
            bonus += 60;
        }
        if now_secs() - l.last < 3 * 86400 {
            bonus += 8;
        }
    }
    bonus
}
/// Campos usados pela busca, na ordem do Dock. Não copiar ícones nem janelas.
struct DockEntry<'a> {
    id: String,
    exe: String,
    launch: String,
    name: &'a str,
    bonus: i32,
}

impl<'a> DockEntry<'a> {
    fn new(d: &'a apps::App, now: u32) -> Self {
        let recent = d.last_active != 0 && now.wrapping_sub(d.last_active) < 24 * 3600 * 1000;
        Self {
            id: d.id.to_lowercase(),
            exe: d.exe.to_lowercase(),
            launch: d.launch.to_lowercase(),
            name: &d.name,
            bonus: 20 * i32::from(d.pinned) + 12 * i32::from(!d.wins.is_empty()) + 6 * i32::from(recent),
        }
    }

    fn matches(&self, parsing: &str, file: &str, name: &str) -> bool {
        self.id == parsing
            || self.id.strip_prefix("aumid:") == Some(parsing)
            || self.launch.strip_prefix("shell:appsfolder\\") == Some(parsing)
            || (file.len() > 4 && self.exe.ends_with(file))
            || self.name.eq_ignore_ascii_case(name)
    }
}

fn apply_dock_bonus(results: &mut [Res], dock: &[apps::App], now: u32) {
    if results.is_empty() || dock.is_empty() {
        return;
    }
    // Normalizar só até a primeira correspondência e reaproveitar esse prefixo
    // nos próximos resultados. Não manter dados entre buscas.
    let mut entries = Vec::with_capacity(dock.len());
    for r in results {
        let p = r.target.to_lowercase();
        let file = p.rsplit(['\\', '/']).next().unwrap_or("");
        for (i, d) in dock.iter().enumerate() {
            if i == entries.len() {
                entries.push(DockEntry::new(d, now));
            }
            if entries[i].matches(&p, file, &r.name) {
                r.score += entries[i].bonus;
                break; // vale o primeiro mesmo se o bônus dele for zero
            }
        }
    }
}

#[cfg(test)]
mod dock_bonus_tests {
    use super::*;

    #[test]
    fn matches_dock_identifiers_and_keeps_the_first_match() {
        let d = apps::App {
            id: "AUMID:Pkg!App".into(),
            launch: "Shell:AppsFolder\\Store!App".into(),
            exe: "C:\\Apps\\Éditeur.exe".into(),
            name: "Editor".into(),
            pinned: true,
            wins: vec![apps::AppWin::default()],
            last_active: u32::MAX - 10,
            ..Default::default()
        };
        let mut results: Vec<_> = ["pkg!app", "AUMID:PKG!APP", "Store!App", "D:/Tools/ÉDITEUR.EXE", ".exe"]
            .iter().map(|p| res(Kind::App, "Other", p, "", 10)).collect();
        results.push(res(Kind::App, "EDITOR", "other", "", 10));
        let first = apps::App { name: "Editor".into(), ..Default::default() };
        apply_dock_bonus(&mut results, &[first, d], 5);
        assert_eq!(results.iter().map(|r| r.score).collect::<Vec<_>>(), [48, 48, 48, 48, 10, 10]);
    }

    #[test]
    fn recent_bonus_expires_after_one_day() {
        let d = apps::App { last_active: 1, ..Default::default() };
        assert_eq!(DockEntry::new(&d, 86_400_000).bonus, 6);
        assert_eq!(DockEntry::new(&d, 86_400_001).bonus, 0);
    }
}
/// UserAssist: contagem de aberturas de cada programa/atalho/app da loja (nomes em ROT13), mantida pelo Windows
fn user_assist_counts() -> HashMap<String, i32> {
    let mut out: HashMap<String, i32> = HashMap::new();
    for g in ["{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}", "{F4E57C4B-2036-45F0-A9AB-443BCFE33D9F}"] {
        let path = wz(&format!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\UserAssist\\{g}\\Count"));
        unsafe {
            let mut k = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, pc(&path), 0, KEY_READ, &mut k).is_err() {
                continue;
            }
            for i in 0.. {
                let mut name = [0u16; 1024];
                let mut nl = 1024u32;
                let mut data = [0u8; 128];
                let mut dl = data.len() as u32;
                let r = RegEnumValueW(k, i, PWSTR(name.as_mut_ptr()), &mut nl, None, None, Some(data.as_mut_ptr()), Some(&mut dl));
                if r == ERROR_NO_MORE_ITEMS {
                    break;
                }
                if r.is_err() || dl < 8 {
                    continue;
                }
                let n: String = String::from_utf16_lossy(&name[..nl as usize])
                    .chars()
                    .map(|c| match c {
                        'a'..='z' => (((c as u8 - b'a' + 13) % 26) + b'a') as char,
                        'A'..='Z' => (((c as u8 - b'A' + 13) % 26) + b'A') as char,
                        _ => c,
                    })
                    .collect();
                let count = i32::from_le_bytes([data[4], data[5], data[6], data[7]]);
                if count <= 0 || count > 100000 {
                    continue;
                }
                let key = n.to_lowercase();
                *out.entry(key.clone()).or_insert(0) += count;
                if let Some(f) = key.rsplit(['\\', '/']).next() {
                    if f != key {
                        *out.entry(f.to_string()).or_insert(0) += count;
                    }
                }
            }
            let _ = RegCloseKey(k);
        }
    }
    out
}
/// na thread do LoadApps, uma vez: listar o Painel de Controle leva ~1 s
fn load_win_items() {
    static FEITO: AtomicBool = AtomicBool::new(false);
    if FEITO.swap(true, Ordering::Relaxed) {
        return;
    }
    let mut v: Vec<WinItem> = Vec::new();
    let mut icones = HashMap::new();
    let mut ids = HashMap::new();
    let mut nomes: BTreeSet<String> = BTreeSet::new();
    let cfg = "shell:AppsFolder\\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel";
    let (mut sys, mut win) = ([0u16; 260], [0u16; 260]);
    unsafe {
        comum::windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut sys));
        comum::windows::Win32::System::SystemInformation::GetWindowsDirectoryW(Some(&mut win));
    }
    let (sys, win) = (from_w(&sys), from_w(&win));
    let acha = |f: &str| [&sys, &win].iter().map(|d| format!("{d}\\{f}")).find(|p| std::path::Path::new(p).exists()).unwrap_or_default();
    for t in WIN_TOOLS {
        let mut abre = t.2.to_string();
        let mut icone = String::new();
        if !abre.contains(':') {
            let (arq_n, resto) = abre.split_once('|').map(|(a, b)| (a.to_string(), format!("|{b}"))).unwrap_or((abre.clone(), String::new()));
            let arq = acha(&arq_n);
            if arq.is_empty() {
                continue; // não existe nesta edição (gpedit no Home)
            }
            abre = arq.clone() + &resto;
            icone = if t.3.is_empty() { arq } else { acha(t.3) };
        }
        if icone.is_empty() {
            icone = cfg.into();
        }
        let w = WinItem { pt: t.0.into(), en: t.1.into(), target: format!("{WIN_PREFIXO}{abre}"), busca: fold(&format!("{} {} {}", t.0, t.1, t.4)) };
        nomes.insert(fold(&w.pt));
        nomes.insert(fold(&w.en));
        icones.insert(w.target.clone(), icone);
        v.push(w);
    }
    let fixos = v.len();
    // todas as tarefas do Painel de Controle ("Todas as Tarefas")
    unsafe {
        if let Ok(pasta) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:::{ED7BA470-8E54-465E-825C-99712043E01C}"), None) {
            if let Ok(en) = pasta.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) {
                let mut it = [None];
                while en.Next(&mut it, None).is_ok() {
                    let Some(item) = it[0].take() else { break };
                    let (Ok(nome), Ok(parse)) = (item.GetDisplayName(SIGDN_NORMALDISPLAY), item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)) else { continue };
                    let (n, p) = (from_w(nome.as_wide()), from_w(parse.as_wide()));
                    CoTaskMemFree(Some(nome.0 as *const c_void));
                    CoTaskMemFree(Some(parse.0 as *const c_void));
                    if let Ok(id) = SHGetIDListFromObject(&item) {
                        if !id.is_null() && nomes.insert(fold(&n)) {
                            let size = ILGetSize(Some(id)) as usize;
                            let w = WinItem { pt: n.clone(), en: n.clone(), target: format!("{WIN_PREFIXO}{p}"), busca: fold(&n) };
                            ids.insert(w.target.clone(), std::slice::from_raw_parts(id as *const u8, size).to_vec());
                            v.push(w);
                        }
                        CoTaskMemFree(Some(id as *const c_void));
                    }
                }
            }
        }
    }
    let total = v.len();
    with_dados(|d| {
        d.win_items = v;
        d.win_icone = icones;
        d.win_id = ids;
    });
    log!("spotlight: {total} ajustes do Windows ({fixos} fixos, {} do Painel de Controle)", total - fixos);
}
/// abre numa thread: com o disco ocupado o ShellExecute segurava a interface
fn abre_win(target: &str) {
    if shell::foto() {
        return;
    }
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let bytes = with_dados(|d| d.win_id.get(target).cloned()).unwrap_or_default();
    let t = target[WIN_PREFIXO.len()..].to_string();
    if t == "touchkeyboard:" {
        std::thread::spawn(|| {
            comum::touch_keyboard::toggle();
        });
        return;
    }
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let (arq, args) = t.split_once('|').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((t.clone(), String::new()));
        let (aw, gw) = (wz(&arq), wz(&args));
        let mut se = SHELLEXECUTEINFOW { cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC, nShow: SW_SHOWNORMAL.0, ..Default::default() };
        if !bytes.is_empty() {
            se.fMask |= SEE_MASK_IDLIST;
            se.lpIDList = bytes.as_ptr() as *mut c_void;
        } else {
            se.lpFile = pc(&aw);
            if !args.is_empty() {
                se.lpParameters = pc(&gw);
            }
        }
        if ShellExecuteExW(&mut se).is_err() {
            log!("spotlight: ajuste do Windows não abriu: {t}");
        }
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
/// os nossos apps entram sempre (pelo .exe), com apelidos em português e inglês
const OWN: &[(&str, &str, &str)] = &[
    (nomes::EXE_SETTINGS, "Ajustes do Sistema", "ajustes settings system settings configuracoes preferencias opcoes painel de controle"),
    (nomes::EXE_FINDER, "Finder", "arquivos explorador explorer pastas files gerenciador de arquivos"),
    (nomes::EXE_MONITOR, "Monitor de Atividade", "activity monitor gerenciador de tarefas task manager processos"),
    (nomes::EXE_TERMINAL, "Terminal", "prompt cmd powershell console linha de comando"),
    (nomes::EXE_NOTES, "Notas", "notes anotacoes bloco"),
    (nomes::EXE_CALCULATOR, "Calculadora", "calculator calc"),
    (nomes::EXE_SCREENSHOT, "Captura de Tela", "screenshot print captura recorte snipping"),
    (nomes::EXE_PREVIEW, "Pré-Visualização", "preview visualizador fotos imagens pdf leitor"),
    (nomes::EXE_ARCHIVE, "Utilitário de Arquivamento", "archive utility zip 7z tar gzip rar compactar expandir"),
    (nomes::EXE_REMINDERS, "Lembretes", "reminders tarefas todo afazeres lista"),
    (nomes::EXE_CALENDAR, "Calendário", "calendar agenda eventos compromissos"),
    (nomes::EXE_TEXTEDIT, "TextEdit", "editor de texto bloco de notas notepad wordpad rtf documento"),
    (nomes::EXE_CLOCK, "Relógio", "clock alarme alarm cronometro stopwatch timer temporizador relogio mundial"),
    (nomes::EXE_WEATHER, "Clima", "weather tempo previsao temperatura chuva"),
    (nomes::EXE_SAFARI, "Safari", "safari browser navegador internet web chrome edge sites pesquisar"),
    (nomes::EXE_APPSTORE, "App Store", "app store loja microsoft store apps instalar baixar atualizar install download update winget"),
    (nomes::EXE_MAPS, "Mapas", "maps apple maps mapa rotas direcoes endereco gps satelite navegacao trajeto"),
    (nomes::EXE_CONTACTS, "Contatos", "contacts agenda telefones pessoas vcard"),
    (nomes::EXE_PHOTOS, "Fotos", "photos imagens galeria fotografias"),
    (nomes::EXE_PHOTOBOOTH, "Photo Booth", "photo booth camera webcam selfie foto tirar video gravar"),
    (nomes::EXE_QUICKTIME, "QuickTime Player", "quicktime video filme player assistir mp4 mov"),
    (nomes::EXE_MUSIC, "Música", "music musicas player mp3 album artista tocar"),
    (nomes::EXE_TIMEMACHINE, "Time Machine", "backup historico de arquivos copia de seguranca restaurar"),
];
static APPS_AT: AtomicU64 = AtomicU64::new(0);
fn load_apps() {
    let mut found: Vec<LApp> = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None) {
            if let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) {
                let mut it = [None];
                while en.Next(&mut it, None).is_ok() {
                    let Some(item) = it[0].take() else { break };
                    let (Ok(name), Ok(parse)) = (item.GetDisplayName(SIGDN_NORMALDISPLAY), item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)) else { continue };
                    let (n, p) = (from_w(name.as_wide()), from_w(parse.as_wide()));
                    let n = launchpad::nome_apps_folder(n, &p);
                    CoTaskMemFree(Some(name.0 as *const c_void));
                    CoTaskMemFree(Some(parse.0 as *const c_void));
                    // atalho do Menu Iniciar para um programa que não existe mais: fica de fora
                    let quebrado = p.as_bytes().get(1) == Some(&b':') && p.as_bytes().get(2) == Some(&b'\\') && !std::path::Path::new(&p).exists();
                    if !skip(&n, &p) && !quebrado {
                        found.push(LApp { lower: fold(&n), name: n, parsing: p, ..Default::default() });
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| a.lower.cmp(&b.lower));
    found.dedup_by(|a, b| a.lower == b.lower);
    let dir = shell::dir();
    for (exe, name, words) in OWN {
        if *exe == nomes::EXE_ARCHIVE && shell::setting("arquivador_padrao", "0") != "1" {
            continue; // o Utilitário de Arquivamento é opcional (Ajustes > Geral > Apps Padrão)
        }
        let exe = format!("{dir}\\{exe}");
        if !std::path::Path::new(&exe).exists() {
            continue;
        }
        let le = exe.to_lowercase();
        let nm = tr(name);
        // o app do Windows com o mesmo nome (Relógio) sai: ficava duas vezes no Apps (Discord, Saar)
        let ln = fold(&nm);
        found.retain(|a| a.parsing.to_lowercase() != le && a.lower != ln);
        found.push(LApp { lower: fold(&nm), name: nm, parsing: exe, words: fold(&format!("{words} {name}")), ..Default::default() });
    }
    let selfp = format!("{dir}\\{}", nomes::EXE_SHELL).to_lowercase();
    found.retain(|a| a.parsing.to_lowercase() != selfp && a.name != "WacOS");
    // abrir a Calculadora do Windows já abre a nossa (shell::open_calculator): as duas na lista eram a mesma, repetida.
    // Com calculadora_padrao=0 (Apps Padrão) o usuário escolheu a do Windows: as duas ficam
    if shell::setting("calculadora_padrao", "1") != "0" && std::path::Path::new(&format!("{dir}\\{}", nomes::EXE_CALCULATOR)).exists() {
        found.retain(|a| !a.parsing.to_lowercase().contains("microsoft.windowscalculator"));
    }
    load_learned();
    let ua = user_assist_counts();
    {
        let lr = LEARN.lock().unwrap();
        for a in found.iter_mut() {
            let k = a.parsing.to_lowercase();
            let mut u = ua.get(&k).copied().unwrap_or(0);
            if u == 0 {
                if let Some(f) = k.rsplit(['\\', '/']).next() {
                    u = ua.get(f).copied().unwrap_or(0);
                }
            }
            if u == 0 {
                u = ua.get(&format!("{}.lnk", a.name.to_lowercase())).copied().unwrap_or(0);
            }
            if let Some(l) = lr.get(&a.parsing) {
                u += l.opens * 3; // o que abre pelo Spotlight conta mais
            }
            a.usage = u;
        }
    }
    with_dados(|d| d.apps = found);
    APPS_AT.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
    post(WM_SP_APPS, 0, 0);
    load_win_items();
    unsafe { CoUninitialize() };
    post(WM_SP_APPS, 0, 0);
}
static APPS_SCANNING: AtomicBool = AtomicBool::new(false);
static APPS_AGAIN: AtomicBool = AtomicBool::new(false);
fn scan_apps() {
    APPS_AGAIN.store(true, Ordering::Relaxed);
    if shell::foto() {
        APPS_AGAIN.store(false, Ordering::Relaxed);
        load_apps();
        return;
    }
    if APPS_SCANNING.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        while APPS_AGAIN.swap(false, Ordering::Relaxed) {
            load_apps();
        }
        APPS_SCANNING.store(false, Ordering::Relaxed);
    });
}
// ---- calculadora, conversões e expressões inteligentes
fn calculate(q: &str) -> Option<String> {
    smart::eval_math(q)
}
// ---- arquivos
fn kind_of(path: &str, dir: bool) -> Kind {
    if dir {
        return Kind::Folder;
    }
    let e = path.rsplit('.').next().unwrap_or("").to_lowercase();
    if ["pdf", "doc", "docx", "txt", "rtf", "odt", "xls", "xlsx", "csv", "ppt", "pptx", "md", "pages", "key", "numbers"].contains(&e.as_str()) {
        Kind::Doc
    } else if ["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "tif", "tiff", "svg", "psd"].contains(&e.as_str()) {
        Kind::Image
    } else if ["mp3", "wav", "flac", "aac", "m4a", "ogg", "mp4", "mov", "mkv", "avi", "webm", "als", "flp", "cpr"].contains(&e.as_str()) {
        Kind::Media
    } else {
        Kind::Other
    }
}
/// Com o índice próprio pronto (indice.rs): tudo na memória, milissegundos. Sem ele (abrindo): o do Windows Search por
/// ADO, como no C++ (só pelo nome, os mais usados recentemente primeiro). Sem nenhum dos dois (modo foto, serviço parado)
/// a busca anda pelas pastas do usuário (Mesa, Documentos, Downloads, Imagens, Músicas, Vídeos) até 3 níveis, pelo nome
fn search_files(gen: i32, q: String) {
    let fq = fold(&q);
    let mut out: Vec<Res> = Vec::new();
    if indice::ready() {
        let mut hits = Vec::new();
        indice::search(&fq, 60, || gen != GEN.load(Ordering::Relaxed), &mut hits);
        for h in hits {
            if h.name.to_lowercase().ends_with(".lnk") {
                continue; // atalhos: os apps já aparecem
            }
            let detail = h.path.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or_default();
            out.push(Res { kind: kind_of(&h.path, h.dir), name: h.name, target: h.path, detail, score: h.score });
        }
        let b = Box::into_raw(Box::new(out));
        if gen != GEN.load(Ordering::Relaxed) || !post(WM_SP_FILES, gen as usize, b as isize) {
            unsafe { drop(Box::from_raw(b)) };
        }
        return;
    }
    let mut scorer = smart::Scorer::new(&fq);
    if !shell::foto() {
        // índice ainda sendo feito: o do Windows Search
        let sql = format!("SELECT TOP 60 System.ItemUrl, System.ItemNameDisplay FROM SystemIndex WHERE System.FileName LIKE '%{}%' AND System.FileExtension <> '.lnk' ORDER BY System.DateModified DESC", comum::ado::like_escape(&q));
        let mut achou = Vec::new();
        let r = comum::ado::consulta(&sql, &mut |p: &str| {
            let low = p.to_lowercase();
            if !low.contains("\\appdata\\") && !low.contains("\\$recycle.bin") {
                if let Ok(md) = std::fs::metadata(p) {
                    let name = p.rsplit('\\').next().unwrap_or(p).to_string();
                    let detail = p.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or_default();
                    achou.push(Res { kind: kind_of(p, md.is_dir()), score: scorer.score(&name), name, target: p.to_string(), detail });
                }
            }
            gen == GEN.load(Ordering::Relaxed)
        });
        if r.is_ok() {
            achou.sort_by(|a, b| b.score.cmp(&a.score));
            let b = Box::into_raw(Box::new(achou));
            if gen != GEN.load(Ordering::Relaxed) || !post(WM_SP_FILES, gen as usize, b as isize) {
                unsafe { drop(Box::from_raw(b)) };
            }
            return;
        }
    }
    let dirs = [&FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Downloads, &FOLDERID_Pictures, &FOLDERID_Music, &FOLDERID_Videos];
    let mut stack: Vec<(String, i32)> = dirs.iter().map(|id| (menubar::known_folder(id), 0)).filter(|d| !d.0.is_empty()).collect();
    let mut visitados = 0;
    while let Some((d, depth)) = stack.pop() {
        if gen != GEN.load(Ordering::Relaxed) || out.len() >= 60 || visitados > 20000 {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            visitados += 1;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let path = format!("{d}\\{name}");
            let sc = scorer.score(&name);
            if sc > 0 && !name.to_lowercase().ends_with(".lnk") {
                out.push(Res { kind: kind_of(&path, is_dir), name, target: path.clone(), detail: d.clone(), score: sc });
            }
            if is_dir && depth < 3 {
                stack.push((path, depth + 1));
            }
        }
    }
    out.sort_by(|a, b| b.score.cmp(&a.score));
    out.truncate(60);
    if gen != GEN.load(Ordering::Relaxed) {
        return;
    }
    if shell::foto() {
        s().files = out;
        return;
    }
    let b = Box::into_raw(Box::new(out));
    if !post(WM_SP_FILES, gen as usize, b as isize) {
        unsafe { drop(Box::from_raw(b)) };
    }
}
// ---- ícones (uma fila e duas threads fixas; os mais recentes primeiro)
fn icon_key(r: &Res) -> String {
    match r.kind {
        Kind::App => format!("app:{}:{}", ui::icon_style_key(), r.target),
        Kind::Setting => {
            if eh_win(&r.target) {
                r.target.clone()
            } else {
                "ajustes".into()
            }
        }
        Kind::Calc => "calc".into(),
        Kind::Web => "web".into(),
        Kind::Ai => "siri".into(),
        Kind::Timer => "timer".into(),
        _ => format!("file:{}", r.target),
    }
}
/// moldura do Windows em volta de um ícone pequeno ampliado (borda opaca, faixa transparente por dentro)
fn framed(sz: u32, px: &[u8]) -> bool {
    // ícone que não é quadrado (largura sz, altura maior ou menor): o índice passava do fim do buffer e o Shell caía
    // no meio da indexação (issues #575, #551, #541; "len 263168, index 263179" num ícone 256x257)
    if sz < 40 || px.len() < (sz as usize) * (sz as usize) * 4 {
        return false;
    }
    let a = |x: u32, y: u32| px[((y * sz + x) * 4 + 3) as usize];
    let (mut edge, mut inn, mut n) = (0i32, 0i32, 0i32);
    let k = sz / 8;
    for i in 2..sz - 2 {
        n += 1;
        edge += (a(i, 0) > 24 || a(i, 1) > 24) as i32 + (a(i, sz - 1) > 24 || a(i, sz - 2) > 24) as i32 + (a(0, i) > 24 || a(1, i) > 24) as i32 + (a(sz - 1, i) > 24 || a(sz - 2, i) > 24) as i32;
        if i > k && i + k < sz {
            inn += (a(i, k) < 24) as i32 + (a(i, sz - 1 - k) < 24) as i32 + (a(k, i) < 24) as i32 + (a(sz - 1 - k, i) < 24) as i32;
        }
    }
    edge as f32 > n as f32 * 4.0 * 0.85 && inn as f32 > (n - 2 * k as i32) as f32 * 4.0 * 0.6
}
static ICONES_VEM: AtomicBool = AtomicBool::new(false);
fn icon_worker() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    loop {
        let j = {
            let mut g = ICONS.lock().unwrap();
            loop {
                if let Some(j) = g.as_mut().and_then(|i| i.q.pop_back()) {
                    break j;
                }
                g = ICON_CV.wait(g).unwrap();
            }
        };
        match &j.grade {
            Some((m, sem_icone)) => grade::guarda(&j.r, &j.key, sem_icone, grade::prepara(&j.r, m)),
            None => load_icon(&j.r, &j.key, j.px),
        }
    }
}
fn request_icon(r: &Res, px: i32) {
    let key = icon_key(r);
    if key == "calc" || key == "web" {
        return;
    }
    if shell::foto() {
        let skip = with_icons(|i| {
            let ic = i.map.entry(key.clone()).or_default();
            ic.loading || !ic.px.is_empty() || ic.failed
        });
        if !skip {
            load_icon(r, &key, px);
        }
        return;
    }
    let novo = with_icons(|i| {
        let ic = i.map.entry(key.clone()).or_default();
        if ic.loading || !ic.px.is_empty() || ic.failed || s().bmps.contains_key(&key) {
            return false;
        }
        ic.loading = true;
        true
    });
    if novo {
        enfileira(IconJob { r: r.clone(), key, px, grade: None });
    }
}
fn enfileira(j: IconJob) {
    with_icons(|i| {
        i.q.push_back(j);
        while i.q.len() > 64 {
            // pedidos velhos demais saem da fila (voltam a ser pedidos se aparecerem)
            if let Some(o) = i.q.pop_front() {
                if let Some(x) = i.map.get_mut(&o.key) {
                    x.loading = false;
                }
            }
        }
        while i.workers < 2 {
            i.workers += 1;
            std::thread::spawn(icon_worker);
        }
    });
    ICON_CV.notify_one();
}
/// a imagem de um app (o pacote do Mac ou a do Windows, sem as margens); true: só existe pequena
fn imagem_do_app(r: &Res, px: i32) -> Option<(ui::Img, bool)> {
    imagem_do_app_mac(r, px).map(|(i, pequeno, _)| (i, pequeno))
}
/// a imagem do app, se é pequena e se é um ícone no formato do Mac (pacote ou ícone próprio, GitHub #69)
fn imagem_do_app_mac(r: &Res, px: i32) -> Option<(ui::Img, bool, bool)> {
    let exe = if r.target.to_ascii_lowercase().ends_with(".exe") { r.target.clone() } else { String::new() };
    let icon_exe = if exe.is_empty() { apps::apps_folder_icon_exe(&r.target) } else { String::new() };
    let png = apps::launcher_icon_path(&r.name, &exe, &icon_exe);
    if let Some(mut i) = if png.is_empty() { None } else { ui::load_png(&png) } {
        if apps::is_custom_icon_path(&png) {
            ui::normalize_mac_icon(&mut i);
        }
        return Some((i, false, true));
    }
    let t = format!("shell:AppsFolder\\{}", r.target);
    let mut i = ui::shell_image(&t, 256, true).or_else(|| ui::shell_image(&t, px, false)).or_else(|| if exe.is_empty() { None } else { ui::shell_image(&exe, 256, true) })?;
    let before = i.w;
    ui::trim_to_square(&mut i);
    let mut lowres = i.w < 96 && i.w < before;
    if !lowres && framed(i.w, &i.px) {
        // só ícone pequeno: no tamanho grande o Windows põe uma moldura; vale o de 48 no quadrado cinza
        if let Some(mut s48) = ui::shell_image(&t, 48, true) {
            ui::trim_to_square(&mut s48);
            i = s48;
        }
        lowres = true;
    }
    Some((i, lowres, false))
}
fn load_icon(r: &Res, key: &str, px: i32) {
    let mut got: Option<ui::Img> = None;
    let mut lowres = false;
    let mut mac = false;
    match r.kind {
        Kind::App => {
            if let Some((i, pequeno, do_mac)) = imagem_do_app_mac(r, px) {
                (got, lowres, mac) = (Some(i), pequeno, do_mac);
            }
        }
        Kind::Setting if eh_win(&r.target) => {
            let (de, id) = with_dados(|d| (d.win_icone.get(&r.target).cloned().unwrap_or_default(), d.win_id.get(&r.target).cloned().unwrap_or_default()));
            got = if !id.is_empty() { ui::shell_image_id(&id, 256) } else if !de.is_empty() { ui::shell_image(&de, 256, true) } else { None };
            if let Some(i) = got.as_mut() {
                ui::trim_to_square(i);
            } else {
                got = ui::shell_image("shell:AppsFolder\\windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel", 256, true);
            }
        }
        Kind::Setting => {
            let png = apps::pack_icon_by_name("System Settings", "");
            got = if png.is_empty() { None } else { ui::load_png(&png) };
            if let Some(ref mut i) = got {
                if apps::is_custom_icon_path(&png) {
                    ui::normalize_mac_icon(i);
                }
                mac = true;
            }
            if got.is_none() {
                got = ui::shell_image(&format!("{}\\{}", shell::dir(), nomes::EXE_SETTINGS), px, true);
            }
        }
        _ => got = ui::shell_image(&r.target, px, r.kind != Kind::Image),
    }
    with_icons(|i| {
        let ic = i.map.entry(key.into()).or_default();
        ic.loading = false;
        ic.mac = mac;
        match got {
            Some(g) => {
                ic.w = g.w;
                ic.h = g.h;
                ic.px = g.px;
                ic.lowres = lowres;
            }
            None => ic.failed = true,
        }
    });
    post(WM_SP_ICON, 0, 0);
}
/// 0 = normal (ou carregando), 1 = pequeno, 2 = sem ícone
fn icon_state(r: &Res) -> i32 {
    with_icons(|i| match i.map.get(&icon_key(r)) {
        Some(ic) if ic.failed => 2,
        Some(ic) if ic.lowres => 1,
        _ => 0,
    })
}
fn icon_is_mac(r: &Res) -> bool {
    with_icons(|i| i.map.get(&icon_key(r)).is_some_and(|ic| ic.mac))
}
fn confere_alvo(rt: &ID2D1RenderTarget) {
    let st = s();
    // a chave é o dispositivo da GPU, não o contexto: a superfície do vidro devolve um contexto novo a cada BeginDraw,
    // e o cache era jogado fora a cada quadro (os ícones dos Apps piscavam recarregando, teste ao vivo de 27/11/2026);
    // os bitmaps de um dispositivo servem para todos os contextos dele, como no C++ (o bitmap fica no ícone)
    let k = ui::chave_alvo(rt);
    if st.bmp_rt != k {
        st.bmps.clear();
        st.bmp_rt = k;
    }
}
/// no máximo 3 ícones novos sobem para a GPU por quadro (cada um de 256 px custa ~1 ms)
fn icon_for(rt: &ID2D1RenderTarget, r: &Res) -> Option<ID2D1Bitmap> {
    confere_alvo(rt);
    let st = s();
    let key = icon_key(r);
    if let Some(b) = st.bmps.get(&key) {
        return b.clone();
    }
    let px = with_icons(|i| i.map.get_mut(&key).filter(|ic| !ic.px.is_empty()).map(|ic| (ic.w, ic.h, ic.mac, std::mem::take(&mut ic.px))));
    let (w, h, mac, mut px) = px?;
    let now = anim::now();
    if now - st.upload_frame > 8.0 {
        st.upload_frame = now;
        st.uploads = 0;
    }
    if st.uploads >= 3 && st.foto.is_none() {
        with_icons(|i| {
            if let Some(ic) = i.map.get_mut(&key) {
                ic.px = px;
            }
        });
        post(WM_SP_ICON, 0, 0);
        return None;
    }
    st.uploads += 1;
    if r.kind == Kind::App && !mac {
        dock::cela(w, h, &mut px); // issue #45: o quadrado cinza também
        let sty = ui::icon_style();
        if sty != "padrao" {
            ui::style_icon(w, h, &mut px, &sty);
        }
    } else if r.kind == Kind::App {
        let sty = ui::icon_style();
        if sty != "padrao" {
            ui::style_icon(w, h, &mut px, &sty);
        }
    }
    let b = ui::bitmap(rt, w, h, &px);
    st.bmps.insert(key, b.clone());
    b
}
fn section(k: Kind) -> String {
    match k {
        Kind::App => tr("Aplicativos"),
        Kind::Setting => tr("Ajustes do Sistema"),
        Kind::Doc => tr("Documentos"),
        Kind::Folder => tr("Pastas"),
        Kind::Image => tr("Imagens"),
        Kind::Media => tr("Músicas e Filmes"),
        Kind::Calc => tr("Calculadora"),
        Kind::Web => tr("Web"),
        Kind::Ai => "Siri".into(),
        Kind::Timer => tr("Timer"),
        Kind::Other => tr("Outros"),
    }
}
// ---- sugestões do Google (spotlight_google=0 desliga): o texto digitado vai para suggestqueries.google.com
fn url_encode(q: &str) -> String {
    let mut u = String::new();
    for c in q.chars() {
        if c.is_ascii_alphanumeric() || "-_.".contains(c) {
            u.push(c);
        } else if c == ' ' {
            u.push('+');
        } else {
            let mut b = [0u8; 4];
            for x in c.encode_utf8(&mut b).bytes() {
                u += &format!("%{x:02X}");
            }
        }
    }
    u
}
/// ["consulta",["s1","s2",...],...]: as strings do segundo item
fn parse_suggestions(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let c: Vec<char> = body.chars().collect();
    let Some(a) = c.iter().position(|&x| x == '[') else { return out };
    let Some(b) = c[a + 1..].iter().position(|&x| x == '[').map(|p| p + a + 1) else { return out };
    let mut i = b + 1;
    while i < c.len() && c[i] != ']' {
        if c[i] != '"' {
            i += 1;
            continue;
        }
        let mut cur = String::new();
        i += 1;
        while i < c.len() && c[i] != '"' {
            if c[i] == '\\' && i + 1 < c.len() {
                i += 1;
                match c[i] {
                    'u' if i + 4 < c.len() => {
                        let h: String = c[i + 1..i + 5].iter().collect();
                        if let Some(ch) = u32::from_str_radix(&h, 16).ok().and_then(char::from_u32) {
                            cur.push(ch);
                        }
                        i += 4;
                    }
                    'n' => cur.push(' '),
                    e => cur.push(e),
                }
            } else {
                cur.push(c[i]);
            }
            i += 1;
        }
        i += 1;
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
}
fn fetch_suggestions(gen: i32, q: String) {
    std::thread::sleep(std::time::Duration::from_millis(120)); // espera a digitação parar um instante
    if gen != GEN.load(Ordering::Relaxed) {
        return;
    }
    let mut sugg = Vec::new();
    unsafe {
        let ses = WinHttpOpen(w!("ShellProprio/1.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if !ses.is_null() {
            let _ = WinHttpSetTimeouts(ses, 2000, 2000, 2000, 2000);
            let con = WinHttpConnect(ses, w!("suggestqueries.google.com"), INTERNET_DEFAULT_HTTPS_PORT, 0);
            if !con.is_null() {
                let path = wz(&format!("/complete/search?client=chrome&hl={}&ie=UTF-8&oe=UTF-8&q={}", idioma::locale(), url_encode(&q)));
                let req = WinHttpOpenRequest(con, w!("GET"), pc(&path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE);
                if !req.is_null() {
                    if WinHttpSendRequest(req, None, None, 0, 0, 0).is_ok() && WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok() {
                        let mut body: Vec<u8> = Vec::new();
                        loop {
                            let mut avail = 0u32;
                            if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 || body.len() > 64 * 1024 {
                                break;
                            }
                            let mut chunk = vec![0u8; avail as usize];
                            let mut got = 0u32;
                            if WinHttpReadData(req, chunk.as_mut_ptr() as *mut c_void, avail, &mut got).is_err() || got == 0 {
                                break;
                            }
                            body.extend_from_slice(&chunk[..got as usize]);
                        }
                        sugg = parse_suggestions(&String::from_utf8_lossy(&body));
                    }
                    let _ = WinHttpCloseHandle(req);
                }
                let _ = WinHttpCloseHandle(con);
            }
            let _ = WinHttpCloseHandle(ses);
        }
    }
    if gen != GEN.load(Ordering::Relaxed) {
        return;
    }
    let b = Box::into_raw(Box::new((q, sugg)));
    if !post(WM_SP_SUGG, gen as usize, b as isize) {
        unsafe { drop(Box::from_raw(b)) };
    }
}
// ---- Tahoe: painel de cada modo (Aplicativos, Arquivos, Ações) e os filtros
fn mode_panel() -> bool {
    liquid::on() && (1..=3).contains(&s().mode)
}
fn chips() -> Vec<String> {
    let st = s();
    if !liquid::on() {
        return Vec::new();
    }
    if st.mode == 1 {
        (1..launchpad::category_count()).map(launchpad::category_name).collect()
    } else if st.mode == 2 || (st.mode == 0 && liquid::golden()) {
        ["Documentos", "Pastas", "Imagens", "Músicas e Filmes", "Outros"].iter().map(|x| tr(x)).collect()
    } else {
        Vec::new()
    }
}
fn has_chips() -> bool {
    let st = s();
    (mode_panel() && st.mode != 3) || (liquid::golden() && st.mode == 0 && !st.query.is_empty())
}
/// macOS 27: com fichas, a lista começa 6 abaixo delas
fn list_top() -> f32 {
    let st = s();
    if liquid::leopard() {
        return st.field_h + 1.0;
    }
    if liquid::golden() && has_chips() {
        st.field_h + st.gg_gap + 52.0
    } else {
        st.field_h + 1.0 + st.gg_gap + if has_chips() { CHIPS_H } else { 0.0 }
    }
}
fn chip_allows(k: Kind, name: &str) -> bool {
    let st = s();
    let gg_all = liquid::golden() && st.mode == 0;
    if st.chip == 0 || (!mode_panel() && !gg_all) {
        return true;
    }
    if st.mode == 1 {
        return k != Kind::App || launchpad::category(name) == st.chip;
    }
    if st.mode == 2 || gg_all {
        const KS: [Kind; 6] = [Kind::Other, Kind::Doc, Kind::Folder, Kind::Image, Kind::Media, Kind::Other];
        return st.chip < 6 && k == KS[st.chip as usize];
    }
    true
}
fn mode_allows(k: Kind) -> bool {
    match s().mode {
        1 => matches!(k, Kind::App | Kind::Calc | Kind::Timer),
        2 => matches!(k, Kind::Doc | Kind::Folder | Kind::Image | Kind::Media | Kind::Other),
        3 => k == Kind::Setting,
        _ => true,
    }
}
fn mode_changed() {
    let st = s();
    st.list_in = anim::now();
    let w0 = st.w;
    metricas(); // entrar/sair do Apps muda a largura do painel
    if st.w != w0 && st.visible {
        st.pill = st.w;
        place();
    }
}
/// arquivos recentes do Windows (atalhos da pasta Recent), do mais novo para o mais velho
fn recent_files(max: usize) -> Vec<Res> {
    let dir = menubar::known_folder(&FOLDERID_Recent);
    let mut lnks: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().to_lowercase().ends_with(".lnk")).map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path().to_string_lossy().into_owned())).collect())
        .unwrap_or_default();
    lnks.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = Vec::new();
    unsafe {
        let Ok(sl) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return out };
        let Ok(pf) = sl.cast::<IPersistFile>() else { return out };
        for (_, path) in lnks {
            if out.len() >= max {
                break;
            }
            let pw = wz(&path);
            if pf.Load(pc(&pw), STGM_READ).is_err() {
                continue;
            }
            let mut target = [0u16; 260];
            if sl.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).is_err() || target[0] == 0 {
                continue;
            }
            let tp = from_w(&target);
            let Ok(md) = std::fs::metadata(&tp) else { continue };
            let k = kind_of(&tp, md.is_dir());
            if !chip_allows(k, "") {
                continue;
            }
            let (d, n) = tp.rsplit_once('\\').unwrap_or(("", &tp));
            out.push(res(k, n, &tp, d, 0));
        }
    }
    out
}
/// sem a lista de recentes: os arquivos mudados por último nas pastas do usuário (só o primeiro nível)
fn recent_by_date(max: usize) -> Vec<Res> {
    let mut all: Vec<(std::time::SystemTime, Res)> = Vec::new();
    for id in [&FOLDERID_Downloads, &FOLDERID_Documents, &FOLDERID_Desktop, &FOLDERID_Pictures, &FOLDERID_Videos, &FOLDERID_Music] {
        let dir = menubar::known_folder(id);
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.starts_with('.') || n.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            use std::os::windows::fs::MetadataExt;
            if md.file_attributes() & 0x6 != 0 {
                continue;
            }
            let full = format!("{dir}\\{n}");
            let k = kind_of(&full, md.is_dir());
            if !chip_allows(k, "") {
                continue;
            }
            all.push((md.modified().unwrap_or(std::time::UNIX_EPOCH), res(k, &n, &full, &dir, 0)));
        }
    }
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter().take(max).map(|x| x.1).collect()
}
fn split_bar(t: &str) -> Vec<String> {
    t.split('|').filter(|x| !x.is_empty()).map(String::from).collect()
}
fn can_arrange() -> bool {
    let st = s();
    st.mode == 1 && !st.apps_list && st.chip == 0 && fold(&st.query).is_empty()
}
fn push_res(r: Res, ty: RowType) -> i32 {
    let st = s();
    st.res.push(r);
    let i = st.res.len() as i32 - 1;
    st.rows.push(row("", i, ty));
    i
}
fn build_mode() {
    let st = s();
    match st.mode {
        1 => {
            let mut v: Vec<Res> = with_dados(|d| d.apps.iter().filter(|a| chip_allows(Kind::App, &a.name) && !launchpad::escondido(&a.name, &a.parsing)).map(|a| res(Kind::App, &a.name, &a.parsing, "", a.usage)).collect());
            v.sort_by_key(|a| a.name.to_lowercase());
            let ord = split_bar(&shell::setting("apps_ordem", ""));
            if !ord.is_empty() {
                let rank: HashMap<&String, usize> = ord.iter().enumerate().map(|(k, n)| (n, k)).collect();
                v.sort_by_key(|r| rank.get(&r.name).copied().unwrap_or(1 << 30));
            }
            // macOS 27 (Apps.png): a primeira fileira são os 7 mais usados, separada por uma linha fina
            if liquid::golden() && !st.apps_list && st.chip == 0 && v.len() > 14 {
                let mut top = v.clone();
                top.sort_by(|a, b| b.score.cmp(&a.score));
                for r in top.into_iter().take(7) {
                    push_res(r, RowType::App);
                    st.rows.last_mut().unwrap().sect = 7;
                }
            }
            let mut first_after = true;
            for r in v {
                push_res(r, if st.apps_list { RowType::Row } else { RowType::App });
                if first_after && st.rows.len() >= 2 && st.rows[st.rows.len() - 2].sect == 7 {
                    st.rows.last_mut().unwrap().sect = 8;
                }
                first_after = false;
            }
        }
        2 => {
            // lidos do disco no máximo a cada 5 s
            static CACHE: Global<(Vec<Res>, u32, i32)> = Global::new((Vec::new(), 0, -1));
            let c = CACHE.get();
            let now = unsafe { GetTickCount() };
            if c.0.is_empty() || now.wrapping_sub(c.1) > 5000 || c.2 != st.chip {
                c.0 = recent_files(40);
                if c.0.is_empty() {
                    c.0 = recent_by_date(40);
                }
                c.1 = now;
                c.2 = st.chip;
            }
            if !c.0.is_empty() {
                st.rows.push(row(&tr("Recentes"), -1, RowType::Head));
            }
            for r in c.0.clone() {
                push_res(r, RowType::Row);
            }
        }
        3 => {
            st.rows.push(row(&tr("Sugestões"), -1, RowType::Head));
            for (name, _, id) in SETTINGS {
                push_res(res(Kind::Setting, &tr(name), id, "", 0), RowType::Row);
            }
        }
        _ => {}
    }
    st.sel = st.rows.iter().position(|r| r.res >= 0).map(|x| x as i32).unwrap_or(-1);
    let na_grade = st.mode == 1 && !st.apps_list;
    let pedidos: Vec<Res> = st.rows.iter().filter(|r| r.res >= 0).take(if na_grade { 35 } else { 25 }).map(|r| st.res[r.res as usize].clone()).collect();
    if na_grade {
        let m = grade::medida(sc());
        // a fila serve o último pedido primeiro: de trás para a frente, a primeira fileira chega antes
        for r in pedidos.iter().rev() {
            grade::pede(r, &m);
        }
        return;
    }
    for r in pedidos {
        request_icon(&r, 96);
    }
}
// ---- palavras-chave (como no Fluent Search): "kl" + Tab encerra um processo pelo nome, "yt" + Tab pesquisa no
// YouTube... A lista é da pessoa (Ajustes > Spotlight > Atalhos de Palavra-Chave), lida a cada uso.
/// o atalho que o texto do campo chama, se for um
fn keyword(q: &str) -> Option<palavras::Atalho> {
    let l = palavras::ler(&shell::setting(palavras::CHAVE, palavras::PADRAO));
    palavras::achar(&l, q).cloned()
}
fn kw_label(k: &palavras::Atalho) -> String {
    if k.acao != palavras::Acao::Url {
        return k.acao.nome();
    }
    let host = k.arg.split("://").last().unwrap_or("").split('/').next().unwrap_or("").trim_start_matches("www.");
    format!("{}{}", tr_pick("Pesquisar em ", "Search "), host)
}
fn kw_placeholder(k: &palavras::Atalho) -> String {
    match k.acao {
        palavras::Acao::Kill => tr_pick("Nome do processo", "Process name"),
        palavras::Acao::Run => tr_pick("Programa, pasta ou endereço", "Program, folder or address"),
        palavras::Acao::Siri => tr_pick("Pergunta", "Question"),
        _ => tr_pick("Pesquisar", "Search"),
    }
}
fn kill_mode() -> bool {
    s().kw.as_ref().is_some_and(|k| k.acao == palavras::Acao::Kill)
}
/// Tab com uma palavra-chave no campo: os modos e a área de transferência rodam já; as outras esperam o texto
fn enter_keyword(k: palavras::Atalho) {
    let st = s();
    st.query.clear();
    st.sel_all = false;
    st.hist_idx = None;
    st.kill_procs_at = 0.0;
    st.cur.fim();
    match k.acao {
        palavras::Acao::Apps | palavras::Acao::Files | palavras::Acao::Settings => {
            query_changed();
            set_mode(match k.acao {
                palavras::Acao::Apps => 1,
                palavras::Acao::Files => 2,
                _ => 3,
            });
        }
        palavras::Acao::Clipboard => {
            close(false);
            win_v();
        }
        _ => {
            st.kw = Some(k);
            query_changed();
        }
    }
}
/// a linha única dos atalhos de texto (pesquisa, Siri, executar): Enter roda com o texto digitado
fn build_keyword(k: &palavras::Atalho, q: &str) {
    if q.is_empty() {
        return;
    }
    let nome = format!("{} \u{201C}{}\u{201D}", kw_label(k), q);
    let r = match k.acao {
        palavras::Acao::Siri => res(Kind::Ai, &nome, q, "", 0),
        palavras::Acao::Run => res(Kind::Other, &nome, &run_target(q).0, "", 0),
        _ => res(Kind::Web, &nome, q, "", 0),
    };
    push_res(r, RowType::Row);
}
/// "notepad a.txt" → ("notepad", "a.txt"); "\"C:\\Program Files\\x.exe\" -y" → ("C:\\Program Files\\x.exe", "-y")
fn run_target(q: &str) -> (String, String) {
    let q = q.trim();
    if let Some(rest) = q.strip_prefix('"') {
        if let Some((f, a)) = rest.split_once('"') {
            return (f.to_string(), a.trim().to_string());
        }
        return (rest.to_string(), String::new());
    }
    match q.split_once(' ') {
        Some((f, a)) => (f.to_string(), a.trim().to_string()),
        None => (q.to_string(), String::new()),
    }
}
fn run_keyword(k: &palavras::Atalho, q: &str) {
    run_keyword_ex(k, q, false);
}
fn run_keyword_ex(k: &palavras::Atalho, q: &str, admin: bool) {
    if q.is_empty() {
        return;
    }
    let st = s();
    history_push(&mut st.history, &mut st.hist_idx, &mut st.hist_draft, q);
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    close(false);
    match k.acao {
        palavras::Acao::Siri => siri::perguntar(q),
        palavras::Acao::Run => {
            // como o Executar do Windows: programa, pasta, documento ou endereço, com argumentos depois do espaço
            let (f, a) = run_target(q);
            shell::abrir(Some(if admin { "runas" } else { "open" }), &f, &a, "", SW_SHOWNORMAL);
        }
        _ => {
            if let Some(u) = palavras::url_para(k, &url_encode(q)) {
                shell::abrir(Some("open"), &u, "", "", SW_SHOWNORMAL);
            }
        }
    }
    log!("spotlight: atalho {} ({})", k.palavra, k.acao.id());
}
struct Proc {
    pid: u32,
    exe: String,
    path: String,
    title: String,
}
/// os processos que casam com o texto: nome do executável (sem ".exe") ou título da janela contém o texto;
/// os que têm janela vêm primeiro, depois por nome e pid
fn kill_order(procs: &[Proc], q: &str) -> Vec<usize> {
    let q = fold(q.trim());
    let mut v: Vec<usize> = (0..procs.len())
        .filter(|&i| {
            let n = fold(&procs[i].exe);
            let t = fold(&procs[i].title);
            q.is_empty() || n.trim_end_matches(".exe").contains(&q) || (!t.is_empty() && t.contains(&q))
        })
        .collect();
    v.sort_by(|&a, &b| {
        let (pa, pb) = (&procs[a], &procs[b]);
        pa.title.is_empty().cmp(&pb.title.is_empty()).then_with(|| pa.exe.to_lowercase().cmp(&pb.exe.to_lowercase())).then(pa.pid.cmp(&pb.pid))
    });
    v
}
struct KillGroup {
    exe: String,
    path: String,
    pids: Vec<u32>,
    detail: String,
}
fn group_processes(procs: &[Proc], order: &[usize]) -> Vec<KillGroup> {
    let mut groups: Vec<KillGroup> = Vec::new();
    let mut by_exe: HashMap<String, usize> = HashMap::new();
    for &idx in order {
        let p = &procs[idx];
        let key = p.exe.to_lowercase();
        if let Some(&gi) = by_exe.get(&key) {
            let g = &mut groups[gi];
            g.pids.push(p.pid);
            if g.path.is_empty() && !p.path.is_empty() {
                g.path = p.path.clone();
            }
            let cnt = g.pids.len();
            // the word is translated: the count from the previous pass must not be taken for a window title
            let word = tr_pick("processos", "processes");
            let first_title = g.detail.split(" · ").next().filter(|t| !t.starts_with("PID ") && !t.contains(" processos") && !t.contains(" processes") && !t.ends_with(&format!(" {word}"))).unwrap_or("").to_string();
            g.detail = if first_title.is_empty() {
                format!("{cnt} {word}")
            } else {
                format!("{first_title} · {cnt} {word}")
            };
        } else {
            let gi = groups.len();
            by_exe.insert(key, gi);
            groups.push(KillGroup { exe: p.exe.clone(), path: p.path.clone(), pids: vec![p.pid], detail: kill_detail(p) });
        }
    }
    groups
}
fn list_processes() -> Vec<Proc> {
    // o título da primeira janela visível de cada processo, para distinguir os do mesmo nome
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let m = &mut *(l.0 as *mut HashMap<u32, String>);
        if IsWindowVisible(h).as_bool() {
            let mut b = [0u16; 256];
            let n = GetWindowTextW(h, &mut b);
            if n > 0 {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                m.entry(pid).or_insert_with(|| String::from_utf16_lossy(&b[..n as usize]));
            }
        }
        TRUE
    }
    let mut titles: HashMap<u32, String> = HashMap::new();
    let mut out = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut titles as *mut _ as isize));
        let me = GetCurrentProcessId();
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut pe).is_ok();
        while ok {
            let pid = pe.th32ProcessID;
            if pid > 4 && pid != me {
                let mut path = String::new();
                if let Ok(hp) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                    let mut b = [0u16; 1024];
                    let mut n = b.len() as u32;
                    if QueryFullProcessImageNameW(hp, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok() {
                        path = String::from_utf16_lossy(&b[..n as usize]);
                    }
                    let _ = CloseHandle(hp);
                }
                let title = titles.get(&pid).cloned().unwrap_or_default();
                out.push(Proc { pid, exe: from_w(&pe.szExeFile), path, title });
            }
            ok = Process32NextW(snap, &mut pe).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}
fn kill_detail(p: &Proc) -> String {
    // o acessório mostra o que vem depois da última barra invertida: o título não pode ter uma
    let t = p.title.replace('\\', "/");
    if t.is_empty() {
        format!("PID {}", p.pid)
    } else {
        format!("{t} · PID {}", p.pid)
    }
}
fn build_kill(q: &str) {
    let st = s();
    st.kill.clear();
    st.kill_armed = -1;
    let now = anim::now();
    if st.kill_procs.is_empty() || now - st.kill_procs_at > 2000.0 {
        st.kill_procs = list_processes();
        st.kill_procs_at = now;
    }
    let order = kill_order(&st.kill_procs, q);
    let groups = group_processes(&st.kill_procs, &order);
    if !liquid::golden() {
        st.rows.push(row(&tr_pick("Processos", "Processes"), -1, RowType::Head));
    }
    for g in groups.into_iter().take(200) {
        let name = if g.pids.len() > 1 { format!("{} ({})", g.exe, g.pids.len()) } else { g.exe };
        push_res(res(Kind::Other, &name, &g.path, &g.detail, 0), RowType::Row);
        s().kill.push((g.pids, g.detail));
    }
}
fn kill_disarm() {
    let st = s();
    let a = st.kill_armed;
    st.kill_armed = -1;
    if a >= 0 && (a as usize) < st.res.len() && (a as usize) < st.kill.len() {
        st.res[a as usize].detail = st.kill[a as usize].1.clone();
    }
}
/// encerra o processo; espera um pouco para ele sumir da lista ao refazer
fn terminate(pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) else { return false };
        let ok = TerminateProcess(h, 1).is_ok();
        if ok {
            let _ = WaitForSingleObject(h, 1000);
        }
        let _ = CloseHandle(h);
        ok
    }
}
/// Enter no modo encerrar: o primeiro arma a linha, o segundo (na mesma linha) encerra o(s) processo(s)
fn kill_enter(rowi: i32) {
    let st = s();
    if rowi < 0 || rowi as usize >= st.rows.len() || st.rows[rowi as usize].res < 0 {
        return;
    }
    let ri = st.rows[rowi as usize].res;
    if ri as usize >= st.kill.len() {
        return;
    }
    if st.kill_armed != ri {
        kill_disarm();
        st.kill_armed = ri;
        let cnt = st.kill[ri as usize].0.len();
        st.res[ri as usize].detail = if cnt > 1 {
            format!("{} ({cnt})", tr_pick("Enter de novo para encerrar todos", "Press Enter again to kill all"))
        } else {
            tr_pick("Enter de novo para encerrar", "Press Enter again to kill")
        };
        paint();
        return;
    }
    let pids = st.kill[ri as usize].0.clone();
    let name = st.res[ri as usize].name.clone();
    let killed = pids.iter().filter(|&&pid| terminate(pid)).count();
    if killed > 0 {
        log!("spotlight: encerrou {name} ({killed}/{} pids)", pids.len());
        s().kill_procs_at = 0.0;
        refresh();
        // a seleção fica perto de onde estava
        let st = s();
        if !st.rows.is_empty() {
            let alvo = (rowi as usize).min(st.rows.len() - 1);
            if let Some(i) = (0..=alvo).rev().find(|&i| st.rows[i].res >= 0) {
                st.sel = i as i32;
                animate();
                paint();
            }
        }
    } else {
        log!("spotlight: não encerrou {name} (pids {:?})", pids);
        st.kill_armed = -1;
        st.res[ri as usize].detail = tr_pick("Sem permissão para encerrar", "Access denied");
        paint();
    }
}
fn rebuild() {
    let st = s();
    st.res.clear();
    st.rows.clear();
    st.can_more.clear();
    st.sel = -1;
    st.scroll = 0.0;
    let q = fold(&st.query).trim_end().to_string();
    if kill_mode() {
        build_kill(&q);
        st.sel = st.rows.iter().position(|r| r.res >= 0).map(|x| x as i32).unwrap_or(-1);
        let pedidos: Vec<Res> = st.rows.iter().filter(|r| r.res >= 0).take(16).map(|r| st.res[r.res as usize].clone()).collect();
        for r in pedidos.iter().filter(|r| !r.target.is_empty()) {
            request_icon(r, 64);
        }
        return;
    }
    if let Some(k) = st.kw.clone() {
        build_keyword(&k, st.query.trim());
        st.sel = st.rows.iter().position(|r| r.res >= 0).map(|x| x as i32).unwrap_or(-1);
        return;
    }
    if q.is_empty() {
        if mode_panel() {
            build_mode();
        } else if liquid::golden() && st.mode == 0 {
            // macOS 27: com o campo vazio, a lista mostra os modos com os atalhos à direita
            for k in 0..4 {
                let mut m = row("", -1, RowType::Mode);
                m.sect = k;
                st.rows.push(m);
            }
        }
        return;
    }
    let mut scorer = smart::Scorer::new(&q);
    let query_len = q.chars().count();
    let mut apps_r: Vec<Res> = Vec::new();
    with_dados(|d| {
        for a in &d.apps {
            let mut sc = scorer.score(&a.name);
            if !a.words.is_empty() && sc < 95 {
                // apelido: "settings" acha o Ajustes do Sistema
                let pos = a.words.match_indices(q.as_str()).map(|m| m.0).find(|&p| p == 0 || a.words.as_bytes()[p - 1] == b' ');
                if pos.is_some() {
                    sc = 95;
                }
            }
            if sc == 0 || !chip_allows(Kind::App, &a.name) {
                continue;
            }
            if sc == 80 {
                sc = 90; // começo de uma palavra do nome vale quase o começo do nome
            }
            apps_r.push(res(Kind::App, &a.name, &a.parsing, "", sc + learned_bonus(a, &q)));
        }
    });
    apply_dock_bonus(&mut apps_r, apps::list(), unsafe { GetTickCount() });
    let mut set_r: Vec<Res> = Vec::new();
    for (name, words, id) in SETTINGS {
        let mut sc = scorer.score(&tr(name));
        if sc == 0 {
            sc = scorer.score(name);
        }
        if sc == 0 && query_len >= 3 && fold(words).contains(&q) {
            sc = 40;
        }
        if sc > 0 {
            set_r.push(res(Kind::Setting, &tr(name), id, "", sc));
        }
    }
    if query_len >= 2 {
        // ajustes e ferramentas do Windows; o que já é um app com esse nome não repete
        let ja_app: BTreeSet<String> = apps_r.iter().map(|a| fold(&a.name)).collect();
        with_dados(|d| {
            for w in &d.win_items {
                let mut sc = scorer.score(&w.pt).max(scorer.score(&w.en));
                if sc < 55 && palavras_casam(&w.busca, &q) {
                    sc = 55;
                }
                if sc == 0 || (query_len < 3 && sc < 70) {
                    continue;
                }
                if ja_app.contains(&fold(&w.en)) || ja_app.contains(&fold(&w.pt)) {
                    continue;
                }
                set_r.push(res(Kind::Setting, &tr_pick(&w.pt, &w.en), &w.target, "", sc));
            }
        });
    }
    let by_score = |a: &Res, b: &Res| b.score.cmp(&a.score).then(a.name.chars().count().cmp(&b.name.chars().count()));
    apps_r.sort_by(by_score);
    set_r.sort_by(by_score);
    // melhor resultado: resposta instantânea (cálculo, conversão, caminho ou endereço); senão o de maior nota
    let mut groups: Vec<(String, Vec<Res>)> = Vec::new();
    let mut top: Option<Res> = None;
    st.calc.clear();
    if let Some(ans) = smart::instant_answer(&st.query) {
        top = Some(match ans.kind {
            smart::AnswerKind::Calc => {
                st.calc = ans.display.clone();
                res(Kind::Calc, &ans.display, &ans.value, &ans.detail, 0)
            }
            smart::AnswerKind::DirectUrl => res(Kind::Web, &format!("{} {}", tr_pick("Abrir", "Open"), ans.display), &ans.value, "", 0),
            smart::AnswerKind::DirectPath { is_dir } => {
                let k = if is_dir { Kind::Folder } else { kind_of(&ans.value, false) };
                res(k, &ans.display, &ans.value, &ans.detail, 0)
            }
        });
    } else if let Some(c) = (shell::setting("spotlight_conversoes", "0") == "1").then(|| comum::unidades::converte_frase(&st.query)).flatten() {
        st.calc = c.clone();
        top = Some(res(Kind::Calc, &c, &c, &st.query.clone(), 0));
    } else if let Some(seg) = (shell::setting("spotlight_timer", "0") == "1").then(|| comum::unidades::timer_frase(&st.query)).flatten() {
        top = Some(res(Kind::Timer, &format!("{} {}", tr("Timer de"), crate::ilha::dur_txt(seg)), &seg.to_string(), "", 0));
    } else {
        let mut best: Option<&Res> = None;
        let mut best_score = 0;
        for (k, v) in [&apps_r, &set_r, &st.files].iter().enumerate() {
            let bonus = [25, 5, 0][k];
            if let Some(f) = v.first() {
                if f.score + bonus > best_score {
                    best = Some(f);
                    best_score = f.score + bonus;
                }
            }
        }
        if let Some(b) = best.filter(|b| b.score >= 50) {
            top = Some(b.clone());
        }
    }
    if let Some(t) = &top {
        if !mode_allows(t.kind) || !chip_allows(t.kind, &t.name) {
            top = None;
        }
    }
    let files = st.files.clone();
    let mut take = |v: &[Res], k: Kind, max: usize, groups: &mut Vec<(String, Vec<Res>)>| {
        if !mode_allows(k) {
            return;
        }
        let max = if st.more.contains(&(k as i32)) { 200 } else { max };
        let mut o = Vec::new();
        for r in v {
            if r.kind != k || !chip_allows(r.kind, &r.name) {
                continue;
            }
            if top.as_ref().is_some_and(|t| r.kind == t.kind && r.target == t.target) {
                continue;
            }
            if o.len() >= max {
                st.can_more.insert(k as i32);
                break;
            }
            o.push(r.clone());
        }
        if !o.is_empty() {
            groups.push((section(k), o));
        }
    };
    if let Some(t) = &top {
        groups.push((tr("Melhor Resultado"), vec![t.clone()]));
    }
    take(&apps_r, Kind::App, 5, &mut groups);
    take(&set_r, Kind::Setting, 5, &mut groups);
    for k in [Kind::Doc, Kind::Folder, Kind::Image, Kind::Media, Kind::Other] {
        take(&files, k, if k == Kind::Image { 14 } else { 4 }, &mut groups);
    }
    if st.mode == 0 {
        let mut web = vec![res(Kind::Web, &format!("{}{}{}", tr("Pesquisar no Google por “"), st.query, tr("”")), &st.query.clone(), "", 0)];
        let fq = fold(&st.query);
        let sf = fold(&st.sugg_for);
        if sf == fq || (!st.sugg_for.is_empty() && fq.starts_with(&sf)) {
            for sg in st.sugg.clone() {
                let fs = fold(&sg);
                if fs == fq || (fq.len() > sf.len() && !fs.starts_with(&fq)) {
                    continue;
                }
                web.push(res(Kind::Web, &sg, &sg, "", 0));
                if web.len() >= 5 {
                    break;
                }
            }
        }
        if siri::pronta() {
            groups.push(("Siri".into(), vec![res(Kind::Ai, &format!("{}{}{}", tr("Perguntar à Siri: “"), st.query, tr("”")), &st.query.clone(), "", 0)]));
        }
        groups.push((tr("Sugestões do Google"), web));
    }
    // macOS 27: uma lista só, sem cabeçalhos, sem o cartão do melhor resultado e sem miniaturas
    let flat = liquid::golden();
    for (g, (head, list)) in groups.into_iter().enumerate() {
        let card = top.is_some() && g == 0 && !flat;
        let tiles = !flat && head == section(Kind::Image);
        if !card && !flat {
            let mut hr = row(&head, -1, RowType::Head);
            hr.sect = KINDS.iter().take(7).find(|k| section(**k) == head).map(|k| *k as i32).unwrap_or(-1);
            st.rows.push(hr);
        }
        for r in list {
            push_res(r, if card { RowType::Card } else if tiles { RowType::Tile } else { RowType::Row });
        }
    }
    st.sel = st.rows.iter().position(|r| r.res >= 0).map(|x| x as i32).unwrap_or(-1);
    let pedidos: Vec<(Res, i32)> = st.rows.iter().filter(|r| r.res >= 0).take(16).map(|r| (st.res[r.res as usize].clone(), if r.ty == RowType::Tile { 160 } else { 64 })).collect();
    for (r, px) in pedidos {
        request_icon(&r, px);
    }
}
/// posições de tudo no conteúdo (a partir do topo da lista); devolve a altura total
fn layout() -> f32 {
    let st = s();
    let w_ = st.w;
    if liquid::leopard() {
        let mut y = 4.0;
        let mut first = true;
        for r in st.rows.iter_mut() {
            if r.ty == RowType::Head {
                if !first {
                    y += 5.0;
                }
                r.r = rf(0.0, y, w_, y);
                first = false;
                continue;
            }
            if r.ty == RowType::App || r.ty == RowType::Mode {
                r.r = rf(0.0, 0.0, 0.0, 0.0);
                continue;
            }
            r.r = rf(0.0, y, w_, y + LEO_ROW);
            y += LEO_ROW;
            first = false;
        }
        return y + 4.0;
    }
    let gg = liquid::golden();
    let mut y = if gg {
        if st.mode == 1 {
            17.5
        } else if has_chips() {
            7.5
        } else {
            8.0
        }
    } else {
        8.0
    };
    let mut x = PAD;
    let mut in_tiles = false;
    // macOS 27 (Apps.png): 7 colunas de 115 a 18,5 da borda, fileiras de 102
    let gpad = if gg { 18.5 } else { PAD };
    let cell_w = if gg { 115.0 } else { (w_ - 2.0 * PAD) / APP_COLS };
    let cell_h = if gg { 102.0 } else { APP_CELL_H };
    let mut col = 0;
    let card_h = st.card_h;
    for r in st.rows.iter_mut() {
        if r.ty == RowType::App {
            if r.sect == 8 && col > 0 {
                col = 0;
                y += cell_h;
            }
            if r.sect == 8 {
                y += 15.0;
            }
            if col == APP_COLS as i32 {
                col = 0;
                y += cell_h;
            }
            r.r = rf(gpad + col as f32 * cell_w, y, gpad + (col + 1) as f32 * cell_w, y + cell_h);
            col += 1;
            continue;
        }
        if col > 0 {
            y += cell_h;
            col = 0;
        }
        if r.ty == RowType::Tile {
            if !in_tiles {
                x = PAD + 4.0;
                in_tiles = true;
            }
            if x + TILE > w_ - PAD {
                x = PAD + 4.0;
                y += TILE + TILE_GAP;
            }
            r.r = rf(x, y, x + TILE, y + TILE);
            x += TILE + TILE_GAP;
            continue;
        }
        if in_tiles {
            y += TILE + TILE_GAP;
            in_tiles = false;
        }
        let h = match r.ty {
            RowType::Mode => 47.0,
            RowType::Head => HEAD_H,
            RowType::Card => card_h,
            _ if gg => card_h,
            _ => ROW_H,
        };
        r.r = rf(PAD, y, w_ - PAD, y + h);
        y += h + if r.ty == RowType::Card { 4.0 } else { 0.0 };
    }
    if in_tiles {
        y += TILE + TILE_GAP;
    }
    if col > 0 {
        y += cell_h;
    }
    y + 6.0
}
fn panel_h() -> f32 {
    let st = s();
    if st.rows.is_empty() && !has_chips() {
        return st.field_h;
    }
    let lt = list_top();
    lt + (st.list_max - (lt - st.field_h - 1.0)).min(layout())
}
fn sc() -> f32 {
    if s().foto.is_some() {
        return ui::foto_scale();
    }
    // a escala do monitor onde a janela esta (a da janela pode ser a do monitor antigo ate o WM_DPICHANGED)
    let w = s().wnd;
    if w.0.is_null() {
        return ui::scale(w);
    }
    ui::scale_mon(unsafe { MonitorFromWindow(w, MONITOR_DEFAULTTOPRIMARY) })
}
#[derive(Clone, Copy)]
struct Pal {
    tint: Cor,
    text: Cor,
    text2: Cor,
    sep: Cor,
    sel: Cor,
    hi: Cor,
    card: Cor,
    place: Cor,
}
fn colors() -> Pal {
    let p = |a: [Cor; 8]| Pal { tint: a[0], text: a[1], text2: a[2], sep: a[3], sel: a[4], hi: a[5], card: a[6], place: a[7] };
    // macOS 27: sempre escuro e esfumado, com texto branco, também no modo claro
    if liquid::golden() {
        return p([col(0.09, 0.07, 0.06, 0.42), col(1.0, 1.0, 1.0, 0.95), col(1.0, 1.0, 1.0, 0.55), col(1.0, 1.0, 1.0, 0.10), crate::ui::destaque_ou(col(0.04, 0.45, 0.96, 1.0)), col(1.0, 1.0, 1.0, 0.14), col(1.0, 1.0, 1.0, 0.08), col(1.0, 1.0, 1.0, 0.50)]);
    }
    if ui::dark() {
        return p([col(0.12, 0.12, 0.13, 0.62), col(1.0, 1.0, 1.0, 0.92), col(1.0, 1.0, 1.0, 0.50), col(1.0, 1.0, 1.0, 0.10), crate::ui::destaque_ou(col(0.04, 0.40, 0.86, 1.0)), col(1.0, 1.0, 1.0, 0.12), col(1.0, 1.0, 1.0, 0.07), col(1.0, 1.0, 1.0, 0.32)]);
    }
    p([col(0.97, 0.97, 0.98, 0.62), col(0.0, 0.0, 0.0, 0.86), col(0.0, 0.0, 0.0, 0.48), col(0.0, 0.0, 0.0, 0.10), crate::ui::destaque_ou(col(0.04, 0.45, 0.93, 1.0)), col(0.0, 0.0, 0.0, 0.09), col(1.0, 1.0, 1.0, 0.55), col(0.0, 0.0, 0.0, 0.28)])
}
unsafe fn text(rt: &ID2D1RenderTarget, t: &str, tf: &IDWriteTextFormat, r: RectF, br: &ID2D1SolidColorBrush, c: Cor) {
    br.SetColor(&c);
    rt.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
/// nome com o trecho digitado em negrito ("zoom preços"), como no Mac
unsafe fn name_text(rt: &ID2D1RenderTarget, t: &str, tf: &IDWriteTextFormat, r: RectF, br: &ID2D1SolidColorBrush, c: Cor) {
    let tw = w(t);
    let Ok(lay) = ui::dw().CreateTextLayout(&tw, tf, r.right - r.left, r.bottom - r.top) else { return };
    let q = fold(&s().query).trim_end().to_string();
    if !q.is_empty() {
        let ft = fold(t);
        if let Some(at) = ft.find(&q) {
            // posição em UTF-16 (o fold tira só acentos: mesma contagem de caracteres)
            let at16: usize = ft[..at].chars().map(|ch| ch.len_utf16()).sum();
            let n16: usize = q.chars().map(|ch| ch.len_utf16()).sum();
            let _ = lay.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_RANGE { startPosition: at16 as u32, length: n16 as u32 });
        }
    }
    br.SetColor(&c);
    rt.DrawTextLayout(pt(r.left, r.top), &lay, br, D2D1_DRAW_TEXT_OPTIONS_CLIP);
}
unsafe fn grad(rt: &ID2D1RenderTarget, a: Ponto, b: Ponto, st: &[(f32, Cor)]) -> Option<ID2D1LinearGradientBrush> {
    let stops: Vec<D2D1_GRADIENT_STOP> = st.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
    let gs = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
    rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: a, endPoint: b }, None, &gs).ok()
}
fn sym(rt: &ID2D1RenderTarget, name: &str, r: RectF, br: &ID2D1SolidColorBrush) -> bool {
    unsafe { simbolo::draw(rt, name, r, &br.cast().unwrap()) }
}
unsafe fn draw_icon(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, r: &Res, bx: RectF, p: &Pal) {
    if r.kind == Kind::Ai {
        br.SetColor(&col(0.62, 0.38, 1.0, 1.0));
        let k = (bx.right - bx.left) * 0.12;
        sym(rt, "apple.intelligence", rf(bx.left + k, bx.top + k, bx.right - k, bx.bottom - k), br);
        return;
    }
    if matches!(r.kind, Kind::Calc | Kind::Web | Kind::Timer) {
        br.SetColor(&p.text2);
        let k = (bx.right - bx.left) * 0.12;
        let inn = rf(bx.left + k, bx.top + k, bx.right - k, bx.bottom - k);
        if !sym(rt, match r.kind {
            Kind::Web => "globe",
            Kind::Timer => "timer",
            _ => "plus.magnifyingglass",
        }, inn, br) {
            rt.DrawEllipse(&ell(pt((inn.left + inn.right) / 2.0, (inn.top + inn.bottom) / 2.0), (inn.right - inn.left) / 2.0, (inn.bottom - inn.top) / 2.0), br, 1.0, None);
        }
        return;
    }
    let st_ = if r.kind == Kind::App { icon_state(r) } else { 0 };
    if st_ != 0 {
        // Tahoe: ícone fora do padrão (ou nenhum) num quadrado arredondado cinza
        let sz = bx.right - bx.left;
        let q = rf(bx.left + sz * 0.10, bx.top + sz * 0.10, bx.right - sz * 0.10, bx.bottom - sz * 0.10);
        let qw = q.right - q.left;
        let rad = qw * 0.225;
        if let Some(lg) = grad(rt, pt(0.0, q.top), pt(0.0, q.bottom), &[(0.0, col(0.93, 0.93, 0.94, 1.0)), (1.0, col(0.80, 0.80, 0.82, 1.0))]) {
            rt.FillRoundedRectangle(&comum::rr(q, rad, rad), &lg);
        }
        br.SetColor(&col(0.0, 0.0, 0.0, 0.10));
        rt.DrawRoundedRectangle(&comum::rr(q, rad, rad), br, (sz / 96.0).max(0.5), None);
        let (cx, cy) = ((q.left + q.right) / 2.0, (q.top + q.bottom) / 2.0);
        if let Some(b) = if st_ == 1 { icon_for(rt, r) } else { None } {
            let bs = b.GetSize();
            let k = qw * 0.70 / bs.width.max(bs.height);
            let (dw, dh) = (bs.width * k, bs.height * k);
            rt.DrawBitmap(&b, Some(&rf(cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        } else {
            // sem ícone: a inicial
            let ini: String = r.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
            br.SetColor(&col(0.35, 0.35, 0.38, 1.0));
            thread_local!(static BIG: IDWriteTextFormat = {
                let f = ui::format(30.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, DWRITE_TEXT_ALIGNMENT_CENTER);
                unsafe { let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER); }
                f
            });
            let big = BIG.with(|b| b.clone());
            let k = sz / 64.0;
            let mut old = Matrix3x2::default();
            rt.GetTransform(&mut old);
            rt.SetTransform(&mat::mul(&mat::scale(k, k, cx, cy), &old));
            rt.DrawText(&w(&ini), &big, &rf(cx - 32.0, cy - 32.0, cx + 32.0, cy + 32.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
            rt.SetTransform(&old);
        }
        return;
    }
    if let Some(b) = icon_for(rt, r) {
        if r.kind == Kind::Image {
            // miniatura: preenche o quadrado, cortando o que sobra
            let sz = b.GetSize();
            let (bw, bh) = (bx.right - bx.left, bx.bottom - bx.top);
            let k = (bw / sz.width).max(bh / sz.height);
            let (dw, dh, cx, cy) = (sz.width * k, sz.height * k, (bx.left + bx.right) / 2.0, (bx.top + bx.bottom) / 2.0);
            rt.PushAxisAlignedClip(&bx, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.DrawBitmap(&b, Some(&rf(cx - dw / 2.0, cy - dh / 2.0, cx + dw / 2.0, cy + dh / 2.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            rt.PopAxisAlignedClip();
        } else {
            let dst = if matches!(r.kind, Kind::App | Kind::Setting) && !icon_is_mac(r) {
                let m = (bx.right - bx.left) * 0.10;
                rf(bx.left + m, bx.top + m, bx.right - m, bx.bottom - m)
            } else {
                bx
            };
            if let Ok(dc) = rt.cast::<ID2D1DeviceContext>() {
                dc.DrawBitmap(&b, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
            } else {
                rt.DrawBitmap(&b, Some(&dst), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        }
        return;
    }
    if r.kind == Kind::Folder {
        ui::draw_folder(rt, bx, 0);
    }
}
/// o que vai à direita da linha: a pasta do arquivo, "Ajustes do Sistema", ↗ na web
fn accessory(r: &Res) -> String {
    match r.kind {
        Kind::App | Kind::Ai => String::new(),
        Kind::Setting => {
            if eh_win(&r.target) {
                nome_win()
            } else {
                tr("Ajustes do Sistema")
            }
        }
        Kind::Web => "\u{2197}".into(),
        Kind::Calc => tr("Calculadora"),
        Kind::Timer => tr("Relógio"),
        _ => r.detail.rsplit('\\').next().unwrap_or(&r.detail).to_string(),
    }
}
// ---- Tahoe: a cápsula comprida; com o ponteiro em cima, a ponta recua e a gota se divide nos quatro círculos
fn compact() -> bool {
    let st = s();
    liquid::on() && !liquid::golden() && st.query.is_empty() && st.mode == 0 && st.h <= st.field_h + 1.5
}
fn since() -> f32 {
    ((anim::now() - s().reveal_at) / 1000.0) as f32
}
/// 0 = ainda na gota, 1 = no lugar. Medido quadro a quadro num vídeo do Tahoe (30 fps): a cauda já se forma enquanto
/// a ponta recua (40 ms); em ~100 ms são quatro contas grudadas, com 65 % da altura; o fio solta da cápsula em ~170 ms,
/// as contas se separam em ~200-240 ms e param em ~300 ms, sem quicar. Sem espera no começo: as da direita atrasam
/// um pouco, o que afina a cauda para a ponta
/// vidro real no monitor onde o Spotlight está? Nos outros monitores o vidro dele é o fosco, mesmo com o ajuste ligado
fn real_aqui() -> bool {
    backdrop::real_em(s().back)
}
/// "Animações líquidas" com o vidro real: os círculos são as gotas do SplitButton do rust-glass
fn liq_gotas() -> bool {
    comum::liquido::ligado() && liquid::on() && !liquid::leopard() && real_aqui()
}
/// a mola das gotas do SplitButton também nos temas sem o vidro (só o movimento; os círculos continuam os do tema)
fn mola_gotas() -> bool {
    liq_gotas() || (comum::liquido::em_tudo() && !anim::reduce_motion())
}
fn circ_e(i: i32) -> f32 {
    if !s().reveal {
        return 0.0;
    }
    if mola_gotas() {
        // cada gota sai um pouco depois da anterior: mola 0,40 + 0,055 × i s, amortecimento 0,72 (SplitButton)
        let t = comum::liquido::tuning(comum::liquido::Tuning::new(0.40 + 0.055 * i as f32, 0.72));
        return anim::spring(since(), t.response, t.damping);
    }
    let t = since() - i as f32 * 0.015;
    if t <= 0.0 {
        0.0
    } else if t > 1.2 {
        1.0
    } else {
        anim::spring(t, 0.36, 0.92)
    }
}
fn goo_animating() -> bool {
    s().reveal && anim::now() - s().reveal_at < if mola_gotas() { 1400.0 } else { 650.0 }
}
fn pill_w() -> f32 {
    let st = s();
    st.w - 4.0 * (st.field_h + st.circ_gap)
}
/// 0 cápsula, 1 painel
fn morph_t() -> f32 {
    let st = s();
    if liquid::on() && !liquid::golden() && st.pill >= 0.0 {
        ((st.pill - pill_w()) / (st.w - pill_w())).clamp(0.0, 1.0)
    } else {
        1.0
    }
}
fn circle_rect(i: i32) -> RectF {
    let st = s();
    let x = pill_w() + st.circ_gap + i as f32 * (st.field_h + st.circ_gap);
    rf(x, 0.0, x + st.field_h, st.field_h)
}
/// o círculo i agora (DIP): começa agrupado logo depois da ponta da cápsula (a gota), cresce e vai para o lugar
fn circle_now(i: i32, cdx: f32) -> RectF {
    let fh = s().field_h;
    if mola_gotas() {
        // SplitButton: a gota sai da ponta da cápsula com 45 % do tamanho e anda até o lugar (pode passar e voltar)
        let c = circle_rect(i);
        let t = circ_e(i);
        let xf = (c.left + c.right) / 2.0 + cdx;
        let x0 = cap_end(pill_w() + cdx) - fh / 2.0;
        let cx = x0 + (xf - x0) * t;
        let r = fh * (0.45 + 0.55 * t.clamp(0.0, 1.0)) / 2.0;
        return rf(cx - r, fh / 2.0 - r, cx + r, fh / 2.0 + r);
    }
    let c = circle_rect(i);
    let (e, r) = (circ_e(i), fh / 2.0);
    let xf = (c.left + c.right) / 2.0 + cdx;
    let c0 = circle_rect(0);
    let x0 = (c0.left + c0.right) / 2.0 + cdx;
    let xs = x0 - r * 0.55 + (xf - x0) * 0.62;
    let cx = xs + (xf - xs) * e;
    let grow = 0.40 + 0.60 * e.min(1.0); // a cauda começa fina (no vídeo, ~45 % da altura) e as contas crescem no lugar
    let sp = (e * (1.0 - e) * 4.0).clamp(0.0, 1.0);
    let (rx, ry) = (r * grow * (1.0 + 0.10 * sp), r * grow * (1.0 - 0.05 * sp));
    rf(cx - rx, fh / 2.0 - ry, cx + rx, fh / 2.0 + ry)
}
/// a ponta direita da cápsula: comprida até o ponteiro chegar; depois recua rápido, passa um pouco e volta
fn cap_end(pw: f32) -> f32 {
    let st = s();
    if !st.reveal {
        return st.w;
    }
    st.w - (st.w - pw) * anim::spring(since(), 0.18, 0.92) // ~100 ms, quase sem passar do ponto (no vídeo, nada)
}
fn mode_name(m: i32) -> String {
    match m {
        1 => tr("Aplicativos"),
        2 => tr("Arquivos"),
        3 => tr("Ações"),
        _ if liquid::golden() => tr("Pesquisar ou Perguntar"),
        _ => tr("Busca do Spotlight"),
    }
}
fn mode_symbol(m: i32) -> &'static str {
    match m {
        1 => "square.grid.2x2",
        2 => "folder",
        3 => "slider.horizontal.3",
        _ => "magnifyingglass",
    }
}
/// Tahoe: o campo sozinho é uma cápsula; com resultados, o vidro cresce com cantos grandes (28 → 26)
fn spot_r(h: f32) -> f32 {
    if !liquid::on() {
        return RADIUS;
    }
    let fh = s().field_h;
    let k = ((h - fh) / 40.0).clamp(0.0, 1.0);
    fh / 2.0 + (26.0 - fh / 2.0) * k
}
fn transition() -> (f32, f32) {
    let st = s();
    if st.foto.is_some() {
        return (1.0, 1.0);
    }
    let now = anim::now();
    let p = anim::painel_classico(st.open, st.open_at, st.close_at, now); // fechar no meio da abertura: sai de onde estava
    (p.fade, p.scale)
}
fn push_op(dc: &ID2D1DeviceContext, op: f32, mask: Option<&ID2D1Brush>) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(mask.cloned()), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    unsafe { dc.PushLayer(&lp, None) };
}
/// Leopard: o menu do Spotlight do 10.5 (branco, preso na barra, "Spotlight" em negrito, campo em pílula com o anel azul,
/// a coluna cinza das categorias e a escolhida em degradê azul)
fn paint_leopard() {
    let st = s();
    let k = sc();
    let (wpx, hpx) = ((st.w * k).round() as i32, (st.win_h * k).round() as i32);
    unsafe {
        if !st.back.0.is_null() && IsWindowVisible(st.back).as_bool() {
            let _ = ShowWindow(st.back, SW_HIDE);
        }
    }
    if let Some(fp) = st.foto {
        st.s.foto_pos = fp;
    }
    let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let p = colors();
    unsafe {
        let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else {
            ui::gpu_end(&mut st.s);
            return;
        };
        let (fade, _) = transition();
        push_op(&dc, fade, None);
        thread_local!(static TFS: (IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat) = {
            let h = ui::format_face("Lucida Sans Unicode", 11.0, DWRITE_FONT_WEIGHT_NORMAL);
            unsafe { let _ = comum::cjk::alinhar(&h, DWRITE_TEXT_ALIGNMENT_TRAILING); }
            let all = (ui::format_face("Lucida Sans Unicode", 13.0, DWRITE_FONT_WEIGHT_BOLD), ui::format_face("Lucida Sans Unicode", 12.0, DWRITE_FONT_WEIGHT_NORMAL), h);
            unsafe {
                for f in [&all.0, &all.1, &all.2] {
                    let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    let _ = comum::cjk::quebrar(f, DWRITE_WORD_WRAPPING_NO_WRAP);
                }
            }
            all
        });
        let (tf_b, tf_n, tf_h) = TFS.with(|t| t.clone());
        let fh = st.field_h;
        let w_ = st.w;
        let h = fh.max(st.h);
        const RR: f32 = 5.0;
        br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
        dc.FillRoundedRectangle(&comum::rr(rf(1.0, 2.0, w_ - 1.0, h + 2.0), RR, RR), &br);
        br.SetColor(&col(1.0, 1.0, 1.0, 0.97));
        dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, w_, h), RR, RR), &br);
        dc.FillRectangle(&rf(0.0, 0.0, w_, RR), &br);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.30));
        dc.DrawRoundedRectangle(&comum::rr(rf(0.5, -RR, w_ - 0.5, h - 0.5), RR, RR), &br, 1.0, None);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.88));
        dc.DrawText(&w("Spotlight"), &tf_b, &rf(12.0, 0.0, 100.0, fh), &br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        let f = rf(96.0, (fh - 20.0) / 2.0, w_ - 10.0, (fh + 20.0) / 2.0);
        let fr = (f.bottom - f.top) / 2.0;
        br.SetColor(&col(0.36, 0.60, 0.95, 0.75));
        dc.DrawRoundedRectangle(&comum::rr(rf(f.left - 1.5, f.top - 1.5, f.right + 1.5, f.bottom + 1.5), fr + 1.5, fr + 1.5), &br, 3.0, None);
        br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        dc.FillRoundedRectangle(&comum::rr(f, fr, fr), &br);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.10));
        dc.FillRectangle(&rf(f.left + fr * 0.6, f.top + 1.0, f.right - fr * 0.6, f.top + 3.0), &br);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.45));
        dc.DrawRoundedRectangle(&comum::rr(rf(f.left + 0.5, f.top + 0.5, f.right - 0.5, f.bottom - 0.5), fr - 0.5, fr - 0.5), &br, 1.0, None);
        br.SetColor(&col(0.25, 0.25, 0.27, 1.0));
        let my = (f.top + f.bottom) / 2.0;
        dc.DrawEllipse(&ell(pt(f.left + 12.0, my - 1.0), 4.0, 4.0), &br, 1.5, None);
        dc.DrawLine(pt(f.left + 15.0, my + 2.0), pt(f.left + 18.0, my + 5.0), &br, 1.8, None);
        let trr = rf(f.left + 24.0, f.top, f.right - 8.0, f.bottom);
        let tw = ui::text_width(&tf_n, &st.query);
        if st.sel_all && !st.query.is_empty() {
            br.SetColor(&col(0.36, 0.60, 0.95, 0.35));
            dc.FillRectangle(&rf(trr.left, f.top + 3.0, trr.left + tw, f.bottom - 3.0), &br);
        }
        br.SetColor(&col(0.0, 0.0, 0.0, 0.9));
        dc.DrawText(&w(&st.query), &tf_n, &trr, &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        if st.caret_on && !st.sel_all {
            dc.FillRectangle(&rf(trr.left + tw + 0.5, f.top + 4.0, trr.left + tw + 1.5, f.bottom - 4.0), &br);
        }
        if h > fh + 2.0 {
            let top = list_top();
            br.SetColor(&col(0.0, 0.0, 0.0, 0.14));
            dc.FillRectangle(&rf(0.0, top - 1.0, w_, top), &br);
            dc.PushAxisAlignedClip(&rf(0.0, top, w_, h - 1.0), D2D1_ANTIALIAS_MODE_ALIASED);
            br.SetColor(&col(0.93, 0.93, 0.94, 1.0));
            dc.FillRectangle(&rf(0.0, top, LEO_COL, h), &br);
            br.SetColor(&col(0.0, 0.0, 0.0, 0.10));
            dc.FillRectangle(&rf(LEO_COL, top, LEO_COL + 1.0, h), &br);
            let mut head = String::new();
            let (mut first_of_sect, mut first_sect) = (false, true);
            for i in 0..st.rows.len() {
                let rw = st.rows[i].clone();
                if rw.ty == RowType::Head {
                    head = rw.head.clone();
                    first_of_sect = true;
                    if !first_sect {
                        let ly = top + rw.r.top - st.scroll - 2.5;
                        br.SetColor(&col(0.0, 0.0, 0.0, 0.10));
                        dc.FillRectangle(&rf(0.0, ly, w_, ly + 1.0), &br);
                    }
                    first_sect = false;
                    continue;
                }
                if rw.res < 0 || rw.r.bottom <= rw.r.top {
                    continue;
                }
                let r = rf(rw.r.left, top + rw.r.top - st.scroll, rw.r.right, top + rw.r.bottom - st.scroll);
                if r.bottom < top || r.top > h {
                    first_of_sect = false;
                    continue;
                }
                let sel = i as i32 == st.sel;
                if sel {
                    if let Some(lb) = grad(&rt, pt(0.0, r.top), pt(0.0, r.bottom), &[(0.0, col(0.39, 0.56, 0.96, 1.0)), (1.0, col(0.13, 0.35, 0.88, 1.0))]) {
                        dc.FillRectangle(&rf(LEO_COL + 1.0, r.top, w_, r.bottom), &lb);
                    }
                }
                if first_of_sect {
                    let hh = if rw.ty == RowType::Card { tr("Melhor Resultado") } else { head.clone() };
                    br.SetColor(&col(0.0, 0.0, 0.0, 0.55));
                    dc.DrawText(&w(&hh), &tf_h, &rf(4.0, r.top, LEO_COL - 8.0, r.bottom), &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
                    first_of_sect = rw.ty == RowType::Card;
                }
                let rs = st.res[rw.res as usize].clone();
                draw_icon(&rt, &br, &rs, rf(LEO_COL + 8.0, r.top + 2.0, LEO_COL + 24.0, r.top + 18.0), &p);
                br.SetColor(&if sel { col(1.0, 1.0, 1.0, 1.0) } else { col(0.0, 0.0, 0.0, 0.9) });
                dc.DrawText(&w(&rs.name), &tf_n, &rf(LEO_COL + 30.0, r.top, w_ - 8.0, r.bottom), &br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
            }
            dc.PopAxisAlignedClip();
        }
        dc.PopLayer();
    }
    ui::gpu_end(&mut st.s);
}
/// tinta do vidro no Golden Gate: a medida (0,09; 0,07; 0,06 a 42 %) e, com o fundo claro, até 78 % (issue #26)
fn tinta_gg() -> Cor {
    let a = 0.42 + ((s().fundo_lum - 0.35) / 0.45).clamp(0.0, 1.0) * 0.36;
    col(0.09, 0.07, 0.06, a)
}
fn tahoe_tint() -> Cor {
    let gg = liquid::golden();
    if gg {
        tinta_gg()
    } else if !liquid::on() {
        colors().tint
    } else if ui::dark() {
        col(0.148, 0.148, 0.155, 0.81)
    } else {
        col(0.986, 0.986, 0.99, 0.74)
    }
}
pub fn paint() {
    let st = s();
    if !st.visible {
        return;
    }
    if liquid::leopard() {
        paint_leopard();
        return;
    }
    *LAST_GLASS_PAINT.get() = anim::now();
    let k = sc();
    let (wpx, hpx) = ((st.w * k).round() as i32, (st.win_h * k).round() as i32);
    // desenho dentro do vidro (mesmo quadro que ele); a janela de cima fica vazia, só para o mouse e o teclado
    let mut dc = if st.glass && st.foto.is_none() { backdrop::content_begin(st.back, wpx, hpx, k) } else { None };
    let in_glass = dc.is_some();
    st.no_vidro = in_glass;
    static SWAP_CLEARED: AtomicBool = AtomicBool::new(false);
    if in_glass && !SWAP_CLEARED.swap(true, Ordering::Relaxed) {
        if ui::gpu_begin(&mut st.s, wpx, hpx, k).is_some() {
            ui::gpu_end(&mut st.s);
        }
    }
    if let Some(fp) = st.foto {
        st.s.foto_pos = fp;
    }
    if dc.is_none() {
        dc = ui::gpu_begin(&mut st.s, wpx, hpx, k);
    }
    let Some(dc) = dc else { return };
    let mut pieces: Vec<backdrop::Piece> = Vec::new();
    let (fade, scale) = transition();
    unsafe {
        paint_on(&dc, in_glass, fade, scale, k, &mut pieces);
    }
    if in_glass {
        backdrop::content_end(st.back);
        COMMIT_PENDENTE.store(true, Ordering::Release);
        *COMMIT_AT.get() = anim::now();
        backdrop::after_commit(st.wnd, WM_SP_COMMIT);
    } else {
        ui::gpu_end(&mut st.s);
    }
    if st.foto.is_some() || !st.glass {
        return;
    }
    // o vidro acompanha: mesma altura, opacidade e escala
    let h = st.h;
    let tint = tahoe_tint();
    let pw = if liquid::on() { pill_w().max(st.w.min(st.pill)) } else { st.w };
    let compact_ = liquid::on() && morph_t() < 0.995;
    let real = real_aqui();
    let goo = compact_ && goo_animating() && (1.0 - morph_t()) > 0.04;
    let fpw_key = if liquid::golden() && (real || !compact_) { st.w.min(GG_BAR_W) } else { pw };
    let bkey = BackdropKey {
        mode: if compact_ { if real { 1 } else { 5 } } else if liquid::golden() && (real || !compact_) { 2 } else if liquid::on() && real { 3 } else { 4 },
        w: (st.w * k).to_bits(),
        h: (h * k).to_bits(),
        pw: (pw * k).to_bits(),
        tint: [tint.r.to_bits(), tint.g.to_bits(), tint.b.to_bits(), tint.a.to_bits()],
        reveal: st.reveal,
        broken: st.broken,
        fg: [fpw_key.to_bits(), st.field_h.to_bits()],
    };
    if goo || LAST_BACKDROP.get().as_ref() != Some(&bkey) {
        *LAST_BACKDROP.get() = if goo { None } else { Some(bkey) };
        if compact_ {
            // issue #1419: com ou sem o vidro real. Sem ele o vidro era só a cápsula, e o recorte dela apagava os quatro
            // círculos (fundo, contorno e símbolo); o fosco não tem a gosma: cada círculo é uma peça também em movimento
            let cw = cap_end(pw);
            let ca = 1.0 - morph_t();
            let cdx = pw - pill_w();
            let mut pcs = Vec::new();
            if real && comum::liquido::ligado() && !liquid::leopard() {
                // "Animações líquidas": a cápsula e os quatro círculos são um vidro só do rust-glass (SplitButton): as
                // formas se fundem por mínimo suave como gotas; a atração só existe enquanto elas se mexem
                use comum::liquido::{Corner, Material, Vidro};
                let cap = rf(0.0, 0.0, cw, h);
                let mut v = Vidro::new(cap, Corner::Capsule, Material::REGULAR).darkness(ui::dark() as u32 as f32);
                if ca > 0.04 && (st.reveal || goo_animating()) {
                    for i in 0..4 {
                        let c = circle_now(i, cdx);
                        let (cx, cy, r) = ((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0, (c.right - c.left) / 2.0 * ca);
                        v = v.com(rf(cx - r, cy - r, cx + r, cy + r), Corner::Capsule, None);
                    }
                }
                // a atração só existe com as gotas em movimento: nenhuma dentro da principal, nenhuma depois de
                // separadas (SplitButton: 22 × smoothstep(0, 0,25, a da frente) × (1 − smoothstep(0,55, 0,96, a de trás)))
                let (mut lead, mut tail) = (0.0f32, 1.0f32);
                for i in 0..4 {
                    let t = circ_e(i).clamp(0.0, 1.0);
                    lead = lead.max(t);
                    tail = tail.min(t);
                }
                v.fuse = 22.0 * comum::liquido::smoothstep(0.0, 0.25, lead) * (1.0 - comum::liquido::smoothstep(0.55, 0.96, tail));
                pcs.push(backdrop::Piece { r: rf(0.0, 0.0, st.w * k, h * k), radius: h / 2.0 * k, camadas: vec![backdrop::Camada::Vidro(v, 0)], ..Default::default() });
            } else if real && goo_animating() && ca > 0.04 {
                let mut g = backdrop::Piece { r: rf(0.0, 0.0, st.w * k, h * k), radius: h / 2.0 * k, goo: true, cap: rf(0.0, 0.0, cw * k, h * k), cap_r: h / 2.0 * k, broken: st.broken, ..Default::default() };
                for i in 0..4 {
                    let c = circle_now(i, cdx);
                    g.circ.push(ell(pt((c.left + c.right) / 2.0 * k, (c.top + c.bottom) / 2.0 * k), (c.right - c.left) / 2.0 * ca * k, (c.bottom - c.top) / 2.0 * ca * k));
                }
                pcs.push(g);
            } else {
                pcs.push(backdrop::Piece { r: rf(0.0, 0.0, cw * k, h * k), radius: spot_r(h).min(h / 2.0) * k, ..Default::default() });
                // Discord (3mk, Tahoe): parados, os quatro círculos não tinham vidro nem fundo (o liquid::tile só sai sem o
                // vidro real) e sumiam sobre um fundo branco; agora cada um é uma peça de vidro como a cápsula
                if st.reveal && ca > 0.04 {
                    for i in 0..4 {
                        let c = circle_now(i, cdx);
                        let cr = (c.bottom - c.top) / 2.0;
                        pcs.push(backdrop::Piece { r: rf(c.left * k, c.top * k, c.right * k, c.bottom * k), radius: cr * k, ..Default::default() });
                    }
                }
            }
            backdrop::set_pieces(st.back, st.w * k, h * k, &pcs, tint, 10.0);
        } else if liquid::golden() && (real || !compact_) {
            // o campo e o painel de baixo são duas peças, com ou sem o vidro real (GitLab #16: sem ele o vidro era um
            // retângulo só, da largura do painel, e ficava um desfoque largo dos dois lados do campo, mais estreito)
            let fpw = st.w.min(GG_BAR_W);
            let fx = (st.w - fpw) / 2.0;
            let mut pcs = vec![backdrop::Piece { r: rf(fx * k, 0.0, (fx + fpw) * k, st.field_h * k), radius: st.field_h / 2.0 * k, ..Default::default() }];
            if h > st.field_h + 1.5 {
                pcs.push(backdrop::Piece { r: rf(0.0, (st.field_h + st.gg_gap) * k, st.w * k, h * k), radius: 30.0 * k, ..Default::default() });
            }
            backdrop::set_pieces(st.back, st.w * k, h * k, &pcs, tint, 10.0);
        } else if liquid::on() && real {
            backdrop::set_pieces(st.back, st.w * k, h * k, &[backdrop::Piece { r: rf(0.0, 0.0, pw * k, h * k), radius: spot_r(h) * k, ..Default::default() }], tint, 10.0);
        } else {
            backdrop::set(st.back, pw * k, h * k, spot_r(h) * k, tint);
        }
    }
    let _ = pieces;
    let fkey = (fade, scale, st.w * k / 2.0, st.field_h * k / 2.0);
    if *LAST_FADE.get() != fkey {
        *LAST_FADE.get() = fkey;
        backdrop::fade(st.back, fade, scale, fkey.2, fkey.3);
    }
}
#[allow(clippy::too_many_lines)]
unsafe fn paint_on(dc: &ID2D1DeviceContext, in_glass: bool, fade: f32, scale: f32, k_: f32, _pieces: &mut Vec<backdrop::Piece>) {
    let st = s();
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let p = colors();
    let Ok(br) = dc.CreateSolidColorBrush(&p.text, None) else { return };
    let (w_, fh) = (st.w, st.field_h);
    let h = st.h;
    let gg = liquid::golden();
    let tint = tahoe_tint();
    let mut base = Matrix3x2::default();
    dc.GetTransform(&mut base);
    if !in_glass {
        dc.SetTransform(&mat::mul(&mat::scale(scale, scale, w_ / 2.0, fh / 2.0), &base));
        push_op(dc, fade, None);
    }
    // na foto, o vidro da janela de baixo
    if st.foto.is_some() {
        if gg {
            let fpw = w_.min(GG_BAR_W);
            let fx = (w_ - fpw) / 2.0;
            backdrop::foto_vidro(dc, rf(fx, 0.0, fx + fpw, fh), fh / 2.0, tint);
            if h > fh + 1.5 {
                backdrop::foto_vidro(dc, rf(0.0, fh + st.gg_gap, w_, h), 30.0, tint);
            }
        } else {
            let pw = if liquid::on() { pill_w().max(w_.min(st.pill)) } else { w_ };
            backdrop::foto_vidro(dc, rf(0.0, 0.0, pw, h), spot_r(h), tint);
            if liquid::on() && morph_t() < 0.995 && st.reveal {
                for i in 0..4 {
                    let c = circle_now(i, pw - pill_w());
                    backdrop::foto_vidro(dc, c, (c.bottom - c.top) / 2.0, tint);
                }
            }
        }
    }
    let r_ = spot_r(h);
    let mt = morph_t();
    let pw = if liquid::on() { pill_w().max(w_.min(st.pill)) } else { w_ };
    let compact_ = liquid::on() && mt < 0.995;
    let (ca, cdx) = (1.0 - mt, pw - pill_w());
    let dark = ui::dark();
    if compact_ {
        // cápsula + 4 círculos: contorno fino em cada peça e os símbolos
        let ce = cap_end(pw);
        // o vidro do rust-glass já desenha a borda das gotas: sem o contorno de cima
        let liq_borda = liq_gotas();
        if liq_borda {
        } else if goo_animating() && ca > 0.01 {
            let cs: Vec<D2D1_ELLIPSE> = (0..4)
                .map(|i| {
                    let c = circle_now(i, cdx);
                    ell(pt((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0), (c.right - c.left) / 2.0, (c.bottom - c.top) / 2.0)
                })
                .collect();
            // pescoço que passou do ponto rompe de vez
            let (mut px, mut pr) = (ce - h / 2.0, h / 2.0);
            for (i, c) in cs.iter().enumerate() {
                let gap = (c.point.x - c.radiusX) - (px + pr);
                if gap > vidro::gosma_rompe(pr.min(c.radiusY)) {
                    st.broken |= 1 << i;
                }
                px = c.point.x;
                pr = c.radiusX;
            }
            if let Some(g) = vidro::gosma(ui::d2d(), rf(0.0, 0.0, ce, h), h / 2.0, &cs, st.broken) {
                if !real_aqui() {
                    br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.10 } else { 0.40 }));
                    dc.FillGeometry(&g, &br, None);
                }
                br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.30 } else { 0.55 }));
                dc.DrawGeometry(&g, &br, 1.0, None);
            }
        } else {
            liquid::rim(&rt, rf(0.0, 0.0, ce, h), spot_r(h).min(h / 2.0), dark, 0.8, 1.0, -1.0, -1.0);
        }
        if ca > 0.01 {
            push_op(dc, ca * ca, None);
            for i in 0..4 {
                let e = circ_e(i);
                if !st.reveal {
                    continue;
                }
                let c = circle_now(i, cdx);
                let cr = (c.bottom - c.top) / 2.0;
                if !goo_animating() && !liq_borda {
                    let hov = inside(&c, st.sp_hover);
                    let (lpx, lpy) = if st.sp_luz.x >= 0.0 { (st.sp_luz.x, st.sp_luz.y) } else { (st.sp_hover.x, st.sp_hover.y) };
                    let (lx, ly) = if hov { (((lpx - c.left) / (c.right - c.left)).clamp(0.0, 1.0), ((lpy - c.top) / (c.bottom - c.top)).clamp(0.0, 1.0)) } else { (-1.0, -1.0) };
                    liquid::rim(&rt, c, cr, dark, 0.8, if hov { 1.0 } else { 0.0 }, lx, ly);
                }
                const SYMS: [&str; 4] = ["square.grid.2x2", "folder", "slider.horizontal.3", "rectangle.on.rectangle"];
                // os símbolos chegam no fim, quando as contas já se separaram (no vídeo: borrados em ~200 ms, nítidos em ~280)
                br.SetColor(&col(p.text2.r, p.text2.g, p.text2.b, p.text2.a * ((e - 0.72) / 0.24).clamp(0.0, 1.0)));
                let (cx, sz) = ((c.left + c.right) / 2.0, 11.0);
                sym(&rt, SYMS[i as usize], rf(cx - sz, fh / 2.0 - sz, cx + sz, fh / 2.0 + sz), &br);
            }
            dc.PopLayer();
        }
    } else if liquid::on() {
        if (!backdrop::liquid() || real_aqui()) && !gg {
            liquid::rim0(&rt, rf(0.0, 0.0, w_, h), r_, dark);
        }
    } else {
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.10) });
        dc.DrawRoundedRectangle(&comum::rr(rf(0.5, 0.5, w_ - 0.5, h - 0.5), r_ - 0.5, r_ - 0.5), &br, 1.0, None);
    }
    // Golden Gate: a barra é uma cápsula escura e esfumada, com texto branco, centrada quando o painel é mais largo
    // Tahoe: na cápsula com os círculos, o campo (e o microfone) acompanha a ponta que recua com a mola; antes o
    // microfone pulava 256 px num quadro, porque st.pill vai direto para a largura curta quando o ponteiro chega
    let fpw = if gg { w_.min(GG_BAR_W) } else if compact_ { cap_end(pw).max(pill_w()) } else { pw };
    let fx0 = if gg { (w_ - fpw) / 2.0 } else { 0.0 };
    let mut pf = p;
    let mut field_old = Matrix3x2::default();
    dc.GetTransform(&mut field_old);
    if gg {
        pf.text = col(1.0, 1.0, 1.0, 0.96);
        pf.text2 = col(1.0, 1.0, 1.0, 0.62);
        pf.place = col(1.0, 1.0, 1.0, 0.50);
        let bar = rf(fx0, 0.0, fx0 + fpw, fh);
        if let Some(lb) = grad(&rt, pt(0.0, 0.0), pt(0.0, fh), &[(0.0, col(0.0, 0.0, 0.0, 0.88)), (1.0, col(0.10, 0.08, 0.07, 0.62))]) {
            dc.FillRoundedRectangle(&comum::rr(bar, fh / 2.0, fh / 2.0), &lb);
        }
        liquid::rim(&rt, bar, fh / 2.0, true, 0.8, 1.0, -1.0, -1.0);
        if h > fh + 1.5 {
            liquid::rim(&rt, rf(0.0, fh + st.gg_gap, w_, h), 30.0, dark, 0.8, 1.0, -1.0, -1.0);
        }
        dc.SetTransform(&mat::mul(&mat::trans(fx0 + 18.0, 0.0), &field_old));
    }
    // campo
    br.SetColor(&pf.text2);
    if !gg {
        sym(&rt, mode_symbol(st.mode), rf(20.0, fh / 2.0 - 12.0, 44.0, fh / 2.0 + 12.0), &br);
    } else if st.query.is_empty() && st.mode != 0 {
        sym(&rt, mode_symbol(st.mode), rf(13.5, fh / 2.0 - 12.0, 37.5, fh / 2.0 + 12.0), &br);
    }
    let mut field = if gg { rf(if st.query.is_empty() && st.mode != 0 { 58.0 } else { 20.0 }, 0.0, fpw - 38.0, fh) } else { rf(56.0, 0.0, fpw - 20.0, fh) };
    if let Some(k) = st.kw.as_ref() {
        // a palavra-chave ativa vira uma etiqueta no começo do campo; o texto segue depois dela
        let lbl = kw_label(k);
        let tfk = tf(TF_ROW);
        let tw = ui::text_width(&tfk, &lbl);
        let tag = rf(field.left, fh / 2.0 - 15.0, field.left + tw + 22.0, fh / 2.0 + 15.0);
        br.SetColor(&col(p.sel.r, p.sel.g, p.sel.b, 0.9));
        dc.FillRoundedRectangle(&comum::rr(tag, 8.0, 8.0), &br);
        text(&rt, &lbl, &tfk, rf(tag.left + 11.0, tag.top, tag.right, tag.bottom), &br, col(1.0, 1.0, 1.0, 1.0));
        field.left = tag.right + 10.0;
    }
    thread_local!(static TF_GG: IDWriteTextFormat = {
        let f = ui::fmt(22.0, DWRITE_FONT_WEIGHT_NORMAL);
        unsafe { let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER); let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_NO_WRAP); }
        f
    });
    let tf_f = if gg { TF_GG.with(|t| t.clone()) } else { tf(TF_FIELD) };
    st.mic_r = rf(0.0, 0.0, 0.0, 0.0);
    let ouvindo = voz::ouvindo();
    if (st.query.is_empty() && st.mode == 0 && st.kw.is_none()) || ouvindo {
        // o microfone (contorno) à direita: clique dita a busca
        let (mx, my) = (if gg { fpw - 50.0 - 18.0 } else { fpw - 36.0 }, fh / 2.0);
        let off = if gg { fx0 + 18.0 } else { 0.0 };
        st.mic_r = rf(mx - 18.0 + off, my - 18.0, mx + 18.0 + off, my + 18.0);
        if ouvindo {
            let kk = 0.5 + 0.5 * (anim::now() / 220.0).sin() as f32;
            br.SetColor(&col(1.0, 0.23, 0.19, 0.16 + 0.14 * kk));
            dc.FillEllipse(&ell(pt(mx, my), 15.0 + 3.0 * kk, 15.0 + 3.0 * kk), &br);
        }
        br.SetColor(&if ouvindo { col(1.0, 0.27, 0.23, 1.0) } else { pf.text2 });
        dc.DrawRoundedRectangle(&comum::rr(rf(mx - 4.5, my - 11.0, mx + 4.5, my + 3.0), 4.5, 4.5), &br, 1.6, None);
        if let Ok(pg) = ui::d2d().CreatePathGeometry() {
            if let Ok(sk) = pg.Open() {
                sk.BeginFigure(pt(mx - 8.0, my - 3.0), D2D1_FIGURE_BEGIN_HOLLOW);
                sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(mx + 8.0, my - 3.0), size: D2D_SIZE_F { width: 8.0, height: 8.0 }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
                sk.EndFigure(D2D1_FIGURE_END_OPEN);
                let _ = sk.Close();
                dc.DrawGeometry(&pg, &br, 1.6, None);
            }
        }
        dc.DrawLine(pt(mx, my + 5.0), pt(mx, my + 10.0), &br, 1.6, None);
        dc.DrawLine(pt(mx - 4.0, my + 10.5), pt(mx + 4.0, my + 10.5), &br, 1.6, None);
    }
    if let (true, Some(k)) = (st.query.is_empty(), st.kw.as_ref()) {
        text(&rt, &kw_placeholder(k), &tf_f, field, &br, pf.place);
    } else if st.query.is_empty() {
        text(&rt, &mode_name(st.mode), &tf_f, field, &br, pf.place);
        if (1..=3).contains(&st.mode) && !gg {
            thread_local!(static TF_KEY: IDWriteTextFormat = {
                let f = ui::format(13.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_TRAILING);
                unsafe { let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER); }
                f
            });
            let right = if mode_panel() && st.mode == 1 { w_ - 60.0 } else { fpw - 20.0 };
            text(&rt, &format!("Ctrl {}", st.mode), &TF_KEY.with(|t| t.clone()), rf(right - 90.0, 0.0, right, fh), &br, pf.place);
        }
    } else {
        let tw = ui::text_width(&tf_f, &st.query);
        st.campo_x = field.left + if gg { fx0 + 18.0 } else { 0.0 };
        st.campo_tf = Some(tf_f.clone());
        let selecao = if st.sel_all { Some((0, st.query.chars().count())) } else { st.cur.selecao(&st.query) };
        if let Some((a, b)) = selecao {
            br.SetColor(&col(p.sel.r, p.sel.g, p.sel.b, 0.45));
            dc.FillRectangle(&rf(field.left - 1.0 + largura_ate(&tf_f, &st.query, a), fh / 2.0 - 17.0, field.left + 1.0 + largura_ate(&tf_f, &st.query, b), fh / 2.0 + 17.0), &br);
        }
        text(&rt, &st.query, &tf_f, field, &br, pf.text);
        let no_fim = st.cur.pos(&st.query) == st.query.chars().count();
        // completa o melhor resultado em cinza ("saf" → "ari"), como no Mac
        let mut completou = false;
        let dica = st.kw.is_none() && selecao.is_none() && keyword(&st.query).is_some();
        if dica {
            // o texto é uma palavra-chave: mostra que o Tab entra no modo dela
            if let Some(k) = keyword(&st.query) {
                text(&rt, &format!("   Tab \u{21E5} {}", kw_label(&k)), &tf(TF_ROW), rf(field.left + tw + 6.0, 0.0, field.right, fh), &br, pf.place);
            }
        }
        if !dica && st.kw.is_none() && selecao.is_none() && no_fim && st.sel >= 0 && st.rows[st.sel as usize].res >= 0 {
            let r = &st.res[st.rows[st.sel as usize].res as usize];
            let (ln, lq) = (r.name.to_lowercase(), st.query.to_lowercase());
            if !matches!(r.kind, Kind::Web | Kind::Calc | Kind::Ai | Kind::Timer) && ln.starts_with(&lq) && r.name.chars().count() > st.query.chars().count() {
                let resto: String = r.name.chars().skip(st.query.chars().count()).collect();
                text(&rt, &resto, &tf_f, rf(field.left + tw, 0.0, field.right, fh), &br, pf.place);
                completou = true;
            } else if r.kind == Kind::Calc {
                text(&rt, &format!(" = {}", r.name), &tf_f, rf(field.left + tw, 0.0, field.right, fh), &br, pf.place);
            }
        }
        if st.caret_on && !st.sel_all && !completou {
            let cx = field.left + largura_ate(&tf_f, &st.query, st.cur.pos(&st.query));
            br.SetColor(&p.sel);
            dc.FillRectangle(&rf(cx + 0.5, fh / 2.0 - 16.0, cx + 2.5, fh / 2.0 + 16.0), &br);
        }
    }
    if st.query.is_empty() && st.caret_on {
        // the empty field already has the keyboard: the cursor blinks before the placeholder, as on the Mac (issue #1324)
        br.SetColor(&p.sel);
        dc.FillRectangle(&rf(field.left - 2.5, fh / 2.0 - 16.0, field.left - 0.5, fh / 2.0 + 16.0), &br);
    }
    if mode_panel() && st.query.is_empty() && st.mode == 1 {
        // botão ⋯ (grade ou lista)
        let mr = if gg { fpw - 48.0 } else { w_ - 20.0 };
        st.more_r = rf(mr - 30.0, fh / 2.0 - 15.0, mr, fh / 2.0 + 15.0);
        let cx = (st.more_r.left + st.more_r.right) / 2.0;
        br.SetColor(&pf.text2);
        if !gg {
            dc.DrawEllipse(&ell(pt(cx, fh / 2.0), 11.0, 11.0), &br, 1.5, None);
        }
        for kk in -1..=1 {
            dc.FillEllipse(&ell(pt(cx + kk as f32 * 5.0, fh / 2.0), 1.5, 1.5), &br);
        }
        if gg {
            st.more_r.left += fx0 + 18.0;
            st.more_r.right += fx0 + 18.0;
        }
    } else {
        st.more_r = rf(0.0, 0.0, 0.0, 0.0);
    }
    dc.SetTransform(&field_old);
    if h > fh + 1.5 {
        br.SetColor(&p.sep);
        if gg {
        } else if liquid::on() {
            dc.FillRectangle(&rf(20.0, fh, w_ - 20.0, fh + 1.0), &br);
        } else {
            dc.FillRectangle(&rf(0.0, fh, w_, fh + 1.0), &br);
        }
        let lt = list_top();
        layout();
        let lin = anim::ease(((anim::now() - st.list_in) / 240.0).clamp(0.0, 1.0) as f32);
        let gg_in = if gg && st.foto.is_none() { anim::ease(((anim::now() - st.panel_in_at) / 140.0).clamp(0.0, 1.0) as f32) } else { 1.0 };
        let mut list_old = Matrix3x2::default();
        dc.GetTransform(&mut list_old);
        let list_anim = st.foto.is_none() && (lin < 0.999 || gg_in < 0.999);
        if list_anim {
            dc.SetTransform(&mat::mul(&mat::trans(0.0, if gg { 0.0 } else { (1.0 - lin) * 10.0 }), &list_old));
            push_op(dc, (if gg { 1.0 } else { lin }) * gg_in, None);
        }
        if has_chips() {
            // Tahoe: fileira de filtros (categorias / tipos), pílulas de vidro fracas
            let ch_names = chips();
            st.chip_r.clear();
            let cy = if gg { fh + st.gg_gap + 33.0 } else { fh + 1.0 + st.gg_gap + CHIPS_H / 2.0 };
            thread_local!(static TF_CHIP_GG: IDWriteTextFormat = {
                let f = ui::format(15.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
                unsafe { let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER); }
                f
            });
            let tfc = if gg { TF_CHIP_GG.with(|t| t.clone()) } else { tf(TF_CHIP) };
            let mut x = if gg { 20.0 } else { PAD + 4.0 };
            for (i, name) in ch_names.iter().enumerate() {
                let tw = ui::text_width(&tfc, name);
                let ch = if gg { 13.0 } else { 12.0 };
                let c = rf(x, cy - ch, x + tw + if gg { 24.0 } else { 26.0 }, cy + ch);
                if c.right > w_ - PAD {
                    break;
                }
                let on = st.chip == i as i32 + 1;
                br.SetColor(&if on {
                    col(p.sel.r, p.sel.g, p.sel.b, 0.85)
                } else if dark {
                    col(1.0, 1.0, 1.0, 0.07)
                } else {
                    col(1.0, 1.0, 1.0, 0.38)
                });
                dc.FillRoundedRectangle(&comum::rr(c, ch, ch), &br);
                if !on {
                    liquid::rim(&rt, c, ch, dark, 0.6, 1.0, -1.0, -1.0);
                }
                text(&rt, name, &tfc, c, &br, if on { col(1.0, 1.0, 1.0, 1.0) } else if gg { p.text } else { p.text2 });
                st.chip_r.push(c);
                x = c.right + 8.0;
            }
        }
        dc.PushAxisAlignedClip(&rf(0.0, lt, w_, h - 1.0), D2D1_ANTIALIAS_MODE_ALIASED);
        // macOS 27: o que rola some esmaecendo nos 26 de cima da lista
        let mut edge = false;
        if gg && st.scroll_now > 0.5 {
            if let Some(m) = grad(&rt, pt(0.0, lt), pt(0.0, lt + 26.0), &[(0.0, col(0.0, 0.0, 0.0, 0.0)), (1.0, col(0.0, 0.0, 0.0, 1.0))]) {
                push_op(dc, 1.0, Some(&m.cast().unwrap()));
                edge = true;
            }
        }
        // no vidro a lista para sempre em pixel inteiro: ícones e nomes não ficam moles no meio da rolagem
        let oy = lt - if liquid::on() { (st.scroll_now * k_).round() / k_ } else { st.scroll_now };
        let (ai, at_) = (app_icon(), app_icon_top());
        let med = if st.mode == 1 { Some(grade::medida(k_)) } else { None };
        // destaque que desliza entre as linhas
        if st.sel >= 0 && st.rows[st.sel as usize].ty == RowType::Row && st.sel_bot > st.sel_top {
            br.SetColor(&if gg {
                if dark {
                    col(1.0, 1.0, 1.0, 0.12)
                } else {
                    col(1.0, 1.0, 1.0, 0.30)
                }
            } else {
                p.hi
            });
            let hr = if gg {
                22f32.min((st.sel_bot - st.sel_top) / 2.0)
            } else if liquid::on() {
                16f32.min((st.sel_bot - st.sel_top) / 2.0)
            } else {
                9.0
            };
            dc.FillRoundedRectangle(&comum::rr(rf(PAD, st.sel_top + oy, w_ - PAD, st.sel_bot + oy), hr, hr), &br);
        }
        for i in 0..st.rows.len() {
            let r0 = st.rows[i].r;
            let mut r = rf(r0.left, r0.top + oy, r0.right, r0.bottom + oy);
            if r.bottom < lt || r.top > h {
                continue;
            }
            let rw = st.rows[i].clone();
            let sel = i as i32 == st.sel;
            if rw.ty == RowType::Mode {
                // macOS 27: símbolo de 24 a 36 da borda, nome de 17 a 70 e o atalho em cinza à direita
                thread_local!(static TFM: (IDWriteTextFormat, IDWriteTextFormat) = {
                    let a = ui::fmt(17.0, DWRITE_FONT_WEIGHT_NORMAL);
                    let b = ui::format(17.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_TRAILING);
                    unsafe { let _ = a.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER); let _ = b.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER); }
                    (a, b)
                });
                let (tfm, tfk) = TFM.with(|t| t.clone());
                const NAMES: [&str; 4] = ["Aplicativos", "Arquivos", "Ações", "Área de Transferência"];
                const SYMS: [&str; 4] = ["square.grid.2x2", "folder", "slider.horizontal.3", "rectangle.on.rectangle"];
                let (cy, ix) = ((r.top + r.bottom) / 2.0, r.left + 24.0);
                if inside(&r, st.sp_hover) {
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.10));
                    dc.FillRoundedRectangle(&comum::rr(r, 14.0, 14.0), &br);
                }
                br.SetColor(&p.text);
                sym(&rt, SYMS[rw.sect as usize], rf(ix - 12.0, cy - 11.0, ix + 12.0, cy + 11.0), &br);
                text(&rt, &tr(NAMES[rw.sect as usize]), &tfm, rf(r.left + 58.0, r.top, r.right - 90.0, r.bottom), &br, p.text);
                text(&rt, &format!("Ctrl {}", rw.sect + 1), &tfk, rf(r.right - 140.0, r.top, r.right - 28.0, r.bottom), &br, p.text2);
                continue;
            }
            if rw.ty == RowType::Head {
                text(&rt, &rw.head, &tf(TF_HEAD), rf(r.left + 10.0, r.top + 8.0, r.right - 10.0, r.bottom), &br, p.text2);
                let open = st.more.contains(&rw.sect);
                if rw.sect >= 0 && (open || st.can_more.contains(&rw.sect)) {
                    thread_local!(static TF_MORE: IDWriteTextFormat = ui::format(12.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_TRAILING));
                    text(&rt, &tr(if open { "Mostrar Menos" } else { "Mostrar Mais" }), &TF_MORE.with(|t| t.clone()), rf(r.left + 10.0, r.top + 8.0, r.right - 10.0, r.bottom), &br, p.text2);
                }
                continue;
            }
            let rs = st.res[rw.res as usize].clone();
            if rw.ty == RowType::App {
                if gg && rw.sect == 8 {
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.24));
                    dc.FillRectangle(&rf(18.5, r.top - 8.0, w_ - 18.5, r.top - 7.0), &br);
                }
                if st.dragging && i as i32 == st.press {
                    continue;
                }
                if rw.sect != 7 {
                    if let Some(at) = st.cell_at.get(&rs.target) {
                        r = rf(at.x, at.y + oy, at.x + (rw.r.right - rw.r.left), at.y + oy + (rw.r.bottom - rw.r.top));
                    }
                }
                let edit = st.edit && can_arrange() && rw.sect != 7;
                if sel && !edit && (!gg || st.key_nav) {
                    br.SetColor(&p.hi);
                    dc.FillRoundedRectangle(&comum::rr(rf(r.left + 6.0, r.top + 4.0, r.right - 6.0, r.bottom - 4.0), 16.0, 16.0), &br);
                }
                let cx = (r.left + r.right) / 2.0;
                let ir = rf(cx - ai / 2.0, r.top + at_, cx + ai / 2.0, r.top + at_ + ai);
                let mut b0 = Matrix3x2::default();
                dc.GetTransform(&mut b0);
                if edit {
                    // balança uns 2 graus, cada um no seu ritmo, como no Launchpad
                    let tt = ((anim::now() - st.edit_at) / 1000.0) as f32;
                    let ang = 2.0 * (tt * 6.2832 * 3.4 + i as f32 * 1.7).sin();
                    dc.SetTransform(&mat::mul(&mat::rot(ang, cx, (ir.top + ir.bottom) / 2.0), &b0));
                }
                if let Some(m) = &med {
                    grade::desenha(dc, &br, &rs, ir, &p, m, k_, edit, i as i32 == st.press && !edit);
                }
                if edit {
                    let xc = pt(ir.left + 7.0, ir.top + 7.0);
                    br.SetColor(&col(0.30, 0.30, 0.32, 0.95));
                    dc.FillEllipse(&ell(xc, 10.0, 10.0), &br);
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.95));
                    dc.DrawEllipse(&ell(xc, 10.0, 10.0), &br, 1.2, None);
                    dc.DrawLine(pt(xc.x - 4.0, xc.y - 4.0), pt(xc.x + 4.0, xc.y + 4.0), &br, 1.8, None);
                    dc.DrawLine(pt(xc.x - 4.0, xc.y + 4.0), pt(xc.x + 4.0, xc.y - 4.0), &br, 1.8, None);
                }
                thread_local!(static TF_CELL_GG: IDWriteTextFormat = {
                    let f = ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER);
                    unsafe {
                        let _ = comum::cjk::quebrar(&f, DWRITE_WORD_WRAPPING_NO_WRAP);
                        let dots = ui::dw().CreateEllipsisTrimmingSign(&f).ok();
                        let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                        let _ = f.SetTrimming(&t, dots.as_ref());
                    }
                    f
                });
                let nt = if gg { 78.0 } else { APP_NAME_TOP };
                let tfc = if gg { TF_CELL_GG.with(|t| t.clone()) } else { tf(TF_CELL) };
                text(&rt, &rs.name, &tfc, rf(r.left + 2.0, r.top + nt, r.right - 2.0, r.top + nt + 18.0), &br, p.text);
                if edit {
                    dc.SetTransform(&b0);
                }
                continue;
            }
            if rw.ty == RowType::Row && icon_for(&rt, &rs).is_none() {
                request_icon(&rs, 64);
            }
            if rw.ty == RowType::Tile {
                if let Ok(clip) = ui::d2d().CreateRoundedRectangleGeometry(&comum::rr(r, 10.0, 10.0)) {
                    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(clip.cast().unwrap())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
                    dc.PushLayer(&lp, None);
                    drop(std::mem::ManuallyDrop::into_inner(lp.geometricMask)); // o D2D guarda a própria referência
                    br.SetColor(&p.card);
                    dc.FillRectangle(&r, &br);
                    draw_icon(&rt, &br, &rs, r, &p);
                    dc.PopLayer();
                }
                if sel {
                    br.SetColor(&p.sel);
                    dc.DrawRoundedRectangle(&comum::rr(rf(r.left - 1.5, r.top - 1.5, r.right + 1.5, r.bottom + 1.5), 11.5, 11.5), &br, 3.0, None);
                }
                continue;
            }
            let card = rw.ty == RowType::Card;
            if card {
                let cr = if liquid::on() { 20.0 } else { 14.0 };
                br.SetColor(&if sel { p.hi } else { p.card });
                dc.FillRoundedRectangle(&comum::rr(r, cr, cr), &br);
                if liquid::on() {
                    liquid::rim(&rt, r, cr, dark, 0.7, 1.0, -1.0, -1.0);
                } else {
                    br.SetColor(&p.sep);
                    dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), 13.5, 13.5), &br, 1.0, None);
                }
            }
            if gg && !card {
                // macOS 27: ícone de 36, nome de 17 e o tipo · lugar em cinza de 15 embaixo
                thread_local!(static TFG: (IDWriteTextFormat, IDWriteTextFormat) = {
                    let a = ui::fmt(17.0, DWRITE_FONT_WEIGHT_NORMAL);
                    let b = ui::fmt(15.0, DWRITE_FONT_WEIGHT_NORMAL);
                    unsafe { for f in [&a, &b] { let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER); let _ = comum::cjk::quebrar(f, DWRITE_WORD_WRAPPING_NO_WRAP); } }
                    (a, b)
                });
                let (tft, tfs) = TFG.with(|t| t.clone());
                let cy2 = (r.top + r.bottom) / 2.0;
                draw_icon(&rt, &br, &rs, rf(r.left + 18.0, cy2 - 18.0, r.left + 54.0, cy2 + 18.0), &p);
                let name = if rs.kind == Kind::Calc { format!("{} = {}", rs.detail, rs.name) } else { rs.name.clone() };
                name_text(&rt, &name, &tft, rf(r.left + 68.0, r.top + 11.0, r.right - 14.0, r.top + 33.0), &br, p.text);
                let kind_name = match rs.kind {
                    Kind::App => "Aplicativo",
                    Kind::Folder => "Pasta",
                    Kind::Doc => "Documento",
                    Kind::Image => "Imagem",
                    Kind::Web => "Pesquisar na Web",
                    _ => "",
                };
                let mut acc = accessory(&rs);
                if rs.kind == Kind::Web {
                    acc.clear();
                }
                let mut sub = if kind_name.is_empty() { String::new() } else { tr(kind_name) };
                if !acc.is_empty() {
                    sub += &format!("{}{acc}", if sub.is_empty() { "" } else { " · " });
                }
                if !sub.is_empty() {
                    text(&rt, &sub, &tfs, rf(r.left + 68.0, r.top + 33.0, r.right - 14.0, r.top + 53.0), &br, p.text2);
                }
                continue;
            }
            let ic = if card {
                if liquid::on() {
                    38.0
                } else {
                    40.0
                }
            } else {
                24.0
            };
            let cy = (r.top + r.bottom) / 2.0;
            if card {
                if rs.kind != Kind::App {
                    br.SetColor(&p.hi);
                    dc.FillEllipse(&ell(pt(r.left + 12.0 + ic / 2.0, cy), ic / 2.0, ic / 2.0), &br);
                    draw_icon(&rt, &br, &rs, rf(r.left + 20.0, cy - ic / 2.0 + 8.0, r.left + 12.0 + ic - 8.0, cy + ic / 2.0 - 8.0), &p);
                } else {
                    draw_icon(&rt, &br, &rs, rf(r.left + 12.0, cy - ic / 2.0, r.left + 12.0 + ic, cy + ic / 2.0), &p);
                }
            } else {
                draw_icon(&rt, &br, &rs, rf(r.left + 8.0, cy - ic / 2.0, r.left + 8.0 + ic, cy + ic / 2.0), &p);
            }
            let acc = accessory(&rs);
            let acc_w = if acc.is_empty() { 0.0 } else { 200f32.min(ui::text_width(&tf(TF_SUB), &acc) + 4.0) };
            let tx = r.left + if card { 12.0 + ic + 14.0 } else { 8.0 + ic + 10.0 };
            let name = if rs.kind == Kind::Calc { format!("{} = {}", rs.detail, rs.name) } else { rs.name.clone() };
            name_text(&rt, &name, &tf(if card { TF_TITLE } else { TF_ROW }), rf(tx, r.top, r.right - acc_w - 16.0, r.bottom), &br, p.text);
            if !acc.is_empty() {
                text(&rt, &acc, &tf(TF_SUB), rf(r.right - acc_w - 12.0, r.top, r.right - 12.0, r.bottom), &br, p.text2);
            }
        }
        if st.dragging && st.press >= 0 && (st.press as usize) < st.rows.len() && st.rows[st.press as usize].res >= 0 {
            let kk = ai * 1.12;
            let rs = st.res[st.rows[st.press as usize].res as usize].clone();
            if let Some(m) = &med {
                grade::desenha(dc, &br, &rs, rf(st.drag_pt.x - kk / 2.0, st.drag_pt.y - kk / 2.0, st.drag_pt.x + kk / 2.0, st.drag_pt.y + kk / 2.0), &p, m, k_, true, false);
            }
        }
        if edge {
            dc.PopLayer();
        }
        dc.PopAxisAlignedClip();
        if list_anim {
            dc.PopLayer();
            dc.SetTransform(&list_old);
        }
    }
    if !in_glass {
        dc.PopLayer();
        dc.SetTransform(&base);
    }
}
fn inside(r: &RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
/// as janelas ficam sempre do tamanho máximo; o que cresce e encolhe é o recorte do vidro e o desenho
fn place_rect() -> RECT {
    let st = s();
    unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let hm = MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(hm, &mut mi);
        // a escala do monitor onde vai abrir (a da janela pode ser a de outro monitor ainda)
        let k = if st.foto.is_some() { sc() } else { ui::scale_mon(hm) };
        let (wpx, hpx) = ((st.w * k).round() as i32, (st.win_h * k).round() as i32);
        let m = mi.rcMonitor;
        // Sequoia: o campo a ~22 % da altura da tela; Tahoe a 30 % (seção 39)
        let (mut x, mut y) = (m.left + (m.right - m.left - wpx) / 2, m.top + ((m.bottom - m.top) as f32 * if liquid::on() { 0.30 } else { 0.22 }) as i32);
        if liquid::leopard() {
            x = m.right - wpx - 2;
            y = m.top + menubar::top_inset_on(hm);
        } else {
            // issue #88: a 125 % (1080p) o painel Apps passava da área livre e caía em cima do Dock: sobe o que faltar
            let wk = mi.rcWork;
            let folga = (EDGE_GAP * k).round() as i32;
            if y + hpx > wk.bottom - folga {
                y = (wk.top + folga).max(wk.bottom - folga - hpx);
            }
        }
        RECT { left: x, top: y, right: x + wpx, bottom: y + hpx }
    }
}
/// Golden Gate: o texto é sempre branco; sobre uma janela branca a tinta escura fica mais forte (issue #26)
fn mede_fundo() {
    use comum::windows::Win32::Graphics::Gdi::*;
    let st = s();
    st.fundo_lum = 0.0;
    let mut r = place_rect();
    r.top += ((st.field_h + st.gg_gap) * sc()).round() as i32;
    let (w_, h) = (r.right - r.left, r.bottom - r.top);
    if w_ <= 0 || h <= 0 {
        return;
    }
    unsafe {
        const BW: i32 = 24;
        const BH: i32 = 16;
        let sdc = GetDC(None);
        let m = CreateCompatibleDC(sdc);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: BW, biHeight: -BH, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        if let Ok(b) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bits.is_null() {
                let o = SelectObject(m, b);
                SetStretchBltMode(m, HALFTONE);
                let _ = StretchBlt(m, 0, 0, BW, BH, sdc, r.left, r.top, w_, h, SRCCOPY);
                let _ = GdiFlush();
                let px = std::slice::from_raw_parts(bits as *const u8, (BW * BH * 4) as usize);
                st.fundo_lum = (px.chunks_exact(4).map(|p| (0.0722 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.2126 * p[2] as f64) / 255.0).sum::<f64>() / (BW * BH) as f64) as f32;
                SelectObject(m, o);
            }
            let _ = DeleteObject(b);
        }
        let _ = DeleteDC(m);
        ReleaseDC(None, sdc);
    }
}
fn place() {
    let st = s();
    if st.wnd.0.is_null() {
        return;
    }
    let pr = place_rect();
    unsafe {
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, pr.left, pr.top, pr.right - pr.left, pr.bottom - pr.top, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.back, st.wnd, pr.left, pr.top, pr.right - pr.left, pr.bottom - pr.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
/// um quadro da animação: altura, destaque e rolagem até o alvo; true enquanto algo ainda se mexe
fn step() -> bool {
    let st = s();
    let now = anim::now();
    let dt = ((now - st.last_frame) / 1000.0).clamp(0.0, 0.05) as f32;
    st.last_frame = now;
    let ease = |v: &mut f32, target: f32, tau: f32| {
        let d = target - *v;
        if d.abs() < 0.25 {
            *v = target;
            return false;
        }
        *v += d * (1.0 - (-dt / tau).exp());
        true
    };
    let mut moving = grade::surgindo(now);
    let mut roda = false;
    if let Some((alvo, ult)) = st.rola {
        if ult != st.scroll {
            st.rola = None; // outra parte mexeu na rolagem (teclado, abrir, busca): ela vale
        } else {
            let mut v = st.scroll;
            let anda = if comum::liquido::ligado() && !anim::reduce_motion() {
                // "Animações líquidas": os resultados rolam numa mola do rust-glass que guarda a velocidade entre os
                // cliques da roda (rolagem com inércia, interrompível)
                thread_local!(static VEL: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) });
                let mut m = comum::liquido::Spring::new(v);
                m.velocity = VEL.with(|c| c.get());
                let mexe = m.step_within(alvo, comum::liquido::Tuning::new(0.30, 1.0), dt.max(1.0 / 480.0), 0.05);
                v = m.value;
                VEL.with(|c| c.set(if mexe { m.velocity } else { 0.0 }));
                mexe
            } else {
                ease(&mut v, alvo, 0.06)
            };
            st.scroll = v;
            st.rola = if anda { Some((alvo, v)) } else { None };
            moving |= anda;
            roda = true;
        }
    }
    let fh = st.field_h;
    if liquid::on() {
        let on_field = st.sp_hover.y >= 0.0 && st.sp_hover.y < fh;
        moving |= st.sp_luz.passo(if on_field { st.sp_hover.x } else { -1.0 }, if on_field { st.sp_hover.y } else { -1.0 }, dt);
    }
    layout();
    if st.edit || !st.cell_at.is_empty() {
        for i in 0..st.rows.len() {
            let rw = &st.rows[i];
            if rw.ty != RowType::App || rw.res < 0 || rw.sect == 7 {
                continue;
            }
            let (rl, rt_) = (rw.r.left, rw.r.top);
            let t = &st.res[rw.res as usize].target;
            match st.cell_at.get_mut(t) {
                None => {
                    st.cell_at.insert(t.clone(), pt(rl, rt_));
                }
                Some(at) => {
                    moving |= ease(&mut at.x, rl, 0.07);
                    moving |= ease(&mut at.y, rt_, 0.07);
                }
            }
        }
        if !st.edit && !moving {
            st.cell_at.clear();
        }
        moving |= st.edit;
    }
    let tw = if liquid::on() && compact() && st.reveal { pill_w() } else { st.w };
    if st.pill < 0.0 {
        st.pill = tw;
    }
    moving |= ease(&mut st.pill, tw, 0.055);
    moving |= now - st.list_in < 260.0;
    let target_h = panel_h();
    let list_h = (target_h - list_top()).max(0.0);
    if liquid::golden() {
        // macOS 27: o painel não cresce; aparece do tamanho final, esmaecido, em ~140 ms
        if st.h <= fh + 1.5 && target_h > fh + 1.5 {
            st.panel_in_at = now + if now - st.open_at < 100.0 { 110.0 } else { 0.0 };
        }
        st.h = target_h;
        moving |= now - st.panel_in_at < 160.0;
    } else {
        moving |= ease(&mut st.h, target_h, 0.045);
    }
    if st.sel >= 0 && (st.sel as usize) < st.rows.len() {
        let si = st.sel as usize;
        let mut top = st.rows[si].r.top;
        let bot = st.rows[si].r.bottom;
        if si > 0 && st.rows[si - 1].ty == RowType::Head {
            top = st.rows[si - 1].r.top;
        }
        // só quando a seleção muda (a roda do mouse precisa poder rolar)
        if st.sel != st.shown_sel || st.rows.len() != st.shown_rows {
            st.shown_sel = st.sel;
            st.shown_rows = st.rows.len();
            if bot - st.scroll > list_h - 6.0 {
                st.scroll = bot - list_h + 6.0;
            }
            if top - st.scroll < 4.0 {
                st.scroll = (top - 4.0).max(0.0);
            }
        }
        if st.sel_top < 0.0 {
            st.sel_top = st.rows[si].r.top;
            st.sel_bot = st.rows[si].r.bottom;
        }
        let (t, b) = (st.rows[si].r.top, st.rows[si].r.bottom);
        moving |= ease(&mut st.sel_top, t, 0.05);
        moving |= ease(&mut st.sel_bot, b, 0.05);
    } else {
        st.sel_top = -1.0;
        st.sel_bot = -1.0;
    }
    let sct = st.scroll;
    if roda && st.scroll_now != sct {
        // a roda já vem suavizada: suavizar de novo deixava a lista atrás do dedo
        st.scroll_now = sct;
        moving = true;
    } else {
        moving |= ease(&mut st.scroll_now, sct, 0.06);
    }
    st.mexeu = moving;
    if st.open {
        moving |= now - st.open_at < 520.0;
        if liquid::on() {
            moving |= goo_animating();
            st.mexeu |= goo_animating();
        }
    } else if st.visible {
        if now - st.close_at >= 160.0 {
            st.visible = false;
            unsafe {
                let _ = ShowWindow(st.wnd, SW_HIDE);
                let _ = ShowWindow(st.back, SW_HIDE);
            }
            return false;
        }
        moving = true;
    }
    moving
}
fn animate() {
    let st = s();
    if st.frame_active {
        return;
    }
    st.frame_active = true;
    st.last_frame = anim::now();
    ui::frame_clock(st.wnd, WM_SP_FRAME, true);
}

fn wheel_target(current: f32, pending: Option<f32>, delta: f32, max: f32) -> f32 {
    // Ao inverter a roda, descarta a inércia na direção anterior.
    let base = pending.filter(|target| (*target - current) * delta >= 0.0).unwrap_or(current);
    (base + delta).clamp(0.0, max.max(0.0))
}

#[cfg(test)]
mod scroll_tests {
    use super::wheel_target;

    #[test]
    fn wheel_accumulates_without_losing_fractional_input() {
        assert_eq!(wheel_target(40.0, Some(100.0), 72.0, 500.0), 172.0);
        assert_eq!(wheel_target(40.0, None, 0.6, 500.0), 40.6);
    }

    #[test]
    fn reversing_wheel_moves_back_from_visible_position() {
        assert_eq!(wheel_target(40.0, Some(300.0), -36.0, 500.0), 4.0);
        assert_eq!(wheel_target(200.0, Some(0.0), 36.0, 500.0), 236.0);
    }

    #[test]
    fn wheel_stays_within_content_bounds() {
        assert_eq!(wheel_target(20.0, None, -72.0, 500.0), 0.0);
        assert_eq!(wheel_target(480.0, Some(500.0), 72.0, 500.0), 500.0);
        assert_eq!(wheel_target(20.0, None, 72.0, 0.0), 0.0);
    }
}
fn refresh() {
    rebuild();
    animate();
    paint();
}
fn query_changed() {
    let st = s();
    st.files.clear();
    st.more.clear();
    GEN.fetch_add(1, Ordering::Relaxed);
    refresh();
    unsafe {
        let _ = KillTimer(st.wnd, T_SEARCH);
        if st.kw.is_none() && fold(&st.query).chars().count() >= 2 {
            let delay = if indice::ready() { 35 } else { 140 };
            SetTimer(st.wnd, T_SEARCH, delay, None);
        }
        st.caret_on = true;
        SetTimer(st.wnd, T_CARET, 530, None);
    }
}
/// o teclado precisa vir para cá: ligando a entrada da nossa thread à do app da frente por um instante
fn grab(w: HWND) {
    unsafe {
        let fg = GetForegroundWindow();
        let fg_thread = if fg.0.is_null() { 0 } else { GetWindowThreadProcessId(fg, None) };
        let me = GetCurrentThreadId();
        let attached = fg_thread != 0 && fg_thread != me && AttachThreadInput(me, fg_thread, true).as_bool();
        let _ = SetForegroundWindow(w);
        let _ = BringWindowToTop(w);
        let _ = SetFocus(w);
        if attached {
            let _ = AttachThreadInput(me, fg_thread, false);
        }
    }
}
fn close(restore: bool) {
    let st = s();
    if !st.open {
        return;
    }
    if voz::ouvindo() {
        voz::parar();
    }
    let mut q = std::mem::take(&mut st.query);
    st.comp.cancela(st.wnd, &mut q);
    st.query = q;
    st.open = false;
    st.kw = None;
    st.kill_armed = -1;
    st.kill_procs.clear();
    st.kill_procs_at = 0.0;
    st.hist_idx = None;
    st.hist_draft.clear();
    menubar::sound_changed(false);
    st.edit = false;
    st.dragging = false;
    st.press = -1;
    st.cell_at.clear();
    st.falta.clear();
    COMMIT_PENDENTE.store(false, Ordering::Release);
    *LAST_FADE.get() = (-1.0, -1.0, -1.0, -1.0);
    *LAST_BACKDROP.get() = None;
    unsafe {
        let _ = KillTimer(st.wnd, T_REGRAB);
        let _ = KillTimer(st.wnd, T_FRENTE);
        // fechado pelo Esc ou pelo atalho: o app de antes volta para a frente
        if restore && !st.prev_fg.0.is_null() && IsWindow(st.prev_fg).as_bool() && GetForegroundWindow() == st.wnd {
            grab(st.prev_fg);
        }
        st.closed_at = GetTickCount();
        st.close_at = anim::now();
        GEN.fetch_add(1, Ordering::Relaxed);
        let _ = KillTimer(st.wnd, T_SEARCH);
        let _ = KillTimer(st.wnd, T_CARET);
    }
    animate();
}
fn show_in_finder(path: &str) {
    if let Some(a) = apps::list().iter().find(|a| a.finder) {
        shell::abrir(Some("open"), &a.launch, &format!("\"{path}\""), "", SW_SHOWNORMAL);
        return;
    }
    comum::mostrar_no_finder(path);
}
fn copy_text(t: &str) {
    unsafe {
        if OpenClipboard(s().wnd).is_ok() {
            let _ = EmptyClipboard();
            let w_: Vec<u16> = t.encode_utf16().chain(std::iter::once(0)).collect();
            if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, w_.len() * 2) {
                let p = GlobalLock(g) as *mut u16;
                if !p.is_null() {
                    std::ptr::copy_nonoverlapping(w_.as_ptr(), p, w_.len());
                    let _ = GlobalUnlock(g);
                    let _ = SetClipboardData(13, HANDLE(g.0)); // CF_UNICODETEXT
                }
            }
            let _ = CloseClipboard();
        }
    }
}
fn history_push(hist: &mut Vec<String>, idx: &mut Option<usize>, draft: &mut String, q: &str) {
    let t = q.trim();
    *idx = None;
    draft.clear();
    if t.is_empty() {
        return;
    }
    if let Some(pos) = hist.iter().position(|x| x == t) {
        hist.remove(pos);
    }
    hist.push(t.to_string());
    if hist.len() > 25 {
        let extra = hist.len() - 25;
        hist.drain(0..extra);
    }
}
fn history_step(hist: &[String], idx: &mut Option<usize>, draft: &mut String, cur_query: &str, dir: i32) -> Option<String> {
    if hist.is_empty() {
        return None;
    }
    match *idx {
        None => {
            if dir >= 0 {
                return None;
            }
            *draft = cur_query.to_string();
            let i = hist.len() - 1;
            *idx = Some(i);
            Some(hist[i].clone())
        }
        Some(i) => {
            if dir < 0 {
                let ni = i.saturating_sub(1);
                *idx = Some(ni);
                Some(hist[ni].clone())
            } else if i + 1 < hist.len() {
                let ni = i + 1;
                *idx = Some(ni);
                Some(hist[ni].clone())
            } else {
                *idx = None;
                Some(std::mem::take(draft))
            }
        }
    }
}
fn smart_copy_value(r: &Res) -> String {
    match r.kind {
        Kind::Calc => r.name.clone(),
        Kind::Web => r.target.clone(),
        _ if !r.target.is_empty() && (r.target.contains(":\\") || r.target.starts_with(r"\\")) => r.target.clone(),
        _ => r.name.clone(),
    }
}
fn tab_autocomplete_text(r: &Res, query: &str) -> Option<String> {
    match r.kind {
        Kind::Folder if r.target.contains(":\\") => Some(format!("{}\\", r.target.trim_end_matches('\\'))),
        Kind::App | Kind::Setting | Kind::Doc | Kind::Folder | Kind::Image | Kind::Media | Kind::Other if !r.name.is_empty() && !r.name.eq_ignore_ascii_case(query.trim()) => Some(r.name.clone()),
        _ => None,
    }
}
fn next_selectable_row(selectable: &[bool], cur: i32, dir: i32) -> i32 {
    if selectable.is_empty() || dir == 0 {
        return cur;
    }
    let n = selectable.len() as isize;
    let step = if dir > 0 { 1isize } else { -1isize };
    let mut i = if cur < 0 { if step > 0 { -1 } else { n } } else { cur as isize };
    for _ in 0..n {
        i = (i + step).rem_euclid(n);
        if selectable[i as usize] {
            return i as i32;
        }
    }
    cur
}
fn page_selectable_row(selectable: &[bool], cur: i32, delta: i32) -> i32 {
    if selectable.is_empty() || delta == 0 {
        return cur;
    }
    let step = if delta > 0 { 1isize } else { -1isize };
    let mut remaining = delta.abs();
    let mut i = if cur < 0 { if step > 0 { -1 } else { selectable.len() as isize } } else { cur as isize };
    let mut last_valid = if cur >= 0 && (cur as usize) < selectable.len() && selectable[cur as usize] { cur } else { -1 };
    while remaining > 0 {
        i += step;
        if i < 0 || i >= selectable.len() as isize {
            break;
        }
        if selectable[i as usize] {
            last_valid = i as i32;
            remaining -= 1;
        }
    }
    last_valid
}
fn open_row(rowi: i32, reveal: bool) {
    open_row_ex(rowi, reveal, false);
}
fn open_row_ex(rowi: i32, reveal: bool, admin: bool) {
    let st = s();
    if rowi < 0 || rowi as usize >= st.rows.len() || st.rows[rowi as usize].res < 0 {
        return;
    }
    if let Some(k) = st.kw.clone() {
        if k.acao == palavras::Acao::Kill {
            kill_enter(rowi);
        } else {
            let q = st.query.trim().to_string();
            run_keyword_ex(&k, &q, admin);
        }
        return;
    }
    let q_snapshot = st.query.trim().to_string();
    history_push(&mut st.history, &mut st.hist_idx, &mut st.hist_draft, &q_snapshot);
    let r = st.res[st.rows[rowi as usize].res as usize].clone();
    if r.kind == Kind::App && !reveal {
        // aprende: este texto leva a este app
        let q = fold(&st.query).trim_end().to_string();
        let target = r.target.clone();
        std::thread::spawn(move || learn(&target, &q));
        with_dados(|d| {
            if let Some(a) = d.apps.iter_mut().find(|a| a.parsing == r.target) {
                a.usage += 3;
            }
        });
    }
    // issue #311: um app já aberto (Claude, Electron de instância única) só pede a frente para a janela dele; sem
    // permissão o Windows negava e a frente ia para outro app. Com o Spotlight ainda na frente, qualquer processo pode.
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    close(false);
    if r.kind != Kind::Ai {
        shell::siri_sound("spotlight_enter", Some("Pop"));
    }
    crate::apps::espera_abrir(); // o app aberto fica na frente quando o Spotlight some (issue #268)
    let verb = if admin { "runas" } else { "open" };
    match r.kind {
        Kind::App => {
            let target = format!("shell:AppsFolder\\{}", r.target);
            if !reveal && r.target.contains(":\\") && r.target.to_lowercase().ends_with(".exe") {
                if !admin && r.target.to_lowercase().ends_with(&nomes::EXE_SETTINGS.to_lowercase()) {
                    shell::open_settings("");
                } else {
                    shell::abrir(Some(verb), &r.target, "", "", SW_SHOWNORMAL);
                }
            } else if reveal && r.target.contains(":\\") {
                show_in_finder(&r.target);
            } else {
                apps::abrir_item(&target, admin);
            }
        }
        Kind::Setting => {
            if eh_win(&r.target) {
                abre_win(&r.target);
            } else {
                shell::open_settings(&r.target);
            }
        }
        Kind::Calc => copy_text(if r.target.is_empty() { &r.name } else { &r.target }),
        Kind::Timer => {
            // na Ilha, se ela estiver ligada; senão, no app Relógio
            let seg = r.target.parse::<u32>().unwrap_or(0);
            if !crate::ilha::timer_de_fora(seg) {
                crate::widgets::abrir_relogio(&format!("temporizador={seg}"));
            }
        }
        Kind::Ai => siri::perguntar(&r.target),
        Kind::Web => {
            if r.target.starts_with("http://") || r.target.starts_with("https://") {
                shell::abrir(Some("open"), &r.target, "", "", SW_SHOWNORMAL);
            } else {
                shell::abrir(Some("open"), &format!("https://www.google.com/search?q={}", url_encode(&r.target)), "", "", SW_SHOWNORMAL);
            }
        }
        _ => {
            if reveal {
                show_in_finder(&r.target);
            } else if admin || !nomes::abrir_no_app_mac(&r.target) {
                shell::abrir(Some(verb), &r.target, "", &r.detail, SW_SHOWNORMAL);
            }
        }
    }
    log!("spotlight: {} {}", if reveal { "mostrando" } else { "abrindo" }, r.name);
}
/// caminho no disco do resultado da linha (arquivo, pasta, app com .exe/.lnk); vazio = não é arquivo
fn row_path(i: i32) -> String {
    let st = s();
    // no modo encerrar as linhas são processos: nada de arrastar o .exe
    if st.kw.is_some() || i < 0 || i as usize >= st.rows.len() || st.rows[i as usize].res < 0 {
        return String::new();
    }
    let r = &st.res[st.rows[i as usize].res as usize];
    if r.kind != Kind::App && !(Kind::Doc..=Kind::Other).contains(&r.kind) {
        return String::new();
    }
    if !r.target.contains(":\\") || !std::path::Path::new(&r.target).exists() {
        return String::new();
    }
    r.target.clone()
}
/// arrasta o arquivo da linha para fora (Finder, Mesa, outro app); soltar copia, como no Spotlight do Mac
fn start_file_drag(h: HWND, rowi: i32) {
    let path = row_path(rowi);
    if path.is_empty() {
        return;
    }
    let st = s();
    unsafe {
        let (dir, name) = path.rsplit_once('\\').unwrap_or(("", &path));
        let dw = wz(if dir.len() == 2 { &path[..3] } else { dir });
        let Ok(desk) = SHGetDesktopFolder() else { return };
        let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
        if desk.ParseDisplayName(h, None, pc(&dw), None, &mut pidl, std::ptr::null_mut()).is_err() {
            return;
        }
        let Ok(folder) = desk.BindToObject::<_, IShellFolder>(pidl, None) else {
            CoTaskMemFree(Some(pidl as *const c_void));
            return;
        };
        CoTaskMemFree(Some(pidl as *const c_void));
        let nw = wz(name);
        let mut child: *mut ITEMIDLIST = std::ptr::null_mut();
        if folder.ParseDisplayName(h, None, pc(&nw), None, &mut child, std::ptr::null_mut()).is_err() {
            return;
        }
        let kids = [child as *const ITEMIDLIST];
        let d: Result<IDataObject> = folder.GetUIObjectOf(h, &kids, None);
        CoTaskMemFree(Some(child as *const c_void));
        let Ok(d) = d else { return };
        if GetCapture() == h {
            let _ = ReleaseCapture();
        }
        st.fpress = -1;
        st.file_drag = true;
        crate::mesa::arrastando(true);
        let hr = SHDoDragDrop(h, &d, None, DROPEFFECT_COPY | DROPEFFECT_LINK);
        crate::mesa::arrastando(false);
        st.file_drag = false;
        let eff = hr.as_ref().map(|e| e.0).unwrap_or(0);
        log!("spotlight: arrastou {path} -> efeito {eff}");
        if eff != 0 || GetForegroundWindow() != h {
            close(false);
        }
    }
}
fn move_sel(dir: i32) {
    let st = s();
    if st.rows.is_empty() {
        return;
    }
    kill_disarm();
    let flags: Vec<bool> = st.rows.iter().map(|r| r.res >= 0).collect();
    let next = next_selectable_row(&flags, st.sel, dir);
    if next != st.sel && next >= 0 {
        st.sel = next;
        animate();
        paint();
    }
}
fn paste() {
    let st = s();
    st.hist_idx = None;
    if let Some(t) = clipboard_get_text(st.wnd) {
        let t: String = t.chars().map(|c| if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c }).take(200).collect();
        escreve(&t);
    }
    query_changed();
}
/// escreve no lugar do que está selecionado (ou no cursor)
fn escreve(t: &str) {
    let st = s();
    st.hist_idx = None;
    if st.sel_all {
        st.query.clear();
        st.sel_all = false;
        st.cur.fim();
    }
    st.cur.insere(&mut st.query, t, 200);
    st.key_nav = false;
}
/// largura (DIP) dos primeiros `n` caracteres, contando os espaços do fim
fn largura_ate(tf: &IDWriteTextFormat, q: &str, n: usize) -> f32 {
    if n == 0 {
        return 0.0;
    }
    let t: String = q.chars().take(n).chain(std::iter::once('|')).collect();
    ui::text_width(tf, &t) - ui::text_width(tf, "|")
}
/// o caractere do campo mais perto de `x` (coordenadas da janela)
fn caractere_em(x: f32) -> usize {
    let st = s();
    let Some(tf) = st.campo_tf.clone() else { return st.query.chars().count() };
    let alvo = x - st.campo_x;
    (0..=st.query.chars().count()).min_by(|a, b| (largura_ate(&tf, &st.query, *a) - alvo).abs().total_cmp(&(largura_ate(&tf, &st.query, *b) - alvo).abs())).unwrap_or(0)
}
/// setas, Home e End dentro do texto
fn move_cursor(vk: u16) {
    let st = s();
    let (ctrl, shift) = unsafe { (GetKeyState(VK_CONTROL.0 as i32) < 0, GetKeyState(VK_SHIFT.0 as i32) < 0) };
    let n = st.query.chars().count();
    let v = VIRTUAL_KEY(vk);
    if st.sel_all {
        st.sel_all = false;
        st.cur.fim();
        if v == VK_LEFT || v == VK_HOME {
            st.cur.vai(&st.query, 0, shift);
        }
    } else if v == VK_HOME || v == VK_END {
        st.cur.vai(&st.query, if v == VK_HOME { 0 } else { n }, shift);
    } else {
        st.cur.anda(&st.query, if v == VK_LEFT { -1 } else { 1 }, ctrl, shift);
    }
    st.caret_on = true;
    animate();
    paint();
}
fn lp_pt(l: LPARAM) -> Ponto {
    let k = sc();
    pt(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k)
}
unsafe fn cursor_pt(h: HWND) -> Ponto {
    let mut c = POINT::default();
    let _ = GetCursorPos(&mut c);
    let _ = ScreenToClient(h, &mut c);
    let k = sc();
    pt(c.x as f32 / k, c.y as f32 / k)
}
fn atualizar_arraste(h: HWND, p: Ponto, dt: f32) {
    let st = s();
    if !st.dragging {
        if (p.x - st.down_pt.x).hypot(p.y - st.down_pt.y) < 6.0 {
            return;
        }
        st.dragging = true;
        unsafe {
            let _ = KillTimer(h, T_HOLD);
        }
        if !st.edit {
            start_edit();
        }
    }
    st.drag_pt = p;
    let list_h = panel_h() - list_top();
    let passo = (480.0 * dt).clamp(2.0, 24.0);
    if p.y < list_top() + 24.0 {
        st.scroll = (st.scroll - passo).max(0.0);
    } else if p.y > list_top() + list_h - 24.0 {
        st.scroll = (layout() - list_h).max(0.0).min(st.scroll + passo);
    }
    let y = p.y - list_top() + st.scroll;
    let t = st
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.ty == RowType::App && r.sect != 7)
        .min_by(|a, b| {
            let da = (p.x - (a.1.r.left + a.1.r.right) / 2.0).powi(2) + (y - (a.1.r.top + a.1.r.bottom) / 2.0).powi(2);
            let db = (p.x - (b.1.r.left + b.1.r.right) / 2.0).powi(2) + (y - (b.1.r.top + b.1.r.bottom) / 2.0).powi(2);
            da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|x| x.0 as i32);
    if let Some(t) = t {
        if t != st.press && (st.press as usize) < st.rows.len() {
            let had_sep = st.rows.iter().any(|r| r.sect == 8);
            let moved = st.rows.remove(st.press as usize);
            st.rows.insert(t as usize, moved);
            st.press = t;
            if had_sep {
                for r in st.rows.iter_mut() {
                    if r.sect == 8 {
                        r.sect = 0;
                    }
                }
                if let Some(first) = st.rows.iter_mut().find(|r| r.ty == RowType::App && r.sect != 7) {
                    first.sect = 8;
                }
            }
            layout();
        }
    }
}
/// linha/miniatura embaixo do ponto (coordenadas da janela)
fn row_at(p: Ponto) -> i32 {
    let st = s();
    if p.y <= list_top() {
        return -1;
    }
    let y = p.y - list_top() + st.scroll;
    // as linhas de modo (Aplicativos, Arquivos, Ações, Área de Transferência) não têm res: sem elas aqui o clique
    // caía no vazio e a categoria só acendia no hover (Blitz, builds 70-71)
    st.rows.iter().position(|r| (r.res >= 0 || r.ty == RowType::Mode) && p.x >= r.r.left && p.x < r.r.right && y >= r.r.top && y < r.r.bottom).map(|x| x as i32).unwrap_or(-1)
}
/// Um clique abre o app, como no Mac (antes o primeiro só selecionava). Arquivos e pastas: o primeiro seleciona
fn abre_ao_soltar(k: Kind, na_mesma: bool, ja_era: bool) -> bool {
    na_mesma && (k == Kind::App || ja_era)
}
fn solta_abre(i: i32, p: Ponto) -> bool {
    let st = s();
    let Some(rw) = st.rows.get(i as usize).filter(|r| r.res >= 0) else { return false };
    st.open && abre_ao_soltar(st.res[rw.res as usize].kind, row_at(p) == i, st.press_was_sel)
}
fn start_edit() {
    let st = s();
    st.edit = true;
    st.edit_at = anim::now();
    st.sel = -1;
    animate();
    paint();
}
fn end_edit() {
    s().edit = false;
    animate();
    paint();
}
fn save_order() {
    let st = s();
    let v: Vec<String> = st.rows.iter().filter(|r| r.ty == RowType::App && r.res >= 0 && r.sect != 7).map(|r| st.res[r.res as usize].name.clone()).collect();
    shell::set_setting("apps_ordem", &v.join("|"));
    log!("spotlight: ordem dos apps guardada ({})", v.len());
}
fn rebuild_keep() {
    let st = s();
    let sc_ = st.scroll;
    rebuild();
    st.scroll = sc_;
    st.scroll_now = sc_;
    // sem seleção: a lista refeita escolhia o primeiro app e o quadro seguinte rolava até ele (ocultar um app lá
    // embaixo levava para o alto)
    st.sel = -1;
    st.shown_sel = -1;
    st.shown_rows = st.rows.len();
    animate();
    paint();
}
fn hide_app(rowi: i32) {
    let st = s();
    let name = st.res[st.rows[rowi as usize].res as usize].name.clone();
    let mut hid = split_bar(&shell::setting("launchpad_ocultos", ""));
    hid.push(name.clone());
    shell::set_setting("launchpad_ocultos", &hid.join("|"));
    log!("spotlight: \"{name}\" tirado do painel Apps");
    rebuild_keep();
}
fn apps_menu(h: HWND, l: LPARAM) {
    let st = s();
    let sem_sis = shell::setting("launchpad_sem_sistema", "1") == "1";
    let mut items = vec![
        MItem::new(tr(if st.edit { "Concluir Edição" } else { "Editar Apps" }), 1).disabled(!st.edit && !can_arrange()),
        MItem::new(tr("Organizar por Nome"), 2).disabled(shell::setting("apps_ordem", "").is_empty()),
        MItem::new(tr("Ocultar Apps do Sistema"), 3).checked(sem_sis),
    ];
    let hid = split_bar(&shell::setting("launchpad_ocultos", ""));
    if !hid.is_empty() {
        let mut sub: Vec<MItem> = hid.iter().take(40).enumerate().map(|(k, n)| MItem::new(n.clone(), 100 + k as i32)).collect();
        sub.push(MItem::sep());
        sub.push(MItem::new(tr("Trazer Todos"), 99));
        items.push(MItem::new(tr("Trazer de Volta"), 0).sub(sub));
    }
    let mut sp = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
    unsafe {
        let _ = comum::windows::Win32::Graphics::Gdi::ClientToScreen(h, &mut sp);
    }
    let id = ctxmenu::show_items(h, sp, &items);
    match id {
        1 => {
            if st.edit {
                end_edit();
            } else {
                start_edit();
            }
        }
        2 => {
            shell::set_setting("apps_ordem", "");
            rebuild_keep();
        }
        3 => {
            shell::set_setting("launchpad_sem_sistema", if sem_sis { "0" } else { "1" });
            rebuild_keep();
        }
        99 => {
            shell::set_setting("launchpad_ocultos", "");
            rebuild_keep();
        }
        _ if id >= 100 && ((id - 100) as usize) < hid.len() => {
            let mut v = hid;
            v.remove((id - 100) as usize);
            shell::set_setting("launchpad_ocultos", &v.join("|"));
            rebuild_keep();
        }
        _ => {}
    }
}
/// as teclas do Win+V do Windows, (tecla, solta). O Ctrl que ainda estiver apertado (Ctrl+4 no Spotlight) é solto antes:
/// com ele, o que chegava era Ctrl+Win+V, o painel de saída de som do Windows (issue #1051)
fn teclas_win_v(ctrl_esq: bool, ctrl_dir: bool) -> Vec<(VIRTUAL_KEY, bool)> {
    let v = VIRTUAL_KEY('V' as u16);
    let mut t = Vec::with_capacity(6);
    if ctrl_esq {
        t.push((VK_LCONTROL, true));
    }
    if ctrl_dir {
        t.push((VK_RCONTROL, true));
    }
    t.extend([(VK_LWIN, false), (v, false), (v, true), (VK_LWIN, true)]);
    t
}
/// a Área de Transferência: o nosso histórico direto; com ele desligado, o Win+V do Windows
fn win_v() {
    if crate::copiados::ligado() {
        crate::copiados::pedir();
        return;
    }
    let apertada = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(k.0 as i32) } < 0;
    let inp: Vec<INPUT> = teclas_win_v(apertada(VK_LCONTROL), apertada(VK_RCONTROL))
        .into_iter()
        .map(|(vk, solta)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if solta { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
        })
        .collect();
    unsafe {
        SendInput(&inp, std::mem::size_of::<INPUT>() as i32);
    }
}
fn set_mode(m: i32) {
    let st = s();
    st.kw = None;
    st.mode = m;
    st.chip = 0;
    st.scroll = 0.0;
    mode_changed();
    refresh();
}
/// botão direito num resultado: o menu do shell do Windows (Abrir com, Enviar para...) no visual do Mac, com "Mostrar
/// no Finder" e (painel Apps) "Ocultar do Launchpad" por cima
fn row_menu(h: HWND, l: LPARAM, i: i32) {
    let st = s();
    if st.kw.is_some() {
        return;
    }
    st.sel = i;
    animate();
    paint();
    let r = st.res[st.rows[i as usize].res as usize].clone();
    let (folder, path);
    if r.kind == Kind::App {
        if r.target.contains(":\\") {
            path = r.target.clone();
            folder = path.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or_default();
        } else {
            // app da lista do Iniciar (Store ou atalho)
            folder = "shell:AppsFolder".to_string();
            path = format!("{folder}\\{}", r.target);
        }
    } else if (Kind::Doc..=Kind::Other).contains(&r.kind) && r.target.contains(":\\") {
        path = r.target.clone();
        let mut f = path.rsplit_once('\\').map(|x| x.0.to_string()).unwrap_or_else(|| path.clone());
        if f.len() == 2 {
            f.push('\\'); // C:
        }
        folder = f;
    } else {
        return; // conta, Google, ajustes: sem menu
    }
    let mut sp = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
    unsafe {
        let _ = comum::windows::Win32::Graphics::Gdi::ClientToScreen(h, &mut sp);
    }
    // "Mostrar no Finder" (abrir o local do arquivo), como no menu do Spotlight do Mac
    let on_disk = path.contains(":\\");
    let mut extra = Vec::new();
    if on_disk {
        extra.push(MItem::new(tr("Mostrar no Finder"), 1).shortcut("Ctrl+Enter").icon(0xE838));
    }
    if r.kind == Kind::App && st.mode == 1 {
        extra.push(MItem::new(tr("Ocultar do Launchpad"), 2).icon(0xED1A)); // painel Apps
    }
    if !extra.is_empty() {
        ctxmenu::extra_next(extra);
    }
    let shift = unsafe { comum::windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) } < 0;
    let res = ctxmenu::show(h, sp, &folder, &[path.clone()], shift);
    ctxmenu::extra_next(Vec::new());
    log!("spotlight: menu de {path}{}", if res.chosen { " (comando escolhido)" } else { "" });
    match res.extra {
        1 => open_row(i, true),
        2 => hide_app(i),
        _ if res.chosen => close(false),
        _ => {}
    }
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, mut l: LPARAM) -> LRESULT {
    if matches!(m, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        // o menu do shell (Abrir com, Enviar para) precisa das mensagens do dono
        if let Some(r) = ctxmenu::forward_owner_msg(m, w, l) {
            return r;
        }
    }
    let st = s();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            return LRESULT(0);
        }
        WM_SP_APPS => {
            if AQUECER.load(Ordering::Relaxed) {
                grade::aquece(); // app novo, ou a lista que ainda não estava pronta
            }
            if st.open && (!st.query.is_empty() || mode_panel()) {
                refresh();
            }
            return LRESULT(0);
        }
        WM_SP_ICON => {
            // ícones chegam aos montes: um redesenho só para vários. O relógio não recomeça a cada um (com eles chegando
            // sem parar, o redesenho ficava para o fim)
            if st.visible && !ICONES_VEM.swap(true, Ordering::Relaxed) {
                SetTimer(h, T_ICONS, 24, None);
            }
            return LRESULT(0);
        }
        WM_SP_COMMIT => {
            COMMIT_PENDENTE.store(false, Ordering::Release);
            // o quadro que esperava o vidro sai agora, e não só no próximo tique: na rolagem, esperar o tique seguinte
            // deixava os quadros com 4, 8 e 12 ms misturados e a lista andava aos trancos
            if QUADRO_ADIADO.swap(false, Ordering::AcqRel) && st.frame_active {
                let _ = PostMessageW(h, WM_SP_FRAME, WPARAM(0), LPARAM(0));
            }
            return LRESULT(0);
        }
        WM_SP_FRAME => {
            ui::frame_ack(h, WM_SP_FRAME);
            // mesma proteção do Launchpad (PR #518): mensagem postada passa na frente do clique e da tecla;
            // em telas rápidas (144–240 Hz), o próximo quadro já pode estar na fila antes deste terminar
            if (GetQueueStatus(QS_MOUSEBUTTON | QS_KEY) >> 16) != 0 {
                return LRESULT(0);
            }
            if st.glass && st.no_vidro && st.open {
                let now = anim::now();
                if COMMIT_PENDENTE.load(Ordering::Acquire) && now - *COMMIT_AT.get() < 80.0 {
                    QUADRO_ADIADO.store(true, Ordering::Release);
                    return LRESULT(0);
                }
                if now - *LAST_GLASS_PAINT.get() < mon_period_ms(h) - 1.5 {
                    return LRESULT(0);
                }
            }
            if st.press >= 0 && (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 {
                let dt = ((anim::now() - st.last_frame) / 1000.0).clamp(0.001, 0.05) as f32;
                let cp = cursor_pt(h);
                atualizar_arraste(h, cp, dt);
            }
            let mexia = st.mexeu;
            if !step() {
                st.frame_active = false;
                ui::frame_clock(h, WM_SP_FRAME, false);
            }
            // abrindo ou fechando com o conteúdo parado: o compositor só muda a escala e a opacidade (o quadro logo
            // depois de um movimento ainda é pintado, para o último passo aparecer)
            if st.no_vidro && st.glass && mode_panel() && st.visible && !st.mexeu && !mexia {
                let (f, e) = transition();
                let fkey = (f, e, st.w * sc() / 2.0, st.field_h * sc() / 2.0);
                if *LAST_FADE.get() != fkey {
                    *LAST_FADE.get() = fkey;
                    backdrop::fade(st.back, f, e, fkey.2, fkey.3);
                }
                return LRESULT(0);
            }
            paint();
            return LRESULT(0);
        }
        WM_SP_FILES | WM_SP_SUGG => {
            let keep_sel = |st: &mut S| {
                let keep = if st.sel >= 0 && st.rows[st.sel as usize].res >= 0 { Some(icon_key(&st.res[st.rows[st.sel as usize].res as usize])) } else { None };
                let moved = st.sel >= 0 && st.rows[st.sel as usize].res > 0;
                (keep, moved)
            };
            let (keep, moved) = keep_sel(st);
            if m == WM_SP_FILES {
                let v = Box::from_raw(l.0 as *mut Vec<Res>);
                if w.0 as i32 != GEN.load(Ordering::Relaxed) || !st.open {
                    return LRESULT(0);
                }
                st.files = *v;
            } else {
                let v = Box::from_raw(l.0 as *mut (String, Vec<String>));
                if w.0 as i32 != GEN.load(Ordering::Relaxed) || !st.open {
                    return LRESULT(0);
                }
                st.sugg_for = v.0;
                st.sugg = v.1;
            }
            rebuild();
            if let (true, Some(k)) = (moved, keep) {
                if let Some(i) = st.rows.iter().position(|r| r.res >= 0 && icon_key(&st.res[r.res as usize]) == k) {
                    st.sel = i as i32;
                }
            }
            animate();
            paint();
            return LRESULT(0);
        }
        WM_TIMER => {
            match w.0 {
                T_SEARCH => {
                    let _ = KillTimer(h, T_SEARCH);
                    let q = st.query.trim_end().to_string();
                    let gen = GEN.load(Ordering::Relaxed);
                    let q2 = q.clone();
                    std::thread::spawn(move || search_files(gen, q2));
                    if !q.is_empty() && shell::setting("spotlight_google", "1") == "1" {
                        std::thread::spawn(move || fetch_suggestions(gen, q));
                    }
                }
                T_CARET => {
                    st.caret_on = !st.caret_on;
                    paint();
                }
                T_VOZ => {
                    // o microfone pulsando
                    if !voz::ouvindo() {
                        let _ = KillTimer(h, T_VOZ);
                    }
                    paint();
                }
                T_REGRAB => {
                    let _ = KillTimer(h, T_REGRAB);
                    if st.open {
                        grab(h);
                    }
                }
                T_FRENTE => {
                    if !st.open {
                        let _ = KillTimer(h, T_FRENTE);
                        return LRESULT(0);
                    }
                    let fg = GetForegroundWindow();
                    let mut pid = 0u32;
                    if !fg.0.is_null() {
                        GetWindowThreadProcessId(fg, Some(&mut pid));
                    }
                    // o Iniciar/Pesquisa do Windows na frente (um Win que o gancho não viu): fecha os dois na hora
                    let exe = if pid != 0 { crate::apps::exe_of_pid(pid).to_lowercase() } else { String::new() };
                    if e_iniciar_windows(&exe) {
                        log!("spotlight: o Iniciar/Pesquisa do Windows abriu por cima do Spotlight; fechando os dois");
                        fecha_iniciar_windows();
                        close(false);
                        return LRESULT(0);
                    }
                    if !fg.0.is_null() && fg != h && pid != 0 && pid != GetCurrentProcessId() && !st.file_drag && anim::now() - st.open_at > 1500.0 {
                        log!("spotlight: outra janela na frente ({}) sem tirar o foco, fechando", shell::class_name(fg));
                        close(false);
                    }
                }
                T_ICONS => {
                    let _ = KillTimer(h, T_ICONS);
                    ICONES_VEM.store(false, Ordering::Relaxed);
                    paint();
                }
                T_HOLD => {
                    // segurou um app: a grade treme (como no Launchpad)
                    let _ = KillTimer(h, T_HOLD);
                    if st.press >= 0 && !st.edit && can_arrange() {
                        start_edit();
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_IME_SETCONTEXT => l = LPARAM(l.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)),
        WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_ENDCOMPOSITION => {
            let mut mudou = false;
            if m == WM_IME_STARTCOMPOSITION {
                if st.sel_all {
                    st.query.clear();
                    st.sel_all = false;
                    mudou = true;
                }
                st.cur.fim(); // a composição (chinês, japonês) escreve no fim
            }
            let mut q = std::mem::take(&mut st.query);
            let tratou = st.comp.trata(h, m, l, &mut q, &mut mudou);
            st.query = q.chars().take(200).collect();
            if tratou {
                if mudou {
                    query_changed();
                }
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            let Some(c) = char::from_u32(w.0 as u32) else { return LRESULT(0) };
            if (c as u32) < 32 || c as u32 == 127 {
                return LRESULT(0);
            }
            escreve(c.encode_utf8(&mut [0; 4]));
            query_changed();
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let alt = GetKeyState(VK_MENU.0 as i32) < 0;
            let vk = w.0 as u16;
            if shell::win_no_painel(vk) {
                close(false); // a tecla Windows com o Spotlight aberto: fecha (o Iniciar não abre)
                return LRESULT(0);
            }
            match VIRTUAL_KEY(vk) {
                VK_ESCAPE => {
                    if st.edit {
                        end_edit();
                    } else if !st.query.is_empty() {
                        st.query.clear();
                        st.sel_all = false;
                        st.hist_idx = None;
                        st.cur.fim();
                        query_changed();
                    } else if st.kw.is_some() {
                        st.kw = None;
                        st.hist_idx = None;
                        query_changed();
                    } else if st.mode != 0 {
                        st.mode = 0;
                        st.chip = 0;
                        refresh();
                    } else {
                        close(true);
                    }
                }
                VK_RETURN => open_row_ex(st.sel, ctrl && !shift, ctrl && shift),
                VK_TAB => {
                    // "kl" + Tab: entra no modo da palavra-chave; senão, autocompleta com o item selecionado
                    if st.kw.is_none() {
                        if let Some(k) = keyword(&st.query) {
                            enter_keyword(k);
                        } else if st.sel >= 0 && st.rows[st.sel as usize].res >= 0 {
                            let r = st.res[st.rows[st.sel as usize].res as usize].clone();
                            if let Some(filled) = tab_autocomplete_text(&r, &st.query) {
                                st.query = filled;
                                st.sel_all = false;
                                st.hist_idx = None;
                                st.cur.fim();
                                query_changed();
                            }
                        }
                    }
                }
                VK_UP | VK_DOWN if alt && st.kw.is_none() => {
                    let dir = if VIRTUAL_KEY(vk) == VK_UP { -1 } else { 1 };
                    let cur_q = st.query.clone();
                    if let Some(next_q) = history_step(&st.history, &mut st.hist_idx, &mut st.hist_draft, &cur_q, dir) {
                        st.query = next_q;
                        st.sel_all = false;
                        st.cur.fim();
                        query_changed();
                    }
                }
                VK_PRIOR | VK_NEXT => {
                    st.key_nav = true;
                    kill_disarm();
                    let flags: Vec<bool> = st.rows.iter().map(|r| r.res >= 0).collect();
                    let delta = if VIRTUAL_KEY(vk) == VK_PRIOR { -6 } else { 6 };
                    let next = page_selectable_row(&flags, st.sel, delta);
                    if next != st.sel && next >= 0 {
                        st.sel = next;
                        animate();
                        paint();
                    }
                }
                VK_UP | VK_DOWN => {
                    st.key_nav = true;
                    let dir = if VIRTUAL_KEY(vk) == VK_UP { -1 } else { 1 };
                    if st.sel >= 0 && st.rows[st.sel as usize].ty == RowType::App {
                        let i = st.sel + dir * APP_COLS as i32;
                        if i >= 0 && (i as usize) < st.rows.len() && st.rows[i as usize].ty == RowType::App {
                            st.sel = i;
                            animate();
                            paint();
                        }
                        return LRESULT(0);
                    }
                    if st.sel >= 0 && st.rows[st.sel as usize].ty == RowType::Tile {
                        let top0 = st.rows[st.sel as usize].r.top;
                        let mut i = st.sel;
                        while i + dir >= 0 && ((i + dir) as usize) < st.rows.len() && st.rows[(i + dir) as usize].ty == RowType::Tile && st.rows[(i + dir) as usize].r.top == top0 {
                            i += dir;
                        }
                        st.sel = i;
                    }
                    move_sel(dir);
                }
                VK_HOME | VK_END if !st.query.is_empty() => move_cursor(vk),
                // com texto no campo as setas andam nele; quem já desceu para a grade de apps continua andando nela
                VK_LEFT | VK_RIGHT if !st.query.is_empty() && !(st.key_nav && st.sel >= 0 && matches!(st.rows[st.sel as usize].ty, RowType::Tile | RowType::App)) => move_cursor(vk),
                VK_DELETE if !st.query.is_empty() => {
                    if st.sel_all {
                        st.query.clear();
                        st.sel_all = false;
                    } else {
                        st.cur.apaga(&mut st.query, 1, ctrl);
                    }
                    query_changed();
                }
                VK_LEFT | VK_RIGHT => {
                    st.key_nav = true;
                    if st.sel >= 0 && matches!(st.rows[st.sel as usize].ty, RowType::Tile | RowType::App) {
                        let i = st.sel + if VIRTUAL_KEY(vk) == VK_LEFT { -1 } else { 1 };
                        if i >= 0 && (i as usize) < st.rows.len() && st.rows[i as usize].ty == st.rows[st.sel as usize].ty {
                            st.sel = i;
                            animate();
                            paint();
                        }
                    }
                }
                VK_BACK => {
                    if st.kw.is_some() && st.query.is_empty() {
                        // Backspace com o campo vazio sai da palavra-chave
                        st.kw = None;
                    } else if st.sel_all {
                        st.query.clear();
                        st.sel_all = false;
                        st.cur.fim();
                    } else {
                        st.cur.apaga(&mut st.query, -1, ctrl);
                    }
                    st.key_nav = false;
                    query_changed();
                }
                _ => match vk {
                    0x31..=0x34 if ctrl => {
                        // ⌘1–⌘4 do Mac: Aplicativos, Arquivos, Ações, Área de Transferência
                        if vk == 0x34 {
                            close(false);
                            win_v();
                        } else {
                            st.query.clear();
                            set_mode((vk - 0x30) as i32);
                        }
                    }
                    0x59 if ctrl => {
                        // ⌘Y do Mac: Quick Look do arquivo escolhido
                        if st.sel >= 0 && st.rows[st.sel as usize].res >= 0 {
                            let r = &st.res[st.rows[st.sel as usize].res as usize];
                            if st.kw.is_none() && matches!(r.kind, Kind::Doc | Kind::Image | Kind::Media | Kind::Other) {
                                quicklook::toggle(&r.target);
                            }
                        }
                    }
                    0x41 if ctrl && !st.query.is_empty() => {
                        st.sel_all = true;
                        paint();
                    }
                    0x56 if ctrl => paste(),
                    0x43 if ctrl && st.sel_all => copy_text(&st.query.clone()),
                    0x43 if ctrl => {
                        if let Some(t) = st.cur.texto_selecionado(&st.query) {
                            copy_text(&t);
                        } else if st.sel >= 0 && st.rows[st.sel as usize].res >= 0 {
                            let val = smart_copy_value(&st.res[st.rows[st.sel as usize].res as usize]);
                            if !val.is_empty() {
                                copy_text(&val);
                                shell::siri_sound("spotlight_copy", Some("Pop"));
                            }
                        }
                    }
                    0x58 if ctrl => {
                        // Ctrl+X: recorta o selecionado
                        if st.sel_all {
                            copy_text(&st.query.clone());
                            st.query.clear();
                            st.sel_all = false;
                            query_changed();
                        } else if let Some(t) = st.cur.texto_selecionado(&st.query) {
                            copy_text(&t);
                            st.cur.apaga(&mut st.query, -1, false);
                            query_changed();
                        }
                    }
                    _ => {}
                },
            }
            return LRESULT(0);
        }
        // fechando: o segundo clique de quem clica duas vezes não abre o app de novo
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if !st.open => return LRESULT(0),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let p = lp_pt(l);
            if compact() && st.reveal {
                // Tahoe: os círculos ao lado da cápsula
                for i in 0..4 {
                    let c = circle_rect(i);
                    if p.x < c.left || p.x >= c.right || p.y >= st.field_h {
                        continue;
                    }
                    match i {
                        0 => set_mode(1),
                        3 => {
                            close(false);
                            win_v();
                        }
                        _ => set_mode(if i == 1 { 2 } else { 3 }),
                    }
                    return LRESULT(0);
                }
                if p.x >= pill_w() && p.y < st.field_h {
                    return LRESULT(0);
                }
            }
            if p.y > st.h {
                close(false);
                return LRESULT(0);
            }
            if st.more_r.right > st.more_r.left && inside(&st.more_r, p) {
                st.apps_list = !st.apps_list;
                st.scroll = 0.0;
                mode_changed();
                refresh();
                return LRESULT(0);
            }
            if st.mic_r.right > st.mic_r.left && inside(&st.mic_r, p) {
                if voz::ouvindo() {
                    voz::parar();
                } else {
                    voz::ouvir(h, WM_SP_VOZ);
                    SetTimer(h, T_VOZ, 50, None);
                }
                paint();
                return LRESULT(0);
            }
            // clique no texto do campo: cursor ali; arrastando, seleciona; dois cliques, tudo
            if !st.query.is_empty() && p.y < st.field_h && p.x >= st.campo_x - 10.0 {
                if m == WM_LBUTTONDBLCLK {
                    st.sel_all = true;
                } else {
                    let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    st.sel_all = false;
                    let i = caractere_em(p.x);
                    st.cur.vai(&st.query, i, shift);
                    st.arrasta_texto = true;
                    SetCapture(h);
                }
                st.caret_on = true;
                animate();
                paint();
                return LRESULT(0);
            }
            if has_chips() && p.y > st.field_h && p.y < list_top() {
                if let Some(c) = st.chip_r.iter().position(|r| inside(r, p)) {
                    st.chip = if st.chip == c as i32 + 1 { 0 } else { c as i32 + 1 };
                    st.scroll = 0.0;
                    mode_changed();
                    refresh();
                }
                return LRESULT(0);
            }
            // "Mostrar Mais" / "Mostrar Menos" à direita do cabeçalho da seção
            if p.y > list_top() {
                let y = p.y - list_top() + st.scroll;
                if let Some(rw) = st.rows.iter().find(|r| r.ty == RowType::Head && r.sect >= 0 && y >= r.r.top && y < r.r.bottom && p.x >= r.r.right - 140.0).cloned() {
                    if st.more.contains(&rw.sect) {
                        st.more.remove(&rw.sect);
                        refresh();
                        return LRESULT(0);
                    } else if st.can_more.contains(&rw.sect) {
                        st.more.insert(rw.sect);
                        refresh();
                        return LRESULT(0);
                    }
                }
            }
            let i = row_at(p);
            if i < 0 {
                if st.edit {
                    end_edit();
                }
                return LRESULT(0);
            }
            if st.rows[i as usize].ty == RowType::Mode {
                let kk = st.rows[i as usize].sect;
                if kk == 3 {
                    close(false);
                    win_v();
                } else {
                    set_mode(kk + 1);
                }
                return LRESULT(0);
            }
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if st.rows[i as usize].ty == RowType::App && can_arrange() {
                if st.rows[i as usize].sect == 7 {
                    if st.edit {
                        end_edit();
                        return LRESULT(0);
                    }
                } else {
                    st.press = i;
                    st.dragging = false;
                    st.down_pt = p;
                    st.press_was_sel = i == st.sel;
                    SetCapture(h);
                    if st.edit {
                        return LRESULT(0);
                    }
                    SetTimer(h, T_HOLD, 550, None);
                    st.sel = i;
                    paint(); // o ícone escurece
                    return LRESULT(0);
                }
            }
            let app = st.rows[i as usize].res >= 0 && st.res[st.rows[i as usize].res as usize].kind == Kind::App;
            if app || !row_path(i).is_empty() {
                if m == WM_LBUTTONDBLCLK && !app {
                    open_row(i, ctrl);
                    return LRESULT(0);
                }
                st.fpress = i;
                st.down_pt = p;
                st.press_was_sel = i == st.sel;
                SetCapture(h);
                if st.sel != i {
                    st.sel = i;
                    paint();
                }
                return LRESULT(0);
            }
            if m == WM_LBUTTONDBLCLK || i == st.sel {
                open_row(i, ctrl);
            } else {
                st.sel = i;
                paint();
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let p = lp_pt(l);
            if st.arrasta_texto {
                if w.0 & 1 != 0 {
                    let i = caractere_em(p.x);
                    st.cur.vai(&st.query, i, true);
                    paint();
                    return LRESULT(0);
                }
                st.arrasta_texto = false;
            }
            if liquid::on() && st.open {
                let was = st.sp_hover.y >= 0.0 && st.sp_hover.y < st.field_h;
                let now = p.y < st.field_h;
                st.sp_hover = p;
                if (was || now) && st.reveal && !goo_animating() {
                    animate();
                }
            }
            if liquid::on() && st.open && !st.reveal && st.query.is_empty() && st.mode == 0 && p.y < st.field_h + 8.0 {
                // Tahoe: o ponteiro em cima da cápsula solta os círculos (a gosma)
                st.reveal = true;
                st.reveal_at = anim::now();
                st.broken = 0;
                st.pill = pill_w();
                animate();
            }
            if st.fpress >= 0 {
                if w.0 & 1 == 0 {
                    st.fpress = -1;
                    if GetCapture() == h {
                        let _ = ReleaseCapture();
                    }
                    return LRESULT(0);
                }
                if (p.x - st.down_pt.x).hypot(p.y - st.down_pt.y) >= 6.0 {
                    start_file_drag(h, st.fpress);
                }
                return LRESULT(0);
            }
            if st.press < 0 || w.0 & 1 == 0 {
                return LRESULT(0);
            }
            if !st.dragging {
                if (p.x - st.down_pt.x).hypot(p.y - st.down_pt.y) < 6.0 {
                    return LRESULT(0);
                }
                atualizar_arraste(h, p, 0.016);
            } else {
                st.drag_pt = p;
            }
            ui::frame_clock(h, WM_SP_FRAME, true);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let p = lp_pt(l);
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            if std::mem::take(&mut st.arrasta_texto) {
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                return LRESULT(0);
            }
            if st.fpress >= 0 {
                let i = st.fpress;
                st.fpress = -1;
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                if solta_abre(i, p) {
                    open_row(i, ctrl);
                }
                return LRESULT(0);
            }
            if st.press < 0 {
                return LRESULT(0);
            }
            let _ = KillTimer(h, T_HOLD);
            if GetCapture() == h {
                let _ = ReleaseCapture();
            }
            let i = st.press;
            st.press = -1;
            if st.dragging {
                st.dragging = false;
                save_order();
                animate();
                paint();
                return LRESULT(0);
            }
            if st.edit {
                // o ×: tira o app do painel
                if (i as usize) < st.rows.len() && st.rows[i as usize].res >= 0 {
                    let rr = st.rows[i as usize].r;
                    let cx = (rr.left + rr.right) / 2.0;
                    let (xx, xy, y) = (cx - app_icon() / 2.0 + 7.0, rr.top + app_icon_top() + 7.0, p.y - list_top() + st.scroll);
                    if (p.x - xx).powi(2) + (y - xy).powi(2) <= 196.0 {
                        hide_app(i);
                    }
                }
                return LRESULT(0);
            }
            if solta_abre(i, p) {
                open_row(i, ctrl);
            } else {
                paint(); // soltou fora: o ícone volta a clarear
            }
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let i = row_at(lp_pt(l));
            if (i < 0 || st.rows[i as usize].res < 0) && st.mode == 1 && fold(&st.query).is_empty() {
                apps_menu(h, l);
                return LRESULT(0);
            }
            if i >= 0 && st.rows[i as usize].res >= 0 {
                row_menu(h, l, i);
            }
            return LRESULT(0);
        }
        WM_CONTEXTMENU => return LRESULT(0),
        WM_MOUSEWHEEL => {
            let list_h = panel_h() - list_top();
            let dz = ((w.0 >> 16) as u16 as i16) as f32 / 120.0;
            comum::liquido::rolar_em(h, -dz * 60.0); // a luz do vidro gira um pouco (rust-glass)
            let max = (layout() - list_h).max(0.0);
            // a roda acumula no alvo (vários cliques seguidos somam) e o passo anda até ele a cada quadro
            let pending = st.rola.filter(|(_, ult)| *ult == st.scroll).map(|(alvo, _)| alvo);
            let alvo = wheel_target(st.scroll_now, pending, -dz * ROW_H * 2.0, max);
            if st.rola.is_none() {
                st.scroll = st.scroll_now; // sai de onde a lista está na tela
            }
            if anim::reduce_motion() {
                st.scroll = alvo;
                st.scroll_now = alvo;
                st.rola = None;
            } else {
                st.rola = Some((alvo, st.scroll));
            }
            animate();
            return LRESULT(0);
        }
        WM_SP_VOZ => {
            // o texto enquanto fala e o final viram a busca; um aviso vira a busca também, todo selecionado
            let t = voz::texto(l);
            if !st.open {
                return LRESULT(0);
            }
            match voz::Tipo::de(w) {
                tp @ (voz::Tipo::Parcial | voz::Tipo::Final) => {
                    if !t.is_empty() {
                        st.query = t;
                        st.sel_all = false;
                        query_changed();
                    }
                    if tp == voz::Tipo::Final {
                        let _ = KillTimer(h, T_VOZ);
                    }
                }
                _ => {
                    let _ = KillTimer(h, T_VOZ);
                    log!("spotlight: ditado: {t}");
                    let _ = comum::windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONWARNING);
                    st.query = t;
                    st.sel_all = true;
                    query_changed();
                }
            }
            paint();
            return LRESULT(0);
        }
        WM_SP_FORA => {
            if st.open && !st.file_drag {
                log!("spotlight: clique na mesa, fechando");
                close(false);
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            let lo = w.0 & 0xFFFF;
            if lo == WA_INACTIVE as usize && st.file_drag {
                return LRESULT(0);
            }
            if lo == WA_INACTIVE as usize {
                // logo depois de abrir, sem clique: o Windows tirou o foco por conta própria; pega de volta
                let clicked = GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_MBUTTON.0 as i32) < 0;
                let mut to = HWND(l.0 as *mut c_void);
                if to.0.is_null() {
                    to = GetForegroundWindow();
                }
                let cls = shell::class_name(to);
                // pedido de 02/12/2026 (bug da 2ª tecla Win): com o Spotlight aberto, um Win que o gancho do teclado não
                // viu (o Windows às vezes tira o gancho) abre o Iniciar/Pesquisa do Windows. Quem apertou Win queria fechar
                // o nosso: fecha o do Windows (Esc) e o nosso, em vez de pegar o foco de volta
                let mut pid = 0u32;
                GetWindowThreadProcessId(to, Some(&mut pid));
                let exe = crate::apps::exe_of_pid(pid).to_lowercase();
                if st.open && e_iniciar_windows(&exe) {
                    log!("spotlight: o Win foi ao Windows ({}) com o Spotlight aberto; fechando os dois", exe.rsplit('\\').next().unwrap_or(""));
                    fecha_iniciar_windows();
                    close(false);
                    return LRESULT(0);
                }
                if st.open && !clicked && anim::now() - st.open_at < 1500.0 && st.regrabs < 3 {
                    st.regrabs += 1;
                    log!("spotlight: o Windows tirou o foco ({cls}) {:.0} ms depois de abrir; pegando de volta", anim::now() - st.open_at);
                    SetTimer(h, T_REGRAB, 1, None);
                    return LRESULT(0);
                }
                log!("spotlight: perdeu o foco para {cls}");
                close(false);
            } else {
                let _ = SetFocus(h);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
/// fecha o Iniciar/Pesquisa do Windows que um Win não visto pelo gancho abriu por cima do nosso painel: Esc enquanto ele
/// estiver na frente (o 1º Esc às vezes chega antes de ele aceitar teclas), por até ~1,5 s
pub fn fecha_iniciar_windows() {
    fecha_iniciar_windows_e(|| {});
}
/// o mesmo, e faz `depois` só quando o do Windows saiu da frente: aberto junto, o Spotlight não ganhava o teclado e os
/// dois fechavam
pub fn fecha_iniciar_windows_e(depois: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let mut depois = Some(depois);
        let do_windows = || {
            let mut pid = 0u32;
            GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
            let exe = crate::apps::exe_of_pid(pid).to_lowercase();
            e_iniciar_windows(&exe)
        };
        let mut fora = 0;
        for _ in 0..15 {
            if do_windows() {
                fora = 0;
                let mut e = [INPUT::default(), INPUT::default()];
                for (i, x) in e.iter_mut().enumerate() {
                    x.r#type = INPUT_KEYBOARD;
                    x.Anonymous.ki = KEYBDINPUT { wVk: VK_ESCAPE, dwFlags: if i == 1 { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() };
                }
                SendInput(&e, std::mem::size_of::<INPUT>() as i32);
                std::thread::sleep(std::time::Duration::from_millis(250));
            } else {
                fora += 1;
                if fora == 2 {
                    if let Some(f) = depois.take() {
                        f();
                    }
                }
                if fora >= 4 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
        if let Some(f) = depois {
            f(); // ele não saiu em ~1,5 s: faz mesmo assim
        }
    });
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w, l)
}
fn formats() {
    let tfs = [
        ui::fmt(26.0, DWRITE_FONT_WEIGHT_NORMAL),
        ui::fmt(14.0, DWRITE_FONT_WEIGHT_NORMAL),
        ui::fmt(12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
        ui::fmt(16.0, DWRITE_FONT_WEIGHT_MEDIUM),
        ui::format(12.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_TRAILING),
        ui::format(12.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER),
        ui::format(12.5, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER),
    ];
    let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
    unsafe {
        for tf in &tfs[..5] {
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = comum::cjk::quebrar(tf, DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = tf.SetTrimming(&t, None);
        }
        let _ = tfs[TF_HEAD].SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = tfs[TF_CHIP].SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = tfs[TF_CHIP].SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        // nome embaixo do ícone: uma linha com reticências (só cabe uma: quebrando, "Ajustes do Sistema" virava "Ajustes do")
        let _ = tfs[TF_CELL].SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        let _ = comum::cjk::quebrar(&tfs[TF_CELL], DWRITE_WORD_WRAPPING_NO_WRAP);
        let pontos = ui::dw().CreateEllipsisTrimmingSign(&tfs[TF_CELL]).ok();
        let _ = tfs[TF_CELL].SetTrimming(&t, pontos.as_ref());
    }
    s().tf = Some(tfs);
}
/// onde o Spotlight fica (a Siri abre no mesmo lugar)
pub fn lugar() -> RECT {
    place_rect()
}
/// o campo do modo de busca (o Apps é mais largo, mas o campo não)
pub fn largura_campo() -> f32 {
    if liquid::leopard() {
        560.0
    } else if !liquid::on() {
        720.0
    } else if liquid::golden() {
        GG_BAR_W
    } else {
        640.0
    }
}
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellSpotlight"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), style: CS_DBLCLKS, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellSpotlightFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellSpotlight"), w!("Spotlight"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellSpotlightFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        WND.store(st.wnd.0 as isize, Ordering::Relaxed);
        st.glass = backdrop::attach(st.back);
        let none = 0xFFFF_FFFEu32;
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellSpotlightFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            let corner = 2u32;
            let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
            ui::acrylic(st.back, if ui::dark() { 0x4020_1E1E } else { 0x40F6_F6F6 });
        } else {
            let corner = 1u32;
            let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        }
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const c_void, 4);
    }
    apps::ours().push(st.wnd);
    apps::ours().push(st.back);
    st.s.hwnd = st.wnd;
    formats();
    scan_apps();
    true
}
pub fn rescan() {
    scan_apps();
}
/// Ícone próprio escolhido ou restaurado: o "Apps" do Tahoe/Golden Gate (este painel) guardava o ícone velho para
/// sempre, e só o Launchpad do Sequoia e o Dock trocavam (#397). Os dos apps saem do cache e são lidos de novo.
pub fn icons_changed() {
    let de_app = |k: &str| k.starts_with("app:") || k.starts_with("grade:");
    with_icons(|i| i.map.retain(|k, ic| !de_app(k) || ic.loading));
    let st = s();
    st.bmps.retain(|k, _| !de_app(k));
    *LAST_BACKDROP.get() = None;
    if st.open {
        post(WM_SP_ICON, 0, 0);
    }
}
/// issue #27: clicar no papel de parede fecha o Spotlight
pub fn clicked_desktop() {
    if s().open {
        post(WM_SP_FORA, 0, 0);
    }
}
pub fn is_open() -> bool {
    s().open
}
pub(crate) fn apps_open() -> bool {
    let st = s();
    st.open && st.mode == 1
}
pub fn toggle() {
    if crate::liquid::system1() {
        return; // System 1: o Mac de 1984 não tinha este painel (nada moderno no tema)
    }
    let st = s();
    if st.open {
        close(true);
        st.closed_at = 0;
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 300 {
        return;
    }
    open_with(-1);
}
pub fn open_mode(mode: i32) {
    if crate::liquid::system1() {
        return; // System 1: o Mac de 1984 não tinha este painel (nada moderno no tema)
    }
    let st = s();
    if st.open && st.mode == mode && st.query.is_empty() {
        close(false);
        st.closed_at = 0;
        return;
    }
    if !st.open && unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 300 {
        return;
    }
    st.query.clear();
    st.chip = 0;
    if st.open {
        set_mode(mode);
        return;
    }
    open_with(mode);
}
fn open_with(mode: i32) {
    let _m = crate::desempenho::Abrir::new("spotlight");
    let st = s();
    st.open = true;
    st.hist_idx = None;
    *LAST_BACKDROP.get() = None;
    menubar::sound_changed(false);
    let at = APPS_AT.load(Ordering::Relaxed);
    if at != 0 && unsafe { GetTickCount64() } - at > 5 * 60 * 1000 {
        scan_apps();
    }
    if mode >= 0 {
        st.mode = mode;
    } else if st.query.is_empty() {
        st.mode = 0;
    }
    if !st.visible {
        metricas();
    }
    st.scroll = 0.0;
    st.open_at = anim::now();
    unsafe {
        SetTimer(st.wnd, T_FRENTE, 300, None);
    }
    st.key_nav = false;
    let was_visible = st.visible;
    if !st.visible {
        st.h = st.field_h;
        st.scroll_now = 0.0;
    }
    if !st.visible && liquid::golden() && st.foto.is_none() {
        mede_fundo();
        log!("spotlight: fundo atrás do painel {:.2} (tinta {:.0} %)", st.fundo_lum, tinta_gg().a * 100.0);
    }
    st.visible = true;
    st.sel_top = -1.0;
    st.sel_bot = -1.0;
    st.sel_all = !st.query.is_empty() && st.foto.is_none();
    st.cur.fim();
    st.arrasta_texto = false;
    rebuild();
    if !was_visible {
        st.pill = st.w;
        st.reveal = false;
        st.reveal_at = -1e9;
    }
    if mode >= 1 && mode_panel() {
        layout();
        st.h = panel_h();
        st.scroll_now = 0.0;
        st.pill = st.w;
        mode_changed();
        if st.mode == 1 && !was_visible {
            st.list_in = -1e9; // a grade cresce junto com o vidro (deslizava sozinha por 240 ms)
        }
    }
    if st.foto.is_some() {
        return;
    }
    if !st.query.is_empty() && fold(&st.query).chars().count() >= 2 {
        GEN.fetch_add(1, Ordering::Relaxed);
        unsafe { SetTimer(st.wnd, T_SEARCH, 10, None) };
    }
    // o relógio da abertura começa agora, depois de medir e montar a lista: antes o 1º quadro já saía no meio da mola
    st.open_at = anim::now();
    place();
    animate();
    paint();
    unsafe {
        let fg = GetForegroundWindow();
        let mut pid = 0;
        if !fg.0.is_null() {
            GetWindowThreadProcessId(fg, Some(&mut pid));
        }
        st.prev_fg = if !fg.0.is_null() && pid != GetCurrentProcessId() { fg } else { HWND::default() };
        st.regrabs = 0;
        let _ = ShowWindow(st.wnd, SW_SHOW);
    }
    if !was_visible {
        shell::siri_sound("spotlight_open", Some("Tink"));
    }
    grab(st.wnd);
    st.caret_on = true;
    unsafe { SetTimer(st.wnd, T_CARET, 530, None) };
    if st.mode == 1 {
        grade::aquece(); // o resto da lista, antes de alguém rolar até lá
    }
}
/// depois de o Shell abrir: os ícones da grade de Apps ficam prontos antes do primeiro clique
pub fn warm() {
    AQUECER.store(true, Ordering::Relaxed);
    grade::aquece();
}
static AQUECER: AtomicBool = AtomicBool::new(false);
/// modo foto: o Spotlight aberto (Tahoe: `circulos` mostra a cápsula já com os quatro círculos), `busca` digitada, ou
/// um modo (1 Aplicativos, 2 Arquivos, 3 Ações)
pub fn foto(tela_w: f32, tela_h: f32, busca: &str, modo: i32, circulos: bool) {
    let st = s();
    formats();
    let k = ui::foto_scale();
    st.foto = Some((0.0, 0.0));
    scan_apps();
    st.query = busca.into();
    if busca.chars().count() >= 2 {
        let q = busca.trim_end().to_string();
        search_files(GEN.load(Ordering::Relaxed), q);
    }
    open_with(if modo > 0 { modo } else { -1 });
    // os ícones que a lista pediu (já carregados: na foto tudo é na hora)
    if circulos && liquid::on() && st.query.is_empty() && st.mode == 0 {
        st.reveal = true;
        st.reveal_at = -1e9;
        st.pill = pill_w();
    }
    layout();
    st.h = panel_h();
    st.scroll_now = 0.0;
    if st.sel >= 0 {
        st.sel_top = st.rows[st.sel as usize].r.top;
        st.sel_bot = st.rows[st.sel as usize].r.bottom;
    }
    st.caret_on = true;
    let (mut x, mut y) = ((tela_w - st.w) / 2.0, tela_h * if liquid::on() { 0.30 } else { 0.22 });
    if liquid::leopard() {
        x = tela_w - st.w - 2.0;
        y = menubar::bar_pt();
    }
    st.foto = Some((x * k, y * k));
    paint();
}
// IDataObject/drag: tipos usados acima
#[allow(unused)]
fn _tipos(_: MODIFIERKEYS_FLAGS, _: RegistryValue) {}
type RegistryValue = u32;
/// modo foto --medir: só repinta (o estado do foto() continua)
pub fn foto_repinta() {
    paint();
}
/// o Iniciar/Pesquisa do Windows que a tecla Win abre: no Windows 11 é o searchhost.exe (ou o
/// startmenuexperiencehost.exe); no Windows 10 a pesquisa é o searchapp.exe, que antes não era reconhecido e ficava aberto
/// por cima do Launchpad e do Spotlight
pub fn e_iniciar_windows(exe: &str) -> bool {
    exe.ends_with("startmenuexperiencehost.exe") || exe.ends_with("searchhost.exe") || exe.ends_with("searchapp.exe")
}

#[cfg(test)]
mod kill_tests {
    use super::*;
    fn p(pid: u32, exe: &str, title: &str) -> Proc {
        Proc { pid, exe: exe.into(), path: String::new(), title: title.into() }
    }
    #[test]
    fn run_target_splits_program_and_args() {
        assert_eq!(run_target("notepad a.txt"), ("notepad".to_string(), "a.txt".to_string()));
        assert_eq!(run_target(r#""C:\Program Files\x.exe" -y"#), (r"C:\Program Files\x.exe".to_string(), "-y".to_string()));
        assert_eq!(run_target(" cmd "), ("cmd".to_string(), String::new()));
    }
    #[test]
    fn kill_order_filters_by_name_and_puts_windows_first() {
        let v = vec![p(30, "chrome.exe", ""), p(10, "notepad.exe", "x"), p(20, "chrome.exe", "Google - Chrome"), p(5, "Chrome.exe", "")];
        let o = kill_order(&v, "chrome");
        assert_eq!(o.iter().map(|&i| v[i].pid).collect::<Vec<_>>(), vec![20, 5, 30]);
        // ".exe" não casa: o texto procura no nome sem a extensão
        assert!(kill_order(&v, "exe").is_empty());
        assert_eq!(kill_order(&v, "").len(), 4);
    }
    #[test]
    fn kill_detail_has_no_backslash() {
        assert_eq!(kill_detail(&p(7, "a.exe", r"C:\dir\f.txt")), "C:/dir/f.txt · PID 7");
        assert_eq!(kill_detail(&p(7, "a.exe", "")), "PID 7");
    }
    #[test]
    fn kill_groups_by_exe_and_filters_window_title() {
        let v = vec![
            p(10, "chrome.exe", "YouTube"),
            p(11, "chrome.exe", ""),
            p(12, "notepad.exe", "notes.txt"),
        ];
        let o = kill_order(&v, "");
        let g = group_processes(&v, &o);
        assert_eq!(g.len(), 2);
        let chrome = g.iter().find(|x| x.exe == "chrome.exe").unwrap();
        assert_eq!(chrome.pids, vec![10, 11]);
        assert!(chrome.detail.starts_with("YouTube · 2 "));
        let by_title = kill_order(&v, "youtube");
        assert_eq!(by_title.iter().map(|&i| v[i].pid).collect::<Vec<_>>(), vec![10]);
    }
}

#[cfg(test)]
mod qol_tests {
    use super::*;

    #[test]
    fn selection_wraps_and_pages_cleanly() {
        let flags = [false, true, true, false, true];
        assert_eq!(next_selectable_row(&flags, 1, 1), 2);
        assert_eq!(next_selectable_row(&flags, 2, 1), 4);
        assert_eq!(next_selectable_row(&flags, 4, 1), 1);
        assert_eq!(next_selectable_row(&flags, 1, -1), 4);
        assert_eq!(page_selectable_row(&flags, 1, 6), 4);
        assert_eq!(page_selectable_row(&flags, 4, -6), 1);
    }

    #[test]
    fn history_push_dedups_caps_and_restores_draft() {
        let mut h = Vec::new();
        let mut idx = None;
        let mut draft = String::new();
        for i in 0..30 {
            history_push(&mut h, &mut idx, &mut draft, &format!("q{i}"));
        }
        assert_eq!(h.len(), 25);
        assert_eq!(h.first().map(String::as_str), Some("q5"));
        history_push(&mut h, &mut idx, &mut draft, "q10");
        assert_eq!(h.last().map(String::as_str), Some("q10"));

        assert_eq!(history_step(&h, &mut idx, &mut draft, "typing", -1).as_deref(), Some("q10"));
        assert_eq!(history_step(&h, &mut idx, &mut draft, "q10", -1).as_deref(), Some("q29"));
        assert_eq!(history_step(&h, &mut idx, &mut draft, "q29", 1).as_deref(), Some("q10"));
        assert_eq!(history_step(&h, &mut idx, &mut draft, "q10", 1).as_deref(), Some("typing"));
        assert_eq!(idx, None);
    }

    #[test]
    fn smart_copy_and_tab_autocomplete() {
        let calc = res(Kind::Calc, "42", "42", "40+2", 0);
        assert_eq!(smart_copy_value(&calc), "42");
        assert_eq!(tab_autocomplete_text(&calc, "40+2"), None);

        let folder = res(Kind::Folder, "Projects", r"C:\Projects", r"C:\", 90);
        assert_eq!(smart_copy_value(&folder), r"C:\Projects");
        assert_eq!(tab_autocomplete_text(&folder, "proj").as_deref(), Some(r"C:\Projects\"));

        let app = res(Kind::App, "Visual Studio Code", "vscode.exe", "", 95);
        assert_eq!(tab_autocomplete_text(&app, "vs").as_deref(), Some("Visual Studio Code"));
    }

    #[test]
    fn backdrop_key_detects_scroll_invariance_and_layout_changes() {
        let a = BackdropKey { mode: 3, w: 720f32.to_bits(), h: 300f32.to_bits(), pw: 720f32.to_bits(), tint: [0; 4], reveal: false, broken: 0, fg: [0; 2] };
        let b = a.clone();
        assert!(a == b);
        let c = BackdropKey { h: 340f32.to_bits(), ..a };
        assert!(a != c);
    }
}

#[cfg(test)]
mod testes_win_v {
    use super::*;

    #[test]
    fn solta_o_ctrl_apertado_antes_do_win_v() {
        let v = VIRTUAL_KEY('V' as u16);
        let base = [(VK_LWIN, false), (v, false), (v, true), (VK_LWIN, true)];
        assert_eq!(teclas_win_v(false, false), base);
        let com_ctrl = teclas_win_v(true, true);
        assert_eq!(com_ctrl[..2], [(VK_LCONTROL, true), (VK_RCONTROL, true)]);
        assert_eq!(com_ctrl[2..], base);
    }
}

// ---- Golden Gate sem Siri. No macOS 27, com a Siri desligada (Ajustes > Siri > Desligar Siri), o Spotlight deixa a
// barra escura "Search or Ask" com o microfone e volta a ser o do macOS 26: a cápsula de vidro com a lupa, "Busca do
// Spotlight" e os quatro círculos de modo (medidas e fontes em Documents\macOS27-Theme-Reference\SPOTLIGHT-SEM-SIRI.md).
// No WacOS a Siri desligada é o serviço "Desligada" (siri_provedor=0) em Ajustes > Apple Intelligence e Siri.
// Para o resto do arquivo o tema Golden Gate só vale com a Siri ligada: este `liquid` cobre o crate::liquid e troca
// só o golden(); sem a Siri, o desenho cai no caminho do Tahoe, e o material do vidro continua o do Golden Gate
// (backdrop::current().golden), daí o "quase" igual ao 26.
mod liquid {
    pub use crate::liquid::*;
    /// Golden Gate com a Siri ligada: a barra "Pesquisar ou Perguntar" e o painel separado
    pub fn golden() -> bool {
        crate::liquid::golden() && super::siri_ligada()
    }
}
/// a Siri do WacOS tem um serviço escolhido (siri_provedor ≠ 0); "Desligada" é o 0
fn siri_ligada() -> bool {
    shell::setting("siri_provedor", "0").trim().parse::<usize>().unwrap_or(0) != 0
}
