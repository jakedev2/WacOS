//! A câmera do Photo Booth pelo Media Foundation: a lista das câmeras (MFEnumDeviceSources), a imagem ao vivo
//! (IMFSourceReader numa thread própria, convertida para BGRA de cima para baixo) e a gravação em MP4 (IMFSinkWriter:
//! H.264 da imagem e AAC do microfone padrão do Windows, que também é lido por um IMFSourceReader).
//!
//! Tudo fora da thread da interface: a thread da câmera guarda o quadro mais novo em `quadro` e avisa a janela com
//! WM_QUADRO (um aviso por vez, `pendente`); os problemas (sem câmera, câmera em uso, acesso negado nos Ajustes de
//! privacidade do Windows) chegam como WM_ESTADO, para a janela mostrar a tela vazia do Mac em vez de cair.
//! A gravação é pedida pela interface (`gravar`/`parar_gravacao`) e criada na própria thread da câmera, que já sabe o
//! tamanho dos quadros; o fim (Finalize, que demora) roda numa thread à parte e avisa com WM_GRAVADO.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::Media::MediaFoundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

pub const WM_QUADRO: u32 = WM_APP + 20;
pub const WM_ESTADO: u32 = WM_APP + 21;
pub const WM_GRAVADO: u32 = WM_APP + 22;

/// o estado da câmera (WPARAM do WM_ESTADO)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Estado {
    Iniciando = 0,
    Pronta = 1,
    SemCamera = 2,
    EmUso = 3,
    Negada = 4,
    Erro = 5,
}
impl Estado {
    pub fn de(v: usize) -> Estado {
        match v {
            1 => Estado::Pronta,
            2 => Estado::SemCamera,
            3 => Estado::EmUso,
            4 => Estado::Negada,
            5 => Estado::Erro,
            _ => Estado::Iniciando,
        }
    }
}

/// o que o Windows devolveu, no estado que a interface mostra
fn estado_do_erro(e: &Error) -> Estado {
    let c = e.code();
    // E_ACCESSDENIED: Configurações > Privacidade e segurança > Câmera desligado (para todos ou para apps da área de trabalho)
    if c == E_ACCESSDENIED || c.0 as u32 == 0x8007_0005 {
        Estado::Negada
    } else if c == MF_E_HW_MFT_FAILED_START_STREAMING || c == MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED || c.0 as u32 == 0x8007_00AA || c.0 as u32 == 0x8007_0020 {
        // outro app abriu a câmera em modo exclusivo (ERROR_BUSY / ERROR_SHARING_VIOLATION também aparecem em drivers antigos)
        Estado::EmUso
    } else if c == MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED || c.0 as u32 == 0x8007_048F || c.0 as u32 == 0x8007_0002 {
        Estado::SemCamera // desconectada no meio (ERROR_DEVICE_NOT_CONNECTED, ERROR_FILE_NOT_FOUND)
    } else {
        Estado::Erro
    }
}

/// um quadro BGRA de cima para baixo, alfa 255
#[derive(Clone, Default)]
pub struct Quadro {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
    /// conta os quadros (a interface só refaz o bitmap quando muda)
    pub n: u64,
}

#[derive(Clone, Debug)]
pub struct Dispositivo {
    pub nome: String,
    pub link: String,
}

unsafe fn texto_attr(a: &IMFAttributes, k: &GUID) -> String {
    let mut p = PWSTR::null();
    let mut n = 0u32;
    if a.GetAllocatedString(k, &mut p, &mut n).is_err() || p.is_null() {
        return String::new();
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p.0, n as usize));
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

/// as câmeras de vídeo do Windows (nome e o link simbólico, que identifica cada uma)
unsafe fn ativadores() -> Vec<IMFActivate> {
    let mut at: Option<IMFAttributes> = None;
    if MFCreateAttributes(&mut at, 1).is_err() {
        return Vec::new();
    }
    let Some(at) = at else { return Vec::new() };
    if at.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID).is_err() {
        return Vec::new();
    }
    let mut lista: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut n = 0u32;
    if MFEnumDeviceSources(&at, &mut lista, &mut n).is_err() || lista.is_null() {
        return Vec::new();
    }
    let v: Vec<IMFActivate> = std::slice::from_raw_parts_mut(lista, n as usize).iter_mut().filter_map(|a| a.take()).collect();
    CoTaskMemFree(Some(lista as *const _));
    v
}
pub fn listar() -> Vec<Dispositivo> {
    unsafe {
        ativadores()
            .iter()
            .map(|a| Dispositivo { nome: texto_attr(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME), link: texto_attr(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) })
            .collect()
    }
}

/// o MediaSource da câmera com esse link (ou a primeira)
unsafe fn abrir_fonte(link: &str) -> Result<IMFMediaSource> {
    let lista = ativadores();
    if lista.is_empty() {
        return Err(Error::from(MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED));
    }
    let a = lista.iter().find(|a| texto_attr(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK) == link).unwrap_or(&lista[0]);
    a.ActivateObject::<IMFMediaSource>()
}

/// os ponteiros do COM vão de uma thread MTA para outra (o Media Foundation é livre de threads)
struct Envia<T>(T);
unsafe impl<T> Send for Envia<T> {}

// ======================================================= gravação (MP4)

struct Gravador {
    sw: IMFSinkWriter,
    sv: u32,
    sa: Option<u32>,
    t0: Instant,
    w: u32,
    h: u32,
    espelhar: bool,
    ultimo_v: i64,
    /// áudio: o tempo da 1ª amostra e as amostras escritas desde ela
    audio_t0: Option<i64>,
    audio_n: u64,
    taxa: u32,
    bloco: u32,
    caminho: String,
    falhou: bool,
}
// o gravador passa entre a thread da câmera e a do microfone (MTA as duas; o IMFSinkWriter é livre de threads)
unsafe impl Send for Gravador {}
impl Gravador {
    fn agora(&self) -> i64 {
        (self.t0.elapsed().as_nanos() / 100) as i64
    }
    unsafe fn video(&mut self, q: &Quadro) {
        if self.falhou || q.w < self.w || q.h < self.h {
            return;
        }
        let t = self.agora().max(self.ultimo_v + 1);
        let tam = self.w * self.h * 4;
        let r = (|| -> Result<()> {
            let buf = MFCreateMemoryBuffer(tam)?;
            let mut p: *mut u8 = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            let dst = std::slice::from_raw_parts_mut(p, tam as usize);
            copiar(&q.px, q.w, dst, self.w, self.h, self.espelhar);
            buf.Unlock()?;
            buf.SetCurrentLength(tam)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(t)?;
            s.SetSampleDuration(333_333)?;
            self.sw.WriteSample(self.sv, &s)
        })();
        if r.is_err() {
            self.falhou = true;
        }
        self.ultimo_v = t;
    }
    unsafe fn audio(&mut self, s: &IMFSample) {
        let Some(sa) = self.sa else { return };
        if self.falhou {
            return;
        }
        let Ok(n) = s.GetTotalLength() else { return };
        let quadros = n as u64 / self.bloco.max(1) as u64;
        let t0 = *self.audio_t0.get_or_insert_with(|| (self.t0.elapsed().as_nanos() / 100) as i64);
        let t = t0 + (self.audio_n as i64 * 10_000_000) / self.taxa.max(1) as i64;
        let d = (quadros as i64 * 10_000_000) / self.taxa.max(1) as i64;
        self.audio_n += quadros;
        let _ = s.SetSampleTime(t);
        let _ = s.SetSampleDuration(d);
        if self.sw.WriteSample(sa, s).is_err() {
            self.sa = None; // o vídeo continua sem som
        }
    }
}

/// copia o quadro para `dst` (w x h, que pode ser 1 pixel menor que o quadro para ficar par), espelhado ou não
pub fn copiar(src: &[u8], sw: u32, dst: &mut [u8], w: u32, h: u32, espelhar: bool) {
    let (sw, w, h) = (sw as usize, w as usize, h as usize);
    for y in 0..h {
        let so = y * sw * 4;
        let d = &mut dst[y * w * 4..(y + 1) * w * 4];
        if espelhar {
            for x in 0..w {
                let s = so + (w - 1 - x) * 4;
                d[x * 4..x * 4 + 4].copy_from_slice(&src[s..s + 4]);
            }
        } else {
            d.copy_from_slice(&src[so..so + w * 4]);
        }
    }
}

/// o microfone padrão do Windows (Configurações > Som > Entrada) como MediaSource
unsafe fn microfone() -> Option<IMFMediaSource> {
    let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
    let dev = en.GetDefaultAudioEndpoint(eCapture, eConsole).ok()?;
    let id = dev.GetId().ok()?;
    let mut at: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut at, 2).ok()?;
    let at = at?;
    let r = at.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_GUID).and_then(|_| at.SetString(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_AUDCAP_ENDPOINT_ID, PCWSTR(id.0)));
    CoTaskMemFree(Some(id.0 as *const _));
    r.ok()?;
    MFCreateDeviceSource(&at).ok()
}

/// o leitor do microfone em PCM de 16 bits (taxa e canais que o AAC aceita): (leitor, fonte, taxa, canais)
unsafe fn leitor_audio() -> Option<(IMFSourceReader, IMFMediaSource, u32, u32)> {
    let src = microfone()?;
    let rd = MFCreateSourceReaderFromMediaSource(&src, None).ok();
    let Some(rd) = rd else {
        let _ = src.Shutdown();
        return None;
    };
    let fa = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    let _ = rd.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
    let _ = rd.SetStreamSelection(fa, true);
    let nativo = rd.GetNativeMediaType(fa, 0).ok();
    let canais_n = nativo.as_ref().and_then(|t| t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok()).unwrap_or(2).clamp(1, 2);
    // o AAC do Windows só aceita 44,1 e 48 kHz, 1 ou 2 canais, 16 bits; o leitor converte (reamostra) para isso
    for (taxa, canais) in [(48_000u32, 2u32), (44_100, 2), (48_000, canais_n), (44_100, canais_n)] {
        let Ok(mt) = MFCreateMediaType() else { continue };
        let _ = mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio);
        let _ = mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM);
        let _ = mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
        let _ = mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, taxa);
        let _ = mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, canais);
        let _ = mt.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, canais * 2);
        let _ = mt.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, taxa * canais * 2);
        if rd.SetCurrentMediaType(fa, None, &mt).is_ok() {
            return Some((rd, src, taxa, canais));
        }
    }
    let _ = src.Shutdown();
    None
}

unsafe fn tipo_video(sub: &GUID, w: u32, h: u32) -> Result<IMFMediaType> {
    let mt = MFCreateMediaType()?;
    mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    mt.SetGUID(&MF_MT_SUBTYPE, sub)?;
    mt.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
    mt.SetUINT64(&MF_MT_FRAME_RATE, (30u64 << 32) | 1)?;
    mt.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1u64 << 32) | 1)?;
    mt.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    Ok(mt)
}

/// cria o MP4: vídeo H.264 (entrada RGB32 de cima para baixo) e, se houver microfone, AAC
unsafe fn novo_gravador(caminho: &str, w: u32, h: u32, espelhar: bool, audio: Option<(u32, u32)>) -> Result<Gravador> {
    let mut at: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut at, 1)?;
    let at = at.ok_or_else(|| Error::from(E_FAIL))?;
    // sem MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS: os codificadores da placa de vídeo pedem um gerenciador D3D e alguns
    // falham no BeginWriting sem ele; o H.264 do próprio Windows dá conta de 720p a 30 quadros/s
    at.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
    let p = wz(caminho);
    let sw = MFCreateSinkWriterFromURL(pc(&p), None, &at)?;
    let saida = tipo_video(&MFVideoFormat_H264, w, h)?;
    // ~6 Mbit/s em 720p, proporcional ao tamanho
    saida.SetUINT32(&MF_MT_AVG_BITRATE, ((w * h) as f32 * 6.5).clamp(1_500_000.0, 16_000_000.0) as u32)?;
    let sv = sw.AddStream(&saida)?;
    let entrada = tipo_video(&MFVideoFormat_RGB32, w, h)?;
    entrada.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4)?;
    sw.SetInputMediaType(sv, &entrada, None)?;
    let mut sa = None;
    let (mut taxa, mut bloco) = (48_000, 4);
    if let Some((tx, canais)) = audio {
        let r = (|| -> Result<u32> {
            let o = MFCreateMediaType()?;
            o.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            o.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            o.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            o.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, tx)?;
            o.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, canais)?;
            o.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16_000)?; // 128 kbit/s
            let s = sw.AddStream(&o)?;
            let i = MFCreateMediaType()?;
            i.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            i.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            i.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            i.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, tx)?;
            i.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, canais)?;
            i.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, canais * 2)?;
            i.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, tx * canais * 2)?;
            sw.SetInputMediaType(s, &i, None)?;
            Ok(s)
        })();
        if let Ok(s) = r {
            sa = Some(s);
            taxa = tx;
            bloco = canais * 2;
        }
    }
    sw.BeginWriting()?;
    Ok(Gravador { sw, sv, sa, t0: Instant::now(), w, h, espelhar, ultimo_v: -1, audio_t0: None, audio_n: 0, taxa, bloco, caminho: caminho.to_string(), falhou: false })
}

// ======================================================= a thread da câmera

#[derive(Default)]
struct Pedido {
    /// gravar neste arquivo (espelhado?)
    comecar: Option<(String, bool)>,
    parar: bool,
}

pub struct Camera {
    pub quadro: Arc<Mutex<Quadro>>,
    pub pendente: Arc<AtomicBool>,
    sair: Arc<AtomicBool>,
    pedido: Arc<Mutex<Pedido>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Camera {
    /// abre a câmera `link` (vazio = a primeira) e começa a mandar quadros para a janela `h`
    pub fn abrir(link: &str, h: HWND) -> Camera {
        let quadro = Arc::new(Mutex::new(Quadro::default()));
        let pendente = Arc::new(AtomicBool::new(false));
        let sair = Arc::new(AtomicBool::new(false));
        let pedido = Arc::new(Mutex::new(Pedido::default()));
        let (q, p, s, pd, l, hh) = (quadro.clone(), pendente.clone(), sair.clone(), pedido.clone(), link.to_string(), h.0 as usize);
        let thread = std::thread::Builder::new().name("camera".into()).spawn(move || unsafe { rodar(&l, hh, q, p, s, pd) }).ok();
        Camera { quadro, pendente, sair, pedido, thread }
    }
    pub fn gravar(&self, caminho: &str, espelhar: bool) {
        let mut p = self.pedido.lock().unwrap_or_else(|e| e.into_inner());
        p.comecar = Some((caminho.to_string(), espelhar));
        p.parar = false;
    }
    pub fn parar_gravacao(&self) {
        let mut p = self.pedido.lock().unwrap_or_else(|e| e.into_inner());
        p.comecar = None;
        p.parar = true;
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        self.parar_gravacao();
        self.sair.store(true, Ordering::SeqCst);
        // o ReadSample volta em até um quadro (~33 ms); uma câmera travada no driver não prende a janela: depois de
        // 3 s a thread fica solta e sai sozinha quando o driver devolver
        if let Some(t) = self.thread.take() {
            let t0 = Instant::now();
            while !t.is_finished() && t0.elapsed().as_secs() < 3 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

/// os MP4 que ainda estão sendo fechados (Finalize numa thread)
static FINALIZANDO: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// ao sair do app: espera os vídeos terminarem de ser gravados (até `max_s`), senão o MP4 fica sem o índice e não abre
pub fn aguardar_gravacoes(max_s: u64) {
    let t0 = Instant::now();
    while FINALIZANDO.load(Ordering::SeqCst) > 0 && t0.elapsed().as_secs() < max_s {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

fn avisa(h: usize, m: u32, w: usize, l: isize) {
    unsafe {
        let _ = PostMessageW(HWND(h as *mut _), m, WPARAM(w), LPARAM(l));
    }
}

/// o tipo nativo mais perto de 1280 x 720 (sem passar de 1920 x 1080), de preferência a 25 quadros/s ou mais
unsafe fn melhor_tipo(rd: &IMFSourceReader, vs: u32) -> Option<IMFMediaType> {
    let mut melhor: Option<(f64, IMFMediaType)> = None;
    for i in 0..200 {
        let Ok(t) = rd.GetNativeMediaType(vs, i) else { break };
        let Ok(fs) = t.GetUINT64(&MF_MT_FRAME_SIZE) else { continue };
        let (w, h) = ((fs >> 32) as f64, (fs & 0xFFFF_FFFF) as f64);
        if w < 160.0 || h < 120.0 {
            continue;
        }
        let fps = t.GetUINT64(&MF_MT_FRAME_RATE).ok().map(|r| (r >> 32) as f64 / ((r & 0xFFFF_FFFF) as f64).max(1.0)).unwrap_or(30.0);
        let mut nota = ((w * h) / (1280.0 * 720.0)).ln().abs();
        if w * h > 1920.0 * 1080.0 {
            nota += 3.0;
        }
        if fps < 24.0 {
            nota += 2.0;
        }
        if (w / h - 16.0 / 9.0).abs() > 0.05 {
            nota += 0.3; // 4:3 vale, mas o 16:9 enche a janela como no Mac
        }
        if melhor.as_ref().map(|m| nota < m.0).unwrap_or(true) {
            melhor = Some((nota, t));
        }
    }
    melhor.map(|m| m.1)
}

/// BGRA de cima para baixo a partir de uma amostra RGB32 (o leitor pode entregar de baixo para cima)
unsafe fn ler_quadro(s: &IMFSample, w: u32, h: u32, padrao: i32, q: &mut Quadro) -> bool {
    let Ok(buf) = s.ConvertToContiguousBuffer() else { return false };
    let n = (w * h * 4) as usize;
    if q.px.len() != n {
        q.px = vec![0u8; n];
    }
    let linha = (w * 4) as usize;
    let mut copiou = false;
    if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
        let mut p: *mut u8 = std::ptr::null_mut();
        let mut pitch = 0i32;
        if b2.Lock2D(&mut p, &mut pitch).is_ok() && !p.is_null() {
            for y in 0..h as isize {
                let src = std::slice::from_raw_parts(p.offset(y * pitch as isize), linha);
                q.px[y as usize * linha..(y as usize + 1) * linha].copy_from_slice(src);
            }
            let _ = b2.Unlock2D();
            copiou = true;
        }
    }
    if !copiou {
        let mut p: *mut u8 = std::ptr::null_mut();
        let mut len = 0u32;
        if buf.Lock(&mut p, None, Some(&mut len)).is_err() || p.is_null() {
            return false;
        }
        let pitch = if padrao == 0 { linha as i32 } else { padrao };
        if (len as usize) < pitch.unsigned_abs() as usize * h as usize {
            let _ = buf.Unlock();
            return false;
        }
        for y in 0..h as usize {
            let sy = if pitch >= 0 { y } else { h as usize - 1 - y };
            let so = sy * pitch.unsigned_abs() as usize;
            q.px[y * linha..(y + 1) * linha].copy_from_slice(std::slice::from_raw_parts(p.add(so), linha));
        }
        let _ = buf.Unlock();
    }
    for a in q.px.iter_mut().skip(3).step_by(4) {
        *a = 255;
    }
    q.w = w;
    q.h = h;
    q.n += 1;
    true
}

unsafe fn rodar(link: &str, h: usize, quadro: Arc<Mutex<Quadro>>, pendente: Arc<AtomicBool>, sair: Arc<AtomicBool>, pedido: Arc<Mutex<Pedido>>) {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    avisa(h, WM_ESTADO, Estado::Iniciando as usize, 0);
    let src = match abrir_fonte(link) {
        Ok(s) => s,
        Err(e) => {
            let est = if ativadores().is_empty() { Estado::SemCamera } else { estado_do_erro(&e) };
            avisa(h, WM_ESTADO, est as usize, e.code().0 as isize);
            return;
        }
    };
    let rd = (|| -> Result<IMFSourceReader> {
        let mut at: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut at, 1)?;
        let at = at.ok_or_else(|| Error::from(E_FAIL))?;
        at.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?; // YUY2/NV12/MJPG -> RGB32 no próprio leitor
        MFCreateSourceReaderFromMediaSource(&src, &at)
    })();
    let rd = match rd {
        Ok(r) => r,
        Err(e) => {
            let _ = src.Shutdown();
            avisa(h, WM_ESTADO, estado_do_erro(&e) as usize, e.code().0 as isize);
            return;
        }
    };
    let vs = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    if let Some(t) = melhor_tipo(&rd, vs) {
        let _ = rd.SetCurrentMediaType(vs, None, &t);
    }
    let rgb = MFCreateMediaType().and_then(|mt| {
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        rd.SetCurrentMediaType(vs, None, &mt)
    });
    if let Err(e) = rgb {
        let _ = src.Shutdown();
        avisa(h, WM_ESTADO, estado_do_erro(&e) as usize, e.code().0 as isize);
        return;
    }
    let (mut w, mut hh, mut padrao) = (0u32, 0u32, 0i32);
    let ler_tipo = |w: &mut u32, hh: &mut u32, padrao: &mut i32| {
        if let Ok(t) = rd.GetCurrentMediaType(vs) {
            if let Ok(fs) = t.GetUINT64(&MF_MT_FRAME_SIZE) {
                *w = (fs >> 32) as u32;
                *hh = (fs & 0xFFFF_FFFF) as u32;
            }
            *padrao = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|v| v as i32).unwrap_or(0);
        }
    };
    ler_tipo(&mut w, &mut hh, &mut padrao);
    let mut local = Quadro::default();
    let mut pronta = false;
    let mut grav: Option<Arc<Mutex<Option<Gravador>>>> = None;
    let mut audio_sair: Option<Arc<AtomicBool>> = None;
    let mut audio_thread: Option<std::thread::JoinHandle<()>> = None;
    let fim = |grav: &mut Option<Arc<Mutex<Option<Gravador>>>>, audio_sair: &mut Option<Arc<AtomicBool>>, audio_thread: &mut Option<std::thread::JoinHandle<()>>| {
        // para o microfone, tira o gravador e fecha o MP4 numa thread (o Finalize demora com vídeos longos)
        if let Some(s) = audio_sair.take() {
            s.store(true, Ordering::SeqCst);
        }
        if let Some(t) = audio_thread.take() {
            let _ = t.join();
        }
        let Some(g) = grav.take().and_then(|g| g.lock().unwrap_or_else(|e| e.into_inner()).take()) else { return };
        let g = Envia(g);
        FINALIZANDO.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let g = g;
            let ok = !g.0.falhou && g.0.ultimo_v >= 0 && g.0.sw.Finalize().is_ok();
            if !ok {
                let _ = std::fs::remove_file(&g.0.caminho);
            }
            let p = Box::into_raw(Box::new(g.0.caminho.clone()));
            if PostMessageW(HWND(h as *mut _), WM_GRAVADO, WPARAM(ok as usize), LPARAM(p as isize)).is_err() {
                drop(Box::from_raw(p));
            }
            FINALIZANDO.fetch_sub(1, Ordering::SeqCst);
        });
    };
    while !sair.load(Ordering::SeqCst) {
        // pedidos da interface: começar ou parar a gravação
        let (comecar, parar) = {
            let mut p = pedido.lock().unwrap_or_else(|e| e.into_inner());
            (p.comecar.take(), std::mem::take(&mut p.parar))
        };
        if parar {
            fim(&mut grav, &mut audio_sair, &mut audio_thread);
        }
        if let Some((caminho, espelhar)) = comecar {
            if grav.is_none() && w >= 2 && hh >= 2 {
                let mic = leitor_audio();
                match novo_gravador(&caminho, w & !1, hh & !1, espelhar, mic.as_ref().map(|m| (m.2, m.3))) {
                    Ok(g) => {
                        let tem_som = g.sa.is_some();
                        let arc = Arc::new(Mutex::new(Some(g)));
                        match mic {
                            Some((ard, asrc, _, _)) if tem_som => {
                                let s = Arc::new(AtomicBool::new(false));
                                let (s2, a2, pack) = (s.clone(), arc.clone(), Envia((ard, asrc)));
                                audio_thread = std::thread::Builder::new()
                                    .name("microfone".into())
                                    .spawn(move || {
                                        let pack = pack;
                                        ler_microfone(pack.0 .0, pack.0 .1, a2, s2)
                                    })
                                    .ok();
                                audio_sair = Some(s);
                            }
                            Some((_, asrc, _, _)) => {
                                let _ = asrc.Shutdown();
                            }
                            None => {}
                        }
                        grav = Some(arc);
                    }
                    Err(_) => {
                        if let Some((_, asrc, _, _)) = mic {
                            let _ = asrc.Shutdown();
                        }
                        let p = Box::into_raw(Box::new(caminho));
                        if PostMessageW(HWND(h as *mut _), WM_GRAVADO, WPARAM(0), LPARAM(p as isize)).is_err() {
                            drop(Box::from_raw(p));
                        }
                    }
                }
            }
        }
        let (mut flags, mut ts) = (0u32, 0i64);
        let mut s: Option<IMFSample> = None;
        if let Err(e) = rd.ReadSample(vs, 0, None, Some(&mut flags), Some(&mut ts), Some(&mut s)) {
            avisa(h, WM_ESTADO, estado_do_erro(&e) as usize, e.code().0 as isize);
            break;
        }
        if flags & (MF_SOURCE_READERF_ERROR.0 as u32 | MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            avisa(h, WM_ESTADO, Estado::SemCamera as usize, 0);
            break;
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            ler_tipo(&mut w, &mut hh, &mut padrao);
        }
        let Some(s) = s else { continue };
        if w == 0 || hh == 0 || !ler_quadro(&s, w, hh, padrao, &mut local) {
            continue;
        }
        if !pronta {
            pronta = true;
            avisa(h, WM_ESTADO, Estado::Pronta as usize, 0);
        }
        if let Some(g) = &grav {
            if let Some(g) = g.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                g.video(&local);
            }
        }
        {
            let mut q = quadro.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::swap(&mut *q, &mut local);
            local.n = q.n;
        }
        if !pendente.swap(true, Ordering::SeqCst) {
            avisa(h, WM_QUADRO, 0, 0);
        }
    }
    fim(&mut grav, &mut audio_sair, &mut audio_thread);
    let _ = src.Shutdown();
}

/// a thread do microfone: lê PCM e entrega ao gravador até `sair`
fn ler_microfone(rd: IMFSourceReader, src: IMFMediaSource, g: Arc<Mutex<Option<Gravador>>>, sair: Arc<AtomicBool>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let fa = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        while !sair.load(Ordering::SeqCst) {
            let mut flags = 0u32;
            let mut s: Option<IMFSample> = None;
            if rd.ReadSample(fa, 0, None, Some(&mut flags), None, Some(&mut s)).is_err() || flags & (MF_SOURCE_READERF_ERROR.0 as u32 | MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                break;
            }
            let Some(s) = s else { continue };
            if let Some(g) = g.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                g.audio(&s);
            } else {
                break;
            }
        }
        let _ = src.Shutdown();
    }
}
