//! Detecção e desbloqueio nativo do Windows para volumes protegidos por BitLocker.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::GetVolumeInformationW;
use windows::Win32::System::Diagnostics::Debug::{SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::util::{pc, wz};

/// `FVE_E_LOCKED_VOLUME` (0x80310000): o volume está bloqueado pelo BitLocker.
pub const FVE_E_LOCKED_VOLUME: u32 = 0x8031_0000;

/// Normaliza uma raiz de unidade (ex.: `"d:"`, `"D:\\"`, `"d:\\pasta"`) para `"D:\\"`.
pub fn drive_root(path: &str) -> Option<String> {
    let b = path.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        Some(format!("{}:\\", (b[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

/// Verifica se `path` é exatamente uma raiz de unidade (`"D:"`, `"D:\\"` ou `"D:/"`).
pub fn is_drive_root_path(path: &str) -> bool {
    let s = path.trim();
    let b = s.as_bytes();
    (b.len() == 2 || (b.len() == 3 && (b[2] == b'\\' || b[2] == b'/'))) && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Verifica se o código de erro Win32/HRESULT corresponde a um volume bloqueado pelo BitLocker.
pub fn is_locked_code(code: u32) -> bool {
    code == FVE_E_LOCKED_VOLUME
}

/// Verifica se o volume da raiz informada (ex.: `"D:\\"`) está bloqueado pelo BitLocker.
pub fn is_locked(path: &str) -> bool {
    let Some(root) = drive_root(path) else { return false };
    let rw = wz(&root);
    unsafe {
        let mut prev = THREAD_ERROR_MODE(0);
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut prev));
        let res = GetVolumeInformationW(pc(&rw), None, None, None, None, None);
        let _ = SetThreadErrorMode(prev, None);
        match res {
            Ok(()) => false,
            Err(e) => is_locked_code(e.code().0 as u32),
        }
    }
}

/// Abre o fluxo nativo de desbloqueio do BitLocker do Windows (senha, cartão inteligente ou chave de recuperação).
/// Primeiro tenta o verbo de shell `unlock-bde`; se falhar, recorre ao `bdeunlock.exe` do System32.
pub fn unlock(owner: HWND, path: &str) -> bool {
    let Some(root) = drive_root(path) else { return false };
    let rw = wz(&root);
    let r = unsafe { ShellExecuteW(owner, w!("unlock-bde"), pc(&rw), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    if r.0 as isize > 32 {
        return true;
    }
    let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    let exe = format!(r"{sys_root}\System32\bdeunlock.exe");
    let drive_arg = &root[..2]; // ex.: "D:"
    let (ew, aw) = (wz(&exe), wz(drive_arg));
    let r2 = unsafe { ShellExecuteW(owner, w!("open"), pc(&ew), pc(&aw), PCWSTR::null(), SW_SHOWNORMAL) };
    r2.0 as isize > 32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_drive_roots() {
        assert_eq!(drive_root("d:"), Some("D:\\".to_string()));
        assert_eq!(drive_root("e:\\pasta\\arq.txt"), Some("E:\\".to_string()));
        assert_eq!(drive_root("\\\\server\\share"), None);
        assert_eq!(drive_root(""), None);
    }

    #[test]
    fn detects_exact_drive_root_paths() {
        assert!(is_drive_root_path("D:"));
        assert!(is_drive_root_path("D:\\"));
        assert!(is_drive_root_path("d:/"));
        assert!(!is_drive_root_path("D:\\Users"));
        assert!(!is_drive_root_path("\\\\server\\share"));
    }

    #[test]
    fn recognizes_fve_locked_volume_code() {
        assert!(is_locked_code(0x8031_0000));
        assert!(is_locked_code((-2144272384i32) as u32));
        assert!(!is_locked_code(0));
        assert!(!is_locked_code(5)); // ERROR_ACCESS_DENIED
        assert!(!is_locked_code(21)); // ERROR_NOT_READY
    }
}
