//! A SF-Pro.ttf (os SF Symbols) para quem atualizou: o instalador novo já baixa, mas quem veio de uma versão antiga
//! (WacOSSetup --atualizar, o atualizador do Ajustes ou o tools\atualizar-github.ps1, que reabrem todos este Shell)
//! não tem. Em segundo plano, um tempo depois de abrir, o Shell roda o tools\baixar-apple.ps1 -SoSimbolos, que baixa
//! a SF Pro do site da Apple direto neste PC (nunca do pacote do WacOS) e guarda só a SF-Pro.ttf em
//! %LOCALAPPDATA%\WacOS\apple. Sem internet ou sem o 7-Zip, tenta de novo mais tarde. Quando a fonte chega, os
//! símbolos trocam na hora (sf_simbolos::recarregar), sem reiniciar.
//!
//! Só baixa para quem já aceitou as fontes da Apple na instalação (as SF Pro Text estão no PC): quem recusou não
//! recebe a fonte sem pedir. O ajuste "baixar_simbolos=0" desliga.
use std::path::PathBuf;
use std::time::Duration;

use crate::{log, shell};

/// as fontes SF que o instalador põe quando o usuário aceita baixar as fontes da Apple
fn aceitou_fontes_apple() -> bool {
    let mut v = Vec::new();
    if let Ok(w) = std::env::var("WINDIR") {
        v.push(PathBuf::from(w).join("Fonts"));
    }
    if let Ok(l) = std::env::var("LOCALAPPDATA") {
        v.push(PathBuf::from(l).join("Microsoft").join("Windows").join("Fonts"));
    }
    v.iter().any(|d| d.join("SF-Pro-Text-Regular.otf").exists())
}

pub fn iniciar() {
    if shell::foto() || shell::setting("baixar_simbolos", "1") == "0" {
        return;
    }
    std::thread::spawn(|| {
        // depois da abertura (a rede e o disco ficam para o que o usuário abriu primeiro)
        std::thread::sleep(Duration::from_secs(90));
        for tentativa in 1..=6 {
            if comum::sf_simbolos::arquivo_variavel().is_some() {
                if tentativa > 1 {
                    log!("sf-simbolos: SF-Pro.ttf chegou; os símbolos trocam agora");
                    comum::sf_simbolos::recarregar();
                }
                return;
            }
            if !aceitou_fontes_apple() {
                log!("sf-simbolos: sem SF-Pro.ttf e as fontes da Apple não foram aceitas na instalação; ficam os .svg");
                return;
            }
            let script = comum::install_dir().join("tools").join("baixar-apple.ps1");
            if !script.exists() {
                log!("sf-simbolos: {} não existe; ficam os .svg", script.display());
                return;
            }
            let pasta = comum::sf_simbolos::pasta_baixada();
            let _ = std::fs::create_dir_all(&pasta);
            log!("sf-simbolos: baixando a SF Pro do site da Apple (tentativa {tentativa})");
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            let saida = std::process::Command::new("powershell.exe")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
                .arg(&script)
                .args(["-SoSimbolos", "-SemWinget", "-Fontes"])
                .arg(&pasta)
                .creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS)
                .output();
            match saida {
                Ok(o) => {
                    let txt = String::from_utf8_lossy(&o.stdout);
                    for l in txt.lines().filter(|l| !l.trim().is_empty()).take(6) {
                        log!("sf-simbolos: {}", l.trim());
                    }
                }
                Err(e) => log!("sf-simbolos: não abriu o PowerShell ({e})"),
            }
            if comum::sf_simbolos::arquivo_variavel().is_some() {
                log!("sf-simbolos: SF-Pro.ttf baixada em {}; os símbolos trocam agora", pasta.display());
                comum::sf_simbolos::recarregar();
                return;
            }
            log!("sf-simbolos: não veio (sem internet ou sem o 7-Zip); tenta de novo em 30 min");
            std::thread::sleep(Duration::from_secs(30 * 60));
        }
    });
}
