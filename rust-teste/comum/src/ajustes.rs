//! Porte de src\comum\ajustes_arquivo.h (namespace ajarq): o %APPDATA%\Shell\ajustes.txt.
//!
//! Mesmo formato que o C++ lê e grava: UTF-8 com BOM, uma linha `chave=valor` por ajuste, linhas com `#` no começo
//! ou sem `=` ficam de fora, espaços no fim da linha são cortados. As duas armadilhas do C++ somem sozinhas aqui:
//! - linha de qualquer tamanho: `String` não tem o limite de 512/1024 do fgetws;
//! - gravação atômica: grava num `.tmp` e troca com `std::fs::rename`, que no Windows é MoveFileExW com
//!   MOVEFILE_REPLACE_EXISTING (o mesmo que o C++ faz à mão), com as mesmas 5 tentativas.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::windows::core::PCWSTR;
use crate::windows::Win32::Foundation::{CloseHandle, HANDLE};
use crate::windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

const BOM: char = '\u{feff}';
/// quem grava pode ser a thread da interface (Ajustes, Finder): espera pouco pela trava e, passando disso, grava sem
/// ela, como antes da trava existir (a troca do arquivo inteiro continua atômica)
const TEMPO_TRAVA_MS: u32 = 250;
static CONTADOR_TEMP: AtomicU64 = AtomicU64::new(0);

/// None: sem a trava (não abriu ou demorou), segue sem ela
struct TravaAjustes(Option<HANDLE>);

impl Drop for TravaAjustes {
    fn drop(&mut self) {
        if let Some(h) = self.0 {
            unsafe {
                let _ = ReleaseMutex(h);
                let _ = CloseHandle(h);
            }
        }
    }
}

/// registro para o depurador (DebugView): o comum não tem o log do Shell, e uma caixa de mensagem travaria quem grava
fn avisar(msg: &str) {
    let w: Vec<u16> = format!("WacOS ajustes: {msg}\n\0").encode_utf16().collect();
    unsafe { crate::windows::Win32::System::Diagnostics::Debug::OutputDebugStringW(PCWSTR(w.as_ptr())) };
}

/// A trava abandonada também é adquirida: como a gravação troca um arquivo completo de uma vez,
/// ler de novo depois de obter a trava recupera o estado anterior ou o estado novo, sem aceitar um parcial.
/// Nunca falha: sem a trava em até 250 ms (ou sem conseguir criá-la), registra e segue sem ela.
fn travar_ajustes() -> io::Result<TravaAjustes> {
    let nome: Vec<u16> = "Local\\WacOS_Ajustes_Lock\0".encode_utf16().collect();
    let h = match unsafe { CreateMutexW(None, false, PCWSTR(nome.as_ptr())) } {
        Ok(h) => h,
        Err(e) => {
            avisar(&format!("trava não criada ({e}); grava sem ela"));
            return Ok(TravaAjustes(None));
        }
    };
    let espera = unsafe { WaitForSingleObject(h, TEMPO_TRAVA_MS) }.0;
    match espera {
        0 | 0x80 => Ok(TravaAjustes(Some(h))), // WAIT_OBJECT_0 ou WAIT_ABANDONED; em ambos somos donos.
        _ => {
            let erro = if espera == 0x102 { "outro processo segura a trava".to_string() } else { io::Error::last_os_error().to_string() };
            unsafe {
                let _ = CloseHandle(h);
            }
            avisar(&format!("sem a trava em {TEMPO_TRAVA_MS} ms ({erro}); grava sem ela"));
            Ok(TravaAjustes(None))
        }
    }
}

/// `%APPDATA%\Shell\ajustes.txt` (o mesmo caminho do Shell). None se a variável não existir.
pub fn caminho_padrao() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(appdata).join("Shell").join("ajustes.txt"))
}

/// Interpreta o texto inteiro do arquivo (igual ao ajarq::Ler). Separado da leitura para dar para testar sem disco.
pub fn interpretar(texto: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let texto = texto.strip_prefix(BOM).unwrap_or(texto);
    for linha in texto.lines() {
        // lines() já tira o \n e o \r do fim; o C++ ainda corta os espaços do fim
        let s = linha.trim_end_matches(' ');
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if let Some(eq) = s.find('=') {
            out.insert(s[..eq].to_string(), s[eq + 1..].to_string());
        }
    }
    out
}

/// relogio_formato (issue #43) para os apps: "12", "24" ou "auto" (o formato do Windows). O mesmo que o Shell usa na
/// barra de menus (shell::hora12); lido do ajustes.txt no máximo a cada 5 s.
pub fn hora12() -> bool {
    use std::sync::Mutex;
    static C: Mutex<(u64, bool)> = Mutex::new((0, false));
    let agora = unsafe { crate::windows::Win32::System::SystemInformation::GetTickCount64() };
    let mut c = C.lock().unwrap_or_else(|e| e.into_inner());
    if c.0 != 0 && agora.wrapping_sub(c.0) < 5000 {
        return c.1;
    }
    let formato = caminho_padrao().and_then(|p| ler(&p).ok()).and_then(|m| m.get("relogio_formato").cloned()).unwrap_or_default();
    let v = match formato.as_str() {
        "12" => true,
        "24" => false,
        _ => {
            let mut b = [0u16; 80];
            let n = unsafe { crate::windows::Win32::Globalization::GetLocaleInfoEx(PCWSTR::null(), crate::windows::Win32::Globalization::LOCALE_STIMEFORMAT, Some(&mut b)) };
            String::from_utf16_lossy(&b[..(n.max(1) as usize - 1).min(b.len())]).contains('h')
        }
    };
    *c = (agora.max(1), v);
    v
}
/// "14:05" ou "2:05 PM" conforme hora12()
pub fn hora_curta(hora: u16, minuto: u16) -> String {
    if !hora12() {
        return format!("{hora:02}:{minuto:02}");
    }
    let h = match hora % 12 {
        0 => 12,
        x => x,
    };
    format!("{h}:{minuto:02} {}", if hora < 12 { "AM" } else { "PM" })
}
/// Lê o arquivo. Err se não abriu (o C++ devolve false). Bytes que não são UTF-8 viram U+FFFD em vez de falhar
/// (o C++ com ccs=UTF-8 também não para no meio).
pub fn ler(caminho: &Path) -> io::Result<BTreeMap<String, String>> {
    let bytes = std::fs::read(caminho)?;
    Ok(interpretar(&String::from_utf8_lossy(&bytes)))
}

/// O texto que o ajarq::Gravar escreveria (BOM + `chave=valor\n`, em ordem de chave como o std::map).

pub fn serializar(m: &BTreeMap<String, String>) -> String {
    let mut s = String::with_capacity(m.len() * 24 + 3);
    s.push(BOM);
    for (k, v) in m {
        s.push_str(k);
        s.push('=');
        s.push_str(v);
        s.push('\n');
    }
    s
}

/// Executa `f` sob a trava entre processos dos arquivos de ajustes/configuração.
pub fn com_trava<T, F: FnOnce() -> T>(f: F) -> io::Result<T> {
    let _trava = travar_ajustes()?;
    Ok(f())
}

/// Gravação atômica genérica sem trava entre processos: arquivo temporário único + sync + troca com novas tentativas.
pub fn gravar_texto_atomico_sem_trava(caminho: &Path, dados: &[u8]) -> io::Result<()> {
    let nome = caminho.file_name().unwrap_or_else(|| OsStr::new("ajustes.txt"));
    let pasta = caminho.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let (tmp, mut arquivo) = loop {
        let mut nome_tmp = nome.to_os_string();
        let seq = CONTADOR_TEMP.fetch_add(1, Ordering::Relaxed);
        nome_tmp.push(format!(".{}.{}.tmp", std::process::id(), seq));
        let tmp = pasta.join(nome_tmp);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => break (tmp, f),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    if let Err(e) = arquivo.write_all(dados).and_then(|_| arquivo.sync_all()) {
        drop(arquivo);
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    drop(arquivo);
    let mut ultimo = None;
    for _ in 0..5 {
        match std::fs::rename(&tmp, caminho) {
            Ok(()) => return Ok(()),
            Err(e) => {
                ultimo = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(ultimo.unwrap())
}

/// Gravação atômica sob `WacOS_Ajustes_Lock` (para `ajustes.txt` e `Abrir Com`).
pub fn gravar_texto_atomico(caminho: &Path, dados: &[u8]) -> io::Result<()> {
    let _trava = travar_ajustes()?;
    gravar_texto_atomico_sem_trava(caminho, dados)
}

/// Gravação atômica (porte do ajarq::Gravar / GravarTexto), protegida contra gravações simultâneas.

pub fn gravar(caminho: &Path, m: &BTreeMap<String, String>) -> io::Result<()> {
    let dados = serializar(m);
    gravar_texto_atomico(caminho, dados.as_bytes())
}

/// Lê, altera e grava sob uma única trava entre processos.
pub fn atualizar<F: FnOnce(&mut BTreeMap<String, String>)>(caminho: &Path, f: F) -> io::Result<()> {
    let _trava = travar_ajustes()?;
    let mut m = match ler(caminho) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => BTreeMap::new(),
        Err(e) => return Err(e),
    };
    f(&mut m);
    // O mutex do Windows é recursivo: gravar mantém o mesmo contrato para quem o chama diretamente.
    gravar(caminho, &m)
}

/// Como `atualizar`, mas usa `fallback` se a leitura do disco falhar (ex.: arquivo em uso momentâneo).
pub fn atualizar_ou<F: FnOnce(&mut BTreeMap<String, String>), G: FnOnce() -> BTreeMap<String, String>>(
    caminho: &Path,
    fallback: G,
    f: F,
) -> io::Result<()> {
    let _trava = travar_ajustes()?;
    let mut m = ler(caminho).unwrap_or_else(|_| fallback());
    f(&mut m);
    gravar(caminho, &m)
}

/// Atalho igual ao shell::Setting(chave, padrão).
pub fn valor<'a>(m: &'a BTreeMap<String, String>, chave: &str, padrao: &'a str) -> &'a str {
    m.get(chave).map(String::as_str).unwrap_or(padrao)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_como_o_cpp() {
        let t = "\u{feff}golden_gate=1\r\n# comentario=x\nsem_igual\nbarra_fundo=0   \nvazio=\napps_ordem=a|b=c\n";
        let m = interpretar(t);
        assert_eq!(m.get("golden_gate").unwrap(), "1");
        assert_eq!(m.get("barra_fundo").unwrap(), "0");
        assert_eq!(m.get("vazio").unwrap(), "");
        assert_eq!(m.get("apps_ordem").unwrap(), "a|b=c"); // só o primeiro = separa
        assert!(!m.contains_key("# comentario"));
        assert!(!m.contains_key("sem_igual"));
        assert_eq!(m.len(), 4);
    }

    #[test]
    fn linha_longa_nao_corta() {
        let lista: Vec<String> = (0..400).map(|i| format!("App número {i}")).collect();
        let t = format!("apps_ordem={}\n", lista.join("|"));
        assert!(t.len() > 4000);
        let m = interpretar(&t);
        assert_eq!(m["apps_ordem"].split('|').count(), 400);
    }

    #[test]
    fn grava_e_rele_numa_pasta_temporaria() {
        let dir = std::env::temp_dir().join(format!("wacos-rust-teste-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("ajustes.txt");
        let mut m = BTreeMap::new();
        m.insert("idioma".to_string(), "pt-BR".to_string());
        m.insert("acentuação".to_string(), "ção ã é".to_string());
        gravar(&p, &m).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]); // BOM, como o "w, ccs=UTF-8"
        assert_eq!(ler(&p).unwrap(), m);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atualizar_preserva_alteracoes_de_threads_concorrentes() {
        let dir = std::env::temp_dir().join(format!("wacos-rust-ajustes-concorrentes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("ajustes.txt");
        let threads: Vec<_> = (0..8)
            .map(|i| {
                let p = p.clone();
                std::thread::spawn(move || {
                    atualizar(&p, |m| {
                        m.insert(format!("chave_{i}"), i.to_string());
                    })
                    .unwrap();
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let m = ler(&p).unwrap();
        assert_eq!(m.len(), 8);
        for i in 0..8 {
            assert_eq!(m[&format!("chave_{i}")], i.to_string());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

pub const BARRA_BATERIA_ESTILO: &str = "barra_bateria_estilo";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EstiloBateria {
    Interno,
    Separado,
    Icone,
}

impl EstiloBateria {
    pub const OPCOES: [Self; 3] = [Self::Interno, Self::Separado, Self::Icone];

    /// sem escolha guardada fica o visual de antes: a porcentagem dentro no Golden Gate, só o ícone nos outros temas
    pub fn ler(valor: &str, golden: bool) -> Self {
        match valor {
            "interno" => Self::Interno,
            "separado" => Self::Separado,
            "icone" => Self::Icone,
            _ if golden => Self::Interno,
            _ => Self::Icone,
        }
    }

    pub fn valor(self) -> &'static str {
        match self {
            Self::Interno => "interno",
            Self::Separado => "separado",
            Self::Icone => "icone",
        }
    }

    pub fn indice(self) -> i32 {
        match self {
            Self::Interno => 0,
            Self::Separado => 1,
            Self::Icone => 2,
        }
    }
}

/// Lê o ajustes.txt padrão (vazio se não abrir)
pub fn ler_padrao() -> BTreeMap<String, String> {
    caminho_padrao().and_then(|p| ler(&p).ok()).unwrap_or_default()
}
/// Ajustes > Aparência > Cor de destaque em RGB; None no azul e no multicor (cada lugar fica com o próprio azul).
/// Lida do arquivo no máximo a cada 2 s: os menus pedem a cor a cada quadro
pub fn destaque_rgb() -> Option<(f32, f32, f32)> {
    const CORES: [(&str, u32); 8] = [("roxo", 0x953D96), ("rosa", 0xF74F9E), ("vermelho", 0xE0383E), ("laranja", 0xF7821B), ("amarelo", 0xFCB827), ("verde", 0x62BA46), ("grafite", 0x8C8C8C), ("lavanda", 0x98A8D9)];
    static C: std::sync::Mutex<Option<(std::time::Instant, Option<(f32, f32, f32)>)>> = std::sync::Mutex::new(None);
    if let Some((t, v)) = *C.lock().unwrap() {
        if t.elapsed().as_secs() < 2 {
            return v;
        }
    }
    let d = setting("destaque", "azul");
    let v = CORES.iter().find(|(n, _)| *n == d).map(|(_, c)| (((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0));
    *C.lock().unwrap() = Some((std::time::Instant::now(), v));
    v
}
/// shell::Setting(chave, padrão) lendo o arquivo na hora
pub fn setting(chave: &str, padrao: &str) -> String {
    ler_padrao().get(chave).cloned().unwrap_or_else(|| padrao.to_string())
}
