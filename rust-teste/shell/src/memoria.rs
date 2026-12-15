//! memoria.cpp: memória como no macOS. Três partes:
//! 1. Pressão de memória (comum::pressao, a mesma conta do Monitor de Atividade). A cada 2 s o Shell mede; quando sobe
//!    para amarelo ou vermelho compacta ajudantes ocultos do Shell. Os apps em soneca ficam sob gestão do Windows, que
//!    pode recuperar páginas de baixa prioridade quando necessário. No vermelho abre "Forçar Encerrar" no modo de
//!    memória, no máximo uma vez a cada 10 minutos; quem encerra é sempre o usuário.
//! 2. App Nap (Soneca de Apps): um programa sem janela à vista há 30 s entra no modo de eficiência do Windows
//!    (EcoQoS, timers e prioridades mais baixas). Ao voltar para a frente, todo o grupo do processo é restaurado de
//!    imediato. A memória residente fica sob gestão do Windows: não forçamos o descarte do working set dos apps.
//!    Ficam de fora o que toca ou grava som, o Shell, o Explorador, programas elevados e app_nap_excluir.
//! 3. Páginas paradas dos ajudantes do Shell: a cada 5 minutos vão para a memória comprimida.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct3D11::ID3D11Device;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::IDXGIDevice3;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Diagnostics::ToolHelp::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::UI::Accessibility::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{log, shell, ui};

const T_MEM: usize = 0x4D454D;
const NAP_AFTER: u32 = 30000; // escondido há 30 s
const HELPERS_EVERY: u32 = 300000; // ajudantes: a cada 5 min

#[derive(Default)]
struct Nap {
    exe: String,
    hidden_since: u32, // 0 = à vista
    retry_at: u32,     // a soneca falhou: só tenta de novo depois disso
    napped: bool,
    wake_pending: bool,
    before: PROCESS_POWER_THROTTLING_STATE,
    had_before: bool,
    before_mem: MEMORY_PRIORITY_INFORMATION,
    had_mem_before: bool,
    before_prio: u32,
}
#[derive(Default)]
struct S {
    procs: HashMap<u32, Nap>,
    ev: HWINEVENTHOOK,
    level: i32,
    last_force_quit: u32,
    /// a última limpeza por pressão (GetTickCount | 1; 0 = nenhuma)
    ultima_limpeza: u32,
    last_helpers: u32,
    started_at: u32,
    ticks: u32,
    nap_rx: Option<Receiver<NapUpdate>>,
    nap_stop: Option<Arc<AtomicBool>>,
    window_scan: Option<WindowSnapshot>,
    audio: HashSet<u32>,
    audio_ready: bool,
    /// issue #116: o exe de cada PID com som (TTL de 2 min)
    exe_cache: HashMap<u32, (String, u32)>,
    /// memória de vídeo e privada do Shell logo depois da última soltura (MB; 0 = ainda não medida)
    piso_gpu: f64,
    piso_priv: f64,
    /// a última soltura da memória da GPU (GetTickCount | 1; 0 = nenhuma)
    ultima_soltura: u32,
    solturas: u32,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(S::default)
}

fn exe_of(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut p = [0u16; 260];
        let mut n = p.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(p.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        let full = String::from_utf16_lossy(&p[..n as usize]);
        full.rsplit('\\').next().unwrap_or("").to_lowercase()
    }
}
fn nap_on() -> bool {
    shell::setting("app_nap", "1") != "0"
}
const SEMPRE: [&str; 14] = ["wacosshell.exe", "wacoswindow32host.exe", "explorer.exe", "dwm.exe", "searchhost.exe", "searchapp.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe", "textinputhost.exe", "applicationframehost.exe", "lockapp.exe", "taskmgr.exe", "obs64.exe", "obs32.exe"];
fn excluded(exe: &str) -> bool {
    if SEMPRE.contains(&exe) {
        return true;
    }
    let list = shell::setting("app_nap_excluir", "ableton*,audiocore*,insightful*,workpuls*,claude.exe").to_lowercase();
    list.split(',').map(str::trim).filter(|o| !o.is_empty()).any(|one| match one.strip_suffix('*') {
        Some(pre) => exe.starts_with(pre),
        None => exe == one || exe == format!("{one}.exe"),
    })
}
/// quem está tocando ou gravando som agora (sessões de áudio ativas em qualquer saída ou entrada)
// issue #116: o OpenProcess + QueryFullProcessImageName de cada PID com som se repetia a cada tique de 4 s. O nome do
// exe não muda enquanto o processo vive, então ele é guardado por PID (TTL de 2 min cobre o reuso de PID; um processo
// que morreu é apagado na próxima consulta, porque o OpenProcess falha).
const EXE_CACHE_MS: u32 = 120_000;
fn exe_of_cached_in(st: &mut S, pid: u32, now: u32) -> String {
    if let Some((e, t)) = st.exe_cache.get(&pid) {
        if now.wrapping_sub(*t) < EXE_CACHE_MS {
            return e.clone();
        }
    }
    let e = exe_of(pid);
    if !e.is_empty() {
        st.exe_cache.insert(pid, (e.clone(), now));
    } else {
        st.exe_cache.remove(&pid);
    }
    e
}
// issue #116: a enumeração de áudio vive na thread de trabalho; os objetos COM nunca cruzam para a thread da interface.
const AUDIO_DEVS_MS: u32 = 60_000;
struct AudioProbe {
    mm: Option<IMMDeviceEnumerator>,
    /// issue #116: os gerentes ficam na thread COM que os criou e a lista é refeita a cada 60 s.
    managers: HashMap<String, IAudioSessionManager2>,
    devices_at: u32,
}
impl Default for AudioProbe {
    fn default() -> Self {
        Self { mm: None, managers: HashMap::new(), devices_at: 0 }
    }
}
impl AudioProbe {
    fn refresh_devices(&mut self, now: u32) {
        self.managers.clear();
        if self.mm.is_none() {
            self.mm = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
        }
        let Some(mm) = &self.mm else { return };
        unsafe {
            for flow in [eRender, eCapture] {
                let Ok(col) = mm.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { continue };
                for d in 0..col.GetCount().unwrap_or(0) {
                    let Ok(dev) = col.Item(d) else { continue };
                    let Ok(idp) = dev.GetId() else { continue };
                    let id = from_w(idp.as_wide());
                    CoTaskMemFree(Some(idp.0 as *const _));
                    if let Ok(man) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) {
                        self.managers.insert(id, man);
                    }
                }
            }
        }
        self.devices_at = now.max(1);
    }
    fn pids(&mut self, now: u32) -> HashSet<u32> {
        if self.mm.is_none() || self.devices_at == 0 || now.wrapping_sub(self.devices_at) > AUDIO_DEVS_MS {
            self.refresh_devices(now);
        }
        let mut r = HashSet::new();
        unsafe {
            for man in self.managers.values() {
                let Ok(en) = man.GetSessionEnumerator() else { continue };
                for i in 0..en.GetCount().unwrap_or(0) {
                    let Ok(c) = en.GetSession(i) else { continue };
                    if c.GetState().ok() == Some(AudioSessionStateActive) {
                        if let Ok(c2) = c.cast::<IAudioSessionControl2>() {
                            let pid = c2.GetProcessId().unwrap_or(0);
                            if pid != 0 {
                                r.insert(pid);
                            }
                        }
                    }
                }
            }
        }
        r
    }
}
fn set_throttle(pid: u32, on: bool, n: &mut Nap) -> bool {
    unsafe {
        let h = match OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA, false, pid) {
            Ok(h) => h,
            Err(_) => return !on && GetLastError() == ERROR_INVALID_PARAMETER,
        };
        let sz = std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
        let msz = std::mem::size_of::<MEMORY_PRIORITY_INFORMATION>() as u32;
        let mut s_ = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
        if on {
            let mut cur = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
            n.had_before = GetProcessInformation(h, ProcessPowerThrottling, &mut cur as *mut _ as *mut _, sz).is_ok();
            n.before = cur;
            if n.had_before && cur.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0 {
                let _ = CloseHandle(h);
                return false; // já se cuida sozinho
            }
            s_.ControlMask = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
            s_.StateMask = s_.ControlMask;
        } else if n.had_before {
            // 0/0 = o Windows decide
            s_.ControlMask = n.before.ControlMask;
            s_.StateMask = n.before.StateMask;
        }
        let ok = SetProcessInformation(h, ProcessPowerThrottling, &s_ as *const _ as *const _, sz).is_ok();
        let mut ok_all = ok;
        if on && ok {
            let mut mcur = MEMORY_PRIORITY_INFORMATION::default();
            n.had_mem_before = GetProcessInformation(h, ProcessMemoryPriority, &mut mcur as *mut _ as *mut _, msz).is_ok();
            n.before_mem = mcur;
            if !n.had_mem_before || mcur.MemoryPriority.0 > MEMORY_PRIORITY_MEDIUM.0 {
                let med = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_MEDIUM };
                let _ = SetProcessInformation(h, ProcessMemoryPriority, &med as *const _ as *const _, msz);
            }
            let pcur = GetPriorityClass(h);
            n.before_prio = pcur;
            if pcur == NORMAL_PRIORITY_CLASS.0 {
                let _ = SetPriorityClass(h, BELOW_NORMAL_PRIORITY_CLASS);
            }
        } else if !on {
            if n.had_mem_before {
                let restore_mem = if n.before_mem.MemoryPriority.0 != 0 {
                    n.before_mem
                } else {
                    MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_NORMAL }
                };
                if SetProcessInformation(h, ProcessMemoryPriority, &restore_mem as *const _ as *const _, msz).is_err() {
                    ok_all = false;
                }
            } else {
                let norm = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_NORMAL };
                let _ = SetProcessInformation(h, ProcessMemoryPriority, &norm as *const _ as *const _, msz);
            }
            if n.before_prio == NORMAL_PRIORITY_CLASS.0 && GetPriorityClass(h) == BELOW_NORMAL_PRIORITY_CLASS.0 {
                if SetPriorityClass(h, NORMAL_PRIORITY_CLASS).is_err() {
                    ok_all = false;
                }
            }
        }
        let exited = if !on && !ok_all {
            let mut code = 0u32;
            GetExitCodeProcess(h, &mut code).is_ok() && code != 259 // STILL_ACTIVE
        } else {
            false
        };
        let _ = CloseHandle(h);
        ok_all || exited
    }
}
fn restore_nap(pid: u32, n: &mut Nap, why: &str) -> bool {
    if set_throttle(pid, false, n) {
        n.napped = false;
        n.wake_pending = false;
        log!("memoria: {} acordou ({why})", n.exe);
        true
    } else {
        if !n.wake_pending {
            log!("memoria: não conseguiu restaurar {} ({why}); vai tentar de novo", n.exe);
        }
        n.wake_pending = true;
        false
    }
}
fn retry_pending_restores(st: &mut S, why: &str) {
    for (pid, n) in st.procs.iter_mut() {
        if n.napped && n.wake_pending {
            let _ = restore_nap(*pid, n, why);
        }
    }
}
fn wake_nap(pid: u32, n: &mut Nap, why: &str) {
    n.hidden_since = 0;
    if !n.napped {
        return;
    }
    restore_nap(pid, n, why);
}
fn wake(pid: u32, why: &str) {
    let st = s();
    let exe = st.procs.get(&pid).map(|n| n.exe.clone()).unwrap_or_default();
    if exe.is_empty() {
        if let Some(n) = st.procs.get_mut(&pid) {
            wake_nap(pid, n, why);
        }
        return;
    }
    let siblings: Vec<u32> = st.procs.iter().filter(|(_, n)| n.exe == exe).map(|(p, _)| *p).collect();
    for p in siblings {
        if let Some(n) = st.procs.get_mut(&p) {
            wake_nap(p, n, why);
        }
    }
}
fn trim(pid: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let _ = SetProcessWorkingSetSize(h, usize::MAX, usize::MAX);
            let _ = CloseHandle(h);
        }
    }
}
fn trim_gpu(d: Option<ID3D11Device>) {
    if let Some(dx) = d.and_then(|d| d.cast::<IDXGIDevice3>().ok()) {
        unsafe { dx.Trim() };
    }
}
/// memória privada do próprio Shell (MB)
fn privada_mb() -> f64 {
    use comum::windows::Win32::System::ProcessStatus::*;
    let mut pm = PROCESS_MEMORY_COUNTERS_EX::default();
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut pm as *mut _ as *mut PROCESS_MEMORY_COUNTERS, std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32) }.is_ok();
    if ok {
        pm.PrivateUsage as f64 / 1048576.0
    } else {
        0.0
    }
}
/// Vazamento de memória (Discord, 04/12/2026; ver ui::soltar_gpu): o que os painéis soltam fica com o driver e com o
/// D2D até um Trim. Com o Shell parado há 2,5 s e a memória acima do piso (+24 MB de vídeo ou +48 MB privada), solta;
/// sem parar de desenhar (a Ilha tocando música anima o tempo todo), solta mesmo assim se subiu 128 MB, no máximo a cada
/// 30 s. Entre duas solturas, pelo menos 6 s. gpu_soltar=0 no ajustes.txt desliga (para comparar).
fn soltar_tick(now: u32) {
    let st = s();
    if shell::setting("gpu_soltar", "1") == "0" {
        return;
    }
    let (Some(gpu), privada) = (ui::gpu_uso_mb(), privada_mb()) else { return };
    if st.piso_priv == 0.0 {
        st.piso_gpu = gpu;
        st.piso_priv = privada;
        return;
    }
    // o piso desce junto quando a memória cai sozinha (painel fechado e solto pelo próprio Windows)
    st.piso_gpu = st.piso_gpu.min(gpu);
    st.piso_priv = st.piso_priv.min(privada);
    let subiu = (gpu - st.piso_gpu).max((privada - st.piso_priv) / 2.0);
    let desde = if st.ultima_soltura == 0 { u32::MAX } else { now.wrapping_sub(st.ultima_soltura) };
    if desde < 6000 || subiu < 24.0 {
        return;
    }
    let parado = ui::ms_desde_o_ultimo_desenho() >= 2500;
    if !parado && !(subiu >= 128.0 && desde >= 30000) {
        return;
    }
    ui::soltar_gpu();
    let (gpu2, priv2) = (ui::gpu_uso_mb().unwrap_or(gpu), privada_mb());
    st.ultima_soltura = now | 1;
    st.solturas += 1;
    // o piso novo é o que ficou (o que o Shell precisa de verdade para o que está aberto)
    st.piso_gpu = gpu2;
    st.piso_priv = priv2;
    if gpu - gpu2 >= 16.0 || privada - priv2 >= 32.0 || st.solturas <= 3 {
        log!("memoria: GPU solta{} — vídeo {:.0} -> {:.0} MB, privada {:.0} -> {:.0} MB", if parado { "" } else { " (animando)" }, gpu, gpu2, privada, priv2);
    }
}
fn covered(cov: HRGN, r: &RECT) -> bool {
    unsafe {
        let me = CreateRectRgnIndirect(r);
        let k = CombineRgn(me, me, cov, RGN_DIFF);
        let _ = DeleteObject(me);
        k == NULLREGION
    }
}
/// janelas por processo, de cima para baixo: quem tem alguma janela à vista
struct Scan {
    any: HashSet<u32>,
    visible: HashSet<u32>,
    covered: HRGN,
    desk: RECT,
    me: u32,
}
unsafe extern "system" fn scan_win(h: HWND, l: LPARAM) -> BOOL {
    let s_ = &mut *(l.0 as *mut Scan);
    if !IsWindowVisible(h).as_bool() {
        return TRUE;
    }
    let mut cloaked = 0u32;
    let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
    let st = WINDOW_STYLE(GetWindowLongW(h, GWL_STYLE) as u32);
    let ex = WINDOW_EX_STYLE(GetWindowLongW(h, GWL_EXSTYLE) as u32);
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid == s_.me {
        return TRUE; // a barra, o Dock e os painéis do Shell não cobrem nada
    }
    let app = (st.contains(WS_CAPTION) || ex.contains(WS_EX_APPWINDOW)) && !ex.contains(WS_EX_TOOLWINDOW);
    let iconic = IsIconic(h).as_bool();
    let mut r = RECT::default();
    if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
        let _ = GetWindowRect(h, &mut r);
    }
    let mut on = RECT::default();
    let on_screen = IntersectRect(&mut on, &r, &s_.desk).as_bool();
    if app {
        s_.any.insert(pid);
        if cloaked == 0 && !iconic && on_screen && !covered(s_.covered, &on) {
            s_.visible.insert(pid);
        }
    }
    // cobre o que está atrás: janelas normais e opacas (as de clique atravessado e as transparentes não)
    if cloaked == 0 && !iconic && on_screen && !(ex.contains(WS_EX_LAYERED) && ex.contains(WS_EX_TRANSPARENT)) && r.right - r.left > 80 && r.bottom - r.top > 80 {
        let add = CreateRectRgnIndirect(&on);
        CombineRgn(s_.covered, s_.covered, add, RGN_OR);
        let _ = DeleteObject(add);
    }
    TRUE
}
#[derive(Default)]
struct WindowSnapshot {
    any: HashSet<u32>,
    visible: HashSet<u32>,
    foreground: u32,
    /// Todos os PIDs pertencentes aos executáveis com janela (inclui subprocessos sem janela, ex. Chrome/Electron)
    proc_exes: HashMap<u32, String>,
}
enum NapUpdate {
    Windows(WindowSnapshot),
    Audio(HashSet<u32>),
}
fn collect_proc_exes(app_pids: &HashSet<u32>) -> HashMap<u32, String> {
    let mut all: Vec<(u32, String)> = Vec::new();
    let mut app_exes: HashSet<String> = HashSet::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return HashMap::new() };
        let mut pe = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut pe).is_ok();
        while ok {
            let n = pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len());
            let exe = String::from_utf16_lossy(&pe.szExeFile[..n]).to_lowercase();
            if !exe.is_empty() && !excluded(&exe) {
                if app_pids.contains(&pe.th32ProcessID) {
                    app_exes.insert(exe.clone());
                }
                all.push((pe.th32ProcessID, exe));
            }
            ok = Process32NextW(snap, &mut pe).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    all.into_iter().filter(|(_, exe)| app_exes.contains(exe)).collect()
}
fn scan_windows() -> WindowSnapshot {
    let mut sc = unsafe {
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        Scan { any: HashSet::new(), visible: HashSet::new(), covered: CreateRectRgn(0, 0, 0, 0), desk: RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) }, me: GetCurrentProcessId() }
    };
    unsafe {
        let _ = EnumWindows(Some(scan_win), LPARAM(&mut sc as *mut _ as isize));
        let _ = DeleteObject(sc.covered);
    }
    let mut foreground = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut foreground)) };
    let proc_exes = collect_proc_exes(&sc.any);
    WindowSnapshot { any: sc.any, visible: sc.visible, foreground, proc_exes }
}
/// 4 s entre as leituras, num sono só (antes eram 40 de 100 ms: ~20 despertares por segundo com o Shell parado). O
/// `stop` só vem no fim do Shell, que não espera estas threads.
fn wait_worker(stop: &AtomicBool) -> bool {
    std::thread::sleep(Duration::from_secs(4));
    stop.load(Ordering::Relaxed)
}
fn start_nap_workers(st: &mut S) {
    if st.nap_rx.is_some() {
        return;
    }
    let (tx, rx) = mpsc::sync_channel(8);
    let stop = Arc::new(AtomicBool::new(false));
    st.nap_rx = Some(rx);
    st.nap_stop = Some(stop.clone());

    let scan_stop = stop.clone();
    let scan_tx = tx.clone();
    std::thread::spawn(move || {
        while !scan_stop.load(Ordering::Relaxed) {
            if nap_on() {
                let _ = scan_tx.try_send(NapUpdate::Windows(scan_windows())); // app_nap=0: nada a varrer
            }
            if wait_worker(&scan_stop) {
                break;
            }
        }
    });

    let audio_stop = stop;
    std::thread::spawn(move || {
        if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
            log!("memoria: não conseguiu inicializar COM para consultar áudio");
            return;
        }
        let mut probe = AudioProbe::default();
        while !audio_stop.load(Ordering::Relaxed) {
            if nap_on() {
                let _ = tx.try_send(NapUpdate::Audio(probe.pids(unsafe { GetTickCount() })));
            }
            if wait_worker(&audio_stop) {
                break;
            }
        }
        drop(probe);
        unsafe { CoUninitialize() };
    });
}
fn nap_tick(now: u32) {
    let st = s();
    let updates: Vec<_> = st.nap_rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
    for update in updates {
        match update {
            NapUpdate::Windows(scan) => st.window_scan = Some(scan),
            NapUpdate::Audio(audio) => {
                st.audio = audio;
                st.audio_ready = true;
            }
        }
    }
    if !nap_on() {
        st.procs.retain(|pid, n| {
            if n.napped && !restore_nap(*pid, n, "soneca desativada") {
                return true;
            }
            false
        });
        return;
    }
    let Some(scan) = st.window_scan.as_ref() else { return };
    let (any, visible, fg_pid, proc_exes) = (scan.any.clone(), scan.visible.clone(), scan.foreground, scan.proc_exes.clone());
    let (audio, audio_ready) = (st.audio.clone(), st.audio_ready);
    // processos que sumiram (ou ficaram sem janela: Discord e Spotify fechados para a bandeja continuam rodando); em
    // soneca, acordam antes de sair da lista (sem isso o modo de eficiência ficava ligado para sempre)
    st.procs.retain(|pid, n| {
        if any.contains(pid) || proc_exes.contains_key(pid) {
            return true;
        }
        if n.napped && !restore_nap(*pid, n, "sem janela") {
            return true;
        }
        false
    });
    // por programa, não por processo: o Chrome toca o som num processo à parte; se qualquer processo do mesmo exe toca
    // som ou está à vista, o programa inteiro fica acordado (e se dormir, todos os subprocessos dormem juntos)
    let sound_exe: HashSet<String> = audio.iter().map(|&a| exe_of_cached_in(st, a, now)).filter(|e| !e.is_empty()).collect();
    let mut shown_exe = HashSet::new();
    for &pid in &any {
        let n = st.procs.entry(pid).or_insert_with(|| Nap { exe: proc_exes.get(&pid).cloned().unwrap_or_else(|| exe_of(pid)), ..Default::default() });
        if visible.contains(&pid) || pid == fg_pid {
            shown_exe.insert(n.exe.clone());
        }
    }
    for (pid, exe) in &proc_exes {
        st.procs.entry(*pid).or_insert_with(|| Nap { exe: exe.clone(), ..Default::default() });
    }
    let pids: Vec<u32> = st.procs.keys().copied().collect();
    for pid in pids {
        let n = st.procs.get_mut(&pid).unwrap();
        if n.napped && n.wake_pending {
            if !restore_nap(pid, n, "reintento") {
                continue;
            }
            n.hidden_since = 0;
            continue;
        }
        let sound = audio.contains(&pid) || sound_exe.contains(&n.exe);
        let awake = !audio_ready || visible.contains(&pid) || pid == fg_pid || shown_exe.contains(&n.exe) || sound || n.exe.is_empty() || excluded(&n.exe);
        if awake {
            if n.napped {
                wake_nap(pid, n, if sound { "som" } else { "à vista" });
            }
            n.hidden_since = 0;
            continue;
        }
        if n.hidden_since == 0 {
            n.hidden_since = now.max(1);
        }
        if !n.napped && now.wrapping_sub(n.hidden_since) >= NAP_AFTER && (n.retry_at == 0 || now.wrapping_sub(n.retry_at) as i32 >= 0) {
            if set_throttle(pid, true, n) {
                n.napped = true;
                log!("memoria: soneca para {} ({pid})", n.exe);
            } else {
                n.retry_at = now.wrapping_add(600000); // não deu (elevado ou já em eficiência): tenta de novo em 10 min
            }
        }
    }
}
fn trim_helpers() {
    unsafe {
        let mut pid = 0u32;
        if let Ok(w_) = FindWindowW(w!("SequoiaCapturaMsg"), None) {
            GetWindowThreadProcessId(w_, Some(&mut pid));
            trim(pid);
        }
        if let Ok(w_) = FindWindowW(w!("ArquivosJanela"), w!("\u{200B}ArquivosReserva")) {
            GetWindowThreadProcessId(w_, Some(&mut pid));
            trim(pid);
        }
    }
}
// O Dock e a barra não travam quando outro app come a RAM (porte do C++, 29/11/2026): memória mínima garantida
// (memoria_reservada=<MB>; padrão 200, 150 até 8 GB, 100 até 4 GB, 0 desliga), prioridade do processador um pouco
// acima do normal fora do modo jogo, prioridade de GPU +2 nos dispositivos da interface e do vidro real, e esses
// dispositivos não são mais descartados na limpeza (o próximo desenho refazia tudo no driver com a RAM no fim).
fn reserva_mb() -> i32 {
    let v = shell::setting("memoria_reservada", "");
    if !v.is_empty() {
        return v.trim().parse::<i32>().unwrap_or(200).clamp(0, 1024);
    }
    let mut ms = comum::windows::Win32::System::SystemInformation::MEMORYSTATUSEX { dwLength: std::mem::size_of::<comum::windows::Win32::System::SystemInformation::MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { comum::windows::Win32::System::SystemInformation::GlobalMemoryStatusEx(&mut ms) };
    let gb = ms.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0);
    if gb <= 4.5 {
        100
    } else if gb <= 8.5 {
        150
    } else {
        200
    }
}
fn protege_shell() {
    use comum::windows::Win32::System::Memory::*;
    let mb = reserva_mb();
    unsafe {
        let me = GetCurrentProcess();
        if mb > 0 {
            let (mn, mx) = (mb as usize * 1024 * 1024, (mb * 4).max(2048) as usize * 1024 * 1024);
            match SetProcessWorkingSetSizeEx(me, mn, mx, QUOTA_LIMITS_HARDWS_MIN_ENABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE) {
                Ok(()) => log!("memoria: {mb} MB do Shell garantidos na RAM (o Windows não leva para o disco)"),
                Err(e) => log!("memoria: não deu para garantir {mb} MB na RAM ({e})"),
            }
        } else {
            let _ = SetProcessWorkingSetSizeEx(me, usize::MAX, usize::MAX, QUOTA_LIMITS_HARDWS_MIN_DISABLE | QUOTA_LIMITS_HARDWS_MAX_DISABLE);
        }
        let mp = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_NORMAL };
        let _ = SetProcessInformation(me, ProcessMemoryPriority, &mp as *const _ as *const _, std::mem::size_of::<MEMORY_PRIORITY_INFORMATION>() as u32);
        if !crate::jogo::ativo() {
            let _ = SetPriorityClass(me, ABOVE_NORMAL_PRIORITY_CLASS);
            // issue #463: na bateria o Windows 11 passa o Shell para o EcoQoS (núcleos lentos) e ignora o timer de 1 ms;
            // a lupa do Dock e as rolagens ficavam lentas e engasgadas só fora da tomada. O Shell desenha a interface:
            // fica fora do estrangulamento (o modo jogo ainda liga o EcoQoS de propósito, jogo::eco)
            let t = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
                StateMask: 0,
            };
            let _ = SetProcessInformation(me, ProcessPowerThrottling, &t as *const _ as *const _, std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32);
        }
    }
}
/// +2 (de -7 a 7): na fila da placa, o Dock passa na frente dos apps
fn prioridade_gpu(d: &ID3D11Device) {
    if let Ok(dx) = d.cast::<comum::windows::Win32::Graphics::Dxgi::IDXGIDevice>() {
        let _ = unsafe { dx.SetGPUThreadPriority(2) };
    }
}
fn purge(why: &str) {
    // a placa da interface (Dock, barra) e a do vidro real ficam: descartá-las fazia o próximo desenho esperar o driver
    // porte do fe4fdb7: o conjunto de trabalho do PRÓPRIO Shell não é mais esvaziado. Com a memória oscilando (Ableton
    // com 15 GB), cada subida de pressão mandava as páginas do Shell para o disco e a interface parava ~2 s no BitBlt do
    // papel de parede da mesa (27/11/2026). Apps em soneca usam prioridade de memória baixa; o Windows recupera páginas
    // sob pressão sem esvaziar à força o working set inteiro e provocar uma retomada fria.
    trim_helpers(); // ajudantes do Shell escondidos
    log!("memoria: liberada ({why}; ajudantes ocultos do Shell compactados)");
}
fn helpers_tick(now: u32) {
    let st = s();
    if now.wrapping_sub(st.started_at) < 90000 || now.wrapping_sub(st.last_helpers) < HELPERS_EVERY {
        return;
    }
    st.last_helpers = now;
    trim_helpers();
}
fn nome_nivel(n: i32) -> &'static str {
    match n {
        2 => "crítica",
        1 => "alta",
        _ => "normal",
    }
}
unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
    let st = s();
    let now = GetTickCount();
    {
        // a prioridade de GPU depois que os dispositivos existem (o do vidro real nasce depois)
        static FEITOS: Global<[usize; 2]> = Global::new([0, 0]);
        let ds = [ui::d3d(), crate::backdrop::rg::d3d()];
        for (i, d) in ds.iter().enumerate() {
            if let Some(d) = d {
                let k = d.as_raw() as usize;
                if FEITOS.get()[i] != k {
                    prioridade_gpu(d);
                    FEITOS.get()[i] = k;
                }
            }
        }
    }
    let p = comum::pressao::medir();
    if p.nivel != st.level {
        log!("memoria: pressão {} (disponível {:.0}%, commit {:.0}%)", nome_nivel(p.nivel), p.livre * 100.0, p.commit * 100.0);
        // no máximo uma limpeza por minuto, a não ser quando a pressão chega a crítica (fe4fdb7: 3 limpezas num minuto
        // com a pressão indo e voltando)
        if p.nivel > st.level && (p.nivel == 2 || st.ultima_limpeza == 0 || now.wrapping_sub(st.ultima_limpeza) >= 60000) {
            purge(if p.nivel == 2 { "pressão crítica" } else { "pressão alta" });
            st.ultima_limpeza = now | 1;
        }
        // a janela "sem memória de aplicativos" (Forçar Encerrar no modo de memória) só com aviso_memoria=1: o usuário
        // pediu para desligar (27/11/2026); a limpeza da memória (purge) continua
        if p.nivel == 2 && shell::setting("aviso_memoria", "0") == "1" && (st.last_force_quit == 0 || now.wrapping_sub(st.last_force_quit) > 600000) {
            st.last_force_quit = now;
            shell::open_force_quit(true);
        }
        st.level = p.nivel;
    }
    st.ticks += 1;
    if st.ticks % 2 == 0 {
        nap_tick(now); // a cada 4 s
    }
    soltar_tick(now);
    if st.ticks % 5 == 0 {
        ui::diag::relatorio();
    }
    helpers_tick(now);
}
unsafe extern "system" fn on_event(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, _: i32, _: u32, _: u32) {
    if obj != OBJID_WINDOW.0 || h.0.is_null() || (ev != EVENT_SYSTEM_FOREGROUND && ev != EVENT_SYSTEM_MINIMIZEEND) {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if pid != 0 {
        wake(pid, "veio para a frente");
    }
}
pub fn start() {
    let st = s();
    retry_pending_restores(st, "reinício");
    start_nap_workers(st);
    unsafe {
        st.started_at = GetTickCount();
        st.level = comum::pressao::medir().nivel;
        protege_shell();
        SetTimer(None, T_MEM, 2000, Some(tick));
        st.ev = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, None, Some(on_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    }
    log!("memoria: ligado (pressão {}; soneca de apps {})", nome_nivel(st.level), if nap_on() { "ligada" } else { "desligada" });
}
pub fn stop() {
    let st = s();
    if let Some(stop) = st.nap_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    st.nap_rx = None;
    unsafe {
        if !st.ev.is_invalid() {
            let _ = UnhookWinEvent(st.ev);
            st.ev = HWINEVENTHOOK::default();
        }
    }
    let mut restored = 0;
    for (pid, p) in st.procs.iter_mut() {
        if p.napped && restore_nap(*pid, p, "saída") {
            restored += 1;
        }
    }
    let pending = st.procs.values().filter(|p| p.napped).count();
    st.procs.retain(|_, p| p.napped);
    st.window_scan = None;
    st.audio.clear();
    st.audio_ready = false;
    st.exe_cache.clear();
    if restored > 0 || pending > 0 {
        log!("memoria: {restored} apps acordados ao sair; {pending} pendentes para reintento");
    }
}
pub fn level() -> i32 {
    s().level
}
pub fn napping(pid: u32) -> bool {
    s().procs.get(&pid).is_some_and(|n| n.napped)
}
