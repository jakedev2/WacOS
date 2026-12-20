//! Porte de src\comum\nomes.h e abrircom.h: os nomes dos executáveis e "abrir no app do Mac" (áudio -> Música,
//! vídeo -> QuickTime).

pub const EXE_SHELL: &str = "WacOSShell.exe";
pub const EXE_FINDER: &str = "WacOSFinder.exe";
pub const EXE_SETTINGS: &str = "WacOSSettings.exe";
pub const EXE_MONITOR: &str = "WacOSActivityMonitor.exe";
pub const EXE_TERMINAL: &str = "WacOSTerminal.exe";
pub const EXE_CALCULATOR: &str = "WacOSCalculator.exe";
pub const EXE_NOTES: &str = "WacOSNotes.exe";
pub const EXE_SCREENSHOT: &str = "WacOSScreenshot.exe";
pub const EXE_ARCHIVE: &str = "WacOSArchiveUtility.exe";
pub const EXE_PREVIEW: &str = "WacOSPreview.exe";
pub const EXE_REMINDERS: &str = "WacOSReminders.exe";
pub const EXE_CALENDAR: &str = "WacOSCalendar.exe";
pub const EXE_TEXTEDIT: &str = "WacOSTextEdit.exe";
pub const EXE_CLOCK: &str = "WacOSClock.exe";
pub const EXE_WEATHER: &str = "WacOSWeather.exe";
pub const EXE_MAPS: &str = "WacOSMaps.exe";
pub const EXE_APPSTORE: &str = "WacOSAppStore.exe";
pub const EXE_SAFARI: &str = "WacOSSafari.exe";
pub const EXE_CONTACTS: &str = "WacOSContacts.exe";
pub const EXE_PHOTOS: &str = "WacOSPhotos.exe";
pub const EXE_PHOTOBOOTH: &str = "WacOSPhotoBooth.exe";
pub const EXE_TIMEMACHINE: &str = "WacOSTimeMachine.exe";
pub const EXE_MUSIC: &str = "WacOSMusic.exe";
pub const EXE_QUICKTIME: &str = "WacOSQuickTime.exe";
pub const EXE_FORCEQUIT: &str = "WacOSForceQuit.exe";
pub const EXE_STICKIES: &str = "WacOSStickies.exe";
pub const EXE_FONTBOOK: &str = "WacOSFontBook.exe";
pub const EXE_DICTIONARY: &str = "WacOSDictionary.exe";
pub const EXE_VOICEMEMOS: &str = "WacOSVoiceMemos.exe";
pub const EXE_PASSWORDS: &str = "WacOSPasswords.exe";
pub const EXE_COLORMETER: &str = "WacOSDigitalColorMeter.exe";
pub const EXE_TITLEBARS: &str = "WacOSTitleBars.exe";
pub const DLL_WINDOW: &str = "WacOSWindow.dll";
pub const DLL_WINDOW32: &str = "WacOSWindow32.dll";
pub const DLL_GANCHO: &str = "WacOSGancho.dll";
pub const DLL_GANCHO32: &str = "WacOSGancho32.dll";

pub const PULAR_CONFIRMACAO_ATALHOS: &str = "pular_confirmacao_atalhos";

/// Mesa e Finder passam a extensão em minúsculas e o destino apenas para atalhos.
/// A preferência é lida ao abrir, inclusive nas janelas do Finder já abertas.
pub fn confirmar_programa(ext: &str, alvo: &str) -> bool {
    let pular = !alvo.is_empty() && crate::ajustes::setting(PULAR_CONFIRMACAO_ATALHOS, "0") == "1";
    requer_confirmacao(ext, alvo, pular)
}

fn requer_confirmacao(ext: &str, alvo: &str, pular: bool) -> bool {
    match ext.trim_start_matches('.') {
        "exe" => !(pular && std::path::Path::new(alvo).is_absolute() && !alvo.starts_with(r"\\")),
        "msi" | "bat" | "cmd" | "com" | "ps1" => true,
        _ => false,
    }
}

#[test]
fn pular_so_afeta_atalhos_para_exe() {
    let app = r"C:\Apps\Player.exe";
    for ext in ["exe", ".exe"] {
        assert!(requer_confirmacao(ext, app, false));
        assert!(!requer_confirmacao(ext, app, true));
        assert!(requer_confirmacao(ext, "", true));
        assert!(requer_confirmacao(ext, r"\\servidor\pasta\app.exe", true));
        assert!(requer_confirmacao(ext, "app.exe", true));
    }
    for ext in ["msi", "bat", "cmd", "com", "ps1"] {
        assert!(requer_confirmacao(ext, "", true));
        assert!(requer_confirmacao(ext, &format!(r"C:\Apps\teste.{ext}"), true));
    }
    assert!(!requer_confirmacao("txt", "", false));
    assert!(!requer_confirmacao(".lnk", "", true));
}

/// O app do Mac para o arquivo (caminho completo do .exe ao lado deste), ou None
pub fn app_mac_para(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    let x = p.extension()?.to_string_lossy().to_lowercase();
    let exe = match x.as_str() {
        "mp3" | "m4a" | "flac" | "wav" | "aac" | "ogg" | "wma" | "aif" | "aiff" | "opus" => EXE_MUSIC,
        "mp4" | "mov" | "m4v" | "mkv" | "avi" | "wmv" | "webm" | "mpg" | "mpeg" | "3gp" => EXE_QUICKTIME,
        _ => return None,
    };
    let full = crate::exe_dir().join(exe);
    full.exists().then(|| full.to_string_lossy().into_owned())
}

/// true = abriu no nosso app. midia_padrao=0 (Ajustes > Geral > Apps Padrão, GitHub #14): áudio e vídeo ficam com o app
/// padrão do Windows (false)
pub fn abrir_no_app_mac(path: &str) -> bool {
    if crate::ajustes::setting("midia_padrao", "1") == "0" {
        return false;
    }
    abrir_no_app_mac_sempre(path)
}
/// o mesmo, sem olhar o midia_padrao: a Pré-Visualização aberta com um vídeo/música não sabe mostrá-lo (entrega sempre)
pub fn abrir_no_app_mac_sempre(path: &str) -> bool {
    match app_mac_para(path) {
        Some(app) => crate::shell_open(&app, Some(&format!("\"{path}\""))),
        None => false,
    }
}
