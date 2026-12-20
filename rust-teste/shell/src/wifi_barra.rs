//! Painel de Wi-Fi da barra de menus (Kind::Net): painel de vidro no estilo do macOS Sequoia/Tahoe,
//! com chave liga/desliga, rede conectada, redes conhecidas, outras redes com sinal/cadeado, campo
//! de senha embutido e fallback limpo quando a permissão de localização do Windows 11 24H2+ bloqueia
//! a varredura (`ERROR_ACCESS_DENIED`): uma folha do Mac explica e abre a Privacidade (Localização), no lugar da lista
//! do Windows (`ms-availablenetworks:`); "Outro…" é a folha "Conectar a Outra Rede" do Mac (rede oculta).
#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

use comum::campo::TextField;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT};
use comum::windows::Win32::NetworkManagement::IpHelper::{GetAdaptersInfo, IP_ADAPTER_INFO, MIB_IF_TYPE_ETHERNET};
use comum::windows::Win32::NetworkManagement::WiFi::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, apps, backdrop, central, liquid, menubar, shell, ui};

const PAD: f32 = 14.0;
const TOP_H: f32 = 42.0;
const HEAD_H: f32 = 22.0;
const ROW_H: f32 = 30.0;
const FOOT_H: f32 = 34.0;
const MAX_LIST_H: f32 = 260.0;
const PW_H: f32 = 152.0;

const WM_WIFI_FRAME: u32 = WM_APP + 92;
const WM_WIFI_DATA: u32 = WM_APP + 93;
const T_POLL: usize = 1;
const T_CARET: usize = 2;

const BLUE: Cor = Cor { r: 0.04, g: 0.52, b: 1.0, a: 1.0 };
const RED: Cor = Cor { r: 1.0, g: 0.27, b: 0.23, a: 1.0 };

#[derive(Clone, PartialEq)]
pub(crate) struct WifiNet {
    pub(crate) ssid: String,
    adapter: GUID,
    signal: u32,
    secure: bool,
    known: bool,
    connected: bool,
    auth: i32,
    profile: String,
}

#[derive(Clone, Default, PartialEq)]
struct WifiScan {
    has_adapter: bool,
    iface_connected: bool,
    wired: bool,
    current_ssid: String,
    nets: Vec<WifiNet>,
    access_denied: bool,
    radio_on: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum HitId {
    Toggle,
    Refresh,
    Disconnect,
    Net(usize),
    Portal,
    WinFlyout,
    LocationSet,
    Settings,
    PwField,
    PwEye,
    PwCancel,
    PwJoin,
    /// Sequoia: a setinha de "Outras Redes" (recolhe/abre)
    OutrasAbre,
    /// Sequoia: "Outro…" (rede oculta)
    Outro,
    /// a linha do cabo (Ethernet): só informa, o clique não faz nada
    Cabo,
}

struct Glass {
    wnd: HWND,
    back: HWND,
    s: ui::GpuSurface,
    glass: bool,
}
impl Default for Glass {
    fn default() -> Self {
        Glass { wnd: HWND::default(), back: HWND::default(), s: ui::GpuSurface::default(), glass: false }
    }
}

#[derive(Default)]
struct S {
    g: Glass,
    mw: f32,
    open: bool,
    open_at: f64,
    closed_at: u32,
    hover: Option<HitId>,
    hits: Vec<(HitId, RectF)>,
    list_clip: RectF,
    scroll_y: f32,
    scroll_target: f32,
    max_scroll: f32,
    sw_pos: f32,
    last_frame: f64,
    scan: WifiScan,
    scanning: bool,
    empty_polls: u8,
    last_size: (i32, i32),
    connecting_ssid: Option<String>,
    err_msg: Option<String>,
    pw_target: Option<WifiNet>,
    pw_field: TextField,
    pw_show: bool,
    caret_at: u32,
    /// Sequoia: "Outras Redes" recolhida
    outras_fechadas: bool,
    tf: Option<[IDWriteTextFormat; 4]>,
}

static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { mw: 308.0, ..Default::default() })
}

static SCANNING: AtomicBool = AtomicBool::new(false);
static LAST_SCAN: AtomicU32 = AtomicU32::new(0);
static CONN_SEQ: AtomicU32 = AtomicU32::new(0);
static SCAN_RES: Mutex<Option<WifiScan>> = Mutex::new(None);
static CONN_RES: Mutex<Option<(String, bool)>> = Mutex::new(None);

// ================= cores e fontes (iguais aos painéis da barra: som.rs e clima_barra.rs)
struct Pal {
    tint: Cor,
    text: Cor,
    text2: Cor,
    sep: Cor,
    hover: Cor,
    circle: Cor,
    circle_glyph: Cor,
    field_bg: Cor,
    field_border: Cor,
}

fn colors() -> Pal {
    if ui::dark() {
        return Pal {
            tint: crate::som::colors().tint,
            text: col(1.0, 1.0, 1.0, 0.92),
            text2: col(1.0, 1.0, 1.0, 0.50),
            sep: col(1.0, 1.0, 1.0, 0.12),
            hover: col(1.0, 1.0, 1.0, 0.10),
            circle: col(1.0, 1.0, 1.0, 0.16),
            circle_glyph: col(1.0, 1.0, 1.0, 0.88),
            field_bg: col(1.0, 1.0, 1.0, 0.09),
            field_border: col(1.0, 1.0, 1.0, 0.22),
        };
    }
    Pal {
        tint: crate::som::colors().tint,
        text: col(0.0, 0.0, 0.0, 0.86),
        text2: col(0.0, 0.0, 0.0, 0.48),
        sep: col(0.0, 0.0, 0.0, 0.10),
        hover: col(0.0, 0.0, 0.0, 0.07),
        circle: col(0.0, 0.0, 0.0, 0.09),
        circle_glyph: col(0.0, 0.0, 0.0, 0.64),
        field_bg: col(1.0, 1.0, 1.0, 0.72),
        field_border: col(0.0, 0.0, 0.0, 0.16),
    }
}

fn raio() -> f32 {
    crate::som::menu_r()
}

fn sc() -> f32 {
    ui::scale(s().g.wnd)
}

fn tfs() -> &'static [IDWriteTextFormat; 4] {
    s().tf.get_or_insert_with(|| {
        let mk = |size: f32, wt: DWRITE_FONT_WEIGHT, wrap: bool| {
            let tf = ui::fmt(size, wt);
            unsafe {
                let _ = comum::cjk::quebrar(&tf, if wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
                if !wrap {
                    if let Ok(el) = ui::dw().CreateEllipsisTrimmingSign(&tf) {
                        let tr_ = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                        let _ = tf.SetTrimming(&tr_, Some(&el));
                    }
                }
            }
            tf
        };
        [
            mk(13.5, DWRITE_FONT_WEIGHT_BOLD, false),      // 0: título
            mk(11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false), // 1: subtítulo de seção
            mk(13.0, DWRITE_FONT_WEIGHT_NORMAL, false),    // 2: linha
            mk(11.5, DWRITE_FONT_WEIGHT_NORMAL, true),     // 3: aviso com quebra
        ]
    })
}

// ================= WLAN (Win32 Native Wi-Fi)
fn ssid_text(s_: &DOT11_SSID) -> String {
    let n = (s_.uSSIDLength as usize).min(s_.ucSSID.len());
    String::from_utf8_lossy(&s_.ucSSID[..n]).into_owned()
}

fn xml_escape(s_: &str) -> String {
    s_.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

fn wired_connected() -> bool {
    unsafe {
        let mut sz = 16 * 1024u32;
        let mut buf = vec![0u8; sz as usize];
        let mut rc = GetAdaptersInfo(Some(buf.as_mut_ptr() as *mut IP_ADAPTER_INFO), &mut sz);
        if rc == ERROR_BUFFER_OVERFLOW.0 {
            buf.resize(sz as usize, 0);
            rc = GetAdaptersInfo(Some(buf.as_mut_ptr() as *mut IP_ADAPTER_INFO), &mut sz);
        }
        if rc == 0 {
            let mut a = buf.as_ptr() as *const IP_ADAPTER_INFO;
            while !a.is_null() {
                let ad = &*a;
                let gw = std::ffi::CStr::from_ptr(ad.GatewayList.IpAddress.String.as_ptr() as *const i8).to_string_lossy();
                if ad.Type == MIB_IF_TYPE_ETHERNET && !gw.is_empty() && gw != "0.0.0.0" {
                    return true;
                }
                a = ad.Next;
            }
        }
        false
    }
}

#[derive(Debug, PartialEq)]
enum Join {
    Direct,
    Password,
    NeedsProfile,
}

impl WifiNet {
    fn join(&self) -> Join {
        if self.known || !self.secure || self.auth == DOT11_AUTH_ALGO_OWE.0 {
            Join::Direct
        } else if [DOT11_AUTH_ALGO_WPA_PSK.0, DOT11_AUTH_ALGO_RSNA_PSK.0, DOT11_AUTH_ALGO_WPA3_SAE.0].contains(&self.auth) {
            Join::Password
        } else {
            // 802.1X exige credenciais/certificados específicos, nunca uma chave PSK.
            Join::NeedsProfile
        }
    }
}

pub(crate) fn other_networks() -> Vec<WifiNet> {
    let mut nets = scan_wifi(false).nets;
    nets.retain(|n| !n.connected);
    nets.sort_by_key(|n| std::cmp::Reverse(n.signal));
    nets
}

fn scan_wifi(force_rescan: bool) -> WifiScan {
    let mut res = WifiScan { wired: wired_connected(), ..Default::default() };
    let cc_radio = central::wifi_radio_state();
    let mut wlan_radio_on: Option<bool> = None;
    let mut any_ok = false;
    let mut saw_denied = false;

    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) == 0 {
            let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
                let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
                res.has_adapter = !items.is_empty();
                let now = GetTickCount();
                let do_scan = force_rescan || now.wrapping_sub(LAST_SCAN.load(Ordering::Relaxed)) > 15000;
                if do_scan {
                    LAST_SCAN.store(now, Ordering::Relaxed);
                }

                for info in items {
                    if info.isState == wlan_interface_state_connected {
                        res.iface_connected = true;
                    }
                    // estado do rádio via WLAN API (backup caso central::wifi_radio_state ainda esteja carregando)
                    let (mut rsz, mut rptr) = (0u32, std::ptr::null_mut::<c_void>());
                    if WlanQueryInterface(h, &info.InterfaceGuid, wlan_intf_opcode_radio_state, None, &mut rsz, &mut rptr, None) == 0 && !rptr.is_null() {
                        let rs = &*(rptr as *const WLAN_RADIO_STATE);
                        let phys = &rs.PhyRadioState[..rs.dwNumberOfPhys.min(64) as usize];
                        if !phys.is_empty() {
                            let on = phys.iter().any(|p| p.dot11SoftwareRadioState == dot11_radio_state_on && p.dot11HardwareRadioState == dot11_radio_state_on);
                            wlan_radio_on = Some(wlan_radio_on.unwrap_or(false) || on);
                        }
                        WlanFreeMemory(rptr);
                    }

                    // rede conectada atual
                    let (mut csz, mut cptr) = (0u32, std::ptr::null_mut::<c_void>());
                    let qrc = WlanQueryInterface(h, &info.InterfaceGuid, wlan_intf_opcode_current_connection, None, &mut csz, &mut cptr, None);
                    if qrc == ERROR_ACCESS_DENIED.0 {
                        saw_denied = true;
                    } else if qrc == 0 && !cptr.is_null() {
                        any_ok = true;
                        let ca = &*(cptr as *const WLAN_CONNECTION_ATTRIBUTES);
                        if ca.isState == wlan_interface_state_connected {
                            res.iface_connected = true;
                            let name = ssid_text(&ca.wlanAssociationAttributes.dot11Ssid);
                            if !name.is_empty() && res.current_ssid.is_empty() {
                                res.current_ssid = name;
                            }
                        }
                        WlanFreeMemory(cptr);
                    }

                    // lê o cache atual ANTES de disparar novo WlanScan: vários drivers limpam a lista
                    // durante a varredura ativa e só devolvem os resultados ~2 s depois.
                    let mut nl: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
                    let lrc = WlanGetAvailableNetworkList(h, &info.InterfaceGuid, 0, None, &mut nl);
                    if lrc == ERROR_ACCESS_DENIED.0 {
                        saw_denied = true;
                    } else if lrc == 0 && !nl.is_null() {
                        any_ok = true;
                        let nets = std::slice::from_raw_parts((*nl).Network.as_ptr(), (*nl).dwNumberOfItems as usize);
                        for nw in nets {
                            let ssid = ssid_text(&nw.dot11Ssid);
                            if ssid.is_empty() {
                                continue;
                            }
                            let connected = (nw.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED) != 0;
                            let known = (nw.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE) != 0;
                            let secure = nw.bSecurityEnabled.as_bool();
                            let auth = nw.dot11DefaultAuthAlgorithm.0;
                            let profile = if known { from_w(&nw.strProfileName) } else { String::new() };

                            if connected && res.current_ssid.is_empty() {
                                res.current_ssid = ssid.clone();
                            }

                            // Mantenha perfil, segurança e placa da mesma entrada, mesmo com SSIDs repetidos.
                            let net = WifiNet {
                                ssid, adapter: info.InterfaceGuid, signal: nw.wlanSignalQuality,
                                secure, known, connected, auth, profile,
                            };
                            if let Some(ex) = res.nets.iter_mut().find(|x| x.ssid == net.ssid) {
                                if (net.connected, net.known, net.secure, net.signal) > (ex.connected, ex.known, ex.secure, ex.signal) {
                                    *ex = net;
                                }
                            } else {
                                res.nets.push(net);
                            }
                        }
                        WlanFreeMemory(nl as *const c_void);
                    }

                    if do_scan {
                        let _ = WlanScan(h, &info.InterfaceGuid, None, None, None);
                    }
                }
                WlanFreeMemory(list as *const c_void);
            }
            WlanCloseHandle(h, None);
        }
    }
    res.access_denied = saw_denied && !any_ok;

    if !res.current_ssid.is_empty() {
        for n in &mut res.nets {
            if n.ssid == res.current_ssid {
                n.connected = true;
            }
        }
    }

    res.nets.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.known.cmp(&a.known))
            .then(b.signal.cmp(&a.signal))
            .then(a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });

    res.radio_on = if cc_radio >= 0 {
        cc_radio == 1
    } else {
        wlan_radio_on.unwrap_or(res.has_adapter)
    };
    res
}

fn start_scan(force_rescan: bool) {
    if SCANNING.swap(true, Ordering::Relaxed) {
        return;
    }
    let wnd = s().g.wnd.0 as isize;
    std::thread::spawn(move || {
        let r = scan_wifi(force_rescan);
        *SCAN_RES.lock().unwrap() = Some(r);
        SCANNING.store(false, Ordering::Relaxed);
        if wnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(wnd as *mut c_void), WM_WIFI_DATA, WPARAM(0), LPARAM(0));
            }
        }
    });
}

/// o Windows já tem um perfil salvo com esse nome nesta placa
unsafe fn perfil_existe(h: HANDLE, g: &GUID, nome: &str) -> bool {
    let nw = wz(nome);
    let mut xml = PWSTR::null();
    let r = WlanGetProfile(h, g, pc(&nw), None, &mut xml, None, None);
    if !xml.is_null() {
        WlanFreeMemory(xml.0 as *const c_void);
    }
    r == 0
}
/// tira o perfil que o painel acabou de criar e não conectou (senha errada): na próxima tentativa ele é escrito de novo
fn apagar_perfil_criado(g: GUID, nome: &str) {
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return;
        }
        let nw = wz(nome);
        let _ = WlanDeleteProfile(h, &g, pc(&nw), None);
        WlanCloseHandle(h, None);
    }
}
/// conecta; devolve se o pedido foi aceito e, quando o perfil foi criado aqui, a placa onde ele ficou
fn connect_wifi_sync(net: &WifiNet, password: &str) -> (bool, Option<GUID>) {
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return (false, None);
        }
        let mut ok = false;
        let mut criado = None;
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            if items.iter().any(|info| info.InterfaceGuid == net.adapter) {
                let g = net.adapter;
                let profile = if net.known && !net.profile.is_empty() && password.is_empty() {
                    Some(net.profile.clone())
                } else if perfil_existe(h, &g, &net.ssid) {
                    // já há um perfil salvo com o nome da rede (pelo Windows ou outro programa, talvez com outra
                    // segurança ou opções): usa ele em vez de sobrescrever sem avisar
                    Some(net.ssid.clone())
                } else {
                    let au = if net.auth == DOT11_AUTH_ALGO_OWE.0 {
                        "OWE"
                    } else if !net.secure {
                        "open"
                    } else if net.auth == DOT11_AUTH_ALGO_WPA3_SAE.0 {
                        "WPA3SAE"
                    } else if net.auth == DOT11_AUTH_ALGO_WPA_PSK.0 {
                        "WPAPSK"
                    } else {
                        "WPA2PSK"
                    };
                    let enc = if au != "open" { "AES" } else { "none" };
                    let mut x = format!(
                        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{0}</name><SSIDConfig><SSID><name>{0}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{au}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>",
                        xml_escape(&net.ssid)
                    );
                    if net.join() == Join::Password {
                        x += &format!(
                            "<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
                            xml_escape(password)
                        );
                    }
                    x += "</security></MSM></WLANProfile>";
                    let xw = wz(&x);
                    let mut reason = 0u32;
                    // sem sobrescrever (false): o perfil com esse nome não existia logo acima
                    if WlanSetProfile(h, &g, 0, pc(&xw), PCWSTR::null(), false, None, &mut reason) == 0 {
                        criado = Some(g);
                        Some(net.ssid.clone())
                    } else {
                        None
                    }
                };

                if let Some(prof) = profile {
                    let pw = wz(&prof);
                    let p = WLAN_CONNECTION_PARAMETERS {
                        wlanConnectionMode: wlan_connection_mode_profile,
                        strProfile: pc(&pw),
                        dot11BssType: dot11_BSS_type_infrastructure,
                        ..Default::default()
                    };
                    ok = WlanConnect(h, &g, &p, None) == 0;
                }
            }
            WlanFreeMemory(list as *const c_void);
        }
        WlanCloseHandle(h, None);
        (ok, criado)
    }
}

/// a lista de redes bloqueada pela Localização do Windows 11 (24H2+): a folha do Mac explica e leva à Privacidade
fn folha_localizacao() {
    use crate::folha::{self, Ctl, Evento, Folha, Icone};
    let f = Folha {
        titulo: tr("O Wi‑Fi precisa da Localização para mostrar as redes próximas."),
        texto: tr("A partir do Windows 11 24H2, a lista de redes Wi‑Fi só fica disponível para outros apps com o Serviço de Localização ligado. Ligue “Serviços de localização” e “Permitir que apps da área de trabalho acessem sua localização” em Privacidade e Segurança."),
        icone: Icone::Simbolo("location.fill".into()),
        ctls: vec![Ctl::Texto(tr("Você ainda pode conectar a uma rede pelo nome com “Outra Rede…”."))],
        botoes: vec![tr("Cancelar"), tr("Abrir Privacidade e Segurança")],
        botoes_esq: vec![tr("Outra Rede…")],
        esc: 0,
        ..Default::default()
    };
    folha::abrir(
        f,
        Box::new(|e, _| {
            match e {
                Evento::Botao(1) => shell::abrir_simples("ms-settings:privacy-location", ""),
                Evento::Botao(100) => {
                    shell::na_interface(Box::new(folha_outra_rede));
                }
                Evento::Mudou(_) | Evento::Duplo(_) => return false,
                _ => {}
            }
            true
        }),
    );
}
/// "Outro…": o "Conectar a Outra Rede" do Mac (nome, segurança e senha), para redes ocultas ou sem a lista
fn folha_outra_rede() {
    use crate::folha::{self, Ctl, Evento, Folha, Icone};
    let seg = vec![tr("Nenhuma"), "WPA2 Pessoal".to_string(), "WPA3 Pessoal".to_string(), "WPA/WPA2 Pessoal".to_string()];
    let f = Folha {
        titulo: tr("Encontrar e conectar a uma rede Wi‑Fi."),
        texto: tr("Digite o nome e a segurança da rede que deseja conectar."),
        icone: Icone::Simbolo("wifi".into()),
        ctls: vec![Ctl::campo(&tr("Nome da Rede:"), "", ""), Ctl::Popup { rotulo: tr("Segurança:"), opcoes: seg, sel: 1 }, Ctl::Senha { rotulo: tr("Senha:"), campo: Default::default() }],
        botoes: vec![tr("Cancelar"), tr("Conectar")],
        esc: 0,
        rotulos: 110.0,
        ..Default::default()
    };
    folha::abrir(
        f,
        Box::new(|e, f| {
            match e {
                Evento::Botao(1) => {
                    let ssid = f.ctls[0].texto().trim().to_string();
                    if ssid.is_empty() {
                        return false;
                    }
                    let (sg, senha) = (f.ctls[1].escolha(), f.ctls[2].texto());
                    std::thread::spawn(move || {
                        let ok = conecta_oculta(&ssid, sg, &senha);
                        crate::log!("wifi: rede oculta \"{ssid}\" ({})", if ok { "conectando" } else { "falhou" });
                    });
                    true
                }
                Evento::Botao(_) => true,
                _ => false,
            }
        }),
    );
}
/// perfil de rede oculta (nonBroadcast) na primeira placa de Wi-Fi e conecta. seg: 0 aberta, 1 WPA2, 2 WPA3, 3 WPA
fn conecta_oculta(ssid: &str, seg: usize, senha: &str) -> bool {
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return false;
        }
        let mut ok = false;
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            if (*list).dwNumberOfItems > 0 {
                let g = (*list).InterfaceInfo[0].InterfaceGuid;
                let au = ["open", "WPA2PSK", "WPA3SAE", "WPAPSK"][seg.min(3)];
                let enc = if seg == 0 { "none" } else { "AES" };
                let mut x = format!(
                    "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{0}</name><SSIDConfig><SSID><name>{0}</name></SSID><nonBroadcast>true</nonBroadcast></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{au}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>",
                    xml_escape(ssid)
                );
                if seg != 0 {
                    x += &format!("<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", xml_escape(senha));
                }
                x += "</security></MSM></WLANProfile>";
                let xw = wz(&x);
                let mut reason = 0u32;
                if WlanSetProfile(h, &g, 0, pc(&xw), PCWSTR::null(), true, None, &mut reason) == 0 {
                    let pw = wz(ssid);
                    let p = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: pc(&pw), dot11BssType: dot11_BSS_type_infrastructure, ..Default::default() };
                    ok = WlanConnect(h, &g, &p, None) == 0;
                }
            }
            WlanFreeMemory(list as *const c_void);
        }
        WlanCloseHandle(h, None);
        ok
    }
}
fn query_connection_state(adapter: GUID) -> (bool, bool, String) {
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return (false, false, String::new());
        }
        let mut connected = false;
        let mut disconnected = true;
        let mut ssid = String::new();
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            for info in items {
                if info.InterfaceGuid != adapter {
                    continue;
                }
                if info.isState != wlan_interface_state_disconnected {
                    disconnected = false;
                }
                if info.isState == wlan_interface_state_connected {
                    connected = true;
                    let (mut csz, mut cptr) = (0u32, std::ptr::null_mut::<c_void>());
                    if WlanQueryInterface(h, &info.InterfaceGuid, wlan_intf_opcode_current_connection, None, &mut csz, &mut cptr, None) == 0 && !cptr.is_null() {
                        let ca = &*(cptr as *const WLAN_CONNECTION_ATTRIBUTES);
                        ssid = ssid_text(&ca.wlanAssociationAttributes.dot11Ssid);
                        WlanFreeMemory(cptr);
                    }
                    break;
                }
            }
            WlanFreeMemory(list as *const c_void);
        }
        WlanCloseHandle(h, None);
        (connected, disconnected, ssid)
    }
}

fn start_connect(net: WifiNet, password: String) {
    let st = s();
    let seq = CONN_SEQ.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    st.connecting_ssid = Some(net.ssid.clone());
    st.err_msg = None;
    replace_window();
    st.last_frame = anim::now();
    ui::frame_clock(st.g.wnd, WM_WIFI_FRAME, true);
    paint();
    let wnd = st.g.wnd.0 as isize;
    std::thread::spawn(move || {
        let ssid = net.ssid.clone();
        let (mut ok, criado) = connect_wifi_sync(&net, &password);
        if ok {
            ok = false;
            // aguarda a associação e autenticação concluírem (até ~6 s) para não limpar "Conectando…" cedo demais
            for step in 0..30 {
                if CONN_SEQ.load(Ordering::Relaxed) != seq {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
                let (conn, disc, cur) = query_connection_state(net.adapter);
                if conn && cur == ssid {
                    ok = true;
                    break;
                }
                if step >= 5 && disc {
                    break;
                }
            }
        }
        if !ok {
            if let Some(g) = criado {
                apagar_perfil_criado(g, &ssid);
            }
        }
        if CONN_SEQ.load(Ordering::Relaxed) != seq {
            return;
        }
        *CONN_RES.lock().unwrap() = Some((ssid, ok));
        let r = scan_wifi(false);
        *SCAN_RES.lock().unwrap() = Some(r);
        if wnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(wnd as *mut c_void), WM_WIFI_DATA, WPARAM(1), LPARAM(0));
            }
        }
    });
}

fn start_disconnect() {
    let st = s();
    st.connecting_ssid = None;
    st.err_msg = None;
    let wnd = st.g.wnd.0 as isize;
    std::thread::spawn(move || {
        unsafe {
            let (mut ver, mut h) = (0u32, HANDLE::default());
            if WlanOpenHandle(2, None, &mut ver, &mut h) == 0 {
                let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
                if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
                    let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
                    for info in items {
                        if info.isState == wlan_interface_state_connected {
                            let _ = WlanDisconnect(h, &info.InterfaceGuid, None);
                        }
                    }
                    WlanFreeMemory(list as *const c_void);
                }
                WlanCloseHandle(h, None);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        let r = scan_wifi(false);
        *SCAN_RES.lock().unwrap() = Some(r);
        if wnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(wnd as *mut c_void), WM_WIFI_DATA, WPARAM(1), LPARAM(0));
            }
        }
    });
}

fn toggle_radio(on: bool) {
    let st = s();
    st.scan.radio_on = on;
    st.err_msg = None;
    if !on {
        st.scan.iface_connected = false;
        st.scan.current_ssid.clear();
        st.scan.nets.clear();
        st.pw_target = None;
    }
    central::set_wifi_radio(on);
    let wnd = st.g.wnd.0 as isize;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(450));
        let r = scan_wifi(on);
        *SCAN_RES.lock().unwrap() = Some(r);
        if wnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(wnd as *mut c_void), WM_WIFI_DATA, WPARAM(1), LPARAM(0));
            }
        }
    });
}

// ================= layout e altura dinâmica
fn list_parts(scan: &WifiScan) -> (Option<usize>, Vec<usize>, Vec<usize>) {
    let conn = scan.nets.iter().position(|n| n.connected);
    let known: Vec<usize> = scan.nets.iter().enumerate().filter(|(_, n)| !n.connected && n.known).map(|(i, _)| i).collect();
    let other: Vec<usize> = scan.nets.iter().enumerate().filter(|(_, n)| !n.connected && !n.known).map(|(i, _)| i).collect();
    (conn, known, other)
}

fn list_content_h(scan: &WifiScan) -> f32 {
    if !scan.has_adapter || !scan.radio_on {
        return ROW_H + 6.0;
    }
    if scan.access_denied {
        let mut h = 0.0;
        if scan.iface_connected {
            h += ROW_H + 4.0;
        }
        h += 42.0 + ROW_H * 2.0 + 10.0;
        return h;
    }
    let (conn, known, other) = list_parts(scan);
    let mut h = 0.0;
    if conn.is_some() {
        h += HEAD_H + ROW_H + 4.0;
    }
    if !known.is_empty() {
        h += HEAD_H + known.len() as f32 * ROW_H + 4.0;
    }
    h += HEAD_H;
    if other.is_empty() {
        h += ROW_H;
    } else {
        h += other.len() as f32 * ROW_H;
    }
    h + 6.0
}

fn show_portal(scan: &WifiScan) -> bool {
    scan.nets.iter().any(|n| n.connected && (!n.secure || n.auth == DOT11_AUTH_ALGO_OWE.0))
}

fn extra_row(st: &S) -> bool {
    st.pw_target.is_none() && (st.err_msg.is_some() || show_portal(&st.scan))
}

fn panel_h() -> f32 {
    content_h() + if extra_row(s()) { ROW_H } else { 0.0 }
}

fn content_h() -> f32 {
    let st = s();
    if st.pw_target.is_some() {
        return PW_H + if st.err_msg.is_some() { 20.0 } else { 0.0 };
    }
    if sequoia() {
        return SQ_TOP + sq_cabo_h(&st.scan) + sq_lista_h(&st.scan, st.outras_fechadas).min(SQ_MAX_LIST) + SQ_FOOT;
    }
    let wired_h = if st.scan.wired && !st.scan.iface_connected { ROW_H + 4.0 } else { 0.0 };
    let lh = list_content_h(&st.scan).min(MAX_LIST_H);
    TOP_H + wired_h + lh + FOOT_H
}

// ================= desenho
unsafe fn text(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, r: RectF, tf: &IDWriteTextFormat, c: Cor) {
    br.SetColor(&c);
    dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}

fn layer(dc: &ID2D1DeviceContext, op: f32) {
    let lp = D2D1_LAYER_PARAMETERS1 {
        contentBounds: rf(-1e7, -1e7, 1e7, 1e7),
        geometricMask: std::mem::ManuallyDrop::new(None),
        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        maskTransform: mat::ident(),
        opacity: op,
        opacityBrush: std::mem::ManuallyDrop::new(None),
        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
    };
    unsafe { dc.PushLayer(&lp, None) };
}

/// desenha 3 arcos de sinal Wi-Fi + ponto inferior, proporcionais a `signal` (0..100)
unsafe fn draw_signal(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, cx: f32, by: f32, signal: u32, ink: Cor) {
    let muted = Cor { r: ink.r, g: ink.g, b: ink.b, a: ink.a * 0.25 };
    let dot_c = if signal > 0 { ink } else { muted };
    br.SetColor(&dot_c);
    dc.FillEllipse(&ell(pt(cx, by - 1.2), 1.3, 1.3), br);

    let props = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        ..Default::default()
    };
    let ss = ui::d2d().CreateStrokeStyle(&props, None).ok();
    let thresholds = [15u32, 45u32, 72u32];
    let radii = [3.6f32, 6.2f32, 8.8f32];
    for (idx, &rad) in radii.iter().enumerate() {
        let on = signal >= thresholds[idx];
        br.SetColor(&if on { ink } else { muted });
        let Ok(g) = ui::d2d().CreatePathGeometry() else { continue };
        let Ok(sk) = g.Open() else { continue };
        let a = std::f32::consts::FRAC_PI_4;
        let dx = rad * a.sin();
        let dy = rad * a.cos();
        sk.BeginFigure(pt(cx - dx, by - dy), D2D1_FIGURE_BEGIN_HOLLOW);
        sk.AddArc(&D2D1_ARC_SEGMENT {
            point: pt(cx + dx, by - dy),
            size: D2D_SIZE_F { width: rad, height: rad },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sk.EndFigure(D2D1_FIGURE_END_OPEN);
        let _ = sk.Close();
        dc.DrawGeometry(&g, br, 1.4, ss.as_ref());
    }
}

unsafe fn draw_toggle(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, s_: RectF, pos: f32, dark: bool) {
    if !liquid::on() {
        draw_toggle_sequoia(dc, br, s_, pos, dark);
        return;
    }
    let p = pos.clamp(0.0, 1.0);
    let off_c = if dark { col(1.0, 1.0, 1.0, 0.22) } else { col(0.0, 0.0, 0.0, 0.16) };
    let bg = col(
        off_c.r + (BLUE.r - off_c.r) * p,
        off_c.g + (BLUE.g - off_c.g) * p,
        off_c.b + (BLUE.b - off_c.b) * p,
        off_c.a + (BLUE.a - off_c.a) * p,
    );
    br.SetColor(&bg);
    let rad = (s_.bottom - s_.top) / 2.0;
    dc.FillRoundedRectangle(&rr(s_, rad, rad), br);
    let kr = rad - 2.0;
    let kw = 24.0;
    let x0 = s_.left + kw / 2.0 + 2.0;
    let x1 = s_.right - kw / 2.0 - 2.0;
    let kx = x0 + (x1 - x0) * p;
    let cy = (s_.top + s_.bottom) / 2.0;
    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
    dc.FillRoundedRectangle(&rr(rf(kx - kw / 2.0, cy - kr, kx + kw / 2.0, cy + kr), kr, kr), br);
}

/// Sequoia: a chave do menu de Wi-Fi do Mac (38 × 22) com o pino redondo e a sombra leve; a pílula larga é só do Tahoe
unsafe fn draw_toggle_sequoia(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, s_: RectF, pos: f32, dark: bool) {
    let p = pos.clamp(0.0, 1.0);
    let (tw, th) = (38.0f32, 22.0f32);
    let cy = (s_.top + s_.bottom) / 2.0;
    let tr_ = rf(s_.right - tw, cy - th / 2.0, s_.right, cy + th / 2.0);
    let off_c = if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.09) };
    br.SetColor(&col(
        off_c.r + (BLUE.r - off_c.r) * p,
        off_c.g + (BLUE.g - off_c.g) * p,
        off_c.b + (BLUE.b - off_c.b) * p,
        off_c.a + (BLUE.a - off_c.a) * p,
    ));
    dc.FillRoundedRectangle(&rr(tr_, th / 2.0, th / 2.0), br);
    if !dark && p < 0.5 {
        br.SetColor(&col(0.0, 0.0, 0.0, 0.06));
        dc.DrawRoundedRectangle(&rr(tr_, th / 2.0, th / 2.0), br, 0.6, None);
    }
    let kx = tr_.left + th / 2.0 + p * (tw - th);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
    dc.FillEllipse(&ell(pt(kx, cy + 0.5), th / 2.0 - 1.2, th / 2.0 - 1.2), br);
    br.SetColor(&if dark { col(0.89, 0.89, 0.89, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
    dc.FillEllipse(&ell(pt(kx, cy), th / 2.0 - 1.5, th / 2.0 - 1.5), br);
}

// ================= Sequoia: o menu de Wi-Fi com as medidas do Mac (298 de largura, linhas de 32, margem de 14, seções
// separadas por linhas, o círculo do Wi-Fi com a força do sinal, "Outras Redes" recolhível e "Outro…" no fim)
const SQ_W: f32 = 298.0;
const SQ_M: f32 = 14.0;
const SQ_TOP: f32 = 41.0;
const SQ_PAD: f32 = 5.0;
const SQ_HEAD: f32 = 22.0;
const SQ_ROW: f32 = 32.0;
const SQ_OUTRO: f32 = 24.0;
const SQ_FOOT: f32 = 31.0;
const SQ_MAX_LIST: f32 = 330.0;

fn sequoia() -> bool {
    !liquid::on()
}

/// a seção da rede com cabo (Ethernet ligado e o Wi-Fi sem rede): só no topo, fora da rolagem
fn sq_cabo_h(scan: &WifiScan) -> f32 {
    if scan.wired && !scan.iface_connected { SQ_PAD + SQ_ROW + SQ_PAD } else { 0.0 }
}

fn sq_lista_h(scan: &WifiScan, outras_fechadas: bool) -> f32 {
    if !scan.has_adapter || !scan.radio_on {
        return SQ_PAD + SQ_ROW + SQ_PAD;
    }
    if scan.access_denied {
        let con = if scan.iface_connected { SQ_ROW } else { 0.0 };
        return SQ_PAD + con + 42.0 + SQ_ROW * 2.0 + SQ_PAD;
    }
    let (conn, known, other) = list_parts(scan);
    let mut h = 0.0;
    if conn.is_some() {
        h += SQ_PAD + SQ_HEAD + SQ_ROW + SQ_PAD;
    }
    if !known.is_empty() {
        h += SQ_PAD + SQ_HEAD + known.len() as f32 * SQ_ROW + SQ_PAD;
    }
    h += SQ_PAD + SQ_HEAD;
    if !outras_fechadas {
        h += other.len().max(1) as f32 * SQ_ROW + SQ_OUTRO;
    }
    h + SQ_PAD
}

#[derive(Clone, Copy)]
enum SqIcone<'a> {
    Sinal(u32),
    Simbolo(&'a str, u16),
}

#[allow(clippy::too_many_arguments)]
unsafe fn sq_linha(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, mw: f32, dark: bool, label: &str, ativa: bool, cadeado: bool, icone: SqIcone, direita: Option<&str>, id: HitId, y: f32) {
    let st = s();
    let row = rf(5.0, y, mw - 5.0, y + SQ_ROW);
    let sobre = st.hover == Some(id);
    if sobre {
        br.SetColor(&p.hover);
        dc.FillRoundedRectangle(&rr(row, 6.0, 6.0), br);
    }
    let cy = y + SQ_ROW / 2.0;
    // os símbolos são os mesmos de antes (o do Wi-Fi no círculo, o sinal e o cadeado à direita): só a grade mudou
    let _ = dark;
    let cx = SQ_M + 11.0;
    br.SetColor(&if ativa { BLUE } else { p.circle });
    dc.FillEllipse(&ell(pt(cx, cy), 11.5, 11.5), br);
    let tinta = if ativa { col(1.0, 1.0, 1.0, 1.0) } else { p.circle_glyph };
    let (nome, fb) = match icone {
        SqIcone::Sinal(_) => ("wifi", 0xE701),
        SqIcone::Simbolo(nome, fb) => (nome, fb),
    };
    // como no Mac: o mesmo símbolo do Wi-Fi dentro do círculo mostra a força do sinal; os arcos que faltam ficam
    // apagados (as figuras do próprio símbolo, como as ondas do volume: 0 o ponto com o arco de dentro, 1 e 2 os de
    // fora). Não há outro indicador de sinal à direita, só o cadeado
    if let SqIcone::Sinal(sig) = icone {
        let apagadas: &[usize] = if sig >= 72 { &[] } else if sig >= 45 { &[2] } else { &[1, 2] };
        br.SetColor(&tinta);
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        if !comum::simbolo::draw_camadas(&rt, nome, rf(cx - 6.5, cy - 6.5, cx + 6.5, cy + 6.5), &br.cast().unwrap(), apagadas, 0.3) {
            central::sym(dc, br, nome, fb, rf(cx - 6.5, cy - 6.5, cx + 6.5, cy + 6.5), tinta);
        }
    } else {
        central::sym(dc, br, nome, fb, rf(cx - 6.5, cy - 6.5, cx + 6.5, cy + 6.5), tinta);
    }
    let mut dir = mw - SQ_M - 8.0;
    if cadeado {
        central::sym(dc, br, "lock.fill", 0xE72E, rf(dir - 13.0, cy - 5.5, dir - 2.0, cy + 5.5), p.text2);
        dir -= 18.0;
    }
    if let Some(d) = direita {
        let tf_r = ui::format(11.5, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_TRAILING);
        text(dc, br, d, rf(dir - 78.0, y, dir - 2.0, y + SQ_ROW), &tf_r, if sobre { BLUE } else { p.text2 });
        dir -= 78.0;
    }
    text(dc, br, label, rf(SQ_M + 34.0, y, dir - 4.0, y + SQ_ROW), &tfs()[2], p.text);
    st.hits.push((id, row));
}

unsafe fn sq_cabecalho(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, mw: f32, titulo: &str, y: f32) {
    let tf = ui::format(13.0, DWRITE_FONT_WEIGHT_BOLD, false, DWRITE_TEXT_ALIGNMENT_LEADING);
    text(dc, br, titulo, rf(SQ_M, y, mw - SQ_M - 20.0, y + SQ_HEAD), &tf, col(p.text.r, p.text.g, p.text.b, p.text.a * 0.88));
}

/// o menu inteiro no Sequoia (fora o modo de senha, que é o mesmo nos dois estilos)
unsafe fn paint_sequoia(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, rt: &ID2D1RenderTarget, p: &Pal, mw: f32, h: f32, dark: bool) {
    let st = s();
    let tf = tfs();
    let px = 1.0 / sc();
    let sep = |y: f32| {
        br.SetColor(&p.sep);
        dc.FillRectangle(&rf(SQ_M, y, mw - SQ_M, y + px), br);
    };

    // topo: "Wi-Fi" e a chave
    text(dc, br, "Wi‑Fi", rf(SQ_M, 8.5, mw - 70.0, 30.5), &tf[0], p.text);
    if st.scan.has_adapter {
        let sw_r = rf(mw - 13.5 - 38.0, 8.5, mw - 13.5, 30.5);
        draw_toggle(dc, br, sw_r, st.sw_pos, dark);
        st.hits.push((HitId::Toggle, sw_r));
    }
    let mut y = SQ_TOP;
    sep(y);

    if st.scan.wired && !st.scan.iface_connected {
        y += SQ_PAD;
        sq_linha(dc, br, p, mw, dark, &tr("Ethernet — Conectado"), true, false, SqIcone::Simbolo("cable.connector", 0xE839), None, HitId::Cabo, y);
        y += SQ_ROW + SQ_PAD;
        sep(y);
    }

    // a lista rolável
    let foot_y = h - SQ_FOOT;
    let clip = rf(0.0, y + 1.0, mw, foot_y);
    st.list_clip = clip;
    let total_h = sq_lista_h(&st.scan, st.outras_fechadas);
    let view_h = (foot_y - y).max(1.0);
    st.max_scroll = (total_h - view_h).max(0.0);
    st.scroll_target = st.scroll_target.clamp(0.0, st.max_scroll);
    st.scroll_y = st.scroll_y.clamp(0.0, st.max_scroll);
    rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
    let mut ly = y - st.scroll_y;

    if !st.scan.has_adapter || !st.scan.radio_on {
        let msg = if !st.scan.has_adapter { tr("Nenhum adaptador Wi‑Fi encontrado") } else { tr("O Wi‑Fi está desligado") };
        text(dc, br, &msg, rf(SQ_M, ly + SQ_PAD, mw - SQ_M, ly + SQ_PAD + SQ_ROW), &tf[2], p.text2);
    } else if st.scan.access_denied {
        ly += SQ_PAD;
        if st.scan.iface_connected {
            let lbl = if st.scan.current_ssid.is_empty() { format!("Wi-Fi: {}", tr("Conectado")) } else { st.scan.current_ssid.clone() };
            let rlbl = if st.hover == Some(HitId::Disconnect) { Some(tr("Desconectar")) } else { None };
            sq_linha(dc, br, p, mw, dark, &lbl, true, false, SqIcone::Sinal(100), rlbl.as_deref(), HitId::Disconnect, ly);
            ly += SQ_ROW;
        }
        let msg = tr("A permissão de localização está desligada; o Windows bloqueia a lista de redes para outros apps.");
        text(dc, br, &msg, rf(SQ_M, ly + 2.0, mw - SQ_M, ly + 40.0), &tf[3], p.text2);
        ly += 42.0;
        sq_linha(dc, br, p, mw, dark, &tr("Lista de Wi‑Fi do Windows…"), true, false, SqIcone::Simbolo("wifi", 0xE701), None, HitId::WinFlyout, ly);
        ly += SQ_ROW;
        sq_linha(dc, br, p, mw, dark, &tr("Ativar Localização…"), false, false, SqIcone::Simbolo("location.fill", 0xE707), None, HitId::LocationSet, ly);
    } else {
        let (conn, known, other) = list_parts(&st.scan);
        let conectando_ssid = st.connecting_ssid.clone();
        let conectando = |n: &WifiNet| if conectando_ssid.as_deref() == Some(n.ssid.as_str()) { Some(tr("Conectando…")) } else { None };
        if let Some(ci) = conn {
            let n = st.scan.nets[ci].clone();
            ly += SQ_PAD;
            sq_cabecalho(dc, br, p, mw, &tr("Rede Conhecida"), ly);
            ly += SQ_HEAD;
            let rlbl = if st.hover == Some(HitId::Disconnect) { Some(tr("Desconectar")) } else { conectando(&n) };
            sq_linha(dc, br, p, mw, dark, &n.ssid, true, n.secure, SqIcone::Sinal(n.signal), rlbl.as_deref(), HitId::Disconnect, ly);
            ly += SQ_ROW + SQ_PAD;
            sep(ly);
        }
        if !known.is_empty() {
            ly += SQ_PAD;
            sq_cabecalho(dc, br, p, mw, &tr("Redes Conhecidas"), ly);
            ly += SQ_HEAD;
            for idx in known {
                let n = st.scan.nets[idx].clone();
                sq_linha(dc, br, p, mw, dark, &n.ssid, false, n.secure, SqIcone::Sinal(n.signal), conectando(&n).as_deref(), HitId::Net(idx), ly);
                ly += SQ_ROW;
            }
            ly += SQ_PAD;
            sep(ly);
        }
        // "Outras Redes" com a setinha: clicando, recolhe ou abre a lista (como no Mac)
        ly += SQ_PAD;
        sq_cabecalho(dc, br, p, mw, &tr("Outras Redes"), ly);
        let cab = rf(5.0, ly, mw - 5.0, ly + SQ_HEAD);
        let (chx, chy) = (mw - SQ_M - 5.0, ly + SQ_HEAD / 2.0);
        br.SetColor(&if st.hover == Some(HitId::OutrasAbre) { p.text } else { p.text2 });
        let pts = if st.outras_fechadas { [pt(chx - 2.0, chy - 4.5), pt(chx + 2.5, chy), pt(chx - 2.0, chy + 4.5)] } else { [pt(chx - 4.5, chy - 2.0), pt(chx, chy + 2.5), pt(chx + 4.5, chy - 2.0)] };
        dc.DrawLine(pts[0], pts[1], br, 1.5, None);
        dc.DrawLine(pts[1], pts[2], br, 1.5, None);
        st.hits.push((HitId::OutrasAbre, cab));
        ly += SQ_HEAD;
        if !st.outras_fechadas {
            if other.is_empty() {
                let msg = if st.scanning { tr("Procurando…") } else { tr("Nenhuma rede encontrada") };
                text(dc, br, &msg, rf(SQ_M, ly, mw - SQ_M, ly + SQ_ROW), &tf[2], p.text2);
                ly += SQ_ROW;
            } else {
                for idx in other {
                    let n = st.scan.nets[idx].clone();
                    sq_linha(dc, br, p, mw, dark, &n.ssid, false, n.secure, SqIcone::Sinal(n.signal), conectando(&n).as_deref(), HitId::Net(idx), ly);
                    ly += SQ_ROW;
                }
            }
            // "Outro…": rede oculta (a lista do Windows tem "Rede oculta")
            let orow = rf(5.0, ly, mw - 5.0, ly + SQ_OUTRO);
            if st.hover == Some(HitId::Outro) {
                br.SetColor(&p.hover);
                dc.FillRoundedRectangle(&rr(orow, 6.0, 6.0), br);
            }
            text(dc, br, &tr("Outro…"), rf(SQ_M, ly, mw - SQ_M, ly + SQ_OUTRO), &tf[2], p.text);
            st.hits.push((HitId::Outro, orow));
        }
    }

    if st.max_scroll > 0.5 {
        let track_h = (view_h - 8.0).max(12.0);
        let thumb_h = ((view_h / total_h) * track_h).clamp(18.0, track_h);
        let thumb_y = clip.top + 4.0 + (st.scroll_y / st.max_scroll) * (track_h - thumb_h);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.25) } else { col(0.0, 0.0, 0.0, 0.22) });
        dc.FillRoundedRectangle(&rr(rf(mw - 5.5, thumb_y, mw - 2.5, thumb_y + thumb_h), 1.5, 1.5), br);
    }
    rt.PopAxisAlignedClip();

    // rodapé: Ajustes de Wi-Fi…
    sep(foot_y);
    let set_r = rf(5.0, foot_y + 3.0, mw - 5.0, h - 3.0);
    if st.hover == Some(HitId::Settings) {
        br.SetColor(&p.hover);
        dc.FillRoundedRectangle(&rr(set_r, 6.0, 6.0), br);
    }
    text(dc, br, &tr("Ajustes de Wi‑Fi…"), rf(SQ_M, foot_y, mw - SQ_M, h), &tf[2], p.text);
    st.hits.push((HitId::Settings, set_r));
}

unsafe fn paint_on(dc: &ID2D1DeviceContext, fade: f32) {
    let st = s();
    let (mw, h, r) = (st.mw, panel_h(), raio());
    let p = colors();
    let dark = ui::dark();
    let tf = tfs();
    let Ok(br) = dc.CreateSolidColorBrush(&p.text, None) else { return };
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let all = rf(0.0, 0.0, mw, h);

    layer(dc, fade);
    if !st.g.glass {
        br.SetColor(&if dark { col(0.17, 0.17, 0.18, 0.80) } else { col(0.965, 0.965, 0.965, 0.80) });
        dc.FillRoundedRectangle(&rr(all, r, r), &br);
    }
    if liquid::on() {
        liquid::rim0(&rt, all, r, dark);
    } else {
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, mw - 0.5, h - 0.5), r, r), &br, 1.0, None);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&rr(rf(1.5, 1.5, mw - 1.5, h - 1.5), r - 1.0, r - 1.0), &br, 1.0, None);
    }

    st.hits.clear();
    let px = 1.0 / sc();
    let sep = |y: f32| {
        br.SetColor(&p.sep);
        dc.FillRectangle(&rf(10.0, y, mw - 10.0, y + px), &br);
    };

    // modo senha (para rede desconhecida protegida)
    if let Some(target) = st.pw_target.clone() {
        let prompt = tr("Digite a senha de “{}”").replace("{}", &target.ssid);
        text(dc, &br, "Wi‑Fi", rf(PAD, 10.0, mw - PAD, 32.0), &tf[0], p.text);
        text(dc, &br, &prompt, rf(PAD, 36.0, mw - PAD, 56.0), &tf[2], p.text2);

        let fr = rf(PAD, 62.0, mw - PAD, 92.0);
        br.SetColor(&p.field_bg);
        dc.FillRoundedRectangle(&rr(fr, 7.0, 7.0), &br);
        br.SetColor(&col(BLUE.r, BLUE.g, BLUE.b, 0.72));
        dc.DrawRoundedRectangle(&rr(fr, 7.0, 7.0), &br, 1.4, None);

        let eye_r = rf(fr.right - 28.0, fr.top + 2.0, fr.right - 4.0, fr.bottom - 2.0);
        if st.hover == Some(HitId::PwEye) {
            br.SetColor(&p.hover);
            dc.FillRoundedRectangle(&rr(eye_r, 5.0, 5.0), &br);
        }
        central::sym(dc, &br, if st.pw_show { "eye.slash" } else { "eye" }, if st.pw_show { 0xED1A } else { 0xE7B3 }, rf(eye_r.left + 4.0, eye_r.top + 5.0, eye_r.right - 4.0, eye_r.bottom - 5.0), p.text2);

        let mut shown = st.pw_field.clone();
        if !st.pw_show {
            shown.text = vec!['•' as u16; st.pw_field.text.len()];
        }
        let caret_on = (unsafe { GetTickCount() }.wrapping_sub(st.caret_at) / 530) % 2 == 0;
        let sel_br = dc.CreateSolidColorBrush(&col(BLUE.r, BLUE.g, BLUE.b, 0.35), None).ok();
        let cur_br = dc.CreateSolidColorBrush(&p.text, None).ok();
        if let (Some(sb), Some(cb)) = (sel_br, cur_br) {
            br.SetColor(&p.text);
            let txt_rc = rf(fr.left + 8.0, fr.top + 2.0, eye_r.left - 4.0, fr.bottom - 2.0);
            shown.draw(&rt, ui::dw(), &tf[2], txt_rc, &br.cast().unwrap(), &sb.cast().unwrap(), &cb.cast().unwrap(), caret_on, false);
            st.pw_field.last_rect = shown.last_rect;
            st.pw_field.last_offset = shown.last_offset;
        }
        st.hits.push((HitId::PwField, rf(fr.left, fr.top, eye_r.left, fr.bottom)));
        st.hits.push((HitId::PwEye, eye_r));

        if let Some(err) = &st.err_msg {
            text(dc, &br, err, rf(PAD, 96.0, mw - PAD, 114.0), &tf[1], RED);
        }

        let by = h - 38.0;
        let join_r = rf(mw - PAD - 78.0, by, mw - PAD, by + 26.0);
        let canc_r = rf(join_r.left - 86.0, by, join_r.left - 8.0, by + 26.0);

        br.SetColor(&if st.hover == Some(HitId::PwCancel) { p.hover } else { p.circle });
        dc.FillRoundedRectangle(&rr(canc_r, 6.0, 6.0), &br);
        let tf_c = ui::format(12.5, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
        text(dc, &br, &tr("Cancelar"), canc_r, &tf_c, p.text);

        let can_join = !st.pw_field.is_empty() && st.connecting_ssid.is_none();
        br.SetColor(&if can_join { BLUE } else { col(BLUE.r, BLUE.g, BLUE.b, 0.45) });
        dc.FillRoundedRectangle(&rr(join_r, 6.0, 6.0), &br);
        let jlbl = if st.connecting_ssid.is_some() { tr("Conectando…") } else { tr("Conectar") };
        text(dc, &br, &jlbl, join_r, &tf_c, col(1.0, 1.0, 1.0, 1.0));

        st.hits.push((HitId::PwCancel, canc_r));
        if can_join {
            st.hits.push((HitId::PwJoin, join_r));
        }
        dc.PopLayer();
        return;
    }

    let h = content_h();
    if extra_row(st) {
        let row = rf(PAD, h - 2.0, mw - PAD, h + ROW_H - 2.0);
        if let Some(err) = &st.err_msg {
            text(dc, &br, err, row, &tf[2], RED);
        } else {
            text(dc, &br, &tr("Abrir página de login da rede"), row, &tf[2], BLUE);
            st.hits.push((HitId::Portal, row));
        }
    }

    if sequoia() {
        paint_sequoia(dc, &br, &rt, &p, mw, h, dark);
        dc.PopLayer();
        return;
    }

    // cabeçalho: "Wi-Fi" + atualizar + chave liga/desliga
    text(dc, &br, "Wi‑Fi", rf(PAD, 9.0, mw - 110.0, 33.0), &tf[0], p.text);
    if st.scan.has_adapter {
        let sw_r = rf(mw - PAD - 40.0, 10.0, mw - PAD, 32.0);
        draw_toggle(dc, &br, sw_r, st.sw_pos, dark);
        st.hits.push((HitId::Toggle, sw_r));

        if st.scan.radio_on && !st.scan.access_denied {
            let rf_r = rf(sw_r.left - 30.0, 10.0, sw_r.left - 6.0, 32.0);
            if st.hover == Some(HitId::Refresh) {
                br.SetColor(&p.hover);
                dc.FillRoundedRectangle(&rr(rf_r, 6.0, 6.0), &br);
            }
            central::sym(dc, &br, "arrow.clockwise", 0xE72C, rf(rf_r.left + 5.0, rf_r.top + 4.0, rf_r.right - 5.0, rf_r.bottom - 4.0), p.text2);
            st.hits.push((HitId::Refresh, rf_r));
        }
    }

    let mut y = TOP_H;
    sep(y);

    if st.scan.wired && !st.scan.iface_connected {
        let er = rf(5.0, y + 3.0, mw - 5.0, y + ROW_H);
        let cy = (er.top + er.bottom) / 2.0;
        br.SetColor(&BLUE);
        dc.FillEllipse(&ell(pt(PAD + 11.0, cy), 11.0, 11.0), &br);
        central::sym(dc, &br, "cable.connector", 0xE839, rf(PAD + 4.5, cy - 6.5, PAD + 17.5, cy + 6.5), col(1.0, 1.0, 1.0, 1.0));
        text(dc, &br, &tr("Ethernet — Conectado"), rf(PAD + 28.0, er.top, mw - PAD, er.bottom), &tf[2], p.text);
        y += ROW_H + 4.0;
        sep(y);
    }

    // área rolável da lista
    let foot_y = h - FOOT_H;
    let clip = rf(0.0, y + 1.0, mw, foot_y);
    st.list_clip = clip;
    let total_h = list_content_h(&st.scan);
    let view_h = (foot_y - y).max(1.0);
    st.max_scroll = (total_h - view_h).max(0.0);
    st.scroll_target = st.scroll_target.clamp(0.0, st.max_scroll);
    st.scroll_y = st.scroll_y.clamp(0.0, st.max_scroll);

    rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
    let mut ly = y + 2.0 - st.scroll_y;

    let draw_row = |dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, label: &str, active: bool, secure: bool, signal: Option<u32>, right_lbl: Option<&str>, id: HitId, yy: f32, hits: &mut Vec<(HitId, RectF)>| {
        let row = rf(5.0, yy + 1.0, mw - 5.0, yy + ROW_H - 1.0);
        let hovered = st.hover == Some(id);
        if hovered {
            br.SetColor(&p.hover);
            dc.FillRoundedRectangle(&rr(row, 7.0, 7.0), br);
        }
        let cy = yy + ROW_H / 2.0;
        let cc = pt(PAD + 11.0, cy);
        br.SetColor(&if active { BLUE } else { p.circle });
        dc.FillEllipse(&ell(cc, 11.5, 11.5), br);
        central::sym(dc, br, "wifi", 0xE701, rf(cc.x - 6.5, cy - 6.5, cc.x + 6.5, cy + 6.5), if active { col(1.0, 1.0, 1.0, 1.0) } else { p.circle_glyph });

        let mut text_r = mw - PAD - 8.0;
        if let Some(sig) = signal {
            draw_signal(dc, br, mw - PAD - 10.0, cy + 4.5, sig, p.text);
            text_r -= 24.0;
        }
        if secure {
            central::sym(dc, br, "lock.fill", 0xE72E, rf(text_r - 13.0, cy - 5.5, text_r - 2.0, cy + 5.5), p.text2);
            text_r -= 18.0;
        }
        if let Some(rl) = right_lbl {
            let tf_r = ui::format(11.5, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_TRAILING);
            text(dc, br, rl, rf(text_r - 78.0, yy, text_r - 2.0, yy + ROW_H), &tf_r, if hovered { BLUE } else { p.text2 });
            text_r -= 78.0;
        }
        text(dc, br, label, rf(PAD + 28.0, yy, text_r, yy + ROW_H), &tf[2], p.text);
        hits.push((id, row));
    };

    if !st.scan.has_adapter {
        text(dc, &br, &tr("Nenhum adaptador Wi‑Fi encontrado"), rf(PAD, ly, mw - PAD, ly + ROW_H), &tf[2], p.text2);
    } else if !st.scan.radio_on {
        text(dc, &br, &tr("O Wi‑Fi está desligado"), rf(PAD, ly, mw - PAD, ly + ROW_H), &tf[2], p.text2);
    } else if st.scan.access_denied {
        if st.scan.iface_connected {
            let lbl = if st.scan.current_ssid.is_empty() { format!("Wi-Fi: {}", tr("Conectado")) } else { st.scan.current_ssid.clone() };
            let rlbl = if st.hover == Some(HitId::Disconnect) { Some(tr("Desconectar")) } else { None };
            draw_row(dc, &br, &lbl, true, false, None, rlbl.as_deref(), HitId::Disconnect, ly, &mut st.hits);
            ly += ROW_H + 4.0;
        }
        let msg = tr("A permissão de localização está desligada; o Windows bloqueia a lista de redes para outros apps.");
        text(dc, &br, &msg, rf(PAD, ly + 2.0, mw - PAD, ly + 40.0), &tf[3], p.text2);
        ly += 42.0;

        // botão 1: a folha do Mac que explica a Localização (no lugar da lista de Wi-Fi do Windows)
        draw_row(dc, &br, &tr("Mostrar Redes Wi‑Fi…"), true, false, None, None, HitId::WinFlyout, ly, &mut st.hits);
        ly += ROW_H;

        // botão 2: abre Permissões de Localização do Windows
        let row2 = rf(5.0, ly + 1.0, mw - 5.0, ly + ROW_H - 1.0);
        if st.hover == Some(HitId::LocationSet) {
            br.SetColor(&p.hover);
            dc.FillRoundedRectangle(&rr(row2, 7.0, 7.0), &br);
        }
        let cy2 = ly + ROW_H / 2.0;
        let cc2 = pt(PAD + 11.0, cy2);
        br.SetColor(&p.circle);
        dc.FillEllipse(&ell(cc2, 11.5, 11.5), &br);
        central::sym(dc, &br, "location.fill", 0xE707, rf(cc2.x - 6.0, cy2 - 6.0, cc2.x + 6.0, cy2 + 6.0), p.circle_glyph);
        text(dc, &br, &tr("Ativar Localização…"), rf(PAD + 28.0, ly, mw - PAD, ly + ROW_H), &tf[2], p.text);
        st.hits.push((HitId::LocationSet, row2));
    } else {
        let (conn, known, other) = list_parts(&st.scan);
        if let Some(ci) = conn {
            let n = &st.scan.nets[ci];
            text(dc, &br, &tr("Rede Conhecida"), rf(PAD, ly, mw - PAD, ly + HEAD_H), &tf[1], p.text2);
            ly += HEAD_H;
            let rlbl = if st.hover == Some(HitId::Disconnect) {
                Some(tr("Desconectar"))
            } else if st.connecting_ssid.as_deref() == Some(n.ssid.as_str()) {
                Some(tr("Conectando…"))
            } else {
                None
            };
            draw_row(dc, &br, &n.ssid, true, n.secure, Some(n.signal), rlbl.as_deref(), HitId::Disconnect, ly, &mut st.hits);
            ly += ROW_H + 4.0;
        }
        if !known.is_empty() {
            text(dc, &br, &tr("Redes Conhecidas"), rf(PAD, ly, mw - PAD, ly + HEAD_H), &tf[1], p.text2);
            ly += HEAD_H;
            for idx in known {
                let n = &st.scan.nets[idx];
                let rlbl = if st.connecting_ssid.as_deref() == Some(n.ssid.as_str()) { Some(tr("Conectando…")) } else { None };
                draw_row(dc, &br, &n.ssid, false, n.secure, Some(n.signal), rlbl.as_deref(), HitId::Net(idx), ly, &mut st.hits);
                ly += ROW_H;
            }
            ly += 4.0;
        }
        text(dc, &br, &tr("Outras Redes"), rf(PAD, ly, mw - PAD, ly + HEAD_H), &tf[1], p.text2);
        ly += HEAD_H;
        if other.is_empty() {
            let msg = if st.scanning { tr("Procurando…") } else { tr("Nenhuma rede encontrada") };
            text(dc, &br, &msg, rf(PAD, ly, mw - PAD, ly + ROW_H), &tf[2], p.text2);
        } else {
            for idx in other {
                let n = &st.scan.nets[idx];
                let rlbl = if st.connecting_ssid.as_deref() == Some(n.ssid.as_str()) { Some(tr("Conectando…")) } else { None };
                draw_row(dc, &br, &n.ssid, false, n.secure, Some(n.signal), rlbl.as_deref(), HitId::Net(idx), ly, &mut st.hits);
                ly += ROW_H;
            }
        }
    }

    // barra de rolagem discreta quando houver overflow
    if st.max_scroll > 0.5 {
        let track_h = (view_h - 8.0).max(12.0);
        let thumb_h = ((view_h / total_h) * track_h).clamp(18.0, track_h);
        let thumb_y = clip.top + 4.0 + (st.scroll_y / st.max_scroll) * (track_h - thumb_h);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.25) } else { col(0.0, 0.0, 0.0, 0.22) });
        dc.FillRoundedRectangle(&rr(rf(mw - 5.5, thumb_y, mw - 2.5, thumb_y + thumb_h), 1.5, 1.5), &br);
    }

    rt.PopAxisAlignedClip();

    // rodapé: Ajustes de Wi-Fi…
    sep(foot_y);
    let set_r = rf(5.0, foot_y + 4.0, mw - 5.0, h - 4.0);
    if st.hover == Some(HitId::Settings) {
        br.SetColor(&p.hover);
        dc.FillRoundedRectangle(&rr(set_r, 6.0, 6.0), &br);
    }
    text(dc, &br, &tr("Ajustes de Wi‑Fi…"), rf(PAD, set_r.top, mw - PAD, set_r.bottom), &tf[2], p.text);
    st.hits.push((HitId::Settings, set_r));

    dc.PopLayer();
}

fn paint() {
    let st = s();
    if !st.open {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((st.mw * k).round() as i32, (panel_h() * k).round() as i32);
    let mo = anim::panel_in(anim::now() - st.open_at);
    let Some(dc) = ui::gpu_begin(&mut st.g.s, wpx, hpx, k) else { return };
    unsafe { paint_on(&dc, mo.fade) };
    ui::gpu_end(&mut st.g.s);
    ui::gpu_scale(&st.g.s, mo.scale, wpx as f32 / 2.0, 0.0);
    if st.g.glass {
        let tint = colors().tint;
        if liquid::on() && backdrop::real() {
            backdrop::set_pieces(st.g.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: raio() * k, ..Default::default() }], tint, 16.0);
        } else {
            backdrop::set(st.g.back, wpx as f32, hpx as f32, raio() * k, tint);
        }
        backdrop::fade(st.g.back, mo.fade, mo.scale, wpx as f32 / 2.0, 0.0);
    }
}

fn replace_window() {
    let st = s();
    if !st.open {
        return;
    }
    let k = sc();
    let (w_, h) = ((st.mw * k).round() as i32, (panel_h() * k).round() as i32);
    if (w_, h) == st.last_size {
        return;
    }
    st.last_size = (w_, h);
    let mut wr = RECT::default();
    unsafe {
        let _ = GetWindowRect(st.g.wnd, &mut wr);
    }
    let mut y = wr.top;
    if menubar::embaixo() {
        y = wr.bottom - h;
    }
    unsafe {
        let _ = SetWindowPos(st.g.back, HWND_TOPMOST, wr.left, y, w_, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = SetWindowPos(st.g.wnd, HWND_TOPMOST, wr.left, y, w_, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

fn fechar() {
    let st = s();
    if !st.open {
        return;
    }
    st.open = false;
    st.closed_at = unsafe { GetTickCount() };
    st.hover = None;
    st.pw_target = None;
    st.pw_field.set_text("", false);
    st.err_msg = None;
    ui::frame_clock(st.g.wnd, WM_WIFI_FRAME, false);
    unsafe {
        let _ = KillTimer(st.g.wnd, T_POLL);
        let _ = KillTimer(st.g.wnd, T_CARET);
        let _ = ShowWindow(st.g.wnd, SW_HIDE);
        let _ = ShowWindow(st.g.back, SW_HIDE);
    }
    // apaga a imagem velha enquanto a janela está escondida: ela guardava o painel inteiro e o vidro com opacidade
    // total, e o DWM podia mostrá-los por um quadro na próxima abertura (o painel "abre, fecha e abre de novo")
    ui::gpu_limpa(&mut st.g.s);
    backdrop::fade(st.g.back, 0.0, 1.0, 0.0, 0.0);
    menubar::wifi_changed();
}

fn hit_at(x: f32, y: f32) -> Option<HitId> {
    let st = s();
    let in_list = in_rect(&st.list_clip, x, y);
    st.hits.iter().rev().find(|(id, r)| {
        let is_list_item = matches!(id, HitId::Net(_) | HitId::Disconnect | HitId::WinFlyout | HitId::LocationSet | HitId::OutrasAbre | HitId::Outro);
        (!is_list_item || in_list) && in_rect(r, x, y)
    }).map(|h| h.0)
}

fn open_wifi_settings() {
    let exe = format!("{}\\{}", shell::dir(), comum::nomes::EXE_SETTINGS);
    if std::path::Path::new(&exe).exists() {
        shell::open_settings("wifi");
    } else {
        shell::abrir_simples("ms-settings:network-wifi", "");
    }
}

pub(crate) fn join_from_control_center(anchor: RECT, net: WifiNet) {
    if !is_open() {
        open_panel(anchor);
    }
    if is_open() {
        select_network(net);
    }
}

fn select_network(net: WifiNet) {
    if s().connecting_ssid.is_some() {
        return;
    }
    match net.join() {
        Join::Direct => start_connect(net, String::new()),
        Join::Password => enter_password_mode(net),
        Join::NeedsProfile => {
            s().err_msg = Some(tr("Esta rede exige um perfil de Wi-Fi."));
            replace_window();
            paint();
        }
    }
}

fn enter_password_mode(net: WifiNet) {
    let st = s();
    st.pw_target = Some(net);
    st.pw_field.set_text("", false);
    st.pw_show = false;
    st.err_msg = None;
    st.hover = None;
    st.caret_at = unsafe { GetTickCount() };
    unsafe {
        SetTimer(st.g.wnd, T_CARET, 530, None);
    }
    replace_window();
    paint();
}

fn leave_password_mode() {
    let st = s();
    st.pw_target = None;
    st.pw_field.set_text("", false);
    st.err_msg = None;
    st.hover = None;
    unsafe {
        let _ = KillTimer(st.g.wnd, T_CARET);
    }
    replace_window();
    paint();
}

fn submit_password() {
    let st = s();
    let Some(net) = st.pw_target.clone() else { return };
    let pw = st.pw_field.string();
    if pw.is_empty() || st.connecting_ssid.is_some() {
        return;
    }
    start_connect(net, pw);
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    let k = ui::scale(h);
    let (px, py) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            LRESULT(0)
        }
        WM_WIFI_FRAME => {
            ui::frame_ack(h, WM_WIFI_FRAME);
            let now = anim::now();
            let dt = (now - st.last_frame).clamp(1.0, 50.0) as f32;
            st.last_frame = now;
            let k_ease = 1.0 - (-dt / 65.0).exp();

            let sw_target = if st.scan.radio_on { 1.0 } else { 0.0 };
            if (sw_target - st.sw_pos).abs() < 0.005 {
                st.sw_pos = sw_target;
            } else {
                st.sw_pos += (sw_target - st.sw_pos) * k_ease;
            }

            if (st.scroll_target - st.scroll_y).abs() < 0.3 {
                st.scroll_y = st.scroll_target;
            } else {
                st.scroll_y += (st.scroll_target - st.scroll_y) * k_ease;
            }

            paint();
            let anim_busy = !anim::panel_in(now - st.open_at).done
                || (sw_target - st.sw_pos).abs() > 0.005
                || (st.scroll_target - st.scroll_y).abs() > 0.3
                || st.connecting_ssid.is_some();
            if !anim_busy {
                ui::frame_clock(h, WM_WIFI_FRAME, false);
            }
            LRESULT(0)
        }
        WM_WIFI_DATA => {
            let mut changed = false;
            if let Some(mut r) = SCAN_RES.lock().unwrap().take() {
                if st.scanning {
                    st.scanning = false;
                    changed = true;
                }
                // se o driver devolveu lista vazia (ou só a rede atual) durante uma varredura ativa,
                // preserva as outras redes por até 3 leituras para a lista não sumir e reaparecer
                let prev_others = st.scan.nets.iter().any(|n| !n.connected);
                let new_others = r.nets.iter().any(|n| !n.connected);
                if r.radio_on && !r.access_denied && prev_others && !new_others && st.empty_polls < 3 {
                    st.empty_polls += 1;
                    let cur_ssid = r.current_ssid.clone();
                    r.nets = st.scan.nets.clone();
                    for n in &mut r.nets {
                        n.connected = !cur_ssid.is_empty() && n.ssid == cur_ssid;
                    }
                } else {
                    st.empty_polls = 0;
                }
                if r != st.scan {
                    let prev_radio = st.scan.radio_on;
                    st.scan = r;
                    changed = true;
                    if prev_radio != st.scan.radio_on {
                        st.last_frame = anim::now();
                        ui::frame_clock(h, WM_WIFI_FRAME, true);
                    }
                }
            }
            if w_.0 == 1 {
                changed = true;
                let result = CONN_RES.lock().unwrap().take();
                if let Some((ssid, ok)) = result.filter(|(ssid, _)| st.connecting_ssid.as_ref() == Some(ssid)) {
                    st.connecting_ssid = None;
                    if ok {
                        if st.pw_target.as_ref().is_some_and(|n| n.ssid == ssid) {
                            leave_password_mode();
                        }
                    } else if st.pw_target.as_ref().is_some_and(|n| n.ssid == ssid) {
                        st.err_msg = Some(tr("Não foi possível conectar. Verifique a senha."));
                    } else {
                        st.err_msg = Some(tr("Não foi possível conectar."));
                    }
                }
                menubar::wifi_changed();
            }
            if changed {
                replace_window();
                paint();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if crate::win_painel::timer(h, w_.0) {
                return LRESULT(0);
            }
            if w_.0 == T_POLL && st.open && st.pw_target.is_none() && st.connecting_ssid.is_none() {
                start_scan(false);
            } else if w_.0 == T_CARET && st.open && st.pw_target.is_some() {
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if st.pw_target.is_none() && st.max_scroll > 0.0 {
                let d = ((w_.0 >> 16) as u16 as i16) as f32;
                st.scroll_target = (st.scroll_target - d / 120.0 * ROW_H * 1.5).clamp(0.0, st.max_scroll);
                st.last_frame = anim::now();
                ui::frame_clock(h, WM_WIFI_FRAME, true);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            match hit_at(px, py) {
                Some(HitId::PwField) => {
                    let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                    st.pw_field.click(ui::dw(), &tfs()[2], Ponto { x: px, y: py }, shift);
                    st.caret_at = GetTickCount();
                    paint();
                }
                Some(HitId::Toggle) => {
                    toggle_radio(!st.scan.radio_on);
                    st.last_frame = anim::now();
                    ui::frame_clock(h, WM_WIFI_FRAME, true);
                    replace_window();
                    paint();
                }
                Some(HitId::Refresh) => {
                    st.err_msg = None;
                    replace_window();
                    st.scanning = true;
                    start_scan(true);
                    paint();
                }
                Some(HitId::Disconnect) => {
                    start_disconnect();
                    paint();
                }
                Some(HitId::Net(i)) => {
                    if let Some(net) = st.scan.nets.get(i).cloned() {
                        select_network(net);
                    }
                }
                Some(HitId::Portal) => {
                    fechar();
                    shell::abrir_simples("http://www.msftconnecttest.com/redirect", "");
                }
                Some(HitId::WinFlyout) => {
                    fechar();
                    folha_localizacao();
                }
                Some(HitId::OutrasAbre) => {
                    st.outras_fechadas = !st.outras_fechadas;
                    replace_window();
                    paint();
                }
                Some(HitId::Outro) => {
                    fechar();
                    folha_outra_rede();
                }
                Some(HitId::LocationSet) => {
                    fechar();
                    shell::abrir_simples("ms-settings:privacy-location", "");
                }
                Some(HitId::Settings) => {
                    fechar();
                    open_wifi_settings();
                }
                Some(HitId::PwEye) => {
                    st.pw_show = !st.pw_show;
                    st.caret_at = GetTickCount();
                    paint();
                }
                Some(HitId::PwCancel) => leave_password_mode(),
                Some(HitId::PwJoin) => submit_password(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => LRESULT(0),
        WM_MOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            let hv = hit_at(px, py).filter(|id| !matches!(id, HitId::PwField));
            if hv != st.hover {
                st.hover = hv;
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if st.hover.is_some() {
                st.hover = None;
                paint();
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if st.pw_target.is_some() {
                let c = w_.0 as u16;
                if c >= 32 && c != 127 {
                    st.pw_field.on_char(c);
                    st.err_msg = None;
                    st.caret_at = GetTickCount();
                    paint();
                }
            }
            LRESULT(0)
        }
        WM_SYSKEYDOWN if crate::win_painel::tecla(h, w_.0 as u16, fechar) => LRESULT(0),
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w_.0 as u16);
            if crate::win_painel::tecla(h, vk.0, fechar) {
                return LRESULT(0);
            }
            if st.pw_target.is_some() {
                if vk == VK_ESCAPE {
                    leave_password_mode();
                } else if vk == VK_RETURN {
                    submit_password();
                } else {
                    let shift = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                    let ctrl = (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
                    if st.pw_field.on_key(vk.0, shift, ctrl) {
                        st.err_msg = None;
                        st.caret_at = GetTickCount();
                        paint();
                    }
                }
            } else if vk == VK_ESCAPE {
                fechar();
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if loword(w_.0) == WA_INACTIVE && !crate::win_painel::segurando() {
                fechar();
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}

unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}

// ================= API
pub fn create(hi: HINSTANCE) -> bool {
    let st = s();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellWifiPainel"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellWifiFundo"), ..Default::default() });
        st.g.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellWifiPainel"), w!("Wi-Fi"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.g.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellWifiFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.g.wnd.0.is_null() || st.g.back.0.is_null() {
            return false;
        }
        st.g.glass = backdrop::attach(st.g.back);
        let mut corner: u32 = 1;
        if !st.g.glass {
            let _ = DestroyWindow(st.g.back);
            st.g.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, w!("ShellWifiFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            corner = 2;
            ui::acrylic(st.g.back, if ui::dark() { 0x6020_1E1E } else { 0x70F4_F4F4 });
        }
        let c1: u32 = 1;
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.g.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.g.wnd, DWMWINDOWATTRIBUTE(33), &c1 as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.g.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(st.g.wnd, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
    }
    st.g.s.hwnd = st.g.wnd;
    apps::ours().push(st.g.wnd);
    apps::ours().push(st.g.back);
    true
}

pub fn is_open() -> bool {
    s().open
}

pub fn toggle(item: RECT) {
    let st = s();
    if st.open {
        fechar();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(st.closed_at) < 120 {
        return;
    }
    open_panel(item);
}

fn open_panel(item: RECT) {
    let st = s();
    if st.g.wnd.0.is_null() {
        open_wifi_settings();
        return;
    }
    st.mw = if liquid::on() { 308.0 } else { SQ_W };
    st.open = true;
    st.open_at = anim::now();
    st.last_frame = st.open_at;
    st.hover = None;
    st.scroll_y = 0.0;
    st.scroll_target = 0.0;
    st.pw_target = None;
    st.pw_field.set_text("", false);
    st.err_msg = None;
    st.connecting_ssid = None;
    st.scanning = true;
    st.empty_polls = 0;
    // estado inicial imediato para abrir sem piscar
    let radio = central::wifi_radio_state();
    if radio >= 0 {
        st.scan.radio_on = radio == 1;
    } else if !st.scan.has_adapter {
        st.scan.radio_on = true;
        st.scan.has_adapter = true;
    }
    st.sw_pos = if st.scan.radio_on { 1.0 } else { 0.0 };

    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    let k = ui::scale_mon(unsafe { MonitorFromPoint(POINT { x: item.left, y: item.bottom }, MONITOR_DEFAULTTONEAREST) });
    let (w_, h) = ((st.mw * k).round() as i32, (panel_h() * k).round() as i32);
    st.last_size = (w_, h);
    let x = item.left.min(mi.rcMonitor.right - w_ - (5.0 * k) as i32).max(mi.rcMonitor.left + (5.0 * k) as i32);
    let mut y = item.bottom + ((if liquid::on() { 3.0 } else { 1.0 }) * k).round() as i32;
    if menubar::embaixo() {
        y = mi.rcMonitor.top.max(item.top - h - (6.0 * k).round() as i32);
    }
    // o primeiro quadro (o começo da animação) é desenhado ANTES de a janela aparecer. A janela escondida guarda a
    // imagem da última vez que esteve aberta; mostrada antes de desenhar, essa imagem velha (o painel inteiro) aparece
    // por um instante e só depois a animação começa do pequeno: parece que o painel abre, fecha e abre de novo.
    // É o mesmo erro que já foi corrigido no menu Som e no painel de IA; todo painel novo da barra deve seguir esta ordem:
    // posicionar sem mostrar -> desenhar -> mostrar.
    unsafe {
        let _ = SetWindowPos(st.g.back, HWND_TOPMOST, x, y, w_, h, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.g.wnd, HWND_TOPMOST, x, y, w_, h, SWP_NOACTIVATE);
    }
    paint();
    unsafe {
        let _ = SetWindowPos(st.g.back, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        let _ = SetWindowPos(st.g.wnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(st.g.wnd);
        let _ = SetFocus(st.g.wnd);
        SetTimer(st.g.wnd, T_POLL, 2500, None);
    }
    ui::frame_clock(st.g.wnd, WM_WIFI_FRAME, true);
    menubar::sound_changed(false);
    start_scan(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(auth: DOT11_AUTH_ALGORITHM) -> WifiNet {
        WifiNet {
            ssid: "Test".into(), adapter: GUID::default(), signal: 70,
            secure: auth != DOT11_AUTH_ALGO_80211_OPEN, known: false,
            connected: false, auth: auth.0, profile: String::new(),
        }
    }

    #[test]
    fn portal_login_is_optional_and_only_after_association() {
        for auth in [DOT11_AUTH_ALGO_80211_OPEN, DOT11_AUTH_ALGO_OWE] {
            let mut scan = WifiScan { nets: vec![network(auth)], ..Default::default() };
            assert_eq!(scan.nets[0].join(), Join::Direct);
            assert!(!show_portal(&scan));
            scan.nets[0].connected = true;
            assert!(show_portal(&scan));
        }
    }

    #[test]
    fn personal_password_stays_in_panel_and_saved_profiles_take_priority() {
        for auth in [DOT11_AUTH_ALGO_WPA_PSK, DOT11_AUTH_ALGO_RSNA_PSK, DOT11_AUTH_ALGO_WPA3_SAE, DOT11_AUTH_ALGO_RSNA] {
            let mut net = network(auth);
            assert_eq!(net.join(), if auth == DOT11_AUTH_ALGO_RSNA { Join::NeedsProfile } else { Join::Password });
            net.known = true;
            net.profile = "Saved".into();
            assert_eq!(net.join(), Join::Direct);
        }
    }
}
