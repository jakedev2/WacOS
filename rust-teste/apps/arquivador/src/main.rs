#![windows_subsystem = "windows"]
mod archive;
mod art;
mod chrome;
mod dialogs;
mod operations;
mod pane;
mod transfer;
mod views;

use archive::{Entry, Format, Progress};
use comum::app2d as ui;
use comum::idioma::tr;
use comum::windows::core::Interface;
use comum::windows::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::Com::*,
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};
use comum::{col, pc, rf, rgb, semaforo, wz, Cor, Global, RectF};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

const TITLE: &str = "Utilitário de Arquivamento";
const FILTER: &str = "*.zip;*.7z;*.tar;*.gz;*.tgz;*.rar";
const LOCATIONS: [&str; 3] = ["Mesma pasta", "Perguntar sempre", "Pasta personalizada"];
const AFTER: [&str; 3] = ["Manter arquivo", "Mover para a Lixeira", "Apagar"];
const LEVELS: [&str; 4] = ["Sem compressão", "Rápida", "Normal", "Máxima"];
const AFTER_CREATE: [&str; 3] = ["Manter originais", "Mover para a Lixeira", "Apagar"];
fn table_top() -> f32 {
    chrome::HEIGHT + if s().path.is_some() { 26.0 } else { 0.0 }
}
const ROW: f32 = 29.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Browser,
    Create,
    Preferences,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Close,
    Minimize,
    Zoom,
    Open,
    Extract(bool),
    ExtractTo,
    OpenEntry,
    ShowPane,
    Back,
    New,
    Preferences,
    Search,
    Password,
    AddArchive(bool),
    AddMenu,
    Delete,
    Rename,
    NewFolder,
    TogglePane,
    Copy,
    Test,
    NameOk,
    NameCancel,
    NameEdit,
    DialogOk,
    DialogCancel,
    DialogEdit,
    DialogReveal,
    CreatePassword,
    CreateReveal,
    Remove(usize),
    Add(bool),
    Format,
    Level,
    Destination,
    Create,
    Location,
    Custom,
    After,
    Reveal,
    DefaultFormat,
    AfterCreate,
    Cancel,
}

#[derive(Clone)]
enum Request {
    Open(PathBuf),
    Extract {
        names: Vec<String>,
        destination: PathBuf,
        selected: bool,
    },
    Preview(Entry),
    Check,
    Edit(operations::Edit),
    Copy(Vec<String>, bool),
    Test,
}

struct Failure {
    password: bool,
    missing_rar: bool,
    details: String,
}

enum Finish {
    Open(PathBuf, Vec<Entry>, Option<u64>),
    Edited(Vec<Entry>, Option<u64>),
    Copied(Vec<PathBuf>, bool),
    Tested(Vec<String>),
    Preview(PathBuf),
    Checked,
    Extracted(PathBuf, bool),
    Created(PathBuf),
    OriginalsHandled(PathBuf),
}
enum Event {
    Progress(Progress),
    Done(Result<Finish, Failure>),
}
struct Job {
    receive: mpsc::Receiver<Event>,
    cancel: Arc<AtomicBool>,
    progress: Progress,
}

struct Prefs {
    location: usize,
    custom: String,
    after: usize,
    reveal: bool,
    format: usize,
    after_create: usize,
}
impl Prefs {
    fn load() -> Self {
        let map = comum::ajustes::ler_padrao();
        let number = |name: &str, default: usize| {
            map.get(name)
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(default)
        };
        Self {
            location: number("arquivo_local", 0).min(2),
            custom: map.get("arquivo_pasta").cloned().unwrap_or_default(),
            after: number("arquivo_apos_extrair", 0).min(2),
            reveal: number("arquivo_revelar", 1) != 0,
            format: number("arquivo_formato", 0).min(2),
            after_create: number("arquivo_apos_criar_originais", 0).min(2),
        }
    }
}

struct State {
    view: View,
    path: Option<PathBuf>,
    archive_ready: bool,
    archive_size: Option<u64>,
    unpacked_size: u64,
    pane: pane::Pane,
    name_dialog: Option<dialogs::Name>,
    drag_origin: Option<(f32, f32, Option<usize>)>,
    entries: Vec<Entry>,
    rows: Vec<Entry>,
    folders: String,
    search: String,
    search_edit: bool,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    scroll: usize,
    hits: Vec<(RectF, Action)>,
    inputs: Vec<PathBuf>,
    sizes: BTreeMap<PathBuf, Option<(bool, u64)>>,
    sizing: mpsc::Receiver<(PathBuf, Option<(bool, u64)>)>,
    size_sender: mpsc::Sender<(PathBuf, Option<(bool, u64)>)>,
    create_visible: bool,
    dialog: Option<dialogs::Password>,
    retry: Option<Request>,
    encrypted_header: bool,
    output: Option<PathBuf>,
    format: usize,
    level: usize,
    password: String,
    extract_password: String,
    prefs: Prefs,
    job: Option<Job>,
    status: String,
    hot: Option<usize>,
    active: bool,
    lights_hot: bool,
    quick_extract: Option<bool>,
    closing: bool,
    appearance: (bool, bool, bool, bool),
    gfx: Option<comum::tahoe::Gfx>,
}

static STATE: Global<Option<State>> = Global::new(None);
fn s() -> &'static mut State {
    STATE.get().as_mut().unwrap()
}

fn look() -> (bool, bool, bool, bool) {
    let a = semaforo::ler(false);
    (ui::dark(), a.aqua, a.liquid, a.leopard)
}
fn refresh() {
    let appearance = look();
    if s().appearance != appearance {
        let (_, _, liquid, leopard) = appearance;
        if !liquid {
            art::reset();
            s().gfx = None;
        }
        if s().appearance.3 != leopard {
            ui::update_family();
        }
        s().appearance = appearance;
        chrome::apply(ui::wnd());
        ui::invalidate();
    }
}

fn update_rows() {
    let state = s();
    let prefix = &state.folders;
    let query = state.search.to_lowercase();
    let mut rows = BTreeMap::new();
    for entry in &state.entries {
        let Some(tail) = entry.path.strip_prefix(prefix) else {
            continue;
        };
        if let Some((head, _)) = tail.split_once('/') {
            if !head.to_lowercase().contains(&query) {
                continue;
            }
            let name = format!("{prefix}{head}");
            rows.entry(name.clone()).or_insert_with(|| Entry {
                path: name,
                directory: true,
                ..Entry::default()
            });
        } else if !tail.is_empty() && tail.to_lowercase().contains(&query) {
            rows.insert(entry.path.clone(), entry.clone());
        }
    }
    let mut rows: Vec<_> = rows.into_values().collect();
    rows.sort_by_cached_key(|e| (!e.directory, e.path.to_lowercase()));
    state.rows = rows;
    state.selected.clear();
    state.anchor = None;
    state.scroll = 0;
    pane::update();
}

fn start(
    label: &str,
    work: impl FnOnce(&AtomicBool, &dyn Fn(Progress)) -> archive::Result<Finish> + Send + 'static,
) {
    if s().job.is_some() {
        return;
    }
    let (send, receive) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    s().job = Some(Job {
        receive,
        cancel: cancel.clone(),
        progress: Progress::default(),
    });
    s().status = tr(label);
    std::thread::spawn(move || {
        let last = std::cell::Cell::new(None::<std::time::Instant>);
        let emit = |progress| {
            if last.get().is_none_or(|t| t.elapsed().as_millis() >= 40) {
                last.set(Some(std::time::Instant::now()));
                let _ = send.send(Event::Progress(progress));
            }
        };
        let result = work(&cancel, &emit).map_err(|error| Failure {
            password: archive::password_error(error.as_ref()),
            missing_rar: error.is::<archive::RarEncryptionUnavailable>(),
            details: error.to_string(),
        });
        let _ = send.send(Event::Done(result));
    });
    unsafe {
        SetTimer(ui::wnd(), 1, 45, None);
    }
    ui::invalidate();
}

fn open(path: PathBuf) {
    s().view = View::Browser;
    s().archive_ready = false;
    s().path = Some(path.clone());
    s().entries.clear();
    s().archive_size = None;
    s().unpacked_size = 0;
    s().encrypted_header = false;
    pane::reset();
    update_rows();
    request(Request::Open(path), s().extract_password.clone());
}

fn encrypted() -> bool {
    s().path.is_some() && (s().encrypted_header || s().entries.iter().any(|entry| entry.encrypted))
}

fn request(action: Request, password: String) {
    let path = match &action {
        Request::Open(path) => path.clone(),
        _ => match s().path.clone() {
            Some(path) => path,
            None => return,
        },
    };
    s().retry = Some(action.clone());
    s().extract_password = password.clone();
    match action {
        Request::Open(_) => start("Lendo arquivo…", move |cancel, _| {
            let list = archive::list(&path, &password, cancel)?;
            let size = std::fs::metadata(&path).ok().map(|m| m.len());
            Ok(Finish::Open(path, list, size))
        }),
        Request::Extract {
            names,
            destination,
            selected,
        } => {
            let list = s().entries.clone();
            start("Expandindo…", move |cancel, emit| {
                archive::extract(&path, &destination, &list, &names, &password, cancel, emit)
                    .map(|path| Finish::Extracted(path, !selected))
            });
        }
        Request::Preview(entry) => start("Expandindo…", move |cancel, emit| {
            archive::preview(&path, &entry.path, &password, cancel, emit).map(Finish::Preview)
        }),
        Request::Edit(command) => {
            let entries = s().entries.clone();
            start("Atualizando arquivo…", move |cancel, emit| {
                let list = operations::modify(&path, &entries, &command, &password, cancel, emit)?;
                let size = std::fs::metadata(&path).ok().map(|m| m.len());
                Ok(Finish::Edited(list, size))
            });
        }
        Request::Copy(names, drag) => {
            let entries = s().entries.clone();
            start("Expandindo…", move |cancel, emit| {
                operations::stage_copy(&path, &names, &entries, &password, cancel, emit)
                    .map(|paths| Finish::Copied(paths, drag))
            });
        }
        Request::Test => {
            let entries = s().entries.clone();
            start("Verificando arquivo…", move |cancel, emit| {
                operations::test(&path, &entries, &password, cancel, emit).map(Finish::Tested)
            });
        }
        Request::Check => {
            let entry = s()
                .entries
                .iter()
                .find(|e| e.encrypted && !e.directory)
                .map(|e| e.path.clone());
            start("Lendo arquivo…", move |cancel, _| {
                if let Some(name) = entry {
                    archive::check_password(&path, &name, &password, cancel)?;
                } else {
                    archive::list(&path, &password, cancel)?;
                }
                Ok(Finish::Checked)
            });
        }
    }
}
fn preview(entry: Entry) {
    if entry.directory {
        s().folders = format!("{}/", entry.path);
        s().search.clear();
        update_rows();
        ui::invalidate();
    } else if entry.encrypted && s().extract_password.is_empty() {
        dialogs::password(Request::Preview(entry), false);
    } else {
        request(Request::Preview(entry), s().extract_password.clone());
    }
}

fn extract(selected: bool, quick: Option<bool>) {
    let Some(path) = s().path.clone() else { return };
    let names = if selected {
        let st = s();
        st.selected
            .iter()
            .filter_map(|i| st.rows.get(*i))
            .map(|e| e.path.clone())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    if selected && names.is_empty() {
        return;
    }
    let needs_password = s().entries.iter().any(|e| {
        e.encrypted
            && (names.is_empty()
                || names.iter().any(|name| {
                    name == &e.path
                        || e.path
                            .strip_prefix(name)
                            .is_some_and(|tail| tail.starts_with('/'))
                }))
    });
    let prefs = &s().prefs;
    let dest = if quick == Some(true)
        || quick.is_none()
            && (prefs.location == 1 || prefs.location == 2 && prefs.custom.is_empty())
    {
        pick(true, false).into_iter().next()
    } else if quick.is_none() && prefs.location == 2 {
        Some(PathBuf::from(&prefs.custom))
    } else {
        Some(
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
                .to_owned(),
        )
    };
    let Some(dest) = dest else { return };
    let action = Request::Extract {
        names,
        destination: dest,
        selected,
    };
    if needs_password && s().extract_password.is_empty() {
        dialogs::password(action, false);
    } else {
        request(action, s().extract_password.clone());
    }
}

fn selection() -> Vec<Entry> {
    let state = s();
    state
        .selected
        .iter()
        .filter_map(|i| state.rows.get(*i))
        .cloned()
        .collect()
}

fn run_protected(action: Request, password_required: bool) {
    if password_required && s().extract_password.is_empty() {
        dialogs::password(action, false);
    } else {
        request(action, s().extract_password.clone());
    }
}

fn archive_path(name: &str) -> String {
    format!("{}{name}", s().folders)
}

fn edit_allowed() -> bool {
    if !s().archive_ready {
        return false;
    }
    let Some(path) = s().path.as_deref() else {
        return false;
    };
    if operations::editable(path) {
        return true;
    }
    let message = if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rar"))
    {
        "Para editar RAR, instale o WinRAR com Rar.exe."
    } else {
        "Formato somente leitura."
    };
    dialogs::alert(&tr(message));
    false
}

fn edit_archive(command: operations::Edit) {
    if s().job.is_none() && edit_allowed() {
        run_protected(Request::Edit(command), encrypted());
    }
}

fn copy_selected(drag: bool) {
    let names = selection().into_iter().map(|e| e.path).collect::<Vec<_>>();
    if names.is_empty() {
        return;
    }
    let locked = s().entries.iter().any(|entry| {
        entry.encrypted
            && names
                .iter()
                .any(|name| operations::within(&entry.path, name))
    });
    run_protected(Request::Copy(names, drag), locked);
}

fn archive_menu(at: POINT, row: Option<usize>) {
    if !s().archive_ready || s().job.is_some() || s().dialog.is_some() || s().name_dialog.is_some()
    {
        return;
    }
    if let Some(i) = row {
        if !s().selected.contains(&i) {
            s().selected.clear();
            s().selected.insert(i);
        }
        s().anchor = Some(i);
    }
    pane::update();
    ui::invalidate();
    let count = s().selected.len();
    let options = [
        ("Abrir", Action::OpenEntry, count == 1),
        ("Prévia do item", Action::ShowPane, count == 1),
        ("Copiar", Action::Copy, count > 0),
        ("Expandir para…", Action::ExtractTo, count > 0),
        ("Adicionar arquivos…", Action::AddArchive(false), true),
        ("Nova Pasta", Action::NewFolder, true),
        ("Renomear", Action::Rename, count == 1),
        ("Apagar", Action::Delete, count > 0),
        ("Verificar arquivo", Action::Test, true),
    ];
    let items = options
        .iter()
        .enumerate()
        .map(|(i, (key, _, enabled))| {
            let item = comum::ctxmenu::Item::new(tr(key), i as i32 + 1).disabled(!*enabled);
            match i {
                2 => item.shortcut("Ctrl+C"),
                6 => item.shortcut("F2"),
                7 => item.shortcut("Del"),
                _ => item,
            }
        })
        .collect::<Vec<_>>();
    let id = comum::ctxmenu::show_items(ui::wnd(), at, &items);
    if id > 0 {
        choose(options[(id - 1) as usize].1);
    }
}

fn update_entries(entries: Vec<Entry>, size: Option<u64>) {
    s().archive_ready = true;
    s().archive_size = size;
    s().unpacked_size = entries
        .iter()
        .filter(|e| !e.directory)
        .fold(0u64, |sum, e| {
            sum.saturating_add(e.size.unwrap_or_default())
        });
    s().entries = entries;
    pane::reset();
    update_rows();
}

fn add_inputs(paths: Vec<PathBuf>) {
    let mut pending = Vec::new();
    for path in paths {
        if !s().inputs.contains(&path) {
            if !s().sizes.contains_key(&path) {
                pending.push(path.clone());
            }
            s().inputs.push(path);
        }
    }
    if !pending.is_empty() {
        let sender = s().size_sender.clone();
        let hwnd = ui::wnd().0 as usize;
        std::thread::spawn(move || {
            for path in pending {
                let size = archive::input_size(&path).map(|size| (path.is_dir(), size));
                if sender.send((path, size)).is_err() {
                    break;
                }
                ui::post(HWND(hwnd as *mut _), WM_APP + 10, 0, 0);
            }
        });
    }
}
fn suggested_output() -> Option<PathBuf> {
    let first = s().inputs.first()?;
    let base = if s().inputs.len() == 1 {
        first.file_name()?.to_string_lossy().into_owned()
    } else {
        tr("Arquivo")
    };
    Some(first.with_file_name(format!("{base}.{}", Format::ALL[s().format].extension())))
}

fn create(quick: bool) {
    if s().inputs.is_empty() {
        return;
    }
    let format = Format::ALL[s().format];
    let output = if quick {
        let first = &s().inputs[0];
        let base = if s().inputs.len() == 1 {
            first
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            tr("Arquivo")
        };
        first.with_file_name(format!("{base}.{}", format.extension()))
    } else {
        let Some(output) = s().output.clone().or_else(suggested_output) else {
            return;
        };
        output
    };
    let inputs = s().inputs.clone();
    let level = s().level;
    let password = s().password.clone();
    start("Comprimindo…", move |cancel, emit| {
        archive::create(
            &inputs, &output, format, level, &password, quick, cancel, emit,
        )
        .map(Finish::Created)
    });
}

fn reveal(path: &Path) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe.with_file_name("WacOSFinder.exe"))
            .arg(path.parent().unwrap_or(Path::new(".")))
            .arg(format!(
                "--selecionar={}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ))
            .spawn();
    }
}

fn after_extract(path: &Path, complete: bool) {
    if s().prefs.reveal {
        reveal(path);
    }
    let Some(archive) = s().path.clone() else {
        return;
    };
    let action = s().prefs.after;
    if action == 0 || !complete {
        return;
    }
    if dialogs::message_box(
        &format!(
            "{}\n{}",
            tr("Remover o arquivo original?"),
            archive.display()
        ),
        &tr(TITLE),
        MB_YESNO | MB_ICONQUESTION,
    ) != IDYES
    {
        return;
    }
    if action == 2 {
        if std::fs::remove_file(&archive).is_err() {
            s().status = tr("Não foi possível remover o arquivo.");
            return;
        }
    } else {
        let mut from = wz(&archive.to_string_lossy());
        from.push(0);
        let mut op = SHFILEOPSTRUCTW {
            hwnd: ui::wnd(),
            wFunc: FO_DELETE,
            pFrom: pc(&from),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_NOERRORUI | FOF_SILENT).0 as u16,
            ..Default::default()
        };
        if unsafe { SHFileOperationW(&mut op) } != 0 || op.fAnyOperationsAborted.as_bool() {
            s().status = tr("Não foi possível remover o arquivo.");
            return;
        }
    }
    s().path = None;
    s().archive_ready = false;
    s().archive_size = None;
    s().unpacked_size = 0;
    s().entries.clear();
    pane::reset();
    update_rows();
}

fn after_create(output: PathBuf) {
    let action = s().prefs.after_create;
    if action == 0 {
        return;
    }
    let inputs = s().inputs.clone();
    let names = inputs
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    if dialogs::message_box(
        &format!(
            "{}\n{names}",
            tr(if action == 1 {
                "Mover originais para a Lixeira?"
            } else {
                "Apagar originais?"
            })
        ),
        &tr(TITLE),
        MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
    ) != IDYES
    {
        return;
    }
    start("Processando originais…", move |cancel, _| {
        let canon = |p: &Path| {
            std::fs::canonicalize(p).map(|p| PathBuf::from(p.to_string_lossy().to_lowercase()))
        };
        let target = canon(&output)?;
        // A selected directory can also contain the archive just written.
        for input in &inputs {
            if target.starts_with(canon(input)?) {
                return Err(std::io::Error::other("destination inside source").into());
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("cancelled").into());
        }
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let result = (|| -> archive::Result<()> {
                let op: IFileOperation =
                    CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
                let flags = FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOFX_EARLYFAILURE;
                op.SetOperationFlags(if action == 1 {
                    // o que não cabe na Lixeira seria apagado de vez: aí o Windows pergunta
                    flags | FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING
                } else {
                    flags
                })?;
                for input in &inputs {
                    let path = wz(&std::path::absolute(input)?.to_string_lossy());
                    let item: IShellItem = SHCreateItemFromParsingName(pc(&path), None)?;
                    op.DeleteItem(&item, None)?;
                }
                op.PerformOperations()?;
                if op.GetAnyOperationsAborted()?.as_bool() {
                    return Err(std::io::Error::other("file operation aborted").into());
                }
                Ok(())
            })();
            CoUninitialize();
            result?;
        }
        Ok(Finish::OriginalsHandled(output))
    });
}

fn poll() {
    let mut changed = false;
    loop {
        let Some(job) = &mut s().job else { break };
        match job.receive.try_recv() {
            Ok(Event::Progress(progress)) => {
                job.progress = progress;
                changed = true;
            }
            Ok(Event::Done(result)) => {
                let cancelled = job.cancel.load(Ordering::Relaxed);
                s().job = None;
                unsafe {
                    let _ = KillTimer(ui::wnd(), 1);
                }
                if s().closing {
                    unsafe {
                        let _ = DestroyWindow(ui::wnd());
                    }
                    return;
                }
                changed = true;
                let retry = s().retry.take();
                let was_password = s().dialog.is_some();
                if result.is_ok() || cancelled {
                    s().dialog = None;
                }
                if result.is_ok() && was_password {
                    pane::reset();
                }
                match result {
                    Ok(Finish::Preview(path)) => {
                        let file = wz(&path.to_string_lossy());
                        let verb = wz("open");
                        let opened = unsafe {
                            ShellExecuteW(
                                ui::wnd(),
                                pc(&verb),
                                pc(&file),
                                None,
                                None,
                                SW_SHOWNORMAL,
                            )
                        };
                        if opened.0 as isize <= 32 {
                            dialogs::alert(&tr("Não foi possível abrir o arquivo."));
                        }
                        s().status.clear();
                    }
                    Ok(Finish::Checked) => {
                        s().status.clear();
                        pane::reset();
                        pane::update();
                    }
                    Ok(Finish::Edited(list, size)) => {
                        update_entries(list, size);
                        s().status = tr("Arquivo atualizado");
                    }
                    Ok(Finish::Copied(paths, drag)) => {
                        if drag {
                            if ui::key_down(VK_LBUTTON.0) {
                                if transfer::drag(&paths).is_err() {
                                    dialogs::alert(&tr("Não foi possível arrastar os arquivos."));
                                }
                            } else {
                                s().status = tr("Use Ctrl+C para copiar os arquivos.");
                            }
                        } else if transfer::copy(&paths).is_ok() {
                            s().status = tr("Arquivos copiados");
                        } else {
                            dialogs::alert(&tr("Não foi possível copiar os arquivos."));
                        }
                    }
                    Ok(Finish::Tested(failures)) => {
                        if failures.is_empty() {
                            s().status = tr("Nenhum erro encontrado");
                            if !ui::modo_foto() {
                                dialogs::message_box(
                                    &s().status,
                                    &tr("Verificar arquivo"),
                                    MB_OK | MB_ICONINFORMATION,
                                );
                            }
                        } else {
                            let detail = failures
                                .iter()
                                .filter(|name| !name.is_empty())
                                .map(String::as_str)
                                .collect::<Vec<_>>()
                                .join("\n");
                            s().status = tr("Falha na verificação");
                            dialogs::alert(&format!("{}\n{detail}", s().status));
                        }
                    }
                    Ok(Finish::Open(path, entries, size)) => {
                        s().path = Some(path);
                        s().encrypted_header = was_password;
                        s().folders.clear();
                        s().search.clear();
                        s().status.clear();
                        update_entries(entries, size);
                        if let Some(ask) = s().quick_extract.take() {
                            extract(false, Some(ask));
                        }
                    }
                    Ok(Finish::Created(path)) => {
                        s().status = path.display().to_string();
                        after_create(path);
                    }
                    Ok(Finish::OriginalsHandled(path)) => {
                        s().status = path.display().to_string();
                        s().inputs.retain(|p| p.exists());
                    }
                    Ok(Finish::Extracted(path, complete)) => {
                        s().status = path.display().to_string();
                        after_extract(&path, complete);
                    }
                    Err(_) if cancelled => {
                        s().status = tr("Operação cancelada.");
                        s().quick_extract = None;
                    }
                    Err(error) if error.password && retry.is_some() => {
                        let attempted = !s().extract_password.is_empty();
                        s().extract_password.clear();
                        dialogs::password(retry.unwrap(), attempted);
                    }
                    Err(error) => {
                        s().dialog = None;
                        s().quick_extract = None;
                        s().status = tr("Não foi possível processar o arquivo.");
                        let text = if error.missing_rar {
                            tr("RAR criptografado requer 7-Zip ou WinRAR.")
                        } else {
                            format!("{}\n\n{}", s().status, error.details)
                        };
                        dialogs::alert(&text);
                    }
                }
                pane::update();
            }
            Err(_) => break,
        }
    }
    if changed {
        ui::invalidate();
    }
}

fn pick(folder: bool, multiple: bool) -> Vec<PathBuf> {
    fn paths(folder: bool, multiple: bool) -> comum::windows::core::Result<Vec<PathBuf>> {
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let mut options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST;
            if folder {
                options |= FOS_PICKFOLDERS;
            }
            if multiple {
                options |= FOS_ALLOWMULTISELECT;
            }
            if !folder && !multiple {
                let title = wz(&tr("Arquivos compactados"));
                let spec = wz(FILTER);
                dialog.SetFileTypes(&[Common::COMDLG_FILTERSPEC {
                    pszName: pc(&title),
                    pszSpec: pc(&spec),
                }])?;
            }
            dialog.SetOptions(options)?;
            dialogs::centered(|| dialog.Show(ui::wnd()))?;
            let items = dialog.GetResults()?;
            (0..items.GetCount()?)
                .map(|i| {
                    let path = items.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                    let result = PathBuf::from(path.to_string()?);
                    CoTaskMemFree(Some(path.0.cast()));
                    Ok(result)
                })
                .collect()
        }
    }
    paths(folder, multiple).unwrap_or_default()
}

fn save_path() -> Option<PathBuf> {
    use comum::windows::core::{PCWSTR, PWSTR};
    use comum::windows::Win32::UI::Controls::{Dialogs::*, NMHDR};

    unsafe extern "system" fn hook(child: HWND, msg: u32, _: WPARAM, lp: LPARAM) -> usize {
        if msg == WM_NOTIFY && lp.0 != 0 && (*(lp.0 as *const NMHDR)).code == CDN_INITDONE {
            if let Ok(dialog) = GetParent(child) {
                dialogs::center(ui::wnd(), dialog);
            }
        }
        0
    }

    let ext = Format::ALL[s().format].extension();
    let default = wz(ext);
    let suggested = s().output.clone().or_else(suggested_output);
    let folder = suggested
        .as_deref()
        .and_then(Path::parent)
        .map(|p| wz(&p.to_string_lossy()));
    let name = suggested
        .as_deref()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("{}.{ext}", tr("Arquivo")));
    let mut buffer = vec![0u16; 32768];
    let name = wz(&name);
    buffer.get_mut(..name.len())?.copy_from_slice(&name);
    let filter = format!("{ext}\0*.{ext}\0\0")
        .encode_utf16()
        .collect::<Vec<_>>();
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: ui::wnd(),
        lpstrFilter: pc(&filter),
        nFilterIndex: 1,
        lpstrFile: PWSTR(buffer.as_mut_ptr()),
        nMaxFile: buffer.len() as u32,
        lpstrInitialDir: folder.as_ref().map_or_else(PCWSTR::null, |f| pc(f)),
        lpstrDefExt: pc(&default),
        lpfnHook: Some(hook),
        Flags: OFN_EXPLORER | OFN_ENABLEHOOK | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    dialogs::centered(|| unsafe { GetSaveFileNameW(&mut dialog).as_bool() })
        .then(|| PathBuf::from(comum::from_w(&buffer)))
}

fn search_field() {
    let old = s().search.clone();
    let mut r = views::search_rect(ui::size().width);
    r.left += 24.0;
    r.right -= 5.0;
    ui::field_open(r, &old.clone(), 13.0, false, move |text, code| {
        s().search_edit = false;
        s().search = if code == VK_ESCAPE.0 as i32 {
            old.clone()
        } else {
            text
        };
        update_rows();
    });
    s().search_edit = true;
}

fn inline_password() {
    let r = views::create_password_rect(ui::size().width);
    let shown = s().create_visible;
    dialogs::edit(r, &s().password.clone(), shown, |value, code| {
        if code != VK_ESCAPE.0 as i32 {
            s().password = value;
        }
        ui::invalidate();
    });
}

fn choose(action: Action) {
    if s().name_dialog.is_some() {
        dialogs::choose_name(action);
        return;
    }
    if s().dialog.is_some() {
        dialogs::choose(action);
        return;
    }
    let luz = match action {
        Action::Close => 0,
        Action::Minimize => 1,
        Action::Zoom => 2,
        _ => -1,
    };
    if luz >= 0 && !comum::elastico::segurar(ui::wnd(), luz) {
        return;
    }
    unsafe {
        match action {
            Action::Close => {
                ui::post(ui::wnd(), WM_CLOSE, 0, 0);
                return;
            }
            Action::Minimize => {
                let _ = ShowWindow(ui::wnd(), SW_MINIMIZE);
                return;
            }
            Action::Zoom => {
                zoom();
                return;
            }
            _ => (),
        }
    }
    if s().job.is_some() {
        if matches!(action, Action::Cancel) {
            if let Some(job) = &s().job {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        return;
    }
    match action {
        Action::Open => {
            if let Some(path) = pick(false, false).into_iter().next() {
                s().extract_password.clear();
                s().encrypted_header = false;
                s().path = Some(path.clone());
                s().quick_extract = None;
                s().entries.clear();
                update_rows();
                open(path);
            }
        }
        Action::Extract(selected) => extract(selected, None),
        Action::ExtractTo => extract(true, Some(true)),
        Action::Back => {
            if s().view != View::Browser {
                s().view = View::Browser;
            } else {
                s().folders.pop();
                let end = s().folders.rfind('/').map_or(0, |i| i + 1);
                s().folders.truncate(end);
                update_rows();
            }
        }
        Action::New => {
            s().view = View::Create;
            s().inputs.clear();
            s().scroll = 0;
            s().create_visible = false;
            s().output = None;
            s().password.clear();
        }
        Action::Preferences => s().view = View::Preferences,
        Action::Search => search_field(),
        Action::Password => {
            if encrypted() {
                dialogs::password(Request::Check, false);
            }
        }
        Action::CreatePassword => inline_password(),
        Action::CreateReveal => {
            s().create_visible = !s().create_visible;
            if !dialogs::set_password_visibility(s().create_visible) {
                inline_password();
            }
        }
        Action::Remove(index) => {
            if index < s().inputs.len() {
                s().inputs.remove(index);
            }
            s().scroll = s().scroll.min(s().inputs.len().saturating_sub(1));
        }
        Action::OpenEntry => {
            if let Some(item) = selection().into_iter().next() {
                preview(item);
            }
        }
        Action::ShowPane | Action::TogglePane => {
            s().pane.enabled = action == Action::ShowPane || !s().pane.enabled;
            pane::update();
        }
        Action::AddMenu => {
            let rect = s().hits.iter().find(|(_, a)| *a == action).map(|(r, _)| *r);
            if let Some(r) = rect {
                let point = ui::to_screen(
                    ui::wnd(),
                    (r.left * ui::sc()) as i32,
                    (r.bottom * ui::sc()) as i32,
                );
                let items = [
                    comum::ctxmenu::Item::new(tr("Adicionar arquivos…"), 1),
                    comum::ctxmenu::Item::new(tr("Adicionar pastas…"), 2),
                ];
                let id = comum::ctxmenu::show_items(ui::wnd(), point, &items);
                if id == 1 || id == 2 {
                    choose(Action::AddArchive(id == 2));
                }
            }
        }
        Action::AddArchive(folder) => {
            if edit_allowed() {
                let paths = pick(folder, true);
                if !paths.is_empty() {
                    edit_archive(operations::Edit::Add(s().folders.clone(), paths));
                }
            }
        }
        Action::Delete => {
            let names = selection().into_iter().map(|e| e.path).collect::<Vec<_>>();
            if !names.is_empty()
                && edit_allowed()
                && dialogs::message_box(
                    &format!("{} ({})", tr("Apagar os itens selecionados?"), names.len()),
                    &tr(TITLE),
                    MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
                ) == IDYES
            {
                edit_archive(operations::Edit::Delete(names));
            }
        }
        Action::Rename => {
            let items = selection();
            if items.len() == 1 && edit_allowed() {
                dialogs::name(Some(items[0].clone()));
            }
        }
        Action::NewFolder => {
            if edit_allowed() {
                dialogs::name(None);
            }
        }
        Action::Copy => copy_selected(false),
        Action::Test => {
            if s().archive_ready {
                run_protected(Request::Test, encrypted());
            }
        }
        Action::Add(folder) => add_inputs(pick(folder, true)),
        Action::Format => {
            if let Some(value) = views::popup(action, &formats()[..3], s().format) {
                s().format = value;
                s().output = None;
                if !Format::ALL[value].supports_password() {
                    s().password.clear();
                }
            }
        }
        Action::Level => {
            if let Some(value) = views::popup(action, &LEVELS.map(tr), s().level) {
                s().level = value;
            }
        }
        Action::Destination => {
            if let Some(path) = save_path() {
                s().output = Some(path);
            }
        }
        Action::Create => create(false),
        Action::Location => {
            if let Some(value) = views::popup(action, &LOCATIONS.map(tr), s().prefs.location) {
                s().prefs.location = value;
                ui::set_app_setting("arquivo_local", &value.to_string());
            }
        }
        Action::Custom => {
            set_custom();
        }
        Action::After => {
            if let Some(value) = views::popup(action, &AFTER.map(tr), s().prefs.after) {
                s().prefs.after = value;
                ui::set_app_setting("arquivo_apos_extrair", &value.to_string());
            }
        }
        Action::Reveal => {
            s().prefs.reveal = !s().prefs.reveal;
            ui::set_app_setting("arquivo_revelar", if s().prefs.reveal { "1" } else { "0" });
        }
        Action::DefaultFormat => {
            if let Some(value) = views::popup(action, &formats()[..3], s().prefs.format) {
                s().prefs.format = value;
                s().format = value;
                ui::set_app_setting("arquivo_formato", &value.to_string());
            }
        }
        Action::AfterCreate => {
            if let Some(value) = views::popup(action, &AFTER_CREATE.map(tr), s().prefs.after_create)
            {
                s().prefs.after_create = value;
                ui::set_app_setting("arquivo_apos_criar_originais", &value.to_string());
            }
        }
        Action::Close
        | Action::Minimize
        | Action::Zoom
        | Action::Cancel
        | Action::DialogOk
        | Action::DialogCancel
        | Action::DialogEdit
        | Action::DialogReveal
        | Action::NameOk
        | Action::NameCancel
        | Action::NameEdit => (),
    }
    pane::update();
    ui::invalidate();
}
fn formats() -> [String; Format::ALL.len()] {
    Format::ALL.map(|format| format.extension().into())
}

fn set_custom() -> bool {
    if let Some(path) = pick(true, false).into_iter().next() {
        s().prefs.custom = path.to_string_lossy().into_owned();
        ui::set_app_setting("arquivo_pasta", &s().prefs.custom);
        true
    } else {
        false
    }
}

fn ink() -> Cor {
    if s().appearance.0 {
        col(1.0, 1.0, 1.0, 0.94)
    } else {
        col(0.0, 0.0, 0.0, 0.88)
    }
}
fn subtle() -> Cor {
    Cor { a: 0.58, ..ink() }
}
fn divider() -> Cor {
    Cor { a: 0.15, ..ink() }
}
fn label(text: &str, rect: RectF, color: Cor) {
    ui::text(text, &ui::fmt(13.0), rect, color);
}
fn button(text: &str, rect: RectF, action: Action, enabled: bool) {
    use comum::kit::{Botao, Papel};
    let (dark, golden, liquid, leopard) = s().appearance;
    let hot = s().hot == Some(s().hits.len()) && enabled;
    let texto = if enabled { ink() } else { subtle() };
    if liquid {
        Botao::novo(rect, text, Papel::Normal).ativo(enabled).hover(hot).desenhar();
        if golden {
            unsafe {
                comum::vidro::borda(ui::rt(), rect, 12.0, 1.0, dark, 0.5, false, 0.3, 0.0, 0.0);
            }
        }
    } else {
        let color = if dark { rgb(61, 61, 66, 1.0) } else { rgb(251, 251, 253, 1.0) };
        Botao::novo(rect, text, Papel::Cores { fundo: color, texto })
            .borda(divider())
            .hover(hot)
            .raio(if leopard { 13.0 } else { 6.0 })
            .desenhar();
    }
    if enabled {
        s().hits.push((rect, action));
    }
}
fn text_button(key: &str, x: f32, y: f32, width: f32, action: Action, enabled: bool) {
    button(&tr(key), rf(x, y, x + width, y + 29.0), action, enabled);
}
fn draw() {
    let size = ui::size();
    let (w, h) = (size.width, size.height);
    let dark = s().appearance.0;
    ui::clear(ui::tinted(if dark {
        rgb(29, 29, 33, 1.0)
    } else {
        rgb(247, 247, 249, 1.0)
    }));
    s().hits.clear();
    let busy = s().job.is_some();
    views::toolbar(w, busy);
    let top = table_top();
    let body_bottom = h - if busy { 84.0 } else { 27.0 };
    match s().view {
        View::Browser => {
            views::breadcrumb(w);
            let full = w;
            let w = pane::list_width(w);
            if w < full {
                pane::draw(w, full, top, body_bottom);
            }
            let compact = w < full;
            let columns = if compact {
                [44.0, w * 0.45, w * 0.58, w * 0.755, w * 0.855, w - 13.0]
            } else {
                [44.0, w * 0.49, w * 0.62, w * 0.75, w * 0.85, w - 13.0]
            };
            let header_format = ui::fmt(if compact { 12.0 } else { 13.0 });
            let header_inset = if compact { 8.0 } else { 4.0 };
            for (i, title) in ["Nome", "Tamanho", "Compactado", "Taxa", "Modificado"]
                .iter()
                .enumerate()
            {
                ui::text(
                    &tr(title),
                    &header_format,
                    rf(columns[i], top, columns[i + 1] - header_inset, top + ROW),
                    subtle(),
                );
            }
            ui::line(
                comum::pt(14.0, top + ROW),
                comum::pt(w - 14.0, top + ROW),
                divider(),
                1.0,
            );
            let count = ((body_bottom - top - ROW) / ROW).max(0.0) as usize;
            let max_scroll = s().rows.len().saturating_sub(count.max(1));
            let state = s();
            state.scroll = state.scroll.min(max_scroll);
            // "Animações líquidas": as linhas deslizam até a posição numa mola SMOOTH do rust-glass (a rolagem
            // continua contada em linhas; só o desenho anda entre elas)
            let visto = rolo_suave(state.scroll as f32);
            let primeira = (visto.floor().max(0.0) as usize).min(state.rows.len());
            let fracao = visto - primeira as f32;
            let animando = (visto - state.scroll as f32).abs() > 0.001;
            if animando {
                ui::push_clip(rf(0.0, top + ROW, w, body_bottom));
            }
            for (offset, e) in state.rows.iter().skip(primeira).take(count + animando as usize).enumerate() {
                let y = top + ROW + (offset as f32 - fracao) * ROW;
                let select = state.selected.contains(&(offset + primeira));
                if select || offset % 2 == 0 {
                    ui::fill(
                        rf(14.0, y, w - 14.0, y + ROW),
                        if select {
                            accent(0.25)
                        } else {
                            Cor { a: 0.035, ..ink() }
                        },
                        5.0,
                    );
                }
                views::entry_icon(22.0, y + ROW / 2.0, e.directory, &e.path);
                let name = e.path.rsplit('/').next().unwrap_or(&e.path);
                let bytes = |n: Option<u64>| {
                    n.filter(|_| !e.directory)
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| "—".into())
                };
                let ratio = match (e.size, e.packed) {
                    (Some(size), Some(packed)) if size > 0 && !e.directory => {
                        format!("{:.0}%", 100.0 - packed as f64 * 100.0 / size as f64)
                    }
                    _ => "—".into(),
                };
                for (i, value) in [
                    name.to_owned(),
                    bytes(e.size),
                    bytes(e.packed),
                    ratio,
                    e.modified.clone(),
                ]
                .iter()
                .enumerate()
                {
                    label(
                        value,
                        rf(columns[i], y, columns[i + 1] - 4.0, y + ROW),
                        if i == 0 { ink() } else { subtle() },
                    );
                }
            }
            if animando {
                ui::pop_clip();
            }
            if s().entries.is_empty() && !busy && s().status.is_empty() {
                label(
                    &tr("Abra um arquivo compactado para ver seu conteúdo."),
                    rf(22.0, 170.0, w - 22.0, 214.0),
                    subtle(),
                );
            }
        }
        View::Create => views::create(w, body_bottom, busy),
        View::Preferences => views::preferences(w),
    }
    if s().name_dialog.is_some() {
        dialogs::draw_name(w, h);
        return;
    }
    if s().dialog.is_some() {
        dialogs::draw(w, h);
        return;
    }
    if s().view == View::Browser {
        views::status_bar(w, h);
    }
    let h = if s().view == View::Browser {
        h - 26.0
    } else {
        h
    };
    if busy {
        let p = s().job.as_ref().unwrap().progress.clone();
        let fraction = if p.total > 0 {
            ((p.done as f32 + p.fraction) / p.total as f32).min(1.0)
        } else {
            0.0
        };
        let width = w - 159.0;
        ui::fill(rf(22.0, h - 25.0, width, h - 18.0), divider(), 3.5);
        if fraction > 0.0 {
            ui::fill(
                rf(22.0, h - 25.0, 22.0 + (width - 22.0) * fraction, h - 18.0),
                accent(1.0),
                3.5,
            );
        }
        let status = if p.name.is_empty() {
            s().status.clone()
        } else {
            format!(
                "{:3.0}%   {}/{}   {}",
                fraction * 100.0,
                p.done + 1,
                p.total,
                p.name
            )
        };
        label(&status, rf(22.0, h - 59.0, width, h - 29.0), ink());
        text_button("Cancelar", w - 138.0, h - 48.0, 116.0, Action::Cancel, true);
    } else if s().view != View::Browser {
        let hover = s()
            .hot
            .and_then(|i| s().hits.get(i))
            .and_then(|(_, action)| views::hint(*action));
        let status = hover.as_deref().unwrap_or(&s().status);
        label(status, rf(22.0, h - 40.0, w - 22.0, h - 8.0), subtle());
    }
}

fn accent(alpha: f32) -> Cor {
    if semaforo::grafite() {
        rgb(118, 126, 140, alpha)
    } else {
        rgb(0, 122, 255, alpha)
    }
}

fn paint() {
    if s().appearance.2 && !ui::modo_foto() {
        if s().gfx.is_none() {
            s().gfx = comum::tahoe::Gfx::init_below_children(ui::wnd());
            chrome::apply(ui::wnd());
            resize();
        }
        if let Some(gfx) = &s().gfx {
            if gfx.minimizada() {
                return; // ao restaurar, o WM_SIZE pede o quadro de novo
            }
            if let Some(dc) = gfx.begin(ui::sc() * 96.0) {
                let rt = dc.cast().unwrap();
                let brush = unsafe { dc.CreateSolidColorBrush(&ink(), None) };
                if let Ok(brush) = brush {
                    ui::s().rt = Some(rt);
                    ui::s().br = Some(brush);
                    draw();
                    let _ = s().gfx.as_ref().unwrap().end();
                    return;
                }
            }
        }
    }
    if ui::begin_paint() {
        draw();
        ui::end_paint();
    }
}
fn resize() {
    if let Some(gfx) = &mut s().gfx {
        let mut rect = RECT::default();
        unsafe {
            let _ = GetClientRect(ui::wnd(), &mut rect);
        }
        if rect.right > 0 && rect.bottom > 0 {
            gfx.resize(rect.right as u32, rect.bottom as u32);
        }
    }
}

fn hit_action(x: f32, y: f32) -> Option<Action> {
    s().hits
        .iter()
        .find(|(rect, _)| chrome::contains(*rect, x, y))
        .map(|(_, action)| *action)
}

fn row_at(x: f32, y: f32) -> Option<usize> {
    let top = table_top() + ROW;
    if x < 12.0
        || x >= pane::list_width(ui::size().width)
        || y < top
        || y >= ui::size().height - 27.0
    {
        return None;
    }
    let index = s().scroll + ((y - top) / ROW) as usize;
    (index < s().rows.len()).then_some(index)
}

fn click(x: f32, y: f32, double: bool) {
    if let Some(button) = hit_action(x, y) {
        if !double {
            choose(button);
        }
        return;
    }
    if s().dialog.is_some()
        || s().name_dialog.is_some()
        || s().view != View::Browser
        || s().job.is_some()
    {
        return;
    }
    let Some(i) = row_at(x, y) else { return };
    let st = s();
    let Some(row) = st.rows.get(i) else { return };
    if double {
        st.drag_origin = None;
        preview(row.clone());
    } else {
        let mut collapse = None;
        if ui::key_down(VK_SHIFT.0) {
            let a = st.anchor.unwrap_or(i);
            st.selected.clear();
            st.selected.extend(a.min(i)..=a.max(i));
        } else if ui::key_down(VK_CONTROL.0) {
            if !st.selected.insert(i) {
                st.selected.remove(&i);
            }
            st.anchor = Some(i);
        } else {
            if st.selected.contains(&i) && st.selected.len() > 1 {
                collapse = Some(i);
            } else {
                st.selected.clear();
                st.selected.insert(i);
            }
            st.anchor = Some(i);
        }
        if st.selected.contains(&i) {
            st.drag_origin = Some((x, y, collapse));
        }
        pane::update();
    }

    ui::invalidate();
}

unsafe fn zoom() {
    let h = ui::wnd();
    let _ = ShowWindow(
        h,
        if IsZoomed(h).as_bool() {
            SW_RESTORE
        } else {
            SW_MAXIMIZE
        },
    );
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_NCCALCSIZE if wp.0 != 0 => {
                chrome::client_rect(h, lp);
                return LRESULT(0);
            }
            WM_NCHITTEST => return chrome::hit_test(h, lp),
            WM_NCLBUTTONDBLCLK if wp.0 == HTCAPTION as usize => {
                zoom();
                return LRESULT(0);
            }
            WM_NCACTIVATE => {
                s().active = wp.0 != 0;
                ui::invalidate();
                return LRESULT(1);
            }
            WM_PAINT => return ui::wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                ui::on_size(lp);
                dialogs::resize_password_field();
                resize();
                ui::invalidate();
            }
            WM_DPICHANGED => {
                ui::on_dpi(wp, lp);
                resize();
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lp.0 as *mut MINMAXINFO);
                let scale = ui::sc();
                info.ptMinTrackSize.x = (730.0 * scale) as i32;
                info.ptMinTrackSize.y = (480.0 * scale) as i32;
                return LRESULT(0);
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_ACTIVATE => refresh(),
            WM_TIMER if wp.0 == 1 => poll(),
            WM_TIMER if wp.0 == 2 => refresh(),
            WM_CLOSE => {
                if let Some(job) = &s().job {
                    job.cancel.store(true, Ordering::Relaxed);
                    s().closing = true;
                    return LRESULT(0);
                }
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                let bg = if s().appearance.0 {
                    ui::colorref(46, 46, 49)
                } else {
                    ui::colorref(247, 247, 249)
                };
                return ui::field_colors(HDC(wp.0 as *mut _), bg);
            }
            msg if msg == WM_APP + 77 => {
                if GetFocus() != ui::s().field.h {
                    ui::field_close();
                }
            }
            WM_COMMAND
                if (wp.0 >> 16) as u16 == EN_CHANGE as u16
                    && s().view == View::Browser
                    && s().search_edit
                    && lp.0 == ui::s().field.h.0 as isize =>
            {
                let h = ui::s().field.h;
                let mut text = vec![0u16; GetWindowTextLengthW(h) as usize + 1];
                GetWindowTextW(h, &mut text);
                s().search = comum::from_w(&text);
                update_rows();
                ui::invalidate();
            }
            WM_MOUSEMOVE => {
                let x = comum::get_x_lparam(lp) as f32 / ui::sc();
                let y = comum::get_y_lparam(lp) as f32 / ui::sc();
                if wp.0 & 1 != 0
                    && s().job.is_none()
                    && s()
                        .drag_origin
                        .is_some_and(|(sx, sy, _)| (x - sx).abs() > 6.0 || (y - sy).abs() > 6.0)
                {
                    s().drag_origin = None;
                    let _ = ReleaseCapture();
                    copy_selected(true);
                    return LRESULT(0);
                }
                let hot = s()
                    .hits
                    .iter()
                    .position(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom);
                let light = x < 72.0 && y < chrome::HEIGHT;
                if s().hot != hot || s().lights_hot != light {
                    s().hot = hot;
                    s().lights_hot = light;
                    ui::invalidate();
                }
                let mut tracking = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: h,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tracking);
            }
            WM_MOUSELEAVE | WM_NCMOUSEMOVE => {
                if s().hot.take().is_some() || s().lights_hot {
                    s().lights_hot = false;
                    ui::invalidate();
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let x = comum::get_x_lparam(lp) as f32 / ui::sc();
                let y = comum::get_y_lparam(lp) as f32 / ui::sc();
                if let Some(action @ (Action::CreateReveal | Action::DialogReveal)) =
                    hit_action(x, y)
                {
                    // A second fast press is WM_LBUTTONDBLCLK for these windows.
                    choose(action);
                    return LRESULT(0);
                }
                SetFocus(h).ok();
                ui::field_close();
                click(x, y, m == WM_LBUTTONDBLCLK);
                if s().drag_origin.is_some() {
                    SetCapture(h);
                } else if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
            }
            WM_CAPTURECHANGED => s().drag_origin = None,
            WM_LBUTTONUP => {
                let origin = s().drag_origin.take();
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                if let Some((_, _, Some(i))) = origin {
                    s().selected.clear();
                    s().selected.insert(i);
                    pane::update();
                    ui::invalidate();
                }
            }
            WM_CONTEXTMENU if s().view == View::Browser => {
                let x = comum::get_x_lparam(lp);
                let y = comum::get_y_lparam(lp);
                if x == -1 && y == -1 {
                    let i = s().selected.iter().next().copied();
                    let row = i.unwrap_or(s().scroll).saturating_sub(s().scroll);
                    let point = ui::to_screen(
                        h,
                        (76.0 * ui::sc()) as i32,
                        ((table_top() + ROW * (1.5 + row as f32)) * ui::sc()) as i32,
                    );
                    archive_menu(point, i);
                } else {
                    let mut point = POINT { x, y };
                    let _ = ScreenToClient(h, &mut point);
                    let (x_, y_) = (point.x as f32 / ui::sc(), point.y as f32 / ui::sc());
                    if x_ < pane::list_width(ui::size().width) && y_ >= table_top() {
                        archive_menu(POINT { x, y }, row_at(x_, y_));
                    }
                }
                return LRESULT(0);
            }
            msg if msg == WM_APP + 12 => pane::finished(),
            msg if msg == WM_APP + 13 => choose(if wp.0 == 1 {
                Action::NameOk
            } else {
                Action::NameCancel
            }),
            msg if msg == WM_APP + 10 => {
                while let Ok((path, size)) = s().sizing.try_recv() {
                    s().sizes.insert(path, size);
                }
                ui::invalidate();
            }
            msg if msg == WM_APP + 11 => choose(if wp.0 == 1 {
                Action::DialogOk
            } else {
                Action::DialogCancel
            }),
            WM_DROPFILES => {
                let drop = HDROP(wp.0 as *mut _);
                let mut paths = Vec::new();
                if s().job.is_none() && s().dialog.is_none() && s().name_dialog.is_none() {
                    for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                        let mut data = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
                        DragQueryFileW(drop, i, Some(&mut data));
                        use std::os::windows::ffi::OsStringExt;
                        paths.push(PathBuf::from(std::ffi::OsString::from_wide(
                            &data[..data.len() - 1],
                        )));
                    }
                }
                DragFinish(drop);
                if paths.is_empty() {
                    return LRESULT(0);
                }
                if s().view == View::Browser && s().archive_ready {
                    edit_archive(operations::Edit::Add(s().folders.clone(), paths));
                } else if s().view == View::Browser || s().view == View::Create {
                    if paths.len() == 1 && operations::is_archive(&paths[0]) {
                        s().extract_password.clear();
                        open(paths.remove(0));
                    } else {
                        if s().view != View::Create {
                            choose(Action::New);
                        }
                        add_inputs(paths);
                    }
                }
                ui::invalidate();
            }
            WM_MOUSEWHEEL => {
                let delta = if ui::wheel_delta(wp) > 0.0 { -3 } else { 3 };
                let point = ui::screen_to_client(h, lp);
                if s().pane.enabled
                    && s().view == View::Browser
                    && point.x as f32 / ui::sc() >= pane::list_width(ui::size().width)
                {
                    s().pane.scroll = s().pane.scroll.saturating_add_signed(delta);
                    ui::invalidate();
                    return LRESULT(0);
                }
                let st = s();
                let max = if st.view == View::Browser {
                    st.rows.len()
                } else {
                    st.inputs.len()
                };
                st.scroll = st
                    .scroll
                    .saturating_add_signed(delta)
                    .min(max.saturating_sub(1));
                ui::invalidate();
            }
            WM_KEYDOWN => match VIRTUAL_KEY(wp.0 as u16) {
                VK_ESCAPE if s().name_dialog.is_some() => choose(Action::NameCancel),
                VK_RETURN if s().name_dialog.is_some() => choose(Action::NameOk),
                VK_F2 if s().view == View::Browser => choose(Action::Rename),
                VK_DELETE if s().view == View::Browser => choose(Action::Delete),
                VK_SPACE if s().view == View::Browser => choose(Action::TogglePane),
                VIRTUAL_KEY(0x4e) if ui::key_down(VK_CONTROL.0) => choose(Action::New),
                VIRTUAL_KEY(0x43) if ui::key_down(VK_CONTROL.0) && s().view == View::Browser => {
                    choose(Action::Copy)
                }
                VIRTUAL_KEY(0x41)
                    if ui::key_down(VK_CONTROL.0)
                        && s().view == View::Browser
                        && s().dialog.is_none()
                        && s().name_dialog.is_none()
                        && s().job.is_none() =>
                {
                    let state = s();
                    state.selected = (0..state.rows.len()).collect();
                    pane::update();
                    ui::invalidate();
                }
                VK_ESCAPE if s().dialog.is_some() => choose(Action::DialogCancel),
                VK_RETURN if s().dialog.is_some() => choose(Action::DialogOk),
                VK_RETURN if s().view == View::Browser && s().job.is_none() => {
                    let st = s();
                    if let Some(entry) = st
                        .selected
                        .iter()
                        .next()
                        .and_then(|i| st.rows.get(*i))
                        .cloned()
                    {
                        preview(entry);
                    }
                }
                VK_ESCAPE if s().job.is_some() => choose(Action::Cancel),
                VK_BACK => choose(Action::Back),
                VIRTUAL_KEY(0x46) if ui::key_down(VK_CONTROL.0) && s().view == View::Browser => {
                    choose(Action::Search)
                }
                VIRTUAL_KEY(0x4F) if ui::key_down(VK_CONTROL.0) => choose(Action::Open),
                _ => (),
            },
            _ => (),
        }
        DefWindowProcW(h, m, wp, lp)
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    let mode = first.as_deref().and_then(|p| p.to_str()).unwrap_or("");
    let prefs = Prefs::load();
    let format = prefs.format;
    if ui::modo_foto() {
        let style =
            std::env::args().find_map(|arg| arg.strip_prefix("--estilo=").map(str::to_owned));
        if let Some(style) = style {
            semaforo::forcar(semaforo::Estado {
                liquid: matches!(style.as_str(), "golden" | "tahoe"),
                aqua: style == "golden",
                leopard: style == "leopard",
                ..Default::default()
            });
        }
    }
    if !ui::init() {
        return;
    }
    let (size_sender, sizing) = mpsc::channel();
    *STATE.get() = Some(State {
        view: View::Browser,
        path: None,
        archive_ready: false,
        archive_size: None,
        unpacked_size: 0,
        pane: pane::Pane::default(),
        name_dialog: None,
        drag_origin: None,
        entries: Vec::new(),
        rows: Vec::new(),
        folders: String::new(),
        search: String::new(),
        search_edit: false,
        selected: BTreeSet::new(),
        anchor: None,
        scroll: 0,
        hits: Vec::new(),
        inputs: Vec::new(),
        sizes: BTreeMap::new(),
        size_sender,
        sizing,
        create_visible: false,
        dialog: None,
        retry: None,
        encrypted_header: false,
        output: None,
        format,
        level: 2,
        password: String::new(),
        extract_password: String::new(),
        prefs,
        job: None,
        status: String::new(),
        hot: None,
        active: true,
        lights_hot: false,
        quick_extract: None,
        closing: false,
        appearance: look(),
        gfx: None,
    });
    let Some(h) = chrome::create(&tr(TITLE)) else {
        return;
    };
    unsafe {
        let _ = comum::windows::Win32::System::Ole::OleInitialize(None);
        DragAcceptFiles(h, true);
    }
    ui::show(h, SW_SHOWNORMAL);
    unsafe {
        SetTimer(h, 2, 650, None);
    }
    match mode {
        "--preferences" => s().view = View::Preferences,
        "--new" => s().view = View::Create,
        "--compress" | "--compress-quick" => {
            s().view = View::Create;
            add_inputs(
                args.take_while(|arg| arg != "--foto")
                    .map(PathBuf::from)
                    .collect(),
            );
            if mode == "--compress-quick" {
                s().format = 0;
                create(true);
            }
        }
        "--open" | "--expand-here" | "--expand-to" => {
            if let Some(path) = args.next().map(PathBuf::from) {
                s().quick_extract = match mode {
                    "--expand-here" => Some(false),
                    "--expand-to" => Some(true),
                    _ => None,
                };
                s().path = Some(path.clone());
                open(path);
            }
        }
        _ if !mode.starts_with("--") => {
            if let Some(path) = first.map(PathBuf::from) {
                s().path = Some(path.clone());
                open(path);
            }
        }
        _ => (),
    }
    ui::run();
}

/// a rolagem desenhada (em linhas), seguindo a real numa mola SMOOTH do rust-glass com "Animações líquidas"
fn rolo_suave(alvo: f32) -> f32 {
    if !comum::liquido::ligado() || comum::liquido::reduzir_movimento() {
        return alvo;
    }
    thread_local! {
        static MOLA: std::cell::RefCell<(comum::liquido::Spring, comum::liquido::Relogio)> = std::cell::RefCell::new((comum::liquido::Spring::new(0.0), Default::default()));
    }
    MOLA.with(|m| {
        let mut m = m.borrow_mut();
        let dt = m.1.dt();
        if m.0.step_within(alvo, comum::liquido::Tuning::SMOOTH, dt, 0.002) {
            ui::invalidate();
        } else {
            m.1.parar();
        }
        m.0.value
    })
}
