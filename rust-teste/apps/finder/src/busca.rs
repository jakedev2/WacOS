//! Busca assíncrona do Finder. A thread da janela só aplica entradas já resolvidas.
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs::Metadata;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::base::*;
use crate::estado::*;
use crate::pasta::*;
use crate::{everything, listing, search, tags, thumbs};

#[derive(Default)]
struct SearchBatch {
    entries: Vec<Entry>,
    done: bool,
    limited: bool,
}

const SEARCH_MAX: usize = 3000;
const THIS_PC_WALK_BUDGET: Duration = Duration::from_secs(2);
static SEARCH_GEN: AtomicI32 = AtomicI32::new(0);
static PENDING: Mutex<Option<(i32, SearchBatch)>> = Mutex::new(None);
static INSTANT_SEARCH_OVERRIDE: OnceLock<Option<bool>> = OnceLock::new();

pub fn bump_search_gen() -> i32 {
    let mut pending = PENDING.lock().unwrap();
    let gen = SEARCH_GEN.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    *pending = None;
    gen
}

fn current(gen: i32) -> bool {
    SEARCH_GEN.load(Ordering::Relaxed) == gen
}

fn post(hwnd: isize, gen: i32, mut batch: SearchBatch) {
    let mut pending = PENDING.lock().unwrap();
    if !current(gen) {
        return;
    }
    if let Some((_, queued)) = pending.as_mut() {
        queued.entries.append(&mut batch.entries);
        queued.done |= batch.done;
        queued.limited |= batch.limited;
    } else {
        // The message is just a wakeup; cancellation owns and drops the pending entries.
        let sent = unsafe {
            PostMessageW(
                HWND(hwnd as *mut c_void),
                crate::WM_APP_SEARCH,
                WPARAM(gen as usize),
                LPARAM(0),
            )
        };
        if sent.is_ok() {
            *pending = Some((gen, batch));
        }
    }
}

pub fn on_search_ready(gen: i32) {
    let batch = {
        let mut pending = PENDING.lock().unwrap();
        if pending.as_ref().is_some_and(|(queued, _)| *queued == gen) {
            pending.take().map(|(_, batch)| batch)
        } else {
            None
        }
    };
    if let Some(batch) = batch {
        apply_batch(gen, batch);
    }
}

struct SearchJob {
    gen: i32,
    hwnd: isize,
    text: String,
    folder: String,
    show_hidden: bool,
    emblems: Vec<(String, u16)>,
    instant_override: Option<bool>,
    photo: bool,
}

struct Results<'a> {
    job: &'a SearchJob,
    folder_key: String,
    seen: HashSet<String>,
    reachable_roots: HashMap<String, bool>,
    batch: SearchBatch,
    last_flush: Option<Instant>,
    max: usize,
    emit: &'a mut dyn FnMut(SearchBatch),
}

impl Results<'_> {
    fn more(&self) -> bool {
        current(self.job.gen) && self.seen.len() < self.max
    }

    fn offer(
        &mut self,
        path: &str,
        md: Option<Metadata>,
        matches: impl FnOnce(&Entry) -> bool,
    ) -> bool {
        if !self.more() {
            return false;
        }
        let key = search::path_key(path);
        if self.seen.contains(&key) || !search::in_scope(&key, &self.folder_key) {
            return true;
        }
        if md.is_none() && self.folder_key.is_empty() && !self.indexed_path_reachable(&key) {
            return self.more();
        }
        let Some(md) = md.or_else(|| std::fs::metadata(path).ok()) else {
            return true;
        };
        let Some(mut entry) =
            listing::search_entry(path, &md, &self.job.emblems, self.job.show_hidden)
        else {
            return true;
        };
        if !matches(&entry) || !self.more() {
            return self.more();
        }
        entry.tags = tags::read(path);
        if !self.more() {
            return false;
        }
        self.seen.insert(key);
        self.batch.entries.push(entry);
        if !self.job.photo
            && self.last_flush.is_none_or(|last| last.elapsed() >= Duration::from_millis(100))
        {
            self.flush();
        }
        self.more()
    }

    fn flush(&mut self) {
        if !self.job.photo && !self.batch.entries.is_empty() && current(self.job.gen) {
            (self.emit)(std::mem::take(&mut self.batch));
            self.last_flush = Some(Instant::now());
        }
    }

    fn indexed_path_reachable(&mut self, key: &str) -> bool {
        let root = if let Some(unc) = key.strip_prefix(r"\\") {
            unc.split('\\').next().map(|host| &key[..host.len() + 2])
        } else if key.as_bytes().get(1) == Some(&b':') {
            key.get(..2)
        } else {
            None
        };
        let Some(root) = root else { return true };
        if let Some(reachable) = self.reachable_roots.get(root) {
            return *reachable;
        }
        let reachable = scope_reachable(key);
        self.reachable_roots.insert(root.to_string(), reachable);
        reachable
    }
}

fn scope_reachable(path_key: &str) -> bool {
    if let Some(unc) = listing::network_unc_for(path_key) {
        listing::smb_reachable(&unc)
    } else {
        !listing::is_network_path(path_key)
    }
}

fn run_job(job: SearchJob, mut emit: impl FnMut(SearchBatch)) {
    let alive = || current(job.gen);
    if !alive() {
        return;
    }
    let mut results = Results {
        job: &job,
        folder_key: search::path_key(&job.folder),
        seen: HashSet::new(),
        reachable_roots: HashMap::new(),
        batch: SearchBatch::default(),
        last_flush: None,
        max: if job.photo { 400 } else { SEARCH_MAX },
        emit: &mut emit,
    };
    let reachable = job.photo || scope_reachable(&results.folder_key);
    if reachable && alive() {
        // Read the saved setting on the worker, including in a prewarmed Finder.
        let instant = !job.photo && job.instant_override.unwrap_or_else(|| {
            comum::ajustes::setting(comum::ajustes::FINDER_INSTANT_SEARCH, "0") == "1"
        });
        if instant {
            run_instant(&job, &mut results, &alive);
        } else {
            run_legacy(&job, &mut results, &alive);
        }
    }
    if alive() {
        results.batch.done = true;
        (results.emit)(results.batch);
    }
}

fn run_legacy(job: &SearchJob, results: &mut Results, alive: &(impl Fn() -> bool + Sync)) {
    let max = results.max as i32;
    search::spotlight(&job.text, &job.folder, max, &mut |path| {
        results.offer(path, None, |_| true)
    });
    results.flush();
    if !job.photo && results.more() {
        search::index(&job.text, &job.folder, max, &mut |path| {
            results.offer(path, None, |_| true)
        });
        results.flush();
    }
    if !results.more() || (!results.seen.is_empty() && !job.show_hidden) {
        return;
    }
    if job.folder.is_empty() {
        if !job.photo && results.seen.is_empty() {
            let query = search::Query::literal_name(&job.text);
            search::walk_parallel(
                search::walk_roots(""),
                job.show_hidden,
                &query,
                alive,
                |path, md| results.offer(path, Some(md), |_| true),
            );
        }
    } else {
        search::walk(
            &job.text,
            &job.folder,
            job.show_hidden,
            alive,
            &mut |path, md| results.offer(path, Some(md), |_| true),
        );
    }
}

fn run_instant(job: &SearchJob, results: &mut Results, alive: &(impl Fn() -> bool + Sync)) {
    let query = search::Query::parse(&job.text);
    if query.is_empty() {
        return;
    }
    let this_pc = job.folder.is_empty();
    let deadline = this_pc.then(|| Instant::now() + THIS_PC_WALK_BUDGET);
    let network_scope = listing::is_network_path(&results.folder_key);
    let provider = if network_scope {
        None
    } else {
        everything::Everything::running()
    };
    let indexed = provider.as_ref().is_some_and(|provider| {
        query
            .everything_text(&results.folder_key)
            .is_some_and(|typed| {
                provider.search(&typed, alive, &mut |path| {
                    results.offer(path, None, |entry| query.matches(entry, false))
                })
            })
    });
    results.flush();

    let text = query.index_text();
    if !text.is_empty() && results.more() {
        let max = results.max as i32;
        if !indexed {
            search::spotlight(&text, &job.folder, max, &mut |path| {
                results.offer(path, None, |entry| query.matches(entry, false))
            });
            results.flush();
        }
        // Windows Search also supplies content matches for plain text.
        if (query.is_plain() || !indexed) && results.more() {
            search::index(&text, &job.folder, max, &mut |path| {
                results.offer(path, None, |entry| query.matches(entry, query.is_plain()))
            });
            results.flush();
        }
    }
    if !results.more() {
        return;
    }

    let mut roots = search::walk_roots(&job.folder);
    // An exhausted index only answers for the drives it covers. In This PC,
    // walk uncovered drives whether the index returned matches or an empty reply.
    if indexed && !job.show_hidden && (this_pc || !results.seen.is_empty()) {
        if let Some(provider) = provider {
            roots.retain(|path| alive() && !provider.covers(&path.to_string_lossy()));
        }
    }
    if roots.is_empty() {
        return;
    }
    let within_budget = || deadline.is_none_or(|deadline| Instant::now() < deadline);
    let walking = || alive() && within_budget();
    search::walk_parallel(roots, job.show_hidden, &query, &walking, |path, md| {
        results.offer(path, Some(md), |entry| query.matches(entry, false))
    });
    results.batch.limited = results.more() && !within_budget();
}

pub fn run_search() {
    crate::kill_timer(crate::T_SEARCH);
    if !s().searching || s().search.is_empty() {
        return;
    }
    let gen = bump_search_gen();
    s().gen += 1;
    thumbs::set_generation(s().gen);
    release_images();
    s().all.clear();
    s().items.clear();
    apply_filter();
    set_scroll(0.0);
    s().search_busy = true;
    s().search_limited = false;
    let photo = crate::modo_foto();
    let job = SearchJob {
        gen,
        hwnd: s().hwnd.0 as isize,
        text: s().search.string(),
        folder: if s().search_scope == 1 {
            s().search_home.clone()
        } else {
            String::new()
        },
        show_hidden: s().show_hidden,
        emblems: s().emblems.clone(),
        photo,
        instant_override: *INSTANT_SEARCH_OVERRIDE.get_or_init(|| {
            match std::env::var("WACOS_FINDER_INSTANT_SEARCH").as_deref() {
                Ok("1") => Some(true),
                Ok("0") => Some(false),
                _ => None,
            }
        }),
    };
    if photo {
        run_job(job, |batch| apply_batch(gen, batch));
    } else {
        let hwnd = job.hwnd;
        if std::thread::Builder::new()
            .name("finder-search".into())
            .spawn(move || run_job(job, |batch| post(hwnd, gen, batch)))
            .is_err()
        {
            s().search_busy = false;
        }
    }
    crate::invalidate();
}

pub fn enter_search() {
    if s().searching {
        return;
    }
    if s().rename_idx >= 0 {
        crate::vistas::end_rename(true);
    }
    listing::cancel();
    if s().tag_view == VIEW_COMPUTER {
        listing::cancel_tag_view();
        s().tag_view = -1;
        s().search_scope = 0;
    }
    stop_watching();
    s().loading = false;
    s().search_home = s().folder.clone();
    s().searching = true;
    s().folder.clear();
    s().folder_free = None;
    s().col_trail.clear();
    crate::vistas::clear_child();
}

pub fn exit_search() {
    if !s().searching {
        return;
    }
    crate::kill_timer(crate::T_SEARCH);
    let home = s().search_home.clone();
    if home.is_empty() {
        crate::vistas::navigate_tag_ex(VIEW_COMPUTER, false);
    } else {
        navigate(&home, false, "", false); // também limpa o campo e cancela a thread
    }
}

pub fn on_search_changed() {
    if !s().searching && s().folder.is_empty() && s().tag_view != VIEW_COMPUTER {
        apply_filter(); // etiqueta: filtro local
        return;
    }
    if s().search.is_empty() {
        exit_search();
        return;
    }
    bump_search_gen();
    enter_search();
    s().search_limited = false;
    crate::set_title();
    if crate::modo_foto() {
        run_search();
    } else {
        crate::set_timer(crate::T_SEARCH, 250); // espera parar de digitar
    }
}

fn apply_batch(gen: i32, batch: SearchBatch) {
    if current(gen) && s().searching {
        if batch.done {
            s().search_busy = false;
            s().search_limited = batch.limited;
        }
        if !batch.entries.is_empty() {
            if !s().pick.on {
                let item_path = |i: i32| (i >= 0 && (i as usize) < s().items.len()).then(|| s().items[i as usize].path.clone());
                let (prev_focus, prev_anchor) = (item_path(s().focus), item_path(s().anchor));
                let sc = s().scroll;
                let added = batch.entries.clone();
                s().all.extend(batch.entries);
                s().items = merge_sorted_entries(std::mem::take(&mut s().items), added, group_by());
                s().rows_dirty = true;
                crate::vistas::clear_child();
                crate::vistas::rename_segue();
                let (focus, anchor) = restore_focus_anchor(&s().items, prev_focus.as_deref(), prev_anchor.as_deref());
                s().focus = focus;
                s().anchor = anchor;
                let m = sc.min(max_scroll());
                s().scroll = m;
                s().scroll_target = m;
            } else {
                s().all.extend(batch.entries);
                apply_filter();
            }
        }
        crate::invalidate();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static SEARCH_TEST: Mutex<()> = Mutex::new(());

    #[test]
    #[ignore = "requires a running Everything index and WACOS_FINDER_LIVE_FIXTURE"]
    fn live_this_pc_search_finishes_after_indexed_match() {
        let _guard = SEARCH_TEST.lock().unwrap_or_else(|error| error.into_inner());
        let fixture =
            std::env::var("WACOS_FINDER_LIVE_FIXTURE").expect("set the indexed fixture path");
        let unindexed = std::env::var("WACOS_FINDER_LIVE_UNINDEXED_FIXTURE").ok();
        let stem = std::path::Path::new(&fixture)
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap();
        let term = std::env::var("WACOS_FINDER_LIVE_MARKER").unwrap_or_else(|_| stem.into());
        // The fuzzy filter also makes this a structured query, so after an
        // Everything hit the unindexed match must come from the filesystem walk.
        let query = format!("\"{term}\" fuzzy:\"{term}\"");
        let indexed_path = search::path_key(&fixture);
        // A filesystem walk can find the fixture even if Everything is unavailable.
        let provider = everything::Everything::running().expect("Everything running");
        if let Some(unindexed) = &unindexed {
            assert_eq!(provider.live_drive_status(unindexed), Some(false), "unindexed fixture drive");
        }
        let index_query = search::Query::parse(&query).everything_text("").unwrap();
        let unindexed_path = unindexed.as_deref().map(search::path_key);
        let mut found_indexed = false;
        assert!(provider.search(&index_query, &|| true, &mut |path| {
            let path = search::path_key(path);
            found_indexed |= path == indexed_path;
            if let Some(unindexed_path) = &unindexed_path {
                assert_ne!(&path, unindexed_path, "unindexed fixture also in index");
            }
            true
        }));
        assert!(found_indexed, "fixture missing from live index");

        let (matches, _) = live_query(query, String::new());
        let indexed_result = matches
            .iter()
            .position(|path| *path == indexed_path)
            .expect("indexed match");
        if let Some(unindexed_path) = unindexed_path {
            let unindexed_result = matches
                .iter()
                .position(|path| *path == unindexed_path)
                .expect("unindexed match");
            assert!(indexed_result < unindexed_result, "indexed match should arrive first");
        }
        let absent = format!("\"{term}-absent\" fuzzy:\"{term}\"");
        let (matches, _) = live_query(absent.clone(), String::new());
        assert!(matches.is_empty(), "unexpected matches: {matches:?}");
        let (matches, _) = live_query(format!("\"{term}-absent\""), String::new());
        assert!(matches.is_empty(), "unexpected plain-text matches: {matches:?}");
        let folder = std::path::Path::new(&fixture).parent().unwrap();
        let (matches, limited) = live_query(absent, folder.to_string_lossy().into_owned());
        assert!(matches.is_empty() && !limited, "folder search should finish with no matches");
    }

    fn live_query(text: String, folder: String) -> (Vec<String>, bool) {
        let job = SearchJob {
            gen: bump_search_gen(),
            hwnd: 0,
            text,
            folder,
            show_hidden: false,
            emblems: Vec::new(),
            instant_override: Some(true),
            photo: false,
        };
        let (stop, wait) = std::sync::mpsc::channel();
        let watchdog = std::thread::spawn(move || {
            if wait.recv_timeout(Duration::from_secs(3)).is_err() {
                bump_search_gen();
            }
        });
        let start = Instant::now();
        let mut matches = Vec::new();
        let mut complete = None;
        let mut limited = false;
        run_job(job, |batch| {
            if matches.is_empty() && !batch.entries.is_empty() {
                println!("First match: {:?}", start.elapsed());
            }
            matches.extend(batch.entries.iter().map(|entry| search::path_key(&entry.path)));
            if batch.done {
                complete = Some(start.elapsed());
                limited = batch.limited;
            }
        });
        let _ = stop.send(());
        watchdog.join().unwrap();
        println!("Complete: {complete:?}, {} matches, limited: {limited}", matches.len());
        assert!(complete.is_some(), "search still running after 3 seconds");
        (matches, limited)
    }

    #[test]
    fn accepted_rows_are_capped_and_cancellation_discards_pending_results() {
        let _guard = SEARCH_TEST.lock().unwrap_or_else(|error| error.into_inner());
        let gen = bump_search_gen();
        let job = SearchJob {
            gen,
            hwnd: 0,
            text: String::new(),
            folder: r"C:\search".into(),
            show_hidden: true,
            emblems: Vec::new(),
            instant_override: Some(true),
            photo: true,
        };
        let mut emit = |_: SearchBatch| {};
        let mut results = Results {
            job: &job,
            folder_key: search::path_key(&job.folder),
            seen: HashSet::new(),
            reachable_roots: HashMap::new(),
            batch: SearchBatch::default(),
            last_flush: None,
            max: 2,
            emit: &mut emit,
        };
        let md = std::fs::metadata(std::env::current_exe().unwrap()).unwrap();
        assert!(results.offer(r"C:\search-other\a.txt", Some(md.clone()), |_| true));
        assert!(results.offer(r"C:\search\skip.txt", Some(md.clone()), |_| false));
        assert!(results.offer(r"C:\search\a.txt", Some(md.clone()), |_| true));
        assert!(results.offer(r"c:\SEARCH\A.TXT", Some(md.clone()), |_| true));
        assert!(!results.offer(r"C:\search\b.txt", Some(md.clone()), |_| true));
        assert!(!results.offer(r"C:\search\c.txt", Some(md), |_| true));
        assert_eq!(results.batch.entries.len(), 2);

        *PENDING.lock().unwrap() = Some((gen, results.batch));
        bump_search_gen();
        assert!(!current(gen));
        assert!(PENDING.lock().unwrap().is_none());
    }

    #[test]
    fn switching_scope_and_tabs_discards_stale_search_results() {
        let _watch = crate::watch::TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        let _guard = SEARCH_TEST.lock().unwrap_or_else(|error| error.into_inner());
        assert!(comum::app2d::init());
        let (fonts, ui, icons, body) = crate::create_formats();
        crate::estado::init(fonts, ui, icons, body);
        let folder = std::env::temp_dir().join(format!("finder-cancel-{}", std::process::id()));
        let folder = folder.to_str().unwrap();
        s().folder = folder.into();
        s().tabs.push(TabState {
            folder: folder.into(),
            tag_view: -1,
            has_cache: true,
            ..Default::default()
        });
        s().search.set_text("finder-cancel-fixture", false);
        enter_search();
        s().search_busy = true;

        let exe = std::env::current_exe().unwrap();
        let md = std::fs::metadata(&exe).unwrap();
        let entry = listing::search_entry(exe.to_str().unwrap(), &md, &[], true).unwrap();
        let stale_batch = || SearchBatch {
            entries: vec![entry.clone()],
            done: true,
            limited: true,
        };
        let this_pc = bump_search_gen();
        *PENDING.lock().unwrap() = Some((this_pc, stale_batch()));

        let folder_chip = comum::pt(
            s().lay.sidebar_w + 200.0,
            s().lay.toolbar_h + tab_bar_h() + 8.0,
        );
        assert!(crate::painel::scope_click(folder_chip));
        assert_eq!(s().search_scope, 1);
        assert!(s().search_busy);
        assert!(!current(this_pc));
        on_search_ready(this_pc);
        apply_batch(this_pc, stale_batch());
        assert!(s().all.is_empty());
        assert!(s().search_busy);
        assert!(!s().search_limited);

        let current_folder = SEARCH_GEN.load(Ordering::Relaxed);
        *PENDING.lock().unwrap() = Some((current_folder, stale_batch()));
        crate::painel::switch_tab(1);
        assert_eq!(s().cur_tab, 1);
        assert!(!current(current_folder));
        assert!(PENDING.lock().unwrap().is_none());
        on_search_ready(current_folder);
        apply_batch(current_folder, stale_batch());
        assert!(s().all.is_empty());
        assert!(!s().search_busy);
        assert!(!s().searching);
        assert!(s().search.is_empty());
    }
}
