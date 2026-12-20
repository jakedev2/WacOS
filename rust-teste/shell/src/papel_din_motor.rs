//! O tocador do papel de parede dinâmico (papel_din.rs). Roda no processo ajudante `WacOSShell.exe --papel-motor`,
//! nunca no processo do Shell: o Media Foundation, o decodificador da placa, o WebView2 e o heap que eles usam ficam
//! todos ali, e quando o papel dorme o processo sai e o Windows recebe a memória de volta (dentro do Shell, ~170 MB
//! ficavam presos depois do 1º vídeo, medido no --teste-papel). Um codec que quebre também não derruba o Shell.
//! Uma janela por monitor (classe WacOSPapelVivo) logo abaixo da mesa; cada uma desenha numa swap chain (flip model):
//! - vídeo: Media Engine (decodificação na placa) -> TransferVideoFrame direto na swap chain
//! - GIF / WebP / APNG: os quadros montados (papel_din_formatos.rs) sobem numa textura e o Direct2D estica
//! - página web: WebView2 dentro da janela
//! A swap chain tem o tamanho do recorte do vídeo (no máximo o da tela) e o DWM estica: um vídeo 1080p numa tela
//! 3440x1440 usa 1920x804, não 3440x1440.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::Direct3D::*;
use comum::windows::Win32::Graphics::Direct3D11::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::*;
use comum::windows::Win32::Graphics::Dxgi::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Media::MediaFoundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{AddScriptToExecuteOnDocumentCreatedCompletedHandler, CapturePreviewCompletedHandler, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler};

use crate::papel_din::{avisar, avisar_janelas, definir_parado, id_fonte, mostrar, pasta_dados, shell_pid, MotorCfg, CLASSE, K_POS, MOSTRANDO, TESTE};
use crate::papel_din_formatos::{self as fmt, Tipo};
use crate::{log, shell};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Estado {
    Dormindo,
    Tocando,
    Pausado,
}
pub struct Tela {
    pub h: HWND,
    pub r: RECT,
    mesa: HWND,
    sc: Option<IDXGISwapChain1>,
    alvo: Option<ID2D1Bitmap1>,
    pub tam: (u32, u32),
    pub na_tela: bool,
    desenhou: bool,
    web: Option<Rc<RefCell<Option<ICoreWebView2Controller>>>>,
    web_pronta: Rc<Cell<bool>>,
}
#[derive(Default)]
struct AvisoEstado {
    erro: AtomicU32,
    hr: AtomicU32,
    meta: AtomicBool,
}
#[implement(IMFMediaEngineNotify)]
struct Aviso {
    e: Arc<AvisoEstado>,
}
impl IMFMediaEngineNotify_Impl for Aviso_Impl {
    fn EventNotify(&self, event: u32, param1: usize, param2: u32) -> Result<()> {
        match MF_MEDIA_ENGINE_EVENT(event as i32) {
            MF_MEDIA_ENGINE_EVENT_ERROR => {
                self.e.erro.store((param1 as u32).max(1), Ordering::Relaxed);
                self.e.hr.store(param2, Ordering::Relaxed);
            }
            MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => self.e.meta.store(true, Ordering::Relaxed),
            _ => {}
        }
        Ok(())
    }
}
struct Video {
    eng: IMFMediaEngine,
    _mgr: IMFDXGIDeviceManager,
    aviso: Arc<AvisoEstado>,
    nat: (u32, u32),
    ultimo_pts: i64,
    quadros: u32,
    /// duração média de um quadro (para conferir no ritmo do vídeo)
    dur_ms: f64,
    pts_antes: i64,
    procurar: Option<f64>,
    /// a medida dos quadros por segundo na tela (vai para o log três vezes, a cada 5 s)
    fps_desde: Option<(Instant, u32)>,
    fps_logs: u8,
}
pub struct Motor {
    pub cfg: MotorCfg,
    fonte: Option<fmt::Fonte>,
    id: String,
    pub estado: Estado,
    pub telas: Vec<Tela>,
    dev: Option<ID3D11Device>,
    d2d: Option<(ID2D1Factory1, ID2D1DeviceContext)>,
    video: Option<Video>,
    pub pos_video: f64,
    anim: Option<fmt::Animacao>,
    anim_bmp: Option<ID2D1Bitmap1>,
    anim_prox: Instant,
    web_env: Rc<RefCell<Option<ICoreWebView2Environment>>>,
    pausado_desde: Option<Instant>,
    pub falhou: bool,
    parado_feito: bool,
    acordou: Option<Instant>,
    /// mouse repassado à página web: o último ponto, o botão esquerdo e a janela do Chromium de cada tela
    mouse: Option<(POINT, bool)>,
    mouse_alvos: Vec<HWND>,
    mouse_t: u32,
    /// a página web quer o espectro do som (wallpaperRegisterAudioListener / livelyAudioListener)
    web_audio: bool,
    web_audio_at: Option<Instant>,
    /// o programa do papel (tipo App) e a janela dele, presa na janela do papel
    app: Option<(std::process::Child, HWND)>,
}
impl Drop for Motor {
    fn drop(&mut self) {
        self.dormir();
        self.dev = None;
    }
}
impl Motor {
    pub fn new(cfg: MotorCfg) -> Motor {
        let mut m = Motor {
            fonte: None,
            id: String::new(),
            estado: Estado::Dormindo,
            telas: Vec::new(),
            dev: None,
            d2d: None,
            video: None,
            pos_video: cfg.pos,
            anim: None,
            anim_bmp: None,
            anim_prox: Instant::now(),
            web_env: Rc::new(RefCell::new(None)),
            pausado_desde: None,
            falhou: false,
            parado_feito: false,
            acordou: None,
            mouse: None,
            mouse_alvos: Vec::new(),
            mouse_t: 0,
            web_audio: false,
            web_audio_at: None,
            app: None,
            cfg,
        };
        match fmt::resolver(&m.cfg.caminho) {
            Ok(f) if matches!(f.tipo, Tipo::Video | Tipo::Animada | Tipo::Web | Tipo::App) => {
                log!("papel dinâmico (motor): {:?} {}", f.tipo, f.arquivo);
                m.id = id_fonte(&f.arquivo);
                m.parado_feito = std::path::Path::new(&format!("{}\\parado-{}.png", pasta_dados(), m.id)).exists();
                m.fonte = Some(f);
            }
            Ok(f) => {
                log!("papel dinâmico (motor): {:?} não precisa do motor", f.tipo);
                m.falhou = true;
            }
            Err(e) => {
                log!("papel dinâmico (motor): {e}");
                m.falhou = true;
            }
        }
        m
    }
    /// o som ligado ou desligado no Ajustes (sem recomeçar o vídeo)
    pub fn mudar_som(&mut self, som: bool) {
        if self.cfg.som == som {
            return;
        }
        self.cfg.som = som;
        if let Some(v) = &self.video {
            unsafe {
                let _ = v.eng.SetMuted(!som);
            }
        }
        for t in &self.telas {
            if let Some(c) = t.web.as_ref().and_then(|w| w.borrow().clone()) {
                unsafe {
                    if let Ok(w8) = c.CoreWebView2().and_then(|w| w.cast::<ICoreWebView2_8>()) {
                        let _ = w8.SetIsMuted(!som);
                    }
                }
            }
        }
    }
    fn tipo(&self) -> Option<Tipo> {
        self.fonte.as_ref().map(|f| f.tipo)
    }
    /// quanto esperar até o próximo passo
    pub fn espera_ms(&self) -> u32 {
        if self.estado != Estado::Tocando {
            return 500;
        }
        let ate = match self.tipo() {
            // vídeo: acorda na hora do próximo quadro pelo relógio do Media Engine e nunca dorme mais de 4 ms (menos que
            // um quadro da tela de 174 Hz). Antes conferia a cada meio quadro: um vídeo de 60 quadros/s chegava à tela
            // até 8 ms atrasado, cada quadro com um atraso diferente (o movimento tremia)
            Some(Tipo::Video) => match &self.video {
                Some(v) if v.quadros > 2 => {
                    let agora = unsafe { v.eng.GetCurrentTime() } * 1e7;
                    let falta = (v.ultimo_pts as f64 + v.dur_ms * 1e4 - agora) / 1e4;
                    if falta.is_finite() {
                        falta.clamp(1.0, 4.0) as u32
                    } else {
                        4
                    }
                }
                _ => 4,
            },
            Some(Tipo::Animada) => self.anim_prox.saturating_duration_since(Instant::now()).as_millis() as u32,
            // página web: o mouse é conferido no ritmo da tela enquanto está sobre a mesa (16 ms), senão 100 ms
            Some(Tipo::Web) => {
                if self.mouse.is_some() {
                    16
                } else {
                    100
                }
            }
            Some(Tipo::App) => {
                if self.mouse.is_some() || self.app.as_ref().is_some_and(|a| a.1.0.is_null()) {
                    16
                } else {
                    100
                }
            }
            _ => 250,
        };
        ate.max(1)
    }
    pub fn passo(&mut self) {
        if self.estado != Estado::Tocando {
            return;
        }
        match self.tipo() {
            Some(Tipo::Video) => self.video_passo(),
            Some(Tipo::Animada) => self.anim_passo(),
            Some(Tipo::Web) => self.web_passo(),
            Some(Tipo::App) => self.app_passo(),
            _ => {}
        }
    }
    /// o que o Shell pediu (ele confere cobertura, jogo, economia e o Ajustes)
    pub fn comandar(&mut self, e: Estado) {
        if self.falhou || e == self.estado {
            return;
        }
        match (self.estado, e) {
            (Estado::Dormindo, Estado::Tocando) => self.acordar(),
            (Estado::Dormindo, Estado::Pausado) => {}
            (Estado::Pausado, Estado::Tocando) => self.retomar(),
            (Estado::Tocando, Estado::Pausado) => self.pausar(),
            (_, Estado::Dormindo) => self.dormir(),
            _ => {}
        }
    }
    fn pausar(&mut self) {
        if self.tipo() == Some(Tipo::App) {
            // um programa (Unity, Godot...) gasta como um jogo: pausado, fecha; volta quando a mesa aparecer
            log!("papel dinâmico: pausado; o programa do papel fecha até a mesa voltar");
            self.dormir();
            return;
        }
        if self.web_audio {
            crate::espectro::liga(false); // o som não é capturado com o papel parado
        }
        log!("papel dinâmico: pausado (a mesa está coberta, um jogo na frente ou a tela apagada)");
        self.estado = Estado::Pausado;
        self.pausado_desde = Some(Instant::now());
        if let Some(v) = &self.video {
            unsafe {
                let _ = v.eng.Pause();
            }
        }
        for t in &self.telas {
            if let Some(c) = t.web.as_ref().and_then(|w| w.borrow().clone()) {
                unsafe {
                    let _ = c.SetIsVisible(false); // a página escondida para os timers e o requestAnimationFrame
                }
            }
        }
    }
    fn retomar(&mut self) {
        if self.web_audio {
            crate::espectro::liga(true);
        }
        log!("papel dinâmico: tocando de novo");
        self.estado = Estado::Tocando;
        self.pausado_desde = None;
        if let Some(v) = self.video.as_mut() {
            v.fps_desde = None; // a medida dos quadros/s recomeça (o tempo pausado não conta)
            unsafe {
                let _ = v.eng.Play();
            }
        }
        for t in &self.telas {
            if let Some(c) = t.web.as_ref().and_then(|w| w.borrow().clone()) {
                unsafe {
                    let _ = c.SetIsVisible(true);
                }
            }
        }
        self.anim_prox = Instant::now();
    }

    // ---- janelas
    pub fn monitores() -> Vec<RECT> {
        if let Some(r) = *TESTE.lock().unwrap() {
            return vec![r];
        }
        unsafe extern "system" fn cb(_: HMONITOR, _: HDC, r: *mut RECT, l: LPARAM) -> BOOL {
            (*(l.0 as *mut Vec<RECT>)).push(*r);
            TRUE
        }
        let mut v: Vec<RECT> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
        }
        v
    }
    /// a mesa do Shell que cobre este retângulo
    fn mesa_de(r: &RECT) -> HWND {
        struct Cx {
            r: RECT,
            me: u32,
            achou: HWND,
        }
        unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
            let cx = &mut *(l.0 as *mut Cx);
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == cx.me && shell::class_name(h) == "SequoiaMesa" {
                let mut wr = RECT::default();
                let _ = GetWindowRect(h, &mut wr);
                if wr == cx.r {
                    cx.achou = h;
                    return FALSE;
                }
            }
            TRUE
        }
        // a mesa é do Shell (o motor roda num processo à parte)
        let mut cx = Cx { r: *r, me: shell_pid(), achou: HWND::default() };
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(&mut cx as *mut _ as isize));
        }
        cx.achou
    }
    fn criar_telas(&mut self) {
        let hi = unsafe { GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default() };
        let nome = wz(CLASSE);
        // sem superfície própria (a swap chain e o WebView2 desenham por cima); o programa (tipo App) é uma janela
        // comum presa dentro da nossa e precisa dela, senão some
        let ex = if self.tipo() == Some(Tipo::App) { WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE } else { WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP };
        for r in Self::monitores() {
            let h = unsafe {
                CreateWindowExW(ex, pc(&nome), w!("WacOS Papel de Parede"), WS_POPUP, r.left, r.top, r.right - r.left, r.bottom - r.top, None, None, hi, None).unwrap_or_default()
            };
            if h.0.is_null() {
                continue;
            }
            let mesa = Self::mesa_de(&r);
            unsafe {
                SetWindowLongPtrW(h, GWLP_USERDATA, mesa.0 as isize);
            }
            self.telas.push(Tela { h, r, mesa, sc: None, alvo: None, tam: (0, 0), na_tela: false, desenhou: false, web: None, web_pronta: Rc::new(Cell::new(false)) });
        }
        avisar_janelas(self.telas.iter().map(|t| t.h.0 as isize).collect());
    }
    /// a mesa foi recriada ou mudou de lugar: cada janela volta para baixo da do seu monitor
    pub fn reposicionar(&mut self) {
        if self.telas.is_empty() {
            return;
        }
        let mons = Self::monitores();
        if mons.len() != self.telas.len() || self.telas.iter().any(|t| !mons.contains(&t.r)) {
            // os monitores mudaram: refaz tudo (acorda de novo no próximo passo)
            log!("papel dinâmico: os monitores mudaram; refazendo as janelas");
            self.dormir();
            return;
        }
        for t in self.telas.iter_mut() {
            let mesa = Self::mesa_de(&t.r);
            t.mesa = mesa;
            unsafe {
                SetWindowLongPtrW(t.h, GWLP_USERDATA, mesa.0 as isize);
                if t.na_tela {
                    let _ = SetWindowPos(t.h, if mesa.0.is_null() { HWND_BOTTOM } else { mesa }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }
    /// uma tela desenhou o 1º quadro: aparece logo abaixo da mesa; todas prontas, a mesa fica transparente
    fn talvez_mostrar(&mut self) {
        let mut mudou = false;
        for t in self.telas.iter_mut() {
            let pronta = t.desenhou || t.web_pronta.get();
            if pronta && !t.na_tela {
                t.na_tela = true;
                mudou = true;
                unsafe {
                    let depois = if t.mesa.0.is_null() { HWND_BOTTOM } else { t.mesa };
                    let _ = SetWindowPos(t.h, depois, t.r.left, t.r.top, t.r.right - t.r.left, t.r.bottom - t.r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                }
            }
        }
        if mudou && !self.telas.is_empty() && self.telas.iter().all(|t| t.na_tela) {
            unsafe {
                let _ = DwmFlush(); // a janela já composta antes da mesa abrir o buraco
            }
            if let Some(a) = self.acordou {
                log!("papel dinâmico: 1º quadro na tela em {} ms", a.elapsed().as_millis());
            }
            mostrar(true);
        }
    }

    fn acordar(&mut self) {
        let Some(f) = self.fonte.clone() else { return };
        self.dormir();
        self.acordou = Some(Instant::now());
        self.criar_telas();
        if self.telas.is_empty() {
            return;
        }
        let ok = match f.tipo {
            Tipo::Video => self.abrir_video(&f.arquivo),
            Tipo::Animada => self.abrir_anim(&f.arquivo),
            Tipo::Web => self.abrir_web(&f.arquivo),
            Tipo::App => self.abrir_app(&f.arquivo, &f.args),
            _ => false,
        };
        if !ok {
            log!("papel dinâmico: não deu para tocar {}; fica o quadro parado", f.arquivo);
            self.falhou = true;
            self.dormir();
            return;
        }
        self.estado = Estado::Tocando;
        self.pausado_desde = None;
        log!("papel dinâmico: tocando ({} monitor(es))", self.telas.len());
    }
    /// solta tudo: a mesa volta a desenhar o quadro parado e só depois as janelas somem
    pub fn dormir(&mut self) {
        self.guardar_quadro_atual();
        if let Some((mut ch, _)) = self.app.take() {
            // o programa do papel fecha junto (era nosso: foi aberto pelo motor)
            let _ = ch.kill();
            let _ = ch.wait();
        }
        if let Some(v) = self.video.take() {
            unsafe {
                let t = v.eng.GetCurrentTime();
                if t.is_finite() && t > 0.0 {
                    self.pos_video = t;
                    avisar(K_POS, &format!("{t:.3}"), false);
                }
                let _ = v.eng.Shutdown();
            }
        }
        if !self.telas.is_empty() {
            mostrar(false);
            if MOSTRANDO.load(Ordering::Relaxed) == false {
                unsafe {
                    let _ = DwmFlush();
                }
            }
        }
        for t in self.telas.drain(..) {
            if let Some(c) = t.web.as_ref().and_then(|w| w.borrow_mut().take()) {
                unsafe {
                    let _ = c.Close();
                }
            }
            drop(t.alvo);
            drop(t.sc);
            unsafe {
                let _ = DestroyWindow(t.h);
            }
        }
        avisar_janelas(Vec::new());
        self.anim_bmp = None;
        if let Some(a) = self.anim.as_mut() {
            a.esvaziar();
        }
        self.anim = None;
        self.d2d = None;
        // o dispositivo fica até o motor desligar: cada D3D11CreateDevice novo reserva blocos de memória do driver
        // (NVIDIA) que não voltam ao soltar; criar um a cada acordar crescia ~48 MB por volta (medido no --teste-papel)
        if let Some(d) = &self.dev {
            unsafe {
                if let Ok(c) = d.GetImmediateContext() {
                    c.ClearState();
                    c.Flush();
                }
            }
        }
        *self.web_env.borrow_mut() = None;
        self.estado = Estado::Dormindo;
        self.pausado_desde = None;
    }

    // ---- dispositivo e swap chains
    fn dispositivo(&mut self, video: bool) -> Option<ID3D11Device> {
        if let Some(d) = &self.dev {
            if unsafe { d.GetDeviceRemovedReason() }.is_ok() {
                return Some(d.clone());
            }
            log!("papel dinâmico: a placa de vídeo caiu (driver reiniciado?); dispositivo novo");
            self.dev = None;
        }
        let _ = video; // sempre com suporte a vídeo: o mesmo dispositivo serve para qualquer papel
        unsafe {
            let base = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let flags = base | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
            let mut d: Option<ID3D11Device> = None;
            let ad = comum::gpu::adaptador_da_tela();
            let r = match &ad {
                Some(a) => D3D11CreateDevice(a, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d), None, None),
                None => D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d), None, None),
            };
            if r.is_err() {
                log!("papel dinâmico: D3D11CreateDevice falhou ({r:?})");
                return None;
            }
            let d = d?;
            if let Ok(mt) = d.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true); // o Media Engine usa o dispositivo de outras threads
            }
            self.dev = Some(d.clone());
            Some(d)
        }
    }
    fn criar_swap(&mut self, i: usize, w: u32, h: u32) -> bool {
        let Some(dev) = self.dev.clone() else { return false };
        let t = &mut self.telas[i];
        if t.sc.is_some() && t.tam == (w, h) {
            return true;
        }
        t.alvo = None;
        t.sc = None;
        unsafe {
            let Ok(dx) = dev.cast::<IDXGIDevice>() else { return false };
            let Ok(ad) = dx.GetAdapter() else { return false };
            let Ok(fac) = ad.GetParent::<IDXGIFactory2>() else { return false };
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: w,
                Height: h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            match fac.CreateSwapChainForHwnd(&dev, t.h, &desc, None, None) {
                Ok(sc) => {
                    let _ = fac.MakeWindowAssociation(t.h, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES);
                    t.sc = Some(sc);
                    t.tam = (w, h);
                    true
                }
                Err(e) => {
                    log!("papel dinâmico: swap chain {w}x{h} falhou: {e:?}");
                    false
                }
            }
        }
    }
    /// copia o quadro da swap chain (antes do Present) para a CPU: o quadro parado
    fn ler_buffer(&self, i: usize) -> Option<(u32, u32, Vec<u32>)> {
        let dev = self.dev.as_ref()?;
        let sc = self.telas.get(i)?.sc.as_ref()?;
        unsafe {
            let tex: ID3D11Texture2D = sc.GetBuffer(0).ok()?;
            ler_textura(dev, &tex)
        }
    }
    fn salvar_parado(&mut self, w: u32, h: u32, px: Vec<u32>) {
        self.parado_feito = true;
        let p = format!("{}\\parado-{}.png", pasta_dados(), self.id);
        // o PNG fica pronto numa thread (codificar 1920x1080 leva dezenas de ms); a mesa relê quando ele existir
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            if fmt::salvar_png(&p, w, h, &px) {
                definir_parado(&p);
            }
            CoUninitialize();
        });
    }

    /// O vídeo vai dormir: o quadro em que ele parou vira o quadro parado da mesa (o mesmo arquivo, gravado aqui antes do
    /// motor sair). Ao acordar ele continua deste ponto; antes a mesa mostrava o quadro do começo do vídeo e, ao voltar
    /// (Win+D, clique na mesa), piscava uma imagem antiga antes do vídeo seguir de outro lugar
    fn guardar_quadro_atual(&mut self) {
        if self.falhou || self.estado == Estado::Dormindo || self.id.is_empty() {
            return;
        }
        let (Some(v), Some(dev), Some(t)) = (self.video.as_ref(), self.dev.clone(), self.telas.first()) else { return };
        if v.nat == (0, 0) || v.quadros < 2 {
            return;
        }
        let r = t.r;
        let (n, (sw, sh)) = cobrir(v.nat.0, v.nat.1, (r.right - r.left) as u32, (r.bottom - r.top) as u32);
        let t0 = Instant::now();
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: sw,
                Height: sh,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            if dev.CreateTexture2D(&desc, None, Some(&mut tex)).is_err() {
                return;
            }
            let Some(tex) = tex else { return };
            let dst = RECT { left: 0, top: 0, right: sw as i32, bottom: sh as i32 };
            let preto = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
            if v.eng.TransferVideoFrame(&tex, Some(&n), &dst, Some(&preto)).is_err() {
                return;
            }
            let Some((w, h, px)) = ler_textura(&dev, &tex) else { return };
            // na hora (o processo sai logo depois): o PNG fica pronto antes da mesa voltar a ser opaca e relê-lo
            let p = format!("{}\\parado-{}.png", pasta_dados(), self.id);
            if fmt::salvar_png(&p, w, h, &px) {
                self.parado_feito = true;
                log!("papel dinâmico: o quadro em que o vídeo parou virou o quadro parado ({w}x{h}, {} ms)", t0.elapsed().as_millis());
                definir_parado(&p);
            }
        }
    }

    // ---- vídeo
    fn abrir_video(&mut self, arq: &str) -> bool {
        let Some(dev) = self.dispositivo(true) else { return false };
        unsafe {
            static MF: std::sync::Once = std::sync::Once::new();
            MF.call_once(|| {
                let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
            });
            let r = (|| -> Result<Video> {
                let mut token = 0u32;
                let mut mgr: Option<IMFDXGIDeviceManager> = None;
                MFCreateDXGIDeviceManager(&mut token, &mut mgr)?;
                let mgr = mgr.ok_or_else(|| Error::from(E_FAIL))?;
                mgr.ResetDevice(&dev, token)?;
                let aviso = Arc::new(AvisoEstado::default());
                let cb: IMFMediaEngineNotify = Aviso { e: aviso.clone() }.into();
                let mut attr: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attr, 3)?;
                let attr = attr.ok_or_else(|| Error::from(E_FAIL))?;
                attr.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &mgr)?;
                attr.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &cb)?;
                attr.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
                let fac: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let eng = fac.CreateInstance(0, &attr)?;
                let _ = eng.SetMuted(!self.cfg.som);
                let _ = eng.SetLoop(true);
                let _ = eng.SetAutoPlay(true);
                eng.SetSource(&BSTR::from(arq))?;
                eng.Play()?;
                Ok(Video { eng, _mgr: mgr, aviso, nat: (0, 0), ultimo_pts: -1, quadros: 0, dur_ms: 33.0, pts_antes: -1, procurar: (self.pos_video > 0.5).then_some(self.pos_video), fps_desde: None, fps_logs: 0 })
            })();
            match r {
                Ok(v) => {
                    self.video = Some(v);
                    true
                }
                Err(e) => {
                    log!("papel dinâmico: Media Engine não abriu {arq}: {e:?}");
                    false
                }
            }
        }
    }
    fn video_passo(&mut self) {
        let Some(v) = self.video.as_mut() else { return };
        let erro = v.aviso.erro.load(Ordering::Relaxed);
        if erro != 0 {
            // 1 abortado, 2 rede, 3 decodificação, 4 formato não suportado (falta o codec: HEVC, AV1...)
            log!("papel dinâmico: erro do Media Engine {erro} (hr {:#x}){}", v.aviso.hr.load(Ordering::Relaxed), if erro == 4 { ": formato ou codec não suportado neste Windows" } else { "" });
            self.falhou = true;
            self.dormir();
            return;
        }
        unsafe {
            if v.nat == (0, 0) {
                if v.eng.GetReadyState() < 1 {
                    return;
                }
                if !v.eng.HasVideo().as_bool() {
                    log!("papel dinâmico: o arquivo não tem vídeo");
                    self.falhou = true;
                    self.dormir();
                    return;
                }
                let (mut w, mut h) = (0u32, 0u32);
                if v.eng.GetNativeVideoSize(Some(&mut w), Some(&mut h)).is_err() || w == 0 || h == 0 {
                    return;
                }
                v.nat = (w, h);
                if let Some(t) = v.procurar.take() {
                    let _ = v.eng.SetCurrentTime(t);
                }
                log!("papel dinâmico: vídeo {w}x{h}");
                let nat = (w, h);
                for i in 0..self.telas.len() {
                    let r = self.telas[i].r;
                    let (_, (sw, sh)) = cobrir(nat.0, nat.1, (r.right - r.left) as u32, (r.bottom - r.top) as u32);
                    if !self.criar_swap(i, sw, sh) {
                        self.falhou = true;
                        self.dormir();
                        return;
                    }
                }
            }
            let v = self.video.as_mut().unwrap();
            let mut pts = 0i64;
            let hr = (Interface::vtable(&v.eng).OnVideoStreamTick)(Interface::as_raw(&v.eng), &mut pts);
            if hr != S_OK || pts == v.ultimo_pts {
                return;
            }
            if v.ultimo_pts >= 0 && pts > v.ultimo_pts {
                let d = (pts - v.ultimo_pts) as f64 / 10_000.0;
                // um quadro pulado (o intervalo dobra) não conta, senão a estimativa subia e o próximo atrasava mais
                if d > 2.0 && d < 200.0 && (v.quadros < 10 || d < v.dur_ms * 1.6) {
                    v.dur_ms = v.dur_ms * 0.9 + d * 0.1;
                }
            }
            v.ultimo_pts = pts;
            v.quadros += 1;
            match v.fps_desde {
                None => v.fps_desde = Some((Instant::now(), v.quadros)),
                Some((t, n)) if v.fps_logs < 3 && t.elapsed() >= Duration::from_secs(5) => {
                    let s = t.elapsed().as_secs_f64();
                    log!("papel dinâmico: vídeo {}x{} na tela a {:.1} quadros/s (o arquivo tem {:.1})", v.nat.0, v.nat.1, (v.quadros - n) as f64 / s, 1000.0 / v.dur_ms);
                    v.fps_desde = Some((Instant::now(), v.quadros));
                    v.fps_logs += 1;
                }
                _ => {}
            }
            let (nat, quadros) = (v.nat, v.quadros);
            let eng = v.eng.clone();
            let mut guardar: Option<(u32, u32, Vec<u32>)> = None;
            for i in 0..self.telas.len() {
                let Some(sc) = self.telas[i].sc.clone() else { continue };
                let r = self.telas[i].r;
                let (n, (sw, sh)) = cobrir(nat.0, nat.1, (r.right - r.left) as u32, (r.bottom - r.top) as u32);
                let Ok(tex) = sc.GetBuffer::<ID3D11Texture2D>(0) else { continue };
                let dst = RECT { left: 0, top: 0, right: sw as i32, bottom: sh as i32 };
                let preto = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
                if eng.TransferVideoFrame(&tex, Some(&n), &dst, Some(&preto)).is_err() {
                    continue;
                }
                // o quadro parado: meio segundo depois do começo (o 1º quadro costuma ser preto) ou o 30º
                if i == 0 && !self.parado_feito && guardar.is_none() && (pts >= 5_000_000 || quadros >= 30) {
                    guardar = self.ler_buffer(0);
                }
                let _ = sc.Present(0, DXGI_PRESENT(0));
                self.telas[i].desenhou = true;
            }
            if let Some((w, h, px)) = guardar {
                self.salvar_parado(w, h, px);
            }
            self.talvez_mostrar();
        }
    }

    // ---- GIF / WebP / APNG
    fn d2d(&mut self) -> Option<ID2D1DeviceContext> {
        if let Some((_, dc)) = &self.d2d {
            return Some(dc.clone());
        }
        let dev = self.dev.clone()?;
        unsafe {
            let f: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let dx: IDXGIDevice = dev.cast().ok()?;
            let d = f.CreateDevice(&dx).ok()?;
            let dc = d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE).ok()?;
            self.d2d = Some((f, dc.clone()));
            Some(dc)
        }
    }
    fn abrir_anim(&mut self, arq: &str) -> bool {
        let Some(a) = fmt::Animacao::abrir(arq) else {
            log!("papel dinâmico: imagem animada ilegível: {arq}");
            return false;
        };
        if self.dispositivo(false).is_none() || self.d2d().is_none() {
            return false;
        }
        let (aw, ah) = (a.w, a.h);
        self.anim = Some(a);
        for i in 0..self.telas.len() {
            let r = self.telas[i].r;
            let (_, (sw, sh)) = cobrir(aw, ah, (r.right - r.left) as u32, (r.bottom - r.top) as u32);
            if !self.criar_swap(i, sw, sh) {
                return false;
            }
        }
        self.anim_prox = Instant::now();
        true
    }
    fn anim_passo(&mut self) {
        if Instant::now() < self.anim_prox {
            return;
        }
        let Some(dc) = self.d2d() else { return };
        let Some(a) = self.anim.as_mut() else { return };
        let (aw, ah) = (a.w, a.h);
        let Some((px, ms)) = a.proximo() else { return };
        // passo por tempo real: atrasou (a thread dormiu, o PC engasgou), não acelera para recuperar
        let agora = Instant::now();
        self.anim_prox = (self.anim_prox + Duration::from_millis(ms as u64)).max(agora);
        unsafe {
            if self.anim_bmp.is_none() {
                let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: std::mem::ManuallyDrop::new(None) };
                self.anim_bmp = dc.CreateBitmap(D2D_SIZE_U { width: aw, height: ah }, None, 0, &bp).ok();
            }
            let Some(bmp) = self.anim_bmp.clone() else { return };
            let _ = bmp.CopyFromMemory(None, px.as_ptr() as *const _, aw * 4);
            let parado = (!self.parado_feito).then(|| px.to_vec());
            for i in 0..self.telas.len() {
                let t = &mut self.telas[i];
                let Some(sc) = t.sc.clone() else { continue };
                if t.alvo.is_none() {
                    let Ok(sf) = sc.GetBuffer::<IDXGISurface>(0) else { continue };
                    let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, colorContext: std::mem::ManuallyDrop::new(None) };
                    t.alvo = dc.CreateBitmapFromDxgiSurface(&sf, Some(&bp)).ok();
                }
                let Some(alvo) = t.alvo.clone() else { continue };
                let (n, (sw, sh)) = cobrir(aw, ah, (t.r.right - t.r.left) as u32, (t.r.bottom - t.r.top) as u32);
                let src = D2D_RECT_F { left: n.left * aw as f32, top: n.top * ah as f32, right: n.right * aw as f32, bottom: n.bottom * ah as f32 };
                let dst = D2D_RECT_F { left: 0.0, top: 0.0, right: sw as f32, bottom: sh as f32 };
                dc.SetTarget(&alvo);
                dc.BeginDraw();
                dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
                // pixel art (GIF pequeno esticado) fica nítido; foto e animação grande, suave
                let modo = if (sw as f32) >= (src.right - src.left) * 3.0 { D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR } else { D2D1_INTERPOLATION_MODE_LINEAR };
                dc.DrawBitmap(&bmp, Some(&dst), 1.0, modo, Some(&src), None);
                let r = dc.EndDraw(None, None);
                dc.SetTarget(None);
                if r.is_err() {
                    log!("papel dinâmico: desenho falhou ({r:?}); refazendo");
                    self.falhou = true;
                    return;
                }
                let _ = sc.Present(0, DXGI_PRESENT(0));
                t.desenhou = true;
            }
            if let Some(p) = parado {
                self.salvar_parado(aw, ah, p);
            }
        }
        self.talvez_mostrar();
    }

    // ---- página web (WebView2)
    fn abrir_web(&mut self, url: &str) -> bool {
        let dados = format!("{}\\web", pasta_dados());
        let _ = std::fs::create_dir_all(&dados);
        let opts = CoreWebView2EnvironmentOptions::default();
        unsafe {
            // o papel toca sozinho (vídeo com som também, sem esperar um clique) e não abre o SmartScreen
            opts.set_additional_browser_arguments("--autoplay-policy=no-user-gesture-required --disable-features=msSmartScreenProtection,Translate".to_string());
        }
        let telas: Vec<(HWND, Rc<RefCell<Option<ICoreWebView2Controller>>>, Rc<Cell<bool>>)> = self
            .telas
            .iter_mut()
            .map(|t| {
                let c = Rc::new(RefCell::new(None));
                t.web = Some(c.clone());
                (t.h, c, t.web_pronta.clone())
            })
            .collect();
        let (url, som, env_slot) = (url.to_string(), self.cfg.som, self.web_env.clone());
        let (props, audio) = web_projeto(&url);
        self.web_audio = audio;
        if audio {
            log!("papel dinâmico (motor): a página reage ao som; espectro ligado");
            crate::espectro::liga(true);
        }
        let pronto = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |res, env| {
            let Some(env) = env.filter(|_| res.is_ok()) else {
                log!("papel dinâmico: WebView2 indisponível ({res:?})");
                return Ok(());
            };
            *env_slot.borrow_mut() = Some(env.clone());
            for (h, slot, pronta) in telas {
                let (url, slot2, props) = (url.clone(), slot.clone(), props.clone());
                let feito = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |res, c| {
                    let Some(c) = c.filter(|_| res.is_ok()) else {
                        log!("papel dinâmico: controlador do WebView2 falhou ({res:?})");
                        return Ok(());
                    };
                    unsafe {
                        let mut r = RECT::default();
                        let _ = GetClientRect(h, &mut r);
                        let _ = c.SetBounds(r);
                        if let Ok(c2) = c.cast::<ICoreWebView2Controller2>() {
                            let _ = c2.SetDefaultBackgroundColor(COREWEBVIEW2_COLOR { A: 255, R: 0, G: 0, B: 0 });
                        }
                        let w = c.CoreWebView2()?;
                        if let Ok(s) = w.Settings() {
                            let _ = s.SetAreDevToolsEnabled(false);
                            let _ = s.SetIsStatusBarEnabled(false);
                            let _ = s.SetAreDefaultContextMenusEnabled(false);
                            let _ = s.SetIsZoomControlEnabled(false);
                        }
                        if let Ok(w8) = w.cast::<ICoreWebView2_8>() {
                            let _ = w8.SetIsMuted(!som);
                        }
                        let mut tok = Default::default();
                        let p2 = pronta.clone();
                        let _ = w.add_NavigationCompleted(
                            &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                                p2.set(true);
                                Ok(())
                            })),
                            &mut tok,
                        );
                        // as APIs que os papéis web do Wallpaper Engine e do Lively chamam (senão muitos nem começam)
                        let props2 = props.clone();
                        let w_props = w.clone();
                        let mut tok2 = Default::default();
                        let _ = w.add_NavigationCompleted(
                            &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                                let j = wz(&format!("{{\"p\":{props2}}}"));
                                let _ = w_props.PostWebMessageAsJson(pc(&j));
                                Ok(())
                            })),
                            &mut tok2,
                        );
                        let w2 = w.clone();
                        let u = url.clone();
                        let _ = w.AddScriptToExecuteOnDocumentCreated(
                            pc(&wz(SHIM_WEB)),
                            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
                                let u = wz(&u);
                                let _ = w2.Navigate(pc(&u));
                                Ok(())
                            })),
                        );
                        let _ = c.SetIsVisible(true);
                    }
                    *slot2.borrow_mut() = Some(c);
                    Ok(())
                }));
                unsafe {
                    let _ = env.CreateCoreWebView2Controller(h, &feito);
                }
            }
            Ok(())
        }));
        let r = unsafe { CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), pc(&wz(&dados)), &ICoreWebView2EnvironmentOptions::from(opts), &pronto) };
        if let Err(e) = r {
            log!("papel dinâmico: WebView2 não abriu ({e:?}); instale o WebView2 Runtime");
            return false;
        }
        true
    }
    /// Papel que é um programa (application do Wallpaper Engine; app, Unity e Godot do Lively). Só na primeira tela (é
    /// um programa só). Unity recebe -parentHWND (o jeito dele de nascer dentro da nossa janela); os outros têm a
    /// janela principal presa na nossa (SetParent) sem moldura, como o Lively faz
    fn abrir_app(&mut self, exe: &str, args: &str) -> bool {
        for t in self.telas.drain(1..) {
            unsafe {
                let _ = DestroyWindow(t.h);
            }
        }
        let Some(t) = self.telas.first() else { return false };
        let pasta = std::path::Path::new(exe).parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let unity = pasta.join("UnityPlayer.dll").exists();
        let mut c = std::process::Command::new(exe);
        c.current_dir(&pasta);
        for a in args.split_whitespace() {
            c.arg(a);
        }
        if unity {
            c.arg("-parentHWND").arg((t.h.0 as isize).to_string()).arg("delayed");
        }
        match c.spawn() {
            Ok(ch) => {
                log!("papel dinâmico (motor): programa {exe} aberto (pid {}{})", ch.id(), if unity { ", Unity embutido" } else { "" });
                self.app = Some((ch, HWND::default()));
                true
            }
            Err(e) => {
                log!("papel dinâmico (motor): não deu para abrir {exe}: {e}");
                false
            }
        }
    }
    fn app_passo(&mut self) {
        let Some(t) = self.telas.first() else { return };
        let (th, tr) = (t.h, t.r);
        let Some((ch, j)) = self.app.as_mut() else { return };
        if let Ok(Some(st)) = ch.try_wait() {
            log!("papel dinâmico (motor): o programa do papel fechou sozinho ({:?})", st.code());
            self.app = None;
            self.falhou = true;
            return;
        }
        if j.0.is_null() {
            // a janela do programa: dentro da nossa (Unity) ou a principal dele (a maior visível)
            let pid = ch.id();
            let mut achou = HWND::default();
            unsafe {
                unsafe extern "system" fn filho(c: HWND, l: LPARAM) -> BOOL {
                    *(l.0 as *mut HWND) = c;
                    FALSE
                }
                let _ = EnumChildWindows(th, Some(filho), LPARAM(&mut achou as *mut _ as isize));
                if achou.0.is_null() {
                    struct Cx(u32, HWND, i64);
                    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
                        let cx = &mut *(l.0 as *mut Cx);
                        let mut p = 0;
                        GetWindowThreadProcessId(h, Some(&mut p));
                        if p == cx.0 && IsWindowVisible(h).as_bool() && GetWindow(h, GW_OWNER).unwrap_or_default().0.is_null() {
                            let mut r = RECT::default();
                            let _ = GetWindowRect(h, &mut r);
                            let a = (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
                            if a > cx.2 {
                                *cx = Cx(cx.0, h, a);
                            }
                        }
                        TRUE
                    }
                    let mut cx = Cx(pid, HWND::default(), 0);
                    let _ = EnumWindows(Some(cb), LPARAM(&mut cx as *mut _ as isize));
                    if !cx.1.0.is_null() {
                        achou = cx.1;
                        let st = GetWindowLongW(achou, GWL_STYLE) as u32;
                        let st = (st & !(WS_POPUP.0 | WS_CAPTION.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_SYSMENU.0)) | WS_CHILD.0 | WS_VISIBLE.0;
                        SetWindowLongW(achou, GWL_STYLE, st as i32);
                        let _ = SetParent(achou, th);
                    }
                }
                if !achou.0.is_null() {
                    let _ = SetWindowPos(achou, None, 0, 0, tr.right - tr.left, tr.bottom - tr.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW);
                    let mut rr = RECT::default();
                    let _ = GetWindowRect(achou, &mut rr);
                    log!("papel dinâmico (motor): a janela do programa ({}) está presa no papel (pai certo: {}, visível: {}, {},{} {}x{})", shell::class_name(achou), GetParent(achou).unwrap_or_default() == th, IsWindowVisible(achou).as_bool(), rr.left, rr.top, rr.right - rr.left, rr.bottom - rr.top);
                    *j = achou;
                }
            }
            if j.0.is_null() {
                if self.acordou.is_some_and(|a| a.elapsed() > Duration::from_secs(25)) {
                    log!("papel dinâmico (motor): o programa não abriu janela em 25 s");
                    self.falhou = true;
                }
                return;
            }
            // dá um tempo para ele desenhar antes de aparecer
            self.acordou = Some(Instant::now());
        }
        if !self.telas[0].desenhou && self.acordou.is_some_and(|a| a.elapsed() > Duration::from_millis(800)) {
            self.telas[0].desenhou = true;
        }
        self.talvez_mostrar();
        if MOSTRANDO.load(Ordering::Relaxed) {
            self.web_mouse();
        }
    }
    /// o espectro (48 faixas do espectro.rs) no formato do Wallpaper Engine: 128 valores, 64 do canal esquerdo e 64 do
    /// direito, do grave ao agudo (o mesmo vai para o livelyAudioListener do Lively)
    fn web_som(&mut self) {
        let mut b = [0f32; crate::espectro::N];
        let ok = crate::espectro::bandas(&mut b);
        let mut v = [0f32; 128];
        if ok {
            for i in 0..64 {
                let x = i as f32 * (crate::espectro::N - 1) as f32 / 63.0;
                let (a, f) = (x.floor() as usize, x.fract());
                let y = b[a] * (1.0 - f) + b[(a + 1).min(crate::espectro::N - 1)] * f;
                v[i] = y;
                v[64 + i] = y;
            }
        }
        let j = format!("{{\"a\":[{}]}}", v.iter().map(|x| format!("{x:.3}")).collect::<Vec<_>>().join(","));
        let jw = wz(&j);
        for t in &self.telas {
            if let Some(c) = t.web.as_ref().and_then(|w| w.borrow().clone()) {
                unsafe {
                    if let Ok(w) = c.CoreWebView2() {
                        let _ = w.PostWebMessageAsJson(pc(&jw));
                    }
                }
            }
        }
    }
    /// a janela do Chromium (Chrome_RenderWidgetHostHWND) dentro de uma janela do papel: é ela que recebe o mouse
    fn janela_chromium(h: HWND) -> HWND {
        unsafe extern "system" fn cb(c: HWND, l: LPARAM) -> BOOL {
            if shell::class_name(c) == "Chrome_RenderWidgetHostHWND" {
                *(l.0 as *mut HWND) = c;
                return FALSE;
            }
            TRUE
        }
        let mut achou = HWND::default();
        unsafe {
            let _ = EnumChildWindows(h, Some(cb), LPARAM(&mut achou as *mut _ as isize));
        }
        achou
    }
    /// Papel interativo (como no Lively e no Wallpaper Engine): a página fica embaixo da mesa e não recebe o mouse. O
    /// motor lê o cursor e o botão esquerdo e, com o cursor sobre a mesa (o vazio dela ou um ícone: a mesa é
    /// transparente), repassa movimento e clique para a janela do Chromium. Com uma janela por cima, nada é repassado.
    fn web_mouse(&mut self) {
        if let Some((_, j)) = &self.app {
            // o programa: a janela dele (presa na primeira tela)
            self.mouse_alvos = vec![*j];
        } else if self.mouse_alvos.len() != self.telas.len() || self.mouse_alvos.iter().any(|h| h.0.is_null() || !unsafe { IsWindow(*h).as_bool() }) {
            self.mouse_alvos = self.telas.iter().map(|t| Self::janela_chromium(t.h)).collect();
        }
        let teste = TESTE.lock().unwrap().is_some();
        let (p, botao) = if teste {
            // teste: o cursor de mentira passeia pelo monitor de teste e clica a cada 2 s
            self.mouse_t = self.mouse_t.wrapping_add(1);
            let Some(r) = self.telas.first().map(|t| t.r) else { return };
            let k = self.mouse_t as f32 / 30.0;
            let p = POINT { x: r.left + ((r.right - r.left) as f32 * (0.5 + 0.4 * k.cos())) as i32, y: r.top + ((r.bottom - r.top) as f32 * (0.5 + 0.4 * (k * 1.3).sin())) as i32 };
            (p, (self.mouse_t / 60) % 2 == 1)
        } else {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            // os botões trocados do Windows: o "esquerdo" físico continua o principal
            let vk = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 { 0x02 } else { 0x01 };
            (p, unsafe { comum::windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk) } as u16 & 0x8000 != 0)
        };
        let Some(i) = self.telas.iter().position(|t| p.x >= t.r.left && p.x < t.r.right && p.y >= t.r.top && p.y < t.r.bottom) else {
            self.mouse = None;
            return;
        };
        if !teste {
            let raiz = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
            let c = shell::class_name(raiz);
            if !(c == "SequoiaMesa" || c == CLASSE || c == "Progman" || c == "WorkerW") {
                self.mouse = None;
                return;
            }
        }
        let Some(&alvo) = self.mouse_alvos.get(i) else { return };
        if alvo.0.is_null() {
            return;
        }
        let r = self.telas[i].r;
        let lp = LPARAM((((p.y - r.top) as u32 & 0xFFFF) << 16 | ((p.x - r.left) as u32 & 0xFFFF)) as isize);
        let (antes, botao_antes) = self.mouse.map(|(a, b)| (Some(a), b)).unwrap_or((None, false));
        unsafe {
            if antes != Some(p) {
                let _ = PostMessageW(alvo, WM_MOUSEMOVE, WPARAM(if botao { 0x0001 } else { 0 }), lp);
            }
            if botao && !botao_antes {
                let _ = PostMessageW(alvo, WM_LBUTTONDOWN, WPARAM(0x0001), lp);
            } else if !botao && botao_antes {
                let _ = PostMessageW(alvo, WM_LBUTTONUP, WPARAM(0), lp);
            }
        }
        self.mouse = Some((p, botao));
    }
    fn web_passo(&mut self) {
        if MOSTRANDO.load(Ordering::Relaxed) {
            self.web_mouse();
            if self.web_audio && self.web_audio_at.map_or(true, |t| t.elapsed() >= Duration::from_millis(33)) {
                self.web_audio_at = Some(Instant::now());
                self.web_som();
            }
        }
        // a página só aparece depois de carregada (antes disso a janela é preta); 15 s sem carregar: aparece assim mesmo
        if self.acordou.is_some_and(|a| a.elapsed() > Duration::from_secs(15)) {
            for t in &self.telas {
                if t.web.as_ref().is_some_and(|w| w.borrow().is_some()) {
                    t.web_pronta.set(true);
                }
            }
        }
        self.talvez_mostrar();
        // o quadro parado da página: a foto que o próprio WebView2 tira, 2 s depois de aparecer (a animação já começou)
        if !self.parado_feito && MOSTRANDO.load(Ordering::Relaxed) && self.acordou.is_some_and(|a| a.elapsed() > Duration::from_secs(2)) {
            self.parado_feito = true;
            let Some(c) = self.telas.first().and_then(|t| t.web.as_ref()).and_then(|w| w.borrow().clone()) else { return };
            let p = format!("{}\\parado-{}.png", pasta_dados(), self.id);
            let tmp = format!("{p}.tmp");
            unsafe {
                use comum::windows::Win32::System::Com::{STGM_CREATE, STGM_WRITE};
                use comum::windows::Win32::UI::Shell::SHCreateStreamOnFileEx;
                let Ok(w) = c.CoreWebView2() else { return };
                let Ok(st) = SHCreateStreamOnFileEx(pc(&wz(&tmp)), (STGM_CREATE | STGM_WRITE).0, 0, true, None) else { return };
                let st2 = st.clone();
                let feito = CapturePreviewCompletedHandler::create(Box::new(move |r| {
                    drop(st2);
                    if r.is_ok() && std::fs::rename(&tmp, &p).is_ok() {
                        definir_parado(&p);
                    }
                    Ok(())
                }));
                let _ = w.CapturePreview(COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG, &st, &feito);
            }
        }
    }
}

/// o recorte do centro da fonte que cobre o destino (normalizado) e o tamanho da swap chain (o recorte, no máximo o
/// tamanho do destino)
pub fn cobrir(sw: u32, sh: u32, dw: u32, dh: u32) -> (MFVideoNormalizedRect, (u32, u32)) {
    let (sw, sh, dw, dh) = (sw.max(1) as f64, sh.max(1) as f64, dw.max(1) as f64, dh.max(1) as f64);
    let (ka, sa) = (dw / dh, sw / sh);
    let (cw, ch) = if sa > ka { (sh * ka, sh) } else { (sw, sw / ka) };
    let n = MFVideoNormalizedRect { left: ((sw - cw) / 2.0 / sw) as f32, top: ((sh - ch) / 2.0 / sh) as f32, right: (1.0 - (sw - cw) / 2.0 / sw) as f32, bottom: (1.0 - (sh - ch) / 2.0 / sh) as f32 };
    let k = (dw / cw).min(1.0);
    (n, (((cw * k).round() as u32).max(16), ((ch * k).round() as u32).max(16)))
}

/// a textura (BGRA) para a CPU
pub unsafe fn ler_textura(dev: &ID3D11Device, tex: &ID3D11Texture2D) -> Option<(u32, u32, Vec<u32>)> {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    tex.GetDesc(&mut d);
    let sd = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, MipLevels: 1, ArraySize: 1, ..d };
    let mut st: Option<ID3D11Texture2D> = None;
    dev.CreateTexture2D(&sd, None, Some(&mut st)).ok()?;
    let st = st?;
    let ctx = dev.GetImmediateContext().ok()?;
    ctx.CopyResource(&st, tex);
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).ok()?;
    let (w, h) = (d.Width, d.Height);
    let mut px = vec![0u32; (w * h) as usize];
    for y in 0..h as usize {
        let src = (m.pData as *const u8).add(y * m.RowPitch as usize) as *const u32;
        std::ptr::copy_nonoverlapping(src, px.as_mut_ptr().add(y * w as usize), w as usize);
    }
    ctx.Unmap(&st, 0);
    Some((w, h, px))
}

// ------------------------------------------------------------------ a janela
pub fn registrar_classe() {
    unsafe {
        let hi = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        let nome = wz(CLASSE);
        let wc = WNDCLASSW { lpfnWndProc: Some(janela_proc), hInstance: hi, lpszClassName: pc(&nome), hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0), ..Default::default() };
        RegisterClassW(&wc);
    }
}
unsafe extern "system" fn janela_proc(h: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        WM_WINDOWPOSCHANGING => {
            // sempre logo abaixo da mesa do mesmo monitor (ou no fundo de tudo)
            let pos = &mut *(l.0 as *mut WINDOWPOS);
            if pos.flags.0 & SWP_NOZORDER.0 == 0 {
                let mesa = HWND(GetWindowLongPtrW(h, GWLP_USERDATA) as *mut _);
                pos.hwndInsertAfter = if !mesa.0.is_null() && IsWindow(mesa).as_bool() { mesa } else { HWND_BOTTOM };
            }
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, wp, l),
    }
}

/// as funções que os papéis web chamam no Wallpaper Engine e no Lively. Entra antes de qualquer script da página; o
/// motor manda as configurações (do project.json / LivelyProperties.json) e o espectro do som por mensagens
const SHIM_WEB: &str = r#"(function(){
  const ouvintes = [];
  const nada = function(){};
  window.wallpaperRegisterAudioListener = function(f){ if (typeof f === 'function') ouvintes.push(f); };
  window.wallpaperRegisterMediaStatusListener = nada;
  window.wallpaperRegisterMediaPropertiesListener = nada;
  window.wallpaperRegisterMediaThumbnailListener = nada;
  window.wallpaperRegisterMediaPlaybackListener = nada;
  window.wallpaperRegisterMediaTimelineListener = nada;
  window.wallpaperRequestRandomFileForProperty = nada;
  function props(p){
    const w = window.wallpaperPropertyListener;
    if (w) {
      try { if (w.applyGeneralProperties) w.applyGeneralProperties({ fps: 60 }); } catch(e){}
      try { if (w.applyUserProperties) w.applyUserProperties(p); } catch(e){}
    }
    if (typeof window.livelyPropertyListener === 'function') for (const k in p) { try { window.livelyPropertyListener(k, p[k] && p[k].value !== undefined ? p[k].value : p[k]); } catch(e){} }
  }
  function som(a){
    for (const f of ouvintes) { try { f(a); } catch(e){} }
    if (typeof window.livelyAudioListener === 'function') { try { window.livelyAudioListener(a); } catch(e){} }
  }
  if (window.chrome && window.chrome.webview) window.chrome.webview.addEventListener('message', function(e){
    const d = e.data || {};
    if (d.p) { props(d.p); setTimeout(function(){ props(d.p); }, 1500); }
    if (d.a) som(d.a);
  });
})();"#;

/// as configurações padrão do projeto (JSON) e se a página usa o som, a partir do endereço file:/// dela
fn web_projeto(url: &str) -> (String, bool) {
    let Some(arq) = url.strip_prefix("file:///") else { return ("{}".into(), false) };
    let arq = arq.replace("%20", " ").replace("%23", "#").replace("%25", "%").replace('/', "\\");
    let pasta = std::path::Path::new(&arq).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let ler = |p: &str| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(t.trim_start_matches('\u{feff}')).ok());
    let mut props = serde_json::Value::Object(Default::default());
    let mut audio = false;
    if let Some(v) = ler(&format!("{pasta}\\project.json")) {
        if let Some(p) = v.pointer("/general/properties") {
            props = p.clone();
        }
        audio |= v.pointer("/general/supportsaudioprocessing").and_then(|x| x.as_bool()).unwrap_or(false);
    }
    if let Some(v) = ler(&format!("{pasta}\\LivelyInfo.json")) {
        audio |= v["Type"].as_i64() == Some(2);
    }
    if let Some(v) = ler(&format!("{pasta}\\LivelyProperties.json")) {
        if props.as_object().map_or(true, |o| o.is_empty()) {
            props = v;
        }
    }
    // a página (e os .js da pasta) pede o som?
    if !audio {
        if let Ok(rd) = std::fs::read_dir(&pasta) {
            for e in rd.filter_map(|e| e.ok()).take(60) {
                let p = e.path();
                let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                if (ext == "html" || ext == "htm" || ext == "js") && e.metadata().map(|m| m.len() < 4 * 1024 * 1024).unwrap_or(false) {
                    if let Ok(t) = std::fs::read_to_string(&p) {
                        if t.contains("wallpaperRegisterAudioListener") || t.contains("livelyAudioListener") {
                            audio = true;
                            break;
                        }
                    }
                }
            }
        }
    }
    (props.to_string(), audio)
}
