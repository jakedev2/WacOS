//! Leitura assíncrona de pastas em lotes (sem travar a thread da janela) e sonda rápida de SMB.
#![allow(dead_code)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Storage::FileSystem::*;
use comum::windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use comum::windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_VALUE_TYPE};
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use comum::*;

use crate::base::*;
use crate::estado::DriveMeta;
use crate::pasta::{is_hidden_entry, is_protected_system, strip_lnk};

static LIST_GEN: AtomicU32 = AtomicU32::new(0);
static TAG_GEN: AtomicU32 = AtomicU32::new(0);
static SIDE_GEN: AtomicU32 = AtomicU32::new(0);
static CHILD_GEN: AtomicU32 = AtomicU32::new(0);

/// Cancela qualquer listagem em andamento e devolve a nova geração.
pub fn cancel() -> u32 {
    LIST_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn current_gen() -> u32 {
    LIST_GEN.load(Ordering::Relaxed)
}

pub fn cancel_tag_view() -> u32 {
    TAG_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn cancel_sidebar() -> u32 {
    SIDE_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

pub fn cancel_child() -> u32 {
    CHILD_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

pub struct ListJob {
    pub gen: u32,
    pub hwnd: isize,
    pub folder: String,
    pub show_hidden: bool,
    pub recent_folder: String,
    pub favs: Vec<String>,
    pub emblems: Vec<(String, u16)>,
    pub is_reload: bool,
    pub silent: bool,
    pub sort_col: SortCol,
    pub sort_asc: bool,
    pub group_by: GroupBy,
}

pub enum ListResult {
    Batch {
        gen: u32,
        folder: String,
        entries: Vec<Entry>,
        first: bool,
        done: bool,
        replace: bool,
        is_reload: bool,
        silent: bool,
        elapsed_ms: i32,
        already_sorted: bool,
        free_bytes: Option<u64>,
    },
    Error {
        gen: u32,
        folder: String,
        is_reload: bool,
        silent: bool,
    },
    BitLockerLocked {
        gen: u32,
        folder: String,
        is_reload: bool,
        silent: bool,
    },
}

pub struct DriveProbeResult {
    pub root: String,
    pub meta: DriveMeta,
}

pub struct TagViewJob {
    pub gen: u32,
    pub hwnd: isize,
    pub tag_view: i32,
    pub is_refresh: bool,
    pub emblems: Vec<(String, u16)>,
    pub sort_col: SortCol,
    pub sort_asc: bool,
    pub group_by: GroupBy,
    pub tag_snapshot: Vec<(String, u32)>,
}

pub enum TagViewResult {
    Entries {
        gen: u32,
        tag_view: i32,
        entries: Vec<Entry>,
        is_refresh: bool,
        tag_reconcile: Vec<(String, u32)>,
        already_sorted: bool,
    },
    ComputerPortables {
        gen: u32,
        entries: Vec<Entry>,
    },
}

pub struct SidebarResult {
    pub gen: u32,
    pub clouds: Vec<(String, String, u8)>,
    pub net_hood: Vec<(String, String)>,
}

pub struct ChildJob {
    pub gen: u32,
    pub hwnd: isize,
    pub path: String,
    pub show_hidden: bool,
    pub recent_folder: String,
    pub favs: Vec<String>,
    pub emblems: Vec<(String, u16)>,
    pub sort_col: SortCol,
    pub sort_asc: bool,
    pub group_by: GroupBy,
}

pub struct ChildResult {
    pub gen: u32,
    pub path: String,
    pub entries: Vec<Entry>,
    pub already_sorted: bool,
}

struct ComGuard;
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub fn emblem_for_slice(emblems: &[(String, u16)], path: &str) -> u16 {
    emblems.iter().find(|(p, _)| same_path(p, path)).map(|x| x.1).unwrap_or(0)
}

pub fn is_unc(path: &str) -> bool {
    path.starts_with(r"\\") && !path.starts_with(r"\\?\")
}

pub fn is_network_path(path: &str) -> bool {
    if is_unc(path) {
        return true;
    }
    if path.len() >= 2 && path.as_bytes()[1] == b':' {
        let root = format!("{}:\\", &path[..1]);
        let rw = wz(&root);
        let t = unsafe { GetDriveTypeW(pc(&rw)) };
        return t == 4; // DRIVE_REMOTE
    }
    false
}

fn unc_server(path: &str) -> Option<String> {
    if !is_unc(path) {
        return None;
    }
    let s = path.trim_start_matches('\\');
    let host = s.split('\\').next()?.trim();
    if host.is_empty() { None } else { Some(host.to_string()) }
}

static SMB_CACHE: Mutex<Option<HashMap<String, (Instant, bool)>>> = Mutex::new(None);

/// Sonda rápida TCP/445 (2 s) para compartilhamentos SMB offline não travarem por 21 s no timeout do Windows.
pub fn smb_reachable(path: &str) -> bool {
    let Some(host) = unc_server(path) else { return true };
    let key = host.to_lowercase();
    {
        let mut g = SMB_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let m = g.get_or_insert_with(HashMap::new);
        if let Some((at, ok)) = m.get(&key) {
            let ttl = if *ok { Duration::from_secs(30) } else { Duration::from_secs(10) };
            if at.elapsed() < ttl {
                return *ok;
            }
        }
    }
    let ok = match (host.as_str(), 445u16).to_socket_addrs() {
        Ok(addrs) => {
            let mut connected = false;
            for addr in addrs {
                if TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_ok() {
                    connected = true;
                    break;
                }
            }
            connected
        }
        Err(_) => false,
    };
    let mut g = SMB_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(HashMap::new).insert(key, (Instant::now(), ok));
    ok
}

fn ft(f: &FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

pub fn entry_from_find_data(
    folder: &str,
    fd: &WIN32_FIND_DATAW,
    show_hidden: bool,
    emblems: &[(String, u16)],
    localize: bool,
) -> Option<Entry> {
    let name = from_w(&fd.cFileName);
    let at = fd.dwFileAttributes;
    let hidden = is_hidden_entry(at, &name);
    let skip = name == "." || name == ".." || if !show_hidden { hidden } else { is_protected_system(at) };
    if skip {
        return None;
    }
    let mut e = Entry {
        path: join(folder, &name),
        placeholder_nuvem: at & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && crate::nuvem::tag_cloud(fd.dwReserved0),
        dir: at & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
        hidden,
        mtime: ft(&fd.ftLastWriteTime),
        size: (fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64,
        ctime: ft(&fd.ftCreationTime),
        label: name.clone(),
        name,
        ..Default::default()
    };
    strip_lnk(&mut e);
    if e.dir {
        e.emblem = emblem_for_slice(emblems, &e.path);
        if localize
            && at & (FILE_ATTRIBUTE_READONLY.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0
            && std::path::Path::new(&join(&e.path, "desktop.ini")).exists()
        {
            let nome = sh_display_name(&e.path);
            if !nome.is_empty() && nome != e.path {
                e.label = nome;
            }
        }
    }
    Some(e)
}

pub fn ler_recentes_with(favs: &[String], recent_folder: &str, emblems: &[(String, u16)]) -> Vec<Entry> {
    let prof = std::env::var("USERPROFILE").unwrap_or_default().to_lowercase();
    let fora: Vec<String> = favs
        .iter()
        .filter(|p| {
            let l = p.to_lowercase();
            !p.is_empty()
                && !same_path(p, recent_folder)
                && !(l.starts_with(&prof) && !prof.is_empty())
                && std::path::Path::new(p).is_dir()
                && l.len() > 3
        })
        .cloned()
        .collect();
    let mut out: Vec<Entry> = crate::search::recentes(&fora, 300)
        .iter()
        .filter_map(|p| entry_from_path_with(p, emblems))
        .filter(|e| !e.dir)
        .collect();
    out.sort_by(|a_, b| b.mtime.cmp(&a_.mtime));
    out
}

pub fn entry_from_path_with(p: &str, emblems: &[(String, u16)]) -> Option<Entry> {
    let md = std::fs::metadata(p).ok()?;
    let mut entry = entry_from_metadata(p, &md, emblems);
    entry.tags = crate::tags::read(p);
    Some(entry)
}

pub fn search_entry(p: &str, md: &std::fs::Metadata, emblems: &[(String, u16)], show_hidden: bool) -> Option<Entry> {
    use std::os::windows::fs::MetadataExt;
    let attributes = md.file_attributes();
    if is_protected_system(attributes) || (!show_hidden && is_hidden_entry(attributes, &file_name(p))) {
        return None;
    }
    Some(entry_from_metadata(p, md, emblems))
}
fn entry_from_metadata(p: &str, md: &std::fs::Metadata, emblems: &[(String, u16)]) -> Entry {
    use std::os::windows::fs::MetadataExt;
    let drive_type = if is_drive_root(p) {
        unsafe { GetDriveTypeW(pc(&wz(p))) }
    } else {
        0
    };
    let name = file_name(p);
    let hidden = drive_type == 0 && is_hidden_entry(md.file_attributes(), &name);
    let mut e = Entry {
        path: p.into(),
        name,
        dir: md.is_dir(),
        hidden,
        drive_type,
        mtime: md.last_write_time(),
        size: md.file_size(),
        ctime: md.creation_time(),
        ..Default::default()
    };
    e.label = e.name.clone();
    strip_lnk(&mut e);
    if e.dir {
        e.emblem = emblem_for_slice(emblems, &e.path);
    }
    e
}

pub fn read_entries_sync(folder: &str, show_hidden: bool, recent_folder: &str, favs: &[String], emblems: &[(String, u16)]) -> Vec<Entry> {
    if !folder.is_empty() && same_path(folder, recent_folder) {
        return ler_recentes_with(favs, recent_folder, emblems);
    }
    let mut out = Vec::new();
    let localize = !is_network_path(folder);
    unsafe {
        let pat = wz(&join(folder, "*"));
        let mut fd = WIN32_FIND_DATAW::default();
        if let Ok(f) = FindFirstFileExW(pc(&pat), FindExInfoBasic, &mut fd as *mut _ as *mut c_void, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) {
            loop {
                if let Some(e) = entry_from_find_data(folder, &fd, show_hidden, emblems, localize) {
                    out.push(e);
                }
                if FindNextFileW(f, &mut fd).is_err() {
                    break;
                }
            }
            let _ = FindClose(f);
        }
    }
    out
}

fn post_msg<T>(hwnd: isize, msg: u32, wparam: usize, payload: T) {
    let raw = Box::into_raw(Box::new(payload));
    unsafe {
        if PostMessageW(HWND(hwnd as *mut c_void), msg, WPARAM(wparam), LPARAM(raw as isize)).is_err() {
            drop(Box::from_raw(raw));
        }
    }
}

fn post(hwnd: isize, gen: u32, res: ListResult) {
    post_msg(hwnd, crate::WM_APP_LIST, gen as usize, res);
}

fn attrs_raw(p: &str) -> Option<u32> {
    let w_ = wz(p);
    let a = unsafe { GetFileAttributesW(pc(&w_)) };
    if a == u32::MAX { None } else { Some(a) }
}

fn sort_off_thread(entries: Vec<Entry>, group_by: GroupBy, sort_col: SortCol, sort_asc: bool, computer: bool) -> (Vec<Entry>, bool) {
    if sort_col != SortCol::Kind {
        let empty = HashMap::new();
        let sorted = sort_entries_with(entries, group_by, sort_col, sort_asc, computer, &empty);
        (sorted, true)
    } else {
        (entries, false)
    }
}

fn try_sort_off_thread(entries: Vec<Entry>, job: &ListJob) -> (Vec<Entry>, bool) {
    sort_off_thread(entries, job.group_by, job.sort_col, job.sort_asc, false)
}

/// foto --exemplo: o espaço livre mostrado na barra de status
pub const EXEMPLO_LIVRE: u64 = 412_600_000_000;

fn folder_free_bytes(folder: &str) -> Option<u64> {
    if crate::foto_exemplo() {
        return Some(EXEMPLO_LIVRE); // foto --exemplo: o espaço livre de exemplo, não o do disco da pessoa
    }
    let fw = wz(folder);
    let mut fr = 0u64;
    unsafe { GetDiskFreeSpaceExW(pc(&fw), Some(&mut fr), None, None).is_ok().then_some(fr) }
}

/// Enumera `folder` de forma síncrona ou em lotes (para testes e worker).
pub fn enumerate_stream(
    folder: &str,
    show_hidden: bool,
    emblems: &[(String, u16)],
    first_batch: usize,
    next_batch: usize,
    cancelled: &dyn Fn() -> bool,
    on_batch: &mut dyn FnMut(Vec<Entry>, bool, bool),
) -> Result<usize, u32> {
    let localize = !is_network_path(folder);
    let mut total = 0usize;
    let mut batch = Vec::with_capacity(first_batch.min(4096));
    let mut first = true;
    unsafe {
        let pat = wz(&join(folder, "*"));
        let mut fd = WIN32_FIND_DATAW::default();
        let f = match FindFirstFileExW(pc(&pat), FindExInfoBasic, &mut fd as *mut _ as *mut c_void, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) {
            Ok(h) => h,
            Err(_) => {
                let err = GetLastError();
                if err == ERROR_FILE_NOT_FOUND {
                    on_batch(Vec::new(), true, true);
                    return Ok(0);
                }
                return Err(err.0);
            }
        };
        let mut seen = 0usize;
        loop {
            seen += 1;
            if seen & 511 == 0 && cancelled() {
                let _ = FindClose(f);
                return Err(ERROR_CANCELLED.0);
            }
            if let Some(e) = entry_from_find_data(folder, &fd, show_hidden, emblems, localize) {
                batch.push(e);
                let limit = if first { first_batch } else { next_batch };
                if limit > 0 && batch.len() >= limit {
                    total += batch.len();
                    let send = std::mem::replace(&mut batch, Vec::with_capacity(next_batch.min(4096)));
                    on_batch(send, first, false);
                    first = false;
                    if cancelled() {
                        let _ = FindClose(f);
                        return Err(ERROR_CANCELLED.0);
                    }
                }
            }
            if let Err(error) = FindNextFileW(f, &mut fd) {
                if error.code() != comum::windows::core::HRESULT::from_win32(ERROR_NO_MORE_FILES.0) {
                    let _ = FindClose(f);
                    return Err(error.code().0 as u32);
                }
                break;
            }
        }
        let _ = FindClose(f);
    }
    total += batch.len();
    on_batch(batch, first, true);
    Ok(total)
}

/// Inicia a listagem assíncrona em thread de fundo e devolve a geração atribuída.
pub fn start_list(mut job: ListJob) -> std::io::Result<u32> {
    let gen = cancel();
    job.gen = gen;
    std::thread::Builder::new()
        .name("finder-list".into())
        .spawn(move || run_job(job))?;
    Ok(gen)
}

fn run_job(job: ListJob) {
    let _com = unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        hr.is_ok().then_some(ComGuard)
    };
    let t0 = Instant::now();
    let is_cur = || LIST_GEN.load(Ordering::Relaxed) == job.gen;
    if !is_cur() {
        return;
    }
    if let Some(unc) = network_unc_for(&job.folder) {
        if !smb_reachable(&unc) {
            if is_cur() {
                post(
                    job.hwnd,
                    job.gen,
                    ListResult::Error {
                        gen: job.gen,
                        folder: job.folder,
                        is_reload: job.is_reload,
                        silent: job.silent,
                    },
                );
            }
            return;
        }
    }
    let mut a_ = attrs_raw(&job.folder);
    // volume bloqueado pelo BitLocker: não espera 1,5 s tentando ler; pede o desbloqueio nativo do Windows
    if a_.is_none() && !is_network_path(&job.folder) {
        if let Some(root) = comum::bitlocker::drive_root(&job.folder) {
            if comum::bitlocker::is_drive_root_path(&job.folder) && comum::bitlocker::is_locked(&root) {
                if is_cur() {
                    post(
                        job.hwnd,
                        job.gen,
                        ListResult::BitLockerLocked {
                            gen: job.gen,
                            folder: root,
                            is_reload: job.is_reload,
                            silent: job.silent,
                        },
                    );
                }
                return;
            }
        }
    }
    // raiz de unidade local recém-conectada: tenta por até ~1,5 s fora da thread da interface
    if a_.is_none() && !is_network_path(&job.folder) && job.folder.len() <= 3 && job.folder.len() >= 2 && job.folder.as_bytes()[1] == b':' {
        let root = format!("{}\\", &job.folder[..2]);
        for _ in 0..6 {
            if !is_cur() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
            a_ = attrs_raw(&root);
            if a_.is_some() {
                break;
            }
        }
    }
    if !is_cur() {
        return;
    }
    if a_.map(|a| a & FILE_ATTRIBUTE_DIRECTORY.0 == 0).unwrap_or(true) {
        post(
            job.hwnd,
            job.gen,
            ListResult::Error {
                gen: job.gen,
                folder: job.folder,
                is_reload: job.is_reload,
                silent: job.silent,
            },
        );
        return;
    }

    let free_bytes = folder_free_bytes(&job.folder);

    if !job.folder.is_empty() && same_path(&job.folder, &job.recent_folder) {
        let entries = ler_recentes_with(&job.favs, &job.recent_folder, &job.emblems);
        if is_cur() {
            let (entries, already_sorted) = if matches!(job.sort_col, SortCol::Date | SortCol::Name) && job.group_by == GroupBy::None {
                (entries, job.sort_col == SortCol::Date && !job.sort_asc)
            } else {
                try_sort_off_thread(entries, &job)
            };
            post(
                job.hwnd,
                job.gen,
                ListResult::Batch {
                    gen: job.gen,
                    folder: job.folder,
                    entries,
                    first: true,
                    done: true,
                    replace: true,
                    is_reload: job.is_reload,
                    silent: job.silent,
                    elapsed_ms: t0.elapsed().as_millis() as i32,
                    already_sorted,
                    free_bytes,
                },
            );
        }
        return;
    }

    let first_limit = if job.is_reload { 0 } else { 1024 };
    // Preserve fast first paint, then sort the accumulated rows once off-thread when enumeration completes (F03).
    let next_limit = 0;
    let mut streamed = false;
    let mut all_entries: Vec<Entry> = Vec::new();
    let res = enumerate_stream(
        &job.folder,
        job.show_hidden,
        &job.emblems,
        first_limit,
        next_limit,
        &|| !is_cur(),
        &mut |entries, first, done| {
            if !is_cur() {
                return;
            }
            if !done {
                streamed = true;
            }
            let (entries, replace, already_sorted) = if first && done && !streamed {
                let (sorted, already_sorted) = try_sort_off_thread(entries, &job);
                (sorted, true, already_sorted)
            } else if first && !done {
                all_entries.extend(entries.iter().cloned());
                let (head, already_sorted) = try_sort_off_thread(entries, &job);
                (head, true, already_sorted)
            } else if streamed && done {
                all_entries.extend(entries);
                let (sorted, already_sorted) = try_sort_off_thread(std::mem::take(&mut all_entries), &job);
                (sorted, true, already_sorted)
            } else {
                all_entries.extend(entries.iter().cloned());
                (entries, false, false)
            };
            post(
                job.hwnd,
                job.gen,
                ListResult::Batch {
                    gen: job.gen,
                    folder: job.folder.clone(),
                    entries,
                    first,
                    done,
                    replace,
                    is_reload: job.is_reload,
                    silent: job.silent,
                    elapsed_ms: t0.elapsed().as_millis() as i32,
                    already_sorted,
                    free_bytes: if first || done { free_bytes } else { None },
                },
            );
        },
    );
    if let Err(code) = res {
        if code != ERROR_CANCELLED.0 && is_cur() {
            post(
                job.hwnd,
                job.gen,
                ListResult::Error {
                    gen: job.gen,
                    folder: job.folder,
                    is_reload: job.is_reload,
                    silent: job.silent,
                },
            );
        }
    }
}

static DRIVE_INFLIGHT: Mutex<Option<HashMap<String, (bool, Option<Instant>)>>> = Mutex::new(None);

pub fn normalize_drive_root(path: &str) -> Option<String> {
    let b = path.as_bytes();
    if b.len() < 2 || b[1] != b':' || !b[0].is_ascii_alphabetic() {
        return None;
    }
    if b.len() == 2 || (b.len() == 3 && (b[2] == b'\\' || b[2] == b'/')) {
        return Some(format!("{}:\\", (b[0] as char).to_ascii_uppercase()));
    }
    None
}

pub fn drive_prefix_root(path: &str) -> Option<String> {
    let b = path.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        Some(format!("{}:\\", (b[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

pub fn try_begin_drive_probe(root_up: &str, force: bool) -> bool {
    let mut g = DRIVE_INFLIGHT.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if let Some((in_flight, last_done)) = m.get(root_up) {
        if *in_flight {
            return false;
        }
        if !force {
            if let Some(at) = last_done {
                if at.elapsed() < Duration::from_secs(10) {
                    return false;
                }
            }
        }
    }
    m.insert(root_up.to_string(), (true, None));
    true
}

pub fn finish_drive_probe(root_up: &str) {
    let mut g = DRIVE_INFLIGHT.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    m.insert(root_up.to_string(), (false, Some(Instant::now())));
}

struct DriveProbeGuard(String);
impl Drop for DriveProbeGuard {
    fn drop(&mut self) {
        finish_drive_probe(&self.0);
    }
}

fn mapped_drive_unc(letter: char) -> Option<String> {
    let sub = wz(&format!("Network\\{}", letter.to_ascii_uppercase()));
    let val = wz("RemotePath");
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, pc(&sub), 0, KEY_READ, &mut k).is_err() {
            return None;
        }
        let mut tipo = REG_VALUE_TYPE::default();
        let mut tam = 0u32;
        let ok = RegQueryValueExW(k, pc(&val), None, Some(&mut tipo), None, Some(&mut tam)).is_ok() && tam >= 2;
        let mut out = None;
        if ok {
            let mut buf = vec![0u8; tam as usize];
            if RegQueryValueExW(k, pc(&val), None, Some(&mut tipo), Some(buf.as_mut_ptr()), Some(&mut tam)).is_ok() {
                let len = (tam as usize).min(buf.len());
                let wide: Vec<u16> = buf[..len].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let s_ = from_w(&wide);
                if s_.starts_with("\\\\") {
                    out = Some(s_);
                }
            }
        }
        let _ = RegCloseKey(k);
        out
    }
}

pub fn network_unc_for(path: &str) -> Option<String> {
    if is_unc(path) {
        return Some(path.to_string());
    }
    if let Some(root) = drive_prefix_root(path) {
        let rw = wz(&root);
        if unsafe { GetDriveTypeW(pc(&rw)) } == 4 {
            return mapped_drive_unc(root.as_bytes()[0] as char);
        }
    }
    None
}

/// Sonda metadados de uma unidade em thread isolada para que 1 unidade de rede/USB travada nunca congele a UI.
pub fn request_drive_probe(hwnd: HWND, root: &str, force: bool) {
    if hwnd.0.is_null() {
        return;
    }
    let Some(root_up) = normalize_drive_root(root) else { return };
    if !try_begin_drive_probe(&root_up, force) {
        return;
    }
    let guard = DriveProbeGuard(root_up.clone());
    let h = hwnd.0 as isize;
    let letter = root_up.as_bytes()[0] as char;
    let _ = std::thread::Builder::new()
        .name(format!("finder-drive-{letter}"))
        .spawn(move || {
            let _guard = guard;
            let _com = unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                hr.is_ok().then_some(ComGuard)
            };
            let rw = wz(&root_up);
            let drive_type = unsafe { GetDriveTypeW(pc(&rw)) };
            if drive_type == 4 {
                if let Some(unc) = mapped_drive_unc(letter) {
                    if !smb_reachable(&unc) {
                        let meta = DriveMeta {
                            drive_type,
                            exists: false,
                            label: root_up.clone(),
                            free_bytes: 0,
                            total_bytes: 0,
                            mtime: 0,
                            ctime: 0,
                            probed_at_ms: unsafe { GetTickCount() },
                        };
                        post_msg(h, crate::WM_APP_DRIVE, 0, DriveProbeResult { root: root_up, meta });
                        return;
                    }
                }
            }
            let md = std::fs::metadata(&root_up);
            let bitlocker_locked = matches!(
                &md,
                Err(e) if e.raw_os_error().map(|c| comum::bitlocker::is_locked_code(c as u32)).unwrap_or(false)
            ) || (md.is_err() && comum::bitlocker::is_locked(&root_up));
            let md = md.ok();
            let exists = md.is_some() || bitlocker_locked;
            let (mtime, ctime) = if let Some(ref m) = md {
                use std::os::windows::fs::MetadataExt;
                (m.last_write_time(), m.creation_time())
            } else {
                (0, 0)
            };
            let label = if exists {
                let n = sh_display_name(&root_up);
                if n.is_empty() { root_up.clone() } else { n }
            } else {
                root_up.clone()
            };
            let (mut free_bytes, mut total_bytes) = (0u64, 0u64);
            if exists && !bitlocker_locked && (drive_type == 2 || drive_type == 3) {
                unsafe {
                    if GetDiskFreeSpaceExW(pc(&rw), Some(&mut free_bytes), Some(&mut total_bytes), None).is_err() {
                        free_bytes = 0;
                        total_bytes = 0;
                    }
                }
            }
            let meta = DriveMeta {
                drive_type,
                exists,
                label,
                free_bytes,
                total_bytes,
                mtime,
                ctime,
                probed_at_ms: unsafe { GetTickCount() },
            };
            post_msg(h, crate::WM_APP_DRIVE, 0, DriveProbeResult { root: root_up, meta });
        });
}

/// Carrega Lixeira, "Buscar por", etiquetas ou dispositivos portáteis (Este Computador) fora da thread da UI.
pub fn start_tag_view(mut job: TagViewJob) -> u32 {
    let gen = cancel_tag_view();
    job.gen = gen;
    let _ = std::thread::Builder::new()
        .name("finder-tagview".into())
        .spawn(move || {
            let _com = unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                hr.is_ok().then_some(ComGuard)
            };
            let is_cur = || TAG_GEN.load(Ordering::Relaxed) == job.gen;
            if !is_cur() {
                return;
            }
            let tv = job.tag_view;
            if tv == VIEW_COMPUTER {
                let entries = crate::vistas::list_portable_devices(&|| !is_cur());
                if is_cur() {
                    post_msg(job.hwnd, crate::WM_APP_TAGVIEW, job.gen as usize, TagViewResult::ComputerPortables { gen: job.gen, entries });
                }
                return;
            }
            if tv == VIEW_TRASH {
                let entries = crate::pasta::load_trash_entries(&job.emblems, &|| !is_cur());
                if !is_cur() {
                    return;
                }
                let (entries, already_sorted) = if job.sort_col == SortCol::Date && !job.sort_asc && job.group_by == GroupBy::None {
                    (entries, true)
                } else {
                    sort_off_thread(entries, job.group_by, job.sort_col, job.sort_asc, false)
                };
                if is_cur() {
                    post_msg(
                        job.hwnd,
                        crate::WM_APP_TAGVIEW,
                        job.gen as usize,
                        TagViewResult::Entries {
                            gen: job.gen,
                            tag_view: tv,
                            entries,
                            is_refresh: job.is_refresh,
                            tag_reconcile: Vec::new(),
                            already_sorted,
                        },
                    );
                }
                return;
            }
            if (VIEW_SMART..VIEW_SMART + 6).contains(&tv) {
                let mut entries = Vec::new();
                crate::search::smart(tv - VIEW_SMART, 400, &mut |p: &str| {
                    if !is_cur() {
                        return false;
                    }
                    if let Some(e) = entry_from_path_with(p, &job.emblems) {
                        entries.push(e);
                    }
                    true
                });
                if !is_cur() {
                    return;
                }
                let (entries, already_sorted) = sort_off_thread(entries, job.group_by, job.sort_col, job.sort_asc, false);
                if is_cur() {
                    post_msg(
                        job.hwnd,
                        crate::WM_APP_TAGVIEW,
                        job.gen as usize,
                        TagViewResult::Entries {
                            gen: job.gen,
                            tag_view: tv,
                            entries,
                            is_refresh: job.is_refresh,
                            tag_reconcile: Vec::new(),
                            already_sorted,
                        },
                    );
                }
                return;
            }
            if tv >= 0 && (tv as usize) < crate::tags::COUNT {
                let snap = std::mem::take(&mut job.tag_snapshot);
                let (paths, updates) = crate::tags::verify_tagged_snapshot(tv as usize, snap, &|| !is_cur());
                if !is_cur() {
                    return;
                }
                let mut entries = Vec::with_capacity(paths.len());
                for p in paths {
                    if !is_cur() {
                        return;
                    }
                    if let Some(e) = entry_from_path_with(&p, &job.emblems) {
                        entries.push(e);
                    }
                }
                if !is_cur() {
                    return;
                }
                let (entries, already_sorted) = sort_off_thread(entries, job.group_by, job.sort_col, job.sort_asc, false);
                if is_cur() {
                    post_msg(
                        job.hwnd,
                        crate::WM_APP_TAGVIEW,
                        job.gen as usize,
                        TagViewResult::Entries {
                            gen: job.gen,
                            tag_view: tv,
                            entries,
                            is_refresh: job.is_refresh,
                            tag_reconcile: updates,
                            already_sorted,
                        },
                    );
                }
            }
        });
    gen
}

fn sidebar_drive_letters(mask: u32, hidden: impl Fn(char) -> bool) -> impl Iterator<Item = char> {
    (0..26u8)
        .filter(move |&d| mask & (1u32 << d) != 0)
        .map(|d| (b'A' + d) as char)
        .filter(move |&letter| !hidden(letter))
}

/// Atualiza nuvem, atalhos de rede e sondas por unidade para a barra lateral fora da thread da UI.
pub fn start_sidebar_refresh(hwnd: HWND) -> u32 {
    let gen = cancel_sidebar();
    if hwnd.0.is_null() {
        return gen;
    }
    let mask = unsafe { GetLogicalDrives() };
    for letter in sidebar_drive_letters(mask, is_drive_hidden) {
        let root = format!("{letter}:\\");
        let rw = wz(&root);
        let t = unsafe { GetDriveTypeW(pc(&rw)) };
        if t == 2 || t == 3 || t == 4 {
            request_drive_probe(hwnd, &root, false);
        }
    }
    let h = hwnd.0 as isize;
    let _ = std::thread::Builder::new()
        .name("finder-sidebar".into())
        .spawn(move || {
            let _com = unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                hr.is_ok().then_some(ComGuard)
            };
            if SIDE_GEN.load(Ordering::Relaxed) != gen {
                return;
            }
            let clouds = crate::lateral::pastas_nuvem();
            if SIDE_GEN.load(Ordering::Relaxed) != gen {
                return;
            }
            let net_hood = crate::lateral::read_nethood_links();
            if SIDE_GEN.load(Ordering::Relaxed) != gen {
                return;
            }
            post_msg(h, crate::WM_APP_SIDEBAR, gen as usize, SidebarResult { gen, clouds, net_hood });
        });
    gen
}

/// Lista a coluna da direita (modo Colunas / contagem no Quick Look) fora da thread da UI.
pub fn start_child_list(mut job: ChildJob) -> u32 {
    let gen = cancel_child();
    job.gen = gen;
    let _ = std::thread::Builder::new()
        .name("finder-child".into())
        .spawn(move || {
            let _com = unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                hr.is_ok().then_some(ComGuard)
            };
            let is_cur = || CHILD_GEN.load(Ordering::Relaxed) == job.gen;
            if !is_cur() {
                return;
            }
            if let Some(unc) = network_unc_for(&job.path) {
                if !smb_reachable(&unc) {
                    if is_cur() {
                        post_msg(
                            job.hwnd,
                            crate::WM_APP_CHILD,
                            job.gen as usize,
                            ChildResult { gen: job.gen, path: job.path, entries: Vec::new(), already_sorted: true },
                        );
                    }
                    return;
                }
            }
            let mut entries = if !job.path.is_empty() && same_path(&job.path, &job.recent_folder) {
                ler_recentes_with(&job.favs, &job.recent_folder, &job.emblems)
            } else {
                let mut collected = Vec::new();
                let _ = enumerate_stream(&job.path, job.show_hidden, &job.emblems, 0, 0, &|| !is_cur(), &mut |batch, _, _| {
                    collected.extend(batch);
                });
                collected
            };
            if !is_cur() {
                return;
            }
            let (sorted, already_sorted) = sort_off_thread(std::mem::take(&mut entries), job.group_by, job.sort_col, job.sort_asc, false);
            if is_cur() {
                post_msg(
                    job.hwnd,
                    crate::WM_APP_CHILD,
                    job.gen as usize,
                    ChildResult { gen: job.gen, path: job.path, entries: sorted, already_sorted },
                );
            }
        });
    gen
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn enumerate_stream_lists_5000_files_and_cancels() {
        let dir = std::env::temp_dir().join(format!("wacos_list_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..5000 {
            let p = dir.join(format!("item_{i:04}.txt"));
            std::fs::File::create(&p).unwrap();
        }
        let dir_s = dir.to_string_lossy().to_string();
        let mut got = 0usize;
        let mut batches = 0usize;
        let mut saw_done = false;
        let r = enumerate_stream(&dir_s, false, &[], 1024, 2048, &|| false, &mut |entries, first, done| {
            assert_eq!(batches == 0, first);
            batches += 1;
            got += entries.len();
            if done {
                saw_done = true;
            }
        });
        assert_eq!(r, Ok(5000));
        assert_eq!(got, 5000);
        assert!(batches >= 2);
        assert!(saw_done);

        // cancellation stops early
        let cancel_flag = AtomicBool::new(false);
        let mut got2 = 0usize;
        let r2 = enumerate_stream(&dir_s, false, &[], 1024, 1024, &|| cancel_flag.load(Ordering::Relaxed), &mut |entries, _, _| {
            got2 += entries.len();
            cancel_flag.store(true, Ordering::Relaxed);
        });
        assert_eq!(r2, Err(ERROR_CANCELLED.0));
        assert_eq!(got2, 1024);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_and_dedup_drive_probes() {
        assert_eq!(normalize_drive_root("c:"), Some("C:\\".to_string()));
        assert_eq!(normalize_drive_root("c:\\"), Some("C:\\".to_string()));
        assert_eq!(normalize_drive_root("d:/"), Some("D:\\".to_string()));
        assert_eq!(normalize_drive_root("C:\\Windows"), None);
        assert_eq!(drive_prefix_root("d:\\Games\\Test"), Some("D:\\".to_string()));

        let root = "Q:\\";
        finish_drive_probe(root);
        assert!(try_begin_drive_probe(root, true));
        assert!(!try_begin_drive_probe(root, false));
        assert!(!try_begin_drive_probe(root, true));
        finish_drive_probe(root);
        assert!(!try_begin_drive_probe(root, false));
        assert!(try_begin_drive_probe(root, true));
        finish_drive_probe(root);
    }

    #[test]
    fn async_generation_counters_are_monotonic() {
        let t1 = cancel_tag_view();
        let t2 = cancel_tag_view();
        assert!(t2 > t1);
        let s1 = cancel_sidebar();
        let s2 = cancel_sidebar();
        assert!(s2 > s1);
        let c1 = cancel_child();
        let c2 = cancel_child();
        assert!(c2 > c1);
    }

    #[test]
    fn network_unc_for_handles_unc_and_local_paths() {
        assert_eq!(network_unc_for("\\\\192.168.208.131\\PublicShare"), Some("\\\\192.168.208.131\\PublicShare".to_string()));
        assert_eq!(network_unc_for("C:\\Windows"), None);
    }

    #[test]
    fn sidebar_drive_letters_and_drive_root_metadata_respect_policy() {
        let letters: String = sidebar_drive_letters((1 << 2) | (1 << 3) | (1 << 25), |c| c == 'D').collect();
        assert_eq!(letters, "CZ");
        if let Some(sys_drive) = std::env::var_os("SystemDrive") {
            let root = format!("{}\\", sys_drive.to_string_lossy());
            if let Ok(md) = std::fs::metadata(&root) {
                let entry = entry_from_metadata(&root, &md, &[]);
                assert_ne!(entry.drive_type, 0);
                assert!(!entry.hidden);
            }
        }
    }
}
