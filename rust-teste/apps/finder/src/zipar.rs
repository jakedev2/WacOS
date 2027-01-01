//! GitLab #11 (05/12/2026): Comprimir e Expandir do Finder sem o tar.exe do Windows. O tar caía (access violation)
//! com emoji no nome, desistia do zip inteiro por um arquivo em uso ou sem permissão e entrava em junções (pastas que
//! apontam para outro lugar). Aqui: zip com nomes em UTF-8, hora local de cada arquivo, junções e links de pasta
//! entram vazios (como no Mac), arquivos que não abrem ficam de fora e são contados. O zip é escrito num nome
//! temporário ao lado e só ganha o nome final pronto.

use std::fs::{self, File};
use std::io;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::path::Path;

use comum::windows::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL};
use comum::{pc, wz};

use comum::windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use comum::windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const REPARSE: u32 = 0x400;

// progresso do Comprimir/Expandir (GitLab #29): a thread soma os bytes já feitos, a janela lê para a barra do rodapé
pub const MODO_NADA: u8 = 0;
pub const MODO_COMPRIME: u8 = 1;
pub const MODO_EXPANDE: u8 = 2;
static MODO: AtomicU8 = AtomicU8::new(MODO_NADA);
static FEITO: AtomicU64 = AtomicU64::new(0);
static TOTAL: AtomicU64 = AtomicU64::new(0);
static CANCELA: AtomicBool = AtomicBool::new(false);

/// (modo, fração 0..1) enquanto um Comprimir/Expandir roda
pub fn progresso() -> Option<(u8, f32)> {
    let m = MODO.load(Ordering::Relaxed);
    if m == MODO_NADA {
        return None;
    }
    let t = TOTAL.load(Ordering::Relaxed);
    let f = if t == 0 { 0.0 } else { (FEITO.load(Ordering::Relaxed) as f64 / t as f64).min(1.0) as f32 };
    Some((m, f))
}
/// pede para parar (Esc); a thread larga o que fez e apaga o arquivo parcial
pub fn cancela() {
    if MODO.load(Ordering::Relaxed) != MODO_NADA {
        CANCELA.store(true, Ordering::Relaxed);
    }
}
pub fn cancelado() -> bool {
    CANCELA.load(Ordering::Relaxed)
}
/// marca o começo; ao sair de escopo (também em erro) o progresso some
struct Tarefa;
impl Tarefa {
    fn nova(modo: u8) -> Tarefa {
        FEITO.store(0, Ordering::Relaxed);
        TOTAL.store(0, Ordering::Relaxed);
        CANCELA.store(false, Ordering::Relaxed);
        MODO.store(modo, Ordering::Relaxed);
        Tarefa
    }
}
impl Drop for Tarefa {
    fn drop(&mut self) {
        MODO.store(MODO_NADA, Ordering::Relaxed);
    }
}
/// io::copy que conta os bytes e para quando pedem para cancelar
fn copia(r: &mut impl io::Read, w: &mut impl io::Write) -> io::Result<()> {
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if CANCELA.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelado"));
        }
        let n = match r.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        w.write_all(&buf[..n])?;
        FEITO.fetch_add(n as u64, Ordering::Relaxed);
    }
}
/// soma dos bytes dos arquivos (como `junta` anda: sem entrar em junções)
fn bytes_de(caminho: &Path) -> u64 {
    let Ok(md) = fs::symlink_metadata(caminho) else { return 0 };
    if md.is_dir() || (md.file_attributes() & REPARSE != 0 && caminho.is_dir()) {
        if md.file_attributes() & REPARSE != 0 {
            return 0;
        }
        return fs::read_dir(caminho).map(|rd| rd.flatten().map(|e| bytes_de(&e.path())).sum()).unwrap_or(0);
    }
    md.len()
}

fn hora_local(ticks: u64) -> Option<zip::DateTime> {
    let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    zip::DateTime::from_date_and_time(local.wYear, local.wMonth as u8, local.wDay as u8, local.wHour as u8, local.wMinute as u8, local.wSecond as u8).ok()
}

fn opcoes(md: &fs::Metadata) -> SimpleFileOptions {
    let mut o = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).large_file(md.len() >= u32::MAX as u64);
    if let Some(d) = hora_local(md.last_write_time()) {
        o = o.last_modified_time(d);
    }
    o
}

fn junta(w: &mut ZipWriter<File>, caminho: &Path, nome: &str, fora: &mut usize) -> zip::result::ZipResult<()> {
    let Ok(md) = fs::symlink_metadata(caminho) else {
        *fora += 1;
        return Ok(());
    };
    if md.is_dir() || (md.file_attributes() & REPARSE != 0 && caminho.is_dir()) {
        w.add_directory(format!("{nome}/"), opcoes(&md))?;
        if md.file_attributes() & REPARSE != 0 {
            return Ok(()); // junção ou link de pasta: não segue (o tar entrava e às vezes dava a volta no disco)
        }
        let Ok(rd) = fs::read_dir(caminho) else {
            *fora += 1;
            return Ok(());
        };
        let mut itens: Vec<_> = rd.flatten().collect();
        itens.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
        for e in itens {
            let n = format!("{nome}/{}", e.file_name().to_string_lossy());
            junta(w, &e.path(), &n, fora)?;
        }
        return Ok(());
    }
    // arquivo (link de arquivo: o conteúdo de quem ele aponta)
    let Ok(mut f) = File::open(caminho) else {
        *fora += 1; // em uso ou sem permissão: fica de fora
        return Ok(());
    };
    let md = f.metadata().unwrap_or(md);
    w.start_file(nome, opcoes(&md))?;
    copia(&mut f, w)?;
    Ok(())
}

fn partial(zip: &str) -> io::Result<(String, File)> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let tmp = format!("{zip}.{}-{}.parcial", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        match File::options().write(true).create_new(true).attributes(FILE_ATTRIBUTE_HIDDEN.0).open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// comprime `paths` (itens da mesma pasta) em `zip`; Ok(quantos ficaram de fora)
pub fn comprime(paths: &[String], zip: &str) -> Result<usize, String> {
    let _tarefa = Tarefa::nova(MODO_COMPRIME);
    TOTAL.store(paths.iter().map(|p| bytes_de(Path::new(p))).sum(), Ordering::Relaxed);
    let (tmp, file) = partial(zip).map_err(|e| e.to_string())?;
    let r = (|| -> zip::result::ZipResult<usize> {
        let mut w = ZipWriter::new(file);
        let mut fora = 0;
        for p in paths {
            let nome = Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if !nome.is_empty() {
                junta(&mut w, Path::new(p), &nome, &mut fora)?;
            }
        }
        w.finish()?;
        Ok(fora)
    })();
    match r {
        Ok(fora) => fs::rename(&tmp, zip).and_then(|_| {
            unsafe { SetFileAttributesW(pc(&wz(zip)), FILE_ATTRIBUTE_NORMAL) }.map_err(io::Error::from)?;
            Ok(fora)
        }).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        }),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e.to_string())
        }
    }
}

fn stream_of_origin(path: &Path) -> std::path::PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(":Zone.Identifier");
    p.into()
}

pub fn read_origin_mark(path: &Path) -> Option<Vec<u8>> {
    fs::read(stream_of_origin(path))
        .ok()
        .filter(|o| !o.is_empty() && o.len() <= 4096)
}

pub fn write_origin_mark(path: &Path, origin: &[u8]) {
    // On non-NTFS volumes (e.g. FAT32), alternate data streams aren't supported.
    let _ = fs::write(stream_of_origin(path), origin);
}

pub fn apply_origin_mark_recursive(dir: &Path, origin: &[u8]) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            apply_origin_mark_recursive(&path, origin);
        } else if ft.is_file() {
            write_origin_mark(&path, origin);
        }
    }
}

/// extrai `zip` dentro da pasta `dest` (que já existe); nomes perigosos (".." ou caminho absoluto) são ignorados
pub fn extrai(zip: &str, dest: &str) -> Result<(), String> {
    let _tarefa = Tarefa::nova(MODO_EXPANDE);
    let origin = read_origin_mark(Path::new(zip));
    let f = File::open(zip).map_err(|e| e.to_string())?;
    let mut a = ZipArchive::new(f).map_err(|e| e.to_string())?;
    TOTAL.store((0..a.len()).map(|i| a.by_index_raw(i).map(|e| e.size()).unwrap_or(0)).sum(), Ordering::Relaxed);
    for i in 0..a.len() {
        let mut e = a.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = e.enclosed_name() else { continue };
        let alvo = Path::new(dest).join(rel);
        if e.is_dir() {
            fs::create_dir_all(&alvo).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = alvo.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&alvo).map_err(|e| e.to_string())?;
        copia(&mut e, &mut out).map_err(|e| e.to_string())?;
        drop(out);
        if let Some(origin) = &origin {
            write_origin_mark(&alvo, origin);
        }
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_is_hidden_and_finished_archive_is_visible() {
        let dir = std::env::temp_dir().join(format!("wacos-zip-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let zip = dir.join("archive.zip").to_string_lossy().into_owned();
        let source = dir.join("example.txt");
        fs::write(&source, "round trip").unwrap();
        let (tmp, file) = partial(&zip).unwrap();
        assert_ne!(fs::metadata(&tmp).unwrap().file_attributes() & FILE_ATTRIBUTE_HIDDEN.0, 0);
        drop(file);
        assert_eq!(comprime(&[source.to_string_lossy().into_owned()], &zip).unwrap(), 0);
        assert_eq!(fs::metadata(&zip).unwrap().file_attributes() & FILE_ATTRIBUTE_HIDDEN.0, 0);
        let mut archive = ZipArchive::new(File::open(&zip).unwrap()).unwrap();
        let mut contents = String::new();
        io::Read::read_to_string(&mut archive.by_name("example.txt").unwrap(), &mut contents).unwrap();
        assert_eq!(contents, "round trip");
        drop(archive);
        fs::remove_file(tmp).unwrap();
        fs::remove_file(zip).unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn failure_removes_only_its_own_partial() {
        let dir = std::env::temp_dir().join(format!("wacos-zip-fail-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let target = dir.join("occupied.zip");
        fs::create_dir(&target).unwrap();
        assert!(comprime(&[], &target.to_string_lossy()).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir(target).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn extrai_copies_zone_identifier_to_extracted_files() {
        let dir = std::env::temp_dir().join(format!("wacos-zip-zone-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        let src_dir = dir.join("sub");
        let src_file = src_dir.join("app.exe");
        fs::write(&src_file, b"MZ-test").unwrap();

        let zip = dir.join("downloaded.zip");
        let zip_s = zip.to_string_lossy().into_owned();
        assert_eq!(comprime(&[src_dir.to_string_lossy().into_owned()], &zip_s).unwrap(), 0);

        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        write_origin_mark(&zip, mark);

        let out_dir = dir.join("extracted");
        fs::create_dir(&out_dir).unwrap();
        extrai(&zip_s, &out_dir.to_string_lossy()).unwrap();

        let extracted_file = out_dir.join("sub").join("app.exe");
        assert_eq!(fs::read(&extracted_file).unwrap(), b"MZ-test");
        assert_eq!(read_origin_mark(&extracted_file).as_deref(), Some(mark.as_slice()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_origin_mark_recursive_tags_nested_files() {
        let dir = std::env::temp_dir().join(format!("wacos-zip-zone-rec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let nested = dir.join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        let top_file = dir.join("top.txt");
        let deep_file = nested.join("tool.exe");
        fs::write(&top_file, b"top").unwrap();
        fs::write(&deep_file, b"deep").unwrap();

        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        apply_origin_mark_recursive(&dir, mark);

        assert_eq!(read_origin_mark(&top_file).as_deref(), Some(mark.as_slice()));
        assert_eq!(read_origin_mark(&deep_file).as_deref(), Some(mark.as_slice()));

        let _ = fs::remove_dir_all(&dir);
    }
}
