//! Cliente opcional do Everything. A janela de resposta pertence à thread da busca.
use std::cell::RefCell;
use std::path::{Component, Path, Prefix};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use comum::windows::core::w;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::WindowsAndMessaging::*;

// Query2W and the full-path reply layout are defined in the official ES IPC header:
// https://github.com/voidtools/ES/blob/8a88033f72bff11c1eebd35e51d6ed5c3caf8c22/src/everything_ipc.h#L763-L852
const QUERY2W: usize = 18;
const IS_NTFS_DRIVE_INDEXED: usize = 400;
const IS_DB_LOADED: usize = 401;
const FULL_PATH_AND_NAME: u32 = 4;
const SORT_NAME_ASCENDING: u32 = 1;
const PAGE_SIZE: u32 = 256;
const SEARCH_TIMEOUT: Duration = Duration::from_millis(600);
const SEND_TIMEOUT_MS: u32 = 120;
const MAX_REPLY_BYTES: usize = 17 * 1024 * 1024;

static REPLY_ID: AtomicU32 = AtomicU32::new(1);
static REGISTERED: OnceLock<bool> = OnceLock::new();

struct Page {
    total: u32,
    next_offset: u32,
    paths: Vec<String>,
}

struct Pending {
    provider: HWND,
    id: u32,
    offset: u32,
    result: Option<Option<Page>>,
}

thread_local! {
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
}

struct ReplyWindow(HWND);

impl ReplyWindow {
    fn create() -> Option<Self> {
        let instance: HINSTANCE = unsafe { GetModuleHandleW(None).ok()?.into() };
        let class = w!("ArquivosEverythingReply");
        if !*REGISTERED.get_or_init(|| unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(receive),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            }) != 0
        }) {
            return None;
        }
        unsafe {
            CreateWindowExW(
                Default::default(),
                class,
                w!(""),
                Default::default(),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                instance,
                None,
            )
            .ok()
            .map(Self)
        }
    }
}

impl Drop for ReplyWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

unsafe extern "system" fn receive(hwnd: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message != WM_COPYDATA || l.0 == 0 {
        return DefWindowProcW(hwnd, message, w, l);
    }
    PENDING.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(pending) = slot.as_mut() else {
            return LRESULT(0);
        };
        let data = &*(l.0 as *const COPYDATASTRUCT);
        // Some providers omit the sender HWND. This window and the per-request ID still bind the reply.
        if pending.result.is_some()
            || data.dwData != pending.id as usize
            || (w.0 != 0 && w.0 != pending.provider.0 as usize)
        {
            return LRESULT(0);
        }
        let len = data.cbData as usize;
        let page = if data.lpData.is_null() || !(20..=MAX_REPLY_BYTES).contains(&len) {
            None
        } else {
            parse_page(
                std::slice::from_raw_parts(data.lpData.cast(), len),
                pending.offset,
            )
        };
        pending.result = Some(page);
        LRESULT(1)
    })
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
}

fn valid_path(path: &str) -> bool {
    let path = Path::new(path);
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(prefix)) if matches!(
            prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_) | Prefix::UNC(..) | Prefix::VerbatimUNC(..)))
        && !path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
}

fn parse_page(bytes: &[u8], expected_offset: u32) -> Option<Page> {
    let total = read_u32(bytes, 0)?;
    let count = read_u32(bytes, 4)?;
    let next_offset = expected_offset.checked_add(count)?;
    if read_u32(bytes, 8)? != expected_offset
        || read_u32(bytes, 12)? != FULL_PATH_AND_NAME
        || count > PAGE_SIZE
        || (count != 0 && next_offset > total)
    {
        return None;
    }
    let table_end = 20 + count as usize * 8;
    if table_end > bytes.len() {
        return None;
    }
    let mut paths = Vec::with_capacity(count as usize);
    for item in 0..count as usize {
        let offset = read_u32(bytes, 24 + item * 8)? as usize;
        if offset < table_end {
            return None;
        }
        let units = read_u32(bytes, offset)? as usize;
        if units == 0 || units > 32_767 {
            return None;
        }
        let data = offset.checked_add(4)?;
        let end = data.checked_add(units * 2)?;
        if bytes.get(end..end.checked_add(2)?)? != [0, 0] {
            return None;
        }
        let wide: Vec<u16> = bytes
            .get(data..end)?
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        if wide.contains(&0) {
            return None;
        }
        let Ok(path) = String::from_utf16(&wide) else {
            continue;
        };
        if !valid_path(&path) {
            return None;
        }
        paths.push(path);
    }
    Some(Page {
        total,
        next_offset,
        paths,
    })
}

fn send(provider: HWND, message: u32, w: WPARAM, l: LPARAM, timeout_ms: u32) -> Option<usize> {
    let mut reply = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            provider,
            message,
            w,
            l,
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            timeout_ms,
            Some(&mut reply),
        )
    };
    (sent.0 != 0).then_some(reply)
}

pub struct Everything(HWND);

impl Everything {
    pub fn running() -> Option<Self> {
        let class = w!("EVERYTHING_TASKBAR_NOTIFICATION");
        #[cfg(test)]
        let named_class = std::env::var("WACOS_FINDER_LIVE_EVERYTHING_INSTANCE")
            .ok()
            .map(|instance| comum::wz(&format!("EVERYTHING_TASKBAR_NOTIFICATION_({instance})")));
        #[cfg(test)]
        let class = named_class.as_deref().map_or(class, comum::pc);
        let provider = unsafe { FindWindowW(class, None).ok()? };
        (send(
            provider,
            WM_USER,
            WPARAM(IS_DB_LOADED),
            LPARAM(0),
            SEND_TIMEOUT_MS,
        ) == Some(1))
        .then_some(Self(provider))
    }

    pub fn covers(&self, path: &str) -> bool {
        self.drive_status(path, SEND_TIMEOUT_MS).unwrap_or(false)
    }

    // Fixture checks need a definite yes/no. A busy provider must not count
    // as proof that a drive is unindexed. Keep the short fallback in Finder.
    #[cfg(test)]
    pub fn live_drive_status(&self, path: &str) -> Option<bool> {
        self.drive_status(path, 2_000)
    }

    fn drive_status(&self, path: &str, timeout_ms: u32) -> Option<bool> {
        let Component::Prefix(prefix) = Path::new(path).components().next()? else {
            return None;
        };
        let letter = match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter.to_ascii_uppercase(),
            _ => return None,
        };
        if !letter.is_ascii_uppercase() {
            return None;
        }
        match send(
            self.0,
            WM_USER,
            WPARAM(IS_NTFS_DRIVE_INDEXED),
            LPARAM((letter - b'A') as isize),
            timeout_ms,
        ) {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        }
    }

    /// True means the indexed results were exhausted or the consumer has enough results.
    pub fn search(
        &self,
        query: &str,
        alive: &impl Fn() -> bool,
        on_path: &mut impl FnMut(&str) -> bool,
    ) -> bool {
        let Some(window) = ReplyWindow::create() else {
            return false;
        };
        let deadline = Instant::now() + SEARCH_TIMEOUT;
        let mut offset = 0;
        while alive() && Instant::now() < deadline {
            let Some(page) = self.page(window.0, query, offset, deadline, alive) else {
                return false;
            };
            let advanced = offset < page.next_offset;
            offset = page.next_offset;
            for path in page.paths {
                if !alive() || !on_path(&path) {
                    return true;
                }
            }
            if offset >= page.total {
                return true;
            }
            if !advanced {
                return false;
            }
        }
        false
    }

    fn page(
        &self,
        receiver: HWND,
        query: &str,
        offset: u32,
        deadline: Instant,
        alive: &impl Fn() -> bool,
    ) -> Option<Page> {
        let id = REPLY_ID.fetch_add(1, Ordering::Relaxed);
        let mut bytes = Vec::new();
        for value in [
            receiver.0 as usize as u32,
            id,
            0,
            offset,
            PAGE_SIZE,
            FULL_PATH_AND_NAME,
            SORT_NAME_ASCENDING,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        for unit in query.encode_utf16().chain(std::iter::once(0)) {
            bytes.extend(unit.to_le_bytes());
        }
        let request = COPYDATASTRUCT {
            dwData: QUERY2W,
            cbData: bytes.len().try_into().ok()?,
            lpData: bytes.as_mut_ptr().cast(),
        };
        let remaining = deadline.checked_duration_since(Instant::now())?;
        // Everything may search synchronously during WM_COPYDATA. Share the
        // search deadline across the send, the reply and any further pages.
        let timeout = remaining.as_millis() as u32;
        if timeout == 0 || !alive() {
            return None;
        }
        PENDING.with(|slot| {
            *slot.borrow_mut() = Some(Pending {
                provider: self.0,
                id,
                offset,
                result: None,
            })
        });
        let accepted = send(
            self.0,
            WM_COPYDATA,
            WPARAM(receiver.0 as usize),
            LPARAM(&request as *const _ as isize),
            timeout,
        ) == Some(1);
        let reply = accepted
            .then(|| wait_for_reply(receiver, deadline, alive))
            .flatten();
        PENDING.with(|slot| slot.borrow_mut().take());
        reply
    }
}

fn wait_for_reply(receiver: HWND, deadline: Instant, alive: &impl Fn() -> bool) -> Option<Page> {
    while alive() {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if let Some(result) = PENDING.with(|slot| slot.borrow_mut().as_mut()?.result.take()) {
            return result;
        }
        unsafe {
            // PeekMessage dispatches incoming sent messages even when no queued message is returned.
            MsgWaitForMultipleObjectsEx(
                None,
                remaining.as_millis().clamp(1, 20) as u32,
                QS_SENDMESSAGE | QS_POSTMESSAGE,
                MWMO_INPUTAVAILABLE,
            );
            let mut message = MSG::default();
            while PeekMessageW(&mut message, receiver, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn reply(path: Option<&str>) -> Vec<u8> {
        let count = u32::from(path.is_some());
        let mut bytes = Vec::new();
        for field in [count, count, 0, FULL_PATH_AND_NAME, SORT_NAME_ASCENDING] {
            bytes.extend(field.to_le_bytes());
        }
        if let Some(path) = path {
            let wide: Vec<u16> = path.encode_utf16().collect();
            for field in [0, 28, wide.len() as u32] {
                bytes.extend(field.to_le_bytes());
            }
            for unit in wide.into_iter().chain(std::iter::once(0)) {
                bytes.extend(unit.to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn query2_reply_accepts_unicode_and_checks_offsets_and_terminator() {
        let path = r"C:\Música\faixa.mp3";
        let mut bytes = reply(Some(path));
        assert_eq!(parse_page(&bytes, 0).unwrap().paths, [path]);
        assert!(parse_page(&bytes, 1).is_none());
        assert!(parse_page(&bytes[..bytes.len() - 1], 0).is_none());
        bytes[24..28].copy_from_slice(&16u32.to_le_bytes());
        assert!(parse_page(&bytes, 0).is_none());
        assert!(parse_page(&reply(Some(r"C:\file\..\other.txt")), 0).is_none());
    }

    #[derive(Clone, Copy)]
    enum Response {
        Empty,
        SlowEmpty,
        Reject,
        NoReply,
        Invalid,
    }

    thread_local! {
        static RESPONSE: Cell<Response> = const { Cell::new(Response::Reject) };
    }

    unsafe extern "system" fn fake_provider(
        hwnd: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        if message == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        if message == WM_USER && w.0 == IS_NTFS_DRIVE_INDEXED {
            std::thread::sleep(Duration::from_millis(200));
            return LRESULT(if l.0 == 2 { 1 } else { 0 });
        }
        if message != WM_COPYDATA {
            return DefWindowProcW(hwnd, message, w, l);
        }
        let response = RESPONSE.with(Cell::get);
        match response {
            Response::Reject => return LRESULT(0),
            Response::NoReply => return LRESULT(1),
            Response::SlowEmpty => std::thread::sleep(Duration::from_millis(200)),
            _ => {}
        }
        let request = &*(l.0 as *const COPYDATASTRUCT);
        let query = std::slice::from_raw_parts(request.lpData.cast(), request.cbData as usize);
        let mut bytes = reply(None);
        if matches!(response, Response::Invalid) {
            bytes.truncate(4);
        }
        let data = COPYDATASTRUCT {
            dwData: read_u32(query, 4).unwrap() as usize,
            cbData: bytes.len() as u32,
            lpData: bytes.as_mut_ptr().cast(),
        };
        send(
            HWND(w.0 as _),
            WM_COPYDATA,
            WPARAM(hwnd.0 as _),
            LPARAM(&data as *const _ as isize),
            SEND_TIMEOUT_MS,
        );
        LRESULT(1)
    }

    #[test]
    fn bounded_receiver_distinguishes_empty_success_from_failure() {
        for (response, expected) in [
            (Response::Empty, true),
            (Response::SlowEmpty, true),
            (Response::Reject, false),
            (Response::NoReply, false),
            (Response::Invalid, false),
        ] {
            let (send_hwnd, receive_hwnd) = std::sync::mpsc::sync_channel(0);
            let provider = std::thread::spawn(move || unsafe {
                RESPONSE.with(|mode| mode.set(response));
                let instance: HINSTANCE = GetModuleHandleW(None).unwrap().into();
                let class = w!("ArquivosEverythingFake");
                assert_ne!(
                    RegisterClassW(&WNDCLASSW {
                        hInstance: instance,
                        lpszClassName: class,
                        lpfnWndProc: Some(fake_provider),
                        ..Default::default()
                    }),
                    0
                );
                let window = CreateWindowExW(
                    Default::default(),
                    class,
                    w!(""),
                    Default::default(),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    instance,
                    None,
                )
                .unwrap();
                send_hwnd.send(window.0 as usize).unwrap();
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                    DispatchMessageW(&message);
                }
                UnregisterClassW(class, instance).unwrap();
            });

            let window = HWND(receive_hwnd.recv_timeout(Duration::from_secs(5)).unwrap() as _);
            if matches!(response, Response::SlowEmpty) {
                let provider = Everything(window);
                assert_eq!(provider.drive_status(r"C:\Windows", SEND_TIMEOUT_MS), None);
                assert_eq!(provider.live_drive_status(r"C:\Windows"), Some(true));
                assert_eq!(provider.live_drive_status(r"D:\sample"), Some(false));
            }
            let start = Instant::now();
            let complete = Everything(window).search("invoice", &|| true, &mut |_| true);
            unsafe {
                PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
            }
            provider.join().unwrap();
            assert_eq!(complete, expected);
            assert!(start.elapsed() < Duration::from_secs(3));
        }
    }

    #[test]
    #[ignore = "requires running Everything with the Windows volume indexed"]
    fn live_everything_search() {
        let system = std::env::var("WINDIR").unwrap();
        let provider = Everything::running().expect("Everything IPC not available");
        assert_eq!(provider.live_drive_status(&system), Some(true));
        let query = format!("\"{}\\\" notepad.exe", system.trim_end_matches('\\'));
        let start = Instant::now();
        let mut found = None;
        assert!(provider.search(&query, &|| true, &mut |path| {
            if Path::new(path).is_file() {
                found = Some(start.elapsed());
                return false;
            }
            true
        }));
        println!(
            "Everything time to first existing file: {:?}",
            found.expect("no indexed notepad.exe")
        );
    }
}
