//! main.cpp (1ª parte): itens, utilidades, visões, ordem e grupos, e o layout (grade, lista, colunas, galeria,
//! barra lateral).
#![allow(dead_code)]

use std::cell::OnceCell;

use comum::windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use comum::windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};
use comum::windows::Win32::System::Time::*;
use comum::windows::Win32::UI::Shell::*;
use comum::*;

use crate::estado::*;
use crate::tags;

pub fn is_drive_root(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', b'\\' | b'/'] if letter.is_ascii_alphabetic())
}

#[derive(Clone, Default)]
pub struct Entry {
    pub name: String,
    pub path: String,
    /// o que aparece: atalhos sem ".lnk", como no Windows
    pub label: String,
    pub dir: bool,
    pub placeholder_nuvem: bool,
    pub hidden: bool,
    pub drive_type: u32,
    /// símbolo gravado na pasta (Mesa, Documentos...)
    pub emblem: u16,
    pub mtime: u64,
    pub size: u64,
    /// data de criação
    pub ctime: u64,
    /// etiquetas (bit n = cor n)
    pub tags: u32,
    pub sel: bool,
    /// Lixeira: pasta de onde o item saiu
    pub origin: String,
}
impl Entry {
    /// muda se o arquivo mudar
    pub fn key(&self) -> String {
        format!("{}|{}|{}", self.path, self.mtime, self.size)
    }
}
#[derive(Clone, Default)]
pub struct SideEntry {
    pub label: String,
    pub path: String,
    pub glyph: u16,
    pub header: bool,
    /// só para cabeçalhos
    pub collapsed: bool,
    /// item de uma seção recolhida
    pub hidden: bool,
    /// etiqueta: bolinha colorida (0xRRGGBB) no lugar do ícone
    pub tag_color: u32,
    /// etiqueta: índice da cor
    pub tag: i32,
    /// favorito: posição em favs (editável)
    pub fav: i32,
    /// PR #343: serviço de nuvem (0 nenhum, 1 OneDrive, 2 iCloud Drive, 3 Google Drive): o ícone da marca
    pub cloud: u8,
}

pub mod lay {
    pub const SIDEBAR_MIN: f32 = 120.0;
    pub const SIDEBAR_MAX: f32 = 360.0;
    pub const PATH_H: f32 = 26.0;
    pub const GRID_PAD: f32 = 20.0;
    pub const GRID_PAD_X: f32 = 15.5;
    pub const LABEL_H: f32 = 32.0;
    pub const SEARCH_W: f32 = 190.0;
    pub const BTN: f32 = 28.0;
    pub const ICON_MIN: f32 = 32.0;
    pub const ICON_MAX: f32 = 160.0;
    pub const SLIDER_W: f32 = 70.0;
}
/// Tahoe: o conteúdo rola por baixo da barra de ferramentas (desenhado numa cena)
pub static ITEMS_SCENE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn items_scene() -> bool {
    ITEMS_SCENE.load(std::sync::atomic::Ordering::Relaxed)
}
/// Tahoe (cena): a lista lateral rola até o alto do painel, por baixo dos botões (None: side_top)
pub static SIDE_CLIP_TOP: Global<Option<f32>> = Global::new(None);
pub mod col_lay {
    use std::sync::atomic::{AtomicU32, Ordering};
    /// largura das colunas: arrastando a divisória entre colunas (issue #60: não dava para mudar a largura); todas
    /// juntas, como o Option+arrastar do Mac. Guardada em opcoes.txt (larguraColuna).
    static COL_W_BITS: AtomicU32 = AtomicU32::new(0x4366_0000); // 230.0
    pub const COL_W_PADRAO: f32 = 230.0;
    pub const COL_MIN: f32 = 140.0;
    pub const COL_MAX: f32 = 600.0;
    pub fn col_w() -> f32 {
        f32::from_bits(COL_W_BITS.load(Ordering::Relaxed))
    }
    pub fn set_col_w(v: f32) {
        COL_W_BITS.store(v.clamp(COL_MIN, COL_MAX).to_bits(), Ordering::Relaxed);
    }
    pub const ROW_H: f32 = 24.0;
    pub const ICON: f32 = 16.0;
    pub const PREVIEW_W: f32 = 280.0;
}
pub mod gal_lay {
    pub const STRIP_H: f32 = 108.0;
    pub const THUMB: f32 = 64.0;
    pub const STEP: f32 = 78.0;
}
pub mod list_lay {
    pub const GROUP_H: f32 = 40.0;
    pub const SIZE_W: f32 = 90.0;
    pub const KIND_W: f32 = 160.0;
    pub const DATE_W: f32 = 190.0;
}
pub const VIEW_COMPUTER: i32 = tags::COUNT as i32;
pub const VIEW_TRASH: i32 = tags::COUNT as i32 + 1;
pub const VIEW_SMART: i32 = tags::COUNT as i32 + 2;
pub const SMART_NAMES: [&str; 6] = ["Hoje", "Ontem", "Semana Passada", "Todas as Imagens", "Todos os Filmes", "Todos os Documentos"];
pub const SCOPE_H: f32 = 30.0;
pub const TAB_H: f32 = 30.0;
pub const TRASH_BAR_H: f32 = 38.0;

pub fn icon() -> f32 {
    s().icon
}
pub fn cell_min_w() -> f32 {
    96f32.max(s().icon + 38.0)
}
pub fn cell_h() -> f32 {
    s().icon + 56.5
}
pub fn label_w() -> f32 {
    98f32.max(s().icon + 34.0)
}
pub fn virtual_name(v: i32) -> String {
    if (VIEW_SMART..VIEW_SMART + 6).contains(&v) {
        return tr(SMART_NAMES[(v - VIEW_SMART) as usize]);
    }
    if v == VIEW_COMPUTER {
        tr("Este Computador")
    } else if v == VIEW_TRASH {
        tr("Lixeira")
    } else {
        tr(tags::NAMES[v as usize])
    }
}
pub fn same_path(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase()
}
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}
pub fn parent(p: &str) -> String {
    if p.chars().count() <= 3 {
        return String::new();
    }
    if p.starts_with("\\\\") && !p.starts_with("\\\\?\\") {
        let rest = p.trim_end_matches('\\').trim_start_matches('\\');
        if rest.split('\\').filter(|s| !s.is_empty()).count() <= 2 {
            return String::new();
        }
    }
    match p.rfind('\\') {
        None => String::new(),
        Some(k) => {
            let mut r = p[..k].to_string();
            if r.chars().count() == 2 {
                r.push('\\');
            }
            r
        }
    }
}
pub fn file_name(p: &str) -> String {
    p.rsplit('\\').next().unwrap_or(p).to_string()
}
pub fn sh_display_name(path: &str) -> String {
    let mut sfi = SHFILEINFOW::default();
    let pw = wz(path);
    unsafe {
        if SHGetFileInfoW(pc(&pw), Default::default(), Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_DISPLAYNAME) != 0 {
            return from_w(&sfi.szDisplayName);
        }
    }
    path.to_string()
}
pub fn display_name(path: &str) -> String {
    if crate::listing::normalize_drive_root(path).is_some() {
        if !crate::modo_foto() && s_pronto() && !s().hwnd.0.is_null() {
            if let Some(root) = crate::listing::normalize_drive_root(path) {
                let now = unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() };
                if let Some(meta) = s().drive_cache.get(&root) {
                    if now.wrapping_sub(meta.probed_at_ms) > 15_000 {
                        crate::listing::request_drive_probe(s().hwnd, &root, false);
                    }
                    if !meta.label.is_empty() {
                        return meta.label.clone();
                    }
                } else {
                    crate::listing::request_drive_probe(s().hwnd, &root, false);
                }
                return root;
            }
        }
        return sh_display_name(path); // raiz de disco: "Disco Local (C:)"
    }
    if s_pronto() {
        if let Some(e) = s().side.iter().find(|e| !e.header && same_path(&e.path, path)) {
            return e.label.clone();
        }
    }
    file_name(path)
}
pub fn current_title() -> String {
    if s().searching {
        return format!("{}{}\u{201D}", tr("Buscando \u{201C}"), s().search.string());
    }
    if s().tag_view >= 0 {
        virtual_name(s().tag_view)
    } else {
        display_name(&s().folder)
    }
}
/// Na visão de etiqueta os itens podem estar em pastas diferentes; ações do Windows pedem uma pasta só.
pub fn same_folder_as(paths: &[String]) -> Vec<String> {
    let Some(p0) = paths.first() else { return Vec::new() };
    let par = parent(p0);
    paths.iter().filter(|p| same_path(&parent(p), &par)).cloned().collect()
}
pub fn is_drive_hidden(drive_letter: char) -> bool {
    let (mut v, mut cb) = (1u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\Explorer"),
            w!("NoDrives"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut u32 as *mut _),
            Some(&mut cb)
        )
    };
    // NoDrives is a DWORD bitmask: bit 0 = A, bit 1 = B, ... bit 25 = Z
    let bit = drive_letter.to_ascii_uppercase() as u8 - b'A' as u8;
    r == ERROR_SUCCESS && v & (1u32 << bit) != 0
}
pub fn is_dark_mode() -> bool {
    if crate::leopard_theme() || crate::system1_theme() {
        return false; // Leopard: o 10.5 não tinha modo escuro; System 1: preto no branco
    }
    if let Some(d) = crate::foto_escuro() {
        return d;
    }
    comum::app2d::dark()
}
pub fn flash(t: &str) {
    s().flash = t.into();
    s().flash_at = unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() };
    crate::invalidate();
}
pub fn inr(r: &RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
pub fn now_ft() -> u64 {
    let f = unsafe { GetSystemTimeAsFileTime() };
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

// ---- visões, ordem e grupos
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum View {
    #[default]
    Icons,
    List,
    Columns,
    Gallery,
}
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum SortCol {
    #[default]
    Name,
    Size,
    Kind,
    Date,
    Created,
    /// só em "Este Computador": as unidades de A a Z (PR #294)
    Letter,
}
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum GroupBy {
    #[default]
    None,
    Kind,
    Date,
    Size,
    Added,
}
pub fn ext_of(e: &Entry) -> String {
    if e.dir {
        return String::new();
    }
    match e.name.rfind('.') {
        Some(d) => e.name[d + 1..].to_lowercase(),
        None => String::new(),
    }
}
/// Nome do tipo como o Windows descreve ("Imagem PNG", "Arquivo ZIP"...), guardado por extensão.
pub fn kind_name(e: &Entry) -> String {
    if e.dir {
        return tr("Pasta");
    }
    let ext = ext_of(e);
    if let Some(v) = s().kind_cache.get(&ext) {
        return v.clone();
    }
    let mut sfi = SHFILEINFOW::default();
    let nm = wz(&format!("x.{ext}"));
    let r = unsafe {
        if SHGetFileInfoW(pc(&nm), FILE_ATTRIBUTE_NORMAL, Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES) != 0 && sfi.szTypeName[0] != 0 {
            from_w(&sfi.szTypeName)
        } else if ext.is_empty() {
            tr("Documento")
        } else {
            format!("{}{ext}", tr("Arquivo "))
        }
    };
    s().kind_cache.insert(ext, r.clone());
    r
}
/// Leopard: o Finder do 10.5 não tinha grupos (a preferência do usuário fica guardada para os outros temas)
pub fn group_by() -> GroupBy {
    if crate::leopard_theme() {
        GroupBy::None
    } else {
        s().group_by
    }
}
fn day_num(st: &SYSTEMTIME) -> i64 {
    let mut s0 = *st;
    s0.wHour = 0;
    s0.wMinute = 0;
    s0.wSecond = 0;
    s0.wMilliseconds = 0;
    let mut f = FILETIME::default();
    unsafe {
        let _ = SystemTimeToFileTime(&s0, &mut f);
    }
    (((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) / 864_000_000_000) as i64
}
pub fn local_st(ft: u64) -> SYSTEMTIME {
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut l, mut st) = (FILETIME::default(), SYSTEMTIME::default());
    unsafe {
        let _ = comum::windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime(&f, &mut l);
        let _ = FileTimeToSystemTime(&l, &mut st);
    }
    st
}
/// Grupo de um item: (ordem, título). Os títulos seguem o Finder em português.
pub fn group_of(e: &Entry) -> (i32, String) {
    group_of_by(e, group_by())
}
/// o grupo de um item num agrupamento dado (a coluna da direita usa o da pasta dela)
pub fn group_of_by(e: &Entry, gb: GroupBy) -> (i32, String) {
    match gb {
        GroupBy::Kind => {
            if e.dir {
                return (0, tr("Pastas"));
            }
            let x = ext_of(e);
            let is = |l: &[&str]| l.contains(&x.as_str());
            if is(&["exe", "msi", "lnk", "url", "appref-ms", "bat", "cmd", "com"]) {
                (1, tr("Aplicativos"))
            } else if is(&["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "tif", "tiff", "svg", "ico", "raw"]) {
                (2, tr("Imagens"))
            } else if is(&["mp4", "mov", "mkv", "avi", "webm", "wmv", "m4v"]) {
                (3, tr("Filmes"))
            } else if is(&["wav", "mp3", "flac", "aac", "m4a", "ogg", "aif", "aiff", "wma", "mid", "midi"]) {
                (4, tr("Músicas"))
            } else if x == "pdf" {
                (5, tr("Documentos PDF"))
            } else if is(&["txt", "md", "rtf", "doc", "docx", "odt", "log", "csv", "json", "xml"]) {
                (6, tr("Documentos"))
            } else if is(&["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "cab", "iso"]) {
                (7, tr("Arquivos compactados"))
            } else {
                (8, tr("Outros"))
            }
        }
        GroupBy::Date => {
            let n = now_ft();
            let days = (n - n.min(e.mtime)) as f64 / (10_000_000.0 * 86400.0);
            if days < 1.0 {
                (0, tr("Hoje"))
            } else if days < 2.0 {
                (1, tr("Ontem"))
            } else if days < 7.0 {
                (2, tr("Últimos 7 dias"))
            } else if days < 30.0 {
                (3, tr("Últimos 30 dias"))
            } else if days < 365.0 {
                (4, tr("Este ano"))
            } else {
                (5, tr("Mais antigos"))
            }
        }
        GroupBy::Added => {
            // a data em que o arquivo chegou na pasta (criação; sem ela, a modificação)
            let t = if e.ctime != 0 { e.ctime } else { e.mtime };
            let st = local_st(t);
            let now = unsafe { GetLocalTime() };
            let d = day_num(&now) - day_num(&st);
            if d <= 0 {
                (0, tr("Hoje"))
            } else if d == 1 {
                (1, tr("Ontem"))
            } else if d < 7 {
                (2, tr("Últimos 7 Dias"))
            } else if d < 30 {
                (3, tr("Últimos 30 Dias"))
            } else if st.wYear == now.wYear {
                // este ano: um grupo por mês ("Outubro"), o mais novo primeiro
                (4 + (now.wMonth as i32 - st.wMonth as i32), idioma::cap(&idioma::month_name(st.wMonth as i32, false)))
            } else {
                (100 + (now.wYear as i32 - st.wYear as i32), st.wYear.to_string())
            }
        }
        GroupBy::Size => {
            if e.dir {
                (0, tr("Pastas"))
            } else if e.size < 1_000_000 {
                (1, tr("Pequenos (menos de 1 MB)"))
            } else if e.size < 100_000_000 {
                (2, tr("Médios (1 a 100 MB)"))
            } else if e.size < 1_000_000_000 {
                (3, tr("Grandes (100 MB a 1 GB)"))
            } else {
                (4, tr("Enormes (mais de 1 GB)"))
            }
        }
        GroupBy::None => (0, String::new()),
    }
}
/// A cached, null-terminated name compared using Windows logical order.
pub(crate) struct WindowsSortName(Vec<u16>);

impl WindowsSortName {
    pub(crate) fn new(name: &str) -> Self {
        Self(wz(name))
    }
}

impl Ord for WindowsSortName {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        unsafe { StrCmpLogicalW(pc(&self.0), pc(&other.0)) }.cmp(&0)
    }
}

impl PartialOrd for WindowsSortName {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for WindowsSortName {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}

impl Eq for WindowsSortName {}

/// Ordem numérica pura do grupo sem acessar `tr()` / dicionários globais (seguro em thread de fundo).
pub fn group_order_by(e: &Entry, gb: GroupBy) -> i32 {
    match gb {
        GroupBy::Kind => {
            if e.dir {
                return 0;
            }
            let x = ext_of(e);
            let is = |l: &[&str]| l.contains(&x.as_str());
            if is(&["exe", "msi", "lnk", "url", "appref-ms", "bat", "cmd", "com"]) {
                1
            } else if is(&["png", "jpg", "jpeg", "gif", "bmp", "webp", "heic", "tif", "tiff", "svg", "ico", "raw"]) {
                2
            } else if is(&["mp4", "mov", "mkv", "avi", "webm", "wmv", "m4v"]) {
                3
            } else if is(&["wav", "mp3", "flac", "aac", "m4a", "ogg", "aif", "aiff", "wma", "mid", "midi"]) {
                4
            } else if x == "pdf" {
                5
            } else if is(&["txt", "md", "rtf", "doc", "docx", "odt", "log", "csv", "json", "xml"]) {
                6
            } else if is(&["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "cab", "iso"]) {
                7
            } else {
                8
            }
        }
        GroupBy::Date => {
            let n = now_ft();
            let days = (n - n.min(e.mtime)) as f64 / (10_000_000.0 * 86400.0);
            if days < 1.0 {
                0
            } else if days < 2.0 {
                1
            } else if days < 7.0 {
                2
            } else if days < 30.0 {
                3
            } else if days < 365.0 {
                4
            } else {
                5
            }
        }
        GroupBy::Added => {
            let t = if e.ctime != 0 { e.ctime } else { e.mtime };
            let st = local_st(t);
            let now = unsafe { GetLocalTime() };
            let d = day_num(&now) - day_num(&st);
            if d <= 0 {
                0
            } else if d == 1 {
                1
            } else if d < 7 {
                2
            } else if d < 30 {
                3
            } else if st.wYear == now.wYear {
                4 + (now.wMonth as i32 - st.wMonth as i32)
            } else {
                100 + (now.wYear as i32 - st.wYear as i32)
            }
        }
        GroupBy::Size => {
            if e.dir {
                0
            } else if e.size < 1_000_000 {
                1
            } else if e.size < 100_000_000 {
                2
            } else if e.size < 1_000_000_000 {
                3
            } else {
                4
            }
        }
        GroupBy::None => 0,
    }
}
/// comparação "lógica" pura em Rust (números em ordem numérica, sem alocações nem FFI por par)
pub fn cmp_logical(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut ai = 0usize;
    let mut bi = 0usize;
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    while ai < ab.len() && bi < bb.len() {
        let ba = ab[ai];
        let b_b = bb[bi];
        if ba.is_ascii_digit() && b_b.is_ascii_digit() {
            let mut ae = ai + 1;
            while ae < ab.len() && ab[ae].is_ascii_digit() {
                ae += 1;
            }
            let mut be = bi + 1;
            while be < bb.len() && bb[be].is_ascii_digit() {
                be += 1;
            }
            let da = &ab[ai..ae];
            let db = &bb[bi..be];
            let sa = &da[da.iter().position(|&c| c != b'0').unwrap_or(da.len())..];
            let sb = &db[db.iter().position(|&c| c != b'0').unwrap_or(db.len())..];
            let o = sa.len().cmp(&sb.len()).then_with(|| sa.cmp(sb)).then_with(|| da.len().cmp(&db.len()));
            if o != Ordering::Equal {
                return o;
            }
            ai = ae;
            bi = be;
            continue;
        }
        if ba < 0x80 && b_b < 0x80 {
            let o = ba.to_ascii_lowercase().cmp(&b_b.to_ascii_lowercase());
            if o != Ordering::Equal {
                return o;
            }
            ai += 1;
            bi += 1;
        } else {
            let ca = a[ai..].chars().next().unwrap();
            let cb = b[bi..].chars().next().unwrap();
            let o = ca.to_lowercase().cmp(cb.to_lowercase());
            if o != Ordering::Equal {
                return o;
            }
            ai += ca.len_utf8();
            bi += cb.len_utf8();
        }
    }
    (ai < ab.len()).cmp(&(bi < bb.len())).then_with(|| a.cmp(b))
}
/// Nome do tipo usando mapa pré-carregado (para ordenar fora da thread da interface).
pub fn kind_name_cached(e: &Entry, kind_map: &std::collections::HashMap<String, String>) -> String {
    if e.dir {
        return tr("Pasta");
    }
    let ext = ext_of(e);
    if let Some(v) = kind_map.get(&ext) {
        return v.clone();
    }
    if ext.is_empty() {
        tr("Documento")
    } else {
        format!("{}{ext}", tr("Arquivo "))
    }
}
/// Verifica se o barramento físico do volume (ex.: "I") é externo (USB, FireWire, SD, MMC) ou mídia removível.
/// HDs/SSDs externos USB costumam responder DRIVE_FIXED no GetDriveTypeW; IOCTL_STORAGE_QUERY_PROPERTY diferencia.
fn is_external_drive_bus(letter: char) -> bool {
    use comum::windows::Win32::Foundation::CloseHandle;
    use comum::windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use comum::windows::Win32::System::IO::DeviceIoControl;
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    #[repr(C)]
    struct StoragePropertyQuery {
        property_id: u32,
        query_type: u32,
        additional: [u8; 4],
    }
    let dev = wz(&format!("\\\\.\\{}:", letter.to_ascii_uppercase()));
    unsafe {
        let Ok(h) = CreateFileW(pc(&dev), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else {
            return false;
        };
        let q = StoragePropertyQuery { property_id: 0, query_type: 0, additional: [0; 4] };
        let mut buf = [0u8; 256];
        let mut ret = 0u32;
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(&q as *const _ as *const core::ffi::c_void),
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            buf.len() as u32,
            Some(&mut ret),
            None,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok || (ret as usize) < 32 {
            return false;
        }
        let removable_media = buf[10] != 0;
        let bus_type = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]);
        // BusType1394 (4), BusTypeUsb (7), BusTypeSd (12), BusTypeMmc (13)
        removable_media || matches!(bus_type, 4 | 7 | 12 | 13)
    }
}
/// Categoria de unidade em "Este Computador" para ordenar por Tipo:
/// 0 = Disco interno, 1 = Disco externo/removível, 2 = Óptico (CD/DVD), 3 = Rede, 4 = Portátil (MTP/outros).
fn drive_kind_rank(path: &str) -> u8 {
    let b = path.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let ch = (b[0] as char).to_ascii_uppercase();
        let root = wz(&format!("{ch}:\\"));
        let t = unsafe { comum::windows::Win32::Storage::FileSystem::GetDriveTypeW(pc(&root)) };
        return match t {
            3 => {
                if is_external_drive_bus(ch) {
                    1
                } else {
                    0
                }
            }
            2 => 1,
            5 => 2,
            4 => 3,
            _ => 4,
        };
    }
    4
}
type EntrySortKey = (i32, String, u8);

#[inline]
fn entry_sort_key(
    e: &Entry,
    gb: GroupBy,
    col: SortCol,
    computer_view: bool,
    kind_map: &std::collections::HashMap<String, String>,
) -> EntrySortKey {
    (
        if gb != GroupBy::None { group_order_by(e, gb) } else { 0 },
        if col == SortCol::Kind && !computer_view { kind_name_cached(e, kind_map).to_lowercase() } else { String::new() },
        if col == SortCol::Kind && computer_view { drive_kind_rank(&e.path) } else { 0 },
    )
}

fn cmp_entry_with_keys(
    a: &Entry,
    ka: &EntrySortKey,
    b: &Entry,
    kb: &EntrySortKey,
    gb: GroupBy,
    col: SortCol,
    asc: bool,
    computer_view: bool,
    mut cmp_names: impl FnMut() -> std::cmp::Ordering,
) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if gb != GroupBy::None && ka.0 != kb.0 {
        return ka.0.cmp(&kb.0);
    }
    if !matches!(col, SortCol::Date | SortCol::Created) && matches!(gb, GroupBy::Date | GroupBy::Added) {
        let t = |e: &Entry| if gb == GroupBy::Added && e.ctime != 0 { e.ctime } else { e.mtime };
        return t(b).cmp(&t(a)).then_with(cmp_names);
    }
    let mut c = match col {
        SortCol::Letter if computer_view => {
            let up = |p: &str| p.chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or(' ');
            up(&a.path).cmp(&up(&b.path))
        }
        SortCol::Name | SortCol::Letter => {
            if a.dir != b.dir && gb == GroupBy::None {
                return if a.dir { Less } else { Greater };
            }
            cmp_names()
        }
        SortCol::Size => {
            if a.dir != b.dir {
                if a.dir { Less } else { Greater }
            } else {
                a.size.cmp(&b.size)
            }
        }
        SortCol::Kind if computer_view => {
            let up = |p: &str| {
                let b = p.as_bytes();
                if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                    (b[0] as char).to_ascii_uppercase()
                } else {
                    '\u{FFFF}'
                }
            };
            ka.2.cmp(&kb.2).then_with(|| up(&a.path).cmp(&up(&b.path)))
        }
        SortCol::Kind => {
            if a.dir != b.dir && gb == GroupBy::None {
                return if a.dir { Less } else { Greater }; // pastas primeiro, como em Nome e Tamanho
            }
            ka.1.cmp(&kb.1)
        }
        SortCol::Date => a.mtime.cmp(&b.mtime),
        SortCol::Created => a.ctime.cmp(&b.ctime),
    };
    if c == Equal {
        c = cmp_names();
    }
    if asc { c } else { c.reverse() }
}

/// Ordena uma lista de itens sem ler estado global (pode rodar em thread de fundo).
pub fn sort_entries_with(
    mut items: Vec<Entry>,
    gb: GroupBy,
    col: SortCol,
    asc: bool,
    computer_view: bool,
    kind_map: &std::collections::HashMap<String, String>,
) -> Vec<Entry> {
    let keys: Vec<EntrySortKey> = items
        .iter()
        .map(|e| entry_sort_key(e, gb, col, computer_view, kind_map))
        .collect();
    // Only encode labels that are used for sorting or breaking ties.
    let labels: Vec<_> = (0..items.len()).map(|_| OnceCell::new()).collect();
    let compare_labels = |left: usize, right: usize| {
        let name = |index: usize| labels[index].get_or_init(|| WindowsSortName::new(&items[index].label));
        name(left).cmp(name(right))
    };
    let mut idx: Vec<usize> = (0..items.len()).collect();
    idx.sort_by(|&ia, &ib| cmp_entry_with_keys(&items[ia], &keys[ia], &items[ib], &keys[ib], gb, col, asc, computer_view, || compare_labels(ia, ib)));
    let mut out = Vec::with_capacity(items.len());
    let mut taken: Vec<Option<Entry>> = items.drain(..).map(Some).collect();
    for i in idx {
        out.push(taken[i].take().unwrap());
    }
    out
}

#[cfg(test)]
mod sorting_tests {
    use super::*;

    fn windows_name_order(left: &str, right: &str) -> std::cmp::Ordering {
        let left = wz(left);
        let right = wz(right);
        unsafe { StrCmpLogicalW(pc(&left), pc(&right)) }.cmp(&0)
    }

    #[test]
    fn finder_sorting_keeps_windows_name_order_and_sort_preferences() {
        let _guard = crate::estado::TEST_UI.lock().unwrap_or_else(|e| e.into_inner());
        let _watch = crate::watch::TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        assert!(app2d::init());
        let (fonts, ui, icons, body) = crate::create_formats();
        crate::estado::init(fonts, ui, icons, body);

        let labels = [
            "file10.txt",
            "photo.png",
            "Photo.png",
            "ảnh 2.png",
            "z.txt",
            "file02.txt",
            "file2.txt",
            "éclair.txt",
            "Folder 10",
            "Folder 2",
        ];
        let now = now_ft();
        let entries: Vec<_> = labels
            .iter()
            .enumerate()
            .map(|(index, label)| Entry {
                name: (labels.len() - index).to_string(),
                label: label.to_string(),
                path: index.to_string(),
                dir: label.starts_with("Folder"),
                mtime: if index < 5 { now } else { now - 10_000_000 },
                ..Default::default()
            })
            .collect();
        let paths = |entries: &[Entry]| {
            entries.iter().map(|entry| entry.path.clone()).collect::<Vec<_>>()
        };

        for ascending in [true, false] {
            s().sort_col = SortCol::Name;
            s().sort_asc = ascending;
            let mut expected = entries.clone();
            expected.sort_by(|left, right| {
                let order = windows_name_order(&left.label, &right.label);
                right.dir.cmp(&left.dir).then(if ascending { order } else { order.reverse() })
            });
            assert_eq!(paths(&sort_entries(entries.clone(), GroupBy::None)), paths(&expected));
        }

        s().sort_col = SortCol::Date;
        s().sort_asc = true;
        let mut expected = entries.clone();
        expected.sort_by(|left, right| {
            left.mtime.cmp(&right.mtime).then_with(|| windows_name_order(&left.label, &right.label))
        });
        assert_eq!(paths(&sort_entries(entries.clone(), GroupBy::None)), paths(&expected));

        s().sort_col = SortCol::Name;
        let mut expected = entries.clone();
        expected.sort_by(|left, right| {
            right.mtime.cmp(&left.mtime).then_with(|| windows_name_order(&left.label, &right.label))
        });
        assert_eq!(paths(&sort_entries(entries, GroupBy::Date)), paths(&expected));
    }
}

/// Insere `added` em `existing` (já ordenado conforme os mesmos critérios) em O(n + k log k)
/// sem reordenar todo o vetor nem alocar chaves para além de um passe linear (F03).
pub fn merge_sorted_entries_with(
    mut existing: Vec<Entry>,
    added: Vec<Entry>,
    gb: GroupBy,
    col: SortCol,
    asc: bool,
    computer_view: bool,
    kind_map: &std::collections::HashMap<String, String>,
) -> Vec<Entry> {
    if added.is_empty() {
        return existing;
    }
    let added_sorted = sort_entries_with(added, gb, col, asc, computer_view, kind_map);
    if existing.is_empty() {
        return added_sorted;
    }
    let added_keys: Vec<EntrySortKey> = added_sorted
        .iter()
        .map(|e| entry_sort_key(e, gb, col, computer_view, kind_map))
        .collect();
    let added_labels: Vec<_> = (0..added_sorted.len()).map(|_| OnceCell::new()).collect();
    if added_sorted.len() * 32 < existing.len() {
        let mut insert_at = Vec::with_capacity(added_sorted.len());
        let mut pos = 0usize;
        for (j, b) in added_sorted.iter().enumerate() {
            let step = existing[pos..].partition_point(|a| {
                let ka = entry_sort_key(a, gb, col, computer_view, kind_map);
                let cmp_names = || {
                    let la = WindowsSortName::new(&a.label);
                    let lb = added_labels[j].get_or_init(|| WindowsSortName::new(&b.label));
                    la.cmp(lb)
                };
                cmp_entry_with_keys(a, &ka, b, &added_keys[j], gb, col, asc, computer_view, cmp_names) != std::cmp::Ordering::Greater
            });
            pos += step;
            insert_at.push(pos);
        }
        let mut merged = Vec::with_capacity(existing.len() + added_sorted.len());
        let mut ex_it = existing.into_iter();
        let mut emitted = 0usize;
        for (split, b) in insert_at.into_iter().zip(added_sorted) {
            if split > emitted {
                merged.extend(ex_it.by_ref().take(split - emitted));
                emitted = split;
            }
            merged.push(b);
        }
        merged.extend(ex_it);
        return merged;
    }
    let existing_keys: Vec<EntrySortKey> = existing
        .iter()
        .map(|e| entry_sort_key(e, gb, col, computer_view, kind_map))
        .collect();
    let existing_labels: Vec<_> = (0..existing.len()).map(|_| OnceCell::new()).collect();
    let mut merged = Vec::with_capacity(existing.len() + added_sorted.len());
    let mut i = 0usize;
    let mut j = 0usize;
    let mut ex_it = existing.drain(..);
    let mut ad_it = added_sorted.into_iter();
    let mut cur_ex = ex_it.next();
    let mut cur_ad = ad_it.next();
    while let (Some(a), Some(b)) = (cur_ex.as_ref(), cur_ad.as_ref()) {
        let cmp_names = || {
            let la = existing_labels[i].get_or_init(|| WindowsSortName::new(&a.label));
            let lb = added_labels[j].get_or_init(|| WindowsSortName::new(&b.label));
            la.cmp(lb)
        };
        if cmp_entry_with_keys(a, &existing_keys[i], b, &added_keys[j], gb, col, asc, computer_view, cmp_names) != std::cmp::Ordering::Greater {
            merged.push(cur_ex.take().unwrap());
            i += 1;
            cur_ex = ex_it.next();
        } else {
            merged.push(cur_ad.take().unwrap());
            j += 1;
            cur_ad = ad_it.next();
        }
    }
    if let Some(a) = cur_ex {
        merged.push(a);
        merged.extend(ex_it);
    }
    if let Some(b) = cur_ad {
        merged.push(b);
        merged.extend(ad_it);
    }
    merged
}

/// Ordena items na ordem em que aparecem (grupo, depois a coluna escolhida).
pub fn sort_items() {
    let items = std::mem::take(&mut s().items);
    s().items = sort_entries(items, group_by());
    crate::vistas::clear_child(); // a ordem pode ter mudado: a coluna da direita é lida de novo, na ordem nova
}
/// Ordena uma lista de itens com o agrupamento `gb` e a ordem escolhida (coluna e sentido).
/// GitHub #11: a coluna da direita (a pasta selecionada no modo Colunas) também passa por aqui; antes ela vinha
/// na ordem da leitura (pastas primeiro, por nome) e só mudava quando a pessoa entrava nela.
pub fn sort_entries(items: Vec<Entry>, gb: GroupBy) -> Vec<Entry> {
    let (col, asc, computer) = (s().sort_col, s().sort_asc, s().tag_view == VIEW_COMPUTER);
    if col == SortCol::Kind {
        for e in &items {
            let _ = kind_name(e); // garante que todas as extensões estão no kind_cache antes do sort
        }
    }
    sort_entries_with(items, gb, col, asc, computer, &s().kind_cache)
}

pub fn merge_sorted_entries(existing: Vec<Entry>, added: Vec<Entry>, gb: GroupBy) -> Vec<Entry> {
    let (col, asc, computer) = (s().sort_col, s().sort_asc, s().tag_view == VIEW_COMPUTER);
    if col == SortCol::Kind {
        for e in &existing {
            let _ = kind_name(e);
        }
        for e in &added {
            let _ = kind_name(e);
        }
    }
    merge_sorted_entries_with(existing, added, gb, col, asc, computer, &s().kind_cache)
}
/// Linhas da lista: cabeçalhos de grupo e itens, com a posição vertical de cada uma.
#[derive(Clone)]
pub struct ListRow {
    pub item: i32,
    pub title: String,
    pub y: f32,
    pub h: f32,
}
pub fn list_row_h() -> f32 {
    if crate::leopard_theme() {
        19.0
    } else if s().list_large {
        36.0
    } else {
        24.0
    }
}
pub fn list_icon() -> f32 {
    if crate::leopard_theme() {
        16.0
    } else if s().list_large {
        32.0
    } else {
        16.0
    }
}
pub fn build_rows() {
    if !s().rows_dirty {
        return;
    }
    let gb = group_by();
    let mut rows = Vec::new();
    let mut of = vec![-1; s().items.len()];
    let mut y = 0.0;
    let mut last = -1;
    let rh = list_row_h();
    for i in 0..s().items.len() {
        if gb != GroupBy::None {
            let g = group_of(&s().items[i]);
            if g.0 != last {
                rows.push(ListRow { item: -1, title: g.1, y, h: list_lay::GROUP_H });
                y += list_lay::GROUP_H;
                last = g.0;
            }
        }
        of[i] = rows.len() as i32;
        rows.push(ListRow { item: i as i32, title: String::new(), y, h: rh });
        y += rh;
    }
    s().rows = rows;
    s().row_of_item = of;
    s().rows_dirty = false;
}

// ---- layout
pub fn client_dip() -> (f32, f32) {
    if let Some(f) = s().foto {
        return f;
    }
    let mut rc = RECT::default();
    unsafe {
        let _ = comum::windows::Win32::UI::WindowsAndMessaging::GetClientRect(s().hwnd, &mut rc);
    }
    (rc.right as f32 / s().scale, rc.bottom as f32 / s().scale)
}
pub fn scope_bar_h() -> f32 {
    if s().searching {
        SCOPE_H
    } else {
        0.0
    }
}
pub fn tab_bar_h() -> f32 {
    if s().tabs.len() > 1 {
        TAB_H
    } else {
        0.0
    }
}
pub fn trash_bar_h() -> f32 {
    if s().tag_view == VIEW_TRASH {
        TRASH_BAR_H
    } else {
        0.0
    }
}
/// fim das barras de cima
pub fn top_h() -> f32 {
    s().lay.toolbar_h + tab_bar_h() + scope_bar_h() + trash_bar_h() + crate::cover::cover_flow_h()
}
pub fn content_rect() -> RectF {
    let (w_, h) = client_dip();
    let top = top_h() + if s().view == View::List { s().lay.header_h } else { 0.0 };
    rf(s().lay.sidebar_w, top, w_, h - s().lay.footer_h)
}
/// Colunas da lista (Nome | Tamanho | Tipo | Data de Modificação | Data de Criação), conforme as Opções de
/// Visualização; se faltar espaço, somem na ordem criação, tipo, modificação, tamanho.
#[derive(Clone, Copy, Default)]
pub struct ListCols {
    pub name_l: f32,
    pub name_r: f32,
    pub size_l: f32,
    pub size_r: f32,
    pub kind_l: f32,
    pub kind_r: f32,
    pub date_l: f32,
    pub date_r: f32,
    pub cr_l: f32,
    pub cr_r: f32,
    pub size: bool,
    pub kind: bool,
    pub date: bool,
    pub created: bool,
}
pub fn cols() -> ListCols {
    use list_lay::*;
    let c = content_rect();
    let mut k = ListCols { size: s().col_size, kind: s().col_kind, date: s().col_date, created: s().col_created, ..Default::default() };
    let avail = (c.right - c.left) - 300.0; // o nome fica com pelo menos isso
    let need = |k: &ListCols| (if k.size { SIZE_W + 12.0 } else { 0.0 }) + (if k.kind { KIND_W } else { 0.0 }) + (if k.date { DATE_W } else { 0.0 }) + (if k.created { DATE_W } else { 0.0 });
    for f in 0..4 {
        if need(&k) > avail {
            match f {
                0 => k.created = false,
                1 => k.kind = false,
                2 => k.date = false,
                _ => k.size = false,
            }
        }
    }
    let mut x = c.right - 16.0;
    k.cr_r = x;
    k.cr_l = if k.created { x - DATE_W } else { x };
    x = k.cr_l;
    k.date_r = x;
    k.date_l = if k.date { x - DATE_W } else { x };
    x = k.date_l;
    k.kind_r = x;
    k.kind_l = if k.kind { x - KIND_W } else { x };
    x = k.kind_l;
    k.size_r = if k.size { x - 12.0 } else { x };
    k.size_l = if k.size { k.size_r - SIZE_W } else { x };
    x = k.size_l;
    k.name_l = c.left + 26.0;
    k.name_r = x - 12.0;
    k
}
/// Colunas: item selecionado sozinho (abre a coluna da direita) e o que aparece ali.
pub fn single_selected() -> i32 {
    let mut f = -1;
    for (i, e) in s().items.iter().enumerate() {
        if e.sel {
            if f >= 0 {
                return -1;
            }
            f = i as i32;
        }
    }
    f
}
#[derive(Clone, Copy, PartialEq)]
pub enum RightPane {
    None,
    Child,
    Preview,
}
fn col_right_pane_for(drag: Drag, band_mods: u32, single: Option<&Entry>, col_preview: bool) -> RightPane {
    if drag == Drag::Band && band_mods == 0 {
        return RightPane::None;
    }
    match single {
        Some(e) if e.dir => RightPane::Child,
        Some(_) if col_preview => RightPane::Preview,
        _ => RightPane::None,
    }
}
pub fn col_right_pane() -> RightPane {
    let k = single_selected();
    let single = (k >= 0).then(|| &s().items[k as usize]);
    col_right_pane_for(s().drag, s().band_mods, single, s().col_preview)
}
#[cfg(test)]
mod column_right_pane_tests {
    use super::*;

    #[test]
    fn suppresses_right_pane_during_unmodified_band_drag() {
        let dir = Entry { dir: true, ..Default::default() };
        let file = Entry::default();
        assert!(col_right_pane_for(Drag::Band, 0, Some(&dir), true) == RightPane::None);
        assert!(col_right_pane_for(Drag::Band, 0, Some(&file), true) == RightPane::None);
        assert!(col_right_pane_for(Drag::Band, 1, Some(&dir), true) == RightPane::Child);
        assert!(col_right_pane_for(Drag::None, 0, Some(&dir), true) == RightPane::Child);
        assert!(col_right_pane_for(Drag::None, 0, Some(&file), true) == RightPane::Preview);
        assert!(col_right_pane_for(Drag::None, 0, Some(&file), false) == RightPane::None);
        assert!(col_right_pane_for(Drag::None, 0, None, true) == RightPane::None);
    }
}
/// Rolagem horizontal automática para a coluna mais à direita ficar visível.
pub fn col_max_x() -> f32 {
    let c = content_rect();
    let rp = col_right_pane();
    let total = (s().col_trail.len() + 1) as f32 * col_lay::col_w() + match rp {
        RightPane::Child => col_lay::col_w(),
        RightPane::Preview => col_lay::PREVIEW_W,
        RightPane::None => 0.0,
    };
    (total - (c.right - c.left)).max(0.0)
}
/// Posicao escolhida pelo usuario, ou a ultima coluna por padrao.
pub fn col_scroll_x() -> f32 {
    let max = col_max_x();
    let alvo = s().col_offset.unwrap_or(max).clamp(0.0, max);
    if !comum::liquido::ligado() || comum::liquido::reduzir_movimento() {
        return alvo;
    }
    // "Animações líquidas": as colunas deslizam até o lugar numa mola SMOOTH do rust-glass (interrompível)
    thread_local! {
        static MOLA: std::cell::RefCell<(comum::liquido::Spring, comum::liquido::Relogio, bool)> = std::cell::RefCell::new(Default::default());
    }
    MOLA.with(|m| {
        let mut m = m.borrow_mut();
        if !m.2 {
            m.0 = comum::liquido::Spring::new(alvo);
            m.2 = true;
        }
        let dt = m.1.dt();
        if m.0.step_within(alvo, comum::liquido::Tuning::SMOOTH, dt, 0.05) {
            crate::invalidate();
        } else {
            m.1.parar();
        }
        m.0.value
    })
}
// Na borda direita, a próxima coluna ou prévia deve continuar visível.
fn column_offset(x: f32, max: f32) -> Option<f32> {
    (max > 0.0 && x < max).then(|| x.max(0.0))
}
pub fn col_scroll_to(x: f32) {
    s().col_offset = column_offset(x, col_max_x());
}

#[test]
fn horizontal_scroll_follows_right_edge_and_clamps_left() {
    assert_eq!(column_offset(0.0, 0.0), None);
    assert_eq!(column_offset(-20.0, 90.0), Some(0.0));
    assert_eq!(column_offset(32.5, 90.0), Some(32.5));
    assert_eq!(column_offset(90.0, 90.0), None);
    assert_eq!(column_offset(110.0, 90.0), None);
}
/// Faixa e indicador da barra horizontal, em coordenadas da janela.
pub fn col_scrollbar() -> Option<(RectF, RectF)> {
    let c = content_rect();
    let max = col_max_x();
    let width = c.right - c.left - 12.0;
    if max <= 0.0 || width <= 0.0 || c.bottom - c.top < 16.0 { return None; }
    let track = rf(c.left + 6.0, c.bottom - 14.0, c.right - 6.0, c.bottom);
    let thumb_w = (width * (c.right - c.left) / (c.right - c.left + max)).clamp(24.0_f32.min(width), width);
    let x = track.left + (width - thumb_w) * col_scroll_x() / max;
    Some((track, rf(x, c.bottom - 8.0, x + thumb_w, c.bottom - 3.0)))
}
/// borda esquerda da coluna k
pub fn col_x(k: usize) -> f32 {
    s().lay.sidebar_w + k as f32 * col_lay::col_w() - col_scroll_x()
}
pub fn active_col_x() -> f32 {
    col_x(s().col_trail.len())
}
/// o ponteiro em cima da divisória à direita de alguma coluna (a ativa inclusive)
pub fn na_divisoria_coluna(p: Ponto) -> bool {
    if s().view != View::Columns || !inr(&content_rect(), p) {
        return false;
    }
    (0..=s().col_trail.len()).any(|k| (p.x - (col_x(k) + col_lay::col_w())).abs() <= 4.0)
}
/// Galeria: área da prévia grande e faixa de miniaturas embaixo (coordenadas de documento).
pub fn strip_top_doc() -> f32 {
    let c = content_rect();
    (c.bottom - c.top) - gal_lay::STRIP_H
}
pub fn columns() -> i32 {
    match s().view {
        View::List | View::Columns => 1,
        View::Gallery => (s().items.len() as i32).max(1), // uma fileira só
        View::Icons => {
            let c = content_rect();
            (((c.right - c.left - 2.0 * lay::GRID_PAD_X) / cell_min_w()) as i32).max(1)
        }
    }
}
pub fn cell_w() -> f32 {
    cell_min_w() // passo fixo, como no Finder
}
/// alinhada à esquerda, como no Finder
pub fn grid_left() -> f32 {
    content_rect().left + lay::GRID_PAD_X
}
pub fn doc_height() -> f32 {
    match s().view {
        View::List => {
            build_rows();
            s().rows.last().map(|r| r.y + r.h + 8.0).unwrap_or(0.0)
        }
        View::Columns => s().items.len() as f32 * col_lay::ROW_H + 8.0,
        View::Gallery => {
            let c = content_rect();
            c.bottom - c.top
        }
        View::Icons => {
            let cols = columns();
            let rows = (s().items.len() as i32 + cols - 1) / cols;
            rows as f32 * cell_h() + 2.0 * lay::GRID_PAD
        }
    }
}
pub fn max_scroll() -> f32 {
    let c = content_rect();
    (doc_height() - (c.bottom - c.top)).max(0.0)
}
/// Retângulos em coordenadas de documento (sem a rolagem); somar c.top - scroll para a tela.
pub fn cell_doc(i: usize) -> RectF {
    match s().view {
        View::List => {
            build_rows();
            let c = content_rect();
            let r = &s().rows[s().row_of_item[i] as usize];
            rf(c.left, r.y, c.right, r.y + r.h)
        }
        View::Columns => {
            let x = active_col_x();
            rf(x, i as f32 * col_lay::ROW_H + 4.0, x + col_lay::col_w(), (i + 1) as f32 * col_lay::ROW_H + 4.0)
        }
        View::Gallery => {
            let c = content_rect();
            let x = c.left + 16.0 + i as f32 * gal_lay::STEP - s().gallery_x;
            let y = strip_top_doc() + 12.0;
            rf(x, y, x + gal_lay::STEP, y + gal_lay::THUMB + 16.0)
        }
        View::Icons => {
            let cols = columns() as usize;
            let cw = cell_w();
            let x = grid_left() + (i % cols) as f32 * cw;
            let y = lay::GRID_PAD + (i / cols) as f32 * cell_h();
            rf(x, y, x + cw, y + cell_h())
        }
    }
}
pub fn to_view(r: RectF) -> RectF {
    let dy = content_rect().top - s().scroll;
    rf(r.left, r.top + dy, r.right, r.bottom + dy)
}
pub fn icon_doc(i: usize) -> RectF {
    let r = cell_doc(i);
    let cy = (r.top + r.bottom) / 2.0;
    match s().view {
        View::List => {
            let x = cols().name_l;
            let li = list_icon();
            rf(x, cy - li / 2.0, x + li, cy + li / 2.0)
        }
        View::Columns => rf(r.left + 12.0, cy - col_lay::ICON / 2.0, r.left + 12.0 + col_lay::ICON, cy + col_lay::ICON / 2.0),
        View::Gallery => {
            let x = r.left + (gal_lay::STEP - gal_lay::THUMB) / 2.0;
            rf(x, r.top + 6.0, x + gal_lay::THUMB, r.top + 6.0 + gal_lay::THUMB)
        }
        View::Icons => {
            let cx = (r.left + r.right) / 2.0;
            rf(cx - icon() / 2.0, r.top + 4.0, cx + icon() / 2.0, r.top + 4.0 + icon())
        }
    }
}
/// Galeria: retângulo da prévia grande e do nome embaixo dela (documento).
pub fn gallery_preview_doc() -> RectF {
    let c = content_rect();
    let bottom = strip_top_doc() - 64.0;
    rf(c.left + 24.0, 20.0, c.right - 24.0, bottom.max(60.0))
}
pub fn label_doc(i: usize) -> RectF {
    let r = cell_doc(i);
    match s().view {
        View::List => {
            let k = cols();
            rf(k.name_l + list_icon() + 8.0, r.top, k.name_r, r.bottom)
        }
        View::Columns => rf(r.left + if s().col_icons { 12.0 + col_lay::ICON + 7.0 } else { 14.0 }, r.top, r.right - 22.0, r.bottom),
        View::Gallery => {
            let pv = gallery_preview_doc();
            rf(pv.left, pv.bottom + 10.0, pv.right, pv.bottom + 32.0)
        }
        View::Icons => {
            let cx = (r.left + r.right) / 2.0;
            let y = r.top + 4.0 + icon() + 6.0;
            rf(cx - label_w() / 2.0, y, cx + label_w() / 2.0, y + lay::LABEL_H)
        }
    }
}
pub fn hit_item(p: Ponto) -> i32 {
    hit_item_ex(p, false)
}
/// range: Shift+clique (PR #481, Jop3r) — na visão de ícones vale a caixa inteira de ícone + nome, sem o vão entre eles
pub fn hit_item_ex(p: Ponto, range: bool) -> i32 {
    let c = content_rect();
    if !inr(&c, p) {
        return -1;
    }
    let d = pt(p.x, p.y - c.top + s().scroll);
    let n = s().items.len();
    match s().view {
        View::List => {
            // a linha toda responde, como no Finder
            build_rows();
            let rows = &s().rows;
            let k = rows.partition_point(|r| r.y <= d.y);
            if k == 0 {
                return -1;
            }
            let r = &rows[k - 1];
            if d.y < r.y + r.h {
                r.item
            } else {
                -1
            }
        }
        View::Columns => {
            // só a coluna ativa (as outras são tratadas no clique)
            let x = active_col_x();
            if p.x < x || p.x >= x + col_lay::col_w() || d.y < 4.0 {
                return -1;
            }
            let i = ((d.y - 4.0) / col_lay::ROW_H) as usize;
            if i < n {
                i as i32
            } else {
                -1
            }
        }
        View::Gallery => {
            let st = strip_top_doc();
            if d.y < st + 12.0 || d.y > st + 12.0 + gal_lay::THUMB + 16.0 {
                return -1;
            }
            let i = ((d.x - c.left - 16.0 + s().gallery_x) / gal_lay::STEP).floor() as i32;
            if d.x >= c.left + 16.0 && i >= 0 && (i as usize) < n {
                i
            } else {
                -1
            }
        }
        View::Icons => {
            let cols = columns();
            let row = ((d.y - lay::GRID_PAD) / cell_h()).floor() as i32;
            if d.x < grid_left() {
                return -1;
            }
            let colx = ((d.x - grid_left()) / cell_w()) as i32;
            if d.y < lay::GRID_PAD || colx < 0 || colx >= cols {
                return -1;
            }
            let i = row * cols + colx;
            if i < 0 || i as usize >= n {
                return -1;
            }
            let (icon, label) = (inflate(icon_doc(i as usize), 4.0), label_doc(i as usize));
            if range {
                let caixa = rf(icon.left.min(label.left), icon.top, icon.right.max(label.right), label.bottom);
                if inr(&caixa, d) {
                    return i;
                }
            }
            if inr(&icon, d) || inr(&label, d) {
                i
            } else {
                -1
            }
        }
    }
}
pub fn set_scroll(y: f32) {
    let v = y.clamp(0.0, max_scroll());
    s().scroll = v;
    s().scroll_target = v;
}
pub fn gallery_max_x() -> f32 {
    let c = content_rect();
    (s().items.len() as f32 * gal_lay::STEP + 32.0 - (c.right - c.left)).max(0.0)
}
pub fn ensure_visible(i: i32) {
    if i < 0 {
        return;
    }
    let c = content_rect();
    if s().view == View::Gallery {
        // centraliza a miniatura na faixa
        let x = 16.0 + i as f32 * gal_lay::STEP + gal_lay::STEP / 2.0 - (c.right - c.left) / 2.0;
        s().gallery_x = x.clamp(0.0, gallery_max_x());
        return;
    }
    let r = cell_doc(i as usize);
    let h = c.bottom - c.top;
    let m = if s().view == View::Icons { 8.0 } else { 0.0 };
    if r.top - m < s().scroll {
        set_scroll(r.top - m);
    } else if r.bottom + m > s().scroll + h {
        set_scroll(r.bottom + m - h);
    }
}

// ---- barra lateral (seções recolhíveis: itens ocultos não ocupam espaço). O primeiro cabeçalho é colado no topo;
// os seguintes ganham um respiro extra acima (o Mac separa bem as seções).
pub fn side_header_gap(k: usize) -> f32 {
    if k == 0 {
        0.0
    } else if s().tahoe_lay {
        13.0
    } else {
        9.0
    }
}
pub fn side_row_h(k: usize) -> f32 {
    let e = &s().side[k];
    if e.hidden {
        0.0
    } else if e.header {
        s().lay.side_hdr_h + side_header_gap(k)
    } else {
        s().lay.side_row_h
    }
}
pub fn side_row_top(k: usize) -> f32 {
    let mut y = s().lay.side_top - s().side_scroll;
    for j in 0..k {
        y += side_row_h(j);
    }
    y
}
pub fn side_max_scroll() -> f32 {
    let total: f32 = (0..s().side.len()).map(side_row_h).sum();
    (total + 12.0 - (client_dip().1 - s().lay.side_top)).max(0.0)
}
/// Linha da barra lateral sob o ponto (item ou cabeçalho), ou -1.
pub fn hit_side_row(p: Ponto) -> i32 {
    if p.x >= s().lay.sidebar_w || p.y < s().lay.side_top {
        return -1;
    }
    let mut y = s().lay.side_top - s().side_scroll;
    for k in 0..s().side.len() {
        let h = side_row_h(k);
        if h > 0.0 && p.y >= y && p.y < y + h {
            return k as i32;
        }
        y += h;
    }
    -1
}
/// só itens (pastas)
pub fn hit_side(p: Ponto) -> i32 {
    let k = hit_side_row(p);
    if k >= 0 && !s().side[k as usize].header {
        k
    } else {
        -1
    }
}
/// Posição de inserção nos favoritos para um ponto vertical (metade de cima de um item = antes dele).
pub fn fav_insert_at(y: f32) -> i32 {
    let mut last = -1;
    for k in 0..s().side.len() {
        let e = &s().side[k];
        if e.fav < 0 || e.hidden {
            continue;
        }
        if y < side_row_top(k) + s().lay.side_row_h / 2.0 {
            return e.fav;
        }
        last = e.fav;
    }
    last + 1
}
pub fn toggle_section(header: usize) {
    let c = !s().side[header].collapsed;
    s().side[header].collapsed = c;
    let mut k = header + 1;
    while k < s().side.len() && !s().side[k].header {
        s().side[k].hidden = c;
        k += 1;
    }
    s().side_scroll = s().side_scroll.min(side_max_scroll());
}
#[allow(unused)]
fn _uso(_: PCWSTR) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;
    use std::collections::HashMap;

    #[test]
    fn cmp_logical_matches_natural_order_and_invariants() {
        let mut names = vec![
            "file10.txt",
            "file2.txt",
            "file1.txt",
            "file01.txt",
            "File3.txt",
            "a99999999999999999999999999999.txt",
            "a100000000000000000000000000000.txt",
            "Álbum 2.jpg",
            "álbum 10.jpg",
            "readme",
            "readme.md",
        ];
        names.sort_by(|a, b| cmp_logical(a, b));
        let pos = |s: &str| names.iter().position(|&x| x == s).unwrap();
        assert!(pos("file1.txt") < pos("file01.txt"));
        assert!(pos("file01.txt") < pos("file2.txt"));
        assert!(pos("file2.txt") < pos("File3.txt"));
        assert!(pos("File3.txt") < pos("file10.txt"));
        assert!(pos("a99999999999999999999999999999.txt") < pos("a100000000000000000000000000000.txt"));
        assert!(pos("Álbum 2.jpg") < pos("álbum 10.jpg"));
        assert!(pos("readme") < pos("readme.md"));

        // Antisymmetry & transitivity over all pairs
        for i in 0..names.len() {
            assert_eq!(cmp_logical(names[i], names[i]), Ordering::Equal);
            for j in (i + 1)..names.len() {
                assert_eq!(cmp_logical(names[i], names[j]), Ordering::Less, "{} vs {}", names[i], names[j]);
                assert_eq!(cmp_logical(names[j], names[i]), Ordering::Greater, "{} vs {}", names[j], names[i]);
            }
        }
    }

    #[test]
    fn sort_entries_with_20k_items_dirs_first_and_fast() {
        let mut entries = Vec::with_capacity(20_000);
        for i in (0..20_000).rev() {
            let dir = i % 10 == 0;
            let name = if dir { format!("dir_{i}") } else { format!("file_{i}.txt") };
            entries.push(Entry { name: name.clone(), label: name, dir, ..Default::default() });
        }
        let t0 = std::time::Instant::now();
        let sorted = sort_entries_with(entries, GroupBy::None, SortCol::Name, true, false, &HashMap::new());
        let elapsed = t0.elapsed();
        assert_eq!(sorted.len(), 20_000);
        assert!(sorted[0].dir);
        assert!(!sorted[19_999].dir);
        assert_eq!(sorted[0].name, "dir_0");
        assert!(elapsed.as_millis() < 2000, "sort took {:?}", elapsed);
    }

    #[test]
    fn cmp_logical_unicode_length_diff_is_strict_weak_order() {
        // '\u{212A}' (Kelvin sign, 3 bytes) folds to 'k' (1 byte); comparing total UTF-8 len would break transitivity
        let mut items = vec![
            "\u{212A}a_kelvin_3bytes",
            "ka_ascii",
            "k_short",
            "\u{212A}_kelvin",
            "Kb",
            "a\u{212A}2",
            "ak10",
            "ak2",
            "A",
            "a",
        ];
        items.sort_by(|a, b| cmp_logical(a, b));
        for i in 0..items.len() {
            assert_eq!(cmp_logical(items[i], items[i]), Ordering::Equal);
            for j in (i + 1)..items.len() {
                assert_eq!(cmp_logical(items[i], items[j]), Ordering::Less, "{} vs {}", items[i], items[j]);
                assert_eq!(cmp_logical(items[j], items[i]), Ordering::Greater, "{} vs {}", items[j], items[i]);
                for k in (j + 1)..items.len() {
                    assert_eq!(cmp_logical(items[i], items[k]), Ordering::Less, "{} vs {}", items[i], items[k]);
                }
            }
        }
    }

    #[test]
    fn group_order_by_matches_group_of_by() {
        let now = now_ft();
        let samples = vec![
            Entry { name: "dir".into(), dir: true, mtime: now, ctime: now, ..Default::default() },
            Entry { name: "app.exe".into(), size: 500, mtime: now, ctime: now, ..Default::default() },
            Entry { name: "pic.png".into(), size: 2_000_000, mtime: now.saturating_sub(3 * 864_000_000_000), ctime: now.saturating_sub(3 * 864_000_000_000), ..Default::default() },
            Entry { name: "doc.pdf".into(), size: 200_000_000, mtime: now.saturating_sub(40 * 864_000_000_000), ctime: 0, ..Default::default() },
            Entry { name: "big.bin".into(), size: 2_000_000_000, mtime: now.saturating_sub(400 * 864_000_000_000), ctime: now.saturating_sub(400 * 864_000_000_000), ..Default::default() },
        ];
        for gb in [GroupBy::None, GroupBy::Kind, GroupBy::Date, GroupBy::Size, GroupBy::Added] {
            for e in &samples {
                assert_eq!(group_order_by(e, gb), group_of_by(e, gb).0);
            }
        }
    }

    #[test]
    fn parent_stops_at_unc_share_root() {
        assert_eq!(parent("\\\\192.168.208.131\\PublicShare"), "");
        assert_eq!(parent("\\\\192.168.208.131\\PublicShare\\"), "");
        assert_eq!(parent("\\\\192.168.208.131\\PublicShare\\Sub"), "\\\\192.168.208.131\\PublicShare");
        assert_eq!(parent("C:\\"), "");
        assert_eq!(parent("C:\\Users"), "C:\\");
    }

    #[test]
    fn merge_sorted_entries_matches_full_sort_across_columns_and_groups() {
        let now = now_ft();
        let kind_map = std::collections::HashMap::from([
            (".txt".into(), "Text Document".into()),
            (".png".into(), "PNG Image".into()),
            (".exe".into(), "Application".into()),
        ]);
        let make = |idx: usize, dir: bool| {
            let ext = match idx % 3 {
                0 => ".txt",
                1 => ".png",
                _ => ".exe",
            };
            let name = if dir { format!("dir_{idx}") } else { format!("file_{idx}{ext}") };
            Entry {
                path: format!("C:\\test\\{name}"),
                label: name.clone(),
                name,
                dir,
                size: (idx as u64) * 512_000,
                mtime: now.saturating_sub((idx as u64) * 86_400_000_000),
                ctime: now.saturating_sub(((idx + 2) as u64) * 86_400_000_000),
                ..Default::default()
            }
        };
        let existing_raw: Vec<Entry> = (0..16).map(|i| make(i * 2, i % 4 == 0)).collect();
        let added_raw: Vec<Entry> = (0..10).map(|i| make(i * 2 + 1, i % 3 == 0)).collect();

        for gb in [GroupBy::None, GroupBy::Kind, GroupBy::Date, GroupBy::Size, GroupBy::Added] {
            for col in [SortCol::Name, SortCol::Size, SortCol::Date, SortCol::Created, SortCol::Kind, SortCol::Letter] {
                for asc in [true, false] {
                    let mut combined = existing_raw.clone();
                    combined.extend(added_raw.clone());
                    let expected = sort_entries_with(combined, gb, col, asc, false, &kind_map);

                    let existing_sorted = sort_entries_with(existing_raw.clone(), gb, col, asc, false, &kind_map);
                    let merged = merge_sorted_entries_with(existing_sorted, added_raw.clone(), gb, col, asc, false, &kind_map);

                    let exp_paths: Vec<&str> = expected.iter().map(|e| e.path.as_str()).collect();
                    let mer_paths: Vec<&str> = merged.iter().map(|e| e.path.as_str()).collect();
                    assert_eq!(mer_paths, exp_paths, "mismatch for gb={gb:?}, col={col:?}, asc={asc}");
                }
            }
        }
    }

    #[test]
    fn benchmark_100k_entries_and_burst_patches() {
        let now = now_ft();
        let kind_map = std::collections::HashMap::new();
        let mut initial = Vec::with_capacity(100_000);
        for i in 0..100_000usize {
            let dir = i % 20 == 0;
            let name = if dir { format!("folder_{i:06}") } else { format!("item_{i:06}.dat") };
            initial.push(Entry {
                path: format!("C:\\bench\\{name}"),
                label: name.clone(),
                name,
                dir,
                size: (i as u64) * 1024,
                mtime: now.saturating_sub((i as u64) * 10_000_000),
                ctime: now,
                ..Default::default()
            });
        }

        let t_sort = std::time::Instant::now();
        let mut list = sort_entries_with(initial, GroupBy::None, SortCol::Name, true, false, &kind_map);
        let sort_ms = t_sort.elapsed().as_millis();

        let t_burst = std::time::Instant::now();
        for round in 0..20usize {
            let base = round * 50;
            let remove_names: std::collections::HashSet<String> = (base..base + 50)
                .map(|i| {
                    let dir = i % 20 == 0;
                    if dir { format!("folder_{i:06}") } else { format!("item_{i:06}.dat") }
                })
                .collect();
            list.retain(|e| !remove_names.contains(&e.name));
            let added: Vec<Entry> = (0..50usize)
                .map(|k| {
                    let id = 200_000 + base + k;
                    let name = format!("patch_{id:06}.dat");
                    Entry {
                        path: format!("C:\\bench\\{name}"),
                        label: name.clone(),
                        name,
                        dir: false,
                        size: (id as u64) * 1024,
                        mtime: now,
                        ctime: now,
                        ..Default::default()
                    }
                })
                .collect();
            list = merge_sorted_entries_with(list, added, GroupBy::None, SortCol::Name, true, false, &kind_map);
        }
        let burst_ms = t_burst.elapsed().as_millis();
        println!("F03 bench: 100k initial sort={sort_ms}ms, 20x50 burst merge={burst_ms}ms (len={})", list.len());

        assert_eq!(list.len(), 100_000);
        let check = sort_entries_with(list.clone(), GroupBy::None, SortCol::Name, true, false, &kind_map);
        assert_eq!(
            list.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(),
            check.iter().map(|e| e.path.as_str()).collect::<Vec<_>>()
        );
        assert!(burst_ms < 4000, "20x50 burst merge on 100k items took {burst_ms}ms");
    }
}
