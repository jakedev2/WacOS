//! Tempo de Tela (Screen Time): os dados medidos pelo Shell.
//!
//! Um arquivo por dia em `%APPDATA%\Shell\TempoDeTela\AAAA-MM-DD.txt`, uma linha por app:
//! `segundos TAB caminho completo do .exe`. O Shell é o único que grava
//! (shell/src/tempo_tela.rs); a página dos Ajustes só lê.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::windows::Win32::Foundation::SYSTEMTIME;
use crate::windows::Win32::System::SystemInformation::GetLocalTime;

/// pasta dos dados (criada quando o Shell grava o primeiro dia)
pub fn dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_default().join("Shell").join("TempoDeTela")
}

/// "AAAA-MM-DD" de uma data
pub fn dia(st: &SYSTEMTIME) -> String {
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}
pub fn hoje() -> String {
    unsafe { dia(&GetLocalTime()) }
}

/// o uso de um dia: (hora, caminho do .exe) -> segundos. A hora é 0-23, ou 255 nos
/// arquivos antigos (formato `segundos TAB caminho`, sem a hora).
pub type Uso = HashMap<(u8, String), u64>;
pub const HORA_DESCONHECIDA: u8 = 255;

pub fn ler_uso(d: &str) -> Uso {
    match std::fs::read_to_string(dir().join(format!("{d}.txt"))) {
        Ok(s) => ler_uso_txt(&s),
        Err(_) => Uso::new(),
    }
}

/// o texto de um dia no formato do arquivo: `segundos TAB [hora TAB] caminho`
fn ler_uso_txt(s: &str) -> Uso {
    let mut m = Uso::new();
    for l in s.lines() {
        let mut it = l.split('\t');
        let (Some(sec), Some(a), b) = (it.next(), it.next(), it.next()) else { continue };
        let Ok(v) = sec.parse::<u64>() else { continue };
        let (hora, path) = match b {
            Some(p) => (a.parse::<u8>().unwrap_or(HORA_DESCONHECIDA), p),
            None => (HORA_DESCONHECIDA, a), // formato antigo
        };
        if !path.is_empty() {
            *m.entry((hora, path.to_string())).or_default() += v;
        }
    }
    m
}

/// grava o dia inteiro (troca atômica: a página dos Ajustes pode estar lendo)
pub fn gravar_uso(d: &str, u: &Uso) {
    let dir = dir();
    let _ = std::fs::create_dir_all(&dir);
    let mut v: Vec<(&(u8, String), &u64)> = u.iter().collect();
    v.sort();
    let s: String = v.into_iter().map(|((h, p), sec)| format!("{sec}\t{h}\t{p}\n")).collect();
    let fim = dir.join(format!("{d}.txt"));
    let tmp = dir.join(format!("{d}.tmp"));
    if std::fs::write(&tmp, s).is_ok() {
        let _ = std::fs::rename(&tmp, &fim);
    }
}

/// o uso por app (soma das horas)
pub fn por_app(u: &Uso) -> HashMap<String, u64> {
    let mut m = HashMap::new();
    for ((_, p), v) in u {
        *m.entry(p.clone()).or_default() += v;
    }
    m
}

/// o uso por hora do dia (índice 0-23)
pub fn por_hora(u: &Uso) -> [u64; 24] {
    let mut h = [0u64; 24];
    for ((hora, _), v) in u {
        if (*hora as usize) < 24 {
            h[*hora as usize] += v;
        }
    }
    h
}

/// o uso de um dia: caminho do .exe -> segundos
pub fn ler_dia(d: &str) -> HashMap<String, u64> {
    por_app(&ler_uso(d))
}

/// "1 h 05", "12 min", "40 s"
pub fn dur(seg: u64) -> String {
    let h = seg / 3600;
    let m = (seg % 3600) / 60;
    if h > 0 {
        format!("{h} h {m:02}")
    } else if m > 0 {
        format!("{m} min")
    } else {
        format!("{seg} s")
    }
}

/// o Tempo de Tela está ligado? (Ajustes > Tempo de Uso; desligado, o Shell não conta)
pub fn ativo() -> bool {
    crate::ajustes::setting("tempo_de_tela", "1") != "0"
}

pub fn set_ativo(on: bool) {
    if let Some(c) = crate::ajustes::caminho_padrao() {
        let v = if on { "1" } else { "0" };
        let _ = crate::ajustes::atualizar(&c, |m| {
            m.insert("tempo_de_tela".to_string(), v.to_string());
        });
    }
}

/// chave reservada do tempo em que a sessão estava bloqueada ou parada
pub const OCIOSO: &str = "(ocioso)";

fn set(chave: &str, valor: &str) {
    if let Some(c) = crate::ajustes::caminho_padrao() {
        let (k, v) = (chave.to_string(), valor.to_string());
        let _ = crate::ajustes::atualizar(&c, |m| {
            m.insert(k, v);
        });
    }
}
fn cfg(chave: &str, padrao: &str) -> String {
    crate::ajustes::setting(chave, padrao)
}

/// um ajuste numérico do Tempo de Tela
pub fn setting_num(chave: &str, padrao: u64) -> u64 {
    cfg(chave, &padrao.to_string()).parse().unwrap_or(padrao)
}
pub fn set_num(chave: &str, v: u64) {
    set(chave, &v.to_string());
}

/// limite diário em minutos (0 = desligado)
pub fn limite_min() -> u64 {
    cfg("tempo_limite", "0").parse().unwrap_or(0)
}
pub fn set_limite_min(v: u64) {
    set("tempo_limite", &v.to_string());
}

/// limite diário de uma app (pelo nome do .exe), em minutos
pub fn limite_app(exe: &str) -> u64 {
    let nome = exe.rsplit('\\').next().unwrap_or(exe).to_lowercase();
    cfg(&format!("tempo_limite_{nome}"), "0").parse().unwrap_or(0)
}
pub fn set_limite_app(exe: &str, v: u64) {
    let nome = exe.rsplit('\\').next().unwrap_or(exe).to_lowercase();
    set(&format!("tempo_limite_{nome}"), &v.to_string());
}

/// lembrete de pausa em minutos (0 = desligado)
pub fn pausa_min() -> u64 {
    cfg("tempo_pausa", "0").parse().unwrap_or(0)
}
pub fn set_pausa_min(v: u64) {
    set("tempo_pausa", &v.to_string());
}

/// "HH:MM" -> minutos desde a meia-noite
pub fn hora_min(s: &str) -> Option<u32> {
    let (h, m) = s.split_once(':')?;
    let (h, m): (u32, u32) = (h.trim().parse().ok()?, m.trim().parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}
/// janela do Tempo de Descanso: (início, fim) em minutos
pub fn descanso() -> Option<(u32, u32)> {
    match (hora_min(&descanso_txt().0), hora_min(&descanso_txt().1)) {
        (Some(i), Some(f)) => Some((i, f)),
        _ => None,
    }
}
/// a hora `min` (minutos desde a meia-noite) está dentro da janela `ini..fim`? A janela pode
/// atravessar a meia-noite (22:00 -> 07:00); o início é inclusivo e o fim exclusivo.
pub fn dentro_descanso(min: u32, ini: u32, fim: u32) -> bool {
    if ini <= fim {
        min >= ini && min < fim
    } else {
        min >= ini || min < fim
    }
}
/// o que está gravado: ("22:00", "07:00") ou vazios
pub fn descanso_txt() -> (String, String) {
    (cfg("tempo_descanso_ini", ""), cfg("tempo_descanso_fim", ""))
}
pub fn set_descanso(ini: &str, fim: &str) {
    set("tempo_descanso_ini", ini);
    set("tempo_descanso_fim", fim);
}

/// exes que não são medidos (nome do arquivo, minúsculo)
pub fn excluidos() -> Vec<String> {
    cfg("tempo_excluidos", "").split('|').filter(|x| !x.is_empty()).map(|x| x.to_string()).collect()
}
pub fn excluido(nome: &str) -> bool {
    let n = nome.to_lowercase();
    excluidos().iter().any(|x| *x == n)
}
pub fn set_excluido(nome: &str, on: bool) {
    let n = nome.to_lowercase();
    let mut v = excluidos();
    if on {
        if !v.contains(&n) {
            v.push(n);
        }
    } else {
        v.retain(|x| *x != n);
    }
    set("tempo_excluidos", &v.join("|"));
}

/// data do último aviso de limite/descanso (um por dia)
pub fn aviso_dia() -> String {
    cfg("tempo_aviso_dia", "")
}
pub fn marcar_aviso() {
    set("tempo_aviso_dia", &hoje());
}

/// apaga todos os dias medidos
pub fn apagar_historico() {
    let Ok(rd) = std::fs::read_dir(dir()) else { return };
    for e in rd.flatten() {
        if e.path().extension().and_then(|x| x.to_str()) == Some("txt") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// um .txt legível (data, app, segundos) com todos os dias guardados
pub fn exportar(destino: &std::path::Path) -> std::io::Result<()> {
    let mut dias: Vec<_> = std::fs::read_dir(dir())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|x| x.to_str()) == Some("txt"))
        .collect();
    dias.sort();
    let dados: Vec<(String, HashMap<String, u64>)> = dias
        .iter()
        .filter_map(|p| {
            let d = p.file_stem()?.to_str()?.to_string();
            let m = por_app(&ler_uso(&d));
            Some((d, m))
        })
        .collect();
    exportar_dias(&dados, destino)
}

fn exportar_dias(dias: &[(String, HashMap<String, u64>)], destino: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(destino, exportar_linhas(dias))
}

fn exportar_linhas(dias: &[(String, HashMap<String, u64>)]) -> String {
    let mut out = String::from("WacOS - Tempo de Tela\r\ndata\tapp\tsegundos\r\n");
    for (d, m) in dias {
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        for (app, seg) in v {
            out.push_str(&format!("{d}\t{app}\t{seg}\r\n"));
        }
    }
    out
}

/// nome amigável do app: os nossos pelo nome traduzido, os outros pelo nome do .exe
pub fn nome_app(path: &str) -> String {
    let exe = path.rsplit('\\').next().unwrap_or(path).to_lowercase();
    let nosso = match exe.as_str() {
        "wacosfinder.exe" => Some(crate::tr("Finder")),
        "wacossettings.exe" => Some(crate::tr("Ajustes do Sistema")),
        "wacosactivitymonitor.exe" => Some(crate::tr("Monitor de Atividade")),
        "wacosterminal.exe" => Some(crate::tr("Terminal")),
        "wacoscalculator.exe" => Some(crate::tr("Calculadora")),
        "wacosnotes.exe" => Some(crate::tr("Notas")),
        "wacosscreenshot.exe" => Some(crate::tr("Captura de Tela")),
        "wacospreview.exe" => Some(crate::tr("Pré-Visualização")),
        "wacosreminders.exe" => Some(crate::tr("Lembretes")),
        "wacoscalendar.exe" => Some(crate::tr("Calendário")),
        "wacostextedit.exe" => Some(crate::tr("TextEdit")),
        "wacosclock.exe" => Some(crate::tr("Relógio")),
        "wacosweather.exe" => Some(crate::tr("Clima")),
        "wacosmaps.exe" => Some(crate::tr("Mapas")),
        "wacosappstore.exe" => Some(crate::tr("App Store")),
        "wacossafari.exe" => Some(crate::tr("Safari")),
        "wacoscontacts.exe" => Some(crate::tr("Contatos")),
        "wacosphotos.exe" => Some(crate::tr("Fotos")),
        "wacostimemachine.exe" => Some(crate::tr("Time Machine")),
        "wacosmusic.exe" => Some(crate::tr("Música")),
        "wacosquicktime.exe" => Some(crate::tr("QuickTime Player")),
        "wacosstickies.exe" => Some(crate::tr_pick("Notas Autoadesivas", "Stickies")),
        "wacosfontbook.exe" => Some(crate::tr_pick("Catálogo de Fontes", "Font Book")),
        "wacosdictionary.exe" => Some(crate::tr_pick("Dicionário", "Dictionary")),
        "wacosvoicememos.exe" => Some(crate::tr_pick("Gravador", "Voice Memos")),
        "wacospasswords.exe" => Some(crate::tr_pick("Senhas", "Passwords")),
        "wacosdigitalcolormeter.exe" => Some(crate::tr_pick("Medidor de Cor Digital", "Digital Color Meter")),
        _ => None,
    };
    nosso.unwrap_or_else(|| {
        let stem = exe.strip_suffix(".exe").unwrap_or(&exe);
        let mut c = stem.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(ano: u16, mes: u16, dia_: u16, h: u16, m: u16) -> SYSTEMTIME {
        SYSTEMTIME { wYear: ano, wMonth: mes, wDay: dia_, wHour: h, wMinute: m, ..Default::default() }
    }

    #[test]
    fn dia_e_hora_min() {
        assert_eq!(dia(&st(2026, 12, 5, 9, 7)), "2026-12-05");
        assert_eq!(dia(&st(2026, 1, 31, 23, 59)), "2026-01-31");
        assert_eq!(hora_min("22:00"), Some(22 * 60));
        assert_eq!(hora_min("07:30"), Some(7 * 60 + 30));
        assert_eq!(hora_min("0:00"), Some(0));
        assert_eq!(hora_min("24:00"), None);
        assert_eq!(hora_min("12:60"), None);
        assert_eq!(hora_min("12"), None);
        assert_eq!(hora_min(""), None);
    }

    #[test]
    fn descanso_atravessa_a_meia_noite() {
        let (i, f) = (22 * 60, 7 * 60); // 22:00 -> 07:00
        assert!(dentro_descanso(22 * 60, i, f)); // o início é inclusivo
        assert!(dentro_descanso(23 * 60, i, f));
        assert!(dentro_descanso(0, i, f));
        assert!(dentro_descanso(2 * 60, i, f));
        assert!(!dentro_descanso(7 * 60, i, f)); // o fim é exclusivo
        assert!(!dentro_descanso(12 * 60, i, f));
        // janela normal (09:00 -> 17:00)
        assert!(dentro_descanso(9 * 60, 9 * 60, 17 * 60));
        assert!(dentro_descanso(16 * 60, 9 * 60, 17 * 60));
        assert!(!dentro_descanso(8 * 60, 9 * 60, 17 * 60));
        assert!(!dentro_descanso(17 * 60, 9 * 60, 17 * 60));
    }

    #[test]
    fn ler_uso_nos_dois_formatos() {
        // formato antigo (segundos TAB caminho) e o novo (segundos TAB hora TAB caminho)
        let u = ler_uso_txt("10\tC:\\Apps\\A.exe\n10\t21\tC:\\Apps\\A.exe\n5\t10\tC:\\Apps\\B.exe\nlixo\n\n");
        assert_eq!(u.get(&(HORA_DESCONHECIDA, "C:\\Apps\\A.exe".to_string())), Some(&10));
        assert_eq!(u.get(&(21, "C:\\Apps\\A.exe".to_string())), Some(&10));
        assert_eq!(u.get(&(10, "C:\\Apps\\B.exe".to_string())), Some(&5));
        assert_eq!(u.len(), 3);
    }

    #[test]
    fn por_app_e_por_hora() {
        let mut u = Uso::new();
        u.insert((21, "A.exe".to_string()), 10);
        u.insert((22, "A.exe".to_string()), 5);
        u.insert((21, "B.exe".to_string()), 7);
        u.insert((HORA_DESCONHECIDA, "B.exe".to_string()), 3);
        let a = por_app(&u);
        assert_eq!(a.get("A.exe"), Some(&15));
        assert_eq!(a.get("B.exe"), Some(&10));
        let h = por_hora(&u);
        assert_eq!(h[21], 17);
        assert_eq!(h[22], 5);
        assert_eq!(h[0], 0);
        assert_eq!(h.iter().sum::<u64>(), 22); // a hora desconhecida fica de fora
    }

    #[test]
    fn exportar_num_arquivo_temporario() {
        let mut m = HashMap::new();
        m.insert("A.exe".to_string(), 90);
        m.insert("B.exe".to_string(), 10);
        let dias = vec![
            ("2026-12-14".to_string(), m),
            ("2026-12-15".to_string(), HashMap::from([("A.exe".to_string(), 30)])),
        ];
        let destino = std::env::temp_dir().join(format!("wacos-tempo-teste-{}.txt", std::process::id()));
        exportar_dias(&dias, &destino).unwrap();
        let s = std::fs::read_to_string(&destino).unwrap();
        let _ = std::fs::remove_file(&destino);
        assert!(s.starts_with("WacOS - Tempo de Tela\r\ndata\tapp\tsegundos\r\n"));
        assert!(s.contains("2026-12-14\tA.exe\t90\r\n"));
        assert!(s.contains("2026-12-14\tB.exe\t10\r\n"));
        assert!(s.contains("2026-12-15\tA.exe\t30\r\n"));
        // dentro do dia, do maior para o menor
        assert!(s.find("A.exe\t90").unwrap() < s.find("B.exe\t10").unwrap());
    }

    #[test]
    fn dur_em_h_min_s() {
        assert_eq!(dur(0), "0 s");
        assert_eq!(dur(40), "40 s");
        assert_eq!(dur(59), "59 s");
        assert_eq!(dur(60), "1 min");
        assert_eq!(dur(125), "2 min");
        assert_eq!(dur(3599), "59 min");
        assert_eq!(dur(3600), "1 h 00");
        assert_eq!(dur(3600 + 5 * 60), "1 h 05");
        assert_eq!(dur(2 * 3600 + 59 * 60), "2 h 59");
    }
}
