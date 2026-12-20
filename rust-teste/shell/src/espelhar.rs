//! Espelhamento de Tela da Central de Controle (macOS Sonoma/Tahoe), no lugar do "Transmitir" do Windows (Win+K).
//!
//! A Central abre o módulo "Espelhamento de Tela" (central.rs, Det::Espelhar) e este arquivo cuida dos dados:
//! - **Telas sem fio por perto**: um DeviceWatcher no seletor documentado `ProjectionManager.GetDeviceSelector()`
//!   (Windows.UI.ViewManagement), só os Association Endpoints (o seletor também traz as telas com fio, que ficam de
//!   fora): são os receptores Miracast que o Win+K lista ("Smart TV Pro"). `System.Devices.Aep.IsConnected` diz qual
//!   está conectado; a topologia (QueryDisplayConfig, saída DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST) confirma.
//! - **Este PC faz Miracast?** O Windows só transmite com o Wi-Fi Direct (o adaptador virtual do Wi-Fi Direct é a
//!   interface `WiFiDirectDevice.GetDeviceSelector()`). Sem nenhuma, o Win+K mostra "Your device doesn't support
//!   Miracast" (o caso do PC do usuário, conferido com um binário de teste só de leitura em 18/12/2026: a TV aparece
//!   como AEP com o serviço "Miracast", mas há 0 interfaces de Wi-Fi Direct). Um segundo DeviceWatcher conta essas
//!   interfaces, então ligar o Wi-Fi com o painel aberto atualiza o estado.
//! - **Conectar**: não existe API pública para mandar a área de trabalho inteira para um receptor Miracast
//!   (`ProjectionManager.StartProjectingAsync` só projeta uma view de app UWP; `CastingDevice` só manda mídia;
//!   `DevicePicker` é interface do Windows). Então, só quando o usuário escolhe uma tela (e o PC faz Miracast), abre o
//!   "Transmitir" do Windows pela URI documentada `ms-settings-connectabledevices:devicediscovery` (antes era o Win+K
//!   por SendInput). A lista nunca abre nada do Windows.
//! - **Organização das telas**: os quatro modos do Win+P pelo SetDisplayConfig, do projetar.rs.
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Devices::Enumeration::*;
use comum::windows::Devices::WiFiDirect::WiFiDirectDevice;
use comum::windows::Foundation::{IPropertyValue, TypedEventHandler};
use comum::windows::Win32::Devices::Display::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::UI::ViewManagement::ProjectionManager;
use comum::*;

use crate::{log, projetar, shell};

/// a URI documentada que abre o "Transmitir" (Conectar) do Windows: o único jeito público de espelhar a área de
/// trabalho num receptor Miracast
const URI_TRANSMITIR: &str = "ms-settings-connectabledevices:devicediscovery";
const PROP_CONECTADO: &str = "System.Devices.Aep.IsConnected";
/// quanto tempo o "conectando" espera o Windows conectar antes de desistir (ms)
const PRAZO_CONECTAR: u64 = 40_000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tela {
    pub id: String,
    pub nome: String,
    pub conectada: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Estado {
    /// ainda contando os adaptadores de Wi-Fi Direct
    Procurando,
    Pronto,
    /// sem Wi-Fi Direct: "Este PC não é compatível com o Miracast" (conecte um cabo)
    SemMiracast,
    WifiDesligado,
}
/// o que a Central desenha
#[derive(Clone, Debug)]
pub struct Vista {
    pub estado: Estado,
    pub telas: Vec<Tela>,
    /// a tela que está conectando (o cata-vento)
    pub conectando: Option<String>,
    /// a primeira leitura da lista terminou (antes dela, "Procurando…")
    pub enumerou: bool,
    /// o modo do Win+P de agora (0 só esta tela, 1 espelhar, 2 estender, 3 só a segunda)
    pub modo: Option<usize>,
    /// há duas telas (os modos de duas telas ficam acesos)
    pub dois: bool,
}
#[derive(Default)]
struct Dados {
    telas: Vec<Tela>,
    enumerou: bool,
    /// interfaces de Wi-Fi Direct (None: ainda contando)
    wfd: Option<usize>,
    wfd_ids: Vec<String>,
    conectando: Option<(String, u64)>,
    /// a última escolhida: com uma saída Miracast ativa e sem o IsConnected, é ela que está conectada
    ultima: Option<String>,
    miracast_ativo: bool,
    modo: Option<usize>,
    dois: bool,
    exemplo: Option<(Estado, bool)>,
}
static DADOS: Mutex<Option<Dados>> = Mutex::new(None);
fn com<R>(f: impl FnOnce(&mut Dados) -> R) -> R {
    f(DADOS.lock().unwrap().get_or_insert_with(Dados::default))
}
static OBSERVADORES: Mutex<Vec<DeviceWatcher>> = Mutex::new(Vec::new());
static GERACAO: AtomicU64 = AtomicU64::new(0);
static AVISO: AtomicIsize = AtomicIsize::new(0);
static AVISO_MSG: AtomicU64 = AtomicU64::new(0);
static LIGADO: AtomicBool = AtomicBool::new(false);
const AVISO_WPARAM: usize = 4;

fn agora() -> u64 {
    unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount64() }
}
fn avisar() {
    let h = AVISO.load(Ordering::Relaxed);
    if h != 0 {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut _), AVISO_MSG.load(Ordering::Relaxed) as u32, WPARAM(AVISO_WPARAM), LPARAM(0));
        }
    }
}
/// o wparam do WM_CC_UPDATE que este arquivo manda
pub const fn aviso_wparam() -> usize {
    AVISO_WPARAM
}
fn bool_de(v: Option<IInspectable>) -> Option<bool> {
    v?.cast::<IPropertyValue>().ok()?.GetBoolean().ok()
}

/// a topologia de agora: o modo do Win+P, se há duas telas e se uma saída Miracast está ligada
pub fn reler_telas() {
    let modo = projetar::atual();
    let dois = projetar::monitores() > 1 || modo.is_some_and(|a| a != 0);
    let ativo = miracast_ativo();
    com(|d| {
        if d.exemplo.is_some() {
            return;
        }
        d.modo = modo;
        d.dois = dois;
        d.miracast_ativo = ativo;
    });
}
fn miracast_ativo() -> bool {
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return false;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() {
            return false;
        }
        paths[..np as usize].iter().any(|p| p.targetInfo.outputTechnology == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST)
    }
}

/// começa a procurar (o módulo abriu): `aviso` recebe `msg` com wparam 4 a cada mudança
pub fn iniciar(aviso: HWND, msg: u32) {
    AVISO.store(aviso.0 as isize, Ordering::Relaxed);
    AVISO_MSG.store(msg as u64, Ordering::Relaxed);
    if shell::foto() || com(|d| d.exemplo.is_some()) {
        return;
    }
    parar_observadores();
    LIGADO.store(true, Ordering::Relaxed);
    let g = GERACAO.fetch_add(1, Ordering::Relaxed) + 1;
    com(|d| {
        d.telas.clear();
        d.enumerou = false;
        d.wfd = None;
        d.wfd_ids.clear();
        if d.conectando.as_ref().is_some_and(|(_, t)| agora().saturating_sub(*t) > PRAZO_CONECTAR) {
            d.conectando = None;
        }
    });
    std::thread::spawn(move || {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        reler_telas();
        let mut novos = Vec::new();
        match observar_wfd(g) {
            Ok(w) => novos.push(w),
            Err(e) => {
                log!("espelhar: Wi-Fi Direct não lido ({e:?}); sem Miracast");
                com(|d| d.wfd = Some(0));
            }
        }
        match observar_telas(g) {
            Ok(w) => novos.push(w),
            Err(e) => {
                log!("espelhar: o DeviceWatcher das telas sem fio falhou ({e:?})");
                com(|d| d.enumerou = true);
            }
        }
        if GERACAO.load(Ordering::Relaxed) == g {
            OBSERVADORES.lock().unwrap().extend(novos);
        } else {
            for w in novos {
                let _ = w.Stop();
            }
        }
        avisar();
    });
}
/// o módulo fechou: para de procurar
pub fn parar() {
    if !LIGADO.swap(false, Ordering::Relaxed) {
        return;
    }
    GERACAO.fetch_add(1, Ordering::Relaxed);
    parar_observadores();
}
fn parar_observadores() {
    let v: Vec<DeviceWatcher> = std::mem::take(&mut *OBSERVADORES.lock().unwrap());
    if v.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for w in v {
            let _ = w.Stop();
        }
    });
}
/// as interfaces de Wi-Fi Direct: sem nenhuma, este PC não transmite por Miracast
fn observar_wfd(g: u64) -> Result<DeviceWatcher> {
    let w = DeviceInformation::CreateWatcherAqsFilter(&WiFiDirectDevice::GetDeviceSelector()?)?;
    let vale = move || GERACAO.load(Ordering::Relaxed) == g;
    w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, d| {
        if let (true, Some(d)) = (vale(), d.as_ref()) {
            let id = d.Id()?.to_string();
            com(|x| {
                if !x.wfd_ids.contains(&id) {
                    x.wfd_ids.push(id);
                }
                if x.wfd.is_some() {
                    x.wfd = Some(x.wfd_ids.len());
                }
            });
            avisar();
        }
        Ok(())
    }))?;
    w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
        if let (true, Some(u)) = (vale(), u.as_ref()) {
            let id = u.Id()?.to_string();
            com(|x| {
                x.wfd_ids.retain(|i| *i != id);
                if x.wfd.is_some() {
                    x.wfd = Some(x.wfd_ids.len());
                }
            });
            avisar();
        }
        Ok(())
    }))?;
    w.EnumerationCompleted(&TypedEventHandler::<DeviceWatcher, IInspectable>::new(move |_, _| {
        if vale() {
            let n = com(|x| {
                x.wfd = Some(x.wfd_ids.len());
                x.wfd_ids.len()
            });
            log!("espelhar: {n} interface(s) de Wi-Fi Direct{}", if n == 0 { " (este PC não faz Miracast)" } else { "" });
            avisar();
        }
        Ok(())
    }))?;
    w.Start()?;
    Ok(w)
}
/// os receptores Miracast por perto (o mesmo seletor que a projeção do Windows usa)
fn observar_telas(g: u64) -> Result<DeviceWatcher> {
    let props = comum::windows::Foundation::Collections::IIterable::<HSTRING>::try_from(vec![HSTRING::from(PROP_CONECTADO)])?;
    let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(&ProjectionManager::GetDeviceSelector()?, &props, DeviceInformationKind::AssociationEndpoint)?;
    let vale = move || GERACAO.load(Ordering::Relaxed) == g;
    w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, d| {
        let Some(d) = d.as_ref() else { return Ok(()) };
        // o seletor também traz as telas com fio (interfaces de monitor): só os receptores sem fio entram
        if !vale() || d.Kind()? != DeviceInformationKind::AssociationEndpoint {
            return Ok(());
        }
        let id = d.Id()?.to_string();
        let nome = d.Name()?.to_string();
        let conectada = bool_de(d.Properties()?.Lookup(&HSTRING::from(PROP_CONECTADO)).ok()).unwrap_or(false);
        com(|x| {
            x.telas.retain(|t| t.id != id);
            x.telas.push(Tela { id, nome, conectada });
            x.telas.sort_by(|a, b| b.conectada.cmp(&a.conectada).then_with(|| a.nome.to_lowercase().cmp(&b.nome.to_lowercase())));
        });
        avisar();
        Ok(())
    }))?;
    w.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
        let Some(u) = u.as_ref() else { return Ok(()) };
        if !vale() {
            return Ok(());
        }
        let id = u.Id()?.to_string();
        if let Some(c) = bool_de(u.Properties()?.Lookup(&HSTRING::from(PROP_CONECTADO)).ok()) {
            com(|x| {
                if let Some(t) = x.telas.iter_mut().find(|t| t.id == id) {
                    t.conectada = c;
                }
            });
            reler_telas();
            avisar();
        }
        Ok(())
    }))?;
    w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, u| {
        if let (true, Some(u)) = (vale(), u.as_ref()) {
            let id = u.Id()?.to_string();
            com(|x| x.telas.retain(|t| t.id != id));
            avisar();
        }
        Ok(())
    }))?;
    w.EnumerationCompleted(&TypedEventHandler::<DeviceWatcher, IInspectable>::new(move |_, _| {
        if vale() {
            let n = com(|x| {
                x.enumerou = true;
                x.telas.len()
            });
            log!("espelhar: {n} tela(s) sem fio por perto");
            avisar();
        }
        Ok(())
    }))?;
    w.Start()?;
    Ok(w)
}

/// o que desenhar; `wifi` é o rádio do Wi-Fi da Central (1 ligado, 0 desligado, -1 não existe, -2 lendo)
pub fn vista(wifi: i32) -> Vista {
    com(|d| {
        if let Some((est, enumerou)) = d.exemplo {
            return Vista { estado: est, telas: d.telas.clone(), conectando: d.conectando.as_ref().map(|c| c.0.clone()), enumerou, modo: d.modo, dois: d.dois };
        }
        if d.conectando.as_ref().is_some_and(|(_, t)| agora().saturating_sub(*t) > PRAZO_CONECTAR) {
            d.conectando = None;
        }
        let mut telas = d.telas.clone();
        // a saída Miracast ligada sem o IsConnected da tela: é a última escolhida
        if d.miracast_ativo && !telas.iter().any(|t| t.conectada) {
            if let Some(u) = &d.ultima {
                if let Some(t) = telas.iter_mut().find(|t| &t.id == u) {
                    t.conectada = true;
                }
            }
        }
        if let Some((id, _)) = &d.conectando {
            if telas.iter().any(|t| &t.id == id && t.conectada) {
                d.conectando = None;
            }
        }
        let estado = if wifi == 0 {
            Estado::WifiDesligado
        } else {
            match d.wfd {
                None => Estado::Procurando,
                Some(0) => Estado::SemMiracast,
                Some(_) => Estado::Pronto,
            }
        };
        Vista { estado, telas, conectando: d.conectando.as_ref().map(|c| c.0.clone()), enumerou: d.enumerou, modo: d.modo, dois: d.dois }
    })
}
/// algo se mexe (o cata-vento): a Central mantém o relógio de quadros andando
pub fn anima(v: &Vista) -> bool {
    if com(|d| d.exemplo.is_some()) {
        return false;
    }
    v.conectando.is_some() || (v.telas.is_empty() && !v.enumerou && v.estado != Estado::WifiDesligado)
}
/// a tela `i` da lista foi escolhida. true: abriu o "Transmitir" do Windows (a Central pode fechar)
pub fn escolher(i: usize, wifi: i32) -> bool {
    let v = vista(wifi);
    let Some(t) = v.telas.get(i).cloned() else { return false };
    if v.estado != Estado::Pronto {
        return false; // sem Miracast ou sem Wi-Fi o painel já explica; nada do Windows
    }
    if com(|d| d.exemplo.is_some()) || shell::foto() {
        return false;
    }
    com(|d| {
        d.ultima = Some(t.id.clone());
        d.conectando = if t.conectada { None } else { Some((t.id.clone(), agora())) };
    });
    // conectar (e desconectar) a área de trabalho inteira não tem API pública: o "Transmitir" do Windows, só agora
    log!("espelhar: {} \"{}\" pelo Transmitir do Windows", if t.conectada { "desconectar" } else { "conectar" }, t.nome);
    shell::abrir(Some("open"), URI_TRANSMITIR, "", "", SW_SHOWNORMAL);
    true
}
/// um dos modos (0 só esta tela, 1 espelhar, 2 estender, 3 só a segunda), numa thread (o SetDisplayConfig demora)
pub fn modo(m: usize) {
    if shell::foto() || com(|d| d.exemplo.is_some()) {
        return;
    }
    com(|d| d.modo = Some(m));
    std::thread::spawn(move || {
        projetar::aplicar(m);
        reler_telas();
        avisar();
    });
}
/// modo foto: telas de exemplo (`variante`: vazio = uma conectada e outra conectando; semmiracast, nenhum, procurando,
/// wifi)
pub fn exemplo(variante: &str) {
    let tv = |nome: &str, conectada: bool, id: &str| Tela { id: id.into(), nome: nome.into(), conectada };
    com(|d| {
        let (est, enumerou, telas, conectando) = match variante {
            "semmiracast" => (Estado::SemMiracast, true, vec![tv(&tr("TV da Sala"), false, "a")], None),
            "nenhum" => (Estado::Pronto, true, vec![], None),
            "procurando" => (Estado::Pronto, false, vec![], None),
            "wifi" => (Estado::WifiDesligado, true, vec![], None),
            _ => (Estado::Pronto, true, vec![tv(&tr("TV da Sala"), true, "a"), tv(&tr("Monitor do Escritório"), false, "b")], Some(("b".to_string(), 0))),
        };
        d.exemplo = Some((est, enumerou));
        d.telas = telas;
        d.conectando = conectando;
        d.modo = Some(if variante.is_empty() { 1 } else { 0 });
        d.dois = variante.is_empty();
    });
}
/// o símbolo de uma tela: a TV para quem tem "TV" no nome (se a SF Pro tiver o símbolo), senão o monitor
pub fn simbolo(t: &Tela) -> &'static str {
    let tv = t.nome.split(|c: char| !c.is_alphanumeric()).any(|p| p.eq_ignore_ascii_case("tv"));
    if tv && comum::sf_simbolos::tem("tv") {
        "tv"
    } else {
        "display"
    }
}
