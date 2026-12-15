//! Online macOS icon catalog client & cache (zero external dependencies).
//! Off by default (`icones_online=0`). Opt-in fetches only `index.json` metadata
//! and lazy-loads thumbnails/icons on demand into `%APPDATA%\Shell\icones-cache\`.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

use crate::siri::{grava_chave, jle, jstr, le_chave};
use crate::{ajustes, data_path, pc, wz};

pub const DEFAULT_CATALOG_URL: &str = "https://badalemo.github.io/wacos-macos-icons/index.json";
pub const KEY_ONLINE: &str = "icones_online";
pub const KEY_CATALOG_URL: &str = "icones_catalogo_url";
/// Siri key vault slot (siri-chave-110.bin); 100 Azure, 101 Groq, 102/103 Fish Audio/ElevenLabs are taken
pub const MACOSICONS_KEY_SLOT: usize = 110;
pub const MACOSICONS_PER_PAGE: u32 = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MacOSiconsSort {
    #[default]
    Relevance,
    Popular,
    Newest,
}

impl MacOSiconsSort {
    pub fn next(self) -> Self {
        match self {
            Self::Relevance => Self::Popular,
            Self::Popular => Self::Newest,
            Self::Newest => Self::Relevance,
        }
    }

    pub fn cache_tag(self) -> &'static str {
        match self {
            Self::Relevance => "rel",
            Self::Popular => "pop",
            Self::Newest => "new",
        }
    }

    pub fn api_sort(self) -> Option<&'static str> {
        match self {
            Self::Relevance => None,
            Self::Popular => Some("downloads:desc"),
            Self::Newest => Some("timeStamp:desc"),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct MacOSiconsPage {
    pub hits: Vec<IconEntry>,
    pub page: u32,
    pub total_pages: u32,
    pub total_hits: u32,
    pub per_page: u32,
    pub from_cache: bool,
}

impl MacOSiconsPage {
    pub fn has_more(&self, loaded_count: usize) -> bool {
        if self.hits.is_empty() {
            return false;
        }
        if self.total_pages > 0 {
            return self.page < self.total_pages;
        }
        if self.total_hits > 0 {
            return (loaded_count as u32) < self.total_hits;
        }
        let step = if self.per_page > 0 { self.per_page } else { 50 };
        self.hits.len() >= step as usize
    }
}

const INDEX_TTL_SECS: u64 = 24 * 3600;
const MAX_INDEX_BYTES: usize = 16 * 1024 * 1024;
const MAX_ICON_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IconEntry {
    pub id: String,
    pub name: String,
    pub source: String,
    pub license: String,
    pub tags: String,
    pub thumb_url: String,
    pub icon_url: String,
    pub fallback_url: String,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub base_url: String,
    pub generated: String,
    pub icons: Vec<IconEntry>,
}

pub fn enabled() -> bool {
    ajustes::setting(KEY_ONLINE, "0") == "1"
}

pub fn catalog_url() -> String {
    let raw = ajustes::setting(KEY_CATALOG_URL, "");
    let t = raw.trim();
    if t.is_empty() {
        DEFAULT_CATALOG_URL.to_string()
    } else {
        t.to_string()
    }
}

pub fn has_macosicons_key() -> bool {
    !le_chave(MACOSICONS_KEY_SLOT).trim().is_empty()
}

/// The key goes into an HTTP header: printable ASCII only (no CR/LF header injection).
pub fn valid_macosicons_key(key: &str) -> bool {
    let k = key.trim();
    k.len() <= 256 && k.bytes().all(|b| b.is_ascii_graphic())
}

pub fn save_macosicons_key(key: &str) -> bool {
    if !valid_macosicons_key(key) {
        return false;
    }
    grava_chave(MACOSICONS_KEY_SLOT, key.trim())
}

/// macosicons.com: the API (api.macosicons.com) and its image hosts (its CDN and Back4App, where the site stores files).
fn host_macosicons(host: &str) -> bool {
    host == "macosicons.com" || host.ends_with(".macosicons.com") || host == "parsefiles.back4app.com"
}

/// The only hosts ever contacted: macosicons.com and the host of the opt-in catalog URL (GitHub Pages by default).
pub fn host_allowed(host: &str) -> bool {
    host_macosicons(host) || parse_https_url(&catalog_url()).is_some_and(|(h, _, _)| h == host)
}

fn url_host(url: &str) -> Option<String> {
    parse_https_url(url).map(|(h, _, _)| h)
}

pub fn cache_dir() -> PathBuf {
    data_path("icones-cache")
}

pub fn parse_https_url(url: &str) -> Option<(String, u16, String)> {
    let u = url.trim();
    let host = crate::url_busca::host_permitido(u)?;
    let rest = &u[8..];
    let path = match rest.find(|c: char| matches!(c, '/' | '?' | '#')) {
        Some(i) => {
            let tail = rest[i..].split('#').next().unwrap_or("");
            if tail.is_empty() {
                "/".to_string()
            } else if tail.starts_with('/') {
                tail.to_string()
            } else {
                format!("/{tail}")
            }
        }
        None => "/".to_string(),
    };
    if path.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return None;
    }
    Some((host, 443, path))
}

fn resolve_url(base_url: &str, raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.starts_with("https://") {
        return t.to_string();
    }
    let b = base_url.trim_end_matches('/');
    if b.is_empty() {
        return t.to_string();
    }
    let rel = t.trim_start_matches('/');
    format!("{b}/{rel}")
}

enum Reply {
    Body(Vec<u8>),
    Redirect(String),
}

const MAX_REDIRECTS: usize = 3;

/// HTTPS only, to an allow-listed host on a public address. Redirects are not followed by WinHTTP: each hop is
/// checked against the same allow-list here, only for GET, and request headers (the API key) never leave the
/// original host.
fn http_request(method: &str, url: &str, headers: &str, body: &[u8], max_bytes: usize) -> Result<Vec<u8>, String> {
    let first_host = url_host(url).ok_or_else(|| "Invalid HTTPS URL".to_string())?;
    let mut cur = url.trim().to_string();
    for _ in 0..=MAX_REDIRECTS {
        let host = url_host(&cur).ok_or_else(|| "Invalid HTTPS URL".to_string())?;
        if !host_allowed(&host) {
            return Err("Blocked host".into());
        }
        let hdrs = if host == first_host { headers } else { "" };
        match http_once(method, &cur, hdrs, body, max_bytes)? {
            Reply::Body(b) => return Ok(b),
            Reply::Redirect(loc) => {
                if method != "GET" {
                    return Err("Unexpected redirect".into());
                }
                let loc = loc.trim();
                cur = if loc.starts_with('/') && !loc.starts_with("//") {
                    format!("https://{host}{loc}")
                } else {
                    loc.to_string()
                };
            }
        }
    }
    Err("Too many redirects".into())
}

fn http_once(method: &str, url: &str, headers: &str, body: &[u8], max_bytes: usize) -> Result<Reply, String> {
    use std::net::ToSocketAddrs;
    let (host, port, path) = parse_https_url(url).ok_or_else(|| "Invalid HTTPS URL".to_string())?;
    let addrs: Vec<_> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|_| "DNS resolution failed".to_string())?
        .collect();
    // issue #406: com um proxy em modo TUN e "fake-ip" (Clash, Surge, sing-box: comuns na China), o DNS do PC devolve
    // 198.18.x.x para todo domínio e o proxy resolve o nome de verdade. Os hosts já passaram pela lista acima (só os do
    // macosicons.com), então esse bloco fica liberado aqui; rede local, loopback e o resto continuam barrados
    let fake_ip = |ip: std::net::IpAddr| matches!(ip, std::net::IpAddr::V4(a) if a.octets()[0] == 198 && a.octets()[1] & 0xFE == 18);
    if addrs.is_empty() || !addrs.iter().all(|a| crate::url_busca::ip_publica(a.ip()) || fake_ip(a.ip())) {
        return Err("Blocked non-public address".into());
    }
    unsafe {
        let ses = WinHttpOpen(
            w!("WacOS-IconPicker/1.0"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if ses.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let _ = WinHttpSetTimeouts(ses, 8000, 8000, 12000, 15000);
        let hw = wz(&host);
        let con = WinHttpConnect(ses, pc(&hw), port, 0);
        let mut out = Vec::new();
        let mut err: Option<String> = None;
        let mut redirect: Option<String> = None;

        if con.is_null() {
            err = Some("Connection failed".into());
        } else {
            let mw = wz(method);
            let pw = wz(&path);
            let req = WinHttpOpenRequest(
                con,
                pc(&mw),
                pc(&pw),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            if req.is_null() {
                err = Some("WinHttpOpenRequest failed".into());
            } else {
                // redirects are handled (and checked) by http_request, never followed automatically
                let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_NEVER;
                let _ = WinHttpSetOption(Some(req), WINHTTP_OPTION_REDIRECT_POLICY, Some(&policy.to_ne_bytes()));
                let cab: Vec<u16> = headers.encode_utf16().collect();
                let sent = WinHttpSendRequest(
                    req,
                    if cab.is_empty() { None } else { Some(&cab) },
                    if body.is_empty() { None } else { Some(body.as_ptr() as *const c_void) },
                    body.len() as u32,
                    body.len() as u32,
                    0,
                )
                .is_ok()
                    && WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok();
                if !sent {
                    err = Some("Network request failed".into());
                } else {
                    let mut status = 0u32;
                    let mut sz = 4u32;
                    let _ = WinHttpQueryHeaders(
                        req,
                        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                        PCWSTR::null(),
                        Some(&mut status as *mut _ as *mut c_void),
                        &mut sz,
                        std::ptr::null_mut(),
                    );
                    if matches!(status, 301 | 302 | 303 | 307 | 308) {
                        let mut buf = vec![0u16; 2048];
                        let mut len = (buf.len() * 2) as u32;
                        let got = WinHttpQueryHeaders(
                            req,
                            WINHTTP_QUERY_LOCATION,
                            PCWSTR::null(),
                            Some(buf.as_mut_ptr() as *mut c_void),
                            &mut len,
                            std::ptr::null_mut(),
                        );
                        let n = (len as usize / 2).min(buf.len());
                        match got {
                            Ok(()) if n > 0 => redirect = Some(String::from_utf16_lossy(&buf[..n])),
                            _ => err = Some(format!("HTTP {status}")),
                        }
                    } else if !(200..300).contains(&status) {
                        err = Some(format!("HTTP {status}"));
                    } else {
                        let mut avail = 0u32;
                        while WinHttpQueryDataAvailable(req, &mut avail).is_ok() && avail > 0 {
                            if out.len().saturating_add(avail as usize) > max_bytes {
                                err = Some("Response exceeded size limit".into());
                                break;
                            }
                            let mut chunk = vec![0u8; avail as usize];
                            let mut got = 0u32;
                            if WinHttpReadData(req, chunk.as_mut_ptr() as *mut c_void, avail, &mut got).is_err()
                                || got == 0
                            {
                                break;
                            }
                            out.extend_from_slice(&chunk[..(got as usize).min(chunk.len())]);
                        }
                    }
                }
                let _ = WinHttpCloseHandle(req);
            }
            let _ = WinHttpCloseHandle(con);
        }
        let _ = WinHttpCloseHandle(ses);
        match (err, redirect) {
            (Some(e), _) => Err(e),
            (None, Some(loc)) => Ok(Reply::Redirect(loc)),
            (None, None) => Ok(Reply::Body(out)),
        }
    }
}

fn find_matching_bracket(s: &str, open_idx: usize, open_ch: u8, close_ch: u8) -> Option<usize> {
    let b = s.as_bytes();
    if *b.get(open_idx)? != open_ch {
        return None;
    }
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for i in open_idx..b.len() {
        let ch = b[i];
        if in_str {
            if esc {
                esc = false;
            } else if ch == b'\\' {
                esc = true;
            } else if ch == b'"' {
                in_str = false;
            }
            continue;
        }
        if ch == b'"' {
            in_str = true;
        } else if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn find_json_array<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("\"{key}\"");
    let mut from = 0usize;
    while let Some(pos) = s[from..].find(&pat).map(|x| x + from) {
        let mut j = pos + pat.len();
        let b = s.as_bytes();
        while j < b.len() && b[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < b.len() && b[j] == b':' {
            j += 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j < b.len() && b[j] == b'[' {
                let end = find_matching_bracket(s, j, b'[', b']')?;
                return Some(&s[j + 1..end]);
            }
        }
        from = pos + 1;
    }
    None
}

fn extract_objects(arr: &str) -> Vec<&str> {
    let b = arr.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut in_str = false;
    let mut esc = false;
    while i < b.len() {
        let ch = b[i];
        if in_str {
            if esc {
                esc = false;
            } else if ch == b'\\' {
                esc = true;
            } else if ch == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if ch == b'"' {
            in_str = true;
        } else if ch == b'{' {
            if let Some(end) = find_matching_bracket(arr, i, b'{', b'}') {
                out.push(&arr[i..=end]);
                i = end + 1;
                continue;
            }
            break;
        }
        i += 1;
    }
    out
}

fn parse_tags_field(obj: &str) -> String {
    if let Some((t, _)) = jle(obj, "tags", 0) {
        return t;
    }
    if let Some(arr) = find_json_array(obj, "tags") {
        let mut words = Vec::new();
        let b = arr.as_bytes();
        let mut i = 0usize;
        while i < b.len() {
            if b[i] == b'"' {
                let start = i + 1;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' && i + 1 < b.len() {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                if i <= b.len() {
                    words.push(arr[start..i].to_lowercase());
                }
            }
            i += 1;
        }
        return words.join(" ");
    }
    String::new()
}

pub fn parse_catalog(json: &str, fallback_base: &str) -> Catalog {
    let raw_base = jle(json, "base_url", 0).map(|x| x.0).unwrap_or_default();
    let base_url = if raw_base.trim().is_empty() {
        fallback_base.trim_end_matches('/').to_string()
    } else {
        raw_base.trim_end_matches('/').to_string()
    };
    let generated = jle(json, "generated", 0).map(|x| x.0).unwrap_or_default();

    let mut icons = Vec::new();
    if let Some(arr) = find_json_array(json, "icons") {
        for obj in extract_objects(arr) {
            let name = jle(obj, "name", 0).map(|x| x.0).unwrap_or_default();
            let raw_url = jle(obj, "url", 0).map(|x| x.0).unwrap_or_default();
            if name.trim().is_empty() || raw_url.trim().is_empty() {
                continue;
            }
            let id = jle(obj, "id", 0).map(|x| x.0).unwrap_or_else(|| name.to_lowercase());
            let source = jle(obj, "source", 0).map(|x| x.0).unwrap_or_else(|| "Catalog".to_string());
            let license = jle(obj, "license", 0).map(|x| x.0).unwrap_or_default();
            let raw_thumb = jle(obj, "thumb", 0).map(|x| x.0).unwrap_or_default();
            let icon_url = resolve_url(&base_url, &raw_url);
            let thumb_url = if raw_thumb.is_empty() {
                icon_url.clone()
            } else {
                resolve_url(&base_url, &raw_thumb)
            };
            let tags = parse_tags_field(obj);
            icons.push(IconEntry {
                id,
                name,
                source,
                license,
                tags,
                thumb_url,
                icon_url,
                fallback_url: String::new(),
            });
        }
    }

    Catalog { base_url, generated, icons }
}

fn find_top_level_u32(json: &str, key: &str) -> Option<u32> {
    let b = json.as_bytes();
    let pat = format!("\"{key}\"");
    let pb = pat.as_bytes();
    let mut i = 0usize;
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    while i < b.len() {
        let ch = b[i];
        if in_str {
            if esc {
                esc = false;
            } else if ch == b'\\' {
                esc = true;
            } else if ch == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match ch {
            b'{' | b'[' => {
                depth += 1;
                i += 1;
            }
            b'}' | b']' => {
                depth -= 1;
                i += 1;
            }
            b'"' => {
                if depth == 1 && i + pb.len() <= b.len() && &b[i..i + pb.len()] == pb {
                    let mut j = i + pb.len();
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < b.len() && b[j] == b':' {
                        j += 1;
                        while j < b.len() && b[j].is_ascii_whitespace() {
                            j += 1;
                        }
                        if j < b.len() && b[j] == b'"' {
                            j += 1;
                        }
                        let start = j;
                        while j < b.len() && b[j].is_ascii_digit() {
                            j += 1;
                        }
                        if j > start {
                            if let Ok(v) = json[start..j].parse::<u32>() {
                                return Some(v);
                            }
                        }
                    }
                }
                in_str = true;
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

pub fn parse_macosicons_hits(json: &str) -> Vec<IconEntry> {
    let mut out = Vec::new();
    let Some(arr) = find_json_array(json, "hits") else { return out };
    for obj in extract_objects(arr) {
        let name = jle(obj, "appName", 0).map(|x| x.0).unwrap_or_default();
        let low = jle(obj, "lowResPngUrl", 0).map(|x| x.0).unwrap_or_default();
        let icns = jle(obj, "icnsUrl", 0).map(|x| x.0).unwrap_or_default();
        let id = jle(obj, "objectID", 0).map(|x| x.0).unwrap_or_else(|| name.to_lowercase());
        if name.trim().is_empty() || (low.is_empty() && icns.is_empty()) {
            continue;
        }
        let thumb_url = if !low.is_empty() { low.clone() } else { icns.clone() };
        let icon_url = if !icns.is_empty() { icns } else { low.clone() };
        let fallback_url = if !low.is_empty() && low != icon_url { low } else { String::new() };
        out.push(IconEntry {
            id: format!("mi-{id}"),
            name: name.clone(),
            source: "macOSicons".to_string(),
            license: "BYOK".to_string(),
            tags: name.to_lowercase(),
            thumb_url,
            icon_url,
            fallback_url,
        });
    }
    out
}

pub fn parse_macosicons_page(json: &str, requested_page: u32) -> MacOSiconsPage {
    let hits = parse_macosicons_hits(json);
    let page = find_top_level_u32(json, "page").unwrap_or(requested_page).max(1);
    let total_hits = find_top_level_u32(json, "totalHits")
        .or_else(|| find_top_level_u32(json, "nbHits"))
        .or_else(|| find_top_level_u32(json, "estimatedTotalHits"))
        .unwrap_or(0);
    let per_page = find_top_level_u32(json, "hitsPerPage")
        .or_else(|| find_top_level_u32(json, "limit"))
        .unwrap_or(0);
    let mut total_pages = find_top_level_u32(json, "totalPages")
        .or_else(|| find_top_level_u32(json, "nbPages"))
        .unwrap_or(0);
    if total_pages == 0 && total_hits > 0 && per_page > 0 {
        total_pages = (total_hits + per_page - 1) / per_page;
    }
    MacOSiconsPage {
        hits,
        page,
        total_pages,
        total_hits,
        per_page,
        from_cache: false,
    }
}

pub fn macosicons_web_url(query: &str) -> String {
    let q = query.trim();
    if q.is_empty() {
        return "https://macosicons.com/".to_string();
    }
    let mut enc = String::with_capacity(q.len() * 2);
    for b in q.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    format!("https://macosicons.com/#/{enc}")
}

pub fn safe_cache_key(raw: &str) -> String {
    let mut clean: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .take(48)
        .collect();
    if clean.is_empty() {
        clean.push_str("icon");
    }
    let mut h: u64 = 1469598103934665603;
    for b in raw.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{clean}-{h:016x}")
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

fn is_fresh(path: &Path, ttl_secs: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    let Ok(mod_t) = meta.modified() else { return false };
    SystemTime::now()
        .duration_since(mod_t)
        .map(|d| d < Duration::from_secs(ttl_secs))
        .unwrap_or(false)
}

fn fallback_base_from_index_url(url: &str) -> String {
    match url.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => url.to_string(),
    }
}

pub fn load_catalog(force_refresh: bool) -> Result<Catalog, String> {
    let url = catalog_url();
    let fallback_base = fallback_base_from_index_url(&url);
    let idx_path = cache_dir().join("index.json");

    if !force_refresh && is_fresh(&idx_path, INDEX_TTL_SECS) {
        if let Ok(text) = std::fs::read_to_string(&idx_path) {
            let cat = parse_catalog(&text, &fallback_base);
            if !cat.icons.is_empty() {
                return Ok(cat);
            }
        }
    }

    match http_request("GET", &url, "", &[], MAX_INDEX_BYTES) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            let cat = parse_catalog(&text, &fallback_base);
            if cat.icons.is_empty() {
                return Err("Catalog returned 0 icons".into());
            }
            let _ = atomic_write(&idx_path, text.as_bytes());
            Ok(cat)
        }
        Err(e) => {
            if let Ok(text) = std::fs::read_to_string(&idx_path) {
                let cat = parse_catalog(&text, &fallback_base);
                if !cat.icons.is_empty() {
                    return Ok(cat);
                }
            }
            Err(e)
        }
    }
}

pub fn valid_image_magic(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.starts_with(b"icns") {
        Some("icns")
    } else if bytes.starts_with(&[0, 0, 1, 0]) {
        Some("ico")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

fn fetch_cached_image(sub: &str, key: &str, url: &str) -> Result<PathBuf, String> {
    let dir = cache_dir().join(sub);
    let safe = safe_cache_key(key);
    for ext in ["png", "icns", "ico", "jpg", "webp"] {
        let p = dir.join(format!("{safe}.{ext}"));
        if p.is_file() {
            return Ok(p);
        }
    }
    let bytes = http_request("GET", url, "", &[], MAX_ICON_BYTES)?;
    let ext = valid_image_magic(&bytes).ok_or_else(|| "Unsupported image format".to_string())?;
    let p = dir.join(format!("{safe}.{ext}"));
    atomic_write(&p, &bytes).map_err(|e| e.to_string())?;
    Ok(p)
}

pub fn fetch_thumb(entry: &IconEntry) -> Result<PathBuf, String> {
    let u = if entry.thumb_url.is_empty() { &entry.icon_url } else { &entry.thumb_url };
    fetch_cached_image("thumbs", &format!("{}-thumb", entry.id), u)
}

pub fn fetch_full_icon(entry: &IconEntry) -> Result<PathBuf, String> {
    fetch_cached_image("icons", &entry.id, &entry.icon_url)
}

pub fn fetch_url_icon(id: &str, url: &str) -> Result<PathBuf, String> {
    fetch_cached_image("icons", &format!("{id}-alt"), url)
}

pub fn search_macosicons_page(
    query: &str,
    page: u32,
    sort: MacOSiconsSort,
    force_refresh: bool,
) -> Result<MacOSiconsPage, String> {
    // only the search text (capped) goes to macosicons.com
    let q: String = query.trim().chars().filter(|c| !c.is_control()).take(100).collect();
    let q = q.as_str();
    let page = page.max(1).min(1000);
    if q.is_empty() {
        return Ok(MacOSiconsPage { page: 1, ..Default::default() });
    }
    let cache_key = safe_cache_key(&format!(
        "{}-{}-p{}-{}",
        q.to_lowercase(),
        sort.cache_tag(),
        page,
        MACOSICONS_PER_PAGE
    ));
    let cache_path = cache_dir().join("mi-search").join(format!("{cache_key}.json"));
    if !force_refresh && is_fresh(&cache_path, INDEX_TTL_SECS) {
        if let Ok(text) = std::fs::read_to_string(&cache_path) {
            let mut res = parse_macosicons_page(&text, page);
            res.from_cache = true;
            return Ok(res);
        }
    }

    let key = le_chave(MACOSICONS_KEY_SLOT);
    let key = key.trim();
    if key.is_empty() || !valid_macosicons_key(key) {
        return Err("No macOSicons.com API key configured".into());
    }
    let headers = format!("Content-Type: application/json\r\nx-api-key: {key}\r\n");
    let sort_part = match sort.api_sort() {
        Some(s) => format!(",\"sort\":[\"{s}\"]"),
        None => String::new(),
    };
    let v1_body = format!(
        "{{\"query\":{},\"limit\":{},\"page\":{},\"searchOptions\":{{\"hitsPerPage\":{},\"page\":{}{}}}}}",
        jstr(q),
        MACOSICONS_PER_PAGE,
        page,
        MACOSICONS_PER_PAGE,
        page,
        sort_part
    );
    let bytes = match http_request(
        "POST",
        "https://api.macosicons.com/api/v1/search",
        &headers,
        v1_body.as_bytes(),
        4 * 1024 * 1024,
    ) {
        Ok(b) => b,
        Err(e) if e.contains("HTTP 400") || e.contains("HTTP 404") || e.contains("HTTP 422") => {
            let legacy_body = format!(
                "{{\"query\":{},\"searchOptions\":{{\"hitsPerPage\":{},\"page\":{}{}}}}}",
                jstr(q),
                MACOSICONS_PER_PAGE,
                page,
                sort_part
            );
            http_request(
                "POST",
                "https://api.macosicons.com/api/search",
                &headers,
                legacy_body.as_bytes(),
                4 * 1024 * 1024,
            )?
        }
        Err(e) => return Err(e),
    };
    let text = String::from_utf8_lossy(&bytes);
    let parsed = parse_macosicons_page(&text, page);
    let _ = atomic_write(&cache_path, text.as_bytes());
    Ok(parsed)
}

pub fn search_macosicons(query: &str) -> Result<Vec<IconEntry>, String> {
    search_macosicons_page(query, 1, MacOSiconsSort::Relevance, false).map(|p| p.hits)
}

fn source_rank(s: &str) -> u8 {
    match s {
        "Custom" => 0,
        "Tahoe Glass" => 1,
        "MacTahoe" => 2,
        "WhiteSur" => 3,
        _ => 4,
    }
}

pub fn search<'a>(icons: &'a [IconEntry], query: &str, limit: usize) -> Vec<&'a IconEntry> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        let mut out: Vec<&IconEntry> = icons.iter().collect();
        out.sort_by(|a, b| {
            source_rank(&a.source)
                .cmp(&source_rank(&b.source))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        out.truncate(limit);
        return out;
    }

    let tokens: Vec<&str> = q.split_whitespace().collect();
    let mut scored: Vec<(u8, u8, &IconEntry)> = Vec::new();
    for entry in icons {
        let nl = entry.name.to_lowercase();
        let tl = entry.tags.to_lowercase();
        let score = if nl == q {
            0
        } else if nl.starts_with(&q) {
            1
        } else if nl.split_whitespace().any(|w| w.starts_with(&q)) {
            2
        } else if nl.contains(&q) {
            3
        } else if tl.split_whitespace().any(|w| w == q) {
            4
        } else if tl.contains(&q) {
            5
        } else if tokens.len() > 1 && tokens.iter().all(|t| nl.contains(t) || tl.contains(t)) {
            6
        } else {
            continue;
        };
        scored.push((score, source_rank(&entry.source), entry));
    }

    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.name.to_lowercase().cmp(&b.2.name.to_lowercase()))
    });
    scored.into_iter().take(limit).map(|x| x.2).collect()
}

pub fn clear_cache() -> usize {
    let dir = cache_dir();
    if !dir.exists() {
        return 0;
    }
    let mut removed = 0usize;
    for sub in ["thumbs", "icons", "mi-search"] {
        let p = dir.join(sub);
        if let Ok(rd) = std::fs::read_dir(&p) {
            for e in rd.flatten() {
                if std::fs::remove_file(e.path()).is_ok() {
                    removed += 1;
                }
            }
        }
    }
    let idx = dir.join("index.json");
    if idx.is_file() && std::fs::remove_file(idx).is_ok() {
        removed += 1;
    }
    removed
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn validates_https_urls() {
        assert_eq!(
            parse_https_url("https://badalemo.github.io/wacos-macos-icons/index.json"),
            Some(("badalemo.github.io".into(), 443, "/wacos-macos-icons/index.json".into()))
        );
        assert_eq!(
            parse_https_url("https://cdn.example.com/icon.icns?v=1"),
            Some(("cdn.example.com".into(), 443, "/icon.icns?v=1".into()))
        );
        assert!(parse_https_url("http://example.com/a.json").is_none());
        assert!(parse_https_url("https://localhost/a.json").is_none());
        assert!(parse_https_url("https://127.0.0.1/a.json").is_none());
        assert!(parse_https_url("https://169.254.169.254/latest").is_none());
        assert!(parse_https_url("https://10.0.0.1/a.json").is_none());
        assert!(parse_https_url("https://192.168.1.1/a.json").is_none());
        assert!(parse_https_url("https://intranet/a.json").is_none());
        assert!(parse_https_url("https://user@example.com/a.json").is_none());
    }

    #[test]
    fn parses_catalog_and_ranks_search() {
        let json = r#"{
          "version": 1,
          "generated": "2026-12-03T00:00:00Z",
          "base_url": "https://badalemo.github.io/wacos-macos-icons",
          "icons": [
            {"id":"ws-code","name":"Visual Studio Code","source":"WhiteSur","license":"GPL-3.0","tags":"vscode code","thumb":"thumbs/ws-code.png","url":"icons/ws-code.png"},
            {"id":"mt-discord","name":"Discord","source":"MacTahoe","license":"GPL-3.0","tags":"com.discordapp.discord discord","thumb":"thumbs/mt-discord.png","url":"icons/mt-discord.png"},
            {"id":"tg-discord","name":"Discord","source":"Tahoe Glass","license":"MIT","tags":"discord glass","thumb":"thumbs/tg-discord.png","url":"icons/tg-discord.png"}
          ]
        }"#;
        let cat = parse_catalog(json, "https://fallback.example/x");
        assert_eq!(cat.icons.len(), 3);
        assert_eq!(cat.icons[1].thumb_url, "https://badalemo.github.io/wacos-macos-icons/thumbs/mt-discord.png");

        let hits = search(&cat.icons, "discord", 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].source, "Tahoe Glass");
        assert_eq!(hits[1].source, "MacTahoe");

        let code_hits = search(&cat.icons, "vscode", 10);
        assert_eq!(code_hits.len(), 1);
        assert_eq!(code_hits[0].id, "ws-code");
    }

    #[test]
    fn parses_macosicons_hits() {
        let json = r#"{"hits":[{"appName":"Discord","objectID":"abc123","lowResPngUrl":"https://cdn.example/d.png","icnsUrl":"https://cdn.example/d.icns"}]}"#;
        let hits = parse_macosicons_hits(json);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "Discord");
        assert_eq!(hits[0].icon_url, "https://cdn.example/d.icns");
        assert_eq!(hits[0].fallback_url, "https://cdn.example/d.png");
    }

    #[test]
    fn parses_macosicons_page_metadata_and_web_url() {
        let json = r#"{"hits":[{"appName":"Safari","objectID":"1","downloads":7523,"page":99,"lowResPngUrl":"https://cdn.example/s.png","icnsUrl":"https://cdn.example/s.icns"}],"query":"Safari","totalHits":142,"limit":50,"offset":0,"page":1,"totalPages":3}"#;
        let pg = parse_macosicons_page(json, 1);
        assert_eq!(pg.hits.len(), 1);
        assert_eq!(pg.page, 1);
        assert_eq!(pg.total_hits, 142);
        assert_eq!(pg.total_pages, 3);
        assert_eq!(pg.per_page, 50);
        assert!(pg.has_more(1));

        let last = parse_macosicons_page(
            r#"{"hits":[{"appName":"Safari","objectID":"2","lowResPngUrl":"https://cdn.example/s2.png"}],"totalHits":142,"hitsPerPage":100,"page":2,"totalPages":2}"#,
            2,
        );
        assert!(!last.has_more(142));

        assert_eq!(macosicons_web_url("VS Code"), "https://macosicons.com/#/VS%20Code");
        assert_eq!(macosicons_web_url(""), "https://macosicons.com/");
        assert_eq!(MacOSiconsSort::Relevance.next(), MacOSiconsSort::Popular);
        assert_eq!(MacOSiconsSort::Popular.next(), MacOSiconsSort::Newest);
        assert_eq!(MacOSiconsSort::Newest.next(), MacOSiconsSort::Relevance);
    }

    #[test]
    fn only_macosicons_and_catalog_hosts() {
        assert!(host_macosicons("api.macosicons.com"));
        assert!(host_macosicons("macosicons.com"));
        assert!(host_macosicons("parsefiles.back4app.com"));
        assert!(!host_macosicons("evilmacosicons.com"));
        assert!(!host_macosicons("macosicons.com.evil.net"));
        assert!(!host_macosicons("back4app.com"));
        assert!(host_allowed("api.macosicons.com"));
        assert!(!host_allowed("example.com"));
    }

    #[test]
    fn api_key_cannot_inject_headers() {
        assert!(valid_macosicons_key("abc-123_XYZ"));
        assert!(!valid_macosicons_key("abc\r\nX-Evil: 1"));
        assert!(!valid_macosicons_key("a b"));
        assert!(!valid_macosicons_key(&"k".repeat(300)));
    }

    #[test]
    fn checks_image_magic_bytes() {
        assert_eq!(valid_image_magic(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]), Some("png"));
        assert_eq!(valid_image_magic(b"icns\x00\x00"), Some("icns"));
        assert_eq!(valid_image_magic(b"<html>bad</html>"), None);
    }
}
