//! "Dispositivos Próximos" do Bluetooth, como nos Ajustes do Mac, no lugar do assistente "Adicionar um dispositivo"
//! do Windows (DevicePairingWizard.exe): enquanto a página está aberta, um DeviceWatcher (Windows.Devices.Enumeration)
//! procura aparelhos ainda não emparelhados (Bluetooth clássico e LE); cada um ganha "Conectar", que emparelha pelo
//! DeviceInformationCustomPairing. A confirmação do código (ConfirmPinMatch) e o código para digitar no teclado
//! (DisplayPin) aparecem numa caixa de mensagem, que o Shell mostra como o alerta do Mac.
#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use comum::windows::core::HSTRING;
use comum::windows::Devices::Bluetooth::{BluetoothDevice, BluetoothLEDevice};
use comum::windows::Devices::Enumeration::*;
use comum::windows::Foundation::TypedEventHandler;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

#[derive(Clone)]
pub struct Achado {
    pub id: String,
    pub nome: String,
}
static ACHADOS: Mutex<Vec<Achado>> = Mutex::new(Vec::new());
static BUSCANDO: AtomicBool = AtomicBool::new(false);
static ULTIMA: Mutex<Option<Instant>> = Mutex::new(None);
/// o id do aparelho emparelhando agora (vazio: nenhum) e o último erro
static PAREANDO: Mutex<String> = Mutex::new(String::new());
static ERRO: Mutex<String> = Mutex::new(String::new());

pub fn buscando() -> bool {
    BUSCANDO.load(Ordering::SeqCst)
}
pub fn pareando() -> String {
    PAREANDO.lock().unwrap().clone()
}
pub fn erro() -> String {
    ERRO.lock().unwrap().clone()
}
pub fn achados() -> Vec<Achado> {
    ACHADOS.lock().unwrap().clone()
}
/// começa a procurar (por 20 s), se não estiver procurando e a última busca já tiver uns segundos
pub fn buscar() {
    if crate::modo_foto() || BUSCANDO.load(Ordering::SeqCst) {
        return;
    }
    if ULTIMA.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(25)) {
        return;
    }
    BUSCANDO.store(true, Ordering::SeqCst);
    *ULTIMA.lock().unwrap() = Some(Instant::now());
    std::thread::spawn(|| {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let mut watchers = Vec::new();
        for sel in [BluetoothDevice::GetDeviceSelectorFromPairingState(false), BluetoothLEDevice::GetDeviceSelectorFromPairingState(false)].into_iter().flatten() {
            let Ok(w) = DeviceInformation::CreateWatcherAqsFilter(&sel) else { continue };
            let _ = w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(|_, d| {
                if let Some(d) = d.as_ref() {
                    let nome = d.Name().map(|n| n.to_string()).unwrap_or_default();
                    let id = d.Id().map(|n| n.to_string()).unwrap_or_default();
                    // aparelhos LE sem nome (sensores, etiquetas) não entram, como no Mac
                    if !nome.trim().is_empty() && !id.is_empty() {
                        let mut v = ACHADOS.lock().unwrap();
                        if !v.iter().any(|a| a.id == id || a.nome == nome) {
                            v.push(Achado { id, nome });
                            crate::rebuild();
                        }
                    }
                }
                Ok(())
            }));
            let _ = w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(|_, u| {
                if let Some(u) = u.as_ref() {
                    let id = u.Id().map(|n| n.to_string()).unwrap_or_default();
                    ACHADOS.lock().unwrap().retain(|a| a.id != id);
                    crate::rebuild();
                }
                Ok(())
            }));
            if w.Start().is_ok() {
                watchers.push(w);
            }
        }
        std::thread::sleep(Duration::from_secs(20));
        for w in &watchers {
            let _ = w.Stop();
        }
        BUSCANDO.store(false, Ordering::SeqCst);
        crate::rebuild();
    });
}
fn caixa(texto: &str, titulo: &str, estilo: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let (t, c) = (wz(texto), wz(titulo));
    unsafe { MessageBoxW(None, pc(&t), pc(&c), estilo | MB_SETFOREGROUND | MB_TOPMOST) }
}
/// emparelha (numa thread); a página mostra "Conectando…" enquanto isso
pub fn parear(id: String, nome: String) {
    {
        let mut p = PAREANDO.lock().unwrap();
        if !p.is_empty() {
            return;
        }
        *p = id.clone();
    }
    ERRO.lock().unwrap().clear();
    crate::rebuild();
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let r = (|| -> comum::windows::core::Result<DevicePairingResultStatus> {
            let d = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id.as_str()))?.get()?;
            let custom = d.Pairing()?.Custom()?;
            let nome2 = nome.clone();
            custom.PairingRequested(&TypedEventHandler::<DeviceInformationCustomPairing, DevicePairingRequestedEventArgs>::new(move |_, a| {
                let Some(a) = a.as_ref() else { return Ok(()) };
                let tipo = a.PairingKind()?;
                let pin = a.Pin().map(|p| p.to_string()).unwrap_or_default();
                if tipo == DevicePairingKinds::ConfirmOnly {
                    a.Accept()?;
                } else if tipo == DevicePairingKinds::ConfirmPinMatch {
                    let d = a.GetDeferral()?;
                    let t = tr("Confirme que o código {pin} aparece em “{nome}”.").replace("{pin}", &pin).replace("{nome}", &nome2);
                    if caixa(&t, &tr("Emparelhar com o Bluetooth"), MB_YESNO | MB_ICONQUESTION) == IDYES {
                        a.Accept()?;
                    }
                    d.Complete()?;
                } else if tipo == DevicePairingKinds::DisplayPin {
                    a.Accept()?;
                    let t = tr("Digite {pin} em “{nome}” e aperte Return ou Enter.").replace("{pin}", &pin).replace("{nome}", &nome2);
                    std::thread::spawn(move || {
                        caixa(&t, &tr("Emparelhar com o Bluetooth"), MB_OK | MB_ICONINFORMATION);
                    });
                }
                Ok(())
            }))?;
            let kinds = DevicePairingKinds::ConfirmOnly | DevicePairingKinds::ConfirmPinMatch | DevicePairingKinds::DisplayPin;
            custom.PairAsync(kinds)?.get()?.Status()
        })();
        let ok = matches!(r, Ok(DevicePairingResultStatus::Paired) | Ok(DevicePairingResultStatus::AlreadyPaired));
        if ok {
            ACHADOS.lock().unwrap().retain(|a| a.id != id);
        } else {
            *ERRO.lock().unwrap() = match r {
                Ok(DevicePairingResultStatus::AuthenticationTimeout) | Ok(DevicePairingResultStatus::ConnectionRejected) | Ok(DevicePairingResultStatus::PairingCanceled) => tr("O emparelhamento foi cancelado ou o tempo acabou."),
                Ok(DevicePairingResultStatus::RequiredHandlerNotRegistered) => tr("Este aparelho pede um código digitado; use “Mais opções” para emparelhá-lo."),
                _ => tr("Não foi possível conectar. Coloque o aparelho no modo de emparelhamento e tente de novo."),
            };
        }
        PAREANDO.lock().unwrap().clear();
        crate::rebuild();
    });
}
