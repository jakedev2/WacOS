//! ampliar.cpp: o "Ampliar" do Mac nas janelas de outros apps, animado. A WacOSWindow.dll (dentro do app) pede ao Shell
//! ('AMPL' por WM_COPYDATA); o Shell tira uma foto da janela e a mostra numa camada por cima de tudo, andando e
//! crescendo do retângulo de agora até o novo (ease-in-out, ~0,3 s). A DLL esconde a janela de verdade (cloak) e muda o
//! tamanho dela; uns 110 ms depois pede uma segunda foto ("ShellAmpliarFoto"), que entra por cima da primeira ainda em
//! movimento; no fim a DLL mostra a janela de verdade ("ShellAmpliarPronto") e a foto some de uma vez.
//! Também o fechar como no Mac ("ShellJanelaFechar"): a foto encolhe uns 5 % e some.
//! Os três botões e o título da barra são desenhados pela DLL numa camada à parte (a foto não pega): o Shell desenha os
//! mesmos nas fotos.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectComposition::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::HiDpi::GetDpiForWindow;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{anim, dock, fotojanela, liquid, log, shell, ui};

const T_CLEAN: usize = 1;
const T_RETAKE: usize = 3;
const T_FADE: usize = 4;
const WM_AMPLIAR_SHOW: u32 = WM_APP + 197;
/// a janela reaparece em ~0,31 s (timer da DLL); a foto fica parada por cima mais um pouco e some de uma vez
const MOVE_S: f32 = 0.30;
/// maximizar/restaurar (flags 4): mais rápido, como no Mac
const ZOOM_S: f32 = 0.24;
/// as durações vezes a velocidade das animações (Ajustes > Mesa e Dock > Velocidade das animações)
fn move_s() -> f32 {
    MOVE_S * anim::velocidade()
}
fn zoom_s() -> f32 {
    ZOOM_S * anim::velocidade()
}

#[derive(Default)]
struct Layer {
    v: Option<IDCompositionVisual>,
    sc: Option<IDCompositionScaleTransform>,
    fx: Option<IDCompositionEffectGroup>,
    surf: Option<IDCompositionSurface>,
    /// flags 4: o recorte que cresce (a foto não estica)
    clip: Option<IDCompositionRectangleClip>,
}
#[derive(Default)]
struct Anim {
    h: HWND,
    from: RECT,
    to: RECT,
    /// 1: barra padrão (botões e título); 2: janela de plug-in (botões menores); 4: maximizar/restaurar; 8: barra própria;
    /// 16: o retângulo final vem na foto nova (gancho do HCBT_MINMAX)
    flags: i32,
    start: f64,
    /// a: foto de antes (parada); b: foto já no tamanho novo (a que anima)
    a: Layer,
    b: Layer,
    wa: u32,
    ha: u32,
    /// cor da barra na primeira foto (a segunda vem com a barra preta: janela escondida)
    bar: Cor,
    end: u32,
    show_at: u32,
    retake_at: u32,
    retakes: i32,
    fade_at: u32,
    /// flags 4: conferindo se a janela de verdade já está desenhada
    poll_start: u32,
    /// a foto não some antes disto (fim do movimento)
    min_hold: u32,
    sig_first: Vec<u8>,
    sig_last: Vec<u8>,
    changed: bool,
    /// as fotos já estão sumindo
    cut: bool,
    /// flags 4: a foto de antes (para estender as bordas quando a janela cresce)
    px: Vec<u8>,
    rad: f32,
    /// flags 8: foto da janela de verdade já no layout novo, no mesmo recorte que a de antes (entra por cima dela)
    n: Layer,
    /// quando a foto do layout novo entrou
    novo_at: u32,
    /// duração do movimento (s)
    dur: f32,
}
#[derive(Default)]
struct St {
    wnd: HWND,
    target: Option<IDCompositionTarget>,
    root: Option<IDCompositionVisual>,
    show_for: HWND,
    /// only the newest WM_AMPLIAR_SHOW counts
    show_gen: u32,
    anims: Vec<Anim>,
}
static ST: Global<Option<St>> = Global::new(None);
fn s() -> &'static mut St {
    ST.get().get_or_insert_with(St::default)
}
fn tick() -> u32 {
    unsafe { GetTickCount() }
}
fn passou(t: u32) -> bool {
    tick().wrapping_sub(t) as i32 >= 0
}
fn commit() {
    if let Some(c) = ui::comp() {
        unsafe {
            let _ = c.Commit();
        }
    }
}
fn virt() -> (f32, f32) {
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN) as f32, GetSystemMetrics(SM_YVIRTUALSCREEN) as f32) }
}

/// as fotos somem só depois que a janela de verdade já está na tela ("ShellAmpliarPronto")
fn fade(an: &mut Anim) {
    if an.cut {
        return;
    }
    an.cut = true;
    const F: usize = 8;
    let op: Vec<f32> = (0..F).map(|k| {
        let x = k as f32 / (F - 1) as f32;
        1.0 - x * x * (3.0 - 2.0 * x)
    }).collect();
    // barra própria: a foto esticada se mistura com o layout novo em vez de trocar de uma vez
    let dur = if an.flags & 8 != 0 {
        0.15
    } else if an.flags & 4 != 0 {
        0.05
    } else {
        0.09
    };
    for l in [&an.a, &an.b, &an.n] {
        if let (Some(fx), Some(c)) = (&l.fx, ui::comp_curve(&op, dur)) {
            unsafe {
                let _ = fx.SetOpacity(&c);
            }
        }
    }
    an.end = tick() + 170;
}
fn free(l: &mut Layer) {
    if let (Some(root), Some(v)) = (&s().root, &l.v) {
        unsafe {
            let _ = root.RemoveVisual(v);
        }
    }
    *l = Layer::default();
}
fn win_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}
fn frame_bounds(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(h, &mut r);
        }
    }
    r
}
fn dpi_of(h: HWND) -> f32 {
    let d = unsafe { GetDpiForWindow(h) };
    if d == 0 {
        96.0
    } else {
        d as f32
    }
}

/// A foto nova sai às vezes com o app ainda pintando o tamanho novo: durante o movimento tira de novo e troca o conteúdo
fn retake() {
    let now = tick();
    let mut more = false;
    let n = s().anims.len();
    for i in 0..n {
        let an = &mut s().anims[i];
        if an.retake_at == 0 || an.cut || an.b.v.is_none() {
            continue;
        }
        if (now.wrapping_sub(an.retake_at) as i32) < 0 {
            more = true;
            continue;
        }
        let (h, to, flags) = (an.h, an.to, an.flags);
        let mut bar = an.bar;
        let mut t = Layer::default();
        let (mut w, mut hh) = (0, 0);
        if make_layer(&mut t, h, to, flags, &mut w, &mut hh, &mut bar, None) {
            let an = &mut s().anims[i];
            if let (Some(v), Some(sf)) = (&an.b.v, &t.surf) {
                unsafe {
                    let _ = v.SetContent(sf);
                }
            }
            std::mem::swap(&mut an.b.surf, &mut t.surf);
            commit();
        }
        let an = &mut s().anims[i];
        an.retakes += 1;
        if an.retakes < 2 {
            an.retake_at = now + 80;
            more = true;
        } else {
            an.retake_at = 0;
        }
    }
    if !more {
        unsafe {
            let _ = KillTimer(s().wnd, T_RETAKE);
        }
    }
}

/// a grade da assinatura da janela
const GX: usize = 64;
const GY: usize = 32;
fn cinza(bgra: &[u8]) -> u8 {
    ((bgra[0] as u32 * 114 + bgra[1] as u32 * 587 + bgra[2] as u32 * 299) / 1000) as u8
}
/// Assinatura pequena (tons de cinza numa grade) da janela de verdade, já visível
fn signature(h: HWND, vis: RECT) -> Option<Vec<u8>> {
    let wr = win_rect(h);
    let src = RECT { left: vis.left - wr.left, top: vis.top - wr.top, right: vis.right - wr.left, bottom: vis.bottom - wr.top };
    let (px, w, hh) = fotojanela::window(h, src, 0.0)?;
    if w == 0 || hh == 0 {
        return None;
    }
    let mut sig = vec![0u8; GX * GY];
    for y in 0..GY {
        for x in 0..GX {
            let i = (((y as f32 + 0.5) * hh as f32 / GY as f32) as usize * w as usize + ((x as f32 + 0.5) * w as f32 / GX as f32) as usize) * 4;
            if i + 2 < px.len() {
                sig[y * GX + x] = cinza(&px[i..]);
            }
        }
    }
    Some(sig)
}
/// por mil pontos que mudaram
fn sig_diff(a: &[u8], b: &[u8]) -> i32 {
    if a.len() != b.len() || a.is_empty() {
        return 255;
    }
    let n = a.iter().zip(b).filter(|(x, y)| (**x as i32 - **y as i32).abs() > 10).count();
    (n * 1000 / a.len()) as i32
}
/// Chrome/Electron (issue #352): ao mudar de tamanho mostram a imagem velha, sem esticar, no canto de cima à esquerda, até a
/// página terminar o layout novo (0,35 s no Discord, 0,55 s no YouTube). Compara a janela com a foto de antes nessa posição.
/// Medido nos dois: o layout velho muda até 194 por mil (botões e barra), o novo de 313 para cima
/// limite conhecido: vídeo tocando na página muda sozinho e pode passar por layout novo antes da hora; se incomodar, ignorar a área dele
fn layout_velho(an: &Anim, sig: &[u8]) -> bool {
    let (w, hh) = ((an.to.right - an.to.left) as usize, (an.to.bottom - an.to.top) as usize);
    let (wa, ha) = (an.wa as usize, an.ha as usize);
    if an.px.len() < wa * ha * 4 {
        return false;
    }
    let (mut n, mut mudou) = (0usize, 0usize);
    // as 4 linhas de cima são as abas e a barra do app, que se ajeitam antes da página
    for y in 4..GY {
        for x in 0..GX {
            let (px, py) = ((x * 2 + 1) * w / (GX * 2), (y * 2 + 1) * hh / (GY * 2));
            if px + 4 >= wa || py + 4 >= ha {
                continue;
            }
            let i = (py * wa + px) * 4;
            n += 1;
            mudou += ((cinza(&an.px[i..]) as i32 - sig[y * GX + x] as i32).abs() > 10) as usize;
        }
    }
    n > 0 && mudou * 1000 / n <= 250
}
/// The window cloaks itself and only waits 1.5 s for this step. WM_TIMER is delivered only when the queue is otherwise
/// empty, and the frame clocks (ui::frame_clock) keep it busy. A worker waits instead and posts WM_AMPLIAR_SHOW, which
/// keeps its place in the queue.
struct ShowJob {
    wnd: isize,
    gen: u32,
    due: Instant,
}
/// One job is enough: a newer generation makes the older one stale.
#[derive(Default)]
struct ShowSlot {
    job: Mutex<Option<ShowJob>>,
    cv: Condvar,
}
impl ShowSlot {
    fn put(&self, job: ShowJob) {
        *self.job.lock().unwrap() = Some(job);
        self.cv.notify_one();
    }
    fn take_due(&self) -> ShowJob {
        let mut g = self.job.lock().unwrap();
        loop {
            let wait = g.as_ref().map(|j| j.due.saturating_duration_since(Instant::now()));
            g = match wait {
                None => self.cv.wait(g).unwrap(),
                Some(Duration::ZERO) => return g.take().unwrap(),
                Some(d) => self.cv.wait_timeout(g, d).unwrap().0,
            };
        }
    }
}
fn post_show(job: &ShowJob) {
    unsafe {
        let _ = PostMessageW(HWND(job.wnd as *mut _), WM_AMPLIAR_SHOW, WPARAM(job.gen as usize), LPARAM(0));
    }
}
/// another window still waiting to reappear would lose its turn (show_for holds only one)
fn displaced(waiting: HWND, next: HWND) -> bool {
    !waiting.0.is_null() && waiting != next
}
/// shows the real window under the photo after `delay_ms`
fn schedule_show(h: HWND, delay_ms: u32) {
    static SLOT: OnceLock<Option<&'static ShowSlot>> = OnceLock::new();
    let st = s();
    if displaced(st.show_for, h) {
        unsafe {
            let _ = PostMessageW(st.show_for, reg_msg("MacJanelaMostrar"), WPARAM(0), LPARAM(0));
        }
    }
    st.show_for = h;
    st.show_gen = st.show_gen.wrapping_add(1);
    let job = ShowJob { wnd: st.wnd.0 as isize, gen: st.show_gen, due: Instant::now() + Duration::from_millis(delay_ms as u64) };
    let slot = SLOT.get_or_init(|| {
        let slot: &'static ShowSlot = Box::leak(Box::default());
        std::thread::Builder::new().name("ampliar-show".into()).spawn(move || loop { post_show(&slot.take_due()) }).ok().map(|_| slot)
    });
    match slot {
        Some(slot) => slot.put(job),
        None => post_show(&job), // no worker: early is better than hidden
    }
}

/// A janela de verdade (que reapareceu por baixo da foto) já está desenhada? O Chrome/Electron mostram primeiro a imagem
/// velha e só depois pintam o tamanho novo (layout_velho, limite de 1,2 s); nos outros apps espera parar de mudar, com
/// limite de 350 ms.
fn check_ready(an: &mut Anim, now: u32) -> bool {
    let movendo = an.min_hold != 0 && (now.wrapping_sub(an.min_hold) as i32) < 0;
    if an.flags & 8 == 0 && movendo {
        return false; // ainda se mexendo
    }
    let el = now.wrapping_sub(an.poll_start);
    if an.flags & 8 != 0 && shell::setting("ampliar_esperar_layout", "1") != "1" {
        // ampliar_esperar_layout=0: a janela de verdade aparece logo no fim da animação, mesmo com o Chrome/Electron
        // ainda mostrando a imagem velha até pintar o tamanho novo. O padrão espera o layout (18/12: o usuário viu o
        // Chrome esticado; GitHub #852 #645), com o teto de 500 ms abaixo
        return !movendo;
    }
    if an.flags & 8 != 0 {
        // flags 8 confere já durante o movimento: o layout novo que chega no meio entra no mesmo recorte (troca_layout).
        // Limite de 500 ms depois do fim do movimento (era 1,2 s): nos apps escuros (Claude, Discord) a comparação com a
        // foto de antes quase nunca via o layout novo e a foto ficava os 1,2 s inteiros na tela (Discord, 16/12)
        let fim = if an.min_hold != 0 && (an.min_hold.wrapping_sub(an.poll_start) as i32) > 0 { an.min_hold } else { an.poll_start };
        if !movendo && now.wrapping_sub(fim) >= 500 {
            log!("ampliar: a página não mudou de layout em {el} ms, a foto sai assim mesmo");
            return true;
        }
        let Some(sig) = signature(an.h, an.to) else { return !movendo && el >= 350 };
        // a janela de verdade mudou desde que apareceu e parou de mudar: o layout novo chegou
        if an.sig_first.is_empty() {
            an.sig_first = sig.clone();
            an.sig_last = sig.clone();
        } else if sig_diff(&sig, &an.sig_first) > 20 {
            an.changed = true;
        }
        let parou = an.changed && sig_diff(&sig, &an.sig_last) <= 3;
        an.sig_last = sig.clone();
        let pronta = parou || !layout_velho(an, &sig);
        if pronta {
            log!("ampliar: layout novo {el} ms depois de a janela aparecer{}", if parou { " (mudou e parou)" } else { "" });
        }
        return pronta;
    }
    if el >= 350 {
        return true;
    }
    let Some(sig) = signature(an.h, an.to) else { return el >= 100 };
    if an.sig_first.is_empty() {
        an.sig_first = sig.clone();
        an.sig_last = sig;
        return false;
    }
    if sig_diff(&sig, &an.sig_first) > 20 {
        an.changed = true;
    }
    let stable = sig_diff(&sig, &an.sig_last) <= 3;
    an.sig_last = sig;
    stable && (an.changed || el >= 45)
}

/// quanto a foto do layout novo leva para entrar por cima da de antes (s)
const NOVO_S: f32 = 0.10;
/// Barra própria (Chrome/Electron, flags 4|8), a cada 15 ms enquanto a janela de verdade já está na tela por baixo das
/// fotos. Quando o layout novo chega (no meio do movimento ou depois), a foto dela entra por cima da de antes, no mesmo
/// recorte; no fim do movimento, com ela já opaca, as fotos saem de uma vez: por baixo está a mesma imagem, então não há
/// troca visível (antes: a foto de antes esticada até o fim e depois misturada com a janela, texto dobrado; vídeo 18/12)
/// false = acabou
fn passo_leve(an: &mut Anim, now: u32) -> bool {
    let movendo = an.min_hold != 0 && (now.wrapping_sub(an.min_hold) as i32) < 0;
    if an.n.v.is_none() {
        // alguns quadros para o Chromium apresentar alguma coisa depois de reaparecer
        if now.wrapping_sub(an.poll_start) < 45 || !check_ready(an, now) {
            return true;
        }
        if troca_layout(an, now) {
            return true;
        }
        // sem a foto nova: espera o fim do movimento e mistura com a janela de verdade, como antes
        if movendo {
            return true;
        }
        free(&mut an.b);
        fade(an);
        return false;
    }
    if movendo || now.wrapping_sub(an.novo_at) < (NOVO_S * 1000.0) as u32 + 20 {
        return true;
    }
    free(&mut an.a);
    free(&mut an.b);
    free(&mut an.n);
    an.cut = true;
    an.end = tick();
    false
}
/// foto da janela de verdade (layout novo) no mesmo recorte e movimento da de antes, entrando por cima
fn troca_layout(an: &mut Anim, now: u32) -> bool {
    if an.dur <= 0.0 {
        return false; // a de antes está esticada: não há recorte para seguir
    }
    let mut l = Layer::default();
    let (mut w, mut hh) = (0, 0);
    let mut bar = an.bar;
    if !make_layer(&mut l, an.h, an.to, an.flags, &mut w, &mut hh, &mut bar, None) {
        return false;
    }
    an.n = l;
    let dur = an.dur;
    let t0 = ((anim::now() - an.start) / 1000.0) as f32;
    if !animate_clip(2, an, dur, t0) {
        free(&mut an.n);
        return false;
    }
    unsafe {
        if let (Some(root), Some(vn)) = (&s().root, &an.n.v) {
            let _ = root.AddVisual(vn, true, an.a.v.as_ref());
        }
        const F: usize = 12;
        let op: Vec<f32> = (0..F).map(|k| {
            let x = k as f32 / (F - 1) as f32;
            x * x * (3.0 - 2.0 * x)
        }).collect();
        if let (Some(fx), Some(c)) = (&an.n.fx, ui::comp_curve(&op, NOVO_S)) {
            let _ = fx.SetOpacity(&c);
        }
    }
    an.novo_at = now;
    log!("ampliar: foto do layout novo entrou {} ms depois de a janela aparecer", now.wrapping_sub(an.poll_start));
    true
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_AMPLIAR_SHOW => {
            // a foto chegou: a janela de verdade aparece embaixo dela
            if w.0 == s().show_gen as usize && !s().show_for.0.is_null() {
                let _ = PostMessageW(s().show_for, reg_msg("MacJanelaMostrar"), WPARAM(0), LPARAM(0));
                s().show_for = HWND::default();
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            match w.0 {
                T_RETAKE => retake(),
                T_FADE => {
                    let now = tick();
                    let (mut more, mut any) = (false, false);
                    for an in s().anims.iter_mut() {
                        if an.poll_start != 0 && !an.cut && an.flags & 8 != 0 && an.flags & 4 != 0 {
                            let segue = passo_leve(an, now);
                            more |= segue;
                            any = true;
                        } else if an.poll_start != 0 && !an.cut {
                            if check_ready(an, now) {
                                if an.flags & 8 != 0 {
                                    free(&mut an.b); // o fundo: daqui para a frente aparece a janela de verdade
                                }
                                fade(an);
                                any = true;
                            } else {
                                more = true;
                            }
                        } else if an.fade_at != 0 && !an.cut {
                            if (now.wrapping_sub(an.fade_at) as i32) >= 0 {
                                fade(an);
                                any = true;
                            } else {
                                more = true;
                            }
                        }
                    }
                    if any {
                        commit();
                    }
                    if !more {
                        let _ = KillTimer(h, T_FADE);
                    }
                }
                T_CLEAN => {
                    let now = tick();
                    for an in s().anims.iter_mut() {
                        // a janela não avisou (app antigo, ocupado): some assim mesmo
                        if !an.cut && an.fade_at == 0 && an.poll_start == 0 && an.show_at != 0 && (now.wrapping_sub(an.show_at) as i32) > 600 {
                            fade(an);
                        }
                    }
                    let mut i = 0;
                    while i < s().anims.len() {
                        if passou(s().anims[i].end) {
                            let mut an = s().anims.remove(i);
                            free(&mut an.a);
                            free(&mut an.b);
                            free(&mut an.n);
                        } else {
                            i += 1;
                        }
                    }
                    commit();
                    if s().anims.is_empty() {
                        let _ = KillTimer(h, T_CLEAN);
                        let _ = ShowWindow(h, SW_HIDE);
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

fn ready() -> bool {
    let Some(dev) = ui::comp() else { return false };
    if !s().wnd.0.is_null() {
        return true;
    }
    unsafe {
        let inst = shell::inst();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: w!("ShellAmpliar"), ..Default::default() };
        RegisterClassW(&wc);
        let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
        let (w, hh) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
        let Ok(wnd) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellAmpliar"), w!(""), WS_POPUP, x, y, w, hh, None, None, inst, None) else { return false };
        let (Ok(t), Ok(root)) = (dev.CreateTargetForHwnd(wnd, true), dev.CreateVisual()) else { return false };
        let _ = t.SetRoot(&root);
        let _ = dev.Commit();
        let st = s();
        st.wnd = wnd;
        st.target = Some(t);
        st.root = Some(root);
    }
    true
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}
fn at(an: &Anim, e: f32) -> RECT {
    let l = |a: i32, b: i32| (a as f32 + (b - a) as f32 * e).round() as i32;
    RECT { left: l(an.from.left, an.to.left), top: l(an.from.top, an.to.top), right: l(an.from.right, an.to.right), bottom: l(an.from.bottom, an.to.bottom) }
}
/// altura da barra de título (px) na foto do retângulo `vis`, ou 0
fn caption_px(h: HWND, vis: RECT) -> i32 {
    let mut c = POINT::default();
    unsafe {
        let _ = ClientToScreen(h, &mut c);
    }
    let sc = dpi_of(h) / 96.0;
    let cap = c.y - vis.top;
    if cap as f32 >= 16.0 * sc && cap as f32 <= 100.0 * sc {
        cap
    } else {
        0
    }
}
/// os três botões e o título, como a DLL desenha na barra (a foto não pega a camada dela)
unsafe fn draw_chrome(dc: &ID2D1DeviceContext, h: HWND, w: u32, px: &[u8], flags: i32, vis: RECT) {
    if flags & 3 == 0 {
        return;
    }
    let sc = dpi_of(h) / 96.0;
    let cap = caption_px(h, vis) as f32;
    if cap <= 0.0 {
        return;
    }
    // barra clara ou escura: o pixel do meio da barra
    let i = ((cap / 2.0) as usize * w as usize + w as usize / 2) * 4;
    let dark = i + 2 < px.len() && (px[i + 2] as u32 * 299 + px[i + 1] as u32 * 587 + px[i] as u32 * 114) / 1000 < 128;
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    let Ok(b) = rt.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
    let tool = flags & 2 != 0;
    let (x0, pitch, r) = (if tool { 14.0 } else { 19.0 } * sc, if tool { 20.0 } else { 23.0 } * sc, if tool { 6.0 } else { 7.0 } * sc);
    let on = semaforo::pick([col(1.0, 0.373, 0.341, 1.0), col(0.996, 0.737, 0.18, 1.0), col(0.157, 0.784, 0.251, 1.0)], semaforo::Kind::Fill);
    for (k, c) in on.iter().enumerate() {
        let p = pt(x0 + k as f32 * pitch, cap / 2.0);
        b.SetColor(c);
        rt.FillEllipse(&ell(p, r, r), &b);
        semaforo::gloss(&rt, p, r, &b);
        b.SetColor(&col(0.0, 0.0, 0.0, 0.12));
        rt.DrawEllipse(&ell(p, r - 0.25 * sc, r - 0.25 * sc), &b, 0.5 * sc, None);
    }
    let t = shell::window_text(h);
    if !t.is_empty() {
        let tf = ui::format(if tool { 12.0 } else { 13.0 } * sc, if tool { DWRITE_FONT_WEIGHT_NORMAL } else { DWRITE_FONT_WEIGHT_SEMI_BOLD }, false, DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        b.SetColor(&if tool {
            col(1.0, 1.0, 1.0, 0.62)
        } else if dark {
            col(1.0, 1.0, 1.0, 0.86)
        } else {
            col(0.0, 0.0, 0.0, 0.85)
        });
        let m = if tool { 70.0 } else { 80.0 } * sc;
        let tw: Vec<u16> = t.encode_utf16().collect();
        rt.DrawText(&tw, &tf, &rf(m, 0.0, w as f32 - m, cap), &b, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
}
/// a janela maximizada também tem canto (cantos do Mac pelo DWM com "Arredondar também as janelas maximizadas"):
/// a foto da animação usa o mesmo canto, senão ela aparece reta e a janela de verdade troca para redonda no fim
pub(crate) fn canto_na_maximizada() -> bool {
    shell::setting("cantos_dwm", "0") == "1" && shell::setting("cantos_maximizada", "1") != "0" && comum::cantos_dwm::instalado()
}
/// o raio que o DWM dá às janelas (o mesmo de comum::cantos_dwm::raio_do_tema), em pixels
pub(crate) fn raio_janela(h: HWND) -> f32 {
    (if liquid::on() { 16.0 } else { 12.0 }) * dpi_of(h) / 96.0
}
/// Foto da janela no retângulo `vis` (tela), com os botões e o título, numa camada nova (ainda sem movimento).
/// bar: cor da barra a usar (a segunda foto, da janela escondida, vem com a barra preta); a == 0: lê da foto
fn make_layer(l: &mut Layer, h: HWND, vis: RECT, flags: i32, w: &mut u32, hh: &mut u32, bar: &mut Cor, keep: Option<&mut Vec<u8>>) -> bool {
    let Some(dev) = ui::comp() else { return false };
    let wr = win_rect(h);
    let src = RECT { left: vis.left - wr.left, top: vis.top - wr.top, right: vis.right - wr.left, bottom: vis.bottom - wr.top };
    let dpi = dpi_of(h);
    let zoomed = unsafe { IsZoomed(h).as_bool() } && !canto_na_maximizada();
    let Some((mut px, fw, fh)) = fotojanela::window(h, src, if zoomed { 0.0 } else { 12.0 * dpi / 96.0 }) else { return false };
    if fw == 0 || fh == 0 {
        return false;
    }
    (*w, *hh) = (fw, fh);
    {
        // foto vazia (janela desenhada pela placa de vídeo, escondida: o Windows não entrega o conteúdo)
        let (mut lit, mut n) = (0usize, 0usize);
        let mut i = 0;
        while i + 3 < px.len() {
            if px[i] > 8 || px[i + 1] > 8 || px[i + 2] > 8 {
                lit += 1;
            }
            n += 1;
            i += 4 * 97;
        }
        if n > 0 && lit * 10 < n {
            log!("ampliar: foto vazia ({lit} de {n} pontos com cor)");
            return false;
        }
    }
    {
        // Electron/Chromium entregam a foto com partes transparentes: opaca, menos nos cantos arredondados
        let rad = if zoomed { 0 } else { (13.0 * dpi / 96.0) as u32 };
        for y in 0..fh {
            let edge_y = y < rad || y + rad >= fh;
            for x in 0..fw {
                if edge_y && (x < rad || x + rad >= fw) {
                    continue;
                }
                px[((y * fw + x) * 4 + 3) as usize] = 255;
            }
        }
    }
    let cap = if flags & 3 != 0 { caption_px(h, vis) } else { 0 };
    if cap > 0 && bar.a == 0.0 {
        // cor da barra: perto do topo, no meio (acima do texto do título)
        let i = ((2.min(cap - 1) as u32 * fw + fw / 2) * 4) as usize;
        if i + 2 < px.len() {
            *bar = col(px[i + 2] as f32 / 255.0, px[i + 1] as f32 / 255.0, px[i] as f32 / 255.0, 1.0);
        }
    } else if cap > 0 && bar.a > 0.0 {
        // pinta a barra da foto com a cor certa (os botões e o título vão por cima)
        let (r, g, b) = ((bar.r * 255.0) as u8, (bar.g * 255.0) as u8, (bar.b * 255.0) as u8);
        for y in 0..(cap as u32).min(fh) {
            for x in 0..fw {
                let i = ((y * fw + x) * 4) as usize;
                if px[i + 3] == 0 {
                    continue; // fora do canto arredondado
                }
                let a = px[i + 3] as f32 / 255.0;
                px[i] = (b as f32 * a) as u8;
                px[i + 1] = (g as f32 * a) as u8;
                px[i + 2] = (r as f32 * a) as u8;
            }
        }
    }
    if let Some(k) = keep {
        *k = px.clone();
    }
    let (ww, hh2) = (fw, fh);
    let surf = ui::comp_surface(ww as i32, hh2 as i32, &|dc: &ID2D1DeviceContext| unsafe {
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        if let Some(bm) = ui::bitmap(&rt, ww, hh2, &px) {
            rt.DrawBitmap(&bm, Some(&rf(0.0, 0.0, ww as f32, hh2 as f32)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
        draw_chrome(dc, h, ww, &px, flags, vis);
    });
    unsafe {
        let (Some(surf), Ok(v), Ok(sc), Ok(fx)) = (surf, dev.CreateVisual(), dev.CreateScaleTransform(), dev.CreateEffectGroup()) else { return false };
        let _ = v.SetContent(&surf);
        let _ = sc.SetCenterX2(0.0);
        let _ = sc.SetCenterY2(0.0);
        let _ = v.SetTransform(&sc);
        let _ = v.SetEffect(&fx);
        *l = Layer { v: Some(v), sc: Some(sc), fx: Some(fx), surf: Some(surf), clip: None };
    }
    true
}
/// Movimento da camada do instante t0 (s desde o começo) até o fim, e a opacidade: entra em `fade_in` s (0 = opaca)
fn animate(l: &Layer, an: &Anim, t0: f32, w: u32, hh: u32, fade_in: f32) {
    let (vx, vy) = virt();
    let rest = (move_s() - t0).max(0.02);
    // barra própria: já anda no clique (a curva de sempre começa devagar)
    let base = if an.flags & 8 != 0 { ease_out_zoom } else { ease_in_out };
    // "Animações líquidas": a mola do rust-glass (criticamente amortecida, período = a duração do movimento); a espera
    // pelo layout do Chrome/Electron (até 0,5 s) continua antes, igual
    let liq = comum::liquido::em_tudo() && !anim::reduce_motion();
    let d = move_s().max(0.05);
    let norm = anim::spring(d, d, 1.0).max(1e-3);
    let curva = |x: f32| if liq { (anim::spring(x * d, d, 1.0) / norm).min(1.0) } else { base(x) };
    const K: usize = 28;
    let (mut ox, mut oy, mut sx, mut sy) = (vec![0f32; K], vec![0f32; K], vec![0f32; K], vec![0f32; K]);
    for k in 0..K {
        let t = t0 + rest * k as f32 / (K - 1) as f32;
        let r = at(an, curva((t / move_s()).min(1.0)));
        ox[k] = r.left as f32 - vx;
        oy[k] = r.top as f32 - vy;
        sx[k] = (r.right - r.left) as f32 / w as f32;
        sy[k] = (r.bottom - r.top) as f32 / hh as f32;
    }
    let (Some(v), Some(sc), Some(fx)) = (&l.v, &l.sc, &l.fx) else { return };
    unsafe {
        if let Some(c) = ui::comp_curve(&ox, rest) {
            let _ = v.SetOffsetX(&c);
        }
        if let Some(c) = ui::comp_curve(&oy, rest) {
            let _ = v.SetOffsetY(&c);
        }
        if let Some(c) = ui::comp_curve(&sx, rest) {
            let _ = sc.SetScaleX(&c);
        }
        if let Some(c) = ui::comp_curve(&sy, rest) {
            let _ = sc.SetScaleY(&c);
        }
        if fade_in <= 0.0 {
            let _ = fx.SetOpacity2(1.0); // fica até a janela avisar que já apareceu (fade)
            return;
        }
        const F: usize = 24;
        let op: Vec<f32> = (0..F).map(|k| {
            let x = k as f32 / (F - 1) as f32;
            x * x * (3.0 - 2.0 * x)
        }).collect();
        if let Some(c) = ui::comp_curve(&op, fade_in) {
            let _ = fx.SetOpacity(&c);
        }
    }
}
/// A tela como está agora em `r`, numa camada opaca e parada. Vai por baixo da foto que cresce: a janela de verdade já pode
/// aparecer atrás dela (escondida, o Chrome/Electron não faz o layout novo) sem ninguém ver antes da hora
fn fundo_da_tela(r: RECT) -> Option<Layer> {
    let (w, hh) = (r.right - r.left, r.bottom - r.top);
    if !(4..=16384).contains(&w) || !(4..=16384).contains(&hh) {
        return None;
    }
    let dev = ui::comp()?;
    unsafe {
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -hh, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let mut bits = std::ptr::null_mut();
        let mut px = None;
        if let Ok(bm) = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            let old = SelectObject(mdc, bm);
            let ok = BitBlt(mdc, 0, 0, w, hh, sdc, r.left, r.top, SRCCOPY | CAPTUREBLT).is_ok();
            let _ = GdiFlush();
            SelectObject(mdc, old);
            if ok {
                let mut v = std::slice::from_raw_parts(bits as *const u8, w as usize * hh as usize * 4).to_vec();
                v.chunks_exact_mut(4).for_each(|p| p[3] = 255);
                px = Some(v);
            }
            let _ = DeleteObject(bm);
        }
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        let px = px?;
        let surf = ui::comp_surface(w, hh, &|dc: &ID2D1DeviceContext| {
            let rt: ID2D1RenderTarget = dc.cast().unwrap();
            if let Some(bm) = ui::bitmap(&rt, w as u32, hh as u32, &px) {
                rt.DrawBitmap(&bm, Some(&rf(0.0, 0.0, w as f32, hh as f32)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        })?;
        let v = dev.CreateVisual().ok()?;
        let (vx, vy) = virt();
        let _ = v.SetContent(&surf);
        let _ = v.SetOffsetX2(r.left as f32 - vx);
        let _ = v.SetOffsetY2(r.top as f32 - vy);
        Some(Layer { v: Some(v), surf: Some(surf), ..Default::default() })
    }
}
/// Maximizar/restaurar (flags 4): a foto não estica. Fica no tamanho real, presa no canto de cima à esquerda, e o que
/// passa dela é pintado com a cor de fundo da janela (a mais comum na borda direita e na de baixo)
fn grow(an: &mut Anim) -> bool {
    let (w, hh) = (an.wa, an.ha);
    if an.px.is_empty() || w == 0 || hh == 0 || an.px.len() < (w * hh * 4) as usize {
        return false;
    }
    let ww = w.max((an.to.right - an.to.left) as u32);
    let hh2 = hh.max((an.to.bottom - an.to.top) as u32);
    let r = an.rad.ceil() as u32 + 1;
    let cx = if w > 2 * r { w - 1 - r } else { w - 1 };
    let cy = if hh > 2 * r { hh - 1 - r } else { hh - 1 };
    let mut fill = [0u8, 0, 0, 255];
    {
        // cor mais comum (agrupada de 8 em 8) nas bordas direita e de baixo, por dentro dos cantos
        let mut count: HashMap<u32, i32> = HashMap::new();
        let mut add = |x: u32, y: u32| {
            let p = &an.px[((y * w + x) * 4) as usize..];
            *count.entry(((p[0] as u32 >> 3) << 10) | ((p[1] as u32 >> 3) << 5) | (p[2] as u32 >> 3)).or_default() += 1;
        };
        let mut y = r;
        while y + r < hh {
            add(cx, y);
            y += 2;
        }
        let mut x = r;
        while x + r < w {
            add(x, cy);
            x += 2;
        }
        if let Some((best, _)) = count.into_iter().max_by_key(|(_, n)| *n) {
            fill = [(((best >> 10) & 31) * 255 / 31) as u8, (((best >> 5) & 31) * 255 / 31) as u8, ((best & 31) * 255 / 31) as u8, 255];
        }
    }
    let mut big = vec![0u8; (ww * hh2 * 4) as usize];
    for y in 0..hh2 {
        let dst = &mut big[(y * ww * 4) as usize..((y + 1) * ww * 4) as usize];
        let mut copy = 0;
        if y <= cy {
            copy = cx + 1;
            dst[..(copy * 4) as usize].copy_from_slice(&an.px[(y * w * 4) as usize..((y * w + copy) * 4) as usize]);
        }
        for x in copy..ww {
            dst[(x * 4) as usize..(x * 4 + 4) as usize].copy_from_slice(&fill);
        }
    }
    let Some(sf) = ui::comp_surface(ww as i32, hh2 as i32, &|dc: &ID2D1DeviceContext| unsafe {
        let rt: ID2D1RenderTarget = dc.cast().unwrap();
        if let Some(bm) = ui::bitmap(&rt, ww, hh2, &big) {
            rt.DrawBitmap(&bm, Some(&rf(0.0, 0.0, ww as f32, hh2 as f32)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    }) else {
        return false;
    };
    if let Some(v) = &an.a.v {
        unsafe {
            let _ = v.SetContent(&sf);
        }
    }
    an.a.surf = Some(sf);
    // an.px fica: layout_velho compara a janela de verdade com ela (barra própria)
    true
}
/// sai rápido e assenta devagar
fn ease_out_zoom(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}
/// a curva do recorte do maximizar/restaurar: "Como no macOS" a de sempre (ease_out_zoom); "Em tudo" a mola do
/// rust-glass (criticamente amortecida, período = a duração). A duração já vem com a velocidade das animações
fn curva_zoom(t: f32, dur: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if comum::liquido::em_tudo() && !anim::reduce_motion() {
        let d = dur.max(0.05);
        return (anim::spring(t * d, d, 1.0) / anim::spring(d, d, 1.0).max(1e-3)).min(1.0);
    }
    ease_out_zoom(t)
}
/// a camada (sem esticar, presa no canto de cima à esquerda) com o recorte indo do retângulo de antes ao novo.
/// which: 0 a foto de antes, 1 a segunda, 2 a do layout novo; t0: segundos do movimento que já passaram (entra no meio)
fn animate_clip(which: u8, an: &mut Anim, dur: f32, t0: f32) -> bool {
    let Some(dev) = ui::comp() else { return false };
    let (from, to, rad) = (an.from, an.to, an.rad);
    let dur = dur.max(0.02);
    let t0 = t0.clamp(0.0, dur);
    let rest = (dur - t0).max(0.02);
    let l = match which {
        0 => &mut an.a,
        1 => &mut an.b,
        _ => &mut an.n,
    };
    if l.clip.is_none() {
        l.clip = unsafe { dev.CreateRectangleClip().ok() };
    }
    let (Some(clip), Some(v), Some(sc), Some(fx)) = (l.clip.clone(), l.v.clone(), l.sc.clone(), l.fx.clone()) else { return false };
    let (vx, vy) = virt();
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromRect(&to, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    let wk = mi.rcWork;
    let full = |r: &RECT| r.left <= wk.left && r.top <= wk.top && r.right >= wk.right && r.bottom >= wk.bottom;
    let canto = canto_na_maximizada();
    let (r0, r1) = (if full(&from) && !canto { 0.0 } else { rad }, if full(&to) && !canto { 0.0 } else { rad });
    const K: usize = 30;
    let (mut ox, mut oy, mut cw, mut ch, mut rr_) = (vec![0f32; K], vec![0f32; K], vec![0f32; K], vec![0f32; K], vec![0f32; K]);
    let tmp = Anim { from, to, ..Default::default() };
    for k in 0..K {
        let e = curva_zoom((t0 + rest * k as f32 / (K - 1) as f32) / dur, dur);
        let r = at(&tmp, e);
        ox[k] = r.left as f32 - vx;
        oy[k] = r.top as f32 - vy;
        cw[k] = (r.right - r.left) as f32;
        ch[k] = (r.bottom - r.top) as f32;
        rr_[k] = r0 + (r1 - r0) * e;
    }
    unsafe {
        if let Some(c) = ui::comp_curve(&ox, rest) {
            let _ = v.SetOffsetX(&c);
        }
        if let Some(c) = ui::comp_curve(&oy, rest) {
            let _ = v.SetOffsetY(&c);
        }
        let _ = sc.SetScaleX2(1.0);
        let _ = sc.SetScaleY2(1.0);
        let _ = clip.SetLeft2(0.0);
        let _ = clip.SetTop2(0.0);
        if let Some(c) = ui::comp_curve(&cw, rest) {
            let _ = clip.SetRight(&c);
        }
        if let Some(c) = ui::comp_curve(&ch, rest) {
            let _ = clip.SetBottom(&c);
        }
        if let Some(c) = ui::comp_curve(&rr_, rest) {
            let _ = clip.SetTopLeftRadiusX(&c);
            let _ = clip.SetTopLeftRadiusY(&c);
            let _ = clip.SetTopRightRadiusX(&c);
            let _ = clip.SetTopRightRadiusY(&c);
            let _ = clip.SetBottomLeftRadiusX(&c);
            let _ = clip.SetBottomLeftRadiusY(&c);
            let _ = clip.SetBottomRightRadiusX(&c);
            let _ = clip.SetBottomRightRadiusY(&c);
        }
        let _ = v.SetClip(&clip);
        let _ = fx.SetOpacity2(1.0);
    }
    true
}
fn under_dock() -> HWND {
    let f = dock::fundo();
    if !f.0.is_null() && unsafe { IsWindowVisible(f).as_bool() } {
        f
    } else {
        HWND_TOPMOST
    }
}

/// Foto da janela no retângulo `from` (tela) animando até `to`. true = a foto já está na tela (a DLL esconde a janela)
pub fn start(h: HWND, from: RECT, to: RECT, flags: i32, bar: u32) -> bool {
    if anim::reduce_motion() || shell::native_for(h, "native_animation_apps") {
        return false; // Reduzir Movimento: muda de tamanho na hora
    }
    if !unsafe { IsWindow(h).as_bool() } || from.right <= from.left || to.right <= to.left || !ready() {
        return false;
    }
    let t0 = anim::now();
    // "Animações líquidas": maximizar/restaurar no meio da outra parte de onde a foto anterior está agora (interrompível)
    let from = if comum::liquido::em_tudo() {
        match s().anims.iter().rev().find(|x| x.h == h && x.end > tick()) {
            Some(velha) => {
                let d = move_s().max(0.05);
                let t = (((t0 - velha.start) / 1000.0) as f32).max(0.0);
                if velha.dur > 0.0 && t < velha.dur {
                    // a anterior andava pelo recorte (animate_clip)
                    at(velha, curva_zoom(t / velha.dur, velha.dur))
                } else if velha.dur <= 0.0 && t < d {
                    let e = (anim::spring(t, d, 1.0) / anim::spring(d, d, 1.0).max(1e-3)).min(1.0);
                    at(velha, e)
                } else {
                    from
                }
            }
            None => from,
        }
    } else {
        from
    };
    // a cor da barra vem da DLL (lida da foto, às vezes vinha preta): as duas fotos são pintadas com ela
    let mut an = Anim { h, from, to, flags, start: t0, bar: col((bar & 0xFF) as f32 / 255.0, ((bar >> 8) & 0xFF) as f32 / 255.0, ((bar >> 16) & 0xFF) as f32 / 255.0, 1.0), ..Default::default() };
    let (mut w, mut hh) = (0, 0);
    let mut bar_c = an.bar;
    let mut keep = Vec::new();
    let mut layer = Layer::default();
    if !make_layer(&mut layer, h, from, flags, &mut w, &mut hh, &mut bar_c, if flags & 4 != 0 { Some(&mut keep) } else { None }) {
        log!("ampliar: sem foto da janela");
        return false;
    }
    an.a = layer;
    an.bar = bar_c;
    an.px = keep;
    an.rad = if canto_na_maximizada() { raio_janela(h) } else { 13.0 * dpi_of(h) / 96.0 };
    // parada no lugar de agora até a foto nova chegar (a janela muda de tamanho escondida)
    let (vx, vy) = virt();
    unsafe {
        if let Some(v) = &an.a.v {
            let _ = v.SetOffsetX2(from.left as f32 - vx);
            let _ = v.SetOffsetY2(from.top as f32 - vy);
            if let Some(root) = &s().root {
                let _ = root.AddVisual(v, true, None);
            }
        }
        // logo abaixo do Dock (como no Mac, janela nenhuma passa por cima dele)
        let _ = SetWindowPos(s().wnd, under_dock(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        commit();
        let _ = DwmFlush(); // a foto já está na tela quando a DLL esconder a janela
    }
    (an.wa, an.ha) = (w, hh);
    an.end = tick() + 1600; // segurança; a foto nova marca o fim de verdade
    if flags & 8 != 0 {
        // outro clique com a foto anterior ainda na tela: a nova já está por cima, a velha sai
        for velha in s().anims.iter_mut().filter(|x| x.h == h) {
            free(&mut velha.a);
            free(&mut velha.b);
            free(&mut velha.n);
        }
        s().anims.retain(|x| x.h != h);
    }
    s().anims.push(an);
    unsafe {
        SetTimer(s().wnd, T_CLEAN, 100, None);
    }
    log!("ampliar: animando {}x{} -> {}x{} (foto em {:.1} ms)", from.right - from.left, from.bottom - from.top, to.right - to.left, to.bottom - to.top, anim::now() - t0);
    true
}
/// a janela de verdade reapareceu: as fotos somem
pub fn shown(h: HWND) {
    if !s().anims.iter().any(|an| an.h == h && !an.cut && (an.b.v.is_some() || an.show_at != 0)) {
        return;
    }
    // Chrome/Electron não desenham escondidos: ao reaparecer mostram por uns quadros a imagem velha; a foto fica por cima
    for an in s().anims.iter_mut() {
        if an.h == h && (an.b.v.is_some() || an.show_at != 0) && an.fade_at == 0 && an.poll_start == 0 {
            if an.flags & 4 != 0 {
                an.poll_start = tick(); // confere a janela (check_ready)
                an.end = an.poll_start + 2500;
                continue;
            }
            an.fade_at = tick() + if an.b.clip.is_some() || an.a.clip.is_some() { 60 } else { 150 };
            an.retake_at = 0;
        }
    }
    unsafe {
        SetTimer(s().wnd, T_FADE, 15, None);
    }
}
/// Fechar como no Mac: a foto da janela (tirada agora, ela ainda na tela) encolhe uns 5 % e some (~0,18 s)
pub fn fechar(h: HWND, bar: isize) -> bool {
    if anim::reduce_motion() || shell::native_for(h, "native_animation_apps") {
        return false; // Reduzir Movimento: fecha na hora
    }
    unsafe {
        if shell::setting("animar_janelas", "1") != "1" || !IsWindow(h).as_bool() || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || !ready() {
            return false;
        }
    }
    let vis = frame_bounds(h);
    let (ww, hh_) = (vis.right - vis.left, vis.bottom - vis.top);
    if ww < 120 || hh_ < 80 {
        return false;
    }
    // "Animações líquidas": fechou no meio da abertura: a foto parte de onde a janela estava crescendo e volta ao ícone
    // (só olha agora: a miniatura sai depois que a foto deu certo; se a foto da janela escondida falhar, o fechar é o de
    // sempre e a miniatura sai sozinha quando a janela some)
    let volta = if comum::liquido::em_tudo() { crate::abrir::agora(h) } else { None };
    let t0 = anim::now();
    let mut an = Anim { h, from: vis, to: vis, start: t0, ..Default::default() };
    if bar & 0x100_0000 != 0 {
        // a nossa barra (outra janela, fora da foto): desenhada na foto com a cor dela
        an.flags = ((bar >> 25) & 3) as i32;
        let c = (bar & 0xFF_FFFF) as u32;
        an.bar = col((c & 0xFF) as f32 / 255.0, ((c >> 8) & 0xFF) as f32 / 255.0, ((c >> 16) & 0xFF) as f32 / 255.0, 1.0);
    }
    let (mut w, mut hh) = (0, 0);
    let mut bar_c = an.bar;
    let mut layer = Layer::default();
    if !make_layer(&mut layer, h, vis, an.flags, &mut w, &mut hh, &mut bar_c, None) {
        return false;
    }
    if volta.is_some() {
        let _ = crate::abrir::interromper(h); // a foto existe: a miniatura da abertura sai e a foto volta ao ícone
    }
    // o mesmo canto das molduras das janelas (corner_radius da DLL): 16 pt no Tahoe e no Golden Gate, 12 pt no Sequoia;
    // maximizada não tem canto. Se o recorte não der certo, a animação segue sem ele
    let radius = if unsafe { IsZoomed(h).as_bool() } && !canto_na_maximizada() { 0.0 } else { raio_janela(h) };
    if radius > 0.0 {
        unsafe {
            if let (Some(clip), Some(visual)) = (ui::comp().and_then(|dev| dev.CreateRectangleClip().ok()), layer.v.as_ref()) {
                if clip.SetRight2(w as f32).is_ok() && clip.SetBottom2(hh as f32).is_ok() {
                    let _ = clip.SetTopLeftRadiusX2(radius);
                    let _ = clip.SetTopLeftRadiusY2(radius);
                    let _ = clip.SetTopRightRadiusX2(radius);
                    let _ = clip.SetTopRightRadiusY2(radius);
                    let _ = clip.SetBottomLeftRadiusX2(radius);
                    let _ = clip.SetBottomLeftRadiusY2(radius);
                    let _ = clip.SetBottomRightRadiusX2(radius);
                    let _ = clip.SetBottomRightRadiusY2(radius);
                    if visual.SetClip(&clip).is_ok() {
                        layer.clip = Some(clip);
                    }
                }
            }
        }
    }
    an.a = layer;
    // Fechar com fade ease-in-out suave e encolhimento equilibrado (100% -> 93%) simétrico ao abrir
    let d = (if liquid::on() { 0.20 } else { 0.19 }) * anim::velocidade();
    const K: usize = 16;
    let (vx, vy) = virt();
    let (mut ox, mut oy, mut sx, mut sy, mut op) = (vec![0f32; K], vec![0f32; K], vec![0f32; K], vec![0f32; K], vec![0f32; K]);
    for k in 0..K {
        let t = k as f32 / (K - 1) as f32;
        let (q, o) = if comum::liquido::em_tudo() && !anim::reduce_motion() {
            // "Animações líquidas": o fechar do popup do rust-glass: a forma na mola 0,30 / 0,95 e a presença na
            // 0,24 / 1,0 (some em smoothstep(0; 0,4) dela)
            let ts = t * d;
            let fs = anim::spring(ts, 0.30, 0.95) / anim::spring(d, 0.30, 0.95).max(1e-3);
            let pr = 1.0 - anim::spring(ts, 0.24, 1.0);
            (fs.min(1.05), comum::liquido::popup_presence(pr))
        } else {
            (anim::bezier(t, 0.4, 0.0, 0.2, 1.0), 1.0 - t * t * (3.0 - 2.0 * t))
        };
        if let Some((agora, alvo)) = volta {
            // da forma de agora até o ícone de onde saiu, nas molas de fechar do rust-glass
            let l = |a: i32, b: i32| a as f32 + (b - a) as f32 * q.min(1.0);
            let r = (l(agora.left, alvo.left), l(agora.top, alvo.top), l(agora.right, alvo.right), l(agora.bottom, alvo.bottom));
            op[k] = o;
            ox[k] = r.0 - vx;
            oy[k] = r.1 - vy;
            sx[k] = (r.2 - r.0).max(1.0) / w as f32;
            sy[k] = (r.3 - r.1).max(1.0) / hh as f32;
            continue;
        }
        let sc = 1.0 - 0.07 * q;
        op[k] = o;
        ox[k] = vis.left as f32 + ww as f32 * (1.0 - sc) / 2.0 - vx;
        oy[k] = vis.top as f32 + hh_ as f32 * (1.0 - sc) / 2.0 - vy;
        sx[k] = ww as f32 * sc / w as f32;
        sy[k] = hh_ as f32 * sc / hh as f32;
    }
    unsafe {
        let (Some(v), Some(scx), Some(fx)) = (&an.a.v, &an.a.sc, &an.a.fx) else { return false };
        if let Some(c) = ui::comp_curve(&ox, d) {
            let _ = v.SetOffsetX(&c);
        }
        if let Some(c) = ui::comp_curve(&oy, d) {
            let _ = v.SetOffsetY(&c);
        }
        if let Some(c) = ui::comp_curve(&sx, d) {
            let _ = scx.SetScaleX(&c);
        }
        if let Some(c) = ui::comp_curve(&sy, d) {
            let _ = scx.SetScaleY(&c);
        }
        if let Some(c) = ui::comp_curve(&op, d) {
            let _ = fx.SetOpacity(&c);
        }
        if let Some(root) = &s().root {
            let _ = root.AddVisual(v, true, None);
        }
        let _ = SetWindowPos(s().wnd, under_dock(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        commit();
        let _ = DwmFlush(); // a foto já está na tela quando a janela sumir
    }
    an.cut = true; // já está sumindo (o fade não mexe)
    an.end = tick() + (d * 1000.0) as u32 + 60;
    s().anims.push(an);
    unsafe {
        SetTimer(s().wnd, T_CLEAN, 100, None);
    }
    log!("fechar: {ww}x{hh_} (foto em {:.1} ms)", anim::now() - t0);
    true
}
/// a janela já mudou de tamanho (escondida): foto nova entra por cima, ainda em movimento
pub fn second_photo(h: HWND) {
    let Some(i) = s().anims.iter().position(|an| an.h == h && an.b.v.is_none()) else { return };
    let (mut w, mut hh) = (0, 0);
    {
        let an = &mut s().anims[i];
        // maximizar/restaurar de verdade (nossos apps; 16: o gancho do HCBT_MINMAX da DLL, também com a nossa barra,
        // flags 1/3): o retângulo final é o de agora
        if an.flags & 4 != 0 && (an.flags & 3 == 0 || an.flags & 16 != 0) {
            let mut r = frame_bounds(h);
            unsafe {
                if IsZoomed(h).as_bool() {
                    // maximizada: só a área de trabalho aparece
                    // a área do WacOS (barra de menus e Dock), a mesma dos limites: com a do Windows a foto acabava num tamanho
                    // e logo depois limites::maximizada levava a janela para a área do WacOS, o tranco no fim do ampliar
                    // (tuneactive, deli mi ne)
                    let wk = crate::principal::work_area_for(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST));
                    if wk.right > wk.left && wk.bottom > wk.top {
                        r = RECT { left: r.left.max(wk.left), top: r.top.max(wk.top), right: r.right.min(wk.right), bottom: r.bottom.min(wk.bottom) };
                    }
                }
            }
            an.to = r;
        }
        an.start = anim::now(); // o movimento começa agora
    }
    let flags = s().anims[i].flags;
    if flags & 4 != 0 {
        // Maximizar de verdade: anima só a foto de antes; a foto só some quando a janela de verdade já está desenhada
        let an = &mut s().anims[i];
        log!("ampliar: animando a foto de antes até {}x{}", an.to.right - an.to.left, an.to.bottom - an.to.top);
        let leve = flags & 8 != 0;
        // barra própria crescendo: o fundo tapa a janela de verdade, que já aparece para a página fazer o layout novo
        let cresce = an.from.left >= an.to.left && an.from.top >= an.to.top && an.from.right <= an.to.right && an.from.bottom <= an.to.bottom;
        if leve && cresce {
            if let Some(fundo) = fundo_da_tela(an.to) {
                unsafe {
                    if let (Some(root), Some(vf), Some(va)) = (&s().root, &fundo.v, &an.a.v) {
                        let _ = root.AddVisual(vf, false, va);
                    }
                }
                an.b = fundo;
            }
        }
        let mut dur = zoom_s();
        // Nunca estica (barra própria também): a foto de antes fica no tamanho real, presa no canto de cima à esquerda, e
        // o recorte vai do retângulo de antes ao novo. Esticada, ela ficava 1,6x mais larga e da mesma altura ao maximizar
        // (achatada ao restaurar) e no fim se misturava com o layout novo (vídeo 18/12). O resto vazio do #352 agora dura
        // pouco: o layout novo do Chrome/Electron entra no mesmo recorte assim que chega (passo_leve)
        an.dur = dur;
        if !(grow(an) && animate_clip(0, an, dur, 0.0)) {
            dur = move_s();
            an.dur = 0.0; // esticada: a foto do layout novo não tem recorte para seguir
            let (wa, ha) = (an.wa, an.ha);
            animate(&an.a, an, 0.0, wa, ha, 0.0);
        }
        commit();
        if an.b.v.is_some() {
            unsafe {
                let _ = DwmFlush(); // o fundo já está na tela quando a janela aparecer
            }
        }
        let an = &mut s().anims[i];
        // restaurar (a janela nova cabe na foto o tempo todo): a janela já pode aparecer por baixo; maximizar: só no fim
        let x = RECT { left: an.from.left.max(an.to.left), top: an.from.top.max(an.to.top), right: an.from.right.min(an.to.right), bottom: an.from.bottom.min(an.to.bottom) };
        let inside = x == an.to || an.b.v.is_some();
        an.show_at = tick() + if inside { 0 } else { (dur * 1000.0) as u32 };
        an.end = an.show_at + 2500;
        an.min_hold = tick() + (dur * 1000.0) as u32;
        schedule_show(h, if inside { 0 } else { ((dur * 1000.0) as u32).saturating_sub(30) });
        return;
    }
    // Sem esticar e sem misturar as duas fotos: crescendo, a foto nova aparece pelo recorte que cresce; encolhendo, a foto
    // de antes é recortada até o tamanho novo
    let (from, to, bar_) = (s().anims[i].from, s().anims[i].to, s().anims[i].bar);
    let grow_ = (to.right - to.left) as i64 * (to.bottom - to.top) as i64 > (from.right - from.left) as i64 * (from.bottom - from.top) as i64;
    let mut clipped = false;
    if grow_ {
        let mut lb = Layer::default();
        let mut bc = bar_;
        if make_layer(&mut lb, h, to, flags, &mut w, &mut hh, &mut bc, None) {
            let an = &mut s().anims[i];
            an.b = lb;
            if animate_clip(1, an, zoom_s(), 0.0) {
                unsafe {
                    if let (Some(root), Some(vb), Some(va)) = (&s().root, &an.b.v, &an.a.v) {
                        let _ = root.AddVisual(vb, true, va);
                        let _ = root.RemoveVisual(va); // só a nova
                    }
                }
                clipped = true;
            } else {
                free(&mut an.b);
            }
        }
    } else {
        clipped = animate_clip(0, &mut s().anims[i], zoom_s(), 0.0);
    }
    if clipped {
        let an = &mut s().anims[i];
        log!("ampliar: recorte {}x{}", an.to.right - an.to.left, an.to.bottom - an.to.top);
        commit();
        an.show_at = tick() + (zoom_s() * 1000.0) as u32;
        an.end = an.show_at + 1500;
        schedule_show(h, (zoom_s() * 1000.0) as u32);
        return;
    }
    let mut lb = Layer::default();
    let mut bc = bar_;
    let ok = make_layer(&mut lb, h, to, flags, &mut w, &mut hh, &mut bc, None);
    let an = &mut s().anims[i];
    if ok {
        log!("ampliar: foto nova {}x{}", to.right - to.left, to.bottom - to.top);
        an.b = lb;
        // as duas fotos andam juntas e a nova aparece por cima (no Mac é assim)
        let (wa, ha) = (an.wa, an.ha);
        animate(&an.a, an, 0.0, wa, ha, 0.0);
        animate(&an.b, an, 0.0, w, hh, move_s() * 0.55);
        unsafe {
            if let (Some(root), Some(vb), Some(va)) = (&s().root, &an.b.v, &an.a.v) {
                let _ = root.AddVisual(vb, true, va); // por cima da foto antiga
            }
        }
    } else {
        log!("ampliar: sem a foto nova; animando a de antes");
        let (wa, ha) = (an.wa, an.ha);
        animate(&an.a, an, 0.0, wa, ha, 0.0);
    }
    commit();
    let an = &mut s().anims[i];
    an.show_at = tick() + (move_s() * 1000.0) as u32;
    an.end = an.show_at + 1500; // segurança: o fade marca o fim de verdade
    unsafe {
        if an.b.v.is_some() {
            an.retake_at = tick() + 80;
            an.retakes = 0;
            SetTimer(s().wnd, T_RETAKE, 20, None);
        }
    }
    schedule_show(h, (move_s() * 1000.0) as u32 + 10);
}

#[cfg(test)]
mod ampliar_tests {
    use super::*;

    fn show_job(gen: u32, delay_ms: u64) -> ShowJob {
        ShowJob { wnd: 0, gen, due: Instant::now() + Duration::from_millis(delay_ms) }
    }

    #[test]
    fn show_slot_holds_a_job_until_it_is_due() {
        let slot = ShowSlot::default();
        let job = show_job(1, 40);
        let due = job.due;
        slot.put(job);
        assert_eq!(slot.take_due().gen, 1);
        assert!(Instant::now() >= due);
        assert!(slot.job.lock().unwrap().is_none());
    }

    #[test]
    fn newer_show_job_wakes_the_worker_before_the_replaced_one() {
        let slot = std::sync::Arc::new(ShowSlot::default());
        slot.put(show_job(1, 60_000));
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = slot.clone();
        std::thread::spawn(move || tx.send(worker.take_due().gen));
        std::thread::sleep(Duration::from_millis(30));
        slot.put(show_job(2, 0));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(2));
    }

    #[test]
    fn only_a_different_waiting_window_is_released_early() {
        let (a, b) = (HWND(1 as *mut _), HWND(2 as *mut _));
        assert!(!displaced(HWND::default(), a));
        assert!(!displaced(a, a));
        assert!(displaced(a, b));
    }
}
