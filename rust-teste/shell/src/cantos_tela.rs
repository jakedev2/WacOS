//! Cantos arredondados na tela (pedido do Discord, como no MyDockFinder): muitos monitores têm cantos retos; com
//! `cantos_tela=1`, cada monitor ganha quatro janelinhas pretas sempre no topo e transparentes ao clique, cada uma com
//! um quarto de círculo antialiasado (alfa por pixel) no canto da tela. `cantos_tela_raio` (1 a 100 pt, padrão 12) é
//! o raio em pontos, escalado pelo DPI de cada monitor. Não confundir com cantos.rs (Cantos Ativos).
//! Ficam acima até das janelas em tela cheia (é o efeito pedido); somem enquanto um jogo está aberto (jogo.rs), para
//! não atrapalhar a tela cheia exclusiva. Não usam WDA_EXCLUDEFROMCAPTURE porque isso faz gravadores como o
//! NVIDIA ShadowPlay bloquearem a captura da área de trabalho como "app protegido".

use std::sync::atomic::{AtomicBool, Ordering};

use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::core::w;
use comum::*;

use crate::{apps, jogo, log, shell};

const CLASSE: comum::windows::core::PCWSTR = w!("WacOSCantosTela");
/// refazer depois que a tela assenta (monitor novo, resolução, DPI)
const T_REFAZER: usize = 0x4354;
/// reafirma o topo de tempos em tempos (outra janela sempre no topo pode ter passado na frente)
const T_TOPO: usize = 0x4355;

struct Estado {
    janelas: Vec<HWND>,
    /// a última configuração aplicada: (raio, retângulos e DPIs dos monitores)
    chave: String,
    timer_topo: usize,
}
static ESTADO: Global<Estado> = Global::new(Estado { janelas: Vec::new(), chave: String::new(), timer_topo: 0 });
static ESCONDIDOS: AtomicBool = AtomicBool::new(false);
static REFAZER: AtomicBool = AtomicBool::new(false);

/// um dos nossos cantos: fica sempre no topo, acima até das janelas "sempre por cima" dos outros programas
pub fn eh_canto(h: HWND) -> bool {
    shell::class_name(h) == "WacOSCantosTela"
}
fn ligado() -> bool {
    shell::setting("cantos_tela", "0") == "1" && !shell::foto()
}
fn raio_pt() -> f32 {
    shell::setting("cantos_tela_raio", "12").replace(',', ".").parse::<f32>().unwrap_or(12.0).clamp(1.0, 100.0)
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            // espera a tela assentar e refaz (só se algo mudou de verdade); as quatro janelas de cada monitor recebem
            // o aviso, só a primeira marca o refazer
            if !REFAZER.swap(true, Ordering::Relaxed) {
                let _ = SetTimer(None, T_REFAZER, 800, Some(refazer));
            }
            return LRESULT(0);
        }
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => {}
    }
    DefWindowProcW(h, m, wp, l)
}
unsafe extern "system" fn refazer(_: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(None, id);
    REFAZER.store(false, Ordering::Relaxed);
    sync();
}
unsafe extern "system" fn topo(_: HWND, _: u32, _: usize, _: u32) {
    let st = ESTADO.get();
    if st.janelas.is_empty() {
        return;
    }
    // jogo aberto: some; fechou: volta
    let esconder = jogo::ativo();
    if esconder != ESCONDIDOS.swap(esconder, Ordering::Relaxed) {
        for &h in &st.janelas {
            let _ = ShowWindow(h, if esconder { SW_HIDE } else { SW_SHOWNOACTIVATE });
        }
    }
    if !esconder {
        for &h in &st.janelas {
            let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
}

unsafe extern "system" fn mon_cb(hm: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> BOOL {
    let v = &mut *(lp.0 as *mut Vec<(RECT, f32)>);
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetMonitorInfoW(hm, &mut mi).as_bool() {
        let (mut dx, mut dy) = (96u32, 96u32);
        let k = if GetDpiForMonitor(hm, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx > 0 { dx as f32 / 96.0 } else { 1.0 };
        v.push((mi.rcMonitor, k));
    }
    TRUE
}
fn monitores() -> Vec<(RECT, f32)> {
    let mut v: Vec<(RECT, f32)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(mon_cb), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

fn fechar_todas() {
    let st = ESTADO.get();
    unsafe {
        for h in st.janelas.drain(..) {
            apps::ours().retain(|x| *x != h);
            let _ = DestroyWindow(h);
        }
        if st.timer_topo != 0 {
            let _ = KillTimer(None, st.timer_topo);
            st.timer_topo = 0;
        }
    }
    st.chave.clear();
}

/// um canto: `qual` 0 sup. esq., 1 sup. dir., 2 inf. esq., 3 inf. dir.; `r` em pixels
fn criar_canto(x: i32, y: i32, r: i32, qual: u8) -> Option<HWND> {
    unsafe {
        let h = CreateWindowExW(WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST, CLASSE, w!(""), WS_POPUP, x, y, r, r, None, None, shell::inst(), None).ok()?;
        // sem WDA_EXCLUDEFROMCAPTURE: isso marca as janelinhas como conteúdo protegido e bloqueia gravadores
        // (ex.: NVIDIA App / ShadowPlay) com "A protected app is preventing desktop capture"
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: r, biHeight: -r, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mem = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            let _ = DestroyWindow(h);
            return None;
        };
        let old = SelectObject(mem, dib);
        let px = std::slice::from_raw_parts_mut(bits as *mut u32, (r * r) as usize);
        let rf = r as f32;
        // o centro do círculo fica no canto de dentro do quadrado; o preto é o que sobra fora dele. Cobertura por 4x4
        // amostras em cada pixel: a borda sai lisa em qualquer raio
        const N: i32 = 4;
        for yy in 0..r {
            for xx in 0..r {
                // espelha para o canto de cima à esquerda (centro em (r, r))
                let (lx, ly) = (if qual & 1 == 1 { r - 1 - xx } else { xx }, if qual & 2 == 2 { r - 1 - yy } else { yy });
                let mut fora = 0;
                for sy in 0..N {
                    for sx in 0..N {
                        let fx = lx as f32 + (sx as f32 + 0.5) / N as f32;
                        let fy = ly as f32 + (sy as f32 + 0.5) / N as f32;
                        let (dx, dy) = (rf - fx, rf - fy);
                        if dx * dx + dy * dy > rf * rf {
                            fora += 1;
                        }
                    }
                }
                let a = (fora * 255 + (N * N) / 2) / (N * N);
                px[(yy * r + xx) as usize] = (a as u32) << 24; // preto pré-multiplicado
            }
        }
        let pos = POINT { x, y };
        let zero = POINT::default();
        let size = SIZE { cx: r, cy: r };
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        let _ = UpdateLayeredWindow(h, None, Some(&pos), Some(&size), mem, Some(&zero), COLORREF(0), Some(&bf), ULW_ALPHA);
        SelectObject(mem, old);
        let _ = DeleteObject(dib);
        let _ = DeleteDC(mem);
        if !ESCONDIDOS.load(Ordering::Relaxed) {
            let _ = SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        apps::ours().push(h);
        Some(h)
    }
}

/// liga, desliga ou refaz conforme o ajuste e os monitores (na abertura do Shell, a cada ShellAjustesMudaram e
/// depois de uma troca de tela); thread da interface
pub fn sync() {
    if !ligado() {
        if !ESTADO.get().janelas.is_empty() {
            fechar_todas();
            log!("cantos da tela: desligados");
        }
        return;
    }
    let raio = raio_pt();
    let mons = monitores();
    let chave = format!("{raio}|{}", mons.iter().map(|(m, k)| format!("{},{},{},{},{k}", m.left, m.top, m.right, m.bottom)).collect::<Vec<_>>().join(";"));
    if chave == ESTADO.get().chave && !ESTADO.get().janelas.is_empty() {
        return;
    }
    fechar_todas();
    unsafe {
        static CLASSE_OK: AtomicBool = AtomicBool::new(false);
        if !CLASSE_OK.swap(true, Ordering::Relaxed) {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: shell::inst(), lpszClassName: CLASSE, ..Default::default() });
        }
    }
    ESCONDIDOS.store(jogo::ativo(), Ordering::Relaxed);
    let mut janelas = Vec::new();
    for (m, k) in &mons {
        let (w, h) = (m.right - m.left, m.bottom - m.top);
        let r = ((raio * k).round() as i32).clamp(2, (w.min(h) / 2).max(2));
        for qual in 0..4u8 {
            let x = if qual & 1 == 1 { m.right - r } else { m.left };
            let y = if qual & 2 == 2 { m.bottom - r } else { m.top };
            if let Some(h) = criar_canto(x, y, r, qual) {
                janelas.push(h);
            }
        }
    }
    let st = ESTADO.get();
    st.janelas = janelas;
    st.chave = chave;
    st.timer_topo = unsafe { SetTimer(None, 0, 2000, Some(topo)) };
    log!("cantos da tela: raio {raio} pt em {} monitor(es)", mons.len());
}
