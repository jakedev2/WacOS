//! Opt-in asynchronous file-operation queue for Finder:
//! - Same-volume fast rename/move via `MoveFileExW` (fallback to recursive copy+delete across drives)
//! - Atomic file replacement (staged sibling temp file + `MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`)
//! - Preserves NTFS Finder color tags (`tags::read`/`tags::write`) and modification times
//! - Cancellable progress tracking and batch undo/redo pairs

#![allow(dead_code)]

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::windows::fs::{symlink_dir, symlink_file, FileTypeExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use comum::windows::core::HSTRING;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Storage::FileSystem::{
    MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MOVE_FILE_FLAGS,
};
use comum::windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use comum::*;

use crate::acoes::{free_name, stem_of};
use crate::base::*;
use crate::conflito::Escolha;
use crate::tags;
use crate::vistas::{push_undo, UndoOp};

pub const WM_APP_FILEOP: u32 = WM_APP + 34;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpKind {
    Copy,
    Move,
    Duplicate,
}

#[derive(Clone, Debug)]
pub struct JobResult {
    pub kind: OpKind,
    pub dest_dir: String,
    pub escolha: Escolha,
    /// `(source_path, created_or_moved_dst_path)`
    pub completed: Vec<(String, String)>,
    /// Paths that were newly created during Copy/Duplicate (safe to undo without removing pre-existing items).
    pub created: Vec<String>,
    pub skipped: usize,
    pub failed: usize,
    pub access_denied: Vec<String>,
    pub cancelled: bool,
}

#[derive(Clone, Debug)]
pub struct ProgressSnap {
    pub done_items: usize,
    pub total_items: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub current_name: String,
}

static BUSY: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static PROGRESS: Mutex<Option<ProgressSnap>> = Mutex::new(None);

pub fn is_busy() -> bool {
    BUSY.load(Ordering::Relaxed)
}

pub fn cancel_active() {
    if is_busy() {
        CANCEL.store(true, Ordering::Relaxed);
    }
}

pub fn progress_text() -> Option<String> {
    let g = PROGRESS.lock().ok()?;
    let p = g.as_ref()?;
    if p.total_bytes > 0 {
        let pct = ((p.done_bytes as f64 / p.total_bytes as f64) * 100.0).clamp(0.0, 100.0);
        Some(format!("{}/{} · {:.0}% ({})", p.done_items, p.total_items, pct, p.current_name))
    } else {
        Some(format!("{}/{} ({})", p.done_items, p.total_items, p.current_name))
    }
}

fn norm_win_path(p: &Path) -> String {
    let mut s = p.to_string_lossy().replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_lowercase()
}

/// Returns true if `dst_dir` is equal to or nested inside `src` (prevents recursive self-copy).
pub fn is_descendant(src: &Path, dst_dir: &Path) -> bool {
    let s = norm_win_path(src);
    let d = norm_win_path(dst_dir);
    if s.is_empty() || d.is_empty() {
        return false;
    }
    if s == d {
        return true;
    }
    let prefix = if s.ends_with('\\') { s } else { format!("{s}\\") };
    d.starts_with(&prefix)
}

fn is_access_denied(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::PermissionDenied || err.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32)
}

fn win32_err(e: &comum::windows::core::Error) -> io::Error {
    let code = (e.code().0 as u32) & 0xFFFF;
    io::Error::from_raw_os_error(code as i32)
}

fn preserve_tags_and_mtime(src: &Path, dst: &Path) {
    let s_str = src.to_string_lossy();
    let d_str = dst.to_string_lossy();
    let mask = tags::read(&s_str);
    if mask != 0 {
        let _ = tags::write(&d_str, mask);
    }
    if let Ok(md) = fs::symlink_metadata(src) {
        if let Ok(mt) = md.modified() {
            if let Ok(f) = fs::OpenOptions::new().write(true).open(dst) {
                let _ = f.set_modified(mt);
            }
        }
    }
}

fn stream_copy_with_cancel(src: &Path, dst: &Path, cancel: &AtomicBool, on_bytes: &mut impl FnMut(u64)) -> io::Result<()> {
    let mut in_f = File::open(src)?;
    let out_f = File::create(dst)?;
    let r = stream_into(&mut in_f, out_f, cancel, on_bytes);
    // cópia pela metade (disco cheio, leitura que falhou, cancelada) não fica com o nome do arquivo
    if r.is_err() {
        let _ = fs::remove_file(dst);
    }
    r
}

fn stream_into(in_f: &mut File, mut out_f: File, cancel: &AtomicBool, on_bytes: &mut impl FnMut(u64)) -> io::Result<()> {
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = in_f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        out_f.write_all(&buf[..n])?;
        on_bytes(n as u64);
    }
    out_f.flush()?;
    if let Ok(md) = in_f.metadata() {
        if let Ok(mt) = md.modified() {
            let _ = out_f.set_modified(mt);
        }
    }
    Ok(())
}

/// Moves a single existing path to the Recycle Bin so overwritten files remain recoverable.
fn recycle_one(path: &Path) -> bool {
    use comum::windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    let s = path.to_string_lossy().into_owned();
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let moved = undo_batch_copy(std::slice::from_ref(&s)) > 0;
    if com_hr.is_ok() {
        unsafe { CoUninitialize() };
    }
    moved
}

/// Copies a single file. When `replace && dst.exists()`, writes to a sibling temporary file first,
/// preserves NTFS color tags, moves the replaced file to the Recycle Bin, and swaps via `MoveFileExW`.
pub fn copy_file_atomic(src: &Path, dst: &Path, replace: bool, cancel: &AtomicBool, on_bytes: &mut impl FnMut(u64)) -> io::Result<()> {
    copy_file_atomic_tracked(src, dst, replace, cancel, on_bytes, None)
}

fn copy_file_atomic_tracked(
    src: &Path,
    dst: &Path,
    replace: bool,
    cancel: &AtomicBool,
    on_bytes: &mut impl FnMut(u64),
    created: Option<&mut Vec<String>>,
) -> io::Result<()> {
    let exists = fs::symlink_metadata(dst).is_ok();
    if exists && !replace {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "destination exists"));
    }
    let mask = tags::read(&src.to_string_lossy());
    let origin = crate::zipar::read_origin_mark(src);
    if exists && replace {
        let parent = dst.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no parent"))?;
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".wacos-tmp-{}-{seq}", std::process::id()));
        if let Err(e) = stream_copy_with_cancel(src, &tmp, cancel, on_bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        if mask != 0 {
            let _ = tags::write(&tmp.to_string_lossy(), mask);
        }
        if let Some(origin) = &origin {
            crate::zipar::write_origin_mark(&tmp, origin);
        }
        // Keep the overwritten version recoverable in the Recycle Bin before replacing it.
        let _ = recycle_one(dst);
        let a = HSTRING::from(tmp.to_string_lossy().as_ref());
        let b = HSTRING::from(dst.to_string_lossy().as_ref());
        let r = unsafe { MoveFileExW(&a, &b, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
        if let Err(e) = r {
            let _ = fs::remove_file(&tmp);
            return Err(win32_err(&e));
        }
        return Ok(());
    }
    stream_copy_with_cancel(src, dst, cancel, on_bytes)?;
    if mask != 0 {
        let _ = tags::write(&dst.to_string_lossy(), mask);
    }
    if let Some(origin) = &origin {
        crate::zipar::write_origin_mark(dst, origin);
    }
    if let Some(list) = created {
        list.push(dst.to_string_lossy().into_owned());
    }
    Ok(())
}

fn copy_symlink(src: &Path, dst: &Path, ty: fs::FileType, replace: bool) -> io::Result<()> {
    let target = fs::read_link(src)?;
    let create = |path: &Path| {
        if ty.is_symlink_dir() { symlink_dir(&target, path) } else { symlink_file(&target, path) }
    };
    if !replace || fs::symlink_metadata(dst).is_err() {
        return create(dst);
    }
    let parent = dst.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let staged = parent.join(format!(".wacos-link-{}-{seq}", std::process::id()));
    create(&staged)?;
    let from = HSTRING::from(staged.to_string_lossy().as_ref());
    let to = HSTRING::from(dst.to_string_lossy().as_ref());
    if let Err(err) = unsafe { MoveFileExW(&from, &to, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } {
        let _ = if ty.is_symlink_dir() { fs::remove_dir(staged) } else { fs::remove_file(staged) };
        return Err(win32_err(&err));
    }
    Ok(())
}

pub fn copy_entry_recursive(src: &Path, dst: &Path, replace: bool, cancel: &AtomicBool, on_bytes: &mut impl FnMut(u64)) -> io::Result<()> {
    copy_entry_recursive_tracked(src, dst, replace, cancel, on_bytes, None)
}

fn copy_entry_recursive_tracked(
    src: &Path,
    dst: &Path,
    replace: bool,
    cancel: &AtomicBool,
    on_bytes: &mut impl FnMut(u64),
    mut created: Option<&mut Vec<String>>,
) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    let md = fs::symlink_metadata(src)?;
    if md.file_type().is_symlink() {
        let existed = fs::symlink_metadata(dst).is_ok();
        copy_symlink(src, dst, md.file_type(), replace)?;
        if !existed {
            if let Some(list) = created {
                list.push(dst.to_string_lossy().into_owned());
            }
        }
        return Ok(());
    }
    if md.is_dir() {
        if is_descendant(src, dst) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "cannot copy directory into itself"));
        }
        let dir_existed = fs::symlink_metadata(dst).is_ok();
        fs::create_dir_all(dst)?;
        if !dir_existed {
            if let Some(list) = created.as_deref_mut() {
                list.push(dst.to_string_lossy().into_owned());
            }
        }
        preserve_tags_and_mtime(src, dst);
        for ent in fs::read_dir(src)? {
            let ent = ent?;
            let child_src = ent.path();
            let child_dst = dst.join(ent.file_name());
            // When the parent folder is newly created, recording it alone is enough to undo the subtree.
            let child_created = if dir_existed { created.as_deref_mut() } else { None };
            copy_entry_recursive_tracked(&child_src, &child_dst, replace, cancel, on_bytes, child_created)?;
        }
        return Ok(());
    }
    copy_file_atomic_tracked(src, dst, replace, cancel, on_bytes, created)
}

pub fn move_entry(src: &Path, dst: &Path, replace: bool, cancel: &AtomicBool, on_bytes: &mut impl FnMut(u64)) -> io::Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
    }
    let md = fs::symlink_metadata(src)?;
    if md.is_dir() && is_descendant(src, dst) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "cannot move directory into itself"));
    }
    if !replace && fs::symlink_metadata(dst).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "destination exists"));
    }
    let flags = if replace { MOVEFILE_REPLACE_EXISTING } else { MOVE_FILE_FLAGS(0) };
    let a = HSTRING::from(src.to_string_lossy().as_ref());
    let b = HSTRING::from(dst.to_string_lossy().as_ref());
    match unsafe { MoveFileExW(&a, &b, flags) } {
        Ok(()) => {
            on_bytes(md.len());
            Ok(())
        }
        Err(e) => {
            let io_e = win32_err(&e);
            if io_e.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE.0 as i32) {
                move_across_volumes(src, dst, &md, replace, cancel, on_bytes)
            } else {
                Err(io_e)
            }
        }
    }
}

fn measure_total_bytes(paths: &[String]) -> u64 {
    let mut tot = 0u64;
    for p in paths {
        if let Ok(md) = fs::symlink_metadata(p) {
            if !md.is_dir() {
                tot = tot.saturating_add(md.len());
            }
        }
    }
    tot
}

fn move_across_volumes(
    src: &Path,
    dst: &Path,
    md: &fs::Metadata,
    replace: bool,
    cancel: &AtomicBool,
    on_bytes: &mut impl FnMut(u64),
) -> io::Result<()> {
    copy_entry_recursive(src, dst, replace, cancel, on_bytes)?;
    // O alvo de um link de pasta não faz parte da mudança.
    if md.file_type().is_symlink_dir() {
        fs::remove_dir(src)
    } else if md.is_dir() {
        fs::remove_dir_all(src)
    } else {
        fs::remove_file(src)
    }
}

fn resolve_target_path(src: &Path, dest_dir: &Path, kind: OpKind, escolha: Escolha) -> PathBuf {
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir_s = dest_dir.to_string_lossy().into_owned();
    if kind == OpKind::Duplicate {
        let (mut st, mut ex) = stem_of(&name);
        if fs::symlink_metadata(src).map(|m| m.is_dir()).unwrap_or(false) {
            st += &ex;
            ex.clear();
        }
        return dest_dir.join(free_name(&dir_s, &format!("{st}{}", tr(" cópia")), &ex));
    }
    let direct = dest_dir.join(&name);
    if escolha == Escolha::ManterAmbos && fs::symlink_metadata(&direct).is_ok() {
        let (mut st, mut ex) = stem_of(&name);
        if fs::symlink_metadata(src).map(|m| m.is_dir()).unwrap_or(false) {
            st += &ex;
            ex.clear();
        }
        return dest_dir.join(free_name(&dir_s, &st, &ex));
    }
    direct
}

pub fn execute_batch(paths: &[String], dest_dir: &str, kind: OpKind, escolha: Escolha, cancel: &AtomicBool, mut on_progress: impl FnMut(&ProgressSnap)) -> JobResult {
    let mut res = JobResult {
        kind,
        dest_dir: dest_dir.to_string(),
        escolha,
        completed: Vec::new(),
        created: Vec::new(),
        skipped: 0,
        failed: 0,
        access_denied: Vec::new(),
        cancelled: false,
    };
    if escolha == Escolha::Parar {
        return res;
    }
    let replace = escolha == Escolha::Substituir;
    let total_bytes = measure_total_bytes(paths);
    let mut snap = ProgressSnap { done_items: 0, total_items: paths.len(), done_bytes: 0, total_bytes, current_name: String::new() };
    for raw in paths {
        if cancel.load(Ordering::Relaxed) {
            res.cancelled = true;
            break;
        }
        let src = PathBuf::from(raw);
        let dst_parent = if kind == OpKind::Duplicate { src.parent().unwrap_or_else(|| Path::new(dest_dir)).to_path_buf() } else { PathBuf::from(dest_dir) };
        if src.parent().is_some_and(|p| norm_win_path(p) == norm_win_path(&dst_parent)) && kind == OpKind::Move {
            res.skipped += 1;
            continue;
        }
        let dst = resolve_target_path(&src, &dst_parent, kind, escolha);
        snap.current_name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        on_progress(&snap);
        let op_res = match kind {
            OpKind::Copy | OpKind::Duplicate => copy_entry_recursive_tracked(&src, &dst, replace, cancel, &mut |b| {
                snap.done_bytes = snap.done_bytes.saturating_add(b);
            }, Some(&mut res.created)),
            OpKind::Move => move_entry(&src, &dst, replace, cancel, &mut |b| {
                snap.done_bytes = snap.done_bytes.saturating_add(b);
            }),
        };
        match op_res {
            Ok(()) => {
                res.completed.push((raw.clone(), dst.to_string_lossy().into_owned()));
                snap.done_items += 1;
                on_progress(&snap);
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                res.cancelled = true;
                break;
            }
            Err(e) if is_access_denied(&e) => {
                res.access_denied.push(raw.clone());
            }
            Err(_) => {
                res.failed += 1;
            }
        }
    }
    res
}

pub fn undo_batch_move(pairs: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let mut restored = Vec::new();
    let cancel = AtomicBool::new(false);
    for (orig, now) in pairs.iter().rev() {
        let now_p = Path::new(now);
        let orig_p = Path::new(orig);
        if fs::symlink_metadata(orig_p).is_ok() {
            return Err(format!("destination already exists: {orig}"));
        }
        if fs::symlink_metadata(now_p).is_err() {
            continue;
        }
        move_entry(now_p, orig_p, false, &cancel, &mut |_| {}).map_err(|e| e.to_string())?;
        restored.push((now.clone(), orig.clone()));
    }
    Ok(restored)
}

/// desfazer a cópia manda as cópias para a Lixeira (dá para recuperar), nunca apaga de vez: se a pessoa já mexeu
/// na cópia depois de colar, nada se perde
pub fn undo_batch_copy(created: &[String]) -> usize {
    use comum::windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
    use comum::windows::Win32::UI::Shell::*;
    let existing: Vec<&String> = created.iter().rev().filter(|p| fs::symlink_metadata(Path::new(p.as_str())).is_ok()).collect();
    if existing.is_empty() {
        return 0;
    }
    unsafe {
        let Ok(op) = CoCreateInstance::<_, IFileOperation>(&FileOperation, None, CLSCTX_ALL) else { return 0 };
        if let Some(h) = crate::estado::s_pronto().then(|| crate::estado::s().hwnd).filter(|h| !h.0.is_null()) {
            let _ = op.SetOwnerWindow(h);
        }
        let flags = FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_NOERRORUI | FOF_SILENT;
        if op.SetOperationFlags(flags).is_err() {
            return 0;
        }
        for p in &existing {
            let w = wz(p);
            let Ok(it) = SHCreateItemFromParsingName::<_, _, IShellItem>(comum::windows::core::PCWSTR(w.as_ptr()), None) else { continue };
            let _ = op.DeleteItem(&it, None);
        }
        let _ = op.PerformOperations();
    }
    existing.iter().filter(|p| fs::symlink_metadata(Path::new(p.as_str())).is_err()).count()
}

pub fn enqueue_batch(hwnd: HWND, paths: Vec<String>, dest_dir: String, kind: OpKind, escolha: Escolha) {
    if paths.is_empty() || escolha == Escolha::Parar {
        return;
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        flash(&tr("Aguarde a operação atual terminar"));
        return;
    }
    CANCEL.store(false, Ordering::Relaxed);
    let hw = hwnd.0 as isize;
    std::thread::spawn(move || {
        let mut last_tick = std::time::Instant::now();
        let res = execute_batch(&paths, &dest_dir, kind, escolha, &CANCEL, |snap| {
            if let Ok(mut g) = PROGRESS.lock() {
                *g = Some(snap.clone());
            }
            if last_tick.elapsed().as_millis() >= 120 {
                last_tick = std::time::Instant::now();
                unsafe {
                    let _ = PostMessageW(HWND(hw as *mut c_void), WM_APP_FILEOP, WPARAM(0), LPARAM(0));
                }
            }
        });
        if let Ok(mut g) = PROGRESS.lock() {
            *g = None;
        }
        BUSY.store(false, Ordering::Release);
        let boxed = Box::into_raw(Box::new(res));
        unsafe {
            if PostMessageW(HWND(hw as *mut c_void), WM_APP_FILEOP, WPARAM(1), LPARAM(boxed as isize)).is_err() {
                drop(Box::from_raw(boxed));
            }
        }
    });
}

pub unsafe fn on_fileop_msg(dono: HWND, w: WPARAM, l: LPARAM) {
    if w.0 == 0 {
        if let Some(txt) = progress_text() {
            flash(&txt);
        }
        return;
    }
    if w.0 == crate::conflito::FIM_DO_WINDOWS {
        crate::pasta::reload();
        return;
    }
    if l.0 == 0 {
        return;
    }
    let res = *Box::from_raw(l.0 as *mut JobResult);
    if !res.completed.is_empty() {
        match res.kind {
            OpKind::Move => push_undo(UndoOp::BatchMove(res.completed.clone())),
            OpKind::Copy | OpKind::Duplicate => {
                let dsts: Vec<String> = res.completed.iter().map(|(_, d)| d.clone()).collect();
                if res.kind == OpKind::Duplicate && dsts.len() == 1 {
                    crate::estado::s().select_after_reload = file_name(&dsts[0]);
                }
                if !res.created.is_empty() {
                    push_undo(UndoOp::BatchCopy(res.created.clone()));
                }
            }
        }
    }
    if !res.access_denied.is_empty() {
        crate::conflito::executa_shell(dono, &res.access_denied, &res.dest_dir, res.kind == OpKind::Move, res.escolha);
    }
    if res.cancelled {
        flash(&tr("Operação cancelada"));
    } else if res.failed > 0 {
        flash(&tr("Alguns itens não puderam ser concluídos"));
    } else if !res.completed.is_empty() {
        crate::pasta::reload();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        p.push(format!("wacos-fileops-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn copy_atomic_replace_and_no_temp_leftovers() {
        let root = temp_dir("atomic");
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        let src = src_dir.join("note.txt");
        let dst = dst_dir.join("note.txt");
        fs::write(&src, b"new-content").unwrap();
        fs::write(&dst, b"old-content").unwrap();

        let cancel = AtomicBool::new(false);
        let res = execute_batch(&[src.to_string_lossy().into()], &dst_dir.to_string_lossy(), OpKind::Copy, Escolha::Substituir, &cancel, |_| {});
        assert_eq!(res.completed.len(), 1);
        assert_eq!(fs::read(&dst).unwrap(), b"new-content");
        let leftovers: Vec<_> = fs::read_dir(&dst_dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".wacos-tmp-")).collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn recursive_copy_and_descendant_guard() {
        let root = temp_dir("recur");
        let a = root.join("a");
        let sub = a.join("nested");
        let out = root.join("out");
        fs::create_dir_all(&sub).unwrap();
        fs::create_dir_all(&out).unwrap();
        fs::write(sub.join("f.bin"), b"12345").unwrap();

        assert!(is_descendant(&a, &sub));
        assert!(!is_descendant(&a, &out));

        let cancel = AtomicBool::new(false);
        let mut total = 0u64;
        copy_entry_recursive(&a, &out.join("a"), false, &cancel, &mut |b| total += b).unwrap();
        assert_eq!(total, 5);
        assert_eq!(fs::read(out.join("a\\nested\\f.bin")).unwrap(), b"12345");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_volume_fallback_preserves_links_and_leaves_targets_alone() {
        let root = temp_dir("move-links");
        let source = root.join("source");
        let output = root.join("output");
        let external = root.join("outside");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&external).unwrap();
        fs::write(external.join("data.txt"), b"outside").unwrap();
        symlink_file("missing.txt", source.join("dangling")).unwrap();
        symlink_dir(&external, source.join("linked-dir")).unwrap();
        let stop = AtomicBool::new(false);
        let md = fs::symlink_metadata(&source).unwrap();
        move_across_volumes(&source, &output, &md, false, &stop, &mut |_| {}).unwrap();
        assert!(!source.exists());
        assert_eq!(fs::read_link(output.join("dangling")).unwrap(), Path::new("missing.txt"));
        assert_eq!(fs::read(output.join("linked-dir").join("data.txt")).unwrap(), b"outside");

        let dir_link = output.join("linked-dir");
        let relocated = root.join("relocated");
        let md = fs::symlink_metadata(&dir_link).unwrap();
        move_across_volumes(&dir_link, &relocated, &md, false, &stop, &mut |_| {}).unwrap();
        assert!(fs::symlink_metadata(&dir_link).is_err());
        assert_eq!(fs::read(relocated.join("data.txt")).unwrap(), b"outside");
        assert_eq!(fs::read(external.join("data.txt")).unwrap(), b"outside");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cross_volume_fallback_keeps_source_link_if_copy_fails() {
        let root = temp_dir("blocked-link");
        let source = root.join("link");
        let destination = root.join("exists.txt");
        symlink_file("missing.txt", &source).unwrap();
        fs::write(&destination, b"original").unwrap();
        let md = fs::symlink_metadata(&source).unwrap();
        let stop = AtomicBool::new(false);
        assert!(move_across_volumes(&source, &destination, &md, false, &stop, &mut |_| {}).is_err());
        assert_eq!(fs::read_link(&source).unwrap(), Path::new("missing.txt"));
        assert_eq!(fs::read(&destination).unwrap(), b"original");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn move_and_undo_restores_original() {
        let root = temp_dir("move");
        let src_dir = root.join("s");
        let dst_dir = root.join("d");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        let src = src_dir.join("doc.txt");
        fs::write(&src, b"hello").unwrap();

        let cancel = AtomicBool::new(false);
        let res = execute_batch(&[src.to_string_lossy().into()], &dst_dir.to_string_lossy(), OpKind::Move, Escolha::ManterAmbos, &cancel, |_| {});
        assert_eq!(res.completed.len(), 1);
        assert!(!src.exists());
        let moved = PathBuf::from(&res.completed[0].1);
        assert!(moved.exists());

        undo_batch_move(&res.completed).unwrap();
        assert!(src.exists());
        assert!(!moved.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn mid_batch_cancel_stops_remaining_items() {
        let root = temp_dir("cancel");
        let src_dir = root.join("s");
        let dst_dir = root.join("d");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        let f1 = src_dir.join("1.txt");
        let f2 = src_dir.join("2.txt");
        fs::write(&f1, b"1").unwrap();
        fs::write(&f2, b"2").unwrap();

        let cancel = AtomicBool::new(true);
        let res = execute_batch(&[f1.to_string_lossy().into(), f2.to_string_lossy().into()], &dst_dir.to_string_lossy(), OpKind::Copy, Escolha::Substituir, &cancel, |_| {});
        assert!(res.cancelled);
        assert!(res.completed.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_and_undo_copy_cleanup() {
        let root = temp_dir("dup");
        let f1 = root.join("sample.txt");
        fs::write(&f1, b"abc").unwrap();
        let cancel = AtomicBool::new(false);
        let res = execute_batch(&[f1.to_string_lossy().into()], &root.to_string_lossy(), OpKind::Duplicate, Escolha::ManterAmbos, &cancel, |_| {});
        assert_eq!(res.completed.len(), 1);
        let copy_path = PathBuf::from(&res.completed[0].1);
        assert!(copy_path.exists());
        let created: Vec<String> = res.completed.iter().map(|(_, d)| d.clone()).collect();
        // o desfazer vai pela Lixeira (IFileOperation): precisa do COM na thread do teste
        unsafe {
            use comum::windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        assert_eq!(undo_batch_copy(&created), 1);
        assert!(!copy_path.exists());
        assert!(f1.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_file_atomic_preserves_zone_identifier() {
        let root = temp_dir("zone");
        let src = root.join("downloaded.exe");
        let dst = root.join("copied.exe");
        let existing = root.join("existing.exe");
        fs::write(&src, b"new-bin").unwrap();
        fs::write(&existing, b"old-bin").unwrap();

        let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
        crate::zipar::write_origin_mark(&src, mark);

        let cancel = AtomicBool::new(false);
        copy_file_atomic(&src, &dst, false, &cancel, &mut |_| {}).unwrap();
        assert_eq!(crate::zipar::read_origin_mark(&dst).as_deref(), Some(mark.as_slice()));

        copy_file_atomic(&src, &existing, true, &cancel, &mut |_| {}).unwrap();
        assert_eq!(fs::read(&existing).unwrap(), b"new-bin");
        assert_eq!(crate::zipar::read_origin_mark(&existing).as_deref(), Some(mark.as_slice()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_replace_and_undo_preserves_existing_files() {
        let root = temp_dir("replace-undo");
        let src_folder = root.join("src").join("docs");
        let dst_root = root.join("dst");
        let dst_folder = dst_root.join("docs");
        fs::create_dir_all(&src_folder).unwrap();
        fs::create_dir_all(&dst_folder).unwrap();
        fs::write(src_folder.join("new.txt"), b"added").unwrap();
        fs::write(src_folder.join("shared.txt"), b"updated").unwrap();
        fs::write(dst_folder.join("existing.txt"), b"keep-me").unwrap();
        fs::write(dst_folder.join("shared.txt"), b"original").unwrap();

        let cancel = AtomicBool::new(false);
        let res = execute_batch(
            &[src_folder.to_string_lossy().into()],
            &dst_root.to_string_lossy(),
            OpKind::Copy,
            Escolha::Substituir,
            &cancel,
            |_| {},
        );
        assert_eq!(res.completed.len(), 1);
        // Only the newly created file should be tracked for undo — not the existing destination folder.
        assert_eq!(res.created, vec![dst_folder.join("new.txt").to_string_lossy().into_owned()]);

        unsafe {
            use comum::windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        assert_eq!(undo_batch_copy(&res.created), 1);
        assert!(!dst_folder.join("new.txt").exists());
        assert!(dst_folder.exists());
        assert_eq!(fs::read(dst_folder.join("existing.txt")).unwrap(), b"keep-me");
        assert_eq!(fs::read(dst_folder.join("shared.txt")).unwrap(), b"updated");
        let _ = fs::remove_dir_all(&root);
    }
}
