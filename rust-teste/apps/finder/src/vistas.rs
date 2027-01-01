//! main.cpp (3ª parte): visões especiais (etiquetas, Este Computador, Lixeira, "Buscar por" do Leopard), a busca no
//! computador, voltar/avançar, as colunas, abrir, renomear, desfazer e nova pasta.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::Ordering;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Diagnostics::Debug::MessageBeep;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Shell::Common::*;
use comum::windows::Win32::UI::Shell::PropertiesSystem::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::base::*;
use crate::estado::*;
use crate::pasta::*;
use crate::{search, tags, thumbs};

pub fn load_tag_items() {
    s().all.clear();
    let tv = s().tag_view;
    if tv == VIEW_TRASH {
        load_trash();
        return;
    }
    if (VIEW_SMART..VIEW_SMART + 6).contains(&tv) {
        // Leopard, "Buscar por": a busca pronta no índice
        let mut v = Vec::new();
        search::smart(tv - VIEW_SMART, 400, &mut |p: &str| {
            if let Some(e) = entry_from_path(p) {
                v.push(e);
            }
            true
        });
        s().all = v;
        return;
    }
    if tv == VIEW_COMPUTER {
        // discos fixos, removíveis e de rede, na ordem das letras
        let drives = unsafe { comum::windows::Win32::Storage::FileSystem::GetLogicalDrives() };
        for d in 0..26 {
            let hidden = is_drive_hidden((b'A' + d) as char);
            if hidden || drives & (1 << d) == 0 {
                continue;
            }
            let root = format!("{}:\\", (b'A' + d as u8) as char);
            let rw = wz(&root);
            let t = unsafe { comum::windows::Win32::Storage::FileSystem::GetDriveTypeW(pc(&rw)) };
            if ![2, 3, 4, 5].contains(&t) {
                continue; // removível, fixo, rede, CD
            }
            let mut e = match entry_with_drive_type(&root, t) {
                Some(e) => e,
                None if comum::bitlocker::is_locked(&root) => Entry {
                    path: root.clone(),
                    dir: true,
                    drive_type: t,
                    ..Default::default()
                },
                None => continue,
            };
            e.name = display_name(&root);
            e.label = e.name.clone();
            e.path = root;
            s().all.push(e);
        }
        aparelhos_portateis();
        return;
    }
    for p in tags::tagged(tv as usize) {
        if let Some(e) = entry_from_path(&p) {
            s().all.push(e);
        }
    }
}
/// Discord (Kappo, "Finder won't show my mobile drive"): celulares e câmeras por USB (MTP) não têm letra de unidade e
/// não apareciam em Este Computador. Entram com o caminho do Shell ("::{20D04FE0…}\\?\usb#…"); abrir um deles leva
/// ao Explorador (o Shell deixa no Explorador as pastas que não são de disco).
pub fn list_portable_devices(cancelled: &dyn Fn() -> bool) -> Vec<Entry> {
    use comum::windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER};
    let mut out = Vec::new();
    unsafe {
        let Ok(pc_) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:MyComputerFolder"), None) else { return out };
        let Ok(en) = pc_.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        let mut it = [None];
        while en.Next(&mut it, None).is_ok() {
            if cancelled() {
                break;
            }
            let Some(item) = it[0].take() else { break };
            let Ok(at) = item.GetAttributes(SFGAO_FILESYSTEM | SFGAO_FOLDER) else { continue };
            if at.0 & SFGAO_FILESYSTEM.0 != 0 || at.0 & SFGAO_FOLDER.0 == 0 {
                continue; // disco com letra (já listado) ou não é pasta
            }
            let (Ok(nome), Ok(parse)) = (item.GetDisplayName(SIGDN_NORMALDISPLAY), item.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)) else { continue };
            let (n, p) = (String::from_utf16_lossy(nome.as_wide()), String::from_utf16_lossy(parse.as_wide()));
            CoTaskMemFree(Some(nome.0 as *const c_void));
            CoTaskMemFree(Some(parse.0 as *const c_void));
            // só aparelhos (\\?\usb#…, \\?\swd#wpdbusenum…); fora as pastas fixas do Este Computador
            if !p.contains("\\\\?\\") {
                continue;
            }
            out.push(Entry { name: n.clone(), label: n, path: p, ..Default::default() });
        }
    }
    out
}
fn aparelhos_portateis() {
    s().all.extend(list_portable_devices(&|| false));
}
pub fn aparelho(path: &str) -> bool {
    path.starts_with("::{")
}
fn start_async_tag_view(t: i32, is_refresh: bool) {
    let tag_snapshot = if t >= 0 && (t as usize) < tags::COUNT { tags::snapshot() } else { Vec::new() };
    let job = crate::listing::TagViewJob {
        gen: 0,
        hwnd: s().hwnd.0 as isize,
        tag_view: t,
        is_refresh,
        emblems: s().emblems.clone(),
        sort_col: s().sort_col,
        sort_asc: s().sort_asc,
        group_by: group_by(),
        tag_snapshot,
    };
    s().tag_view_gen = crate::listing::start_tag_view(job);
}
fn drive_entry_from_meta(root: &str, meta: &DriveMeta) -> Entry {
    let label = if meta.label.is_empty() { root.to_string() } else { meta.label.clone() };
    Entry {
        name: label.clone(),
        label,
        path: root.to_string(),
        dir: true,
        mtime: meta.mtime,
        ctime: meta.ctime,
        ..Default::default()
    }
}
fn instant_computer_entries() -> Vec<Entry> {
    let mut out = Vec::new();
    let drives = unsafe { comum::windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    for d in 0..26 {
        if drives & (1 << d) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + d as u8) as char);
        let rw = wz(&root);
        let t = unsafe { comum::windows::Win32::Storage::FileSystem::GetDriveTypeW(pc(&rw)) };
        if ![2, 3, 4, 5].contains(&t) {
            continue;
        }
        if let Some(meta) = s().drive_cache.get(&root).cloned() {
            if meta.exists {
                out.push(drive_entry_from_meta(&root, &meta));
            }
        } else if t == 3 {
            out.push(Entry { name: root.clone(), label: root.clone(), path: root.clone(), dir: true, ..Default::default() });
        }
        crate::listing::request_drive_probe(s().hwnd, &root, true);
    }
    out
}
pub fn refresh_tag_view() {
    if s().hwnd.0.is_null() || crate::modo_foto() {
        let sel: HashSet<String> = s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect();
        load_tag_items();
        s().items.clear();
        apply_filter();
        for e in s().items.iter_mut() {
            e.sel = sel.contains(&e.path);
        }
        crate::invalidate();
        return;
    }
    let tv = s().tag_view;
    if tv < 0 {
        return;
    }
    if tv == VIEW_COMPUTER {
        let sel: HashSet<String> = s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect();
        let sc = s().scroll;
        let drives = unsafe { comum::windows::Win32::Storage::FileSystem::GetLogicalDrives() };
        let mut active: Vec<(String, u32)> = Vec::new();
        for d in 0..26 {
            if drives & (1 << d) == 0 {
                continue;
            }
            let root = format!("{}:\\", (b'A' + d as u8) as char);
            let rw = wz(&root);
            let t = unsafe { comum::windows::Win32::Storage::FileSystem::GetDriveTypeW(pc(&rw)) };
            if [2, 3, 4, 5].contains(&t) {
                active.push((root, t));
            }
        }
        let active_set: HashSet<String> = active.iter().map(|(r, _)| r.clone()).collect();
        s().all.retain(|e| aparelho(&e.path) || active_set.contains(&e.path.to_uppercase()));
        s().drive_cache.retain(|k, _| active_set.contains(k));
        for (root, t) in active {
            if !s().all.iter().any(|e| same_path(&e.path, &root)) {
                if let Some(meta) = s().drive_cache.get(&root).cloned() {
                    if meta.exists {
                        s().all.push(drive_entry_from_meta(&root, &meta));
                    }
                } else if t == 3 {
                    s().all.push(Entry { name: root.clone(), label: root.clone(), path: root.clone(), dir: true, ..Default::default() });
                }
            }
            crate::listing::request_drive_probe(s().hwnd, &root, true);
        }
        apply_filter();
        for e in s().items.iter_mut() {
            e.sel = sel.contains(&e.path);
        }
        let m = sc.min(max_scroll());
        s().scroll = m;
        s().scroll_target = m;
        s().loading = true;
        start_async_tag_view(VIEW_COMPUTER, true);
        crate::invalidate();
        return;
    }
    s().loading = true;
    start_async_tag_view(tv, true);
    crate::invalidate();
}
// No histórico (Voltar/Avançar) também a Lixeira, as etiquetas e Este Computador, que não têm caminho: antes, ao
// abrir uma pasta da Lixeira, Voltar ia para a pasta de antes dela, e não para a Lixeira (#463).
const VISAO_HIST: &str = "\u{1F}visao:";
pub fn onde() -> String {
    if !s().folder.is_empty() {
        s().folder.clone()
    } else if s().tag_view >= 0 {
        format!("{VISAO_HIST}{}", s().tag_view)
    } else {
        String::new()
    }
}
pub fn visao_do_hist(h: &str) -> i32 {
    h.strip_prefix(VISAO_HIST).and_then(|n| n.parse().ok()).unwrap_or(-1)
}
pub fn navigate_tag(t: i32) {
    navigate_tag_ex(t, true)
}
pub fn navigate_tag_ex(t: i32, push: bool) {
    if s().rename_idx >= 0 {
        end_rename(false);
    }
    if push {
        let o = onde();
        if !o.is_empty() && visao_do_hist(&o) != t {
            s().back.push(o);
            s().fwd.clear();
        }
    }
    crate::listing::cancel();
    crate::listing::cancel_tag_view();
    stop_watching();
    clear_child();
    s().loading = false;
    s().tag_view = t;
    s().searching = false;
    s().search_busy = false;
    crate::busca::bump_search_gen();
    s().folder.clear();
    s().folder_free = None;
    s().col_trail.clear();
    s().search.set_text("", false);
    s().search_focus = false;
    s().gen += 1;
    thumbs::set_generation(s().gen);
    release_images();
    if s().hwnd.0.is_null() || crate::modo_foto() {
        load_tag_items();
        s().items.clear();
        apply_filter();
        set_scroll(0.0);
        s().focus = -1;
        s().anchor = -1;
        s().drag = Drag::None;
        reset_item_transient();
        if s().view == View::Gallery && !s().items.is_empty() {
            select_only(0);
        }
        crate::set_title();
        crate::invalidate();
        return;
    }
    s().all.clear();
    s().items.clear();
    s().rows.clear();
    s().row_of_item.clear();
    s().rows_dirty = true;
    set_scroll(0.0);
    s().focus = -1;
    s().anchor = -1;
    s().drag = Drag::None;
    reset_item_transient();
    s().pending_select.clear();
    s().pending_select_first = false;
    s().pending_scroll = None;
    s().pending_sel.clear();
    if t == VIEW_TRASH {
        // itens entrando e saindo da Lixeira atualizam a janela
        unsafe {
            if let Ok(pidl) = SHGetKnownFolderIDList(&FOLDERID_RecycleBinFolder, 0, None) {
                let ne = SHChangeNotifyEntry { pidl, fRecursive: FALSE };
                s().notify_id = SHChangeNotifyRegister(s().hwnd, SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery, SHCNE_ALLEVENTS.0 as i32, crate::WM_APP_CHANGE, 1, &ne);
                CoTaskMemFree(Some(pidl as *const c_void));
            }
        }
    }
    if t == VIEW_COMPUTER {
        s().all = instant_computer_entries();
        apply_filter();
    }
    s().loading = true;
    start_async_tag_view(t, false);
    crate::set_title();
    crate::invalidate();
}
pub fn on_tag_view_result(res: crate::listing::TagViewResult) {
    match res {
        crate::listing::TagViewResult::Entries { gen, tag_view, entries, is_refresh, tag_reconcile, already_sorted } => {
            if !tag_reconcile.is_empty() {
                tags::reconcile_index(&tag_reconcile);
            }
            if gen != s().tag_view_gen || s().tag_view != tag_view || s().searching {
                return;
            }
            s().loading = false;
            let sel: HashSet<String> = if is_refresh {
                s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect()
            } else {
                HashSet::new()
            };
            let sc_keep = is_refresh.then(|| s().scroll);
            s().all = entries;
            reset_item_transient();
            if already_sorted && s().search.is_empty() && !s().pick.on {
                s().items = s().all.clone();
                s().rows_dirty = true;
                clear_child();
            } else {
                apply_filter();
            }
            if is_refresh {
                for e in s().items.iter_mut() {
                    e.sel = sel.contains(&e.path);
                }
                rename_segue();
                let f = s().items.iter().position(|e| e.sel).map(|x| x as i32).unwrap_or(-1);
                s().focus = f;
                s().anchor = f;
                if let Some(sc) = sc_keep {
                    let m = sc.min(max_scroll());
                    s().scroll = m;
                    s().scroll_target = m;
                }
            } else {
                if !s().pending_sel.is_empty() {
                    for e in s().items.iter_mut() {
                        e.sel = s().pending_sel.iter().any(|p| same_path(p, &e.path));
                    }
                    if let Some(k) = s().items.iter().position(|e| e.sel) {
                        s().focus = k as i32;
                        s().anchor = k as i32;
                    }
                    s().pending_sel.clear();
                }
                if let Some(sc) = s().pending_scroll.take() {
                    let m = sc.min(max_scroll());
                    s().scroll = m;
                    s().scroll_target = m;
                }
                if s().view == View::Gallery && s().focus < 0 && !s().items.is_empty() {
                    select_only(0);
                }
            }
            crate::invalidate();
        }
        crate::listing::TagViewResult::ComputerPortables { gen, entries } => {
            if gen != s().tag_view_gen || s().tag_view != VIEW_COMPUTER || s().searching {
                return;
            }
            s().loading = false;
            let sel: HashSet<String> = s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect();
            let sc = s().scroll;
            s().all.retain(|e| !aparelho(&e.path));
            s().all.extend(entries);
            apply_filter();
            for e in s().items.iter_mut() {
                e.sel = sel.contains(&e.path);
            }
            let m = sc.min(max_scroll());
            s().scroll = m;
            s().scroll_target = m;
            crate::invalidate();
        }
    }
}
pub fn on_drive_probe(res: crate::listing::DriveProbeResult) {
    let root_up = res.root.to_uppercase();
    s().drive_cache.insert(root_up.clone(), res.meta.clone());
    if !res.meta.exists && s().tag_view < 0 && !s().loading {
        if let Some(pref) = crate::listing::drive_prefix_root(&s().folder) {
            if pref == root_up {
                navigate_tag(VIEW_COMPUTER);
                return;
            }
        }
    }
    if !res.meta.label.is_empty() {
        let mut side_changed = false;
        for e in s().side.iter_mut() {
            if !e.header && e.fav < 0 && e.cloud == 0 && e.tag < 0 && same_path(&e.path, &root_up) && e.label != res.meta.label {
                e.label = res.meta.label.clone();
                side_changed = true;
            }
        }
        if side_changed && !s().side_width_set {
            let tf = s().f.side.clone();
            let mut need = s().lay.sidebar_w;
            for e in &s().side {
                if !e.header && !e.label.is_empty() {
                    need = need.max((40.0 + crate::desenho::text_width(&e.label, &tf) + 16.0).ceil());
                }
            }
            s().lay.sidebar_w = (if s().tahoe { need.max(210.0) } else { need }).clamp(142.0, 220.0);
        }
    }
    if s().tag_view == VIEW_COMPUTER {
        let sel: HashSet<String> = s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect();
        let sc = s().scroll;
        if res.meta.exists {
            let updated = drive_entry_from_meta(&root_up, &res.meta);
            if let Some(e) = s().all.iter_mut().find(|e| same_path(&e.path, &root_up)) {
                e.name = updated.name;
                e.label = updated.label;
                e.mtime = updated.mtime;
                e.ctime = updated.ctime;
                e.dir = true;
            } else {
                s().all.push(updated);
            }
        } else {
            s().all.retain(|e| !same_path(&e.path, &root_up));
        }
        reset_item_transient();
        apply_filter();
        for e in s().items.iter_mut() {
            e.sel = sel.contains(&e.path);
        }
        let m = sc.min(max_scroll());
        s().scroll = m;
        s().scroll_target = m;
    }
    if s().tag_view < 0 && same_path(&s().folder, &root_up) {
        crate::set_title();
    }
    crate::invalidate();
}

pub fn go_back() {
    if s().searching {
        crate::busca::exit_search(); // voltar sai da busca
        return;
    }
    let Some(to) = s().back.pop() else { return };
    let from = onde();
    if !from.is_empty() {
        s().fwd.push(from.clone());
    }
    let v = visao_do_hist(&to);
    if v >= 0 {
        navigate_tag_ex(v, false);
    } else if visao_do_hist(&from) >= 0 || from.is_empty() {
        navigate(&to, false, "", false);
    } else {
        navigate(&to, false, &file_name(&from), false);
    }
}
pub fn go_forward() {
    let Some(to) = s().fwd.pop() else { return };
    let f = onde();
    if !f.is_empty() {
        s().back.push(f);
    }
    let v = visao_do_hist(&to);
    if v >= 0 {
        navigate_tag_ex(v, false);
    } else {
        navigate(&to, false, "", false);
    }
}
pub fn go_up() {
    let p = parent(&s().folder);
    if !p.is_empty() {
        let n = file_name(&s().folder);
        navigate(&p, true, &n, false);
    }
}
/// Colunas: a pasta `i` da coluna ativa passa a ser a nova coluna ativa, à direita.
pub fn column_enter(i: i32, select_first: bool) {
    column_enter_select(i, select_first, "");
}
pub fn column_enter_select(i: i32, select_first: bool, select_name: &str) {
    if i < 0 || i as usize >= s().items.len() || !s().items[i as usize].dir {
        return;
    }
    let target = s().items[i as usize].path.clone();
    let c = Column { folder: s().folder.clone(), open: target.clone(), items: s().items.clone(), scroll: s().scroll };
    s().col_trail.push(c);
    if !s().child_loading && same_path(&target, &s().child_path) && !s().hwnd.0.is_null() && !crate::modo_foto() {
        let cached = std::mem::take(&mut s().child_items);
        crate::listing::cancel();
        crate::listing::cancel_tag_view();
        crate::busca::bump_search_gen();
        let o = onde();
        if !o.is_empty() && !same_path(&target, &o) {
            s().back.push(o);
            s().fwd.clear();
        }
        clear_child();
        s().tag_view = -1;
        s().searching = false;
        s().search_busy = false;
        s().loading = false;
        s().gallery_x = 0.0;
        s().rename_idx = -1;
        s().folder = target;
        s().folder_free = None;
        apply_folder_group();
        s().search.set_text("", false);
        s().search_focus = false;
        s().gen += 1;
        thumbs::set_generation(s().gen);
        release_images();
        s().all = cached;
        s().items.clear();
        apply_filter();
        set_scroll(0.0);
        s().focus = -1;
        s().anchor = -1;
        s().drag = Drag::None;
        reset_item_transient();
        if !select_name.is_empty() {
            if let Some(idx) = s().items.iter().position(|e| same_path(&e.name, select_name) || same_path(&e.path, select_name)) {
                select_only(idx as i32);
            }
        } else if select_first && !s().items.is_empty() {
            select_only(0);
        }
        watch_folder();
        crate::set_title();
        crate::invalidate();
        reload_silent();
        return;
    }
    navigate(&target, true, select_name, true);
    if s().loading {
        s().pending_select_first = select_first && select_name.is_empty();
    } else if !select_name.is_empty() {
        if let Some(idx) = s().items.iter().position(|e| same_path(&e.name, select_name) || same_path(&e.path, select_name)) {
            select_only(idx as i32);
        }
    } else if select_first && !s().items.is_empty() {
        select_only(0);
    }
}
/// Colunas: volta a ativar a coluna k da esquerda, selecionando `select_path` nela.
pub fn column_activate(k: usize, select_path: &str) {
    if k >= s().col_trail.len() {
        return;
    }
    let t = s().col_trail[k].clone();
    s().col_trail.truncate(k);
    if s().hwnd.0.is_null() || crate::modo_foto() {
        navigate(&t.folder, true, "", true);
        let m = t.scroll.min(max_scroll());
        s().scroll = m;
        s().scroll_target = m;
        if let Some(i) = s().items.iter().position(|e| same_path(&e.path, select_path)) {
            select_only(i as i32);
        }
        return;
    }
    crate::listing::cancel();
    crate::busca::bump_search_gen();
    let o = onde();
    if !o.is_empty() && !same_path(&t.folder, &o) {
        s().back.push(o);
        s().fwd.clear();
    }
    s().tag_view = -1;
    s().searching = false;
    s().search_busy = false;
    s().loading = false;
    clear_child();
    s().gallery_x = 0.0;
    s().rename_idx = -1;
    s().folder = t.folder.clone();
    apply_folder_group();
    s().search.set_text("", false);
    s().search_focus = false;
    s().gen += 1;
    thumbs::set_generation(s().gen);
    release_images();
    s().all = t.items;
    s().items.clear();
    apply_filter();
    let m = t.scroll.min(max_scroll());
    s().scroll = m;
    s().scroll_target = m;
    s().focus = -1;
    s().anchor = -1;
    s().drag = Drag::None;
    s().press_item = -1;
    s().slow_rename_idx = -1;
    s().drop_hi = -1;
    s().cf_hits.clear();
    if let Some(i) = s().items.iter().position(|e| same_path(&e.path, select_path)) {
        select_only(i as i32);
    }
    watch_folder();
    crate::set_title();
    crate::invalidate();
    reload_silent();
}
pub fn column_left() {
    if let Some(c) = s().col_trail.last().cloned() {
        column_activate(s().col_trail.len() - 1, &c.open);
    }
}
pub fn clear_child() {
    s().child_path.clear();
    s().child_items.clear();
    s().child_loading = false;
    crate::listing::cancel_child();
}
fn child_group_for(path: &str) -> GroupBy {
    if crate::leopard_theme() {
        return GroupBy::None;
    }
    let dl = known_folder(&FOLDERID_Downloads);
    if !dl.is_empty() && same_path(path, &dl) {
        if s().group_dl < 0 { GroupBy::Added } else { crate::pasta::group_from(s().group_dl) }
    } else if s().in_downloads {
        s().group_main
    } else {
        s().group_by
    }
}
/// Conteúdo da pasta mostrada à direita da coluna ativa (lido fora da thread da UI em modo interativo).
pub fn child_items(path: &str) -> Vec<Entry> {
    if !same_path(path, &s().child_path) {
        let gb = child_group_for(path);
        if s().hwnd.0.is_null() || crate::modo_foto() {
            s().child_items = crate::base::sort_entries(read_entries(path), gb);
            s().child_path = path.into();
            s().child_loading = false;
        } else {
            s().child_path = path.into();
            s().child_items.clear();
            s().child_loading = true;
            let favs: Vec<String> = s().favs.iter().map(|f| f.path.clone()).collect();
            s().child_gen = crate::listing::start_child_list(crate::listing::ChildJob {
                gen: 0,
                hwnd: s().hwnd.0 as isize,
                path: path.into(),
                show_hidden: s().show_hidden,
                recent_folder: s().recent_folder.clone(),
                favs,
                emblems: s().emblems.clone(),
                sort_col: s().sort_col,
                sort_asc: s().sort_asc,
                group_by: gb,
            });
        }
    }
    s().child_items.clone()
}
pub fn child_item_count(path: &str) -> Option<usize> {
    let _ = child_items(path);
    if s().child_loading { None } else { Some(s().child_items.len()) }
}
pub fn on_child_result(res: crate::listing::ChildResult) {
    if res.gen != s().child_gen || !same_path(&res.path, &s().child_path) {
        return;
    }
    s().child_loading = false;
    s().child_items = if res.already_sorted {
        res.entries
    } else {
        let gb = child_group_for(&res.path);
        crate::base::sort_entries(res.entries, gb)
    };
    pedir_etiquetas(&s().child_items);
    crate::invalidate();
}
pub fn open(i: i32) {
    if i < 0 || i as usize >= s().items.len() {
        return;
    }
    let e = s().items[i as usize].clone();
    if aparelho(&e.path) {
        if !crate::modo_foto() {
            let a = wz(&format!("\"{}\"", e.path));
            unsafe {
                ShellExecuteW(s().hwnd, PCWSTR::null(), w!("explorer.exe"), pc(&a), PCWSTR::null(), SW_SHOWNORMAL);
            }
        }
        return;
    }
    if s().pick.on && !e.dir {
        crate::escolher::picker_accept(i);
        return;
    }
    if e.dir {
        if s().view == View::Columns {
            column_enter(i, false); // nas colunas, a pasta abre na coluna seguinte
        } else {
            navigate(&e.path, true, "", false);
        }
        return;
    }
    if thumbs::ext(&e.path) == "lnk" {
        // atalho para pasta abre aqui mesmo
        let t = thumbs::link_target(&e.path);
        if !t.is_empty() && is_dir(&t) {
            navigate(&t, true, "", false);
            return;
        }
    }
    if crate::modo_foto() {
        return;
    }
    // issue #478: o app do "Sempre Abrir Com" (guardado pelo WacOS) vem antes de tudo
    let ext = format!(".{}", thumbs::ext(&e.path));
    if crate::abrircom::abrir(s().hwnd, &e.path, &ext) {
        return;
    }
    if ext == ".zip" && s().browse_zip {
        crate::archive_browser::open(s().hwnd, &e.path);
        return;
    }
    if crate::acoes::is_archive(&e.path) && crate::acoes::launch_archive("--open", std::slice::from_ref(&e.path)) {
        return;
    }
    // áudio: no Música (como no Mac), não no Media Player
    let x = thumbs::ext(&e.path);
    if ["mp3", "m4a", "flac", "wav", "aac", "ogg", "wma", "aif", "aiff"].contains(&x.as_str()) {
        let m = exe_dir().join("WacOSMusic.exe");
        if m.exists() {
            shell_open(&m.to_string_lossy(), Some(&format!("\"{}\"", e.path)));
            return;
        }
    }
    // programas e instaladores: pergunta antes (Abrir / Abrir como Administrador / Cancelar)
    let alvo = if x == "lnk" { thumbs::link_target(&e.path) } else { String::new() };
    let ext_exe = if alvo.is_empty() { x.clone() } else { thumbs::ext(&alvo) };
    // issue #539: só pergunta para o que veio da internet (Zone.Identifier), como a quarentena do Mac; um programa seu abre direto
    let veio_da_rede = |p: &str| std::fs::metadata(format!("{p}:Zone.Identifier")).is_ok();
    let alvo_real = if alvo.is_empty() { e.path.as_str() } else { alvo.as_str() };
    if nomes::confirmar_programa(&ext_exe, &alvo) && veio_da_rede(alvo_real) {
        match crate::conflito::pergunta_executavel(s().hwnd, &e.label) {
            crate::conflito::Exec::Abrir => {}
            crate::conflito::Exec::Admin => {
                let (v, p, d) = (wz("runas"), wz(&e.path), wz(&s().folder));
                unsafe {
                    ShellExecuteW(s().hwnd, pc(&v), pc(&p), PCWSTR::null(), pc(&d), SW_SHOWNORMAL);
                }
                return;
            }
            crate::conflito::Exec::Cancelar => return,
        }
    }
    let (p, d) = (wz(&e.path), wz(&s().folder));
    unsafe {
        ShellExecuteW(s().hwnd, PCWSTR::null(), pc(&p), PCWSTR::null(), pc(&d), SW_SHOWNORMAL);
    }
}
pub fn open_selection() {
    let sel: Vec<i32> = (0..s().items.len() as i32).filter(|&i| s().items[i as usize].sel).collect();
    if let Some(&i) = sel.iter().find(|&&i| s().items[i as usize].dir) {
        open(i); // uma pasta: entra nela
        return;
    }
    for i in sel {
        open(i);
    }
}

// ---- renomear e nova pasta
pub fn start_rename(i: i32) {
    if i < 0 || i as usize >= s().items.len() {
        return;
    }
    // na Lixeira o caminho é o arquivo interno ($R...): com outro nome ele se separava do registro que o restaura
    if s().tag_view == VIEW_TRASH {
        return;
    }
    select_only(i);
    s().rename_idx = i;
    s().rename_path = s().items[i as usize].path.clone();
    let e = s().items[i as usize].clone();
    let n = e.label.clone(); // atalhos: edita sem o ".lnk"
    s().rename.set_text(&n, false);
    let nu: Vec<u16> = n.encode_utf16().collect();
    let dot = nu.iter().rposition(|&c| c == '.' as u16);
    let end = match dot {
        Some(d) if !e.dir && d > 0 => d as i32,
        _ => nu.len() as i32,
    };
    s().rename.select(0, end); // nome sem extensão
    s().caret_on = true;
    crate::set_timer(crate::T_CARET, 530);
    crate::invalidate();
}
#[derive(Clone)]
pub enum UndoOp {
    /// Lixeira: os originais
    Trash(Vec<String>),
    /// renomear: (novo, antigo)
    Rename(String, String),
    /// mover em lote: pares (origem, destino)
    BatchMove(Vec<(String, String)>),
    /// copiar/duplicar em lote: caminhos criados
    BatchCopy(Vec<String>),
}
pub fn push_undo(op: UndoOp) {
    s().redo.clear();
    s().undo.push(op);
    if s().undo.len() > 30 {
        s().undo.remove(0);
    }
}
/// Renomeia SEM substituir: o std::fs::rename do Rust no Windows é MoveFileExW com MOVEFILE_REPLACE_EXISTING, e
/// renomear para o nome de outro arquivo da pasta apagava o outro sem aviso (relato no Discord, 04/12). Sem o
/// REPLACE, o Windows recusa com ERROR_ALREADY_EXISTS/ERROR_FILE_EXISTS; trocar só maiúsculas/minúsculas do mesmo
/// arquivo continua valendo (é o mesmo item). Err(true) = o nome já existe; Err(false) = outro erro (código no log).
pub(crate) fn rename_no_replace(de: &str, para: &str) -> std::result::Result<(), (bool, u32)> {
    use comum::windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
    let a = HSTRING::from(de);
    let b = HSTRING::from(para);
    match unsafe { MoveFileExW(&a, &b, MOVE_FILE_FLAGS(0)) } {
        Ok(_) => Ok(()),
        Err(e) => {
            let code = (e.code().0 as u32) & 0xFFFF;
            Err((code == ERROR_ALREADY_EXISTS.0 || code == ERROR_FILE_EXISTS.0, code))
        }
    }
}
/// o alerta do Finder do Mac para nome repetido
fn name_taken(nome: &str) {
    let q = format!("{}{}{nome}{}{}", tr("O nome "), tr("“"), tr("”"), tr(" já está sendo usado. Escolha outro nome."));
    app2d::message_box(&q, "Finder", MB_OK | MB_ICONWARNING);
}
/// a lista foi refeita com o campo aberto: o campo segue o item (ou fecha, se ele saiu da lista)
pub fn rename_segue() {
    if s().rename_idx >= 0 {
        s().rename_idx = s().items.iter().position(|e| e.path == s().rename_path).map_or(-1, |i| i as i32);
    }
}
pub fn end_rename(commit: bool) {
    rename_segue();
    if s().rename_idx < 0 {
        return;
    }
    let i = s().rename_idx as usize;
    s().rename_idx = -1;
    let mut nn = s().rename.string().trim().to_string();
    if commit && i < s().items.len() && !nn.is_empty() && nn != s().items[i].label {
        let e = s().items[i].clone();
        // devolve o ".lnk" (ou a extensão escondida), mas só quando o nome mostrado é o começo do nome de verdade: numa
        // pasta com nome traduzido ("Músicas" para "Music") o corte pelo tamanho caía fora do nome (o Finder fechava) ou
        // grudava um pedaço dele no nome novo
        if let Some(fim) = e.name.strip_prefix(e.label.as_str()) {
            nn += fim;
        }
        if nn.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
            flash(&tr("Um nome não pode conter \\ / : * ? \" < > |"));
        } else {
            let novo = join(&parent(&e.path), &nn);
            match rename_no_replace(&e.path, &novo) {
                Ok(_) => {
                    push_undo(UndoOp::Rename(novo, e.path.clone()));
                    s().select_after_reload = nn;
                    reload();
                }
                Err((true, _)) => {
                    // como no Mac: avisa e volta para o campo com o que foi digitado, para corrigir
                    let digitado = s().rename.string().trim().to_string();
                    name_taken(&nn);
                    if i < s().items.len() && s().items[i].path == e.path {
                        start_rename(i as i32);
                        s().rename.set_text(&digitado, false);
                        let n = digitado.encode_utf16().count() as i32;
                        s().rename.select(0, n);
                    }
                }
                Err((false, code)) => flash(&format!("{}{})", tr("Não foi possível renomear (erro "), code)),
            }
        }
    }
    if !s().search_focus {
        crate::kill_timer(crate::T_CARET);
    }
    crate::invalidate();
}
/// depois de excluir: os que sumiram foram para a Lixeira (Shift: permanente, sem volta)
pub fn record_trash(paths: &[String]) {
    if app2d::key_down(comum::windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0) {
        return;
    }
    let gone: Vec<String> = paths.iter().filter(|p| !std::path::Path::new(p).exists()).cloned().collect();
    if !gone.is_empty() {
        push_undo(UndoOp::Trash(gone));
        // PR #338: o som do Mac ao mover para o Lixo (uma vez por operação; o apagar definitivo sai acima)
        if let Some(root) = exe_dir().parent() {
            let p = wz(&root.join("sons").join("mac").join("move_to_trash.wav").to_string_lossy());
            use comum::windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
            unsafe {
                let _ = PlaySoundW(pc(&p), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
            }
        }
    }
}
/// Procura na Lixeira os itens que vieram de `originals` (o mais recente de cada) e usa o "Restaurar" do Windows neles
pub fn restore_from_bin(originals: &[String]) -> usize {
    let want: HashSet<String> = originals.iter().map(|o| o.to_lowercase()).collect();
    let mut best: HashMap<String, (u64, *mut ITEMIDLIST)> = HashMap::new();
    unsafe {
        let (mut k_from, mut k_date) = (PROPERTYKEY::default(), PROPERTYKEY::default());
        if PSGetPropertyKeyFromName(w!("System.Recycle.DeletedFrom"), &mut k_from).is_err() || PSGetPropertyKeyFromName(w!("System.Recycle.DateDeleted"), &mut k_date).is_err() {
            return 0;
        }
        let Ok(bin) = SHGetKnownFolderItem::<_, IShellItem>(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) else { return 0 };
        let Ok(en) = bin.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return 0 };
        loop {
            let mut it = [None];
            if en.Next(&mut it, None).is_err() {
                break;
            }
            let Some(it) = it[0].take() else { break };
            let Ok(i2) = it.cast::<IShellItem2>() else { continue };
            let (Ok(from), Ok(name)) = (i2.GetString(&k_from), it.GetDisplayName(SIGDN_PARENTRELATIVEEDITING)) else { continue };
            let key = join(&from_w(from.as_wide()), &from_w(name.as_wide())).to_lowercase();
            CoTaskMemFree(Some(from.0 as *const c_void));
            CoTaskMemFree(Some(name.0 as *const c_void));
            let t = i2.GetFileTime(&k_date).map(|f| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64).unwrap_or(0);
            if want.contains(&key) && best.get(&key).map(|b| t > b.0).unwrap_or(true) {
                if let Ok(p) = SHGetIDListFromObject(&it) {
                    if let Some(old) = best.insert(key, (t, p)) {
                        CoTaskMemFree(Some(old.1 as *const c_void));
                    }
                }
            }
        }
        if best.is_empty() {
            return 0;
        }
        let ids: Vec<*const ITEMIDLIST> = best.values().map(|v| v.1 as *const _).collect();
        let mut done = 0;
        if let Ok(arr) = SHCreateShellItemArrayFromIDLists(&ids) {
            if let Ok(cm) = arr.BindToHandler::<_, IContextMenu>(None, &BHID_SFUIObject) {
                if let Ok(m) = CreatePopupMenu() {
                    if cm.QueryContextMenu(m, 0, 1, 0x7FFF, CMF_NORMAL).is_ok() {
                        let ci = CMINVOKECOMMANDINFOEX {
                            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                            fMask: crate::CMIC_MASK_UNICODE | crate::CMIC_MASK_FLAG_NO_UI,
                            hwnd: s().hwnd,
                            lpVerb: s!("undelete"),
                            lpVerbW: w!("undelete"),
                            nShow: SW_SHOWNORMAL.0,
                            ..Default::default()
                        };
                        if cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO).is_ok() {
                            done = ids.len();
                        }
                    }
                    let _ = DestroyMenu(m);
                }
            }
        }
        for v in best.values() {
            CoTaskMemFree(Some(v.1 as *const c_void));
        }
        done
    }
}
/// Desfazer (Ctrl+Z), como no Finder: traz de volta o que foi para a Lixeira (no mesmo lugar) e desfaz renomear.
pub fn undo() {
    if s().rename_idx >= 0 {
        return; // no campo de nome, Ctrl+Z é do texto
    }
    let Some(op) = s().undo.pop() else {
        unsafe {
            let _ = MessageBeep(MB_OK);
        }
        return;
    };
    match op {
        UndoOp::Rename(now, before) => {
            // sem substituir: se outro arquivo já ocupou o nome antigo, desfazer não pode apagá-lo
            let r = rename_no_replace(&now, &before);
            if r.is_ok() {
                s().select_after_reload = file_name(&before);
                reload();
            } else if let Err((true, _)) = r {
                name_taken(&file_name(&before));
            } else {
                flash(&tr("Não foi possível desfazer o novo nome"));
            }
        }
        UndoOp::Trash(orig) => {
            if restore_from_bin(&orig) == 0 {
                flash(&tr("Os itens não estão mais na Lixeira"));
                return;
            }
            if orig.len() == 1 && same_path(&parent(&orig[0]), &s().folder) {
                s().select_after_reload = file_name(&orig[0]);
            }
            reload();
        }
        UndoOp::BatchMove(pairs) => {
            match crate::fileops::undo_batch_move(&pairs) {
                Ok(rev) => {
                    s().redo.push(UndoOp::BatchMove(rev.iter().map(|(a, b)| (b.clone(), a.clone())).collect()));
                    reload();
                }
                Err(_) => flash(&tr("Não foi possível desfazer a movimentação")),
            }
        }
        UndoOp::BatchCopy(created) => {
            let n = crate::fileops::undo_batch_copy(&created);
            if n > 0 {
                reload();
            } else {
                flash(&tr("Não foi possível desfazer a cópia"));
            }
        }
    }
}
pub fn redo() {
    if s().rename_idx >= 0 {
        return;
    }
    let Some(op) = s().redo.pop() else {
        unsafe {
            let _ = MessageBeep(MB_OK);
        }
        return;
    };
    if let UndoOp::BatchMove(pairs) = op {
        match crate::fileops::undo_batch_move(&pairs.iter().map(|(a, b)| (b.clone(), a.clone())).collect::<Vec<_>>()) {
            Ok(_) => {
                s().undo.push(UndoOp::BatchMove(pairs));
                reload();
            }
            Err(_) => flash(&tr("Não foi possível refazer a movimentação")),
        }
    }
}
pub fn new_folder() {
    let base = tr("Nova pasta");
    let mut name = base.clone();
    let mut k = 2;
    while std::path::Path::new(&join(&s().folder, &name)).exists() {
        name = format!("{base} {k}");
        k += 1;
    }
    if let Err(e) = std::fs::create_dir(join(&s().folder, &name)) {
        flash(&format!("{}{})", tr("Não foi possível criar a pasta (erro "), e.raw_os_error().unwrap_or(0)));
        return;
    }
    s().search.set_text("", false);
    s().select_after_reload = name;
    s().rename_after_reload = true;
    reload();
}
#[allow(unused)]
fn _uso() {
    let _ = unsafe { GetTickCount() };
    let _ = Ordering::Relaxed;
}
