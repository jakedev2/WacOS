// backdrop.cpp, namespace rg: o vidro real do Liquid Glass. Incluído dentro de backdrop.rs (usa Entry, st() e o
// estilo). O pincel de fundo do Windows não pode ser deformado, então a refração vem da própria tela: cada janela atrás
// das peças é capturada pela GPU (Windows.Graphics.Capture, por janela, mesmo coberta), o fundo é montado na ordem da
// tela (papel de parede embaixo, as janelas por cima) e, para cada peça de vidro, o recorte atrás dela passa por:
//   desfoque leve (Transparência) -> vibrância (saturação 1,8) -> mapa de deslocamento com perfil de lente convexa
//   (lei de Snell numa borda squircle) -> aberração cromática (vermelho e azul dobram diferente)
// e por cima: a tinta da peça, um véu branco de 5 %, um ruído de dithering de ±1 tom e o brilho especular da borda.
// As janelas do Shell (o próprio vidro) nunca entram na montagem: o vidro não vê a si mesmo e aparece nas gravações.
pub mod rg {
    use super::*;
    use comum::windows::Foundation::TypedEventHandler;
    use comum::windows::Graphics::Capture::*;
    use comum::windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use comum::windows::Graphics::DirectX::{DirectXAlphaMode, DirectXPixelFormat};
    use comum::windows::Graphics::SizeInt32;
    use comum::windows::Win32::Graphics::Direct3D11::*;
    use comum::windows::Win32::Graphics::Dxgi::Common::*;
    use comum::windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
    use comum::windows::Win32::Graphics::Gdi::*;
    use comum::windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use comum::windows::Win32::System::Threading::GetCurrentProcessId;
    use comum::windows::Win32::System::WinRT::Direct3D11::*;
    use comum::windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use comum::windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
    use comum::windows::Win32::UI::WindowsAndMessaging::*;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock, Weak};

    const WM_RG_FRAME: u32 = WM_APP + 140;
    const WM_RG_ANDOU: u32 = WM_APP + 141;
    const T_RG: usize = 1;
    const FMT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;
    const PAPEL_CACHE_MAX: usize = 6;

    // ---- o que as threads da captura também veem
    static POSTED: AtomicBool = AtomicBool::new(false);
    static MSG_WND: AtomicIsize = AtomicIsize::new(0);
    static SEM_RITMO: AtomicBool = AtomicBool::new(false);
    static ST_NON_DESK: AtomicBool = AtomicBool::new(true);
    // Issue #276: com um papel de parede animado (Wallpaper Engine) a placa de vídeo fica ocupada e cada montagem do
    // vidro real esperava por ela (travadas de mais de 1 s). Quando só o papel de parede mudou, o ritmo se ajusta: a
    // montagem demorou, a próxima espera mais (até 1 s); voltou a ser rápida, sobe de novo até 30/s.
    static PAPEL_GAP: Global<f64> = Global::new(33.0); // ms entre montagens quando só o papel de parede mudou
    static POLL_SO_PAPEL: AtomicBool = AtomicBool::new(false); // a montagem pedida agora é só pelo papel de parede
    // Issues #348/#350 (build-60): o ritmo que se ajusta valia também para a nossa mesa (widgets arrastados, a Central
    // de Notificações rolando por cima dela): depois de uma montagem lenta o vidro esperava até 1 s e ficava para trás.
    // Agora só vale com um papel de parede animado de verdade (a mesa transparente, ou quadros da mesa do Explorador).
    static ST_DESK_EXPLORER: AtomicBool = AtomicBool::new(false);
    fn papel_vivo() -> bool {
        // o papel de parede dinâmico do próprio WacOS (papel_din: um vídeo a 60 quadros/s atrás da mesa) também: o vidro
        // segue o vídeo no ritmo que se ajusta (até 30/s), não a cada quadro dele na thread da interface
        crate::mesa::papel_animado() || ST_DESK_EXPLORER.load(Ordering::Relaxed) || crate::papel_din::mostrando()
    }
    fn papel_gap() -> f64 {
        if papel_vivo() { *PAPEL_GAP.get() } else { 33.0 }
    }
    // Ritmo sob carga: um vídeo ou app ocupado atrás da barra pedia ~40-70 montagens/s e a montagem custava 10-18 ms,
    // quase metade da thread da interface. Quando a carga estimada (quadros pedidos/s x custo médio da montagem) passa de
    // 100 ms/s por 2 amostras seguidas, as montagens por quadro de janela ficam em até 10/s; abaixo de 60 ms/s por 3, volta
    // ao ritmo cheio. Só vale para o conteúdo das janelas: mover/abrir/fechar janela e as próprias peças não mudam.
    static LIMITADO: AtomicBool = AtomicBool::new(false);
    static PEDIDOS: AtomicI32 = AtomicI32::new(0); // quadros de janela pedidos neste segundo (sem o papel de parede)
    static SEG_INICIO: Global<Option<f64>> = Global::new(None);
    static SEG_MS: Global<f64> = Global::new(0.0);
    static SEG_N: Global<i32> = Global::new(0);
    static MEDIA_MS: Global<f64> = Global::new(3.0);
    static SEG_ACIMA: Global<i32> = Global::new(0);
    static SEG_ABAIXO: Global<i32> = Global::new(0);
    const LIM_GAP: f64 = 100.0;
    fn janela_gap(economia: bool) -> f64 {
        if economia { 32.0 } else { 15.5 }
    }
    // Os avisos compartilham a mesma montagem. Estima a carga no ritmo normal, não no ritmo já limitado.
    fn carga_janelas(pedidos: i32, segundos: f64, gap: f64, media_ms: f64) -> f64 {
        (pedidos as f64 / segundos).min(1000.0 / gap) * media_ms
    }
    #[cfg(test)]
    mod ritmo_tests {
        use super::*;

        #[test]
        fn coalesce_busy_capture_notifications() {
            assert!(carga_janelas(580, 1.0, janela_gap(false), 1.0) < 100.0);
        }

        #[test]
        fn still_limits_expensive_frames_and_accounts_for_economy() {
            assert!(carga_janelas(100, 1.0, janela_gap(false), 12.0) > 100.0);
            assert!(carga_janelas(100, 1.0, janela_gap(true), 2.0) < 100.0);
        }

        #[test]
        fn normalizes_delayed_samples_and_recovers_with_lighter_work() {
            assert_eq!(carga_janelas(80, 2.0, janela_gap(false), 1.0), 40.0);
            assert!(carga_janelas(580, 1.0, janela_gap(false), 0.74) < 60.0);
        }
    }
    /// a cada 1 s (thread da interface): liga ou desliga o ritmo sob carga
    fn avalia_ritmo() {
        let n = std::mem::replace(SEG_N.get(), 0);
        let ms = std::mem::replace(SEG_MS.get(), 0.0);
        if n > 0 {
            *MEDIA_MS.get() = ms / n as f64;
        }
        let pedidos = PEDIDOS.swap(0, Ordering::SeqCst);
        let agora = crate::anim::now();
        let Some(inicio) = SEG_INICIO.get().replace(agora) else { return };
        let segundos = (agora - inicio) / 1000.0;
        if segundos <= 0.0 {
            return;
        }
        let carga = carga_janelas(pedidos, segundos, janela_gap(crate::leve::economia()), *MEDIA_MS.get());
        if !LIMITADO.load(Ordering::Relaxed) {
            *SEG_ABAIXO.get() = 0;
            if carga > 100.0 {
                *SEG_ACIMA.get() += 1;
            } else {
                *SEG_ACIMA.get() = 0;
            }
            if *SEG_ACIMA.get() >= 2 {
                *SEG_ACIMA.get() = 0;
                LIMITADO.store(true, Ordering::Relaxed);
                log!("vidro real: ritmo sob carga (~{carga:.0} ms/s estimados no ritmo normal): até 10 montagens/s por quadro de janela");
            }
        } else {
            *SEG_ACIMA.get() = 0;
            if carga < 60.0 {
                *SEG_ABAIXO.get() += 1;
            } else {
                *SEG_ABAIXO.get() = 0;
            }
            if *SEG_ABAIXO.get() >= 3 {
                *SEG_ABAIXO.get() = 0;
                LIMITADO.store(false, Ordering::Relaxed);
                log!("vidro real: ritmo cheio de novo (~{carga:.0} ms/s)");
            }
        }
    }
    static ST_FRAMES: AtomicI32 = AtomicI32::new(0);
    static ST_SKIPPED: AtomicI32 = AtomicI32::new(0);
    static ST_FORA: AtomicI32 = AtomicI32::new(0);
    static ST_COMPOSES: AtomicI32 = AtomicI32::new(0);
    static ST_REDRAWS: AtomicI32 = AtomicI32::new(0);
    const FRAME_REFRESH: usize = 0;
    const FRAME_CONTENT: usize = 1;
    const FRAME_COMPOSE: usize = 2;
    static CAP_DIRTY: AtomicBool = AtomicBool::new(false);
    static REFRESH_DIRTY: AtomicBool = AtomicBool::new(false);
    static ALL_DIRTY: AtomicBool = AtomicBool::new(true);
    static FRAME_DIRTY: AtomicBool = AtomicBool::new(false);
    fn frame_kind_flags(w: usize) -> (bool, bool, bool) {
        match w {
            FRAME_CONTENT => (true, false, false),
            FRAME_COMPOSE => (false, false, true),
            _ => (false, true, false),
        }
    }
    fn is_ignored_overlay_exstyle(ex: u32) -> bool {
        ex & WS_EX_TRANSPARENT.0 != 0 || (ex & WS_EX_LAYERED.0 != 0 && ex & WS_EX_NOACTIVATE.0 != 0)
    }
    fn location_change_needs_refresh(in_caps: bool, rect_changed: bool, visible: bool, iconic: bool, cloaked: bool, ex: u32, r: Option<RECT>, mon: &RECT) -> bool {
        if in_caps {
            return rect_changed;
        }
        if !visible || iconic || cloaked || is_ignored_overlay_exstyle(ex) {
            return false;
        }
        match r {
            Some(r) => r.right - r.left >= 2 && r.bottom - r.top >= 2 && inter(&r, mon).is_some(),
            None => true,
        }
    }
    fn should_compose_poll(cap_dirty: bool, menu_open: bool, so_papel: bool, frame_dirty: bool, passou_ms: f64, lim_ms: f64) -> (bool, bool) {
        let mut go = cap_dirty || menu_open;
        let quadro_de_janela = !go && !so_papel;
        if !go && frame_dirty && passou_ms >= lim_ms {
            go = true;
        }
        (go, quadro_de_janela)
    }
    #[cfg(test)]
    mod poll_tests {
        use super::*;

        #[test]
        fn overlay_exstyle_matches_refresh_filter() {
            assert!(is_ignored_overlay_exstyle(WS_EX_TRANSPARENT.0));
            assert!(is_ignored_overlay_exstyle(WS_EX_LAYERED.0 | WS_EX_NOACTIVATE.0));
            assert!(!is_ignored_overlay_exstyle(WS_EX_LAYERED.0));
            assert!(!is_ignored_overlay_exstyle(WS_EX_NOACTIVATE.0));
            assert!(!is_ignored_overlay_exstyle(0));
        }

        #[test]
        fn location_change_skips_unchanged_and_irrelevant_windows() {
            let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1200 };
            let on_mon = RECT { left: 100, top: 100, right: 900, bottom: 700 };
            let off_mon = RECT { left: 2000, top: 0, right: 2800, bottom: 600 };
            let tiny = RECT { left: 10, top: 10, right: 11, bottom: 50 };

            assert!(!location_change_needs_refresh(true, false, true, false, false, 0, None, &mon));
            assert!(location_change_needs_refresh(true, true, true, false, false, 0, None, &mon));

            assert!(!location_change_needs_refresh(false, true, false, false, false, 0, Some(on_mon), &mon));
            assert!(!location_change_needs_refresh(false, true, true, true, false, 0, Some(on_mon), &mon));
            assert!(!location_change_needs_refresh(false, true, true, false, true, 0, Some(on_mon), &mon));
            assert!(!location_change_needs_refresh(false, true, true, false, false, WS_EX_TRANSPARENT.0, Some(on_mon), &mon));
            assert!(!location_change_needs_refresh(false, true, true, false, false, WS_EX_LAYERED.0 | WS_EX_NOACTIVATE.0, Some(on_mon), &mon));
            assert!(!location_change_needs_refresh(false, true, true, false, false, 0, Some(off_mon), &mon));
            assert!(!location_change_needs_refresh(false, true, true, false, false, 0, Some(tiny), &mon));
            assert!(location_change_needs_refresh(false, true, true, false, false, 0, None, &mon));
            assert!(location_change_needs_refresh(false, true, true, false, false, 0, Some(on_mon), &mon));
        }

        #[test]
        fn frame_kind_keeps_refresh_separate_from_cap_dirty() {
            assert_eq!(frame_kind_flags(FRAME_CONTENT), (true, false, false));
            assert_eq!(frame_kind_flags(FRAME_REFRESH), (false, true, false));
            assert_eq!(frame_kind_flags(FRAME_COMPOSE), (false, false, true));
        }

        #[test]
        fn compose_poll_respects_throttle_when_only_refresh_ran() {
            assert_eq!(should_compose_poll(false, false, false, false, 200.0, 99.0), (false, true));
            assert_eq!(should_compose_poll(false, false, false, true, 20.0, 99.0), (false, true));
            assert_eq!(should_compose_poll(false, false, false, true, 99.0, 99.0), (true, true));
            assert_eq!(should_compose_poll(true, false, false, false, 0.0, 99.0), (true, false));
        }
    }
    /// a tela principal (px): esquerda, cima (para as regiões sujas, na thread da captura)
    static MON: Mutex<RECT> = Mutex::new(RECT { left: 0, top: 0, right: 0, bottom: 0 });
    /// áreas das peças de vidro (coordenadas da tela principal), copiadas para a thread da captura: um quadro novo cuja
    /// parte alterada não passa atrás de nenhuma peça não remonta nada
    static AREAS_SNAP: Mutex<Vec<RECT>> = Mutex::new(Vec::new());
    static ST_FRAME_BY: Mutex<Vec<(String, i32)>> = Mutex::new(Vec::new());
    static READY: Mutex<Vec<(isize, Option<Arc<WinCap>>)>> = Mutex::new(Vec::new());

    struct SendDev(IDirect3DDevice);
    unsafe impl Send for SendDev {}
    unsafe impl Sync for SendDev {}
    static WDEV: Mutex<Option<SendDev>> = Mutex::new(None);

    #[derive(Default)]
    struct CapIn {
        session: Option<GraphicsCaptureSession>,
        pool: Option<Direct3D11CaptureFramePool>,
        frame: Option<Direct3D11CaptureFrame>,
    }
    struct WinCap {
        h: isize,
        m: Mutex<CapIn>,
        size: Mutex<SizeInt32>,
        /// onde estava na última montagem (só a thread da interface)
        rect: Mutex<RECT>,
        /// está atrás de alguma peça de vidro (senão quadro novo não monta nada)
        relevant: AtomicBool,
        /// chegou quadro desde a última montagem
        fresh: AtomicBool,
        /// é a mesa (nossa ou a do Windows): o papel de parede
        mesa: bool,
        /// mesa: o quadro veio todo preto? (-1 = ainda não conferido)
        preto: AtomicI32,
        /// intervalo mínimo entre quadros pedido à captura, ms
        ritmo: AtomicI32,
        /// já há um pedido de ritmo cheio na fila da thread do ritmo
        ritmo_na_fila: AtomicBool,
        /// último quadro que mudou atrás de alguma peça
        toque_at: AtomicU64,
        /// GitHub #9/#140 (o Shell travava e era reiniciado ao trocar de área de trabalho): o FrameArrived roda dentro do
        /// ProcessFrame da captura, que segura a trava do dispositivo D3D, e lá o Recreate (janela mudou de tamanho) pede
        /// a trava da sessão; o Close da sessão, na thread de fechar, segura a da sessão e pede a do dispositivo. Os dois
        /// juntos travavam para sempre, e a thread da interface (o mesmo dispositivo, no BeginDraw do D2D) parava junto
        /// (minidump travou-235948: Recreate x GraphicsCaptureSession::Close). Trocar de área esconde várias janelas
        /// de uma vez (as capturas delas fecham) enquanto as outras ainda mandam quadros. Esta trava separa os dois: o
        /// fechar espera o quadro em andamento terminar, e quadro que chega durante o fechar é ignorado (try_lock: o
        /// FrameArrived nunca espera)
        uso: Arc<Mutex<()>>,
    }
    impl WinCap {
        fn hwnd(&self) -> HWND {
            HWND(self.h as *mut _)
        }
        /// volta ao ritmo cheio já (sem esperar o próximo quadro, que no ritmo de "fora das peças" demora até 250 ms):
        /// a janela vai aparecer atrás do vidro agora (veio para a frente, ou o seletor do Alt+Tab vai abrir em cima)
        ///
        /// Issue #1397: the interface thread never makes the capture call itself. SetMinUpdateInterval holds a lock of
        /// the session while it waits for the capture service, and that COM wait delivers window events on the calling
        /// thread. A foreground change arriving then (on_win_change) asked for the full rate again, from inside the first
        /// call, and waited for that same lock forever. ritmo_thread has no windows or event hooks, so nothing re-enters
        fn ritmo_cheio(self: &Arc<Self>) {
            self.toque_at.store(tick64(), Ordering::Relaxed);
            self.relevant.store(true, Ordering::Relaxed);
            if self.ritmo.load(Ordering::Relaxed) == ritmo_cheio_ms() || self.ritmo_na_fila.swap(true, Ordering::AcqRel) {
                return; // already at the full rate, or already asked for
            }
            if !ritmo_thread().is_some_and(|tx| tx.send(Arc::downgrade(self)).is_ok()) {
                self.ritmo_na_fila.store(false, Ordering::Release);
            }
        }
        /// the capture call of ritmo_cheio, only on ritmo_thread
        fn aplica_ritmo_cheio(&self) {
            // cleared before reading the state: a request made from here on is queued again instead of being lost
            self.ritmo_na_fila.store(false, Ordering::Release);
            let ms = ritmo_cheio_ms();
            if self.ritmo.load(Ordering::Relaxed) == ms {
                return;
            }
            let s = self.m.lock().unwrap().session.clone(); // a chamada fica fora da trava (como no FrameArrived)
            if let Some(s) = s {
                let _ = s.SetMinUpdateInterval(TimeSpan { Duration: ms as i64 * 10_000 });
                self.ritmo.store(ms, Ordering::Relaxed);
            }
        }
        /// fecha numa thread à parte: o Close da sessão espera uma trava interna da captura do Windows e, com o
        /// compositor encrencado, demora segundos ou não volta (o vigia via o Shell parado e o reiniciava)
        fn close(&self) {
            let (s, p, f) = {
                let mut m = self.m.lock().unwrap();
                (m.session.take(), m.pool.take(), m.frame.take())
            };
            if s.is_none() && p.is_none() && f.is_none() {
                return;
            }
            let uso = self.uso.clone();
            std::thread::spawn(move || {
                let _uso = uso.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(s) = s {
                    let _ = s.Close();
                }
                if let Some(p) = p {
                    let _ = p.Close();
                }
                if let Some(f) = f {
                    let _ = f.Close();
                }
            });
        }
    }

    /// the shortest interval between frames: none, or 33 ms when saving power
    fn ritmo_cheio_ms() -> i32 {
        if crate::leve::economia() && !SEM_RITMO.load(Ordering::Relaxed) {
            33
        } else {
            0
        }
    }
    /// the thread that asks the captures for the full rate (see WinCap::ritmo_cheio); it starts with the first request
    fn ritmo_thread() -> Option<&'static std::sync::mpsc::Sender<Weak<WinCap>>> {
        static TX: OnceLock<Option<std::sync::mpsc::Sender<Weak<WinCap>>>> = OnceLock::new();
        TX.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<Weak<WinCap>>();
            let run = move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                for c in rx {
                    if let Some(c) = c.upgrade() {
                        c.aplica_ritmo_cheio();
                    }
                }
            };
            std::thread::Builder::new().name("vidro-ritmo".into()).spawn(run).ok().map(|_| tx)
        })
        .as_ref()
    }

    // ---- o estado da thread da interface
    #[derive(Default)]
    struct Rg {
        tried: bool,
        ok: bool,
        active: bool,
        /// ligado, mas as peças ainda no fosco: espera o primeiro quadro das janelas atrás delas (pode_mostrar)
        aquecendo: bool,
        /// quando começou a aquecer (ms) e se a lista de janelas já foi lida desde então
        aquece_em: f64,
        aquece_listou: bool,
        sem_captura: bool,
        cap_ja_funcionou: bool,
        app_recusada: bool,
        last_try: u32,
        d3d: Option<ID3D11Device>,
        ctx: Option<ID3D11DeviceContext>,
        util: Option<ID2D1DeviceContext>,
        gfx: Option<CompositionGraphicsDevice>,
        tex: Option<ID3D11Texture2D>,
        screen: Option<ID2D1Bitmap1>,
        target: Option<ID2D1Bitmap1>,
        tex_w: u32,
        tex_h: u32,
        mon: RECT,
        msg_wnd: HWND,
        caps: Vec<Arc<WinCap>>,
        /// the desktop widgets, from top to bottom, and where each one is (px of the monitor): see `refresh_widgets`
        w_caps: Vec<(Arc<WinCap>, RECT)>,
        w_pend: Vec<isize>,
        w_falhou: HashMap<isize, u32>,
        /// windows of other apps above the lowest widget
        w_acima: Vec<isize>,
        /// the copy of the screen with the widgets, which areas of it are ready, and for which `sobre_gen`
        sobre_tex: Option<ID3D11Texture2D>,
        sobre_screen: Option<ID2D1Bitmap1>,
        sobre_target: Option<ID2D1Bitmap1>,
        sobre: Vec<RECT>,
        sobre_de: u64,
        /// goes up when the composed screen or a widget changes
        sobre_gen: u64,
        cap_failed: HashMap<isize, u32>,
        pending: Vec<isize>,
        composed: Vec<RECT>,
        last_dirty: Vec<RECT>,
        busy: bool,
        last_frame_compose: f64,
        noise: Option<ID2D1Bitmap>,
        noise_brush: Option<(ID2D1DeviceContext, ID2D1BitmapBrush)>,
        maps: HashMap<String, ID2D1Bitmap>,
        specs: HashMap<String, ID2D1Bitmap>,
        fx: Vec<Option<ID2D1Effect>>,
        fx_dc: Option<ID2D1DeviceContext>,
        papel: Option<ID2D1Bitmap1>,
        papel_key: usize,
        papel_tela: RECT,
        papel_cache: Vec<(usize, RECT, ID2D1Bitmap1)>,
        papel_scratch: Option<(u32, u32, ID2D1Bitmap1)>,
        finge_mesa_preta: bool,
        sem_caps_at: u32,
        vazio_at: u32,
        last_n: i64,
        ms_soma: f64,
        ms_max: f64,
        tick: u32,
        hooks: bool,
        cromatico: i32,
    }
    static RG: Global<Option<Rg>> = Global::new(None);
    fn rg() -> &'static mut Rg {
        RG.get().get_or_insert_with(|| Rg { last_n: -1, cromatico: -1, sobre_gen: 1, ..Default::default() })
    }
    pub fn active() -> bool {
        rg().active
    }
    /// o dispositivo D3D do vidro real, para a memória descartável (memoria.rs: trim na pressão de memória)
    pub fn d3d() -> Option<ID3D11Device> {
        rg().d3d.clone()
    }
    /// o dispositivo D2D do vidro real (ui::soltar_gpu esvazia o cache de texturas dele)
    pub fn d2d_device() -> Option<ID2D1Device> {
        rg().util.as_ref().and_then(|u| unsafe { u.GetDevice() }.ok())
    }
    pub fn sem_captura() -> bool {
        rg().sem_captura
    }
    /// o papel de parede terminou de carregar: monta o fundo de novo. No arranque do PC a montagem podia sair
    /// sem papel (fundo preto) e, com a mesa parada, nenhum quadro ou evento pedia outra montagem
    pub fn papel_novo() {
        ALL_DIRTY.store(true, Ordering::SeqCst);
        CAP_DIRTY.store(true, Ordering::SeqCst);
        post_frame(0);
    }
    /// Somente o papel de parede mudou (troca de área virtual ou revelação circular): remonta os recortes sem reenumerar janelas
    pub fn papel_trocou() {
        ALL_DIRTY.store(true, Ordering::SeqCst);
        CAP_DIRTY.store(true, Ordering::SeqCst);
        post_frame(FRAME_COMPOSE);
    }
    /// backdrop::restart (issue #140): as recusas guardadas saem junto, senão o vidro desistia de novo em 3 s
    pub fn reiniciar() {
        gpu::reiniciar();
        let r = rg();
        log!("vidro real: reiniciado pelo usuário (estava {}{})", if r.active { "ligado" } else { "desligado" }, if r.sem_captura { ", desistido" } else { "" });
        r.sem_captura = false;
        r.cap_ja_funcionou = false;
        r.cap_failed.clear();
        r.app_recusada = false;
        if r.active {
            set_active(false); // fecha todas as capturas; o reload abre de novo
        }
    }
    /// O erro é de dispositivo gráfico caído: D2DERR_RECREATE_TARGET (8899000C), DXGI_ERROR_DEVICE_REMOVED (887A0005),
    /// DXGI_ERROR_DEVICE_RESET (887A0007)
    pub fn dispositivo_caido(code: u32) -> bool {
        matches!(code, 0x8899_000C | 0x887A_0005 | 0x887A_0007)
    }
    /// a montagem falhou com o dispositivo caído (o código do erro); o poll refaz o dispositivo quando ela termina
    static CAIU: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    fn perdido(r: &Rg) -> bool {
        r.d3d.as_ref().map(|d| unsafe { d.GetDeviceRemovedReason() }.is_err()).unwrap_or(false)
    }
    /// O dispositivo do vidro real caiu (driver reiniciado depois de um jogo, troca de placa num notebook híbrido ao
    /// ligar/desligar da tomada, TDR). Antes: o dispositivo só era criado uma vez, todo EndDraw da montagem falhava com
    /// 8899000C, nenhuma janela era capturada e as peças (widgets, Dock, barra) ficavam com o último fundo desenhado,
    /// manchado, até reiniciar o Shell. Aqui: desliga o vidro real, joga fora tudo o que era do dispositivo morto
    /// (texturas, D2D, as capturas, as superfícies das peças) e liga de novo, o que recria tudo num dispositivo vivo.
    /// No máximo uma vez a cada 2 s; se o dispositivo novo também não sobe, fica o vidro fosco até o próximo
    /// backdrop::reload (Ajustes, modo leve, modo jogo) tentar de novo.
    fn recriar_dispositivo(code: u32) {
        static ULTIMA: AtomicU64 = AtomicU64::new(0);
        let agora = tick64();
        let antes = ULTIMA.load(Ordering::Relaxed);
        if antes != 0 && agora.wrapping_sub(antes) < 2000 {
            return;
        }
        ULTIMA.store(agora, Ordering::Relaxed);
        let r = rg();
        let motivo = r.d3d.as_ref().and_then(|d| unsafe { d.GetDeviceRemovedReason() }.err()).map(|e| e.code().0 as u32).unwrap_or(0);
        log!("vidro real: dispositivo gráfico caído ({code:08X}, motivo {motivo:08X}); recriando");
        let (estava, aquecia) = (r.active, r.aquecendo);
        set_active(false); // fecha as capturas (os pools são do dispositivo morto) e as peças voltam ao fosco
        gpu::reiniciar();
        r.ok = false;
        r.tried = false;
        r.d3d = None;
        r.ctx = None;
        r.util = None;
        r.gfx = None;
        r.tex = None;
        r.screen = None;
        r.target = None;
        solta_sobre();
        r.w_falhou.clear();
        r.noise = None;
        r.maps.clear();
        r.specs.clear();
        r.noise_brush = None;
        r.fx.clear();
        r.fx_dc = None;
        r.papel = None;
        r.papel_key = 0;
        r.papel_cache.clear();
        r.papel_scratch = None;
        r.cap_failed.clear();
        *WDEV.lock().unwrap() = None;
        for e in st().entries.values_mut() {
            // feitas no CompositionGraphicsDevice do D2D morto
            e.surf = None;
            e.surf_brush = None;
            e.surf_w = 0;
            e.surf_h = 0;
            e.rg_gen = 0;
            e.ws_glass_cache.clear();
        }
        if estava {
            r.aquecendo = aquecia; // ainda aquecendo: o poll chama o reload quando os quadros chegarem
            set_active(true); // init() refaz o dispositivo; as peças passam para o vidro novo
            if r.active {
                ALL_DIRTY.store(true, Ordering::SeqCst);
                CAP_DIRTY.store(true, Ordering::SeqCst);
                post_frame(0);
            }
        }
    }
    /// issue #522: logo depois de ligar o PC a captura às vezes ainda não responde, o vidro real desistia para a sessão
    /// inteira e ficava o fosco. Agora desiste por um tempo e tenta de novo (20, 40 e 60 s; depois fica o fosco)
    fn desistir(r: &mut Rg) {
        if r.sem_captura {
            return;
        }
        r.sem_captura = true;
        static TENTATIVAS: AtomicI32 = AtomicI32::new(0);
        let n = TENTATIVAS.fetch_add(1, Ordering::Relaxed);
        if n < 3 {
            log!("vidro real: a captura não respondeu; fica o fosco e tento de novo em {} s ({}ª vez)", 20 * (n + 1), n + 1);
            unsafe {
                SetTimer(None, 0, 20000 * (n as u32 + 1), Some(tentar_de_novo));
            }
        } else {
            log!("vidro real: a captura não respondeu de novo; fica o fosco nesta sessão");
        }
    }
    unsafe extern "system" fn tentar_de_novo(_: HWND, _: u32, id: usize, _: u32) {
        let _ = KillTimer(None, id);
        let r = rg();
        if !r.sem_captura {
            return;
        }
        log!("vidro real: tentando a captura de novo");
        r.sem_captura = false;
        r.cap_failed.clear();
        r.app_recusada = false;
        r.sem_caps_at = 0;
        r.vazio_at = 0;
        super::reload();
    }
    /// quantas janelas de cima ficam capturadas mesmo sem aparecer atrás do vidro (issue #549: cada captura guarda dois
    /// quadros do tamanho da janela, ~40 MB numa janela maximizada em 3440x1440; eram 6, ~150 MB só delas)
    const SEMPRE: usize = 3;
    pub fn set_sem_ritmo(v: bool) {
        SEM_RITMO.store(v, Ordering::Relaxed);
    }

    fn tick() -> u32 {
        unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() }
    }
    fn tick64() -> u64 {
        unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount64() }
    }
    fn cloaked(h: HWND) -> bool {
        let mut c = 0u32;
        unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut c as *mut _ as *mut _, 4).is_ok() && c != 0 }
    }
    fn bounds(h: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe {
            if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
                let _ = GetWindowRect(h, &mut r);
            }
        }
        r
    }
    /// where the glass of this window is on the screen: the window, or the part of it in use (`set_usada`)
    fn area_usada(e: &Entry) -> RECT {
        let w = win_rect(e.hwnd);
        match e.usada {
            Some(u) => inter(&offset(u, w.left, w.top), &w).unwrap_or(w),
            None => w,
        }
    }
    fn win_rect(h: HWND) -> RECT {
        let mut r = RECT::default();
        unsafe {
            let _ = GetWindowRect(h, &mut r);
        }
        r
    }
    fn offset(r: RECT, dx: i32, dy: i32) -> RECT {
        RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
    }
    fn inter(a: &RECT, b: &RECT) -> Option<RECT> {
        let r = RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) };
        (r.left < r.right && r.top < r.bottom).then_some(r)
    }
    fn union(a: &RECT, b: &RECT) -> RECT {
        RECT { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
    }
    fn class_of(h: HWND) -> String {
        shell::class_name(h)
    }
    /// o atraso do vidro: do quadro novo de uma janela de trás (aviso da captura) até o fundo montado e as peças
    /// redesenhadas (ms; o compositor ainda leva o quadro seguinte para mostrar)
    static QUADRO_EM: AtomicU64 = AtomicU64::new(0);
    static ATRASO_SOMA_US: AtomicU64 = AtomicU64::new(0);
    static ATRASO_N: AtomicU64 = AtomicU64::new(0);
    static ATRASO_MAX_US: AtomicU64 = AtomicU64::new(0);
    fn post_frame(w: usize) {
        let (frame, refresh, cap) = frame_kind_flags(w);
        if frame {
            FRAME_DIRTY.store(true, Ordering::SeqCst);
        }
        if refresh {
            REFRESH_DIRTY.store(true, Ordering::SeqCst);
        }
        if cap {
            CAP_DIRTY.store(true, Ordering::SeqCst);
        }
        let _ = QUADRO_EM.compare_exchange(0, crate::anim::now().to_bits(), Ordering::SeqCst, Ordering::Relaxed);
        let mw = MSG_WND.load(Ordering::Relaxed);
        if mw != 0 && !POSTED.swap(true, Ordering::SeqCst) {
            unsafe {
                let _ = PostMessageW(HWND(mw as *mut _), WM_RG_FRAME, WPARAM(w), LPARAM(0));
            }
        }
    }

    /// o vidro real não esconde mais as janelas do Shell da captura (o fundo é montado pelas outras): tudo aparece nas
    /// gravações. Só confere as janelas desta thread (mexer em janela de outra thread poderia travar)
    fn apply_affinity() {
        unsafe extern "system" fn cb(h: HWND, p: LPARAM) -> BOOL {
            let mut pid = 0u32;
            let tid = GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != p.0 as u32 || tid != comum::windows::Win32::System::Threading::GetCurrentThreadId() {
                return TRUE;
            }
            if class_of(h) == "SequoiaMesa" || class_of(h) == "WacOSCantosTela" {
                return TRUE; // os cantos da tela ficam mesmo fora das capturas
            }
            let mut cur = 0u32;
            if GetWindowDisplayAffinity(h, &mut cur).is_ok() && cur != 0 && SetWindowDisplayAffinity(h, WINDOW_DISPLAY_AFFINITY(0)).is_err() {
                log!("vidro real: não deu para mostrar {} na captura", class_of(h));
            }
            TRUE
        }
        unsafe {
            let _ = EnumWindows(Some(cb), LPARAM(GetCurrentProcessId() as isize));
        }
    }

    unsafe extern "system" fn msg_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let r = rg();
        if m == reg_msg("ShellVidroFoto") {
            dump(); // diagnóstico: grava o fundo montado e cada janela em bin\vidro-*.bmp
            return LRESULT(1);
        }
        if m == reg_msg("ShellVidroFoto") {
            // diagnóstico: salva o fundo montado do vidro (o que as peças leem) em vidro-fundo.bmp, ao lado do log
            return LRESULT(foto_fundo() as isize);
        }
        if m == reg_msg("ShellVidroMesaPreta") {
            // teste do issue #31: a mesa capturada preta
            r.finge_mesa_preta = w.0 != 0;
            ALL_DIRTY.store(true, Ordering::SeqCst);
            CAP_DIRTY.store(true, Ordering::SeqCst);
            return LRESULT(1);
        }
        if m == WM_DISPLAYCHANGE {
            conferir_tela();
        }
        if m == WM_RG_ANDOU {
            ui::frame_ack(h, WM_RG_ANDOU);
            alcanca();
            return LRESULT(0);
        }
        if m == WM_RG_FRAME {
            // quadro novo, ou janela apareceu/sumiu/mudou de ordem: monta o fundo já (até 60 por segundo)
            POSTED.store(false, Ordering::SeqCst);
            static LAST: Global<f64> = Global::new(0.0);
            // só o papel de parede animado mudando: 30 por segundo
            let so_papel = w.0 == FRAME_CONTENT && !CAP_DIRTY.load(Ordering::SeqCst) && !REFRESH_DIRTY.load(Ordering::SeqCst) && !ST_NON_DESK.load(Ordering::SeqCst);
            if w.0 == FRAME_CONTENT && !so_papel {
                PEDIDOS.fetch_add(1, Ordering::Relaxed);
            }
            // issue #490: na bateria, até 30 montagens por segundo
            let gap = if so_papel { papel_gap() } else { janela_gap(crate::leve::economia()) };
            if crate::anim::now() - *LAST.get() >= gap {
                *LAST.get() = crate::anim::now();
                POLL_SO_PAPEL.store(so_papel, Ordering::SeqCst);
                ST_NON_DESK.store(false, Ordering::SeqCst);
                let refresh = REFRESH_DIRTY.swap(false, Ordering::SeqCst);
                poll(refresh);
            } else {
                SetTimer(h, T_RG + 1, if so_papel { papel_gap() as u32 } else { passo_ms() }, None); // cedo demais: monta no próximo tique
            }
            return LRESULT(0);
        }
        if m == WM_TIMER && w.0 == T_RG + 1 {
            let _ = KillTimer(h, T_RG + 1);
            let refresh = REFRESH_DIRTY.swap(false, Ordering::SeqCst);
            let so = !CAP_DIRTY.load(Ordering::SeqCst) && !refresh && !ST_NON_DESK.load(Ordering::SeqCst);
            POLL_SO_PAPEL.store(so, Ordering::SeqCst);
            ST_NON_DESK.store(false, Ordering::SeqCst);
            poll(refresh);
            let cap = CAP_DIRTY.load(Ordering::SeqCst) || REFRESH_DIRTY.load(Ordering::SeqCst);
            if FRAME_DIRTY.load(Ordering::SeqCst) || cap {
                let lento = so && !cap;
                // ritmo sob carga: o poll já marcou este temporizador para quando a próxima montagem puder sair
                if cap || lento || !LIMITADO.load(Ordering::Relaxed) {
                    SetTimer(h, T_RG + 1, if lento { papel_gap() as u32 } else { passo_ms() }, None);
                }
            }
            return LRESULT(0);
        }
        if m == WM_TIMER && w.0 == T_RG {
            if r.busy {
                return LRESULT(0);
            }
            // o dispositivo caiu sem nenhuma montagem para falhar (mesa parada): confere 4x por segundo
            if r.active && perdido(r) {
                recriar_dispositivo(0);
                return LRESULT(0);
            }
            // rede de segurança: janelas que se moveram sem aviso; janelas novas do Shell
            if r.sem_captura && r.active {
                log!("vidro real: nenhuma janela pôde ser capturada (fundo preto); voltando ao vidro fosco até o Shell reiniciar");
                STYLE.get().real = false;
                set_active(false);
                return LRESULT(0);
            }
            r.tick += 1;
            if r.tick % 4 == 0 {
                avalia_ritmo(); // ~1 s
            }
            if r.tick % 8 == 0 {
                apply_affinity(); // ~2 s
            }
            if r.tick % 40 == 0 {
                // a cada 10 s: o que o vidro fez (diagnóstico de CPU)
                let by: String = std::mem::take(&mut *ST_FRAME_BY.lock().unwrap()).iter().map(|(k, v)| format!("{k}={v} ")).collect();
                let nm = ST_COMPOSES.swap(0, Ordering::SeqCst);
                log!(
                    "vidro real: 10 s: {} quadros (atrás das peças: {by}; {} ignorados, mudança longe do vidro), {nm} montagens (média {:.2} ms, máx {:.1} ms), {} redesenhos de peça; capturas: {}; {} quadros de janelas fora do vidro",
                    ST_FRAMES.swap(0, Ordering::SeqCst),
                    ST_SKIPPED.swap(0, Ordering::SeqCst),
                    if nm > 0 { r.ms_soma / nm as f64 } else { 0.0 },
                    r.ms_max,
                    ST_REDRAWS.swap(0, Ordering::SeqCst),
                    ritmos(),
                    ST_FORA.swap(0, Ordering::SeqCst)
                );
                r.ms_soma = 0.0;
                r.ms_max = 0.0;
                let (gn, gus) = (gpu::N.swap(0, Ordering::Relaxed), gpu::US.swap(0, Ordering::Relaxed));
                if gn > 0 {
                    log!("vidro GPU: 10 s: {gn} peças pelo shader (média {:.2} ms de CPU cada)", gus as f64 / 1000.0 / gn as f64);
                }
                let an = ATRASO_N.swap(0, Ordering::Relaxed);
                if an > 0 {
                    log!(
                        "vidro real: 10 s: atraso do quadro da janela de trás até o vidro pronto: média {:.1} ms, máx {:.1} ms (+1 quadro do compositor)",
                        ATRASO_SOMA_US.swap(0, Ordering::Relaxed) as f64 / 1000.0 / an as f64,
                        ATRASO_MAX_US.swap(0, Ordering::Relaxed) as f64 / 1000.0
                    );
                }
                let (dt_, ap, tt) = (crate::dock::VIDRO_TROCAS.swap(0, Ordering::Relaxed), super::APLICADOS.swap(0, Ordering::Relaxed), super::TROCAS_TAMANHO.swap(0, Ordering::Relaxed));
                if dt_ + ap + tt > 0 {
                    log!("vidro real: 10 s: janela do vidro do Dock mudou {dt_} vezes; material refeito {ap} vezes, só o tamanho {tt}");
                }
                let rit = comum::liquido::ritmo();
                if !rit.is_empty() {
                    let lista: Vec<String> = rit.iter().take(6).map(|(nome, n, fps, pior)| format!("{nome} ×{n} {fps:.0} q/s (pior {pior:.1} ms)")).collect();
                    log!("liquido: 10 s: molas por animação, as mais lentas primeiro: {}", lista.join("; "));
                }
                let (ln, lf, lus) = (LIQ_N.swap(0, Ordering::Relaxed), LIQ_FALHA.swap(0, Ordering::Relaxed), LIQ_US.swap(0, Ordering::Relaxed));
                if ln + lf > 0 {
                    let motivo = comum::liquido_gpu::erro();
                    log!(
                        "liquido: 10 s: {ln} peças pelo shader do rust-glass (média {:.2} ms de CPU), {lf} no vidro de sempre{}",
                        if ln > 0 { lus as f64 / 1000.0 / ln as f64 } else { 0.0 },
                        if lf > 0 { format!(" (motivo: {})", if motivo.is_empty() { "sem a tela montada".to_string() } else { motivo }) } else { String::new() }
                    );
                }
                if r.tick % 240 == 0 {
                    let (n, mb) = capturas_mb();
                    log!("vidro real: {n} capturas segurando ~{mb:.0} MB");
                }
            }
            poll(true); // a lista de janelas, 4 vezes/s
            let hs: Vec<isize> = st().entries.iter().filter(|(_, e)| (e.real || e.real_fora) && IsWindowVisible(e.hwnd).as_bool()).map(|(k, _)| *k).collect();
            for k in hs {
                if let Some(e) = st().entries.get_mut(&k) {
                    // issue #538: a peça passou para outro monitor (ou voltou): fosco lá, vidro real aqui
                    if trocou_monitor(e) {
                        // o apply inteiro, não só o use_: com várias peças o fosco é recortado peça a peça
                        // (pecas_sem_real). Só o use_ deixava o fosco da janela inteira visível no 2º monitor, um
                        // retângulo desfocado do tamanho máximo do Spotlight em volta da caixa (Discord, builds 68/69;
                        // GitLab "Second blur behind spotlight box"); e na volta, as peças de fosco por cima do vidro real
                        let _ = apply(e);
                        continue;
                    }
                    if e.real && win_rect(e.hwnd) != e.last_rect {
                        redraw(e);
                    }
                }
            }
            return LRESULT(0);
        }
        if m == reg_msg("ShellCapturaVisivel") {
            return LRESULT(1); // a Captura de Tela avisa antes da foto; as peças já aparecem sempre
        }
        DefWindowProcW(h, m, w, l)
    }

    /// ms between glass redraws while a glass window moves: once per monitor refresh (the 0.8 leaves room for a mouse
    /// message that comes a little early); at most 60 a second in light mode or when saving power
    fn passo_andando(periodo: f64, leve: bool) -> f64 {
        let p = periodo.clamp(2.0, 42.0);
        0.8 * if leve { p.max(1000.0 / 60.0) } else { p }
    }
    /// the window of this glass moved (drag, spring): redraw now, in the same frame as the move. Too early for the next
    /// monitor refresh: the frame clock catches up, so the last position is never left behind
    pub(super) fn andou(h: HWND) {
        let r = rg();
        if !r.active || r.busy || r.screen.is_none() {
            return;
        }
        let Some(e) = entry(h) else { return };
        if !e.real || e.surf.is_none() || !unsafe { IsWindowVisible(h).as_bool() } || win_rect(h) == e.last_rect {
            return;
        }
        let passo = passo_andando(crate::desempenho::periodo_ms(), crate::leve::ativo() || crate::leve::economia());
        if crate::anim::now() - e.andou_em >= passo {
            segue(e);
        } else {
            ui::frame_clock(r.msg_wnd, WM_RG_ANDOU, true);
        }
    }
    /// redraws the glass where its window is now; true if it did
    fn segue(e: &mut Entry) -> bool {
        e.andou_em = crate::anim::now();
        if composed(e.hwnd) {
            redraw(e);
        } else if !covered_by_fullscreen(e.hwnd) {
            // it left the part of the background that is ready: build that again (it redraws the glass over it). Only the
            // glass moved, so the window list is not read again, as redraw() would
            CAP_DIRTY.store(true, Ordering::SeqCst);
            ALL_DIRTY.store(true, Ordering::SeqCst);
            poll(false);
        }
        win_rect(e.hwnd) == e.last_rect
    }
    /// frame clock tick: the glass that moved after its last redraw. Nothing left to follow: the clock stops
    fn alcanca() {
        let atrasados: Vec<isize> = st().entries.iter().filter(|(_, e)| e.real && e.surf.is_some() && win_rect(e.hwnd) != e.last_rect && unsafe { IsWindowVisible(e.hwnd).as_bool() }).map(|(k, _)| *k).collect();
        let mut algum = false;
        for k in atrasados {
            if let Some(e) = st().entries.get_mut(&k) {
                algum |= segue(e);
            }
        }
        if !algum {
            ui::frame_clock(rg().msg_wnd, WM_RG_ANDOU, false);
        }
    }
    #[cfg(test)]
    mod andou_tests {
        use super::*;
        #[test]
        fn one_redraw_per_monitor_refresh() {
            for hz in [60.0, 144.0, 240.0] {
                let p = 1000.0 / hz;
                let passo = passo_andando(p, false);
                assert!(passo < p && passo > p / 2.0, "{hz} Hz: {passo}");
            }
            assert!(passo_andando(1000.0 / 240.0, true) > 13.0); // light mode: about 60 a second
        }
        #[test]
        fn only_plain_moves() {
            assert!(so_andou(SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE));
            assert!(!so_andou(SWP_NOMOVE | SWP_NOSIZE));
            assert!(!so_andou(SWP_NOZORDER));
            assert!(!so_andou(SWP_NOSIZE | SWP_SHOWWINDOW));
        }
    }

    /// o próximo tique da montagem: 16 ms; na bateria, 33 (issue #490)
    fn passo_ms() -> u32 {
        if crate::leve::economia() {
            33
        } else {
            16
        }
    }
    fn ritmos() -> String {
        let (mut cheio, mut dez, mut quatro) = (0, 0, 0);
        for c in &rg().caps {
            match c.ritmo.load(Ordering::Relaxed) {
                0 => cheio += 1,
                100 => dez += 1,
                _ => quatro += 1,
            }
        }
        format!("{cheio} cheio, {dez} a 10/s, {quatro} a 4/s")
    }
    fn capturas_mb() -> (usize, f64) {
        let caps = &rg().caps;
        let mb = caps.iter().map(|c| {
            let s = *c.size.lock().unwrap();
            2.0 * s.Width as f64 * s.Height as f64 * 4.0 / (1024.0 * 1024.0)
        });
        (caps.len(), mb.sum())
    }

    /// abre a captura de uma janela (numa thread MTA; cada uma leva ~8 ms conversando com o DWM)
    fn start_cap(h: HWND) -> Option<Arc<WinCap>> {
        let cl = class_of(h);
        let mesa = cl == "SequoiaMesa" || cl == "Progman" || cl == "WorkerW" || crate::papel_din::e_classe(&cl);
        let wdev = WDEV.lock().unwrap().as_ref()?.0.clone();
        let r = (|| -> Result<Arc<WinCap>> {
            let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(h)? };
            let size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&wdev, FMT, 2, size)?;
            let session = pool.CreateCaptureSession(&item)?;
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false); // sem a borda amarela de captura
            let _ = session.SetDirtyRegionMode(GraphicsCaptureDirtyRegionMode::ReportOnly); // 24H2+: o que mudou em cada quadro
            let c = Arc::new(WinCap {
                h: h.0 as isize,
                m: Mutex::new(CapIn::default()),
                size: Mutex::new(size),
                rect: Mutex::new(RECT::default()),
                relevant: AtomicBool::new(!e_widget(&cl)),
                fresh: AtomicBool::new(true),
                mesa,
                preto: AtomicI32::new(-1),
                ritmo: AtomicI32::new(0),
                ritmo_na_fila: AtomicBool::new(false),
                toque_at: AtomicU64::new(tick64()),
                uso: Arc::new(Mutex::new(())),
            });
            let wk: Weak<WinCap> = Arc::downgrade(&c); // quadro atrasado depois de fechar não encontra nada
            pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |pl, _| {
                let Some(c) = wk.upgrade() else { return Ok(()) };
                // fechando (ou fechada): não mexe mais na sessão nem no pool (ver WinCap::uso)
                let uso = c.uso.clone();
                let _uso = match uso.try_lock() {
                    Ok(g) => g,
                    Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
                    Err(std::sync::TryLockError::WouldBlock) => return Ok(()),
                };
                let Some(pl) = pl.as_ref() else { return Ok(()) };
                let Ok(f) = pl.TryGetNextFrame() else { return Ok(()) };
                let cs = f.ContentSize().unwrap_or_default();
                let dirty = f.DirtyRegions().ok();
                let old = c.m.lock().unwrap().frame.replace(f);
                if let Some(o) = old {
                    let _ = o.Close(); // devolve o buffer
                }
                {
                    let mut sz = c.size.lock().unwrap();
                    if cs.Width != sz.Width || cs.Height != sz.Height {
                        // a janela mudou de tamanho
                        *sz = cs;
                        if let Some(d) = WDEV.lock().unwrap().as_ref() {
                            let _ = pl.Recreate(&d.0, FMT, 2, cs);
                        }
                    }
                }
                // Quantos quadros desta janela o DWM entrega (24H2+, MinUpdateInterval): mudando perto de uma peça, ritmo
                // cheio; 1 s seguido mudando só longe dela, 10 por segundo; fora de trás de qualquer peça, 4 por segundo
                let ritmo = |ms: i32| {
                    let ms = if SEM_RITMO.load(Ordering::Relaxed) { 0 } else { ms };
                    if ms == c.ritmo.load(Ordering::Relaxed) {
                        return;
                    }
                    let s = c.m.lock().unwrap().session.clone(); // a chamada fica fora da trava
                    if let Some(s) = s {
                        let _ = s.SetMinUpdateInterval(TimeSpan { Duration: ms as i64 * 10_000 });
                        c.ritmo.store(ms, Ordering::Relaxed);
                    }
                };
                let agora = tick64();
                let relevant = c.relevant.load(Ordering::Relaxed);
                if !relevant {
                    ritmo(250);
                    ST_FORA.fetch_add(1, Ordering::Relaxed);
                }
                ST_FRAMES.fetch_add(1, Ordering::Relaxed);
                if relevant {
                    // a parte que mudou passa atrás de alguma peça? (sem a informação: assume que sim)
                    let mut touches = true;
                    if let Some(dr) = dirty {
                        if dr.Size().unwrap_or(0) > 0 {
                            let hw = HWND(c.h as *mut _);
                            let mut wr = win_rect(hw);
                            if cs.Width != wr.right - wr.left || cs.Height != wr.bottom - wr.top {
                                wr = bounds(hw);
                            }
                            let m = *MON.lock().unwrap();
                            let (ox, oy) = (wr.left - m.left, wr.top - m.top);
                            let areas = AREAS_SNAP.lock().unwrap();
                            touches = areas.is_empty(); // ainda sem montagem: não sabe as áreas, monta
                            'fora: for i in 0..dr.Size().unwrap_or(0) {
                                let Ok(r) = dr.GetAt(i) else { continue };
                                let d = RECT { left: ox + r.X, top: oy + r.Y, right: ox + r.X + r.Width, bottom: oy + r.Y + r.Height };
                                for a in areas.iter() {
                                    if inter(&d, a).is_some() {
                                        touches = true;
                                        break 'fora;
                                    }
                                }
                            }
                        }
                    }
                    if touches {
                        c.toque_at.store(agora, Ordering::Relaxed);
                    }
                    ritmo(if agora - c.toque_at.load(Ordering::Relaxed) < 1000 { if crate::leve::economia() { 33 } else { 0 } } else { 100 });
                    if !touches {
                        ST_SKIPPED.fetch_add(1, Ordering::Relaxed);
                        return Ok(()); // o quadro fica guardado (a próxima montagem já usa o mais novo)
                    }
                }
                c.fresh.store(true, Ordering::Relaxed);
                if relevant {
                    let cl = class_of(HWND(c.h as *mut _));
                    // o papel dinâmico próprio (papel_din.rs) é papel de parede: entra no ritmo de "papel animado"
                    if cl != "Progman" && cl != "WorkerW" && cl != "SequoiaMesa" && !crate::papel_din::e_classe(&cl) {
                        ST_NON_DESK.store(true, Ordering::Relaxed);
                    } else {
                        ST_DESK_EXPLORER.store(cl != "SequoiaMesa", Ordering::Relaxed);
                    }
                    let mut by = ST_FRAME_BY.lock().unwrap();
                    match by.iter_mut().find(|(k, _)| *k == cl) {
                        Some(x) => x.1 += 1,
                        None => by.push((cl, 1)),
                    }
                    drop(by);
                    post_frame(1);
                }
                Ok(())
            }))?;
            session.StartCapture()?;
            {
                let mut m = c.m.lock().unwrap();
                m.session = Some(session);
                m.pool = Some(pool);
            }
            Ok(c)
        })();
        r.ok()
    }
    fn stop_caps() {
        for c in rg().caps.drain(..) {
            c.close();
        }
        for (c, _) in rg().w_caps.drain(..) {
            c.close();
        }
        solta_sobre();
    }
    fn solta_sobre() {
        let r = rg();
        (r.sobre_tex, r.sobre_screen, r.sobre_target) = (None, None, None);
        r.sobre.clear();
        r.sobre_gen += 1;
    }

    /// Margem da montagem em volta de uma janela de vidro: o que as peças dela leem fora de si (desfoque 3σ + a lente)
    fn margin_for(e: &Entry, r: &RECT) -> i32 {
        let px = unsafe { GetDpiForWindow(e.hwnd) } as f32 / 96.0;
        let px = if px <= 0.0 { 1.0 } else { px };
        let mut hh = ((r.right - r.left).min(r.bottom - r.top)) as f32;
        if !e.pieces.is_empty() {
            hh = e.pieces.iter().map(|p| (p.r.right - p.r.left).min(p.r.bottom - p.r.top)).fold(0.0, f32::max);
        }
        let s = current();
        let k = s.refraction.clamp(0.0, 1.0);
        let dmax = (hh * 0.8).min(60.0 * px) * (0.4 + k);
        let sigma = piece_sigma(s.tint_k, e.piece_frost, px, s.frosted);
        ((3.0 * sigma + dmax + 4.0).ceil() as i32).clamp(8, COMPOSE_MARGIN)
    }
    const COMPOSE_MARGIN: i32 = 64;
    /// Peça escondida atrás de um app em tela cheia (YouTube/F11/jogo): cada quadro do vídeo remontava o vidro dela
    fn covered_by_fullscreen(piece: HWND) -> bool {
        static POR_PECA: Global<Vec<(u32, isize, isize, bool)>> = Global::new(Vec::new());
        let todas = POR_PECA.get();
        unsafe {
            let fg = GetForegroundWindow();
            if let Some(c) = todas.iter().find(|c| c.2 == piece.0 as isize) {
                if tick().wrapping_sub(c.0) < 100 && fg.0 as isize == c.1 {
                    return c.3;
                }
            }
            todas.retain(|c| c.2 != piece.0 as isize && tick().wrapping_sub(c.0) < 5000);
            todas.push((tick(), fg.0 as isize, piece.0 as isize, false));
            let c = todas.last_mut().unwrap();
            if fg.0.is_null() || fg == piece || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() || cloaked(fg) {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            if pid == GetCurrentProcessId() {
                return false; // janela do próprio Shell: o vidro é dela
            }
            let top = |h: HWND| GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            if top(piece) && !top(fg) {
                return false;
            }
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
                return false;
            }
            let r = win_rect(fg);
            let m = mi.rcMonitor;
            if r.left > m.left || r.top > m.top || r.right < m.right || r.bottom < m.bottom {
                return false;
            }
            let pr = win_rect(piece);
            if inter(&pr, &m) != Some(pr) {
                return false; // a peça sai do monitor do app
            }
            let mut w = GetWindow(piece, GW_HWNDPREV).unwrap_or_default();
            while !w.0.is_null() {
                if w == fg {
                    c.3 = true; // o app está acima
                    break;
                }
                w = GetWindow(w, GW_HWNDPREV).unwrap_or_default();
            }
            c.3
        }
    }
    // Só durante a montagem síncrona do menu. As outras janelas escondidas continuam fora da captura.
    struct MenuFrame {
        area: RECT,
        missing: bool,
        has_base: bool,
        ready: bool,
    }
    impl MenuFrame {
        fn new(wr: RECT, screen: RECT) -> Option<Self> {
            // A peça ainda não existe: reserva também a margem máxima do desfoque e da refração.
            let m = COMPOSE_MARGIN;
            let padded = RECT { left: wr.left - m, top: wr.top - m, right: wr.right + m, bottom: wr.bottom + m };
            Some(Self { area: inter(&padded, &screen)?, missing: false, has_base: false, ready: false })
        }
        fn missing_layer(&mut self, rect: RECT) {
            self.missing |= inter(&self.area, &rect).is_some();
        }
        fn layer(&mut self, rect: RECT, width: i32, height: i32) {
            if width != rect.right - rect.left || height != rect.bottom - rect.top {
                self.missing_layer(rect); // a janela mudou de tamanho e o quadro ainda é o anterior
            } else {
                self.has_base |= inside(&self.area, &[rect]);
            }
        }
        fn finish(&mut self, dirty: &[RECT], ok: bool) {
            self.ready = ok && self.has_base && !self.missing && inside(&self.area, dirty);
        }
    }

    pub(super) fn prepare_menu(h: HWND) -> bool {
        if rg().busy {
            return false;
        }
        conferir_tela();
        if !no_monitor(h) {
            return true; // use_ já escolhe o fosco nos outros monitores
        }
        let r = rg();
        let wr = offset(win_rect(h), -r.mon.left, -r.mon.top);
        let all = RECT { left: 0, top: 0, right: r.tex_w as i32, bottom: r.tex_h as i32 };
        let Some(mut menu) = MenuFrame::new(wr, all) else { return false };
        // Mesmo retângulo de um menu anterior não garante que a textura ainda esteja atual.
        poll_with_menu(true, Some(&mut menu));
        menu.ready
    }

    #[cfg(test)]
    mod menu_tests {
        use super::*;

        const SCREEN: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        const POPUP: RECT = RECT { left: 40, top: 28, right: 320, bottom: 240 };

        #[test]
        fn first_frame_needs_the_clipped_blur_margin_and_a_successful_draw() {
            let mut m = MenuFrame::new(POPUP, SCREEN).unwrap();
            assert_eq!(m.area, RECT { left: 0, top: 0, right: 320 + COMPOSE_MARGIN, bottom: 240 + COMPOSE_MARGIN });
            m.finish(&[SCREEN], true);
            assert!(!m.ready); // só a limpeza preta
            m.has_base = true;
            m.finish(&[POPUP], true);
            assert!(!m.ready); // sem margem
            m.finish(&[SCREEN], false);
            assert!(!m.ready); // EndDraw falhou
            m.finish(&[SCREEN], true);
            assert!(m.ready);
        }

        #[test]
        fn a_frame_from_before_a_resize_cannot_cover_the_new_window() {
            let mut m = MenuFrame::new(POPUP, SCREEN).unwrap();
            m.layer(SCREEN, 1920, 1080);
            m.layer(POPUP, 160, 120);
            m.finish(&[SCREEN], true);
            assert!(!m.ready);
        }

        #[test]
        fn only_missing_layers_behind_the_menu_or_its_margin_block_the_frame() {
            let mut m = MenuFrame::new(POPUP, SCREEN).unwrap();
            m.has_base = true;
            m.missing_layer(RECT { left: 900, ..SCREEN });
            m.finish(&[SCREEN], true);
            assert!(m.ready);
            m.missing_layer(RECT { left: POPUP.right, ..SCREEN });
            m.finish(&[SCREEN], true);
            assert!(!m.ready); // o papel de parede não substitui o quadro em falta
        }
    }

    /// Área do fundo que as peças usam (coordenadas da tela principal): cada janela de vidro mais a margem
    /// áreas (tela) onde uma peça escondida vai aparecer de novo: o Dock com ocultação guarda aqui onde ele surge, e as
    /// janelas atrás dele seguem capturadas. Antes, com o Dock escondido, a captura da janela da frente fechava e, ao
    /// subir, o vidro mostrava o papel de parede até a captura nova chegar (Discord, 16/12)
    static MANTER: Mutex<Vec<(isize, RECT)>> = Mutex::new(Vec::new());
    pub fn manter_area(dono: isize, r: Option<RECT>) {
        let mut m = MANTER.lock().unwrap();
        let antes = m.iter().find(|(d, _)| *d == dono).map(|(_, r)| *r);
        m.retain(|(d, _)| *d != dono);
        if let Some(r) = r {
            m.push((dono, r));
        }
        if antes != r {
            drop(m);
            CAP_DIRTY.store(true, Ordering::SeqCst);
            post_frame(0);
        }
    }
    /// Alt+Tab (o atraso do vidro, 18/12): a área de uma peça que vai aparecer AGORA, montada antes de ela aparecer. A
    /// montagem só cobre as peças à mostra, e o seletor desenha o vidro antes de se mostrar: o primeiro quadro dele lia a
    /// parte do fundo montada da última vez que esteve aberto (a janela da frente de antes) e só o próximo evento
    /// (um quadro de janela, o temporizador) remontava ali. Com isto o vidro já sai com o fundo de agora.
    static ABRINDO: Mutex<Option<RECT>> = Mutex::new(None);
    /// monta já o fundo de `area` (tela, px) como se a peça já estivesse à mostra, e põe as janelas atrás dela no ritmo
    /// cheio. Chamar logo antes de desenhar o vidro de uma peça que vai aparecer (seletor::show)
    pub fn montar_area_agora(area: RECT) {
        let r = rg();
        if !r.active || !r.ok || r.busy {
            return;
        }
        let t0 = crate::anim::now();
        let a = offset(area, -r.mon.left, -r.mon.top);
        for c in &r.caps {
            if inter(&offset(bounds(c.hwnd()), -r.mon.left, -r.mon.top), &a).is_some() {
                c.ritmo_cheio();
            }
        }
        *ABRINDO.lock().unwrap() = Some(area);
        CAP_DIRTY.store(true, Ordering::SeqCst);
        ALL_DIRTY.store(true, Ordering::SeqCst);
        poll(true);
        *ABRINDO.lock().unwrap() = None;
        static LOGS: AtomicI32 = AtomicI32::new(0);
        if LOGS.fetch_add(1, Ordering::Relaxed) < 5 {
            log!("vidro real: fundo montado antes de abrir em {:.1} ms", crate::anim::now() - t0);
        }
    }
    /// as áreas das peças e as reservadas (só para escolher o que fica capturado: a montagem do fundo continua só onde
    /// há peça à mostra, e quando a peça aparece a montagem já acha os quadros guardados)
    fn areas_captura(menu: Option<&MenuFrame>) -> Vec<RECT> {
        let r_ = rg();
        let all = RECT { left: 0, top: 0, right: r_.tex_w as i32, bottom: r_.tex_h as i32 };
        let mut v = glass_areas(menu);
        for (_, a) in MANTER.lock().unwrap().iter() {
            if let Some(a) = inter(&offset(*a, -r_.mon.left, -r_.mon.top), &all) {
                v.push(a);
            }
        }
        v
    }
    fn glass_areas(menu: Option<&MenuFrame>) -> Vec<RECT> {
        let r_ = rg();
        let all = RECT { left: 0, top: 0, right: r_.tex_w as i32, bottom: r_.tex_h as i32 };
        let mut v: Vec<RECT> = menu.into_iter().map(|m| m.area).collect();
        if let Some(a) = *ABRINDO.lock().unwrap() {
            // a peça que vai aparecer agora (montar_area_agora)
            if let Some(a) = inter(&offset(a, -r_.mon.left, -r_.mon.top), &all) {
                v.push(a);
            }
        }
        for e in st().entries.values() {
            if !(e.real || r_.aquecendo) || !unsafe { IsWindowVisible(e.hwnd).as_bool() } || covered_by_fullscreen(e.hwnd) {
                continue;
            }
            let r = offset(area_usada(e), -r_.mon.left, -r_.mon.top);
            let mg = margin_for(e, &r);
            let r = RECT { left: r.left - mg, top: r.top - mg, right: r.right + mg, bottom: r.bottom + mg };
            let Some(r) = inter(&r, &all) else { continue };
            let r = com_folga(r, &r_.composed, &all);
            match v.iter_mut().find(|o| inter(o, &r).is_some()) {
                Some(o) => *o = union(o, &r), // sobrepostas viram uma só
                None => v.push(r),
            }
        }
        v
    }
    /// Peça que cresce a cada quadro (o Dock ampliando, a Central/Spotlight abrindo): sair alguns px da área montada
    /// remontava o fundo inteiro na thread da interface (10-18 ms) a cada poucos quadros, e o vidro e o Dock davam
    /// trancos ao passar o mouse e tirar. Ao sair da área, monta com folga em volta; enquanto ela cabe numa área já
    /// montada não muito maior, fica com essa área (não encolhe e cresce de novo a cada quadro).
    fn com_folga(r: RECT, composed: &[RECT], all: &RECT) -> RECT {
        let area = |a: &RECT| ((a.right - a.left).max(0) as i64) * ((a.bottom - a.top).max(0) as i64);
        if let Some(c) = composed.iter().find(|c| inter(&r, c) == Some(r)) {
            return if area(c) * 2 <= area(&r) * 5 { *c } else { r };
        }
        let hx = ((r.right - r.left) / 4).clamp(16, 256);
        let hy = ((r.bottom - r.top) / 4).clamp(16, 128);
        let g = RECT { left: r.left - hx, top: r.top - hy, right: r.right + hx, bottom: r.bottom + hy };
        inter(&g, all).unwrap_or(r)
    }
    fn inside(r: &RECT, areas: &[RECT]) -> bool {
        areas.iter().any(|a| inter(r, a) == Some(*r))
    }
    /// o fundo atrás desta janela já foi montado (e nada novo está pendente)?
    pub(super) fn pronto(h: HWND) -> bool {
        !rg().busy && rg().ok && !CAP_DIRTY.load(Ordering::SeqCst) && composed(h)
    }
    /// a peça está numa parte do fundo que já foi montada?
    fn composed(h: HWND) -> bool {
        let r_ = rg();
        let all = RECT { left: 0, top: 0, right: r_.tex_w as i32, bottom: r_.tex_h as i32 };
        let area = st().entries.get(&(h.0 as isize)).map(area_usada).unwrap_or_else(|| win_rect(h));
        match inter(&offset(area, -r_.mon.left, -r_.mon.top), &all) {
            None => true,
            Some(r) => inside(&r, &r_.composed),
        }
    }

    /// Quais janelas estão na tela agora (de cima para baixo, as 10 primeiras, mesmo cobertas), não só as que estão
    /// atrás das peças; capturas novas abrem numa thread
    fn refresh_windows(mut menu: Option<&mut MenuFrame>) {
        let r = rg();
        {
            // sem captura nenhuma por 3 s: também desiste (com o papel de parede por baixo, espera um app de verdade recusar)
            if !r.caps.is_empty() || r.cap_failed.is_empty() || (r.papel.is_some() && !r.app_recusada) {
                r.sem_caps_at = 0;
            } else if r.sem_caps_at == 0 {
                r.sem_caps_at = tick();
            } else if tick().wrapping_sub(r.sem_caps_at) > 3000 && !r.cap_ja_funcionou {
                desistir(r);
            }
        }
        let got: Vec<(isize, Option<Arc<WinCap>>)> = std::mem::take(&mut *READY.lock().unwrap());
        for (h, c) in &got {
            r.pending.retain(|x| x != h);
            if c.is_none() {
                let cl = class_of(HWND(*h as *mut _));
                if !r.cap_failed.contains_key(h) {
                    log!("vidro real: captura recusada para {cl}");
                }
                // a mesa (o papel de parede) é o fundo de quase tudo: sem ela o vidro fica preto onde não há janela atrás
                if !["SequoiaMesa", "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&cl.as_str()) {
                    r.app_recusada = true;
                }
                if !r.cap_ja_funcionou && r.papel.is_none() && ["SequoiaMesa", "Progman", "WorkerW"].contains(&cl.as_str()) {
                    desistir(r);
                }
                r.cap_failed.insert(*h, tick());
            }
        }
        let mut want: Vec<isize> = Vec::new();
        let any_glass = menu.is_some() || !MANTER.lock().unwrap().is_empty() || st().entries.values().any(|e| (e.real || r.aquecendo) && unsafe { IsWindowVisible(e.hwnd).as_bool() });
        if any_glass {
            // As SEMPRE de cima ficam sempre (o Alt+Tab traz uma delas e o vidro já tem o quadro); das outras, só as que
            // aparecem atrás de alguma peça de vidro (não cobertas ali pelas janelas opacas de cima)
            struct Cx {
                out: Vec<isize>,
                me: u32,
                covered: HRGN,
                tmp: HRGN,
                after_mesa: bool,
                areas: Vec<RECT>,
                mon: RECT,
            }
            unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
                let cx = &mut *(lp.0 as *mut Cx);
                if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || cloaked(h) {
                    return TRUE;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                // papel de parede animado (Lively...): a nossa mesa fica transparente e o papel é uma janela dentro da
                // mesa do Windows (Progman), logo abaixo: o vidro pega as duas
                if cx.after_mesa {
                    let c = class_of(h);
                    // ou o papel dinâmico próprio (papel_din.rs), logo abaixo da mesa
                    if c == "Progman" || c == "WorkerW" || crate::papel_din::e_classe(&c) {
                        cx.out.push(h.0 as isize);
                        return FALSE;
                    }
                    return TRUE;
                }
                let mut mesa = false;
                if pid == cx.me {
                    // do Shell só a mesa (papel de parede); o resto é o próprio vidro
                    if class_of(h) != "SequoiaMesa" {
                        return TRUE;
                    }
                    mesa = true;
                }
                if cx.out.len() >= 10 && !mesa {
                    return TRUE; // cheio: só falta a mesa
                }
                // camadas transparentes por cima de tudo (sombras de janelas, o overlay da NVIDIA): não são conteúdo
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
                if is_ignored_overlay_exstyle(ex) {
                    return TRUE;
                }
                let r = bounds(h);
                if r.right - r.left < 2 || r.bottom - r.top < 2 || inter(&r, &cx.mon).is_none() {
                    return TRUE;
                }
                // menu nativo (#32768): o que trocamos pelo do Mac fica invisível (alfa 0) ou fora da tela, e o Windows
                // recusa a captura dele. Entrava na lista atrás do nosso menu, a captura recusada marcava app_recusada e
                // a montagem da abertura não ficava pronta: o menu caía no fosco (o painel enorme, 18/12)
                if !mesa && class_of(h) == "#32768" {
                    return TRUE;
                }
                if !mesa && cx.out.len() >= SEMPRE {
                    // além das de cima: só se alguma parte dela aparece atrás de uma peça
                    let b = offset(r, -cx.mon.left, -cx.mon.top);
                    let mut aparece = false;
                    for a in &cx.areas {
                        let Some(y) = inter(&b, a) else { continue };
                        let y = offset(y, cx.mon.left, cx.mon.top);
                        let _ = SetRectRgn(cx.tmp, y.left, y.top, y.right, y.bottom);
                        if CombineRgn(cx.tmp, cx.tmp, cx.covered, RGN_DIFF) != NULLREGION {
                            aparece = true;
                            break;
                        }
                    }
                    if !aparece {
                        return TRUE;
                    }
                }
                if ex & WS_EX_LAYERED.0 == 0 {
                    // opaca: cobre as de baixo
                    let _ = SetRectRgn(cx.tmp, r.left, r.top, r.right, r.bottom);
                    CombineRgn(cx.covered, cx.covered, cx.tmp, RGN_OR);
                }
                cx.out.push(h.0 as isize);
                if mesa && ex & WS_EX_LAYERED.0 != 0 {
                    cx.after_mesa = true; // mesa transparente: falta o fundo dela
                    return TRUE;
                }
                BOOL::from(!mesa) // a mesa é a última
            }
            unsafe {
                let mut cx = Cx { out: Vec::new(), me: GetCurrentProcessId(), covered: CreateRectRgn(0, 0, 0, 0), tmp: CreateRectRgn(0, 0, 0, 0), after_mesa: false, areas: areas_captura(menu.as_deref()), mon: r.mon };
                let _ = EnumWindows(Some(cb), LPARAM(&mut cx as *mut _ as isize));
                let _ = DeleteObject(cx.covered);
                let _ = DeleteObject(cx.tmp);
                want = cx.out;
            }
            want.reverse();
            // Mostrar Mesa: as janelas estacionadas fora da tela seguem capturadas (não entram na montagem, estão longe das
            // peças); antes a captura fechava e, ao voltar para uma janela (Alt+Tab na mesa), o vidro mostrava o papel de
            // parede até a captura nova chegar (Discord, 16/12)
            let estacionadas: Vec<isize> = r.caps.iter().map(|c| c.h).filter(|h| !want.contains(h) && crate::revelar::parked(HWND(*h as *mut _))).collect();
            for h in estacionadas.into_iter().rev() {
                want.insert(0, h);
            }
        }
        let mut changed = false;
        let mut next: Vec<Arc<WinCap>> = Vec::new();
        let mut to_start: Vec<isize> = Vec::new();
        for h in &want {
            let mut c = r.caps.iter().find(|o| o.h == *h).cloned();
            if c.is_none() {
                if let Some((_, Some(gc))) = got.iter().find(|(gh, gc)| gh == h && gc.is_some()) {
                    c = Some(gc.clone());
                    changed = true;
                }
            }
            let Some(c) = c else {
                if let Some(m) = &mut menu {
                    m.missing_layer(offset(bounds(HWND(*h as *mut _)), -r.mon.left, -r.mon.top));
                }
                let failed_recently = r.cap_failed.get(h).is_some_and(|t| tick().wrapping_sub(*t) < 5000);
                if !failed_recently && !r.pending.contains(h) {
                    r.pending.push(*h);
                    to_start.push(*h);
                }
                continue;
            };
            if win_rect(c.hwnd()) != *c.rect.lock().unwrap() {
                changed = true; // mexeu (sem quadro novo: o conteúdo é o mesmo)
            }
            next.push(c);
        }
        for (_, gc) in &got {
            if let Some(gc) = gc {
                if !next.iter().any(|n| Arc::ptr_eq(n, gc)) {
                    gc.close(); // não precisa mais
                }
            }
        }
        for o in &r.caps {
            if !next.iter().any(|n| Arc::ptr_eq(n, o)) {
                o.close();
                changed = true;
            }
        }
        if !changed {
            changed = next.len() != r.caps.len() || next.iter().zip(&r.caps).any(|(a, b)| !Arc::ptr_eq(a, b));
        }
        r.caps = next;
        if changed {
            CAP_DIRTY.store(true, Ordering::SeqCst);
            ALL_DIRTY.store(true, Ordering::SeqCst);
        }
        if r.cap_failed.len() > 256 {
            r.cap_failed.clear();
        }
        if !to_start.is_empty() {
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                for h in to_start {
                    let c = start_cap(HWND(h as *mut _));
                    READY.lock().unwrap().push((h, c));
                    post_frame(0);
                }
                unsafe { CoUninitialize() };
            });
        }
    }

    /// Issue #31: o fundo começa pela imagem do papel de parede que a mesa já tem (em vez de preto)
    fn papel_atual() {
        let r = rg();
        let mut is_settled = true;
        if let Some((id, tela, settled)) = crate::mesa::papel_identity() {
            is_settled = settled;
            r.papel_tela = tela;
            if id == r.papel_key && r.papel.is_some() {
                return;
            }
            if settled {
                if let Some(pos) = r.papel_cache.iter().position(|(k, _, _)| *k == id) {
                    let item = r.papel_cache.remove(pos);
                    let bm = item.2.clone();
                    r.papel_cache.push(item);
                    r.papel = Some(bm);
                    r.papel_key = id;
                    ALL_DIRTY.store(true, Ordering::SeqCst);
                    return;
                }
            }
        }
        let mut key = r.papel_key;
        match crate::mesa::papel(&mut key) {
            None => {
                r.papel = None;
                r.papel_key = 0;
            }
            Some((tela, novo)) => {
                r.papel_tela = tela;
                if key == r.papel_key && r.papel.is_some() {
                    return;
                }
                let Some((w, h, px)) = novo else { return };
                let era_vazio = r.papel.is_none();
                let (wu, hu) = (w as u32, h as u32);
                if !is_settled {
                    if let Some((sw, sh, bm)) = r.papel_scratch.as_ref() {
                        if *sw == wu && *sh == hu {
                            if unsafe { bm.CopyFromMemory(None, px.as_ptr() as *const _, wu * 4) }.is_ok() {
                                r.papel = Some(bm.clone());
                                r.papel_key = key;
                                ALL_DIRTY.store(true, Ordering::SeqCst);
                                return;
                            }
                        }
                    }
                }
                r.papel = None;
                let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: std::mem::ManuallyDrop::new(None) };
                let b = unsafe { r.util.as_ref().unwrap().CreateBitmap(D2D_SIZE_U { width: wu, height: hu }, Some(px.as_ptr() as *const _), wu * 4, &bp) };
                match b {
                    Ok(b) => {
                        if is_settled {
                            r.papel_cache.retain(|(k, _, _)| *k != key);
                            r.papel_cache.push((key, tela, b.clone()));
                            while r.papel_cache.len() > PAPEL_CACHE_MAX {
                                r.papel_cache.remove(0);
                            }
                        } else {
                            r.papel_scratch = Some((wu, hu, b.clone()));
                        }
                        r.papel = Some(b);
                        r.papel_key = key;
                        ALL_DIRTY.store(true, Ordering::SeqCst); // monta de novo com ele
                        if era_vazio {
                            log!("vidro real: papel de parede da mesa por baixo do fundo ({w}x{h})");
                        }
                    }
                    Err(_) => r.papel_key = 0,
                }
            }
        }
    }
    /// diagnóstico (mensagem ShellVidroFoto): a tela montada inteira em vidro-fundo.bmp, na pasta do log
    unsafe fn foto_fundo() -> bool {
        let r = rg();
        let (Some(d3d), Some(ctx), Some(t)) = (&r.d3d, &r.ctx, &r.tex) else {
            log!("vidro real: foto do fundo sem tela montada");
            return false;
        };
        let mut d = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut d);
        let s = D3D11_TEXTURE2D_DESC { Width: d.Width, Height: d.Height, MipLevels: 1, ArraySize: 1, Format: d.Format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
        let mut st_: Option<ID3D11Texture2D> = None;
        if d3d.CreateTexture2D(&s, None, Some(&mut st_)).is_err() {
            return false;
        }
        let Some(st_) = st_ else { return false };
        ctx.CopyResource(&st_, t);
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        if ctx.Map(&st_, 0, D3D11_MAP_READ, 0, Some(&mut m)).is_err() {
            return false;
        }
        let (w, h) = (d.Width as usize, d.Height as usize);
        let mut out = Vec::with_capacity(54 + w * h * 4);
        let tam = (54 + w * h * 4) as u32;
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&tam.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
        out.extend_from_slice(&(w as i32).to_le_bytes());
        out.extend_from_slice(&(-(h as i32)).to_le_bytes());
        out.extend_from_slice(&[1, 0, 32, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&((w * h * 4) as u32).to_le_bytes());
        out.extend_from_slice(&[0u8; 16]);
        for y in 0..h {
            let linha = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), w * 4);
            out.extend_from_slice(linha);
        }
        ctx.Unmap(&st_, 0);
        let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
        let ok = std::fs::write(dir.join("vidro-fundo.bmp"), &out).is_ok();
        log!("vidro real: foto do fundo {}x{} formato {} gravada={ok}; papel={} chave={:X}; capturas: {}", w, h, d.Format.0, r.papel.is_some(), r.papel_key, r.caps.iter().map(|c| format!("{}{}", class_of(c.hwnd()), if c.mesa { "(mesa)" } else { "" })).collect::<Vec<_>>().join(", "));
        ok
    }
    /// 9 pontos do quadro da mesa (cópia mínima para a CPU): todos quase pretos = a captura veio preta
    unsafe fn quadro_preto(t: &ID3D11Texture2D, w: u32, h: u32) -> bool {
        let r = rg();
        let (Some(d3d), Some(ctx)) = (&r.d3d, &r.ctx) else { return false };
        if w < 8 || h < 8 {
            return false;
        }
        let mut d = D3D11_TEXTURE2D_DESC::default();
        t.GetDesc(&mut d);
        let s = D3D11_TEXTURE2D_DESC { Width: 9, Height: 1, MipLevels: 1, ArraySize: 1, Format: d.Format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
        let mut st_: Option<ID3D11Texture2D> = None;
        if d3d.CreateTexture2D(&s, None, Some(&mut st_)).is_err() {
            return false;
        }
        let Some(st_) = st_ else { return false };
        for i in 0..9u32 {
            let (x, y) = (w * (1 + i % 3 * 2) / 6, h * (1 + i / 3 * 2) / 6);
            let b = D3D11_BOX { left: x, top: y, front: 0, right: x + 1, bottom: y + 1, back: 1 };
            ctx.CopySubresourceRegion(&st_, 0, i, 0, 0, t, 0, Some(&b));
        }
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        if ctx.Map(&st_, 0, D3D11_MAP_READ, 0, Some(&mut m)).is_err() {
            return false;
        }
        let p = std::slice::from_raw_parts(m.pData as *const u8, 36);
        let preto = (0..9).all(|i| p[i * 4] < 6 && p[i * 4 + 1] < 6 && p[i * 4 + 2] < 6);
        ctx.Unmap(&st_, 0);
        preto
    }

    /// Monta o fundo em tex: o papel de parede, a mesa e as janelas na ordem (só na área das peças)
    /// muda a cada montagem do fundo (e quando a tela montada é recriada): o desenho de uma peça só muda com ela
    static MONTAGEM: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    /// A tela montada tem o tamanho do monitor principal de quando o vidro ligou. Logo depois de ligar o PC o Windows às
    /// vezes ainda está em 1024x768 (antes do driver da placa); quando a tela vira 3440x1440 a montagem ficava pequena e o
    /// vidro sumia até reiniciar o Shell. Monitor mudou: refaz a tela montada no tamanho novo
    fn conferir_tela() {
        let r = rg();
        if !r.ok {
            return;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe {
            if !GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi).as_bool() {
                return;
            }
        }
        let m = mi.rcMonitor;
        if (m.left, m.top, m.right, m.bottom) == (r.mon.left, r.mon.top, r.mon.right, r.mon.bottom) {
            return;
        }
        log!("vidro real: a tela mudou ({}x{} -> {}x{}), refazendo a montagem", r.tex_w, r.tex_h, m.right - m.left, m.bottom - m.top);
        r.ok = false;
        r.tried = false;
        r.screen = None;
        r.target = None;
        r.tex = None;
        solta_sobre();
        if init() {
            ALL_DIRTY.store(true, Ordering::SeqCst);
            CAP_DIRTY.store(true, Ordering::SeqCst);
        }
    }
    fn compose(mut menu: Option<&mut MenuFrame>) {
        conferir_tela();
        let r = rg();
        let (Some(target), Some(util)) = (r.target.clone(), r.util.clone()) else { return };
        let areas = glass_areas(menu.as_deref());
        r.composed = areas.clone();
        *AREAS_SNAP.lock().unwrap() = areas.clone();
        let mon = r.mon;
        for c in &r.caps {
            // quem está atrás de alguma peça: só o quadro novo dessas monta o fundo de novo
            let b = offset(bounds(c.hwnd()), -mon.left, -mon.top);
            let atras = areas.iter().any(|a| inter(&b, a).is_some());
            if atras && !c.relevant.swap(atras, Ordering::Relaxed) {
                c.ritmo_cheio(); // the glass came over this window: its frames come at the full rate, not 4 a second
            }
            c.relevant.store(atras, Ordering::Relaxed);
        }
        if areas.is_empty() {
            return;
        }
        let toca = |c: &WinCap, area: &RECT| inter(&offset(bounds(c.hwnd()), -mon.left, -mon.top), area).is_some();
        if menu.is_none() && !ALL_DIRTY.load(Ordering::SeqCst) {
            // só quadros novos de janelas longe das peças: nada a montar
            let any = r.caps.iter().any(|c| c.fresh.load(Ordering::Relaxed) && areas.iter().any(|a| toca(c, a)));
            if !any {
                for c in &r.caps {
                    c.fresh.store(false, Ordering::Relaxed);
                }
                r.last_dirty.clear();
                return;
            }
        }
        MONTAGEM.fetch_add(1, Ordering::SeqCst);
        let caps = r.caps.clone();
        let locks: Vec<_> = caps.iter().map(|c| c.m.lock().unwrap()).collect(); // os quadros não são trocados até o fim
        papel_atual();
        let mut keep = 0usize;
        let all = ALL_DIRTY.swap(false, Ordering::SeqCst);
        r.last_dirty.clear();
        let hr = unsafe {
            util.SetTarget(&target);
            util.BeginDraw();
            util.SetTransform(&mat::ident());
            for area in &areas {
                let mut frame_check = menu.as_deref_mut().filter(|m| inside(&m.area, &[*area]));
                if !all && frame_check.is_none() && !caps.iter().any(|c| c.fresh.load(Ordering::Relaxed) && toca(c, area)) {
                    continue; // só quadro novo: esta área só se alguma janela atrás dela mudou
                }
                r.last_dirty.push(*area);
                util.PushAxisAlignedClip(&rf(area.left as f32, area.top as f32, area.right as f32, area.bottom as f32), D2D1_ANTIALIAS_MODE_ALIASED);
                util.Clear(Some(&col(0.0, 0.0, 0.0, 1.0)));
                if let Some(p) = &r.papel {
                    let sz = p.GetPixelSize();
                    if let Some(m) = &mut frame_check {
                        let left = r.papel_tela.left - mon.left;
                        let top = r.papel_tela.top - mon.top;
                        m.has_base = inside(&m.area, &[RECT { left, top, right: left + sz.width as i32, bottom: top + sz.height as i32 }]);
                    }
                    let (x, y) = ((r.papel_tela.left - mon.left) as f32, (r.papel_tela.top - mon.top) as f32);
                    util.DrawBitmap(p, Some(&rf(x, y, x + sz.width as f32, y + sz.height as f32)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
                }
                for (i, c) in caps.iter().enumerate() {
                    let Some(frame) = locks[i].frame.as_ref() else {
                        if let Some(m) = &mut frame_check {
                            m.missing_layer(offset(bounds(c.hwnd()), -mon.left, -mon.top));
                        }
                        continue;
                    };
                    if !toca(c, area) {
                        *c.rect.lock().unwrap() = win_rect(c.hwnd()); // janela fora da área das peças
                        continue;
                    }
                    let res = (|| -> Result<()> {
                        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                        let sf: IDXGISurface = access.GetInterface()?;
                        let cs = frame.ContentSize()?;
                        if c.mesa && r.papel.is_some() {
                            // a mesa: confere o quadro novo uma vez; todo preto, fica o papel de parede
                            if c.fresh.load(Ordering::Relaxed) || c.preto.load(Ordering::Relaxed) < 0 {
                                let antes = c.preto.load(Ordering::Relaxed);
                                let p = sf.cast::<ID3D11Texture2D>().map(|t| quadro_preto(&t, cs.Width as u32, cs.Height as u32) as i32).unwrap_or(0);
                                c.preto.store(p, Ordering::Relaxed);
                                if p != antes && p == 1 {
                                    log!("vidro real: a captura de {} veio preta; vale o papel de parede", class_of(c.hwnd()));
                                }
                            }
                            if c.preto.load(Ordering::Relaxed) == 1 || r.finge_mesa_preta {
                                *c.rect.lock().unwrap() = bounds(c.hwnd());
                                return Ok(());
                            }
                        }
                        let bp = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: std::mem::ManuallyDrop::new(None) };
                        let bmp = util.CreateBitmapFromDxgiSurface(&sf, Some(&bp))?;
                        let wr = win_rect(c.hwnd());
                        // o quadro é a janela inteira, ou só a parte visível (sem a borda invisível)
                        let at = if cs.Width != wr.right - wr.left || cs.Height != wr.bottom - wr.top { bounds(c.hwnd()) } else { wr };
                        let (x, y) = ((at.left - mon.left) as f32, (at.top - mon.top) as f32);
                        util.DrawBitmap(&bmp, Some(&rf(x, y, x + cs.Width as f32, y + cs.Height as f32)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&rf(0.0, 0.0, cs.Width as f32, cs.Height as f32)), None);
                        if let Some(m) = &mut frame_check {
                            m.layer(offset(at, -mon.left, -mon.top), cs.Width, cs.Height);
                        }
                        keep += 1;
                        *c.rect.lock().unwrap() = wr;
                        Ok(())
                    })();
                    if res.is_err() {
                        if let Some(m) = &mut frame_check {
                            m.missing_layer(offset(bounds(c.hwnd()), -mon.left, -mon.top));
                        }
                    }
                }
                util.PopAxisAlignedClip();
            }
            for c in &caps {
                c.fresh.store(false, Ordering::Relaxed);
            }
            let hr = util.EndDraw(None, None);
            util.SetTarget(None);
            hr
        };
        drop(locks);
        r.sobre_gen += !r.last_dirty.is_empty() as u64;
        if let Some(m) = menu {
            m.finish(&r.last_dirty, hr.is_ok());
        }
        {
            // nenhuma janela entregou quadro (captura recusada: VM, área remota, política): o fundo ficaria PRETO. Depois
            // de 3 s assim, o vidro real desiste e volta o fosco (só se a captura NUNCA funcionou)
            if keep > 0 {
                r.vazio_at = 0;
                r.cap_ja_funcionou = true;
            } else if r.papel.is_some() && !r.app_recusada {
                r.vazio_at = 0; // o papel de parede está por baixo: o fundo não é preto (issue #52)
            } else if r.vazio_at == 0 {
                r.vazio_at = tick();
            } else if tick().wrapping_sub(r.vazio_at) > 3000 && !r.cap_ja_funcionou {
                desistir(r);
            }
        }
        let code = hr.as_ref().err().map(|e| e.code().0 as u32).unwrap_or(0);
        if dispositivo_caido(code) || (code != 0 && perdido(r)) {
            CAIU.store(code, Ordering::SeqCst); // refeito no fim do poll, fora da montagem
            return;
        }
        if r.caps.len() as i64 != r.last_n || hr.is_err() {
            r.last_n = r.caps.len() as i64;
            log!("vidro real: fundo com {} janelas ({keep} com quadro, desenho {code:08X})", r.last_n);
        }
    }

    /// janela da frente mudou, ou uma janela apareceu, sumiu, mudou de ordem ou de lugar: o fundo é montado já
    unsafe extern "system" fn on_win_change(_: HWINEVENTHOOK, ev: u32, h: HWND, obj: i32, child: i32, _: u32, _: u32) {
        if !rg().active || h.0.is_null() {
            return;
        }
        if ev != EVENT_SYSTEM_FOREGROUND && (obj != OBJID_WINDOW.0 || child != CHILDID_SELF as i32 || GetAncestor(h, GA_ROOT) != h) {
            return;
        }
        if ev == EVENT_SYSTEM_FOREGROUND {
            // a janela que veio para a frente (Alt+Tab, clique) se redesenha ativa: o quadro novo dela tem de chegar já,
            // não no ritmo de 4 ou 10 por segundo de quando estava longe das peças
            let raiz = GetAncestor(h, GA_ROOT);
            let raiz = if raiz.0.is_null() { h } else { raiz };
            if let Some(c) = rg().caps.iter().find(|c| c.h == raiz.0 as isize) {
                c.ritmo_cheio();
            }
        }
        // uma janela que está no fundo montado sumiu (escondida para a animação de fechar, fechada): ela não manda
        // quadro novo, e a montagem só refazia o fundo com um quadro novo de alguém. O último quadro dela ficava no
        // vidro (o reflexo da janela fechada nos widgets da mesa) até outra coisa mexer. Agora o fundo é refeito já
        if (ev == EVENT_OBJECT_HIDE || ev == EVENT_OBJECT_DESTROY) && rg().caps.iter().any(|c| c.h == h.0 as isize) {
            CAP_DIRTY.store(true, Ordering::SeqCst);
            ALL_DIRTY.store(true, Ordering::SeqCst);
        }
        if ev == EVENT_OBJECT_LOCATIONCHANGE {
            let mon = rg().mon;
            if let Some(c) = rg().caps.iter().find(|c| c.h == h.0 as isize) {
                let rect_changed = c.rect.try_lock().map(|prev| win_rect(h) != *prev).unwrap_or(true);
                if !location_change_needs_refresh(true, rect_changed, true, false, false, 0, None, &mon) {
                    return;
                }
            } else {
                let visible = IsWindowVisible(h).as_bool();
                let iconic = IsIconic(h).as_bool();
                let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
                if !location_change_needs_refresh(false, true, visible, iconic, false, ex, None, &mon) {
                    return;
                }
                if !location_change_needs_refresh(false, true, visible, iconic, cloaked(h), ex, Some(bounds(h)), &mon) {
                    return;
                }
            }
        }
        post_frame(FRAME_REFRESH);
    }

    /// Diagnóstico (mensagem ShellVidroFoto): o fundo montado em bin\vidro-fundo.bmp, cada janela em bin\vidro-N.bmp
    unsafe fn save_tex(src: &ID3D11Texture2D, w: u32, h: u32, path: &str) {
        let r = rg();
        let (Some(d3d), Some(ctx)) = (&r.d3d, &r.ctx) else { return };
        let mut d = D3D11_TEXTURE2D_DESC::default();
        src.GetDesc(&mut d);
        d.Usage = D3D11_USAGE_STAGING;
        d.BindFlags = 0;
        d.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        d.MiscFlags = 0;
        let mut st_: Option<ID3D11Texture2D> = None;
        if d3d.CreateTexture2D(&d, None, Some(&mut st_)).is_err() {
            return;
        }
        let Some(st_) = st_ else { return };
        ctx.CopyResource(&st_, src);
        let mut ms_ = D3D11_MAPPED_SUBRESOURCE::default();
        if ctx.Map(&st_, 0, D3D11_MAP_READ, 0, Some(&mut ms_)).is_err() {
            return;
        }
        let (w, h) = (w.min(d.Width), h.min(d.Height));
        let mut out: Vec<u8> = Vec::with_capacity(54 + (w * h * 4) as usize);
        let total = 54 + w * h * 4;
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&total.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(w as i32).to_le_bytes());
        out.extend_from_slice(&(-(h as i32)).to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&[0u8; 24]);
        for y in 0..h as usize {
            out.extend_from_slice(std::slice::from_raw_parts((ms_.pData as *const u8).add(y * ms_.RowPitch as usize), w as usize * 4));
        }
        ctx.Unmap(&st_, 0);
        let _ = std::fs::write(path, out);
    }
    fn dump() {
        let r = rg();
        let dir = shell::dir();
        unsafe {
            if let Some(t) = &r.tex {
                save_tex(t, r.tex_w, r.tex_h, &format!("{dir}\\vidro-fundo.bmp"));
            }
            if let Some(t) = &r.sobre_tex {
                save_tex(t, r.tex_w, r.tex_h, &format!("{dir}\\vidro-widgets.bmp"));
            }
            let mut lista = String::new();
            for (i, c) in r.caps.iter().enumerate() {
                let wr = win_rect(c.hwnd());
                let m = c.m.lock().unwrap();
                let (mut fw, mut fh) = (0, 0);
                if let Some(f) = &m.frame {
                    if let Ok(cs) = f.ContentSize() {
                        (fw, fh) = (cs.Width, cs.Height);
                    }
                    if let Ok(t) = f.Surface().and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>()).and_then(|a| a.GetInterface::<ID3D11Texture2D>()) {
                        save_tex(&t, fw as u32, fh as u32, &format!("{dir}\\vidro-{i}.bmp"));
                    }
                }
                lista += &format!("{i} {} {},{}-{},{} quadro {fw}x{fh}\n", class_of(c.hwnd()), wr.left, wr.top, wr.right, wr.bottom);
            }
            let _ = std::fs::write(format!("{dir}\\vidro-lista.txt"), lista);
        }
        log!("vidro real: diagnóstico gravado ({} janelas)", r.caps.len());
    }

    /// a texture the size of the screen: the one to draw from a shader, to read from D2D and to compose into
    unsafe fn nova_tela(d3d: &ID3D11Device, util: &ID2D1DeviceContext, w: u32, h: u32) -> Result<(ID3D11Texture2D, ID2D1Bitmap1, ID2D1Bitmap1)> {
        let nd = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            ..Default::default()
        };
        let mut tex: Option<ID3D11Texture2D> = None;
        d3d.CreateTexture2D(&nd, None, Some(&mut tex))?;
        let tex = tex.ok_or(Error::from(E_FAIL))?;
        let sf: IDXGISurface = tex.cast()?;
        let mk = |opt, alpha| D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: alpha }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: opt, colorContext: std::mem::ManuallyDrop::new(None) };
        let screen = util.CreateBitmapFromDxgiSurface(&sf, Some(&mk(D2D1_BITMAP_OPTIONS_NONE, D2D1_ALPHA_MODE_IGNORE)))?;
        let target = util.CreateBitmapFromDxgiSurface(&sf, Some(&mk(D2D1_BITMAP_OPTIONS_TARGET, D2D1_ALPHA_MODE_PREMULTIPLIED)))?;
        Ok((tex, screen, target))
    }
    // ---- the desktop widgets behind the other glass
    //
    // The widgets are Shell windows, so the composed screen (`tex`) leaves them out and Control Center or a menu over
    // them showed the wallpaper with no widgets. They can't just go into `tex`: the widgets are glass too and read it,
    // so each one would see itself behind itself, again and again (the saturated widgets of the first attempt). They go
    // into a second copy of the screen that only the glass that is not a widget reads.
    static READY_W: Mutex<Vec<(isize, Option<Arc<WinCap>>)>> = Mutex::new(Vec::new());
    fn e_widget(classe: &str) -> bool {
        classe == "ShellWidget" || classe == "ShellWidgetFundo"
    }
    /// does a piece of glass read the copy with the widgets? Not the widgets themselves, and only over one of them
    fn le_widgets(widget: bool, area: &RECT, widgets: &[RECT]) -> bool {
        !widget && widgets.iter().any(|w| inter(w, area).is_some())
    }
    fn quer_sobre(e: &Entry) -> bool {
        let r = rg();
        if r.w_caps.is_empty() {
            return false;
        }
        let area = offset(area_usada(e), -r.mon.left, -r.mon.top);
        let rects: Vec<RECT> = r.w_caps.iter().map(|(_, w)| *w).collect();
        le_widgets(false, &area, &rects) && le_widgets(e_widget(&class_of(e.hwnd)), &area, &rects)
    }
    /// is the drawing of a piece up to date with the widgets? `desenhado`: the `sobre_gen` it was drawn with (0 = without
    /// them). A widget can change with nothing else to compose, so the count of compositions alone does not tell
    fn widgets_em_dia(quer: bool, desenhado: u64, agora: u64) -> bool {
        desenhado == if quer { agora } else { 0 }
    }
    /// the widget windows on the screen, from top to bottom, and the windows of other apps above the lowest of them
    fn acha_widgets() -> (Vec<isize>, Vec<isize>) {
        struct Cx {
            me: u32,
            widgets: Vec<isize>,
            outras: Vec<isize>,
            acima: usize,
        }
        unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
            let cx = &mut *(lp.0 as *mut Cx);
            if !IsWindowVisible(h).as_bool() {
                return TRUE;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != cx.me {
                cx.outras.push(h.0 as isize);
                return TRUE;
            }
            let c = class_of(h);
            if e_widget(&c) {
                cx.widgets.push(h.0 as isize);
                cx.acima = cx.outras.len();
            }
            BOOL::from(c != "SequoiaMesa")
        }
        unsafe {
            let mut cx = Cx { me: GetCurrentProcessId(), widgets: Vec::new(), outras: Vec::new(), acima: 0 };
            let _ = EnumWindows(Some(cb), LPARAM(&mut cx as *mut _ as isize));
            cx.outras.truncate(cx.acima);
            (cx.widgets, cx.outras)
        }
    }
    /// keeps a capture of each widget, at 4 frames a second while no glass is over it, so it is ready when Control
    /// Center opens. On battery the capture only starts when some glass is over the widget
    fn refresh_widgets() {
        let r = rg();
        let got = std::mem::take(&mut *READY_W.lock().unwrap());
        for (h, c) in got {
            r.w_pend.retain(|x| *x != h);
            match c {
                Some(c) if !r.w_caps.iter().any(|(o, _)| o.h == h) => r.w_caps.push((c, RECT::default())),
                Some(c) => c.close(),
                None => {
                    r.w_falhou.insert(h, tick());
                }
            }
        }
        let (achadas, acima) = acha_widgets();
        let telas: Vec<RECT> = st()
            .entries
            .values()
            .filter(|e| e.real && unsafe { IsWindowVisible(e.hwnd).as_bool() } && !e_widget(&class_of(e.hwnd)))
            .map(|e| offset(area_usada(e), -r.mon.left, -r.mon.top))
            .collect();
        let all = RECT { left: 0, top: 0, right: r.tex_w as i32, bottom: r.tex_h as i32 };
        let economia = crate::leve::economia();
        let mut antes = std::mem::take(&mut r.w_caps);
        let mut mudou = acima != r.w_acima;
        r.w_acima = acima;
        let mut iniciar: Vec<isize> = Vec::new();
        for h in achadas {
            let rect = offset(win_rect(HWND(h as *mut _)), -r.mon.left, -r.mon.top);
            if inter(&rect, &all).is_none() {
                continue;
            }
            let coberta = telas.iter().any(|t| inter(t, &rect).is_some());
            if let Some(i) = antes.iter().position(|(c, _)| c.h == h) {
                let (c, velho) = antes.remove(i);
                mudou |= velho != rect;
                if coberta && !c.relevant.swap(true, Ordering::Relaxed) {
                    c.ritmo_cheio();
                    mudou = true;
                }
                c.relevant.store(coberta, Ordering::Relaxed);
                r.w_caps.push((c, rect));
            } else if (coberta || !economia) && !r.w_pend.contains(&h) && !r.w_falhou.get(&h).is_some_and(|t| tick().wrapping_sub(*t) < 30_000) {
                r.w_pend.push(h);
                iniciar.push(h);
            }
        }
        for (c, _) in antes {
            c.close(); // the widget was hidden or closed
            mudou = true;
        }
        if r.w_falhou.len() > 64 {
            r.w_falhou.clear();
        }
        if mudou {
            r.sobre_gen += 1;
            CAP_DIRTY.store(true, Ordering::SeqCst);
        }
        if !iniciar.is_empty() {
            std::thread::spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                for h in iniciar {
                    let c = start_cap(HWND(h as *mut _));
                    READY_W.lock().unwrap().push((h, c));
                    post_frame(0);
                }
                unsafe { CoUninitialize() };
            });
        }
    }
    /// a widget drew something since the last look: the copies made before are old
    fn colhe_widgets() {
        let r = rg();
        let mut novo = false;
        for (c, _) in &r.w_caps {
            novo |= c.fresh.swap(false, Ordering::Relaxed);
        }
        r.sobre_gen += novo as u64;
    }
    /// gets the copy with the widgets ready behind this piece. false = the piece reads the usual screen
    fn prepara_sobre(e: &mut Entry) -> bool {
        e.sobre_gen = 0;
        if !quer_sobre(e) {
            return false;
        }
        colhe_widgets();
        let r = rg();
        if r.sobre_de != r.sobre_gen || r.sobre.len() > 16 {
            r.sobre.clear();
            r.sobre_de = r.sobre_gen;
        }
        let all = RECT { left: 0, top: 0, right: r.tex_w as i32, bottom: r.tex_h as i32 };
        let a = offset(area_usada(e), -r.mon.left, -r.mon.top);
        let mg = margin_for(e, &a);
        let Some(a) = inter(&RECT { left: a.left - mg, top: a.top - mg, right: a.right + mg, bottom: a.bottom + mg }, &all) else { return false };
        if !inside(&a, &r.sobre) {
            let a = com_folga(a, &r.sobre, &all);
            if let Err(er) = unsafe { compose_sobre(a) } {
                static AVISOU: AtomicBool = AtomicBool::new(false);
                if !AVISOU.swap(true, Ordering::Relaxed) {
                    log!("vidro real: widgets atrás do vidro não montados ({:08X})", er.code().0 as u32);
                }
                return false;
            }
            r.sobre.push(a);
        }
        e.sobre_gen = r.sobre_gen;
        true
    }
    /// `area` of the copy: the composed screen, the widgets over it, and back on top of them the app windows that cover
    /// them (the widgets live on the desktop, below every app)
    unsafe fn compose_sobre(area: RECT) -> Result<()> {
        let r = rg();
        let falta = || Error::from(E_FAIL);
        if r.sobre_tex.is_none() {
            let (tex, screen, target) = nova_tela(r.d3d.as_ref().ok_or_else(falta)?, r.util.as_ref().ok_or_else(falta)?, r.tex_w, r.tex_h)?;
            (r.sobre_tex, r.sobre_screen, r.sobre_target) = (Some(tex), Some(screen), Some(target));
            log!("vidro real: {} janelas de widgets entram atrás do vidro que passa por cima delas", r.w_caps.len());
        }
        let util = r.util.clone().ok_or_else(falta)?;
        let tela = r.screen.clone().ok_or_else(falta)?;
        let alvo = r.sobre_target.clone().ok_or_else(falta)?;
        let f = |a: &RECT| rf(a.left as f32, a.top as f32, a.right as f32, a.bottom as f32);
        // each frame stays locked until EndDraw: the capture thread gives the old one back when a new one arrives
        let widgets: Vec<_> = r.w_caps.iter().rev().filter(|(_, w)| inter(w, &area).is_some()).map(|(c, w)| (c.m.lock().unwrap(), *w)).collect();
        let mut rects: Vec<RECT> = Vec::new();
        for (_, w) in &widgets {
            if !rects.contains(w) {
                rects.push(*w);
            }
        }
        let apps: Vec<_> = r
            .caps
            .iter()
            .filter(|c| !c.mesa && r.w_acima.contains(&c.h))
            .map(|c| (offset(bounds(c.hwnd()), -r.mon.left, -r.mon.top), c))
            .filter(|(b, _)| rects.iter().any(|w| inter(w, b).is_some()))
            .map(|(b, c)| (c.m.lock().unwrap(), offset(win_rect(c.hwnd()), -r.mon.left, -r.mon.top), b))
            .collect();
        util.SetTarget(&alvo);
        util.BeginDraw();
        util.SetTransform(&mat::ident());
        util.PushAxisAlignedClip(&f(&area), D2D1_ANTIALIAS_MODE_ALIASED);
        util.DrawBitmap(&tela, Some(&f(&area)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&f(&area)), None);
        for (m, w) in &widgets {
            let _ = desenha_quadro(&util, m, w, w);
        }
        for w in &rects {
            util.PushAxisAlignedClip(&f(w), D2D1_ANTIALIAS_MODE_ALIASED);
            for (m, janela, visivel) in &apps {
                let _ = desenha_quadro(&util, m, janela, visivel);
            }
            util.PopAxisAlignedClip();
        }
        util.PopAxisAlignedClip();
        let hr = util.EndDraw(None, None);
        util.SetTarget(None);
        hr
    }
    /// the last frame of a captured window at its place: the whole window, or only its visible part
    unsafe fn desenha_quadro(util: &ID2D1DeviceContext, m: &CapIn, janela: &RECT, visivel: &RECT) -> Result<()> {
        let Some(frame) = m.frame.as_ref() else { return Ok(()) };
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let sf: IDXGISurface = access.GetInterface()?;
        let cs = frame.ContentSize()?;
        let bp = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            colorContext: std::mem::ManuallyDrop::new(None),
        };
        let bmp = util.CreateBitmapFromDxgiSurface(&sf, Some(&bp))?;
        let at = if cs.Width != janela.right - janela.left || cs.Height != janela.bottom - janela.top { visivel } else { janela };
        let (x, y, w, h) = (at.left as f32, at.top as f32, cs.Width as f32, cs.Height as f32);
        util.DrawBitmap(&bmp, Some(&rf(x, y, x + w, y + h)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&rf(0.0, 0.0, w, h)), None);
        Ok(())
    }
    /// while it lives, the glass being drawn reads the copy with the widgets in place of the usual screen
    struct LeSobre(bool);
    impl LeSobre {
        fn novo(sim: bool) -> Self {
            if sim {
                Self::troca();
            }
            LeSobre(sim)
        }
        fn troca() {
            let r = rg();
            std::mem::swap(&mut r.tex, &mut r.sobre_tex);
            std::mem::swap(&mut r.screen, &mut r.sobre_screen);
        }
    }
    impl Drop for LeSobre {
        fn drop(&mut self) {
            if self.0 {
                Self::troca();
            }
        }
    }
    #[cfg(test)]
    mod widgets_tests {
        use super::*;
        const fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
            RECT { left, top, right, bottom }
        }
        /// a panel opened again over a widget that changed meanwhile is drawn again, and one away from them is not
        #[test]
        fn a_changed_widget_makes_the_drawing_old() {
            assert!(widgets_em_dia(true, 7, 7));
            assert!(!widgets_em_dia(true, 6, 7));
            assert!(!widgets_em_dia(true, 0, 7)); // drawn before it came over the widget
            assert!(widgets_em_dia(false, 0, 7));
            assert!(!widgets_em_dia(false, 7, 7)); // it left the widget
        }
        /// a widget never reads the copy it is in (it would see itself behind its own glass, more saturated each time)
        #[test]
        fn a_widget_never_sees_itself() {
            let widgets = [r(1540, 46, 1900, 216), r(1540, 232, 1710, 402)];
            for w in &widgets {
                assert!(!le_widgets(true, w, &widgets));
            }
            for c in ["ShellWidget", "ShellWidgetFundo"] {
                assert!(e_widget(c));
            }
            assert!(!e_widget("ShellCentral"));
        }
        #[test]
        fn only_glass_over_a_widget_reads_the_copy() {
            let widgets = [r(1540, 46, 1900, 216)];
            assert!(le_widgets(false, &r(1610, 40, 1906, 490), &widgets)); // Control Center
            assert!(!le_widgets(false, &r(0, 0, 1920, 30), &widgets)); // the menu bar above it
            assert!(!le_widgets(false, &r(500, 980, 1400, 1075), &widgets)); // the Dock
            assert!(!le_widgets(false, &r(1610, 40, 1906, 490), &[]));
        }
    }

    /// refresh: relê a lista de janelas (só quando algo abriu/fechou/mexeu)
    fn poll(refresh: bool) {
        poll_with_menu(refresh, None);
    }
    fn poll_with_menu(refresh: bool, mut menu: Option<&mut MenuFrame>) {
        let r = rg();
        if !r.hooks {
            r.hooks = true;
            unsafe {
                SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_win_change), 0, 0, WINEVENT_OUTOFCONTEXT);
                SetWinEventHook(EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER, None, Some(on_win_change), 0, 0, WINEVENT_OUTOFCONTEXT | shell::sem_proprio());
            }
            crate::jogo::gancho_posicao(on_win_change, WINEVENT_OUTOFCONTEXT | shell::sem_proprio()); // sai no modo jogo
        }
        if r.busy {
            if refresh {
                REFRESH_DIRTY.store(true, Ordering::SeqCst);
            } else {
                CAP_DIRTY.store(true, Ordering::SeqCst);
            }
            return;
        }
        r.busy = true;
        let t0 = crate::anim::now();
        if refresh {
            refresh_windows(menu.as_deref_mut());
            refresh_widgets();
            r.aquece_listou = true;
        }
        if r.aquecendo && r.aquece_listou {
            let sem_quadro = r.caps.iter().filter(|c| c.m.lock().unwrap().frame.is_none()).count();
            let ms = crate::anim::now() - r.aquece_em;
            if aquecido(r.pending.len(), sem_quadro, ms) {
                r.aquecendo = false;
                CAP_DIRTY.store(true, Ordering::SeqCst); // a montagem deste poll já sai com todos os quadros
                ALL_DIRTY.store(true, Ordering::SeqCst);
                log!("vidro real: fundo pronto em {ms:.0} ms ({} janelas, {sem_quadro} sem quadro)", r.caps.len());
                // agora as peças passam para o vidro real; o Dock parado refaz a margem da sombra
                shell::na_interface(Box::new(|| {
                    super::reload();
                    crate::dock::paint();
                }));
            }
        }
        // uma peça apareceu ou cresceu para fora da área montada
        if glass_areas(menu.as_deref()).iter().any(|a| !inside(a, &r.composed)) {
            CAP_DIRTY.store(true, Ordering::SeqCst);
            ALL_DIRTY.store(true, Ordering::SeqCst);
        }
        let cap_dirty = CAP_DIRTY.swap(false, Ordering::SeqCst);
        let so_papel = !cap_dirty && menu.is_none() && POLL_SO_PAPEL.load(Ordering::SeqCst);
        let limitado = !so_papel && LIMITADO.load(Ordering::Relaxed);
        let lim = if so_papel { papel_gap() - 1.0 } else if limitado { LIM_GAP - 1.0 } else { 15.0 };
        let frame_dirty = FRAME_DIRTY.load(Ordering::SeqCst);
        let passou = crate::anim::now() - r.last_frame_compose;
        let (go, quadro_de_janela) = should_compose_poll(cap_dirty, menu.is_some(), so_papel, frame_dirty, passou, lim);
        if !go && frame_dirty && limitado {
            // ritmo sob carga: o último quadro não fica para trás quando a janela parar de mudar
            unsafe {
                SetTimer(r.msg_wnd, T_RG + 1, (lim - passou).max(1.0) as u32, None);
            }
        }
        if go {
            let inicio_montagem = crate::anim::now();
            FRAME_DIRTY.store(false, Ordering::SeqCst);
            r.last_frame_compose = crate::anim::now();
            ST_COMPOSES.fetch_add(1, Ordering::Relaxed);
            crate::ui::diag::trecho("vidro real: montagem", || compose(menu));
            colhe_widgets();
            let mon = r.mon;
            let dirty = r.last_dirty.clone();
            let ks: Vec<isize> = st().entries.iter().filter(|(_, e)| e.real && unsafe { IsWindowVisible(e.hwnd).as_bool() }).map(|(k, _)| *k).collect();
            for k in ks {
                let Some(e) = st().entries.get_mut(&k) else { continue };
                let wr = offset(area_usada(e), -mon.left, -mon.top);
                // over a widget: the widget changed, came or went (the widgets themselves only follow the usual screen,
                // or each drawing of a widget would ask for the next one)
                let widget_mudou = !widgets_em_dia(quer_sobre(e), e.sobre_gen, r.sobre_gen);
                if widget_mudou || dirty.iter().any(|a| inter(&wr, a).is_some()) {
                    r.busy = false; // redraw pode pedir uma montagem nova: aqui não
                    r.busy = true;
                    redraw(e); // o fundo atrás desta peça mudou
                }
            }
            let ms_ = crate::anim::now() - t0;
            if quadro_de_janela {
                *SEG_MS.get() += crate::anim::now() - inicio_montagem;
                *SEG_N.get() += 1;
            }
            r.ms_soma += ms_;
            r.ms_max = r.ms_max.max(ms_);
            let q = QUADRO_EM.swap(0, Ordering::SeqCst);
            if q != 0 {
                let us = ((crate::anim::now() - f64::from_bits(q)).max(0.0) * 1000.0) as u64;
                ATRASO_SOMA_US.fetch_add(us, Ordering::Relaxed);
                ATRASO_N.fetch_add(1, Ordering::Relaxed);
                ATRASO_MAX_US.fetch_max(us, Ordering::Relaxed);
            }
            static SLOW: Global<i32> = Global::new(0);
            if ms_ > 12.0 && *SLOW.get() < 20 {
                *SLOW.get() += 1;
                log!("vidro real: montagem lenta, {ms_:.1} ms");
            }
            let gap = PAPEL_GAP.get();
            if !papel_vivo() {
                *gap = 33.0; // sem papel de parede animado: nada de ritmo lento guardado
            } else if so_papel {
                // issue #276: o ritmo do papel de parede animado segue o tempo da montagem
                let antes = *gap;
                if ms_ > 25.0 {
                    *gap = (*gap * 2.0).max(ms_ * 4.0).min(1000.0);
                } else if ms_ < 10.0 {
                    *gap = (*gap * 0.85).max(33.0);
                }
                static ULTIMO_LOG: Global<u32> = Global::new(0);
                let agora = unsafe { comum::windows::Win32::System::SystemInformation::GetTickCount() };
                if (antes < 200.0) != (*gap < 200.0) && agora.wrapping_sub(*ULTIMO_LOG.get()) > 60000 {
                    *ULTIMO_LOG.get() = agora;
                    log!("vidro real: papel de parede animado {} (montagem {ms_:.0} ms, uma a cada {:.0} ms)", if *gap >= 200.0 { "em ritmo lento" } else { "em ritmo normal" }, *gap);
                }
            } else if ms_ > 250.0 {
                *gap = gap.max(250.0); // a placa está engasgada: o papel de parede espera
            }
        }
        r.busy = false;
        let caiu = CAIU.swap(0, Ordering::SeqCst);
        if caiu != 0 {
            recriar_dispositivo(caiu);
        }
    }

    fn init() -> bool {
        let r = rg();
        if r.ok {
            return true;
        }
        if r.tried && tick().wrapping_sub(r.last_try) < 10000 {
            return false; // não insiste a cada janela nova
        }
        r.tried = true;
        r.last_try = tick();
        let res = (|| -> Result<()> {
            if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
                log!("vidro real: captura de janelas indisponível");
                return Err(E_FAIL.into());
            }
            // Issue #337: em alguns Windows (26H2) o SetIsBorderRequired(false) só vale depois de pedir a captura sem
            // borda; sem o pedido aparecia a borda amarela em volta das janelas atrás do vidro. Numa thread (o get()
            // não pode esperar na thread da interface); as capturas abertas depois já saem sem borda.
            static PEDIU: AtomicBool = AtomicBool::new(false);
            if !PEDIU.swap(true, Ordering::SeqCst) {
                std::thread::spawn(|| {
                    use comum::windows::Graphics::Capture::{GraphicsCaptureAccess, GraphicsCaptureAccessKind};
                    use comum::windows::Security::Authorization::AppCapabilityAccess::AppCapabilityAccessStatus;
                    match GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless).and_then(|op| op.get()) {
                        Ok(st) => log!("vidro real: captura sem borda {}", if st == AppCapabilityAccessStatus::Allowed { "permitida" } else { "recusada pelo Windows" }),
                        Err(_) => log!("vidro real: pedido de captura sem borda indisponível neste Windows"),
                    }
                });
            }
            if r.d3d.is_none() {
                // a placa da tela: os quadros capturados vêm do DWM; noutra placa cada um seria copiado entre as duas
                let d3d = comum::gpu::criar_na_tela().ok_or(Error::from(E_FAIL))?;
                if let Ok(mt) = d3d.cast::<ID3D11Multithread>() {
                    unsafe {
                        let _ = mt.SetMultithreadProtected(true);
                    }
                }
                let dx: IDXGIDevice = d3d.cast()?;
                let fac: ID2D1Factory1 = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
                let d2d = unsafe { fac.CreateDevice(&dx)? };
                let util = unsafe { d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)? };
                let comp = st().comp.clone().ok_or(Error::from(E_FAIL))?;
                let ci: ICompositorInterop = comp.cast()?;
                r.gfx = Some(unsafe { ci.CreateGraphicsDevice(&d2d)? });
                let insp = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dx)? };
                *WDEV.lock().unwrap() = Some(SendDev(insp.cast()?));
                // ruído monocromático (dithering do estudo: 2-3 %)
                const N: u32 = 128;
                let mut seed: u32 = 7;
                let px: Vec<u32> = (0..N * N)
                    .map(|_| {
                        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                        let v = (seed >> 16) & 255;
                        0xFF00_0000 | (v << 16) | (v << 8) | v
                    })
                    .collect();
                let bp = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
                let urt: ID2D1RenderTarget = util.cast()?;
                r.noise = unsafe { urt.CreateBitmap(D2D_SIZE_U { width: N, height: N }, Some(px.as_ptr() as *const _), N * 4, &bp).ok() };
                // a janela de mensagens fica de uma vez para outra: depois de uma queda do dispositivo só a parte da GPU
                // é refeita (recriar_dispositivo)
                if r.msg_wnd.0.is_null() {
                    unsafe {
                        let inst = GetModuleHandleW(None)?;
                        let wc = WNDCLASSW { lpfnWndProc: Some(msg_proc), hInstance: inst.into(), lpszClassName: w!("ShellVidroMsg"), ..Default::default() };
                        RegisterClassW(&wc);
                        // janela comum escondida (não "só de mensagem"): a Captura de Tela acha ela com FindWindow
                        r.msg_wnd = CreateWindowExW(WS_EX_TOOLWINDOW, w!("ShellVidroMsg"), w!("ShellVidroMsg"), WS_POPUP, 0, 0, 0, 0, None, None, inst, None)?;
                        MSG_WND.store(r.msg_wnd.0 as isize, Ordering::Relaxed);
                    }
                }
                r.ctx = Some(unsafe { d3d.GetImmediateContext()? });
                r.d3d = Some(d3d);
                r.util = Some(util);
            }
            unsafe {
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY), &mut mi);
                r.mon = mi.rcMonitor;
                *MON.lock().unwrap() = r.mon;
                r.tex_w = (r.mon.right - r.mon.left) as u32;
                r.tex_h = (r.mon.bottom - r.mon.top) as u32;
                let (tex, screen, target) = nova_tela(r.d3d.as_ref().unwrap(), r.util.as_ref().unwrap(), r.tex_w, r.tex_h)?;
                MONTAGEM.fetch_add(1, Ordering::SeqCst);
                r.screen = Some(screen);
                r.target = Some(target);
                r.tex = Some(tex);
            }
            Ok(())
        })();
        match res {
            Ok(()) => {
                r.ok = true;
                log!("vidro real: pronto (montado pelas janelas, {}x{})", r.tex_w, r.tex_h);
            }
            Err(e) => {
                if e.code() != E_FAIL {
                    log!("vidro real: indisponível ({:08X} {})", e.code().0 as u32, e.message());
                }
                r.ok = false;
            }
        }
        r.ok
    }

    /// as janelas atrás das peças já têm quadro? Uma que não manda nenhum não segura o vidro além de AQUECE_MAX_MS
    fn aquecido(pedidas: usize, sem_quadro: usize, ms: f64) -> bool {
        const AQUECE_MAX_MS: f64 = 700.0;
        (pedidas == 0 && sem_quadro == 0) || ms >= AQUECE_MAX_MS
    }
    /// as peças podem passar para o vidro real? Desligado, liga as capturas e responde não: quando os quadros chegarem,
    /// o poll chama o reload de novo
    pub(super) fn pode_mostrar() -> bool {
        let r = rg();
        if r.active {
            return !r.aquecendo;
        }
        r.aquecendo = true;
        r.aquece_em = crate::anim::now();
        r.aquece_listou = false;
        set_active(true);
        if !r.active {
            r.aquecendo = false; // sem captura ou sem dispositivo: segue como antes
        }
        !r.aquecendo
    }
    #[cfg(test)]
    mod aquecer_tests {
        use super::aquecido;

        #[test]
        fn espera_todas_as_janelas_mas_nao_para_sempre() {
            assert!(!aquecido(2, 0, 10.0)); // capturas ainda abrindo
            assert!(!aquecido(0, 1, 50.0)); // aberta, sem o primeiro quadro
            assert!(aquecido(0, 0, 50.0));
            assert!(aquecido(1, 1, 700.0));
        }
    }

    pub fn set_active(on: bool) {
        let r = rg();
        if on && r.sem_captura {
            return;
        }
        if on && !init() {
            return;
        }
        if !r.ok || on == r.active {
            return;
        }
        r.active = on;
        r.aquecendo &= on;
        if on {
            *SEG_INICIO.get() = Some(crate::anim::now());
            *SEG_MS.get() = 0.0;
            *SEG_N.get() = 0;
            *SEG_ACIMA.get() = 0;
            *SEG_ABAIXO.get() = 0;
            PEDIDOS.store(0, Ordering::Relaxed);
        }
        unsafe {
            if on {
                SetTimer(r.msg_wnd, T_RG, 250, None);
                SetTimer(r.msg_wnd, T_RG + 1, 16, None);
            } else {
                let _ = KillTimer(r.msg_wnd, T_RG);
                let _ = KillTimer(r.msg_wnd, T_RG + 1);
                REFRESH_DIRTY.store(false, Ordering::SeqCst);
                stop_caps();
            }
        }
        apply_affinity();
        log!("vidro real: {}", if on { "ligado" } else { "desligado" });
        let ks: Vec<isize> = st().entries.keys().copied().collect();
        for k in ks {
            if let Some(e) = st().entries.get_mut(&k) {
                let _ = apply(e); // as peças já montadas passam para o vidro novo
            }
        }
    }

    /// Quanto o fundo "anda" em cada ponto da borda (0..1), pela refração de verdade: a borda é um squircle convexo
    /// h(t) = (1 - (1 - t)^4)^(1/4); a inclinação dá o ângulo, a lei de Snell (n = 1,5) o de saída, o desvio é tan(dif)
    fn snell_at(t: f32) -> f32 {
        static LUT: std::sync::OnceLock<[f32; 257]> = std::sync::OnceLock::new();
        let lut = LUT.get_or_init(|| {
            let (n, slope_k) = (1.5f32, 2.5f32);
            let mut l = [0f32; 257];
            let mut mx = 0f32;
            for (i, v) in l.iter_mut().enumerate() {
                let x = (i as f32 / 256.0).max(1e-4);
                let u = 1.0 - x;
                let slope = u * u * u / (1.0 - u * u * u * u).max(1e-6).powf(0.75) * slope_k;
                let th = slope.atan();
                let tr = (th.sin() / n).asin();
                *v = (th - tr).tan();
                mx = mx.max(*v);
            }
            for v in l.iter_mut() {
                *v = if mx > 0.0 { *v / mx } else { 0.0 };
            }
            l
        });
        let f = t.clamp(0.0, 1.0) * 256.0;
        let i = (f as usize).min(255);
        lut[i] + (lut[i + 1] - lut[i]) * (f - i as f32)
    }
    /// distância até a borda (negativa dentro) e a normal para fora, num retângulo arredondado centrado
    fn sdf_rr(x: i32, y: i32, w: i32, h: i32, r: f32) -> (f32, f32, f32) {
        let (hx, hy) = (w as f32 / 2.0, h as f32 / 2.0);
        let (px_, py) = (x as f32 + 0.5 - hx, y as f32 + 0.5 - hy);
        let (ax, ay) = (px_.abs(), py.abs());
        let (qx, qy) = (ax - (hx - r), ay - (hy - r));
        let (sdf, mut nx, mut ny);
        if qx > 0.0 && qy > 0.0 {
            let l = (qx * qx + qy * qy).sqrt();
            sdf = l - r;
            nx = if l > 0.0 { qx / l } else { 0.7071 };
            ny = if l > 0.0 { qy / l } else { 0.7071 };
        } else if qx > qy {
            sdf = qx - r;
            nx = 1.0;
            ny = 0.0;
        } else {
            sdf = qy - r;
            nx = 0.0;
            ny = 1.0;
        }
        if px_ < 0.0 {
            nx = -nx;
        }
        if py < 0.0 {
            ny = -ny;
        }
        (sdf, nx, ny)
    }
    fn bitmap(px: &[u32], w: i32, h: i32) -> Option<ID2D1Bitmap> {
        let util: ID2D1RenderTarget = rg().util.as_ref()?.cast().ok()?;
        let bp = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
        unsafe { util.CreateBitmap(D2D_SIZE_U { width: w as u32, height: h as u32 }, Some(px.as_ptr() as *const _), w as u32 * 4, &bp).ok() }
    }
    /// Brilho especular da borda (o "rim" do Liquid Glass): a luz vem de cima; um fio nítido na beirada e um brilho
    /// suave que entra um pouco no vidro. Branco pré-multiplicado, desenhado por cima da peça.
    fn spec_for(w: i32, h: i32, rad: f32, px: f32, dark: bool) -> Option<ID2D1Bitmap> {
        let fio = comum::vidro::contorno(); // vidro_contorno (GitHub #3)
        let key = format!("{w}|{h}|{rad:.1}|{px:.2}|{}|{fio:.2}", dark as i32);
        let r = rg();
        if let Some(b) = r.specs.get(&key) {
            return Some(b.clone());
        }
        if r.specs.len() > 48 {
            r.specs.clear();
        }
        let mut out = vec![0u32; (w * h).max(0) as usize];
        let rr_ = rad.min(w as f32 / 2.0).min(h as f32 / 2.0);
        // fio fino como o do Dock real do macOS 26: no máximo 4 px, e bem mais fraco
        let band = (w.min(h) as f32 * 0.08).clamp(2.0 * px, 6.0 * px);
        let (lx, ly) = (0.0f32, -1.0f32);
        let gain = (if dark { 0.80 } else { 0.85 }) * fio;
        if gain <= 0.001 {
            return None;
        }
        for y in 0..h {
            for x in 0..w {
                let (sdf, nx, ny) = sdf_rr(x, y, w, h, rr_);
                let cov = (0.5 - sdf).clamp(0.0, 1.0); // borda com antisserrilhado
                if cov <= 0.0 {
                    continue;
                }
                let d = (-sdf).max(0.0);
                if d > band {
                    continue;
                }
                let mut soft = 1.0 - d / band;
                soft = soft * soft * soft;
                let edge = 0.8 * (-d / (0.55 * px)).exp() + 0.16 * soft;
                let a = nx * lx + ny * ly;
                let ang = 0.04 + 0.85 * a.max(0.0).powi(2) + 1.0 * (-a).max(0.0).powi(2); // embaixo um pouco mais forte
                let al = (cov * edge * ang * gain).clamp(0.0, 1.0);
                let v = (al * 255.0).round() as u32;
                out[(y * w + x) as usize] = (v << 24) | (v << 16) | (v << 8) | v;
            }
        }
        let b = bitmap(&out, w, h)?;
        r.specs.insert(key, b.clone());
        Some(b)
    }
    /// Mapa de deslocamento de uma peça arredondada (px): na faixa da borda cada ponto lê a tela um pouco mais para
    /// dentro (lente convexa); no miolo, nada. R = deslocamento em x, G = em y
    fn map_for(w: i32, h: i32, rad: f32, bezel: f32, dmax: f32, scale: f32) -> Option<ID2D1Bitmap> {
        let key = format!("{w}|{h}|{rad:.1}|{bezel:.1}|{dmax:.1}");
        let r = rg();
        if let Some(b) = r.maps.get(&key) {
            return Some(b.clone());
        }
        if r.maps.len() > 64 {
            r.maps.clear();
        }
        let rr_ = rad.min(w as f32 / 2.0).min(h as f32 / 2.0);
        let mut px = vec![0u32; (w * h).max(0) as usize];
        for y in 0..h {
            for x in 0..w {
                let (sdf, nx, ny) = sdf_rr(x, y, w, h, rr_);
                let t = (-sdf / bezel).clamp(0.0, 1.0);
                let mag = dmax * snell_at(t);
                let (dx, dy) = (-nx * mag, -ny * mag); // lê para dentro
                let rr8 = (((0.5 + dx / scale) * 255.0).round() as i32).clamp(0, 255) as u32;
                let gg8 = (((0.5 + dy / scale) * 255.0).round() as i32).clamp(0, 255) as u32;
                px[(y * w + x) as usize] = 0xFF00_0000 | (rr8 << 16) | (gg8 << 8) | 128;
            }
        }
        let b = bitmap(&px, w, h)?;
        r.maps.insert(key, b.clone());
        Some(b)
    }
    /// Receita limpa derivada do CoreMaterial do macOS 27 (dockLight/Dark, platformContentThin/Content)
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(super) struct MaterialRecipe {
        pub saturation: f32,
        pub scale: f32,
        pub bias: f32,
    }
    pub(super) fn corematerial_recipe(dark: bool, with_tint: bool, min_frost: f32) -> MaterialRecipe {
        if !with_tint || min_frost <= 0.0 {
            if dark {
                MaterialRecipe { saturation: 1.6, scale: 0.86, bias: -0.02 }
            } else {
                MaterialRecipe { saturation: 1.8, scale: 0.88, bias: 0.09 }
            }
        } else if min_frost <= 6.0 {
            if dark {
                MaterialRecipe { saturation: 1.35, scale: 0.82, bias: -0.03 }
            } else {
                MaterialRecipe { saturation: 1.35, scale: 0.85, bias: 0.12 }
            }
        } else if dark {
            MaterialRecipe { saturation: 1.50, scale: 0.80, bias: -0.02 }
        } else {
            MaterialRecipe { saturation: 1.50, scale: 0.84, bias: 0.10 }
        }
    }
    pub(super) fn corematerial_matrix(scale: f32, bias: f32) -> [f32; 20] {
        [
            scale, 0.0, 0.0, 0.0,
            0.0, scale, 0.0, 0.0,
            0.0, 0.0, scale, 0.0,
            0.0, 0.0, 0.0, 1.0,
            bias, bias, bias, 0.0,
        ]
    }
    pub(super) fn piece_sigma(tint_k: f32, min_frost: f32, px: f32, frosted: bool) -> f32 {
        let base = if frosted { 3.5 + 12.5 * tint_k } else { 0.6 + 11.0 * tint_k };
        base.max(min_frost) * px
    }
    /// os efeitos do vidro guardados por contexto de desenho (eram 5, ou 10 com a aberração, mais 1 do CoreMaterial)
    fn fx(dc: &ID2D1DeviceContext, i: usize, id: &GUID) -> Option<ID2D1Effect> {
        let r = rg();
        if r.fx_dc.as_ref() != Some(dc) {
            r.fx = vec![None; 11];
            r.fx_dc = Some(dc.clone());
        }
        if r.fx.len() < 11 {
            r.fx.resize(11, None);
        }
        if r.fx[i].is_none() {
            r.fx[i] = unsafe { dc.CreateEffect(id).ok() };
        }
        r.fx[i].clone()
    }
    fn set_f32(e: &ID2D1Effect, i: u32, v: f32) {
        unsafe {
            let _ = e.SetValue(i, D2D1_PROPERTY_TYPE_FLOAT, &v.to_le_bytes());
        }
    }
    fn set_u32(e: &ID2D1Effect, i: u32, v: u32) {
        unsafe {
            let _ = e.SetValue(i, D2D1_PROPERTY_TYPE_ENUM, &v.to_le_bytes());
        }
    }
    fn set_floats(e: &ID2D1Effect, i: u32, t: D2D1_PROPERTY_TYPE, v: &[f32]) {
        let need = v.len() * 4;
        if need <= 80 {
            let mut buf = [0u8; 80];
            for (idx, &x) in v.iter().enumerate() {
                buf[idx * 4..(idx + 1) * 4].copy_from_slice(&x.to_le_bytes());
            }
            unsafe {
                let _ = e.SetValue(i, t, &buf[..need]);
            }
        } else {
            let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
            unsafe {
                let _ = e.SetValue(i, t, &b);
            }
        }
    }
    fn input(e: &ID2D1Effect, i: u32, src: &ID2D1Effect) {
        unsafe {
            if let Ok(o) = src.GetOutput() {
                e.SetInput(i, &o, true);
            }
        }
    }
    /// Desenha uma peça: a tela atrás de [sx, sy, sx + w, sy + h] (px da tela capturada) em (ox, oy) do dc
    unsafe fn draw_piece(dc: &ID2D1DeviceContext, ox: f32, oy: f32, sx: f32, sy: f32, w: f32, h: f32, rad: f32, px: f32, tint: Cor, with_tint: bool, min_frost: f32, piso: f32) {
        let s = current();
        let k = s.refraction.clamp(0.0, 1.0);
        // Filtro glassBackground do macOS 26 (guia, seção 29): faixa da borda 0,25 × H (teto 20 px); quanto puxa 0,8 × H
        // (teto 60 px); refração 0,6 = o medido, 0 = 40 %, 1 = 140 %
        let hh = w.min(h);
        let bezel = (hh * 0.25).clamp(4.0 * px, 20.0 * px);
        let dmax = (hh * 0.8).min(60.0 * px) * (0.4 + k);
        let scale = 2.0 * dmax + 2.0;
        let sigma = piece_sigma(s.tint_k, min_frost, px, s.frosted);
        let m = 3.0 * sigma + dmax + 2.0;
        let r = rg();
        // o mapa só depende da distância até a borda: num painel crescendo, um mapa por degrau de 32 px esticado
        const STEP: i32 = 32;
        let (mw, mh) = (w.ceil() as i32, h.ceil() as i32);
        let qw = if mw > 2 * STEP { (mw + STEP - 1) / STEP * STEP } else { mw };
        let qh = if mh > 2 * STEP { (mh + STEP - 1) / STEP * STEP } else { mh };
        if r.cromatico < 0 {
            r.cromatico = (shell::setting("vidro_cromatico", "1") != "0") as i32;
        }
        // vidro_gpu=1: o shader do Direct3D 11 (backdrop_gpu.rs) faz o fundo, a lente, a dispersão e o brilho da borda
        // numa passada; se não der, segue pela cadeia do D2D abaixo
        let pela_gpu = gpu::desenhar(dc, ox, oy, sx, sy, w, h, rad, px, sigma, bezel, dmax, !with_tint, r.cromatico == 1);
        let map = if pela_gpu { None } else { map_for(qw, qh, rad, bezel, dmax, scale) };
        let (crop, blur, sat, disp, map_t) = if pela_gpu {
            (None, None, None, None, None)
        } else {
            (fx(dc, 0, &CLSID_D2D1Crop), fx(dc, 1, &CLSID_D2D1GaussianBlur), fx(dc, 2, &CLSID_D2D1Saturation), fx(dc, 3, &CLSID_D2D1DisplacementMap), fx(dc, 4, &CLSID_D2D12DAffineTransform))
        };
        if let (Some(crop), Some(blur), Some(sat), Some(disp), Some(map_t), Some(map), Some(screen)) = (crop, blur, sat, disp, map_t, map, r.screen.clone()) {
            crop.SetInput(0, &screen.cast::<ID2D1Image>().unwrap(), true);
            set_floats(&crop, D2D1_CROP_PROP_RECT.0 as u32, D2D1_PROPERTY_TYPE_VECTOR4, &[sx - m, sy - m, sx + w + m, sy + h + m]);
            set_u32(&crop, D2D1_CROP_PROP_BORDER_MODE.0 as u32, D2D1_BORDER_MODE_HARD.0 as u32);
            input(&blur, 0, &crop);
            set_f32(&blur, D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, sigma.max(0.01));
            set_u32(&blur, D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_BORDER_MODE_HARD.0 as u32);
            input(&sat, 0, &blur);
            let tone_fx = if s.frosted {
                let rec = corematerial_recipe(ui::dark(), with_tint, min_frost);
                set_f32(&sat, D2D1_SATURATION_PROP_SATURATION.0 as u32, rec.saturation);
                fx(dc, 10, &CLSID_D2D1ColorMatrix).map(|tone| {
                    input(&tone, 0, &sat);
                    let cm = corematerial_matrix(rec.scale, rec.bias);
                    set_floats(&tone, D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &cm);
                    set_u32(&tone, D2D1_COLORMATRIX_PROP_ALPHA_MODE.0 as u32, D2D1_COLORMATRIX_ALPHA_MODE_STRAIGHT.0 as u32);
                    tone
                })
            } else {
                set_f32(&sat, D2D1_SATURATION_PROP_SATURATION.0 as u32, 1.8); // "saturate(180%)"
                None
            };
            let src_fx = tone_fx.as_ref().unwrap_or(&sat);
            map_t.SetInput(0, &map.cast::<ID2D1Image>().unwrap(), true);
            let (ksx, ksy) = (mw as f32 / qw as f32, mh as f32 / qh as f32);
            set_floats(&map_t, D2D1_2DAFFINETRANSFORM_PROP_TRANSFORM_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_3X2, &[ksx, 0.0, 0.0, ksy, sx, sy]);
            input(&disp, 0, src_fx);
            input(&disp, 1, &map_t);
            set_f32(&disp, D2D1_DISPLACEMENTMAP_PROP_SCALE.0 as u32, scale);
            set_u32(&disp, D2D1_DISPLACEMENTMAP_PROP_X_CHANNEL_SELECT.0 as u32, D2D1_CHANNEL_SELECTOR_R.0 as u32);
            set_u32(&disp, D2D1_DISPLACEMENTMAP_PROP_Y_CHANNEL_SELECT.0 as u32, D2D1_CHANNEL_SELECTOR_G.0 as u32);
            // Aberração cromática: na borda da lente cada cor dobra um pouco diferente (vermelho mais forte, azul mais
            // fraco); três deslocamentos, cada um só com o seu canal, somados. vidro_cromatico=0 desliga
            let pt0 = pt(ox, oy);
            let src = rf(sx, sy, sx + w, sy + h);
            let extra = if r.cromatico == 1 {
                (fx(dc, 5, &CLSID_D2D1DisplacementMap), fx(dc, 6, &CLSID_D2D1DisplacementMap), fx(dc, 7, &CLSID_D2D1ColorMatrix), fx(dc, 8, &CLSID_D2D1ColorMatrix), fx(dc, 9, &CLSID_D2D1ColorMatrix))
            } else {
                (None, None, None, None, None)
            };
            if let (Some(d2), Some(d3), Some(m1), Some(m2), Some(m3)) = extra {
                const KK: f32 = 0.10; // quanto o vermelho e o azul se afastam do verde
                let ds = [disp.clone(), d2, d3];
                let sc3 = [scale * (1.0 + KK), scale, scale * (1.0 - KK)];
                let ms_ = [m1, m2, m3];
                for k3 in 0..3 {
                    if k3 > 0 {
                        input(&ds[k3], 0, src_fx);
                        input(&ds[k3], 1, &map_t);
                        set_u32(&ds[k3], D2D1_DISPLACEMENTMAP_PROP_X_CHANNEL_SELECT.0 as u32, D2D1_CHANNEL_SELECTOR_R.0 as u32);
                        set_u32(&ds[k3], D2D1_DISPLACEMENTMAP_PROP_Y_CHANNEL_SELECT.0 as u32, D2D1_CHANNEL_SELECTOR_G.0 as u32);
                    }
                    set_f32(&ds[k3], D2D1_DISPLACEMENTMAP_PROP_SCALE.0 as u32, sc3[k3]);
                    // só o canal k (pré-multiplicado) e 1/3 do alfa: os três somados dão a cor e o alfa originais
                    let mut cm = [0f32; 20];
                    cm[k3 * 4 + k3] = 1.0;
                    cm[3 * 4 + 3] = 1.0 / 3.0;
                    input(&ms_[k3], 0, &ds[k3]);
                    set_floats(&ms_[k3], D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, &cm);
                    // a matriz direto nos valores pré-multiplicados (com PREMULTIPLIED o vidro ficava escuro e tingido)
                    set_u32(&ms_[k3], D2D1_COLORMATRIX_PROP_ALPHA_MODE.0 as u32, D2D1_COLORMATRIX_ALPHA_MODE_STRAIGHT.0 as u32);
                    if let Ok(o) = ms_[k3].GetOutput() {
                        dc.DrawImage(&o, Some(&pt0), Some(&src), D2D1_INTERPOLATION_MODE_LINEAR, if k3 == 0 { D2D1_COMPOSITE_MODE_SOURCE_OVER } else { D2D1_COMPOSITE_MODE_PLUS });
                    }
                }
            } else if let Ok(o) = disp.GetOutput() {
                dc.DrawImage(&o, Some(&pt0), Some(&src), D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            }
        }
        let fill = |c: Cor| {
            if let Ok(b) = dc.CreateSolidColorBrush(&c, None) {
                dc.FillRectangle(&rf(ox, oy, ox + w, oy + h), &b);
            }
        };
        if with_tint {
            let mut t = adjust_tint(tint);
            // vidro pela GPU no claro (Nítido): o material do shader já é o do Dock da Apple; a tinta cinza por cima virava
            // um véu leitoso (medido contra um print do macOS 26 no mesmo papel). Fica só um resto dela
            if pela_gpu && !ui::dark() && !s.tinted && min_frost <= 0.0 {
                t.a *= gpu::tinta_claro();
            }
            // peças com texto (Spotlight, Central): no mínimo 70 % da tinta normal; daí para cima segue o slider
            if min_frost > 0.0 {
                t.a = t.a.max(tint.a * (0.70 + 0.6 * s.tint_k).min(1.0));
            }
            t.a = t.a.max(piso.min(1.0)); // alertas e painéis de diálogo (Piece::piso)
            fill(t);
        }
        // véu branco de 5 % por dentro (some com a transparência no mínimo)
        fill(col(1.0, 1.0, 1.0, 0.05 * (2.0 * s.tint_k).min(1.0)));
        if let Some(n) = &r.noise {
            // ruído de dithering: some com os degraus de cor do desfoque (pincel guardado por contexto). Era 2,5 % (±3 tons)
            // e com a textura de 96 dpi esticada pela escala da tela; no fundo escuro o vidro parecia granulado. Agora ±1 tom
            // (0,8 %), um grão por pixel da tela e sem interpolar
            let cached_nb = r.noise_brush.as_ref().and_then(|(cached_dc, nb)| (cached_dc == dc).then(|| nb.clone()));
            let nb = cached_nb.or_else(|| {
                let (mut dx, mut dy) = (96.0f32, 96.0f32);
                unsafe { dc.GetDpi(&mut dx, &mut dy) };
                let bp = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_WRAP, extendModeY: D2D1_EXTEND_MODE_WRAP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR };
                let brp = D2D1_BRUSH_PROPERTIES { opacity: 0.008, transform: mat::scale(96.0 / dx.max(1.0), 96.0 / dy.max(1.0), 0.0, 0.0) };
                let nrt: ID2D1RenderTarget = dc.cast().ok()?;
                let created = nrt.CreateBitmapBrush(n, Some(&bp), Some(&brp)).ok()?;
                r.noise_brush = Some((dc.clone(), created.clone()));
                Some(created)
            });
            if let Some(nb) = nb {
                dc.FillRectangle(&rf(ox, oy, ox + w, oy + h), &nb);
            }
        }
        if !with_tint && !pela_gpu {
            // brilho especular da borda (as peças: quem desenha por cima faz o contorno; o shader já desenhou o dele)
            if let Some(sp) = spec_for(w.ceil() as i32, h.ceil() as i32, rad, px, ui::dark()) {
                dc.DrawBitmap(&sp, Some(&rf(ox, oy, ox + w.ceil(), oy + h.ceil())), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            }
        }
    }

    /// a mesma peça pedida de novo (painel animando opacidade ou escala pela Composição): o desenho só muda se a
    /// janela andou ou o fundo foi montado de novo; antes refazia a peça inteira (camadas, ruído) a cada quadro
    pub(super) fn redraw_se_mudou(e: &mut Entry) {
        if e.rg_gen != 0 && e.rg_gen == MONTAGEM.load(Ordering::SeqCst) && e.surf.is_some() && widgets_em_dia(quer_sobre(e), e.sobre_gen, rg().sobre_gen) {
            let wr = win_rect(e.hwnd);
            let l = e.last_rect;
            if wr.left == l.left && wr.top == l.top && wr.right == l.right && wr.bottom == l.bottom {
                return;
            }
        }
        redraw(e);
    }
    fn only_wallpaper_behind(r: &Rg, wr_mon: &RECT) -> bool {
        if r.papel.is_none() || r.papel_key == 0 || crate::mesa::is_revealing() || papel_vivo() {
            return false;
        }
        !r.caps.iter().any(|c| !c.mesa && inter(&offset(bounds(c.hwnd()), -r.mon.left, -r.mon.top), wr_mon).is_some())
    }

    /// as camadas do rust-glass de uma peça (comum::liquido_gpu): em DIPs da janela, com a escala `px` e a origem
    /// (ox, oy) da superfície; o vidro lê a tela montada (rg.tex) no lugar da janela (wx, wy). false = o shader não deu
    /// o diagnóstico do vidro do rust-glass (o resumo de 10 s no log)
    static LIQ_N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static LIQ_FALHA: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static LIQ_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    static LIQ_AVISOU: AtomicBool = AtomicBool::new(false);
    static LIQ_AVISOU_FALHA: AtomicBool = AtomicBool::new(false);
    /// `win`: o tamanho da janela em px (a sombra do vidro só até onde cabe nela: `Vidro::sombra_que_cabe`)
    unsafe fn draw_camadas(dc: &ID2D1DeviceContext, p: &Piece, ox: f32, oy: f32, wx: f32, wy: f32, px: f32, win: (f32, f32)) -> bool {
        let t0 = std::time::Instant::now();
        let ok = draw_camadas_cru(dc, p, ox, oy, wx, wy, px, win);
        if ok {
            LIQ_N.fetch_add(1, Ordering::Relaxed);
            LIQ_US.fetch_add(t0.elapsed().as_micros() as u64, Ordering::Relaxed);
            if !LIQ_AVISOU.swap(true, Ordering::Relaxed) {
                log!(
                    "liquido: o vidro das peças sai pelo shader do rust-glass (D3D11 compartilhado, estado próprio; shaders compilados na abertura {})",
                    comum::liquido_gpu::aquecido_ms().map(|m| format!("em {m} ms")).unwrap_or_else(|| "ainda não".into())
                );
            }
        } else {
            LIQ_FALHA.fetch_add(1, Ordering::Relaxed);
            if !LIQ_AVISOU_FALHA.swap(true, Ordering::Relaxed) {
                let m = comum::liquido_gpu::erro();
                log!("liquido: o shader do rust-glass não deu ({}); a peça volta ao vidro de sempre", if m.is_empty() { "sem a tela montada".to_string() } else { m });
            }
        }
        ok
    }
    unsafe fn draw_camadas_cru(dc: &ID2D1DeviceContext, p: &Piece, ox: f32, oy: f32, wx: f32, wy: f32, px: f32, win: (f32, f32)) -> bool {
        use comum::liquido_gpu::{desenhar, Fundo};
        let Some(tela) = rg().tex.clone() else { return false };
        let mut old = comum::windows::Foundation::Numerics::Matrix3x2::default();
        dc.GetTransform(&mut old);
        dc.SetTransform(&comum::windows::Foundation::Numerics::Matrix3x2 { M11: px, M12: 0.0, M21: 0.0, M22: px, M31: ox, M32: oy });
        let mut ok = true;
        for (i, c) in p.camadas.iter().enumerate() {
            match c {
                Camada::Vidro(v, chave) => {
                    let area = rf(0.0, 0.0, win.0 / px.max(0.01), win.1 / px.max(0.01));
                    let v = &v.sombra_que_cabe(area);
                    let feito = desenhar(dc, v, Fundo::Textura { tex: &tela, desvio: (wx - ox, wy - oy) }, *chave);
                    if !feito && i == 0 {
                        ok = false;
                        break;
                    }
                }
                Camada::Cheio(r, rad, cor) => {
                    if let Ok(b) = dc.CreateSolidColorBrush(cor, None) {
                        dc.FillRoundedRectangle(&rr(*r, *rad, *rad), &b);
                    }
                }
                Camada::Lente(v) => {
                    if !desenhar(dc, v, Fundo::Alvo, 0) {
                        botao_solido(dc, v);
                    }
                }
            }
        }
        dc.SetTransform(&old);
        ok
    }
    /// uma peça comum (px da janela) como o vidro do rust-glass: THICK nos painéis (lado menor de 100 pt ou mais),
    /// REGULAR nos controles e barras; o claro/escuro do tema. None = as animações líquidas estão desligadas
    fn vidro_automatico(r: RectF, radius: f32, px: f32, sem_aro: bool) -> Option<Piece> {
        if !comum::liquido::ligado() || !liquid() || STYLE.get().system1 || STYLE.get().leopard || comum::liquido_gpu::falhou() {
            return None;
        }
        let k = px.max(0.5);
        let d = rf(r.left / k, r.top / k, r.right / k, r.bottom / k);
        if d.right - d.left < 4.0 || d.bottom - d.top < 4.0 {
            return None;
        }
        let mut m = if (d.right - d.left).min(d.bottom - d.top) >= 100.0 { comum::liquido::Material::THICK } else { comum::liquido::Material::REGULAR };
        if sem_aro {
            // backdrop::sem_aro (a barra de menus): nada de aro, linha escura, luz na beirada nem brilho por dentro da borda
            (m.rim, m.rim_base, m.dark_edge, m.light_spill, m.inner_glow) = (0.0, 0.0, 0.0, 0.0, 0.0);
        }
        let v = comum::liquido::Vidro::new(d, comum::liquido::Corner::Radius(radius / k), m).darkness(ui::dark() as u32 as f32);
        Some(Piece { r, radius, camadas: vec![Camada::Vidro(v, 0)], ..Default::default() })
    }
    /// o vidro do shader falhou neste quadro: o trilho e o botão continuam (sólidos) por cima da peça de sempre
    unsafe fn draw_camadas_resto(dc: &ID2D1DeviceContext, p: &Piece, ox: f32, oy: f32, px: f32) {
        let mut old = comum::windows::Foundation::Numerics::Matrix3x2::default();
        dc.GetTransform(&mut old);
        dc.SetTransform(&comum::windows::Foundation::Numerics::Matrix3x2 { M11: px, M12: 0.0, M21: 0.0, M22: px, M31: ox, M32: oy });
        for c in &p.camadas {
            match c {
                Camada::Vidro(..) => {}
                Camada::Cheio(r, rad, cor) => {
                    if let Ok(b) = dc.CreateSolidColorBrush(cor, None) {
                        dc.FillRoundedRectangle(&rr(*r, *rad, *rad), &b);
                    }
                }
                Camada::Lente(v) => botao_solido(dc, v),
            }
        }
        dc.SetTransform(&old);
    }
    /// o botão do slider como um botão branco comum (sem o shader)
    unsafe fn botao_solido(dc: &ID2D1DeviceContext, v: &comum::liquido::Vidro) {
        let r = v.formas[0].rect;
        let rad = (r.bottom - r.top).min(r.right - r.left) / 2.0;
        let c = v.material.tint.map(|t| t.alpha(1.0).d2d()).unwrap_or(col(1.0, 1.0, 1.0, 1.0));
        if let Ok(b) = dc.CreateSolidColorBrush(&c, None) {
            dc.FillRoundedRectangle(&rr(r, rad, rad), &b);
        }
    }

    /// Where and how big the glass is drawn while its window grows from a point (`Entry::escala`). The picture of the
    /// glass has the background in it, so scaling the finished picture made the background grow too. The shapes are
    /// drawn at the scaled size instead, each one reading the screen right behind it, and the brush undoes the scale of
    /// the visual (`desfaz_escala`).
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Pose {
        ox: f32,
        oy: f32,
        wx: f32,
        wy: f32,
        px: f32,
        s: f32,
    }
    /// `o`: the origin of the surface; `w`: the window on the composed screen; (s, cx, cy): `Entry::escala`
    fn pose(o: (f32, f32), w: (f32, f32), px: f32, (s, cx, cy): (f32, f32, f32)) -> Pose {
        let (dx, dy) = (cx * (1.0 - s), cy * (1.0 - s));
        Pose { ox: o.0 + dx, oy: o.1 + dy, wx: w.0 + dx, wy: w.1 + dy, px: px * s, s }
    }
    /// the brush transform that cancels the scale of the visual: what is at a pixel of the surface shows at that pixel
    fn desfaz_escala((s, cx, cy): (f32, f32, f32)) -> comum::windows::Foundation::Numerics::Matrix3x2 {
        let k = 1.0 / s;
        comum::windows::Foundation::Numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: cx * (1.0 - k), M32: cy * (1.0 - k) }
    }
    fn escala_rect(r: &RectF, s: f32) -> RectF {
        rf(r.left * s, r.top * s, r.right * s, r.bottom * s)
    }
    /// the piece at the scaled size (its layers stay in DIPs: `Pose::px` scales them)
    fn escala_peca(p: &Piece, s: f32) -> Piece {
        Piece {
            r: escala_rect(&p.r, s),
            radius: p.radius * s,
            cap: escala_rect(&p.cap, s),
            cap_r: p.cap_r * s,
            circ: p.circ.iter().map(|c| D2D1_ELLIPSE { point: pt(c.point.x * s, c.point.y * s), radiusX: c.radiusX * s, radiusY: c.radiusY * s }).collect(),
            ..p.clone()
        }
    }
    unsafe fn draw_piece_and_lentes(dc: &ID2D1DeviceContext, e: &Entry, q: Pose, cromatico: i32) {
        gpu::SEM_ARO.store(e.sem_aro, Ordering::Relaxed);
        draw_piece(dc, q.ox, q.oy, q.wx, q.wy, e.w * q.s, e.h * q.s, e.radius * q.s, q.px, e.tint_in, false, 0.0, 0.0);
        gpu::SEM_ARO.store(false, Ordering::Relaxed);
        draw_lentes(dc, e, q, cromatico);
    }
    /// as lentes dos ícones de vidro (Dock, Transparente/Tingido) por cima do vidro da janela
    unsafe fn draw_lentes(dc: &ID2D1DeviceContext, e: &Entry, q: Pose, cromatico: i32) {
        let Pose { ox, oy, wx, wy, px, s: esc } = q;
        // ícones de vidro (Dock, estilo Transparente/Tingido): uma lente do shader atrás de cada um, lendo a
        // mesma tela de fundo, com a borda mais grossa que a do Dock (peça pequena e funda, como no macOS 26)
        if !e.lentes.is_empty() && gpu::ligado() {
            let s = current();
            let k = s.refraction.clamp(0.0, 1.0);
            let sigma = (0.6 + 11.0 * s.tint_k).max(4.0) * px;
            // a lente tem a forma do ícone (superelipse do macOS, gpu::ICONE) e fica meio px por dentro, embaixo do
            // fio do próprio ícone: com o retângulo arredondado ela aparecia como um quadrado/segundo contorno
            gpu::ICONE.store(true, Ordering::Relaxed);
            for (l, lr) in &e.lentes {
                let d = 0.5 * px;
                let l = escala_rect(l, esc);
                let l = rf(l.left + d, l.top + d, l.right - d, l.bottom - d);
                let (lw, lh) = (l.right - l.left, l.bottom - l.top);
                if lw < 4.0 || lh < 4.0 {
                    continue;
                }
                let hh = lw.min(lh);
                let rad = (*lr * esc).min(hh / 2.0);
                gpu::desenhar(dc, ox + l.left, oy + l.top, wx + l.left, wy + l.top, lw, lh, rad, px, sigma, hh * 0.50, hh * 1.30 * (0.4 + k), false, cromatico == 1);
            }
            gpu::ICONE.store(false, Ordering::Relaxed);
        }
    }

    pub(super) fn redraw(e: &mut Entry) {
        ST_REDRAWS.fetch_add(1, Ordering::Relaxed);
        let r = rg();
        if !r.active || r.screen.is_none() || e.surf.is_none() {
            return;
        }
        if covered_by_fullscreen(e.hwnd) {
            e.rg_gen = 0;
            return; // atrás do app em tela cheia: ninguém vê; redesenha quando ele sair
        }
        // peça nova ou que se mexeu para fora da área montada: monta o fundo de novo (a montagem redesenha todas)
        if !r.busy && unsafe { IsWindowVisible(e.hwnd).as_bool() } && !composed(e.hwnd) {
            CAP_DIRTY.store(true, Ordering::SeqCst);
            ALL_DIRTY.store(true, Ordering::SeqCst);
            poll(true);
            return;
        }
        if r.cromatico < 0 {
            r.cromatico = (shell::setting("vidro_cromatico", "1") != "0") as i32;
        }
        let wr = win_rect(e.hwnd);
        e.last_rect = wr;
        e.rg_gen = MONTAGEM.load(Ordering::SeqCst);
        let px = unsafe { GetDpiForWindow(e.hwnd) } as f32 / 96.0;
        let px = if px <= 0.0 { 1.0 } else { px };
        let mon_left = r.mon.left;
        let mon_top = r.mon.top;
        let cromatico = r.cromatico;
        let sobre = prepara_sobre(e);
        let _sobre = LeSobre::novo(sobre);
        let util_dc = r.util.clone();
        let papel_key = r.papel_key;
        let wr_mon = offset(wr, -mon_left, -mon_top);
        let (wx, wy) = (wr_mon.left as f32, wr_mon.top as f32);

        let esc = e.escala;
        let can_cache = esc.0 == 1.0 && !sobre && e.pieces.is_empty() && !comum::liquido::ligado() && e.w >= 1.0 && e.h >= 1.0 && e.w <= 3840.0 && e.h <= 2160.0 && only_wallpaper_behind(r, &wr_mon);
        let mut cached_bmp: Option<ID2D1Bitmap1> = None;
        let (cw, ch) = (e.w.ceil().max(1.0) as u32, e.h.ceil().max(1.0) as u32);
        if can_cache {
            let cache_key = GlassCacheKey {
                papel_key,
                x: wr_mon.left,
                y: wr_mon.top,
                w: cw as i32,
                h: ch as i32,
                rad_q: (e.radius * 4.0).round() as i32,
                tint_rgba: pack_cor(e.tint_in),
                style_sig: style_sig_for(current(), ui::dark(), cromatico),
                lentes_hash: hash_lentes(&e.lentes),
            };
            if let Some(bm) = glass_cache_lru_get(&mut e.ws_glass_cache, cache_key) {
                cached_bmp = Some(bm);
            } else if let Some(u) = util_dc {
                let bp = D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                    colorContext: std::mem::ManuallyDrop::new(None),
                };
                unsafe {
                    if let Ok(offscreen) = u.CreateBitmap(D2D_SIZE_U { width: cw, height: ch }, None, 0, &bp) {
                        u.SetTarget(&offscreen);
                        u.BeginDraw();
                        u.SetTransform(&mat::ident());
                        u.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                        draw_piece_and_lentes(&u, e, pose((0.0, 0.0), (wx, wy), px, esc), cromatico);
                        let ok = u.EndDraw(None, None).is_ok();
                        u.SetTarget(None);
                        if ok {
                            glass_cache_lru_insert(&mut e.ws_glass_cache, cache_key, offscreen.clone(), WS_GLASS_CACHE_MAX);
                            cached_bmp = Some(offscreen);
                        }
                    }
                }
            }
        }

        let Ok(si) = e.surf.as_ref().unwrap().cast::<ICompositionDrawingSurfaceInterop>() else { return };
        let mut off = POINT::default();
        let Ok(dc) = (unsafe { si.BeginDraw::<ID2D1DeviceContext>(None, &mut off) }) else { return };
        unsafe {
            dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
            let (ox, oy) = (off.x as f32, off.y as f32);
            let q = pose((ox, oy), (wx, wy), px, esc);
            let win = (e.w * q.s, e.h * q.s);
            if let Some(b) = &e.surf_brush {
                let _ = b.SetTransformMatrix(desfaz_escala(esc));
            }
            if let Some(bm) = cached_bmp {
                dc.DrawBitmap(&bm, Some(&rf(ox, oy, ox + cw as f32, oy + ch as f32)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
            } else if e.pieces.is_empty() {
                // "Animações líquidas": todo vidro do Shell (painéis da barra, alertas, Quick Look, Prateleira...) vira o
                // vidro do rust-glass; se o shader não der, o de sempre
                let auto = vidro_automatico(rf(0.0, 0.0, e.w, e.h), e.radius, px, e.sem_aro);
                if !(auto.is_some() && draw_camadas(&dc, auto.as_ref().unwrap(), q.ox, q.oy, q.wx, q.wy, q.px, win)) {
                    draw_piece_and_lentes(&dc, e, q, cromatico);
                } else if !e.lentes.is_empty() {
                    draw_lentes(&dc, e, q, cromatico);
                }
            } else if let Ok(f) = dc.GetFactory() {
                let liquido = comum::liquido::ligado();
                for p0 in &e.pieces {
                    // "Animações líquidas": a peça pelo shader do rust-glass (vidro, trilho e lente); se não der, a de sempre
                    if liquido && !p0.camadas.is_empty() && draw_camadas(&dc, p0, q.ox, q.oy, q.wx, q.wy, q.px, win) {
                        continue;
                    }
                    // a de sempre no lugar do vidro dela (não na janela inteira: a do Dock tem a margem da sombra em volta)
                    let no_lugar;
                    let p = match p0.camadas.first() {
                        Some(Camada::Vidro(v, _)) => {
                            let f = v.formas[0].rect;
                            no_lugar = Piece { r: rf(f.left * px, f.top * px, f.right * px, f.bottom * px), ..p0.clone() };
                            &no_lugar
                        }
                        _ => p0,
                    };
                    if p.camadas.is_empty() && !p.goo {
                        if let Some(a) = vidro_automatico(p.r, p.radius, px, false) {
                            if draw_camadas(&dc, &a, q.ox, q.oy, q.wx, q.wy, q.px, win) {
                                continue;
                            }
                        }
                    }
                    // from here on the piece in px, at the size it has in this frame
                    let menor;
                    let p = if q.s == 1.0 {
                        p
                    } else {
                        menor = escala_peca(p, q.s);
                        &menor
                    };
                    let Pose { ox, oy, wx, wy, px, .. } = q;
                    let (pw, ph) = (p.r.right - p.r.left, p.r.bottom - p.r.top);
                    let g: Option<ID2D1Geometry> = if p.goo {
                        // cápsula + círculos numa peça só de "líquido"
                        let cs: Vec<D2D1_ELLIPSE> = p.circ.iter().map(|c| D2D1_ELLIPSE { point: pt(c.point.x + ox, c.point.y + oy), ..*c }).collect();
                        crate::vidro::gosma(&f, rf(ox + p.cap.left, oy + p.cap.top, ox + p.cap.right, oy + p.cap.bottom), p.cap_r, &cs, p.broken)
                    } else {
                        f.CreateRoundedRectangleGeometry(&rr(rf(ox + p.r.left, oy + p.r.top, ox + p.r.right, oy + p.r.bottom), p.radius, p.radius)).ok().and_then(|g| g.cast().ok())
                    };
                    let Some(g) = g else { continue };
                    let lp = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: rf(-1e9, -1e9, 1e9, 1e9),
                        geometricMask: std::mem::ManuallyDrop::new(Some(g)),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: mat::ident(),
                        opacity: 1.0,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    dc.PushLayer(&lp, None);
                    std::mem::ManuallyDrop::into_inner(lp.geometricMask);
                    draw_piece(&dc, ox + p.r.left, oy + p.r.top, wx + p.r.left, wy + p.r.top, pw, ph, p.radius, px, e.piece_tint, true, e.piece_frost, p.piso);
                    dc.PopLayer();
                    if liquido && !p.camadas.is_empty() {
                        draw_camadas_resto(&dc, p, ox, oy, px);
                    }
                }
                // os ícones de vidro também por cima das peças (o Dock com as animações líquidas)
                if !e.lentes.is_empty() {
                    draw_lentes(&dc, e, q, cromatico);
                }
            }
            let _ = si.EndDraw();
        }
    }

    /// liga o vidro real numa peça (ou volta ao fosco): a superfície do tamanho da janela vira o fundo
    /// o centro da janela está no monitor da montagem? (o vidro real só monta o fundo do monitor principal)
    pub(super) fn no_monitor(h: HWND) -> bool {
        let w = win_rect(h);
        let m = rg().mon;
        let (cx, cy) = ((w.left + w.right) / 2, (w.top + w.bottom) / 2);
        let centro_na_tela = unsafe { !MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONULL).is_invalid() };
        no_monitor_de(w, m, centro_na_tela)
    }
    /// Discord (build-74): "o fundo do Dock fica branco no primeiro e no último quadro". O Dock que desliza para fora
    /// da borda de baixo tem o centro abaixo da tela no começo e no fim da animação: contava como "outro monitor" e a
    /// peça trocava para o fosco com a tinta clara só nesses quadros. Com o centro fora de todos os monitores vale o
    /// monitor da montagem se a janela ainda encosta nele (o caso dos dois monitores, #538, continua pelo centro)
    pub(super) fn no_monitor_de(w: RECT, m: RECT, centro_na_tela: bool) -> bool {
        if m.right <= m.left {
            return true;
        }
        let (cx, cy) = ((w.left + w.right) / 2, (w.top + w.bottom) / 2);
        if cx >= m.left && cx < m.right && cy >= m.top && cy < m.bottom {
            return true;
        }
        !centro_na_tela && w.left < m.right && w.right > m.left && w.top < m.bottom && w.bottom > m.top
    }
    /// a peça mudou de monitor desde a última escolha do material (vidro real no da montagem, fosco nos outros)
    pub(super) fn trocou_monitor(e: &Entry) -> bool {
        if !e.real && !e.real_fora {
            return false;
        }
        let dentro = no_monitor(e.hwnd);
        (e.real && !dentro) || (e.real_fora && dentro)
    }
    pub(super) fn use_(e: &mut Entry, want: bool) {
        let r = rg();
        let want = want && r.ok && r.active;
        // issue #538: noutro monitor o fundo montado não existe (ficava só transparente, sem desfoque): fica o fosco
        e.real_fora = want && !no_monitor(e.hwnd);
        let want = want && !e.real_fora;
        if want && e.w >= 1.0 && e.h >= 1.0 {
            let (ww, hh) = (e.w.ceil() as i32, e.h.ceil() as i32);
            let res = (|| -> Result<()> {
                let comp = st().comp.clone().ok_or(Error::from(E_FAIL))?;
                if e.surf.is_none() {
                    let gfx = r.gfx.as_ref().ok_or(Error::from(E_FAIL))?;
                    let surf = gfx.CreateDrawingSurface(comum::windows::Foundation::Size { Width: ww as f32, Height: hh as f32 }, DirectXPixelFormat::B8G8R8A8UIntNormalized, DirectXAlphaMode::Premultiplied)?;
                    let b = comp.CreateSurfaceBrushWithSurface(&surf)?;
                    b.SetStretch(CompositionStretch::None)?;
                    b.SetHorizontalAlignmentRatio(0.0)?;
                    b.SetVerticalAlignmentRatio(0.0)?;
                    e.surf = Some(surf);
                    e.surf_brush = Some(b);
                    e.surf_w = ww;
                    e.surf_h = hh;
                } else if ww > e.surf_w || hh > e.surf_h {
                    // só cresce: recriar a superfície a cada quadro de uma animação de tamanho travava a animação
                    let (nw, nh) = (ww.max(e.surf_w), hh.max(e.surf_h));
                    let si: ICompositionDrawingSurfaceInterop = e.surf.as_ref().unwrap().cast()?;
                    unsafe { si.Resize(SIZE { cx: nw, cy: nh })? };
                    e.surf_w = nw;
                    e.surf_h = nh;
                }
                e.blur.SetBrush(e.surf_brush.as_ref().unwrap())?;
                Ok(())
            })();
            if res.is_ok() {
                e.real = true;
                redraw(e);
                return;
            }
        }
        // saindo do vidro real (Tahoe -> Sequoia com o Shell aberto): volta ao vidro normal
        e.ws_glass_cache.clear();
        if e.real {
            // sem o Liquid Glass: o fundo do Sequoia (fundo_sequoia), não o HostBackdropBrush puro. Com a transparência
            // do Windows desligada ou a Economia de energia, o puro é preto: o Dock do Sequoia ficava preto depois de
            // trocar do Tahoe, e a opacidade do vidro só deixava ver mais do preto (Discord, build-74)
            let b = if liquid() && e.base_brush.is_some() { e.base_brush.clone() } else { e.host_brush.as_ref().map(fundo_sequoia) };
            if let Some(b) = b {
                let _ = e.blur.SetBrush(&b);
            }
        }
        e.real = false;
    }

    include!("backdrop_gpu.rs");

    #[cfg(test)]
    mod escala_tests {
        use super::*;
        /// Control Center opening: each point of the glass is where the scaled window puts it, and reads the screen there
        #[test]
        fn the_background_stays_put_while_the_window_grows() {
            let (o, w, px) = ((40.0, 24.0), (1610.0, 40.0), 1.25);
            for s in [0.10f32, 0.35, 0.8, 1.0, 1.03] {
                let esc = (s, 237.0, 0.0);
                let q = pose(o, w, px, esc);
                let m = desfaz_escala(esc);
                for (x, y) in [(0.0f32, 0.0f32), (100.0, 80.0), (296.0, 450.0)] {
                    // the point (px of the window) after the animation's scale
                    let na_janela = (esc.1 + (x - esc.1) * s, esc.2 + (y - esc.2) * s);
                    let na_superficie = (q.ox + x * s - o.0, q.oy + y * s - o.1);
                    let na_tela = (q.wx + x * s, q.wy + y * s);
                    assert!((na_superficie.0 - na_janela.0).abs() < 0.01 && (na_superficie.1 - na_janela.1).abs() < 0.01);
                    assert!((na_tela.0 - w.0 - na_janela.0).abs() < 0.01 && (na_tela.1 - w.1 - na_janela.1).abs() < 0.01);
                    // the brush and then the visual: the pixel of the surface ends where it was drawn
                    let (bx, by) = (na_superficie.0 * m.M11 + m.M31, na_superficie.1 * m.M22 + m.M32);
                    let fim = (esc.1 + (bx - esc.1) * s, esc.2 + (by - esc.2) * s);
                    assert!((fim.0 - na_superficie.0).abs() < 0.01 && (fim.1 - na_superficie.1).abs() < 0.01);
                }
            }
        }
        #[test]
        fn the_piece_scales_whole() {
            let p = Piece { r: rf(10.0, 20.0, 110.0, 60.0), radius: 20.0, cap: rf(0.0, 0.0, 50.0, 40.0), cap_r: 20.0, circ: vec![D2D1_ELLIPSE { point: pt(70.0, 20.0), radiusX: 20.0, radiusY: 20.0 }], ..Default::default() };
            let m = escala_peca(&p, 0.5);
            assert_eq!((m.r.left, m.r.top, m.r.right, m.r.bottom, m.radius), (5.0, 10.0, 55.0, 30.0, 10.0));
            assert_eq!((m.cap.right, m.cap_r, m.circ[0].point.x, m.circ[0].radiusX), (25.0, 10.0, 35.0, 10.0));
        }
    }

    #[cfg(test)]
    mod corematerial_tests {
        use super::*;

        #[test]
        fn corematerial_recipes_separate_light_and_dark_tiers() {
            let dock_l = corematerial_recipe(false, false, 0.0);
            let dock_d = corematerial_recipe(true, false, 0.0);
            assert!(dock_l.saturation > dock_d.saturation);
            assert!(dock_l.bias > 0.0 && dock_d.bias < 0.0);

            let thin_l = corematerial_recipe(false, true, 4.5);
            let thin_d = corematerial_recipe(true, true, 4.5);
            assert!((thin_l.saturation - 1.35).abs() < 1e-6);
            assert!((thin_d.saturation - 1.35).abs() < 1e-6);
            assert!(thin_l.bias > thin_d.bias);

            let content_l = corematerial_recipe(false, true, 10.0);
            let content_d = corematerial_recipe(true, true, 10.0);
            assert!((content_l.saturation - 1.50).abs() < 1e-6);
            assert!((content_d.saturation - 1.50).abs() < 1e-6);
            assert!(content_l.scale > content_d.scale);
        }

        #[test]
        fn dock_saindo_pela_borda_continua_no_monitor_da_montagem() {
            let m = RECT { left: 0, top: 0, right: 1600, bottom: 900 };
            // o Dock quase escondido: o centro abaixo da tela, o alto ainda nela
            let dock = RECT { left: 300, top: 860, right: 1300, bottom: 1030 };
            assert!(no_monitor_de(dock, m, false));
            // o mesmo lugar com outro monitor embaixo (centro nele): fosco, como no #538
            assert!(!no_monitor_de(dock, m, true));
            // centro dentro: sempre
            assert!(no_monitor_de(RECT { left: 300, top: 700, right: 1300, bottom: 870 }, m, true));
            // inteiro fora e sem monitor no centro: não
            assert!(!no_monitor_de(RECT { left: 300, top: 950, right: 1300, bottom: 1100 }, m, false));
            // sem a montagem: vale
            assert!(no_monitor_de(dock, RECT::default(), true));
        }

        #[test]
        fn corematerial_matrix_layout_is_diagonal_scale_plus_rgb_bias() {
            let m = corematerial_matrix(0.85, 0.12);
            assert!((m[0] - 0.85).abs() < 1e-6);
            assert!((m[5] - 0.85).abs() < 1e-6);
            assert!((m[10] - 0.85).abs() < 1e-6);
            assert!((m[15] - 1.0).abs() < 1e-6);
            assert!((m[16] - 0.12).abs() < 1e-6);
            assert!((m[17] - 0.12).abs() < 1e-6);
            assert!((m[18] - 0.12).abs() < 1e-6);
            assert!((m[19] - 0.0).abs() < 1e-6);
            assert!((m[1] - 0.0).abs() < 1e-6);
        }

        #[test]
        fn piece_sigma_preserves_legacy_when_disabled_and_raises_floor_when_enabled() {
            let legacy = piece_sigma(0.5, 0.0, 1.5, false);
            assert!((legacy - (0.6 + 11.0 * 0.5) * 1.5).abs() < 1e-6);

            let frosted = piece_sigma(0.5, 0.0, 1.5, true);
            assert!(frosted > legacy);
            assert!((frosted - (3.5 + 12.5 * 0.5) * 1.5).abs() < 1e-6);

            let floored = piece_sigma(0.0, 18.0, 1.0, true);
            assert!((floored - 18.0).abs() < 1e-6);
        }
    }
}
