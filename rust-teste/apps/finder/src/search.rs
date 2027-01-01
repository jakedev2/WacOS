//! search.cpp: a busca. O índice do Spotlight do Shell (%APPDATA%\Shell\indice.db, src\shell\indice.cpp: nomes de tudo
//! na pasta do usuário e nos discos) e a varredura simples pelo nome para o que ele não cobre.
//! O índice do Windows Search (o "Spotlight" do Windows) entra por ADO, como no C++: lá pelo #import do msado15.dll,
//! aqui pela automação (IDispatch) do mesmo ADODB.Connection. Sem o índice (serviço parado), `index` devolve -1 e o
//! "Buscar por" do Leopard (`smart`) usa as datas e as extensões guardadas no índice do Shell.
use std::collections::VecDeque;
use std::fs::{Metadata, ReadDir};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex};

use comum::ado::{consulta, like_escape};
use comum::windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use comum::windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetLogicalDrives, FILE_ATTRIBUTE_REPARSE_POINT,
};
use comum::windows::Win32::System::Time::{
    FileTimeToSystemTime, SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime,
};
use comum::{pc, wz};

use crate::base::Entry;
use crate::pasta::{is_hidden_entry, is_protected_system};

#[derive(Clone, Copy)]
enum Compare {
    Equal,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

impl Compare {
    fn parse(value: &str) -> (Self, &str) {
        for (prefix, op) in [
            ("<=", Self::LessEqual),
            (">=", Self::GreaterEqual),
            ("<", Self::Less),
            (">", Self::Greater),
            ("=", Self::Equal),
        ] {
            if let Some(rest) = value.strip_prefix(prefix) {
                return (op, rest);
            }
        }
        (Self::Equal, value)
    }

    fn matches(self, actual: u64, expected: u64) -> bool {
        match self {
            Self::Equal => actual == expected,
            Self::Less => actual < expected,
            Self::LessEqual => actual <= expected,
            Self::Greater => actual > expected,
            Self::GreaterEqual => actual >= expected,
        }
    }
}

enum Filter {
    Extension(String),
    Size(Compare, u64),
    Modified(Compare, u64, u64),
    Fuzzy(String),
}

pub struct Query {
    terms: Vec<String>,
    filters: Vec<Filter>,
    literal_syntax: bool,
}

impl Query {
    pub fn literal_name(text: &str) -> Self {
        Self {
            terms: vec![text.to_lowercase()],
            filters: Vec::new(),
            literal_syntax: true,
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut query = Self {
            terms: Vec::new(),
            filters: Vec::new(),
            literal_syntax: false,
        };
        let mut start = 0;
        let mut quoted = false;
        for (index, ch) in text.char_indices() {
            if ch == '"' {
                quoted = !quoted;
            } else if ch.is_whitespace() && !quoted {
                query.add(&text[start..index], true);
                start = index + ch.len_utf8();
            }
        }
        query.add(&text[start..], !quoted);
        query
    }

    fn add(&mut self, raw: &str, balanced: bool) {
        let unquoted = if balanced {
            raw.replace('"', "")
        } else {
            raw.to_string()
        };
        if balanced && !raw.starts_with('"') {
            if let Some(filter) = parse_filter(&unquoted) {
                self.filters.push(filter);
                return;
            }
        }
        if !unquoted.is_empty() {
            self.literal_syntax |= !balanced || unquoted.contains(':');
            self.terms.push(unquoted.to_lowercase());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.filters.is_empty()
    }

    pub fn is_plain(&self) -> bool {
        self.filters.is_empty() && !self.literal_syntax
    }

    pub fn index_text(&self) -> String {
        self.terms.join(" ")
    }

    pub fn matches(&self, entry: &Entry, allow_content: bool) -> bool {
        ((allow_content && self.is_plain()) || self.matches_name(&entry.name, entry.dir))
            && self.filters.iter().all(|filter| match filter {
                Filter::Extension(_) | Filter::Fuzzy(_) => true,
                Filter::Size(op, size) => !entry.dir && op.matches(entry.size, *size),
                Filter::Modified(op, start, end) => match op {
                    Compare::Equal => (*start..*end).contains(&entry.mtime),
                    Compare::Less => entry.mtime < *start,
                    Compare::LessEqual => entry.mtime < *end,
                    Compare::Greater => entry.mtime >= *end,
                    Compare::GreaterEqual => entry.mtime >= *start,
                },
            })
    }

    fn matches_name(&self, name: &str, dir: bool) -> bool {
        let name = name.to_lowercase();
        self.terms.iter().all(|term| name.contains(term))
            && self.filters.iter().all(|filter| match filter {
                Filter::Extension(ext) => {
                    !dir && Path::new(&name)
                        .extension()
                        .is_some_and(|value| value == ext.as_str())
                }
                Filter::Fuzzy(term) => {
                    let mut name_chars = name.chars();
                    term.chars()
                        .all(|ch| name_chars.any(|name_ch| ch == name_ch))
                }
                Filter::Modified(..) | Filter::Size(..) => true,
            })
    }

    pub fn everything_text(&self, folder: &str) -> Option<String> {
        // Limit translation to literal terms and documented predicates. Finder still validates every hit.
        let mut parts = Vec::new();
        if !folder.is_empty() {
            parts.push(format!("\"{}\\\"", folder.trim_end_matches('\\')));
        }
        for term in &self.terms {
            if term
                .chars()
                .all(|ch| ch.is_alphanumeric() || " ._-".contains(ch))
            {
                parts.push(format!("\"{term}\""));
            }
        }
        for filter in &self.filters {
            match filter {
                Filter::Extension(ext) if ext.chars().all(char::is_alphanumeric) => {
                    parts.push(format!("ext:{ext}"))
                }
                Filter::Size(op, size) => {
                    let op = match op {
                        Compare::Equal => "=",
                        Compare::Less => "<",
                        Compare::LessEqual => "<=",
                        Compare::Greater => ">",
                        Compare::GreaterEqual => ">=",
                    };
                    parts.push(format!("size:{op}{size}"));
                }
                Filter::Extension(_) | Filter::Modified(..) | Filter::Fuzzy(_) => {}
            }
        }
        (!parts.is_empty()).then(|| parts.join(" "))
    }
}

fn parse_filter(token: &str) -> Option<Filter> {
    let (key, value) = token.split_once(':')?;
    if value.is_empty() {
        return None;
    }
    match key.to_ascii_lowercase().as_str() {
        "ext" => {
            let ext = value.strip_prefix('.').unwrap_or(value);
            (!ext.is_empty()
                && ext
                    .chars()
                    .all(|ch| !ch.is_control() && !".<>:\"/\\|?*".contains(ch)))
            .then(|| Filter::Extension(ext.to_lowercase()))
        }
        "size" => {
            let (op, value) = Compare::parse(value);
            let digits = value.bytes().take_while(u8::is_ascii_digit).count();
            let amount: u64 = value[..digits].parse().ok()?;
            let unit = match value[digits..].to_ascii_lowercase().as_str() {
                "" | "b" => 1,
                "kib" => 1024,
                "mib" => 1024 * 1024,
                "gib" => 1024 * 1024 * 1024,
                _ => return None,
            };
            Some(Filter::Size(op, amount.checked_mul(unit)?))
        }
        "modified" => {
            let (op, value) = Compare::parse(value);
            let (start, end) = local_date_bounds(value)?;
            Some(Filter::Modified(op, start, end))
        }
        "fuzzy" => Some(Filter::Fuzzy(value.to_lowercase())),
        _ => None,
    }
}

fn local_date_bounds(date: &str) -> Option<(u64, u64)> {
    const DAY: u64 = 864_000_000_000;
    if date.len() != 10
        || !date.bytes().enumerate().all(|(index, ch)| {
            if index == 4 || index == 7 {
                ch == b'-'
            } else {
                ch.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let local = SYSTEMTIME {
        wYear: date[..4].parse().ok()?,
        wMonth: date[5..7].parse().ok()?,
        wDay: date[8..].parse().ok()?,
        ..Default::default()
    };
    // Advance the wall-clock date before converting each midnight independently across DST.
    let as_ticks = |time: &SYSTEMTIME| unsafe {
        let mut file = FILETIME::default();
        SystemTimeToFileTime(time, &mut file).ok()?;
        Some((u64::from(file.dwHighDateTime) << 32) | u64::from(file.dwLowDateTime))
    };
    let as_utc = |time: &SYSTEMTIME| unsafe {
        let mut utc = SYSTEMTIME::default();
        TzSpecificLocalTimeToSystemTime(None, time, &mut utc).ok()?;
        as_ticks(&utc)
    };
    let next_ticks = as_ticks(&local)?.checked_add(DAY)?;
    let next_file = FILETIME {
        dwLowDateTime: next_ticks as u32,
        dwHighDateTime: (next_ticks >> 32) as u32,
    };
    let mut next = SYSTEMTIME::default();
    unsafe { FileTimeToSystemTime(&next_file, &mut next).ok()? };
    Some((as_utc(&local)?, as_utc(&next)?))
}

pub fn path_key(path: &str) -> String {
    let path = path.replace('/', "\\").to_lowercase();
    let path = if let Some(unc) = path.strip_prefix(r"\\?\unc\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(&path).to_string()
    };
    path.trim_end_matches('\\').to_string()
}

pub fn in_scope(path: &str, folder_key: &str) -> bool {
    folder_key.is_empty()
        || path
            .strip_prefix(folder_key)
            .is_some_and(|tail| tail.starts_with('\\'))
}

fn fixed_walk_roots(drives: u32, hidden: impl Fn(char) -> bool, drive_type: impl Fn(&str) -> u32) -> Vec<PathBuf> {
    (0..26u8)
        .filter_map(|i| {
            if drives & (1u32 << i) == 0 {
                return None;
            }
            let letter = (b'A' + i) as char;
            if hidden(letter) {
                return None;
            }
            let root = format!("{letter}:\\");
            (drive_type(&root) == 3).then(|| PathBuf::from(root))
        })
        .collect()
}

pub fn walk_roots(folder: &str) -> Vec<PathBuf> {
    if !folder.is_empty() {
        return vec![PathBuf::from(folder)];
    }
    let drives = unsafe { GetLogicalDrives() };
    fixed_walk_roots(drives, crate::base::is_drive_hidden, |root| unsafe { GetDriveTypeW(pc(&wz(root))) }) // DRIVE_FIXED
}

const WALK_WORKERS: usize = 4;
const WALK_QUEUED_DIRS: usize = 64;

struct WalkQueue {
    dirs: VecDeque<PathBuf>,
    active: usize,
}

/// Keep a bounded shared frontier; each worker walks overflow directories locally.
pub fn walk_parallel(
    roots: Vec<PathBuf>,
    show_hidden: bool,
    query: &Query,
    alive: &(impl Fn() -> bool + Sync),
    mut on_path: impl FnMut(&str, Metadata) -> bool,
) {
    if roots.is_empty() || !alive() {
        return;
    }
    let queue = Mutex::new(WalkQueue {
        dirs: roots.into(),
        active: 0,
    });
    let changed = Condvar::new();
    let stopped = std::sync::atomic::AtomicBool::new(false);
    let running = || !stopped.load(std::sync::atomic::Ordering::Relaxed) && alive();
    let (send, recv) = mpsc::sync_channel(64);
    std::thread::scope(|scope| {
        let workers = std::thread::available_parallelism()
            .map_or(1, |count| count.get())
            .min(WALK_WORKERS);
        for _ in 0..workers {
            let send = send.clone();
            let (queue, changed, running) = (&queue, &changed, &running);
            scope.spawn(move || loop {
                let dir = {
                    let mut state = queue.lock().unwrap();
                    while running() && state.dirs.is_empty() && state.active != 0 {
                        state = changed.wait(state).unwrap();
                    }
                    if !running() {
                        return;
                    }
                    let Some(dir) = state.dirs.pop_front() else {
                        return;
                    };
                    state.active += 1;
                    dir
                };
                let mut share = |dir| {
                    let mut state = queue.lock().unwrap();
                    if state.dirs.len() < WALK_QUEUED_DIRS {
                        state.dirs.push_back(dir);
                        changed.notify_one();
                        None
                    } else {
                        Some(dir)
                    }
                };
                walk_dirs(dir, show_hidden, query, running, &mut share, &send);
                queue.lock().unwrap().active -= 1;
                changed.notify_all();
            });
        }
        drop(send);
        while running() {
            match recv.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok((path, md)) => {
                    if !on_path(&path, md) {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        // Wake idle workers and release any producer blocked on the bounded result channel.
        stopped.store(true, std::sync::atomic::Ordering::Relaxed);
        let state = queue.lock().unwrap();
        changed.notify_all();
        drop(state);
        drop(recv);
    });
}

fn walk_dirs(
    dir: PathBuf,
    show_hidden: bool,
    query: &Query,
    running: &impl Fn() -> bool,
    share: &mut impl FnMut(PathBuf) -> Option<PathBuf>,
    send: &mpsc::SyncSender<(String, Metadata)>,
) {
    let mut stack: Vec<ReadDir> = std::fs::read_dir(dir).into_iter().collect();
    while running() {
        let Some(children) = stack.last_mut() else {
            break;
        };
        let child = match children.next() {
            Some(Ok(child)) => child,
            Some(Err(_)) => continue,
            None => {
                stack.pop();
                continue;
            }
        };
        let Ok(md) = child.metadata() else { continue };
        let attributes = md.file_attributes();
        let name = child.file_name();
        let name = name.to_string_lossy();
        if is_protected_system(attributes) || (!show_hidden && is_hidden_entry(attributes, &name)) {
            continue;
        }
        let path = child.path();
        let descend = md.is_dir() && attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0;
        if query.matches_name(&name, md.is_dir())
            && send
                .send((path.to_string_lossy().into_owned(), md))
                .is_err()
        {
            return;
        }
        if descend {
            if let Some(local) = share(path) {
                if let Ok(children) = std::fs::read_dir(local) {
                    stack.push(children);
                }
            }
        }
    }
}

#[cfg(test)]
mod instant_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn typed_filters_combine_with_quoted_terms() {
        let query = Query::parse(r#""year end" EXT:.PDF size:>=10MiB fuzzy:yrnd"#);
        let mut entry = Entry {
            name: "Year End 2026.Pdf".into(),
            size: 10 * 1024 * 1024,
            ..Default::default()
        };
        assert!(query.matches(&entry, false));
        entry.size -= 1;
        assert!(!query.matches(&entry, false));
        entry.size += 1;
        entry.dir = true;
        assert!(!query.matches(&entry, false));
        assert!(Query::parse("ext:pdf").matches_name("x.PDF", false));
        assert!(!Query::parse("fuzzy:ndyr").matches_name("year end", false));
    }

    #[test]
    fn malformed_tokens_are_literal_and_cannot_become_provider_syntax() {
        let query =
            Query::parse("size:9999999999999999999GiB modified:2026-02-30 future:key !file:x");
        assert_eq!(query.filters.len(), 0);
        assert!(!query.is_plain());
        assert_eq!(query.everything_text(""), None);
        assert!(!query.matches(
            &Entry {
                name: "report.txt".into(),
                ..Default::default()
            },
            true
        ));
        assert!(Query::parse(r#""ext:pdf""#).filters.is_empty());
        assert!(Query::parse("size:>5mb").filters.is_empty());
    }

    #[test]
    fn modified_uses_inclusive_calendar_days() {
        let (start, next) = local_date_bounds("2026-12-01").unwrap();
        let mut entry = Entry {
            mtime: start,
            ..Default::default()
        };
        assert!(Query::parse("modified:2026-12-01").matches(&entry, false));
        assert!(Query::parse("modified:>=2026-12-01").matches(&entry, false));
        entry.mtime = next - 1;
        assert!(Query::parse("modified:<=2026-12-01").matches(&entry, false));
        assert!(!Query::parse("modified:>2026-12-01").matches(&entry, false));
        entry.mtime = next;
        assert!(Query::parse("modified:>2026-12-01").matches(&entry, false));
        assert!(!Query::parse("modified:2026-12-01").matches(&entry, false));
    }

    #[test]
    fn fixed_walk_roots_skips_hidden_and_non_fixed_drives() {
        let mask = (1 << 2) | (1 << 3) | (1 << 4); // C, D, E
        let roots = fixed_walk_roots(
            mask,
            |letter| letter == 'D',
            |root| if root == r"E:\" { 2 } else { 3 },
        );
        assert_eq!(roots, vec![PathBuf::from(r"C:\")]);
    }

    #[test]
    fn folder_scope_is_case_insensitive_and_component_bounded() {
        let folder = path_key(r"C:\Foo\");
        assert!(in_scope(&path_key(r"\\?\c:\fOO\child.txt"), &folder));
        assert!(!in_scope(&path_key(r"c:\foobar\child.txt"), &folder));
        assert!(!in_scope(&path_key(r"c:\foo"), &folder));
        assert!(in_scope(
            &path_key(r"\\?\UNC\server\share\f.txt"),
            &path_key(r"\\Server\Share")
        ));
    }

    #[test]
    fn parallel_walk_drains_nested_results_and_cancels() {
        let root = std::env::temp_dir().join(format!(
            "wacos-finder-walk-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let fixture = Fixture(root);
        for i in 0..80 {
            let folder = fixture.0.join(i.to_string());
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("wanted.pdf"), [1, 2, 3]).unwrap();
            std::fs::write(folder.join(".hidden.pdf"), []).unwrap();
        }
        let query = Query::parse("ext:pdf");
        let mut results = std::collections::HashSet::new();
        walk_parallel(
            vec![fixture.0.clone()],
            false,
            &query,
            &|| true,
            |path, md| {
                assert_eq!(md.len(), 3);
                results.insert(path.to_string());
                true
            },
        );
        assert_eq!(results.len(), 80);

        let running = AtomicBool::new(true);
        let mut count = 0;
        walk_parallel(
            vec![fixture.0.clone()],
            true,
            &query,
            &|| running.load(Ordering::Relaxed),
            |_, _| {
                count += 1;
                running.store(false, Ordering::Relaxed);
                false
            },
        );
        assert_eq!(count, 1);
    }
}

/// termo para CONTAINS: só letras, números e espaços (o resto quebra a sintaxe)
fn contains_term(q: &str) -> String {
    q.chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect::<String>().trim_end().to_string()
}
/// Busca no índice do Windows Search (folder vazio = tudo que está indexado): nome e conteúdo. -1 se não respondeu
pub fn index(q: &str, folder: &str, max: i32, on_path: &mut dyn FnMut(&str) -> bool) -> i32 {
    let mut sql = format!("SELECT TOP {max} System.ItemUrl FROM SystemIndex WHERE (System.FileName LIKE '%{}%'", like_escape(q));
    let ct = contains_term(q);
    if !ct.is_empty() {
        sql += &format!(" OR CONTAINS(System.Search.Contents, '\"{ct}*\"')"); // conteúdo, como o Spotlight
    }
    sql += ")";
    if !folder.is_empty() {
        let mut f = folder.replace('\\', "/");
        if !f.ends_with('/') {
            f.push('/');
        }
        sql += &format!(" AND SCOPE='file:{}'", f.replace('\'', "''"));
    }
    let mut n = 0;
    let mut conta = |p: &str| {
        n += 1;
        on_path(p)
    };
    match consulta(&sql, &mut conta) {
        Ok(k) => k,
        Err(_) if n > 0 => n,
        Err(e) => {
            if std::env::var("WACOS_DEBUG_BUSCA").is_ok() {
                eprintln!("índice: {:08X} {}", e.code().0 as u32, e.message());
            }
            -1
        }
    }
}
/// data local (meia-noite de `d` dias atrás) -> texto UTC para o SQL do índice ('AAAA-MM-DD HH:MM:SS')
fn utc_days_ago(d: u64) -> String {
    use comum::windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use comum::windows::Win32::System::Time::*;
    unsafe {
        let mut st = comum::windows::Win32::System::SystemInformation::GetLocalTime();
        st.wHour = 0;
        st.wMinute = 0;
        st.wSecond = 0;
        st.wMilliseconds = 0;
        let mut ft = FILETIME::default();
        let _ = SystemTimeToFileTime(&st, &mut ft);
        let u = ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) - d * 864_000_000_000;
        let ft = FILETIME { dwLowDateTime: u as u32, dwHighDateTime: (u >> 32) as u32 };
        let mut lst = SYSTEMTIME::default();
        let _ = FileTimeToSystemTime(&ft, &mut lst);
        let mut ust = SYSTEMTIME::default();
        let _ = TzSpecificLocalTimeToSystemTime(None, &lst, &mut ust);
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", ust.wYear, ust.wMonth, ust.wDay, ust.wHour, ust.wMinute, ust.wSecond)
    }
}
/// "Buscar por" pelo índice do Windows (as mais novas primeiro); -1 se o índice não respondeu
fn smart_index(kind: i32, max: i32, on_path: &mut dyn FnMut(&str) -> bool) -> i32 {
    let Ok(prof) = std::env::var("USERPROFILE") else { return -1 };
    let mut scope = prof.replace('\\', "/");
    if !scope.ends_with('/') {
        scope.push('/');
    }
    let cond = match kind {
        0 => format!("System.DateModified >= '{}'", utc_days_ago(0)),
        1 => format!("System.DateModified >= '{}' AND System.DateModified < '{}'", utc_days_ago(1), utc_days_ago(0)),
        2 => format!("System.DateModified >= '{}'", utc_days_ago(7)),
        3 => "System.Kind = 'picture'".into(),
        4 => "System.Kind = 'video'".into(),
        _ => "System.Kind = 'document'".into(),
    };
    let sql = format!("SELECT TOP {max} System.ItemUrl FROM SystemIndex WHERE SCOPE='file:{scope}' AND {cond} AND System.ItemType <> 'Directory' AND System.FileAttributes <> 2 ORDER BY System.DateModified DESC");
    let mut n = 0;
    let mut conta = |p: &str| {
        n += 1;
        on_path(p)
    };
    match consulta(&sql, &mut conta) {
        Ok(k) => k,
        Err(_) if n > 0 => n,
        Err(_) => -1,
    }
}

/// Varredura pelo nome (subpastas incluídas), para pastas que o índice não cobre.
pub fn walk(q: &str, folder: &str, show_hidden: bool, alive: &impl Fn() -> bool, on_path: &mut impl FnMut(&str, Metadata) -> bool) {
    let ql = q.to_lowercase();
    let mut stack = vec![folder.to_string()];
    while let Some(dir) = stack.pop() {
        if !alive() {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if !alive() {
                return;
            }
            let name = e.file_name().to_string_lossy().to_string();
            let Ok(md) = e.metadata() else { continue };
            use std::os::windows::fs::MetadataExt;
            let at = md.file_attributes();
            let hidden = at & (0x2 | 0x4) != 0 || name.starts_with('.');
            if !show_hidden {
                if hidden {
                    continue;
                }
            } else if at & 0x2 != 0 && at & 0x4 != 0 {
                continue; // protegidos do sistema
            }
            let p = e.path().to_string_lossy().to_string();
            let descend = md.is_dir() && at & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0;
            if name.to_lowercase().contains(&ql) && !on_path(&p, md) {
                return;
            }
            if descend {
                stack.push(p);
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Node {
    parent: u32,
    name: u32,
    len: u16,
    dir: u16,
    mtime: u64,
}
struct Ix {
    nodes: Vec<Node>,
    names: Vec<u16>,
    loaded: std::time::SystemTime,
}
static IX: Mutex<Option<Arc<Ix>>> = Mutex::new(None);
fn index_file() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("Shell\\indice.db")
}
fn load(ix: &mut Option<Arc<Ix>>) -> bool {
    load_from(ix, &index_file())
}
fn load_from(ix: &mut Option<Arc<Ix>>, f: &std::path::Path) -> bool {
    let Ok(md) = std::fs::metadata(f) else { return ix.is_some() };
    let mt = md.modified().unwrap_or(std::time::UNIX_EPOCH);
    if let Some(i) = ix {
        if i.loaded == mt {
            return true;
        }
    }
    let Ok(b) = std::fs::read(f) else { return ix.is_some() };
    if b.len() < 24 {
        return ix.is_some();
    }
    let u32_ = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u64_ = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let (m, v, n, c) = (u32_(0), u32_(4), u64_(8), u64_(16));
    if m != 0x58444E49 || v != 2 || n >= 50_000_000 || c >= 2_000_000_000 {
        return ix.is_some();
    }
    let ns = std::mem::size_of::<Node>();
    let Some(nodes_bytes) = (n as usize).checked_mul(ns) else { return ix.is_some() };
    let Some(names_bytes) = (c as usize).checked_mul(2) else { return ix.is_some() };
    let Some(need) = 24usize.checked_add(nodes_bytes).and_then(|x| x.checked_add(names_bytes)) else { return ix.is_some() };
    if b.len() < need {
        return ix.is_some();
    }
    let mut nodes = Vec::with_capacity(n as usize);
    for i in 0..n as usize {
        let o = 24 + i * ns;
        let node = Node { parent: u32_(o), name: u32_(o + 4), len: u16::from_le_bytes([b[o + 8], b[o + 9]]), dir: u16::from_le_bytes([b[o + 10], b[o + 11]]), mtime: u64_(o + 16) };
        // Como no Shell, valide os nomes antes de publicar o índice para a busca.
        if u64::from(node.name) + u64::from(node.len) > c {
            return ix.is_some();
        }
        nodes.push(node);
    }
    if !caminhos_validos(&nodes) {
        return ix.is_some();
    }
    let base = 24 + n as usize * ns;
    let names: Vec<u16> = b[base..base + c as usize * 2].chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).collect();
    *ix = Some(Arc::new(Ix { nodes, names, loaded: mt }));
    true
}
// Mesmo contrato de shell/src/indice.rs::valid_nodes. Cada pai vem antes do filho,
// inclusive em entradas removidas. Um ciclo faria path_of repetir nomes até o tamanho do índice.
fn caminhos_validos(nodes: &[Node]) -> bool {
    let mut tamanhos = Vec::<u16>::new();
    if tamanhos.try_reserve_exact(nodes.len()).is_err() {
        return false;
    }
    for n in nodes {
        let prefixo = if n.parent == u32::MAX {
            0
        } else if let Some(&pai) = tamanhos.get(n.parent as usize) {
            pai as usize + 1
        } else {
            return false;
        };
        let total = prefixo + n.len as usize;
        if total > 32767 {
            return false;
        }
        tamanhos.push(total as u16);
    }
    true
}

fn fold(c: u16) -> u16 {
    const FROM: &str = "áàâãäéèêëíìîïóòôõöúùûüçñ";
    const TO: &str = "aaaaaeeeeiiiiooooouuuucn";
    let ch = char::from_u32(c as u32).unwrap_or(' ').to_lowercase().next().unwrap_or(' ');
    match FROM.chars().position(|x| x == ch) {
        Some(i) => TO.chars().nth(i).unwrap() as u16,
        None => {
            let mut b = [0u16; 2];
            ch.encode_utf16(&mut b);
            b[0]
        }
    }
}
fn path_of(ix: &Ix, id: u32) -> String {
    let mut chain = Vec::new();
    let mut i = id;
    let max_depth = ix.nodes.len();
    while i != u32::MAX && (i as usize) < ix.nodes.len() && chain.len() < max_depth {
        chain.push(i);
        i = ix.nodes[i as usize].parent;
    }
    let mut p = String::new();
    for k in chain.iter().rev() {
        if !p.is_empty() {
            p.push('\\');
        }
        let n = ix.nodes[*k as usize];
        let start = n.name as usize;
        let Some(end) = start.checked_add(n.len as usize) else { continue };
        if let Some(slice) = ix.names.get(start..end) {
            p += &String::from_utf16_lossy(slice);
        }
    }
    p
}
#[cfg(test)]
mod path_of_tests {
    use super::*;
    #[test]
    fn valida_pais_e_limite_do_caminho() {
        let no = |parent, len| Node { parent, name: 0, len, dir: 1, mtime: 0 };
        let raiz = no(u32::MAX, 2);
        assert!(caminhos_validos(&[raiz, no(0, 32764), no(0, 0), raiz]));
        assert!(!caminhos_validos(&[raiz, no(0, 32765)]));
        assert!(!caminhos_validos(&[raiz, no(1, 0)]));
        assert!(!caminhos_validos(&[no(1, 1), no(0, 1)]));
        assert!(!caminhos_validos(&[raiz, no(42, 1)]));
    }

    #[test]
    fn path_of_handles_cycles_and_oob_names() {
        let ix = Ix {
            nodes: vec![
                Node { parent: 1, name: 0, len: 100, dir: 0, mtime: 0 },
                Node { parent: 0, name: u32::MAX, len: 10, dir: 0, mtime: 0 },
            ],
            names: vec![b'a' as u16],
            loaded: std::time::UNIX_EPOCH,
        };
        assert_eq!(path_of(&ix, 0), "");
    }
}
static FOLD: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
/// o índice do Spotlight do Shell (nomes de tudo, instantâneo); -1 se não houver índice
pub fn spotlight(q: &str, folder: &str, max: i32, on_path: &mut dyn FnMut(&str) -> bool) -> i32 {
    let fq: Vec<u16> = q.trim_end().encode_utf16().map(fold).collect();
    if fq.is_empty() {
        return -1;
    }
    let ix = {
        let mut index = IX.lock().unwrap();
        if !load(&mut index) {
            return -1;
        }
        Arc::clone(index.as_ref().unwrap())
    };
    let tab = FOLD.get_or_init(|| (0..65536u32).map(|i| fold(i as u16)).collect());
    let mut scope = folder.to_lowercase();
    if !scope.is_empty() && !scope.ends_with('\\') {
        scope.push('\\');
    }
    let ql = fq.len();
    let mut cands: Vec<(u32, i32, u64)> = Vec::new();
    for (i, n) in ix.nodes.iter().enumerate() {
        if n.parent == u32::MAX || (n.len as usize) < ql {
            continue;
        }
        let s = &ix.names[n.name as usize..n.name as usize + n.len as usize];
        let Some(hit) = s.windows(ql).position(|w| w.iter().zip(&fq).all(|(a, b)| tab[*a as usize] == *b)) else { continue };
        let score = if hit == 0 {
            if n.len as usize == ql {
                120
            } else {
                100
            }
        } else if [' ', '-', '_', '.'].iter().any(|c| s[hit - 1] == *c as u16) {
            80
        } else {
            50
        };
        cands.push((i as u32, score, n.mtime));
    }
    cands.sort_by(|a, b| if a.1 != b.1 { b.1.cmp(&a.1) } else { b.2.cmp(&a.2) });
    let mut count = 0;
    for c in cands {
        let p = path_of(&ix, c.0);
        if !scope.is_empty() && !p.to_lowercase().starts_with(&scope) {
            continue; // busca na pasta: só o que está dentro dela
        }
        count += 1;
        if !on_path(&p) || count >= max {
            break;
        }
    }
    count
}
/// "Buscar por" do Finder do Leopard (dentro da pasta do usuário, as mais novas primeiro): 0 Hoje, 1 Ontem,
/// 2 Semana Passada, 3 Todas as Imagens, 4 Todos os Filmes, 5 Todos os Documentos
pub fn smart(kind: i32, max: i32, on_path: &mut dyn FnMut(&str) -> bool) -> i32 {
    // primeiro o índice do Windows (como no C++); sem ele, o índice do Shell
    let k = smart_index(kind, max, on_path);
    if k >= 0 {
        return k;
    }
    let Ok(prof) = std::env::var("USERPROFILE") else { return -1 };
    let scope = format!("{}\\", prof.to_lowercase());
    let mut g = IX.lock().unwrap();
    if !load(&mut g) {
        return -1;
    }
    let ix = g.as_ref().unwrap();
    // meia-noite local de hoje em FILETIME
    let now = unsafe { comum::windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    let now = (now.dwHighDateTime as u64) << 32 | now.dwLowDateTime as u64;
    let day = 864_000_000_000u64;
    let off = {
        let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
        (st.wHour as u64 * 3600 + st.wMinute as u64 * 60 + st.wSecond as u64) * 10_000_000
    };
    let today = now - off;
    const IMG: [&str; 8] = ["jpg", "jpeg", "png", "gif", "heic", "bmp", "webp", "tiff"];
    const VID: [&str; 7] = ["mp4", "mov", "mkv", "avi", "wmv", "webm", "m4v"];
    const DOC: [&str; 12] = ["pdf", "doc", "docx", "txt", "rtf", "odt", "xls", "xlsx", "ppt", "pptx", "md", "pages"];
    let mut cands: Vec<(u32, u64)> = Vec::new();
    for (i, n) in ix.nodes.iter().enumerate() {
        if n.dir != 0 || n.parent == u32::MAX {
            continue;
        }
        let ok = match kind {
            0 => n.mtime >= today,
            1 => n.mtime >= today - day && n.mtime < today,
            2 => n.mtime >= today - 7 * day,
            _ => {
                let s = String::from_utf16_lossy(&ix.names[n.name as usize..n.name as usize + n.len as usize]);
                let e = s.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
                match kind {
                    3 => IMG.contains(&e.as_str()),
                    4 => VID.contains(&e.as_str()),
                    _ => DOC.contains(&e.as_str()),
                }
            }
        };
        if ok {
            cands.push((i as u32, n.mtime));
        }
    }
    cands.sort_by(|a, b| b.1.cmp(&a.1));
    let mut count = 0;
    for c in cands {
        let p = path_of(ix, c.0);
        if !p.to_lowercase().starts_with(&scope) {
            continue;
        }
        count += 1;
        if !on_path(&p) || count >= max {
            break;
        }
    }
    count
}

/// pastas que não são "coisas da pessoa": compilação, caches, dependências, controle de versão
fn caminho_lixo(p: &str) -> bool {
    let l = p.to_lowercase();
    const SEG: [&str; 8] = ["\\appdata\\", "\\target\\", "\\node_modules\\", "\\$recycle.bin\\", "\\__pycache__\\", "\\obj\\", "\\.git\\", "\\site-packages\\"];
    SEG.iter().any(|s| l.contains(s)) || l.contains("\\.")
}
/// extensões que a Recentes mostra (as mesmas famílias que o Mac põe em Recentes: documentos, imagens, filmes, sons)
fn ext_recente(p: &str) -> bool {
    const EXT: [&str; 47] = [
        "pdf", "doc", "docx", "txt", "rtf", "odt", "md", "xls", "xlsx", "csv", "ppt", "pptx", "pages", "key", "numbers", "jpg", "jpeg", "png", "gif", "heic", "bmp", "webp", "tif", "tiff", "svg", "psd", "mp4", "mov", "mkv", "avi", "wmv", "webm", "m4v", "wav", "mp3", "flac", "aac", "m4a", "ogg", "aif", "aiff", "mid", "midi", "als", "flp", "zip", "7z",
    ];
    let e = p.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    !e.contains('\\') && EXT.contains(&e.as_str())
}
/// arquivo dentro de um repositório de código (alguma pasta acima dele, até a pasta do usuário, tem .git): ícones e
/// recursos de projetos mudam aos montes a cada compilação ou troca de branch e afogavam a Recentes
fn em_repositorio(p: &str, ate: &str, cache: &mut std::collections::HashMap<String, bool>) -> bool {
    let ate = ate.to_lowercase();
    let mut dir = std::path::Path::new(p).parent();
    let mut vistos: Vec<String> = Vec::new();
    let mut r = false;
    while let Some(d) = dir {
        let k = d.to_string_lossy().to_lowercase();
        if k.len() <= ate.len() {
            break;
        }
        if let Some(v) = cache.get(&k) {
            r = *v;
            break;
        }
        vistos.push(k);
        if d.join(".git").exists() {
            r = true;
            break;
        }
        dir = d.parent();
    }
    for k in vistos {
        cache.insert(k, r);
    }
    r
}
/// Recentes do Finder. A pasta Recent do Windows fica vazia quando o histórico de documentos está desligado
/// (Start_TrackDocs=0) e, ligada, só tem atalhos e as pastas AutomaticDestinations/CustomDestinations. Como o Mac
/// (uma busca do Spotlight), a lista é dos arquivos da pessoa mexidos nos últimos 30 dias, o mais novo primeiro:
/// o índice do Windows dentro da pasta do usuário, mais as pastas dos Favoritos fora dela (outros discos, que o
/// índice não cobre), varridas com limite de profundidade e de tempo.
pub fn recentes(fora_do_perfil: &[String], max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let prof = std::env::var("USERPROFILE").unwrap_or_default();
    let mut ok_indice = false;
    if !prof.is_empty() {
        let mut scope = prof.replace('\\', "/");
        if !scope.ends_with('/') {
            scope.push('/');
        }
        let sql = format!(
            "SELECT TOP {} System.ItemUrl FROM SystemIndex WHERE SCOPE='file:{}' AND System.DateModified >= '{}' AND System.ItemType <> 'Directory' AND System.FileAttributes <> 2 AND (System.Kind = 'document' OR System.Kind = 'picture' OR System.Kind = 'video' OR System.Kind = 'music' OR System.Kind = 'presentation' OR System.Kind = 'spreadsheet') ORDER BY System.DateModified DESC",
            max * 4,
            scope.replace('\'', "''"),
            utc_days_ago(30)
        );
        let mut n = 0;
        let mut repos: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
        let r = consulta(&sql, &mut |p: &str| {
            n += 1;
            if !caminho_lixo(p) && !em_repositorio(p, &prof, &mut repos) {
                out.push(p.to_string());
            }
            out.len() < max
        });
        ok_indice = r.is_ok() || n > 0;
    }
    // sem o índice: as pastas comuns do usuário também entram na varredura
    let mut pastas: Vec<String> = fora_do_perfil.to_vec();
    if !ok_indice && !prof.is_empty() {
        for p in ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"] {
            pastas.push(format!("{prof}\\{p}"));
        }
    }
    let limite = {
        let n = unsafe { comum::windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
        ((n.dwHighDateTime as u64) << 32 | n.dwLowDateTime as u64).saturating_sub(30 * 864_000_000_000)
    };
    let fim = std::time::Instant::now() + std::time::Duration::from_millis(600);
    let mut achados: Vec<(u64, String)> = Vec::new();
    for raiz in pastas {
        let mut pilha = vec![(raiz, 0u32)];
        let mut vistos = 0u32;
        while let Some((dir, prof_)) = pilha.pop() {
            if std::time::Instant::now() > fim || vistos > 20_000 {
                break;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                vistos += 1;
                let Ok(md) = e.metadata() else { continue };
                use std::os::windows::fs::MetadataExt;
                let at = md.file_attributes();
                let name = e.file_name().to_string_lossy().to_string();
                if at & (0x2 | 0x4) != 0 || name.starts_with('.') {
                    continue;
                }
                let p = e.path().to_string_lossy().to_string();
                if md.is_dir() {
                    if prof_ < 3 && at & 0x400 == 0 && !caminho_lixo(&format!("{p}\\")) && !std::path::Path::new(&p).join(".git").exists() {
                        pilha.push((p, prof_ + 1));
                    }
                } else if md.last_write_time() >= limite && ext_recente(&p) {
                    achados.push((md.last_write_time(), p));
                }
            }
        }
    }
    achados.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in achados {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod index_reload_tests {
    use super::*;

    #[test]
    fn incomplete_names_keep_the_last_good_index() {
        let path = std::env::temp_dir().join(format!("wacos-index-{}-test.db", std::process::id()));
        let snapshot = |len: u16| {
            let mut bytes = b"INDX".to_vec();
            bytes.extend(2u32.to_le_bytes());
            bytes.extend(1u64.to_le_bytes());
            bytes.extend(2u64.to_le_bytes());
            bytes.extend(u32::MAX.to_le_bytes());
            bytes.extend(0u32.to_le_bytes());
            bytes.extend(len.to_le_bytes());
            bytes.extend(1u16.to_le_bytes());
            bytes.resize(24 + std::mem::size_of::<Node>(), 0);
            bytes.extend([b'C', 0, b':', 0]);
            bytes
        };
        std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        std::fs::write(&path, snapshot(2)).unwrap();
        let mut ix = None;
        assert!(load_from(&mut ix, &path));
        assert_eq!(path_of(ix.as_ref().unwrap(), 0), "C:");
        Arc::get_mut(ix.as_mut().unwrap()).unwrap().loaded = std::time::UNIX_EPOCH;
        let previous = ix.clone().unwrap();
        std::fs::write(&path, snapshot(3)).unwrap();
        let retained = load_from(&mut ix, &path);
        let mut cold = None;
        let accepted = load_from(&mut cold, &path);
        std::fs::remove_file(path).unwrap();
        assert!(retained && Arc::ptr_eq(&previous, ix.as_ref().unwrap()));
        assert!(!accepted && cold.is_none());
    }
}
