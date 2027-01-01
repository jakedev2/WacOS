//! quicklook.cpp: o Quick Look do Shell, como no Mac: espaço num arquivo da mesa (ou da pilha de Downloads, ou ⌘Y/Ctrl+Y
//! no Spotlight) abre um painel só com a prévia do arquivo; espaço ou Esc fecha. A prévia é a foto inteira (até o tamanho
//! da tela), a 1ª página do PDF, o SVG, o texto (com rolagem), vídeo e música (MFPlay com a barra do QuickTime), Word/
//! PowerPoint/Excel pelo "preview handler" do Windows, ou a miniatura do Windows. Barra de cima: fechar à esquerda, nome
//! no meio, "Abrir com <app>" à direita. Arrasta pela barra (Golden Gate: pelo painel todo).
//! Modo foto: --painel=quicklook:<arquivo> (lê o arquivo; nada é gravado).
#![allow(dead_code)]

use comum::windows::core::*;
use comum::windows::Data::Pdf::*;
use comum::windows::Storage::Streams::InMemoryRandomAccessStream;
use comum::windows::Storage::StorageFile;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Media::MediaFoundation::*;
use comum::windows::Win32::Storage::FileSystem::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Threading::GetCurrentProcessId;
use comum::windows::Win32::System::Time::FileTimeToSystemTime;
use comum::windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::UI::Color;
use comum::*;

use crate::{anim, apps, backdrop, dica, liquid, log, shell, ui};

const WM_QL_READY: u32 = WM_APP + 91;
/// quadro da animação de abrir e fechar (relógio da tela)
const WM_QL_FRAME: u32 = WM_APP + 141;
/// evento do MFPlay (vídeo/música pronto, terminou, erro)
const WM_QL_MEDIA: u32 = WM_APP + 92;
/// o tamanho de uma pasta, somado numa thread (pode demorar em pastas grandes)
const WM_QL_PASTA: u32 = WM_APP + 93;
const BAR: f32 = 38.0;
const R: f32 = 12.0;
const PAD: f32 = 0.0;
/// cantos do painel Golden Gate (a foto: 15, concêntrica com a moldura de 5)
const GG_R: f32 = 20.0;
/// a barra do vídeo fica a 20 do fundo da moldura
const CTL_DOWN: f32 = 20.0;
/// MFP_POSITIONTYPE_100NS (GUID_NULL)
const POS100NS: GUID = GUID::zeroed();

#[derive(Default)]
struct S {
    wnd: HWND,
    s: ui::Surface,
    path: String,
    name: String,
    app: String,
    text: Vec<u16>,
    iw: u32,
    ih: u32,
    px: Vec<u8>,
    bmp: Option<ID2D1Bitmap>,
    bmp_rt: usize,
    gen: i32,
    loading: bool,
    hover_close: bool,
    hover_open: bool,
    tf_title: Option<IDWriteTextFormat>,
    tf_btn: Option<IDWriteTextFormat>,
    tf_text: Option<IDWriteTextFormat>,
    close_r: RectF,
    open_r: RectF,
    share_r: RectF,
    // Golden Gate: vidro fosco de verdade numa janela atrás (back), com o desenho dentro do vidro; a wnd (camadas,
    // quase invisível) só recebe o mouse e o teclado
    back: HWND,
    glass: bool,
    hover_share: bool,
    hover_full: bool,
    hover_rot: bool,
    hover_mark: bool,
    /// botão de tela cheia: a prévia ocupa o monitor
    full: bool,
    full_r: RectF,
    rot_r: RectF,
    mark_r: RectF,
    // zoom das fotos (issue #8): a roda amplia em volta do ponteiro (1 = cabe, até 8×); ampliada, arrastar move a foto
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    panning: bool,
    pan_from: POINT,
    pan_x0: f32,
    pan_y0: f32,
    /// onde a foto foi desenhada por último (DIP da janela)
    body_r: RectF,
    /// a foto preenche a moldura (Golden Gate fora da tela cheia) ou cabe nela
    body_fill: bool,
    // texto com rolagem (issue #8): a roda, as setas e Page Up/Down rolam, com a barrinha fina do Mac
    text_y: f32,
    text_lay: Option<IDWriteTextLayout>,
    text_lay_w: f32,
    text_h: f32,
    dragging: bool,
    drag_from: POINT,
    drag_org: POINT,
    // vídeo e música (Golden Gate): o MFPlay toca numa janela própria por cima do vidro (vid) e a barra do QuickTime
    // fica numa janela em camadas (ctl)
    mp: Option<IMFPMediaPlayer>,
    mcb: Option<IMFPMediaPlayerCallback>,
    vid: HWND,
    ctl: HWND,
    ctl_back: HWND,
    media: bool,
    has_video: bool,
    scrub: bool,
    ended: bool,
    mp_video: bool,
    vol: f32,
    vol_drag: bool,
    ctl_move_at: u32,
    vhits: Vec<barravideo::Hit>,
    ctl_restack: bool,
    tf_l: Option<IDWriteTextFormat>,
    tf_r: Option<IDWriteTextFormat>,
    last_media: RECT,
    /// sem prévia (pasta, arquivo sem miniatura): ícone grande e informações
    is_icon: bool,
    kind: String,
    info: String,
    date: String,
    /// pasta fora do Golden Gate e do Leopard: o painel do Quick Look do Mac para pastas (ícone à esquerda, nome,
    /// "tamanho, itens" e "Modificado em" à direita)
    pasta: bool,
    pasta_itens: String,
    // abrir e fechar animados (Golden Gate)
    ql_op: f32,
    ql_sc: f32,
    ql_anim_t0: f64,
    ql_anim_out: bool,
    away: i32,
    /// a folha de Compartilhar aberta por aqui e quando foi pedida (ver folha_passo)
    folha: Folha,
    folha_em: u32,
    folha_pid: u32,
    // Word, PowerPoint, Excel: o preview handler do Windows numa janela comum por cima do vidro (ph_wnd)
    ph: Option<IPreviewHandler>,
    ph_wnd: HWND,
    handler: bool,
    skip_handler: bool,
    open_exe: String,
    /// modo foto: escala e a área de trabalho imaginada (px)
    foto_k: f32,
    foto_work: RECT,
}
static SS: Global<Option<S>> = Global::new(None);
fn s() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { zoom: 1.0, vol: 1.0, ql_op: 1.0, ql_sc: 1.0, ql_anim_t0: -1.0, ctl_restack: true, close_r: rf(0.0, 0.0, 0.0, 0.0), open_r: rf(0.0, 0.0, 0.0, 0.0), share_r: rf(0.0, 0.0, 0.0, 0.0), full_r: rf(0.0, 0.0, 0.0, 0.0), rot_r: rf(0.0, 0.0, 0.0, 0.0), mark_r: rf(0.0, 0.0, 0.0, 0.0), body_r: rf(0.0, 0.0, 0.0, 0.0), ..Default::default() })
}
fn sc() -> f32 {
    if s().foto_k > 0.0 {
        return s().foto_k;
    }
    ui::scale(s().wnd)
}
fn inr(r: &RectF, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
fn win_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}
fn visible(h: HWND) -> bool {
    !h.0.is_null() && unsafe { IsWindowVisible(h) }.as_bool()
}
// ---- texto
fn texto_solta() {
    let st = s();
    st.text_lay = None;
    st.text_y = 0.0;
    st.text_h = 0.0;
}
unsafe fn draw_texto(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, body: RectF, px: f32, py: f32, dark: bool) {
    let st = s();
    let w_ = (body.right - body.left - 2.0 * px).max(10.0);
    let vis = body.bottom - body.top;
    if st.text_lay.is_none() || (st.text_lay_w - w_).abs() > 0.5 {
        st.text_lay = None;
        let n = st.text.len().min(300_000);
        if let Some(tf) = &st.tf_text {
            st.text_lay = ui::dw().CreateTextLayout(&st.text[..n], tf, w_, 1e7).ok();
        }
        st.text_lay_w = w_;
        st.text_h = 0.0;
        if let Some(l) = &st.text_lay {
            // o formato pode vir centrado: aqui é do topo, à esquerda, quebrando nas palavras
            let _ = l.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
            let _ = comum::cjk::alinhar(l, DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = comum::cjk::quebrar(l, DWRITE_WORD_WRAPPING_WRAP);
            let mut tm = DWRITE_TEXT_METRICS::default();
            if l.GetMetrics(&mut tm).is_ok() {
                st.text_h = tm.height;
            }
        }
    }
    let Some(l) = &st.text_lay else { return };
    let max_y = (st.text_h + 2.0 * py - vis).max(0.0);
    st.text_y = st.text_y.clamp(0.0, max_y);
    rt.DrawTextLayout(pt(body.left + px, body.top + py - st.text_y), l, br, D2D1_DRAW_TEXT_OPTIONS_CLIP);
    if max_y > 0.0 {
        // a barrinha de rolagem
        let tot = st.text_h + 2.0 * py;
        let th = (vis * vis / tot).max(28.0);
        let ty = body.top + 3.0 + (vis - 6.0 - th) * (st.text_y / max_y);
        let old = br.GetColor();
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.35) } else { col(0.0, 0.0, 0.0, 0.30) });
        rt.FillRoundedRectangle(&rr(rf(body.right - 8.0, ty, body.right - 3.5, ty + th), 2.25, 2.25), br);
        br.SetColor(&old);
    }
}
/// true se andou
fn texto_rola(dy: f32) -> bool {
    let st = s();
    if st.text.is_empty() {
        return false;
    }
    let y0 = st.text_y;
    st.text_y = (st.text_y + dy).max(0.0); // o teto é preso no desenho (depende do tamanho do painel)
    st.text_y != y0 || dy > 0.0
}
/// o retângulo da foto no corpo, com o zoom e o deslocamento (que fica preso: a foto não sai da moldura)
fn photo_rect(body: RectF, iw: u32, ih: u32, fill: bool) -> RectF {
    let st = s();
    let (bw, bh) = (body.right - body.left, body.bottom - body.top);
    if iw == 0 || ih == 0 || bw <= 0.0 || bh <= 0.0 {
        return body;
    }
    let k = if fill { (bw / iw as f32).max(bh / ih as f32) } else { (bw / iw as f32).min(bh / ih as f32) } * st.zoom;
    let (w_, h) = (iw as f32 * k, ih as f32 * k);
    let (mx, my) = (((w_ - bw) / 2.0).max(0.0), ((h - bh) / 2.0).max(0.0));
    st.pan_x = st.pan_x.clamp(-mx, mx);
    st.pan_y = st.pan_y.clamp(-my, my);
    let (x, y) = (body.left + (bw - w_) / 2.0 + st.pan_x, body.top + (bh - h) / 2.0 + st.pan_y);
    rf(x, y, x + w_, y + h)
}
fn zoom_reset() {
    let st = s();
    st.zoom = 1.0;
    st.pan_x = 0.0;
    st.pan_y = 0.0;
    st.panning = false;
}
fn lower_ext(p: &str) -> String {
    let n = p.rsplit(['\\', '/']).next().unwrap_or(p);
    n.rfind('.').map(|i| n[i..].to_lowercase()).unwrap_or_default()
}
fn is_media_path(p: &str) -> Option<bool> {
    let x = lower_ext(p);
    if [".mp4", ".mov", ".m4v", ".mkv", ".avi", ".wmv", ".webm"].contains(&x.as_str()) {
        return Some(true);
    }
    if [".mp3", ".m4a", ".flac", ".wav", ".aac", ".ogg", ".wma", ".aif", ".aiff", ".opus"].contains(&x.as_str()) {
        return Some(false);
    }
    None
}
#[implement(IMFPMediaPlayerCallback)]
struct MediaCb;
impl IMFPMediaPlayerCallback_Impl for MediaCb_Impl {
    fn OnMediaPlayerEvent(&self, e: *const MFP_EVENT_HEADER) {
        unsafe {
            let Some(e) = e.as_ref() else { return };
            let w_ = FindWindowW(w!("ShellQuickLook"), None).unwrap_or_default();
            if e.eEventType == MFP_EVENT_TYPE_MEDIAITEM_CREATED {
                // o arquivo abriu fora da thread da interface (CreateMediaItemFromURL assíncrono): entra no player agora
                let c = &*(e as *const MFP_EVENT_HEADER as *const MFP_MEDIAITEM_CREATED_EVENT);
                let ok = e.hrEvent.is_ok()
                    && match (e.pMediaPlayer.as_ref(), c.pMediaItem.as_ref()) {
                        (Some(mp), Some(item)) => mp.SetMediaItem(item).is_ok(),
                        _ => false,
                    };
                if !ok {
                    let _ = PostMessageW(w_, WM_QL_MEDIA, WPARAM(3), LPARAM(if e.hrEvent.is_err() { e.hrEvent.0 } else { E_FAIL.0 } as isize));
                }
            } else if e.eEventType == MFP_EVENT_TYPE_MEDIAITEM_SET {
                let _ = PostMessageW(w_, WM_QL_MEDIA, WPARAM(1), LPARAM(e.hrEvent.is_err() as isize));
            } else if e.eEventType == MFP_EVENT_TYPE_PLAYBACK_ENDED {
                let _ = PostMessageW(w_, WM_QL_MEDIA, WPARAM(2), LPARAM(0));
            } else if e.eEventType == MFP_EVENT_TYPE_ERROR {
                let _ = PostMessageW(w_, WM_QL_MEDIA, WPARAM(3), LPARAM(e.hrEvent.0 as isize));
            }
        }
    }
}
fn m_pos() -> f64 {
    s().mp.as_ref().and_then(|m| unsafe { m.GetPosition(&POS100NS).ok() }).and_then(|v| i64::try_from(&v).ok()).map(|v| v as f64 / 1e7).unwrap_or(0.0)
}
fn m_len() -> f64 {
    s().mp.as_ref().and_then(|m| unsafe { m.GetDuration(&POS100NS).ok() }).and_then(|v| u64::try_from(&v).ok()).map(|v| v as f64 / 1e7).unwrap_or(0.0)
}
fn m_playing() -> bool {
    s().mp.as_ref().and_then(|m| unsafe { m.GetState().ok() }).is_some_and(|x| x == MFP_MEDIAPLAYER_STATE_PLAYING)
}
fn m_seek(sec: f64) {
    let Some(mp) = s().mp.clone() else { return };
    let len = m_len();
    let sec = comum::media_seek_position(sec, len);
    let v = PROPVARIANT::from((sec * 1e7) as i64);
    unsafe {
        let _ = mp.SetPosition(&POS100NS, &v);
    }
    s().ended = false;
}
fn m_toggle() {
    let Some(mp) = s().mp.clone() else { return };
    unsafe {
        if m_playing() {
            let _ = mp.Pause();
        } else {
            if s().ended {
                m_seek(0.0);
            }
            let _ = mp.Play();
        }
    }
}
fn media_stop() {
    let st = s();
    unsafe {
        if let Some(mp) = st.mp.take() {
            let _ = mp.Shutdown();
        }
        st.media = false;
        st.has_video = false;
        st.scrub = false;
        st.ended = false;
        for h in [st.vid, st.ctl, st.ctl_back] {
            if !h.0.is_null() {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
        if !st.wnd.0.is_null() {
            let _ = KillTimer(st.wnd, 7);
            let _ = KillTimer(st.wnd, 11);
        }
    }
}
// ---- abrir e fechar animados, como o painel do Mac: abre crescendo de 94% com a opacidade subindo (180 ms) e fecha
// sumindo e encolhendo um pouco (130 ms). É o vidro inteiro (o desenho está dentro dele) que anima.
fn apply_fade() {
    let st = s();
    if st.back.0.is_null() {
        return;
    }
    let wr = win_rect(st.wnd);
    backdrop::fade(st.back, st.ql_op, st.ql_sc, (wr.right - wr.left) as f32 / 2.0, (wr.bottom - wr.top) as f32 / 2.0);
}
fn anim_step() {
    let st = s();
    if st.ql_anim_t0 < 0.0 {
        return;
    }
    let dur = if st.ql_anim_out { 130.0 } else { 180.0 };
    let t = ((anim::now() - st.ql_anim_t0) / dur).clamp(0.0, 1.0) as f32;
    let e = 1.0 - (1.0 - t).powi(3); // sai rápido e assenta
    if st.ql_anim_out {
        st.ql_op = 1.0 - e;
        st.ql_sc = 1.0 - 0.04 * e;
    } else {
        st.ql_op = e;
        st.ql_sc = 0.94 + 0.06 * e;
    }
    apply_fade();
    if t >= 1.0 {
        ui::frame_clock(st.wnd, WM_QL_FRAME, false);
        st.ql_anim_t0 = -1.0;
        st.ql_op = 1.0;
        st.ql_sc = 1.0;
        if st.ql_anim_out {
            st.ql_anim_out = false;
            close_now();
        } else {
            apply_fade();
        }
    }
}
fn anim_start(out: bool) {
    let st = s();
    st.ql_anim_out = out;
    st.ql_anim_t0 = anim::now();
    ui::frame_clock(st.wnd, WM_QL_FRAME, true);
}
/// por cima do Finder (como o painel do Mac): "sempre visível" enquanto a janela da frente é do Finder ou do próprio
/// Shell; trocando para outro app, volta a ser uma janela comum
fn want_top() -> bool {
    unsafe {
        let f = GetForegroundWindow();
        if f.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(f, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return true;
        }
        // pela classe da janela do Finder (ArquivosJanela...), não pelo nome do .exe (que muda ao instalar)
        let mut c = [0u16; 64];
        let n = GetClassNameW(GetAncestor(f, GA_ROOT), &mut c);
        String::from_utf16_lossy(&c[..n.max(0) as usize]).starts_with("Arquivos")
    }
}
fn is_topmost(h: HWND) -> bool {
    unsafe { GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 }
}
#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Folha {
    #[default]
    Nao,
    Pedida,
    Aberta,
}
/// a folha de Compartilhar é de outro processo: com ela na frente, o Quick Look (o dono dela) não pode fechar. Acaba
/// quando a janela da frente deixa de ser a dela, ou se ela não apareceu em 10 s
fn folha_passo(f: Folha, nossa_na_frente: bool, a_folha: bool, ha_ms: u32) -> Folha {
    match f {
        Folha::Pedida if !nossa_na_frente => Folha::Aberta,
        Folha::Pedida if ha_ms > 10_000 => Folha::Nao,
        Folha::Aberta if !a_folha => Folha::Nao,
        f => f,
    }
}
fn keep_top() {
    let st = s();
    if !visible(st.wnd) {
        return;
    }
    let want = want_top();
    // como no Mac: saiu do Finder (outro app na frente), o Quick Look fecha. Duas leituras seguidas (0,6 s)
    unsafe {
        if st.folha != Folha::Nao {
            let (f, mut pid) = (GetForegroundWindow(), 0u32);
            GetWindowThreadProcessId(f, Some(&mut pid));
            let antes = st.folha;
            st.folha = folha_passo(antes, want || f.0.is_null(), f.0.is_null() || pid == st.folha_pid, GetTickCount().wrapping_sub(st.folha_em));
            if antes == Folha::Pedida && st.folha == Folha::Aberta {
                st.folha_pid = pid;
            }
        }
        if !want && st.folha == Folha::Nao && !GetForegroundWindow().0.is_null() {
            st.away += 1;
            if st.away >= 2 {
                st.away = 0;
                close();
                return;
            }
        } else {
            st.away = 0;
        }
        if want != is_topmost(st.wnd) {
            let _ = SetWindowPos(st.wnd, if want { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            sync_back();
        }
    }
}
fn is_text_file(p: &str) -> bool {
    comum::is_quicklook_text_ext(&lower_ext(p))
}
fn read_text(p: &str) -> Vec<u16> {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(p) else { return Vec::new() };
    let mut b = vec![0u8; 1024 * 1024]; // com rolagem dá para ver o arquivo inteiro (até 1 MB)
    let mut n = 0;
    while n < b.len() {
        match f.read(&mut b[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    if n == b.len() {
        // cortado no meio de uma letra UTF-8
        let mut k = 0;
        while n > 0 && k < 4 && b[n - 1] & 0x80 != 0 {
            n -= 1;
            k += 1;
        }
    }
    b.truncate(n);
    if n >= 2 && b[0] == 0xFF && b[1] == 0xFE {
        return b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    }
    let off = if n >= 3 && b[..3] == [0xEF, 0xBB, 0xBF] { 3 } else { 0 };
    match std::str::from_utf8(&b[off..]) {
        Ok(s_) => s_.encode_utf16().collect(),
        Err(_) => unsafe {
            let len = MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), &b[off..], None);
            let mut out = vec![0u16; len.max(0) as usize];
            MultiByteToWideChar(CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), &b[off..], Some(&mut out));
            out
        },
    }
}
// ---- PDF e SVG (issue #8): viram a "foto" da prévia
fn is_pdf(p: &str) -> bool {
    lower_ext(p) == ".pdf"
}
fn is_svg(p: &str) -> bool {
    let x = lower_ext(p);
    x == ".svg" || x == ".svgz"
}
/// PNG/BMP de um IStream -> BGRA pré-multiplicado
fn decode_stream(st: &IStream) -> Option<ui::Img> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let dec = wic.CreateDecoderFromStream(st, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = wic.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w_, mut h) = (0, 0);
        cv.GetSize(&mut w_, &mut h).ok()?;
        if w_ == 0 || h == 0 {
            return None;
        }
        let mut px = vec![0u8; w_ as usize * h as usize * 4];
        cv.CopyPixels(std::ptr::null(), w_ * 4, &mut px).ok()?;
        Some(ui::Img { w: w_, h, px })
    }
}
/// 1ª página do PDF pelo Windows.Data.Pdf (o mesmo da Pré-Visualização), com o lado maior em max_side px, fundo branco.
/// O WinRT espera com .get(): roda numa thread MTA própria
fn load_pdf(path: &str, max_side: u32) -> Option<ui::Img> {
    let p = path.to_string();
    std::thread::spawn(move || -> Option<ui::Img> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        (|| -> Result<Option<ui::Img>> {
            let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(&p))?.get()?;
            let doc = PdfDocument::LoadFromFileAsync(&file)?.get()?;
            if doc.PageCount()? == 0 {
                return Ok(None);
            }
            let page = doc.GetPage(0)?;
            let sz = page.Size()?;
            let ms = InMemoryRandomAccessStream::new()?;
            let opt = PdfPageRenderOptions::new()?;
            if sz.Width >= sz.Height {
                opt.SetDestinationWidth(max_side)?;
            } else {
                opt.SetDestinationHeight(max_side)?;
            }
            opt.SetBackgroundColor(Color { A: 255, R: 255, G: 255, B: 255 })?;
            page.RenderWithOptionsToStreamAsync(&ms, &opt)?.get()?;
            ms.Seek(0)?;
            let st: IStream = unsafe { CreateStreamOverRandomAccessStream(&ms.cast::<IUnknown>()?)? };
            Ok(decode_stream(&st))
        })()
        .ok()
        .flatten()
    })
    .join()
    .ok()
    .flatten()
}
/// SVG pelo SVG do Direct2D (ID2D1DeviceContext5), desenhado num bitmap WIC com o lado maior em max_side px
fn load_svg(path: &str, max_side: u32) -> Option<ui::Img> {
    unsafe {
        let st = SHCreateStreamOnFileEx(pc(&wz(path)), (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None).ok()?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let fac = ui::d2d();
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, ..Default::default() };
        // o tamanho: viewBox, ou width/height; sem nada, 512 × 512
        let (mut vw, mut vh) = (512f32, 512f32);
        {
            let b1 = wic.CreateBitmap(8, 8, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad).ok()?;
            let rt1 = fac.CreateWicBitmapRenderTarget(&b1, &props).ok()?;
            let dc: ID2D1DeviceContext5 = rt1.cast().ok()?;
            let doc = dc.CreateSvgDocument(&st, D2D_SIZE_F { width: 512.0, height: 512.0 }).ok()?;
            if let Ok(root) = doc.GetRoot() {
                let mut vb = D2D1_SVG_VIEWBOX::default();
                if root.GetAttributeValue2(w!("viewBox"), D2D1_SVG_ATTRIBUTE_POD_TYPE_VIEWBOX, &mut vb as *mut _ as *mut _, std::mem::size_of::<D2D1_SVG_VIEWBOX>() as u32).is_ok() && vb.width > 0.0 && vb.height > 0.0 {
                    vw = vb.width;
                    vh = vb.height;
                } else {
                    let (mut lw, mut lh) = (D2D1_SVG_LENGTH::default(), D2D1_SVG_LENGTH::default());
                    let n = std::mem::size_of::<D2D1_SVG_LENGTH>() as u32;
                    if root.GetAttributeValue2(w!("width"), D2D1_SVG_ATTRIBUTE_POD_TYPE_LENGTH, &mut lw as *mut _ as *mut _, n).is_ok()
                        && lw.units == D2D1_SVG_LENGTH_UNITS_NUMBER
                        && lw.value > 0.0
                        && root.GetAttributeValue2(w!("height"), D2D1_SVG_ATTRIBUTE_POD_TYPE_LENGTH, &mut lh as *mut _ as *mut _, n).is_ok()
                        && lh.units == D2D1_SVG_LENGTH_UNITS_NUMBER
                        && lh.value > 0.0
                    {
                        vw = lw.value;
                        vh = lh.value;
                    }
                }
            }
        }
        let _ = st.Seek(0, STREAM_SEEK_SET, None);
        // ícones (16, 24 pt...) num tamanho bom de ver, como no Mac; desenhos grandes até o max_side
        let side = (max_side as f32).min(512f32.max(vw.max(vh) * 2.0));
        let k = side / vw.max(vh);
        let (w_, h) = (((vw * k).round() as u32).max(1), ((vh * k).round() as u32).max(1));
        let b = wic.CreateBitmap(w_, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad).ok()?;
        let rt = fac.CreateWicBitmapRenderTarget(&b, &props).ok()?;
        let dc: ID2D1DeviceContext5 = rt.cast().ok()?;
        let doc = dc.CreateSvgDocument(&st, D2D_SIZE_F { width: w_ as f32, height: h as f32 }).ok()?;
        // o width/height do próprio arquivo mandava no tamanho do desenho: com viewBox (o tamanho original, se o
        // arquivo não tem) e width/height = o bitmap, o desenho ocupa tudo
        if let Ok(root) = doc.GetRoot() {
            let mut vb = D2D1_SVG_VIEWBOX::default();
            let nvb = std::mem::size_of::<D2D1_SVG_VIEWBOX>() as u32;
            if root.GetAttributeValue2(w!("viewBox"), D2D1_SVG_ATTRIBUTE_POD_TYPE_VIEWBOX, &mut vb as *mut _ as *mut _, nvb).is_err() || vb.width <= 0.0 || vb.height <= 0.0 {
                vb = D2D1_SVG_VIEWBOX { x: 0.0, y: 0.0, width: vw, height: vh };
                let _ = root.SetAttributeValue2(w!("viewBox"), D2D1_SVG_ATTRIBUTE_POD_TYPE_VIEWBOX, &vb as *const _ as *const _, nvb);
            }
            let n = std::mem::size_of::<D2D1_SVG_LENGTH>() as u32;
            let lw = D2D1_SVG_LENGTH { value: w_ as f32, units: D2D1_SVG_LENGTH_UNITS_NUMBER };
            let lh = D2D1_SVG_LENGTH { value: h as f32, units: D2D1_SVG_LENGTH_UNITS_NUMBER };
            let _ = root.SetAttributeValue2(w!("width"), D2D1_SVG_ATTRIBUTE_POD_TYPE_LENGTH, &lw as *const _ as *const _, n);
            let _ = root.SetAttributeValue2(w!("height"), D2D1_SVG_ATTRIBUTE_POD_TYPE_LENGTH, &lh as *const _ as *const _, n);
        }
        dc.BeginDraw();
        dc.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
        dc.DrawSvgDocument(&doc);
        dc.EndDraw(None, None).ok()?;
        let mut px = vec![0u8; w_ as usize * h as usize * 4];
        b.CopyPixels(std::ptr::null(), w_ * 4, &mut px).ok()?;
        Some(ui::Img { w: w_, h, px })
    }
}
// ---- Word, PowerPoint, Excel (e fontes): o preview handler do Windows, se o PC tiver um para o tipo
fn wants_handler(p: &str) -> Option<GUID> {
    let x = lower_ext(p);
    if ![".doc", ".docx", ".docm", ".dot", ".dotx", ".odt", ".rtf", ".ppt", ".pptx", ".pptm", ".pps", ".ppsx", ".odp", ".xls", ".xlsx", ".xlsm", ".ods", ".vsd", ".vsdx", ".pub", ".ttf", ".otf", ".ttc"].contains(&x.as_str()) {
        return None;
    }
    unsafe {
        let mut buf = [0u16; 64];
        let mut n = 64u32;
        AssocQueryStringW(ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_SHELLEXTENSION, pc(&wz(&x)), w!("{8895b1c6-b41f-4c1c-a562-0d564250836f}"), PWSTR(buf.as_mut_ptr()), &mut n).ok().ok()?;
        if buf[0] == 0 {
            return None;
        }
        CLSIDFromString(PCWSTR(buf.as_ptr())).ok()
    }
}
fn handler_stop() {
    let st = s();
    if let Some(ph) = st.ph.take() {
        unsafe {
            let _ = ph.Unload();
        }
    }
    if !st.ph_wnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(st.ph_wnd, SW_HIDE);
        }
    }
    st.handler = false;
}
unsafe extern "system" fn ph_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_ERASEBKGND {
        let mut r = RECT::default();
        let _ = GetClientRect(h, &mut r);
        FillRect(HDC(w_.0 as *mut _), &r, HBRUSH(GetStockObject(WHITE_BRUSH).0));
        return LRESULT(1);
    }
    DefWindowProcW(h, m, w_, l)
}
/// os apps do Mac do projeto para o tipo (como no Mac: Pré-Visualização abre imagens e PDF, TextEdit o texto)
fn own_app(p: &str) -> (String, String) {
    let x = lower_ext(p);
    let x = x.as_str();
    let (exe, name) = if [".pdf", ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".tif", ".tiff", ".webp", ".heic", ".ico"].contains(&x) {
        (nomes::EXE_PREVIEW, tr("Pré-Visualização"))
    } else if [".txt", ".rtf", ".md", ".log"].contains(&x) {
        (nomes::EXE_TEXTEDIT, "TextEdit".into())
    } else if is_media_path(p) == Some(false) {
        (nomes::EXE_MUSIC, tr("Música"))
    } else if is_media_path(p) == Some(true) {
        (nomes::EXE_QUICKTIME, "QuickTime Player".into())
    } else {
        return (String::new(), String::new());
    };
    let full = format!("{}\\{}", shell::dir(), exe);
    if std::path::Path::new(&full).exists() {
        (full, name)
    } else {
        (String::new(), String::new())
    }
}
fn open_path(p: &str) {
    let exe = s().open_exe.clone();
    if !exe.is_empty() {
        shell::abrir(Some("open"), &exe, &format!("\"{p}\""), "", SW_SHOWNORMAL);
    } else if !shell::open_calculator(p) {
        shell::abrir(Some("open"), p, "", "", SW_SHOWNORMAL);
    }
}
fn default_app_name(p: &str) -> String {
    let (exe, own) = own_app(p);
    s().open_exe = exe;
    if !s().open_exe.is_empty() {
        return own;
    }
    let x = lower_ext(p);
    if x.is_empty() {
        return String::new();
    }
    unsafe {
        let mut name = [0u16; 256];
        let mut n = 256u32;
        if AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN, ASSOCSTR_FRIENDLYAPPNAME, pc(&wz(&x)), PCWSTR::null(), PWSTR(name.as_mut_ptr()), &mut n).is_ok() {
            return from_w(&name);
        }
    }
    String::new()
}
fn work_area() -> RECT {
    let st = s();
    if st.foto_k > 0.0 {
        return st.foto_work;
    }
    unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        mi.rcWork
    }
}
/// tamanho do painel (DIP) para a prévia: proporção da imagem, até 62% da área de trabalho
fn panel_size(k: f32) -> (f32, f32) {
    let st = s();
    let wk = work_area();
    let (ww, hh) = ((wk.right - wk.left) as f32 / k * 0.62, (wk.bottom - wk.top) as f32 / k * 0.72 - BAR);
    let (mut w_, mut h) = (560f32, 420f32);
    if st.pasta {
        return (490.0, 370.0); // medido na captura do Quick Look de uma pasta no macOS
    }
    if !st.text.is_empty() {
        w_ = ww.min(720.0);
        h = hh.min(760.0);
    } else if st.handler {
        w_ = ww.min(760.0); // Word/PowerPoint: folha de tamanho fixo
        h = hh.min(580.0);
    } else if st.iw > 0 && st.ih > 0 {
        let kk = (ww / st.iw as f32).min(hh / st.ih as f32).min(1.6 / k); // imagem pequena não estoura
        // vídeo: pelo menos 420 de largura, para a barra do QuickTime caber
        w_ = (if st.media { 420.0f32 } else { 360.0 }).max(st.iw as f32 * kk);
        h = 240f32.max(st.ih as f32 * kk);
    }
    if liquid::golden() && st.is_icon && st.media {
        return (540.0, 520.0); // música: o ícone e a barra embaixo
    }
    if liquid::golden() && st.is_icon {
        return (540.0, 440.0); // medido na captura do usuário (19/11/2026)
    }
    if liquid::golden() {
        return ((w_ + 10.0).round(), (h + BAR + 5.0).round()); // moldura de 5
    }
    (w_.round(), (h + BAR).round())
}
fn date_text(ft: &FILETIME) -> String {
    unsafe {
        let mut lf = FILETIME::default();
        let _ = FileTimeToLocalFileTime(ft, &mut lf);
        let mut st = SYSTEMTIME::default();
        let _ = FileTimeToSystemTime(&lf, &mut st);
        idioma::date_time(&st, idioma::D_SHORT) // "20 de nov. de 2026 às 14:30"
    }
}
/// como o Mac: unidades de 1000
fn size_text(n: u64) -> String {
    if n < 1000 {
        format!("{n} bytes")
    } else if n < 1_000_000 {
        format!("{:.0} KB", n as f64 / 1000.0)
    } else if n < 1_000_000_000 {
        format!("{:.1} MB", n as f64 / 1e6)
    } else {
        format!("{:.2} GB", n as f64 / 1e9)
    }
}
/// as duas linhas do painel de pasta, como no Mac: "Zero KB, nenhum item" e "Modificado em 31 de jul. de 2023 às
/// 11:32:47". Os itens saem na hora; o tamanho chega quando a thread termina de somar
fn pasta_textos(p: &str, gen: i32) {
    let st = s();
    let n = std::fs::read_dir(p)
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    use std::os::windows::fs::MetadataExt;
                    let nm = e.file_name().to_string_lossy().to_string();
                    !nm.starts_with('.') && e.metadata().is_ok_and(|m| m.file_attributes() & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) == 0)
                })
                .take(100_000)
                .count()
        })
        .unwrap_or(0);
    st.pasta_itens = match n {
        0 => tr("nenhum item"),
        1 => tr("1 item"),
        _ => format!("{n}{}", tr(" itens")),
    };
    st.info = st.pasta_itens.clone();
    unsafe {
        let mut fa = WIN32_FILE_ATTRIBUTE_DATA::default();
        if GetFileAttributesExW(pc(&wz(p)), GetFileExInfoStandard, &mut fa as *mut _ as *mut _).is_ok() {
            let mut lf = FILETIME::default();
            let _ = FileTimeToLocalFileTime(&fa.ftLastWriteTime, &mut lf);
            let mut t = SYSTEMTIME::default();
            let _ = FileTimeToSystemTime(&lf, &mut t);
            let mut sep = tr(" às ");
            if sep.is_empty() {
                sep = " ".into();
            }
            st.date = format!("{}{}{}{:02}:{:02}:{:02}", tr("Modificado em "), idioma::date(&t, idioma::D_SHORT), sep, t.wHour, t.wMinute, t.wSecond);
        }
    }
    let (w_, p) = (st.wnd.0 as isize, p.to_string());
    std::thread::spawn(move || {
        // soma tudo o que está dentro (até 300 mil entradas, para não girar para sempre num disco inteiro)
        let (mut total, mut vistos, mut fila) = (0u64, 0u32, vec![std::path::PathBuf::from(&p)]);
        while let Some(d) = fila.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else { continue };
            for e in rd.flatten() {
                vistos += 1;
                if vistos > 300_000 {
                    break;
                }
                let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
                if m.is_dir() {
                    fila.push(e.path());
                } else {
                    total += m.len();
                }
            }
        }
        unsafe {
            let _ = PostMessageW(HWND(w_ as *mut _), WM_QL_PASTA, WPARAM(gen as u32 as usize), LPARAM(total as isize));
        }
    });
}
/// as linhas de baixo do ícone: tipo · itens (ou tamanho) e a data de modificação
fn load_info(p: &str) {
    let st = s();
    st.kind.clear();
    st.info.clear();
    st.date.clear();
    unsafe {
        let mut fa = WIN32_FILE_ATTRIBUTE_DATA::default();
        if GetFileAttributesExW(pc(&wz(p)), GetFileExInfoStandard, &mut fa as *mut _ as *mut _).is_err() {
            return;
        }
        if fa.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            st.kind = tr("Pasta");
            let n = std::fs::read_dir(p)
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| {
                            use std::os::windows::fs::MetadataExt;
                            let nm = e.file_name().to_string_lossy().to_string();
                            !nm.starts_with('.') && e.metadata().is_ok_and(|m| m.file_attributes() & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) == 0)
                        })
                        .take(100_000)
                        .count()
                })
                .unwrap_or(0);
            st.info = format!("{} · {}{}", st.kind, n, tr(if n == 1 { " item" } else { " itens" }));
        } else {
            // o tipo pela extensão, sem tocar no arquivo (SHGFI_USEFILEATTRIBUTES), guardado por extensão: o arquivo num
            // disco ocupado não segura a abertura da Visualização Rápida
            static TIPOS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
            let ext = std::path::Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let guardado = TIPOS.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.0 == ext).map(|x| x.1.clone());
            st.kind = match guardado {
                Some(k) => k,
                None => {
                    let mut sfi = SHFILEINFOW::default();
                    let nome = format!("x.{ext}");
                    let k = if SHGetFileInfoW(pc(&wz(&nome)), FILE_ATTRIBUTE_NORMAL, Some(&mut sfi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES) != 0 && sfi.szTypeName[0] != 0 { from_w(&sfi.szTypeName) } else { tr("Documento") };
                    TIPOS.lock().unwrap_or_else(|e| e.into_inner()).push((ext, k.clone()));
                    k
                }
            };
            st.info = format!("{} · {}", st.kind, size_text(((fa.nFileSizeHigh as u64) << 32) | fa.nFileSizeLow as u64));
        }
        st.date = format!("{}{}", tr("Modificado: "), date_text(&fa.ftLastWriteTime));
    }
}
fn bitmap_for(rt: &ID2D1RenderTarget) {
    let st = s();
    let key = rt.as_raw() as usize;
    if st.bmp_rt != key {
        st.bmp = None;
    }
    if st.bmp.is_none() && !st.px.is_empty() {
        st.bmp = ui::bitmap(rt, st.iw, st.ih, &st.px);
        st.bmp_rt = key;
    }
}
unsafe fn path_geo(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, w_: f32, build: impl FnOnce(&ID2D1GeometrySink)) {
    let Ok(f) = rt.GetFactory() else { return };
    let Ok(g) = f.CreatePathGeometry() else { return };
    if let Ok(sk) = g.Open() {
        build(&sk);
        let _ = sk.Close();
    }
    rt.DrawGeometry(&g, br, w_, None);
}
fn arc(x: f32, y: f32, rx: f32, ry: f32) -> D2D1_ARC_SEGMENT {
    D2D1_ARC_SEGMENT { point: pt(x, y), size: D2D_SIZE_F { width: rx, height: ry }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL }
}
fn fmt(size: f32, wt: DWRITE_FONT_WEIGHT, al: DWRITE_TEXT_ALIGNMENT, trim: bool) -> IDWriteTextFormat {
    let tf = ui::format(size, wt, false, al);
    unsafe {
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        if trim {
            let _ = comum::cjk::quebrar(&tf, DWRITE_WORD_WRAPPING_NO_WRAP);
            let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = tf.SetTrimming(&t, None);
        }
    }
    tf
}
unsafe fn text(rt: &ID2D1RenderTarget, t: &str, tf: &IDWriteTextFormat, r: RectF, br: &ID2D1SolidColorBrush, clip: bool) {
    rt.DrawText(&w(t), tf, &r, br, if clip { D2D1_DRAW_TEXT_OPTIONS_CLIP } else { D2D1_DRAW_TEXT_OPTIONS_NONE }, DWRITE_MEASURING_MODE_NATURAL);
}
/// macOS 27 (capturas Finder-Quick-Look e a do usuário de 19/11/2026, 1x): painel de vidro fosco (o dos menus de
/// contexto), sem barra separada; fechar = círculo cinza com o × vazado; nome em negrito; compartilhar e "Abrir" numa
/// cápsula. Sem prévia: ícone de 200 com o centro a 210 do topo, nome, "Pasta · 5 itens" e a data. Com prévia: a foto
/// (cantos 15) numa moldura de 5 do próprio vidro.
unsafe fn draw_golden(rt: &ID2D1RenderTarget, ww: f32, hh: f32, dark: bool, glass: bool) {
    let st = s();
    let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else { return };
    let Ok(fac) = rt.GetFactory() else { return }; // a geometria tem que ser da fábrica do alvo (o vidro tem a dele)
    const M: f32 = 5.0;
    let all = rf(0.0, 0.0, ww, hh);
    if !glass {
        // sem vidro (falhou ou foto): o fundo opaco na mesma cor
        br.SetColor(&if dark { col(0.17, 0.165, 0.165, 1.0) } else { col(0.95, 0.945, 0.94, 1.0) });
        rt.FillRoundedRectangle(&rr(all, GG_R, GG_R), &br);
    }
    // borda: só o fio claro por dentro e um contorno bem leve
    br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.16 } else { 0.6 }));
    rt.DrawRoundedRectangle(&rr(rf(1.0, 1.0, ww - 1.0, hh - 1.0), GG_R - 1.0, GG_R - 1.0), &br, 1.0, None);
    br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.5) } else { col(0.0, 0.0, 0.0, 0.12) });
    rt.DrawRoundedRectangle(&rr(rf(0.25, 0.25, ww - 0.25, hh - 0.25), GG_R - 0.25, GG_R - 0.25), &br, 0.5, None);
    let txt = if dark { col(1.0, 1.0, 1.0, 0.9) } else { col(0.0, 0.0, 0.0, 0.76) };
    let txt2 = if dark { col(1.0, 1.0, 1.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.5) };
    let icon = if dark { col(1.0, 1.0, 1.0, 0.82) } else { col(0.0, 0.0, 0.0, 0.74) };
    let cy = 19.5;
    let can_full = !st.is_icon; // pasta e ícone: sem tela cheia
    let image = !st.is_icon && st.text.is_empty() && !st.px.is_empty() && !st.media;
    // fechar e tela cheia: círculos cheios de 13 com o símbolo vazado, a 18 e 38 da borda
    let round_btn = |c: Ponto, hot: bool| {
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, if hot { 0.75 } else { 0.6 }) } else { col(0.30, 0.23, 0.16, if hot { 0.95 } else { 0.82 }) });
        rt.FillEllipse(&ell(c, 6.5, 6.5), &br);
        br.SetColor(&if dark { col(0.16, 0.16, 0.16, 1.0) } else { col(0.95, 0.93, 0.90, 1.0) });
    };
    let cc = pt(18.0, cy);
    st.close_r = rf(cc.x - 9.0, cc.y - 10.0, cc.x + 9.0, cc.y + 10.0);
    round_btn(cc, st.hover_close);
    draw_strokes(rt, &br, &[(pt(cc.x - 2.4, cc.y - 2.4), pt(cc.x + 2.4, cc.y + 2.4)), (pt(cc.x - 2.4, cc.y + 2.4), pt(cc.x + 2.4, cc.y - 2.4))], 1.6, None);
    st.full_r = rf(0.0, 0.0, 0.0, 0.0);
    if can_full {
        let fc = pt(38.0, cy);
        st.full_r = rf(fc.x - 10.0, fc.y - 10.0, fc.x + 10.0, fc.y + 10.0);
        round_btn(fc, st.hover_full);
        // arrow.up.left.and.arrow.down.right: duas setinhas em diagonal; em tela cheia, viradas para dentro
        let ss = fac.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() }, None).ok();
        for sg in [-1.0f32, 1.0] {
            let (fora, perto) = (3.3 * sg, 0.9 * sg);
            let (tip, base) = if st.full { (perto, fora) } else { (fora, perto) };
            let d = 2.3 * if st.full { -sg } else { sg };
            draw_strokes(
                rt,
                &br,
                &[
                    (pt(fc.x + base, fc.y + base), pt(fc.x + tip, fc.y + tip)),
                    (pt(fc.x + tip, fc.y + tip), pt(fc.x + tip - d, fc.y + tip)),
                    (pt(fc.x + tip, fc.y + tip), pt(fc.x + tip, fc.y + tip - d)),
                ],
                1.25,
                ss.as_ref(),
            );
        }
    }
    // "Abrir com <app>": cápsula de 24 a 7,5 da borda, texto normal de 13 com 12,5 de cada lado
    let tf_btn = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false);
    let folder = st.kind == tr("Pasta");
    let btn = if st.app.is_empty() || folder { tr("Abrir") } else { format!("{}{}", tr("Abrir com "), st.app) };
    let bw = (ui::text_width(&tf_btn, &btn) + 25.0).max(56.0);
    st.open_r = rf(ww - 7.5 - bw, cy - 12.0, ww - 7.5, cy + 12.0);
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, if st.hover_open { 0.17 } else { 0.10 }) } else { col(0.0, 0.0, 0.0, if st.hover_open { 0.10 } else { 0.05 }) });
    rt.FillRoundedRectangle(&rr(st.open_r, 12.0, 12.0), &br);
    br.SetColor(&txt);
    text(rt, &btn, &tf_btn, st.open_r, &br, false);
    // ícones à esquerda da cápsula, de 40 em 40: compartilhar (24 antes dela), girar e marcação (só imagens)
    let hover_bg = |r: RectF, hot: bool| {
        if hot {
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.1) } else { col(0.0, 0.0, 0.0, 0.06) });
            rt.FillRoundedRectangle(&rr(r, 12.0, 12.0), &br);
        }
    };
    let sx = st.open_r.left - 24.0;
    st.share_r = rf(sx - 16.0, cy - 12.0, sx + 16.0, cy + 12.0);
    hover_bg(st.share_r, st.hover_share);
    br.SetColor(&icon);
    path_geo(rt, &br, 1.2, |s_| {
        // caixa aberta em cima (11 × 9) e a seta
        s_.BeginFigure(pt(sx - 2.5, cy - 2.5), D2D1_FIGURE_BEGIN_HOLLOW);
        s_.AddLine(pt(sx - 4.5, cy - 2.5));
        s_.AddArc(&arc(sx - 5.5, cy - 1.5, 1.0, 1.0));
        s_.AddLine(pt(sx - 5.5, cy + 6.0));
        s_.AddArc(&arc(sx - 4.5, cy + 7.0, 1.0, 1.0));
        s_.AddLine(pt(sx + 4.5, cy + 7.0));
        s_.AddArc(&arc(sx + 5.5, cy + 6.0, 1.0, 1.0));
        s_.AddLine(pt(sx + 5.5, cy - 1.5));
        s_.AddArc(&arc(sx + 4.5, cy - 2.5, 1.0, 1.0));
        s_.AddLine(pt(sx + 2.5, cy - 2.5));
        s_.EndFigure(D2D1_FIGURE_END_OPEN);
    });
    rt.DrawLine(pt(sx, cy + 2.5), pt(sx, cy - 7.5), &br, 1.2, None);
    path_geo(rt, &br, 1.2, |s_| {
        s_.BeginFigure(pt(sx - 2.8, cy - 4.8), D2D1_FIGURE_BEGIN_HOLLOW);
        s_.AddLine(pt(sx, cy - 7.6));
        s_.AddLine(pt(sx + 2.8, cy - 4.8));
        s_.EndFigure(D2D1_FIGURE_END_OPEN);
    });
    st.rot_r = rf(0.0, 0.0, 0.0, 0.0);
    st.mark_r = rf(0.0, 0.0, 0.0, 0.0);
    if image {
        let rx = sx - 39.0;
        st.rot_r = rf(rx - 16.0, cy - 12.0, rx + 16.0, cy + 12.0);
        hover_bg(st.rot_r, st.hover_rot);
        br.SetColor(&icon);
        rt.DrawRoundedRectangle(&rr(rf(rx - 5.5, cy - 3.0, rx + 3.5, cy + 6.0), 1.3, 1.3), &br, 1.2, None);
        path_geo(rt, &br, 1.2, |s_| {
            // a seta curva em cima, girando para a esquerda
            s_.BeginFigure(pt(rx + 6.0, cy - 1.0), D2D1_FIGURE_BEGIN_HOLLOW);
            s_.AddArc(&arc(rx + 1.5, cy - 6.0, 4.5, 5.0));
            s_.EndFigure(D2D1_FIGURE_END_OPEN);
            s_.BeginFigure(pt(rx + 3.6, cy - 8.3), D2D1_FIGURE_BEGIN_HOLLOW);
            s_.AddLine(pt(rx + 1.3, cy - 6.0));
            s_.AddLine(pt(rx + 3.6, cy - 3.8));
            s_.EndFigure(D2D1_FIGURE_END_OPEN);
        });
        let mx = rx - 41.0;
        st.mark_r = rf(mx - 16.0, cy - 12.0, mx + 16.0, cy + 12.0);
        hover_bg(st.mark_r, st.hover_mark);
        br.SetColor(&icon);
        rt.DrawEllipse(&ell(pt(mx, cy), 6.3, 6.3), &br, 1.2, None);
        path_geo(rt, &br, 1.2, |s_| {
            // a ponta da caneta
            s_.BeginFigure(pt(mx - 2.9, cy + 5.4), D2D1_FIGURE_BEGIN_HOLLOW);
            s_.AddLine(pt(mx - 2.9, cy + 1.2));
            s_.AddLine(pt(mx, cy - 4.2));
            s_.AddLine(pt(mx + 2.9, cy + 1.2));
            s_.AddLine(pt(mx + 2.9, cy + 5.4));
            s_.EndFigure(D2D1_FIGURE_END_OPEN);
        });
        rt.FillEllipse(&ell(pt(mx, cy - 0.6), 0.9, 0.9), &br);
    }
    let icons_left = if image { st.mark_r.left } else { st.share_r.left };
    // nome: negrito de 13, a 53,5 da borda (33 sem o botão de tela cheia)
    let tf_t = fmt(13.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, true);
    br.SetColor(&txt);
    text(rt, &st.name, &tf_t, rf(if can_full { 53.5 } else { 33.0 }, cy - 11.0, icons_left - 8.0, cy + 11.0), &br, true);
    bitmap_for(rt);
    if st.has_video || st.handler {
        // vídeo: a moldura preta (o MFPlay desenha em vid por cima); Office: a folha branca
        br.SetColor(&if st.handler { col(1.0, 1.0, 1.0, 1.0) } else { col(0.0, 0.0, 0.0, 1.0) });
        rt.FillRoundedRectangle(&rr(rf(M, BAR, ww - M, hh - M), GG_R - M, GG_R - M), &br);
        return;
    }
    if st.is_icon || (st.text.is_empty() && st.bmp.is_none()) {
        // sem prévia: ícone grande e informações, direto no vidro
        let k = if st.media { 1.0 } else { hh / 440.0 }; // música: posições fixas (a barra fica embaixo)
        let mut name_y = 311.0 * k;
        if let Some(b) = &st.bmp {
            let sk = (200.0 / st.iw as f32).min(200.0 / st.ih as f32);
            let (w_, h) = (st.iw as f32 * sk, st.ih as f32 * sk);
            let (x, y) = (ww / 2.0, 210.0 * k);
            name_y = name_y.max(y + h / 2.0 + 18.0); // o nome fica abaixo do ícone desenhado
            rt.DrawBitmap(b, Some(&rf(x - w_ / 2.0, y - h / 2.0, x + w_ / 2.0, y + h / 2.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
        let tf_n = fmt(14.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, true);
        let tf_i = fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, true);
        br.SetColor(&txt);
        text(rt, &st.name, &tf_n, rf(20.0, name_y - 11.0, ww - 20.0, name_y + 11.0), &br, true);
        br.SetColor(&txt2);
        text(rt, &st.info, &tf_i, rf(20.0, name_y + 43.0 - 9.0, ww - 20.0, name_y + 43.0 + 9.0), &br, true);
        text(rt, &st.date, &tf_i, rf(20.0, name_y + 61.0 - 9.0, ww - 20.0, name_y + 61.0 + 9.0), &br, true);
        return;
    }
    let body = rf(M, BAR, ww - M, hh - M);
    let clip = fac.CreateRoundedRectangleGeometry(&rr(body, GG_R - M, GG_R - M)).ok();
    if let Some(c) = &clip {
        let lp = D2D1_LAYER_PARAMETERS { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(c.cast().ok()), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE };
        rt.PushLayer(&lp, None);
        std::mem::ManuallyDrop::into_inner(lp.geometricMask);
    }
    if !st.text.is_empty() {
        // texto: folha dentro da moldura
        br.SetColor(&if dark { col(0.1, 0.1, 0.1, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
        rt.FillRectangle(&body, &br);
        br.SetColor(&txt);
        draw_texto(rt, &br, body, 18.0, 14.0, dark);
    } else if let Some(b) = st.bmp.clone() {
        // tela cheia: a foto inteira (o vidro aparece nas sobras); normal: o painel já tem a proporção da foto
        st.body_r = body;
        st.body_fill = !st.full;
        let r = photo_rect(body, st.iw, st.ih, !st.full);
        rt.DrawBitmap(&b, Some(&r), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    }
    if clip.is_some() {
        rt.PopLayer();
    }
}
unsafe fn paint_golden(rt: &ID2D1RenderTarget, wr: RECT, wpx: i32, hpx: i32, k: f32, dark: bool) {
    let st = s();
    let (ww, hh) = (wpx as f32 / k, hpx as f32 / k);
    if st.glass && st.foto_k == 0.0 {
        // vidro bem fosco e com tinta firme: o fundo só aparece como cor, sem dar para ler o que está atrás
        let tint = if dark { col(0.16, 0.155, 0.155, 0.86) } else { col(0.95, 0.945, 0.94, 0.86) };
        backdrop::set_pieces(st.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: GG_R * k, ..Default::default() }], tint, 32.0);
        if let Some(dc) = backdrop::content_begin(st.back, wpx, hpx, k) {
            draw_golden(&dc.cast().unwrap(), ww, hh, dark, true);
            backdrop::content_end(st.back);
            apply_fade();
            // a janela de cima só pega o mouse: um véu de 1/255 (pixel transparente deixaria o clique passar)
            if let Ok(b) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0 / 255.0), None) {
                rt.FillRoundedRectangle(&rr(rf(0.0, 0.0, ww, hh), GG_R, GG_R), &b);
            }
            ui::end(&mut s().s, true, POINT { x: wr.left, y: wr.top });
            return;
        }
    }
    draw_golden(rt, ww, hh, dark, false);
    ui::end(&mut s().s, true, POINT { x: wr.left, y: wr.top });
}
/// o vídeo e a barra ficam por cima do painel no mesmo "sempre visível" dele
fn place_over(x: HWND) {
    unsafe {
        if !is_topmost(s().wnd) && is_topmost(x) {
            let _ = SetWindowPos(x, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}
fn over_after() -> HWND {
    if is_topmost(s().wnd) {
        HWND_TOPMOST
    } else {
        HWND_TOP
    }
}
/// a folha do Word/PowerPoint por cima do corpo do painel (como o vídeo)
fn place_handler() {
    let st = s();
    if !st.handler || st.ph_wnd.0.is_null() || !visible(st.wnd) {
        return;
    }
    let k = sc();
    let wr = win_rect(st.wnd);
    let gg = liquid::golden();
    let m = if gg { (5.0 * k).round() as i32 } else { 0 };
    let top = (BAR * k).round() as i32;
    let (w_, h) = (wr.right - wr.left - 2 * m, wr.bottom - wr.top - top - m);
    if w_ <= 0 || h <= 0 {
        return;
    }
    let rrad = (2.0 * (if gg { GG_R - 5.0 } else { R }) * k).round() as i32;
    unsafe {
        let _ = SetWindowRgn(st.ph_wnd, CreateRoundRectRgn(0, 0, w_ + 1, h + 1, if gg { rrad } else { 0 }, if gg { rrad } else { 0 }), false);
        place_over(st.ph_wnd);
        let _ = SetWindowPos(st.ph_wnd, over_after(), wr.left + m, wr.top + top, w_, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        if let Some(ph) = &st.ph {
            let rc = RECT { left: 0, top: 0, right: w_, bottom: h };
            let _ = ph.SetRect(&rc);
        }
    }
}
fn place_media() {
    place_handler();
    let st = s();
    if !st.media || !visible(st.wnd) {
        return;
    }
    let wr = win_rect(st.wnd);
    let last = st.last_media;
    // arrastando (só mudou o lugar): o vídeo, a barra e o vidro dela andam juntos, numa só troca de posição
    let same_size = last.right - last.left == wr.right - wr.left && last.bottom - last.top == wr.bottom - wr.top;
    if same_size && (last.left != wr.left || last.top != wr.top) && last.right > last.left {
        let (dx, dy) = (wr.left - last.left, wr.top - last.top);
        st.last_media = wr;
        unsafe {
            if let Ok(mut dw) = BeginDeferWindowPos(3) {
                for x in [st.vid, st.ctl_back, st.ctl] {
                    if !visible(x) {
                        continue;
                    }
                    let r = win_rect(x);
                    match DeferWindowPos(dw, x, None, r.left + dx, r.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) {
                        Ok(d) => dw = d,
                        Err(_) => return,
                    }
                }
                let _ = EndDeferWindowPos(dw);
            }
        }
        return;
    }
    st.last_media = wr;
    st.ctl_restack = true;
    let k = sc();
    let (m, top) = ((5.0 * k).round() as i32, (BAR * k).round() as i32);
    if st.has_video && !st.vid.0.is_null() {
        let (w_, h) = (wr.right - wr.left - 2 * m, wr.bottom - wr.top - top - m);
        if w_ > 0 && h > 0 {
            let rrad = (2.0 * (GG_R - 5.0) * k).round() as i32;
            unsafe {
                let _ = SetWindowRgn(st.vid, CreateRoundRectRgn(0, 0, w_ + 1, h + 1, rrad, rrad), false);
                place_over(st.vid);
                let _ = SetWindowPos(st.vid, over_after(), wr.left + m, wr.top + top, w_, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                if let Some(mp) = &st.mp {
                    let _ = mp.UpdateVideo();
                }
            }
        }
    }
    paint_ctl();
}
/// o vidro acompanha a janela (mesmo lugar, logo abaixo dela)
fn sync_back() {
    place_media();
    let st = s();
    if st.back.0.is_null() {
        return;
    }
    unsafe {
        if !liquid::golden() || !visible(st.wnd) {
            let _ = ShowWindow(st.back, SW_HIDE);
            return;
        }
        let r = win_rect(st.wnd);
        // o vidro acompanha o "sempre visível" do painel (não é janela dona dele)
        let top = is_topmost(st.wnd);
        if top != is_topmost(st.back) {
            let _ = SetWindowPos(st.back, if top { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        let _ = SetWindowPos(st.back, st.wnd, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
fn ctl_visible() -> bool {
    let st = s();
    st.media && (!st.has_video || st.scrub || !m_playing() || unsafe { GetTickCount() }.wrapping_sub(st.ctl_move_at) < 2500)
}
fn paint_ctl() {
    let st = s();
    if st.ctl.0.is_null() {
        return;
    }
    unsafe {
        let hide = |st: &S| {
            let _ = ShowWindow(st.ctl, SW_HIDE);
            if !st.ctl_back.0.is_null() {
                let _ = ShowWindow(st.ctl_back, SW_HIDE);
            }
        };
        if !ctl_visible() || !visible(st.wnd) {
            hide(st);
            return;
        }
        let k = sc();
        let wr = win_rect(st.wnd);
        let pw = (wr.right - wr.left) as f32 / k;
        let (ww, hh) = (barravideo::LARGURA.min(pw - 10.0 - 40.0), barravideo::ALTURA);
        if ww < 300.0 {
            hide(st);
            return;
        }
        let (w_, h) = ((ww * k).round() as i32, (hh * k).round() as i32);
        let x = wr.left + ((wr.right - wr.left) - w_) / 2;
        let y = wr.bottom - ((5.0 + CTL_DOWN) * k).round() as i32 - h;
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(screen);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return;
        };
        let old = SelectObject(mem, bmp);
        let props = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0 * k, dpiY: 96.0 * k, ..Default::default() };
        st.vhits.clear();
        if let Ok(rt2) = ui::d2d().CreateDCRenderTarget(&props) {
            let rb = RECT { left: 0, top: 0, right: w_, bottom: h };
            if rt2.BindDC(mem, &rb).is_ok() {
                rt2.BeginDraw();
                rt2.Clear(Some(&col(0.0, 0.0, 0.0, 0.0)));
                if st.tf_l.is_none() {
                    st.tf_l = Some(fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, false));
                    st.tf_r = Some(fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING, false));
                    for f in [&st.tf_l, &st.tf_r].into_iter().flatten() {
                        let _ = comum::cjk::quebrar(f, DWRITE_WORD_WRAPPING_NO_WRAP);
                    }
                }
                let rt: ID2D1RenderTarget = rt2.cast().unwrap();
                if let Ok(b) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 0.0), None) {
                    if st.has_video {
                        barravideo::fundo_borrado(&rt, st.vid, RECT { left: x, top: y, right: x + w_, bottom: y + h }, k, rf(0.0, 0.0, ww, hh), 22.0, 30.0); // o vídeo desfocado atrás
                    }
                    let pos = if st.ended { m_len() } else { m_pos() };
                    st.vhits = barravideo::desenha(&rt, &b, ww, hh, st.vol, m_playing(), pos, m_len(), st.tf_l.as_ref().unwrap(), st.tf_r.as_ref().unwrap());
                }
                let _ = rt2.EndDraw(None, None);
            }
        }
        let (dst, src, sz) = (POINT { x, y }, POINT { x: 0, y: 0 }, SIZE { cx: w_, cy: h });
        let bf = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(st.ctl, screen, Some(&dst), Some(&sz), mem, Some(&src), COLORREF(0), Some(&bf), ULW_ALPHA);
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        // a ordem das janelas só muda quando a barra aparece ou o painel mexeu (antes ia para cima a cada quadro, e
        // cada troca de ordem fazia o Shell remontar o vidro e as sombras: CPU alta com o vídeo aberto, issue #8)
        if !IsWindowVisible(st.ctl).as_bool() || st.ctl_restack {
            st.ctl_restack = false;
            if !st.ctl_back.0.is_null() {
                let inn = (4.5 * k).round() as i32;
                let _ = SetWindowPos(st.ctl_back, HWND_TOP, x + inn, y + inn, w_ - 2 * inn, h - 2 * inn, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            place_over(st.ctl);
            let _ = SetWindowPos(st.ctl, over_after(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }
}
/// o desenho do painel (wr: onde ele está na tela, px)
fn paint_at(wr: RECT) {
    let st = s();
    let k = sc();
    let (wpx, hpx) = (wr.right - wr.left, wr.bottom - wr.top);
    let Some(rt) = ui::begin(&mut st.s, wpx, hpx, k) else { return };
    let (ww, hh) = (wpx as f32 / k, hpx as f32 / k);
    let dark = ui::dark();
    unsafe {
        if liquid::golden() {
            paint_golden(&rt, wr, wpx, hpx, k, dark);
            return;
        }
        let Ok(br) = rt.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) else { return };
        let tf_title = st.tf_title.clone().unwrap();
        if liquid::leopard() {
            // Leopard: o Quick Look do 10.5: HUD preto translúcido de cantos redondos com o fio claro, o título branco no
            // meio da faixa de cima (24), o X branco num círculo cinza à esquerda e a prévia no corpo. Sem "Abrir com".
            const LB: f32 = 24.0;
            const LR: f32 = 10.0;
            br.SetColor(&col(0.07, 0.07, 0.08, 0.90));
            rt.FillRoundedRectangle(&rr(rf(0.5, 0.5, ww - 0.5, hh - 0.5), LR, LR), &br);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.30));
            rt.DrawRoundedRectangle(&rr(rf(0.5, 0.5, ww - 0.5, hh - 0.5), LR, LR), &br, 1.0, None);
            st.open_r = rf(0.0, 0.0, 0.0, 0.0);
            st.close_r = rf(5.0, 4.0, 21.0, 20.0);
            let cc = pt(13.0, 12.0);
            br.SetColor(&if st.hover_close { col(0.55, 0.55, 0.57, 1.0) } else { col(0.42, 0.42, 0.44, 1.0) });
            rt.FillEllipse(&ell(cc, 6.5, 6.5), &br);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.55));
            rt.DrawEllipse(&ell(cc, 6.5, 6.5), &br, 0.8, None);
            br.SetColor(&col(0.07, 0.07, 0.08, 1.0));
            rt.DrawLine(pt(cc.x - 2.4, cc.y - 2.4), pt(cc.x + 2.4, cc.y + 2.4), &br, 1.5, None);
            rt.DrawLine(pt(cc.x - 2.4, cc.y + 2.4), pt(cc.x + 2.4, cc.y - 2.4), &br, 1.5, None);
            let tf_t = ui::format_face("Lucida Sans Unicode", 12.0, DWRITE_FONT_WEIGHT_NORMAL);
            let _ = comum::cjk::alinhar(&tf_t, DWRITE_TEXT_ALIGNMENT_CENTER);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.92));
            text(&rt, &st.name, &tf_t, rf(30.0, 0.0, ww - 30.0, LB), &br, true);
            let body = rf(8.0, LB, ww - 8.0, hh - 8.0);
            rt.PushAxisAlignedClip(&body, D2D1_ANTIALIAS_MODE_ALIASED);
            if !st.text.is_empty() {
                // texto: a folha branca
                br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                rt.FillRectangle(&body, &br);
                br.SetColor(&col(0.0, 0.0, 0.0, 0.9));
                draw_texto(&rt, &br, body, 14.0, 10.0, false);
            } else {
                bitmap_for(&rt);
                if let Some(b) = st.bmp.clone() {
                    st.body_r = body;
                    st.body_fill = false;
                    rt.DrawBitmap(&b, Some(&photo_rect(body, st.iw, st.ih, false)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
                } else {
                    br.SetColor(&col(1.0, 1.0, 1.0, 0.55));
                    let t = tr(if st.loading { "Carregando…" } else { "Sem prévia" });
                    let cy = (body.top + body.bottom) / 2.0;
                    text(&rt, &t, &tf_t, rf(body.left, cy - 10.0, body.right, cy + 10.0), &br, false);
                }
            }
            rt.PopAxisAlignedClip();
            ui::end(&mut s().s, true, POINT { x: wr.left, y: wr.top });
            return;
        }
        // corpo e barra
        br.SetColor(&if dark { col(0.12, 0.12, 0.13, 0.97) } else { col(0.97, 0.97, 0.97, 0.98) });
        rt.FillRoundedRectangle(&rr(rf(0.5, 0.5, ww - 0.5, hh - 0.5), R, R), &br);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.16) });
        rt.DrawRoundedRectangle(&rr(rf(0.5, 0.5, ww - 0.5, hh - 0.5), R, R), &br, 1.0, None);
        if st.pasta {
            draw_pasta(&rt, &br, ww, dark);
            ui::end(&mut s().s, true, POINT { x: wr.left, y: wr.top });
            return;
        }
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.08) });
        rt.DrawLine(pt(0.0, BAR), pt(ww, BAR), &br, 1.0, None);
        // fechar (círculo com x, como o do Quick Look)
        st.close_r = rf(12.0, BAR / 2.0 - 11.0, 34.0, BAR / 2.0 + 11.0);
        let cc = pt(23.0, BAR / 2.0);
        br.SetColor(&if st.hover_close { if dark { col(1.0, 1.0, 1.0, 0.18) } else { col(0.0, 0.0, 0.0, 0.12) } } else { col(0.0, 0.0, 0.0, 0.0) });
        rt.FillEllipse(&ell(cc, 10.0, 10.0), &br);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.75) } else { col(0.0, 0.0, 0.0, 0.65) });
        rt.DrawLine(pt(cc.x - 4.0, cc.y - 4.0), pt(cc.x + 4.0, cc.y + 4.0), &br, 1.4, None);
        rt.DrawLine(pt(cc.x - 4.0, cc.y + 4.0), pt(cc.x + 4.0, cc.y - 4.0), &br, 1.4, None);
        // "Abrir com ..." à direita
        let tf_btn = st.tf_btn.clone().unwrap();
        let btn = if st.app.is_empty() { tr("Abrir") } else { format!("{}{}", tr("Abrir com "), st.app) };
        let bw = ui::text_width(&tf_btn, &btn) + 22.0;
        st.open_r = rf(ww - 12.0 - bw, BAR / 2.0 - 12.0, ww - 12.0, BAR / 2.0 + 12.0);
        br.SetColor(&if st.hover_open { if dark { col(1.0, 1.0, 1.0, 0.22) } else { col(0.0, 0.0, 0.0, 0.12) } } else if dark { col(1.0, 1.0, 1.0, 0.12) } else { col(0.0, 0.0, 0.0, 0.06) });
        rt.FillRoundedRectangle(&rr(st.open_r, 6.0, 6.0), &br);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.9) } else { col(0.0, 0.0, 0.0, 0.85) });
        text(&rt, &btn, &tf_btn, st.open_r, &br, false);
        // nome no meio (entre os botões)
        let side = (bw + 24.0).max(44.0);
        text(&rt, &st.name, &tf_title, rf(side, 0.0, ww - side, BAR), &br, true);
        // prévia
        let body = rf(PAD, BAR, ww - PAD, hh - PAD);
        rt.PushAxisAlignedClip(&body, D2D1_ANTIALIAS_MODE_ALIASED);
        if !st.text.is_empty() {
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.88) } else { col(0.0, 0.0, 0.0, 0.88) });
            draw_texto(&rt, &br, body, 18.0, 14.0, dark);
        } else {
            bitmap_for(&rt);
            if st.handler {
                // Office: a folha branca (o preview handler desenha por cima, em ph_wnd)
                br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                rt.FillRectangle(&body, &br);
            } else if let Some(b) = st.bmp.clone() {
                st.body_r = body;
                st.body_fill = false;
                rt.DrawBitmap(&b, Some(&photo_rect(body, st.iw, st.ih, false)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            } else {
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.45) });
                let t = tr(if st.loading { "Carregando…" } else { "Sem prévia" });
                let cy = (body.top + body.bottom) / 2.0;
                text(&rt, &t, &tf_title, rf(body.left, cy - 10.0, body.right, cy + 10.0), &br, false);
            }
        }
        rt.PopAxisAlignedClip();
    }
    ui::end(&mut s().s, true, POINT { x: wr.left, y: wr.top });
}
/// o Quick Look de uma pasta no Mac: sem barra nem título; fechar e tela cheia (apagado: pasta não tem tela cheia) em
/// círculos cinza no canto, o ícone de 200 à esquerda e, à direita, o nome em negrito com o tamanho e a data embaixo
unsafe fn draw_pasta(rt: &ID2D1RenderTarget, br: &ID2D1SolidColorBrush, ww: f32, dark: bool) {
    let st = s();
    st.open_r = rf(0.0, 0.0, 0.0, 0.0);
    st.full_r = rf(0.0, 0.0, 0.0, 0.0);
    let fundo = if dark { col(0.12, 0.12, 0.13, 1.0) } else { col(0.97, 0.97, 0.97, 1.0) };
    let cy = 19.0;
    let cc = pt(18.0, cy);
    st.close_r = rf(cc.x - 9.0, cc.y - 9.0, cc.x + 9.0, cc.y + 9.0);
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, if st.hover_close { 0.75 } else { 0.55 }) } else { col(0.0, 0.0, 0.0, if st.hover_close { 0.55 } else { 0.4 }) });
    rt.FillEllipse(&ell(cc, 6.0, 6.0), br);
    br.SetColor(&fundo);
    rt.DrawLine(pt(cc.x - 2.2, cc.y - 2.2), pt(cc.x + 2.2, cc.y + 2.2), br, 1.5, None);
    rt.DrawLine(pt(cc.x - 2.2, cc.y + 2.2), pt(cc.x + 2.2, cc.y - 2.2), br, 1.5, None);
    let fc = pt(36.0, cy);
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.3) } else { col(0.0, 0.0, 0.0, 0.2) });
    rt.FillEllipse(&ell(fc, 6.0, 6.0), br);
    br.SetColor(&fundo);
    rt.DrawLine(pt(fc.x - 2.6, fc.y + 2.6), pt(fc.x + 2.6, fc.y - 2.6), br, 1.5, None);
    bitmap_for(rt);
    if let Some(b) = st.bmp.clone() {
        let sk = (200.0 / st.iw.max(1) as f32).min(200.0 / st.ih.max(1) as f32);
        let (w_, h) = (st.iw as f32 * sk, st.ih as f32 * sk);
        let (x, y) = (126.0, 193.0);
        rt.DrawBitmap(&b, Some(&rf(x - w_ / 2.0, y - h / 2.0, x + w_ / 2.0, y + h / 2.0)), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    }
    let tf_n = fmt(17.5, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING, true);
    let tf_i = fmt(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING, true);
    let x = 249.0;
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.92) } else { col(0.0, 0.0, 0.0, 0.85) });
    text(rt, &st.name, &tf_n, rf(x, 165.0 - 12.0, ww - 16.0, 165.0 + 12.0), br, true);
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.5) });
    text(rt, &st.info, &tf_i, rf(x, 189.0 - 9.0, ww - 16.0, 189.0 + 9.0), br, true);
    text(rt, &st.date, &tf_i, rf(x, 208.0 - 9.0, ww - 16.0, 208.0 + 9.0), br, true);
}
fn paint() {
    let st = s();
    if !visible(st.wnd) {
        return;
    }
    paint_at(win_rect(st.wnd));
}
fn place() {
    let st = s();
    let k = sc();
    unsafe {
        if st.full && liquid::golden() {
            // tela cheia: o monitor inteiro
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(st.wnd, MONITOR_DEFAULTTONEAREST), &mut mi);
            let m = mi.rcMonitor;
            let _ = SetWindowPos(st.wnd, HWND_TOPMOST, m.left, m.top, m.right - m.left, m.bottom - m.top, SWP_NOACTIVATE);
            return;
        }
        let _ = SetWindowPos(st.wnd, if want_top() { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let (pw, ph) = panel_size(k);
        let (w_, h) = ((pw * k).round() as i32, (ph * k).round() as i32);
        let wr = win_rect(st.wnd);
        let (mut cx, mut cy) = ((wr.left + wr.right) / 2, (wr.top + wr.bottom) / 2);
        if !visible(st.wnd) {
            // primeira vez: no meio do monitor do mouse
            let wk = work_area();
            cx = (wk.left + wk.right) / 2;
            cy = (wk.top + wk.bottom) / 2;
        }
        let _ = SetWindowPos(st.wnd, None, cx - w_ / 2, cy - h / 2, w_, h, SWP_NOACTIVATE | SWP_NOZORDER);
    }
}
/// o Windows tem uma miniatura de verdade (não só o ícone) para o arquivo?
fn has_thumb(path: &str) -> bool {
    unsafe {
        let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(pc(&wz(path)), None) else { return false };
        match f.GetImage(SIZE { cx: 64, cy: 64 }, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY) {
            Ok(hb) => {
                let _ = DeleteObject(hb);
                true
            }
            Err(_) => false,
        }
    }
}
struct Ready {
    gen: i32,
    img: Option<ui::Img>,
}
/// a prévia em si (foto, PDF, SVG, ícone ou miniatura): na thread de fora, ou direto no modo foto
#[allow(clippy::too_many_arguments)]
fn load_preview(path: &str, px: i32, icon: bool, dir: bool, photo: bool, screen: u32, pdf: bool, svg: bool) -> Option<ui::Img> {
    let mut got = if photo { ui::load_photo(path, screen) } else { None }; // sem codec (HEIC sem a extensão): a miniatura
    if got.is_none() && pdf {
        got = load_pdf(path, screen.min(2400));
        if got.is_none() {
            log!("quick look: PDF não abriu ({path})");
        }
    }
    if got.is_none() && svg {
        got = load_svg(path, screen.min(2400));
        if got.is_none() {
            log!("quick look: SVG não abriu ({path})");
        }
    }
    let pasta = if dir { crate::dock::folder_icon(path) } else { "" };
    if dir && (!crate::mesa::icone_proprio(path) || pasta != "folder default" && crate::mesa::icone_do_windows(path)) {
        // a pasta do Mac (pacote de ícones) em todos os temas, como na mesa; antes só no Golden Gate, e nos outros vinha a
        // pasta amarela do Windows. Mesa, Documentos etc. têm desktop.ini com o ícone do Windows: o desenho do pacote, como
        // no Dock (issue #174)
        let mut png = ui::pack_icon(pasta);
        if png.is_empty() {
            png = ui::pack_icon("folder default");
        }
        if !png.is_empty() {
            got = ui::load_png(&png);
        }
    }
    if got.is_none() && icon && is_media_path(path) == Some(false) {
        got = ui::shell_image(path, px, false); // a capa do álbum
    }
    if got.is_none() && icon {
        got = ui::file_image(path, px);
    }
    if got.is_none() {
        got = ui::shell_image(path, px, false).or_else(|| ui::shell_image(path, 256, true));
    }
    got
}
fn load(path: &str) {
    media_stop();
    handler_stop();
    zoom_reset();
    dica::esconde();
    let st = s();
    st.path = path.to_string();
    st.name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_string();
    st.app = default_app_name(path);
    st.text.clear();
    st.px.clear();
    st.iw = 0;
    st.ih = 0;
    texto_solta();
    st.bmp = None;
    st.gen += 1;
    let gen = st.gen;
    load_info(path);
    let dir = std::path::Path::new(path).is_dir();
    st.pasta = dir && !liquid::golden() && !liquid::leopard();
    if st.pasta {
        pasta_textos(path, gen);
    }
    // Golden Gate: o que não tem miniatura (pasta, arquivo comum) mostra o ícone grande; sabe antes de abrir
    st.is_icon = false;
    // vídeo e música não pedem a miniatura (decodificar um quadro na interface travava o Dock: issue #8); PDF e SVG
    // têm a prévia própria
    let media_file = is_media_path(path).is_some();
    let own_preview = !dir && (is_pdf(path) || is_svg(path));
    if !st.skip_handler && !dir && !media_file && !own_preview && st.foto_k == 0.0 {
        if let Some(clsid) = wants_handler(path) {
            // Word/PowerPoint/Excel com o handler do Windows
            unsafe {
                if st.ph_wnd.0.is_null() {
                    if let Ok(hi) = GetModuleHandleW(None) {
                        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ph_proc), hInstance: hi.into(), lpszClassName: w!("ShellQuickLookPrevia"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
                        st.ph_wnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellQuickLookPrevia"), w!(""), WS_POPUP | WS_CLIPCHILDREN, 0, 0, 10, 10, st.wnd, None, hi, None).unwrap_or_default();
                        if !st.ph_wnd.0.is_null() {
                            apps::ours().push(st.ph_wnd);
                        }
                    }
                }
                let mut hr = HRESULT(-1);
                if !st.ph_wnd.0.is_null() {
                    let ph: Result<IPreviewHandler> = CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER).or_else(|_| CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER));
                    match ph {
                        Ok(ph) => {
                            let r = if let Ok(iwf) = ph.cast::<IInitializeWithFile>() {
                                iwf.Initialize(pc(&wz(path)), STGM_READ.0)
                            } else if let Ok(iws) = ph.cast::<IInitializeWithStream>() {
                                SHCreateStreamOnFileEx(pc(&wz(path)), (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None).and_then(|stm| iws.Initialize(&stm, STGM_READ.0))
                            } else {
                                Err(Error::from(E_NOINTERFACE))
                            };
                            hr = r.as_ref().map(|_| HRESULT(0)).unwrap_or_else(|e| e.code());
                            if r.is_ok() {
                                st.ph = Some(ph);
                                st.handler = true;
                            }
                        }
                        Err(e) => hr = e.code(),
                    }
                }
                log!("quick look: preview handler {} (0x{:08X})", if st.handler { "ok" } else { "falhou" }, hr.0 as u32);
            }
            if st.handler {
                st.loading = false; // toggle mostra a janela e chama o DoPreview
                return;
            }
        }
    }
    if liquid::golden() && !is_text_file(path) && !media_file && !own_preview {
        st.is_icon = true;
        if !dir && has_thumb(path) {
            st.is_icon = false;
        }
    }
    if is_text_file(path) {
        st.text = read_text(path);
        st.loading = false;
        return;
    }
    if liquid::golden() {
        if let Some(is_video) = is_media_path(path) {
            st.media = true;
            if !is_video {
                st.is_icon = true; // música: o ícone (ou a capa) e a barra embaixo
            }
            if st.foto_k == 0.0 {
                media_start(path);
            }
        }
    }
    st.loading = true;
    let px = ((if st.is_icon { 400.0 } else { 1200.0 }) * sc()).round() as i32;
    let icon = st.is_icon;
    // fotos: o arquivo inteiro até o tamanho da tela (a tela cheia do Quick Look usa tudo), não a miniatura
    let photo = !icon && !dir && [".jpg", ".jpeg", ".jpe", ".jfif", ".png", ".bmp", ".gif", ".webp", ".heic", ".heif", ".avif", ".tif", ".tiff", ".jxr", ".wdp", ".ico", ".dds"].contains(&lower_ext(path).as_str());
    let screen = unsafe { GetSystemMetrics(SM_CXSCREEN).max(GetSystemMetrics(SM_CYSCREEN)).max(1600) } as u32;
    let (pdf, svg) = (own_preview && is_pdf(path), own_preview && is_svg(path));
    if st.foto_k > 0.0 {
        // modo foto: carrega aqui mesmo
        let img = load_preview(path, px, icon, dir, photo, screen, pdf, svg);
        ready(Ready { gen, img });
        return;
    }
    let w_ = st.wnd.0 as isize;
    let p = path.to_string();
    std::thread::spawn(move || {
        let co = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let img = load_preview(&p, px, icon, dir, photo, screen, pdf, svg);
        if co.is_ok() {
            unsafe { CoUninitialize() };
        }
        let r = Box::into_raw(Box::new(Ready { gen, img }));
        unsafe {
            if PostMessageW(HWND(w_ as *mut _), WM_QL_READY, WPARAM(0), LPARAM(r as isize)).is_err() {
                drop(Box::from_raw(r));
            }
        }
    });
}
fn ready(r: Ready) {
    let st = s();
    if r.gen == st.gen && !st.has_video {
        if let Some(i) = r.img {
            st.iw = i.w;
            st.ih = i.h;
            st.px = i.px;
        }
        st.loading = false;
        st.bmp = None;
        if st.foto_k == 0.0 {
            place();
            paint();
        }
    }
}
/// foto na prévia (não ícone, texto, vídeo nem Office): a roda do mouse amplia
fn zoomable() -> bool {
    let st = s();
    st.bmp.is_some() && st.text.is_empty() && !st.media && !st.handler && !st.is_icon && st.iw > 0 && st.ih > 0 && st.body_r.right > st.body_r.left
}
fn toggle_full() {
    s().full = !s().full;
    place();
    paint();
    sync_back();
}
unsafe extern "system" fn vid_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            match &st.mp {
                Some(mp) => {
                    let _ = mp.UpdateVideo();
                }
                None => {
                    FillRect(dc, &ps.rcPaint, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                }
            }
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_MOUSEMOVE => {
            static LAST: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
            if LAST.swap(l.0, std::sync::atomic::Ordering::SeqCst) != l.0 {
                let was = ctl_visible();
                st.ctl_move_at = GetTickCount();
                if !was {
                    paint_ctl();
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            m_toggle(); // clique no vídeo pausa/continua
            paint_ctl();
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            toggle_full();
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
fn hit_at(x: f32, y: f32) -> Option<barravideo::Hit> {
    s().vhits.iter().copied().find(|ht| inr(&ht.r, x, y))
}
unsafe extern "system" fn ctl_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    let k = sc();
    let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
    match m {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            st.ctl_move_at = GetTickCount();
            if st.scrub {
                if let Some(ht) = st.vhits.iter().find(|ht| ht.id == barravideo::SCRUB) {
                    m_seek(barravideo::posicao_em(&ht.r, x) as f64 * m_len());
                }
                paint_ctl();
                return LRESULT(0);
            }
            if st.vol_drag {
                // volume arrastado (issue #8: só dava para clicar)
                if let Some(ht) = st.vhits.iter().find(|ht| ht.id == barravideo::VOL) {
                    st.vol = barravideo::volume_em(&ht.r, x);
                    if let Some(mp) = &st.mp {
                        let _ = mp.SetVolume(st.vol);
                    }
                }
                paint_ctl();
                return LRESULT(0);
            }
            let tip = match hit_at(x, y).map(|h| h.id) {
                Some(barravideo::VOL) => tr("Volume"),
                Some(barravideo::BACK) => tr("Voltar 15 Segundos"),
                Some(barravideo::PLAY) => tr(if m_playing() { "Pausar" } else { "Reproduzir" }),
                Some(barravideo::FWD) => tr("Avançar 15 Segundos"),
                Some(barravideo::FULL) => tr(if st.full { "Sair da Tela Cheia" } else { "Tela Cheia" }),
                _ => String::new(),
            };
            dica::quer(h, &tip, ui::dark());
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            dica::esconde();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            dica::esconde();
            if let Some(ht) = hit_at(x, y) {
                match ht.id {
                    barravideo::VOL => {
                        st.vol = barravideo::volume_em(&ht.r, x);
                        if let Some(mp) = &st.mp {
                            let _ = mp.SetVolume(st.vol);
                        }
                        st.vol_drag = true;
                        SetCapture(h);
                    }
                    barravideo::BACK => m_seek(m_pos() - 15.0),
                    barravideo::FWD => m_seek(m_pos() + 15.0),
                    barravideo::PLAY => m_toggle(),
                    barravideo::FULL => {
                        if st.has_video {
                            toggle_full();
                        }
                    }
                    barravideo::SCRUB => {
                        st.scrub = true;
                        SetCapture(h);
                        m_seek(barravideo::posicao_em(&ht.r, x) as f64 * m_len());
                    }
                    _ => {}
                }
            }
            paint_ctl();
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if st.scrub || st.vol_drag {
                st.scrub = false;
                st.vol_drag = false;
                let _ = ReleaseCapture();
                paint_ctl();
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            st.scrub = false;
            st.vol_drag = false;
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
static MF_OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
fn media_start(path: &str) {
    if !*MF_OK.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.is_ok()) {
        return;
    }
    let st = s();
    unsafe {
        let Ok(hi) = GetModuleHandleW(None) else { return };
        if st.vid.0.is_null() {
            RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(vid_proc), hInstance: hi.into(), lpszClassName: w!("ShellQuickLookVideo"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
            st.vid = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellQuickLookVideo"), w!(""), WS_POPUP, 0, 0, 10, 10, st.wnd, None, hi, None).unwrap_or_default();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(ctl_proc), hInstance: hi.into(), lpszClassName: w!("ShellQuickLookControles"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
            st.ctl = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellQuickLookControles"), w!(""), WS_POPUP, 0, 0, 10, 10, st.wnd, None, hi, None).unwrap_or_default();
            // o vidro fosco da barra é desenhado nela mesma (barravideo::fundo_borrado), recortado nos cantos de 22
            for x in [st.vid, st.ctl, st.ctl_back] {
                if !x.0.is_null() {
                    apps::ours().push(x);
                }
            }
        }
        if st.mcb.is_none() {
            st.mcb = Some(MediaCb.into());
        }
        // O player nasce vazio e o arquivo abre em segundo plano: com o caminho direto no MFPCreateMediaPlayer o Media
        // Foundation abria o arquivo na thread da interface e o Dock e a barra de menus paravam ~1 s a cada vídeo
        let p = wz(path);
        let mut mp: Option<IMFPMediaPlayer> = None;
        if MFPCreateMediaPlayer(PCWSTR::null(), false, MFP_CREATION_OPTIONS(0), st.mcb.as_ref(), st.vid, Some(&mut mp)).is_err() {
            return;
        }
        let Some(mp) = mp else { return };
        if mp.CreateMediaItemFromURL(pc(&p), false, 0, None).is_err() {
            let _ = mp.Shutdown();
            return;
        }
        let _ = mp.SetVolume(st.vol);
        let _ = mp.SetBorderColor(COLORREF(0));
        st.mp = Some(mp);
        st.ctl_move_at = GetTickCount();
        st.ctl_restack = true;
        SetTimer(st.wnd, 7, 66, None); // a barra acompanha o vídeo (o desfoque de trás anda junto)
        st.mp_video = is_media_path(path) == Some(true);
        if st.mp_video {
            SetTimer(st.wnd, 11, 8000, None); // vídeo que não abre: desiste (WM_TIMER 11)
        }
    }
}
fn tip_for() -> String {
    let st = s();
    if st.hover_close {
        tr("Fechar")
    } else if st.hover_full {
        tr(if st.full { "Sair da Tela Cheia" } else { "Tela Cheia" })
    } else if st.hover_share {
        tr("Compartilhar")
    } else if st.hover_rot {
        tr("Girar para a Esquerda")
    } else if st.hover_mark {
        tr("Marcação")
    } else if st.hover_open {
        if st.app.is_empty() {
            tr("Abrir")
        } else {
            format!("{}{}", tr("Abrir com "), st.app)
        }
    } else {
        String::new()
    }
}
fn any_hover() -> bool {
    let st = s();
    st.hover_close || st.hover_open || st.hover_share || st.hover_full || st.hover_rot || st.hover_mark
}
fn rotate_left() {
    let st = s();
    let (iw, ih) = (st.iw as usize, st.ih as usize);
    let mut o = vec![0u8; st.px.len()];
    for y in 0..ih {
        for x in 0..iw {
            let (d, sidx) = (((iw - 1 - x) * ih + y) * 4, (y * iw + x) * 4);
            o[d..d + 4].copy_from_slice(&st.px[sidx..sidx + 4]);
        }
    }
    st.px = o;
    std::mem::swap(&mut st.iw, &mut st.ih);
    st.bmp = None;
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = s();
    match m {
        WM_QL_MEDIA => {
            let Some(mp) = st.mp.clone() else { return LRESULT(0) };
            if w_.0 == 1 && l.0 == 0 {
                // pronto: vídeo ganha o tamanho dele; toca sozinho, como no Mac
                let (mut vs, mut ar) = (SIZE::default(), SIZE::default());
                if mp.GetNativeVideoSize(Some(&mut vs), Some(&mut ar)).is_ok() && vs.cx > 0 && vs.cy > 0 {
                    if ar.cx > 0 && ar.cy > 0 {
                        vs.cy = ((vs.cx as f64 * ar.cy as f64 / ar.cx as f64).round() as i32).max(1);
                    }
                    st.has_video = true;
                    st.is_icon = false;
                    st.px.clear();
                    st.bmp = None;
                    st.iw = vs.cx as u32;
                    st.ih = vs.cy as u32;
                    st.loading = false;
                }
                let _ = KillTimer(h, 11);
                let _ = mp.Play();
                place();
                paint();
                sync_back();
            } else if w_.0 == 2 {
                st.ended = true;
                paint_ctl();
            } else if w_.0 == 1 || w_.0 == 3 {
                // não deu para tocar (sem o codec, arquivo estragado): para o player e fica a prévia
                log!("quick look: o vídeo não abriu (0x{:08X}) {}", l.0 as u32, st.path);
                let icon = !st.has_video && st.px.is_empty();
                media_stop();
                if icon && liquid::golden() {
                    st.is_icon = true;
                }
                place();
                paint();
                sync_back();
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match w_.0 {
                7 => {
                    if st.media {
                        paint_ctl();
                    }
                }
                11 => {
                    // o Media Foundation não respondeu em 8 s: desiste (antes ficava girando, com a CPU alta)
                    let _ = KillTimer(h, 11);
                    if st.mp.is_some() && !st.has_video {
                        log!("quick look: o vídeo não abriu em 8 s {}", st.path);
                        media_stop();
                        place();
                        paint();
                        sync_back();
                    }
                }
                8 => keep_top(),
                _ => return DefWindowProcW(h, m, w_, l),
            }
            LRESULT(0)
        }
        WM_QL_FRAME => {
            ui::frame_ack(h, WM_QL_FRAME);
            if st.ql_anim_t0 >= 0.0 {
                anim_step();
            } else {
                ui::frame_clock(h, WM_QL_FRAME, false);
            }
            LRESULT(0)
        }
        WM_QL_READY => {
            let r = Box::from_raw(l.0 as *mut Ready);
            ready(*r);
            LRESULT(0)
        }
        WM_QL_PASTA => {
            let st = s();
            if st.pasta && w_.0 as i32 == st.gen {
                let n = l.0 as u64;
                let tam = if n == 0 { tr("Zero KB") } else { size_text(n) };
                st.info = format!("{tam}, {}", st.pasta_itens);
                paint();
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            if liquid::golden() {
                return LRESULT(HTCLIENT as isize); // arrasta à mão (WM_LBUTTONDOWN), pelo painel todo
            }
            let mut p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
            let _ = ScreenToClient(h, &mut p);
            let k = sc();
            let (x, y) = (p.x as f32 / k, p.y as f32 / k);
            if y < BAR && !(x >= st.close_r.left && x < st.close_r.right) && !(x >= st.open_r.left && x < st.open_r.right) {
                return LRESULT(HTCAPTION as isize);
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_MOUSEWHEEL => {
            let delta = ((w_.0 >> 16) & 0xFFFF) as u16 as i16 as f32;
            if !st.text.is_empty() {
                // texto: rola
                texto_rola(-delta * 0.6);
                dica::esconde();
                paint();
                return LRESULT(0);
            }
            if !zoomable() {
                return LRESULT(0);
            }
            // zoom da foto em volta do ponteiro (issue #8)
            let mut p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
            let _ = ScreenToClient(h, &mut p);
            let k = sc();
            let (x, y) = (p.x as f32 / k, p.y as f32 / k);
            let z0 = st.zoom;
            let z1 = (z0 * 1.0018f32.powf(delta)).clamp(1.0, 8.0);
            if z1 == z0 {
                return LRESULT(0);
            }
            let a = photo_rect(st.body_r, st.iw, st.ih, st.body_fill);
            let (fx, fy) = ((x - a.left) / (a.right - a.left).max(1.0), (y - a.top) / (a.bottom - a.top).max(1.0));
            st.zoom = z1;
            let b = photo_rect(st.body_r, st.iw, st.ih, st.body_fill); // tamanho novo; o ponto sob o mouse fica parado
            st.pan_x += (x - fx * (b.right - b.left)) - b.left;
            st.pan_y += (y - fy * (b.bottom - b.top)) - b.top;
            if st.zoom <= 1.001 {
                zoom_reset();
            }
            dica::esconde();
            paint();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            dica::esconde();
            let k = sc();
            let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            // foto ampliada: arrastar move a foto
            if zoomable() && st.zoom > 1.001 && inr(&st.body_r, x, y) {
                let _ = GetCursorPos(&mut st.pan_from);
                st.pan_x0 = st.pan_x;
                st.pan_y0 = st.pan_y;
                st.panning = true;
                SetCapture(h);
                return LRESULT(0);
            }
            // como no Mac: arrasta por qualquer ponto do painel que não seja botão
            if liquid::golden() && !st.full && !any_hover() {
                let _ = GetCursorPos(&mut st.drag_from);
                let r = win_rect(h);
                st.drag_org = POINT { x: r.left, y: r.top };
                st.dragging = true;
                SetCapture(h);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            st.dragging = false;
            st.panning = false;
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if st.panning {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let k = sc();
                st.pan_x = st.pan_x0 + (p.x - st.pan_from.x) as f32 / k;
                st.pan_y = st.pan_y0 + (p.y - st.pan_from.y) as f32 / k;
                paint();
                return LRESULT(0);
            }
            if st.dragging {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = SetWindowPos(h, None, st.drag_org.x + p.x - st.drag_from.x, st.drag_org.y + p.y - st.drag_from.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                return LRESULT(0);
            }
            let k = sc();
            let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            let gg = liquid::golden();
            let (hc, ho) = (inr(&st.close_r, x, y), inr(&st.open_r, x, y));
            let (hs, hf, hr, hm) = (gg && inr(&st.share_r, x, y), gg && inr(&st.full_r, x, y), gg && inr(&st.rot_r, x, y), gg && inr(&st.mark_r, x, y));
            if hc != st.hover_close || ho != st.hover_open || hs != st.hover_share || hf != st.hover_full || hr != st.hover_rot || hm != st.hover_mark {
                st.hover_close = hc;
                st.hover_open = ho;
                st.hover_share = hs;
                st.hover_full = hf;
                st.hover_rot = hr;
                st.hover_mark = hm;
                paint();
            }
            // dica do botão parado sob o mouse, como no Mac
            dica::quer(h, &tip_for(), ui::dark());
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            dica::esconde();
            if any_hover() {
                st.hover_close = false;
                st.hover_open = false;
                st.hover_share = false;
                st.hover_full = false;
                st.hover_rot = false;
                st.hover_mark = false;
                paint();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if st.panning {
                st.panning = false;
                let _ = ReleaseCapture();
                return LRESULT(0);
            }
            if st.dragging {
                st.dragging = false;
                let _ = ReleaseCapture();
                return LRESULT(0);
            }
            if st.hover_close {
                close();
            } else if st.hover_full {
                zoom_reset();
                toggle_full();
            } else if st.hover_rot && st.iw > 0 && st.ih > 0 && st.px.len() >= (st.iw * st.ih * 4) as usize {
                // gira 90° para a esquerda, como o Mac
                rotate_left();
                zoom_reset();
                place();
                paint();
                sync_back();
            } else if st.hover_mark || st.hover_open {
                // marcação: abre no app
                let p = st.path.clone();
                close();
                open_path(&p);
            } else if st.hover_share {
                // a janela de Compartilhar do Windows
                match comum::compartilhar::mostrar(st.wnd, &[st.path.clone()]) {
                    Ok(()) => (st.folha, st.folha_em) = (Folha::Pedida, GetTickCount()),
                    Err(e) => log!("visualização rápida: compartilhar falhou: {e}"),
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(w_.0 as u16);
            if vk == VK_ESCAPE && st.full {
                st.full = false;
                zoom_reset();
                place();
                paint();
                sync_back();
                return LRESULT(0);
            }
            if vk == VK_ESCAPE || vk == VK_SPACE {
                close();
                return LRESULT(0);
            }
            if vk == VK_RETURN {
                let p = st.path.clone();
                close();
                open_path(&p);
                return LRESULT(0);
            }
            if !st.text.is_empty() {
                // texto: setas, Page Up/Down, Home/End rolam
                let mut cr = RECT::default();
                let _ = GetClientRect(h, &mut cr);
                let pg = (cr.bottom as f32 / sc() - BAR - 40.0).max(60.0);
                let dy = match vk {
                    VK_DOWN => 40.0,
                    VK_UP => -40.0,
                    VK_NEXT => pg,
                    VK_PRIOR => -pg,
                    VK_END => 1e7,
                    VK_HOME => -1e7,
                    _ => 0.0,
                };
                if dy != 0.0 {
                    texto_rola(dy);
                    paint();
                }
            }
            LRESULT(0)
        }
        WM_MOVE => {
            paint();
            LRESULT(0)
        }
        WM_WINDOWPOSCHANGED => {
            sync_back();
            DefWindowProcW(h, m, w_, l)
        }
        WM_DPICHANGED => {
            place();
            paint();
            LRESULT(0)
        }
        _ => DefWindowProcW(h, m, w_, l),
    }
}
unsafe extern "system" fn back_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w_, l)
}
fn formats() {
    let st = s();
    st.tf_title = Some(fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER, true));
    st.tf_btn = Some(fmt(12.5, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false));
    st.tf_text = Some(ui::format(13.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_LEADING));
}
fn ensure() -> bool {
    let st = s();
    if !st.wnd.0.is_null() {
        return true;
    }
    unsafe {
        let Ok(hi) = GetModuleHandleW(None) else { return false };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi.into(), lpszClassName: w!("ShellQuickLook"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW, w!("ShellQuickLook"), w!("Quick Look"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() {
            return false;
        }
        st.s.hwnd = st.wnd;
        apps::ours().push(st.wnd);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi.into(), lpszClassName: w!("ShellQuickLookFundo"), ..Default::default() });
        st.back = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP, w!("ShellQuickLookFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.glass = !st.back.0.is_null() && backdrop::attach(st.back);
        if !st.back.0.is_null() {
            let c1 = 1u32;
            let none = 0xFFFFFFFEu32;
            let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &c1 as *const _ as *const _, 4);
            let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
            apps::ours().push(st.back);
        }
    }
    formats();
    true
}
pub fn is_open() -> bool {
    visible(s().wnd)
}
pub fn path() -> String {
    if is_open() {
        s().path.clone()
    } else {
        String::new()
    }
}
fn close_now() {
    let st = s();
    st.folha = Folha::Nao;
    if st.wnd.0.is_null() {
        return;
    }
    ui::frame_clock(st.wnd, WM_QL_FRAME, false);
    st.ql_anim_t0 = -1.0;
    st.ql_anim_out = false;
    st.ql_op = 1.0;
    st.ql_sc = 1.0;
    media_stop();
    handler_stop();
    zoom_reset();
    dica::esconde();
    unsafe {
        let _ = KillTimer(st.wnd, 8);
        let _ = SetWindowPos(st.wnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = ShowWindow(st.wnd, SW_HIDE);
        if !st.back.0.is_null() {
            let _ = ShowWindow(st.back, SW_HIDE);
        }
    }
    st.full = false;
    st.gen += 1;
    st.bmp = None;
    st.px.clear();
    st.text.clear();
}
pub fn close() {
    let st = s();
    if st.wnd.0.is_null() || st.ql_anim_out {
        return; // já fechando
    }
    if visible(st.wnd) && st.glass && liquid::golden() {
        // some animado; o vídeo para já
        media_stop();
        handler_stop();
        dica::esconde();
        anim_start(true);
        return;
    }
    close_now();
}
pub fn toggle(path: &str) {
    toggle_with(path, true);
}
pub fn toggle_with(path: &str, activate: bool) {
    if path.is_empty() || !std::path::Path::new(path).exists() {
        return;
    }
    let st = s();
    if st.ql_anim_out {
        close_now(); // fechando ainda: termina já e abre o novo
    }
    if is_open() && path.eq_ignore_ascii_case(&st.path) {
        close();
        return;
    }
    if !ensure() {
        return;
    }
    let opening = !is_open();
    if opening && st.glass && liquid::golden() {
        st.ql_op = 0.0; // a primeira pintura já sai do começo da animação
        st.ql_sc = 0.94;
    }
    load(path);
    place(); // fechado: no meio do monitor do mouse; aberto: fica onde está, no tamanho da prévia nova
    unsafe {
        // do Finder: não tira o foco dele (as setas trocam o arquivo e o espaço fecha, como no Mac)
        let _ = ShowWindow(st.wnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        // por cima do Finder, que está na frente
        let _ = SetWindowPos(st.wnd, if want_top() { HWND_TOPMOST } else { HWND_TOP }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        SetTimer(st.wnd, 8, 300, None);
        if activate {
            let _ = SetForegroundWindow(st.wnd);
        }
    }
    paint();
    sync_back();
    if st.handler {
        if let Some(ph) = st.ph.clone() {
            // Word/PowerPoint: o handler desenha na folha por cima do corpo (place_handler)
            unsafe {
                let mut rc = RECT::default();
                let _ = GetClientRect(st.ph_wnd, &mut rc);
                let r = ph.SetWindow(st.ph_wnd, &rc).and_then(|_| ph.DoPreview());
                if let Err(e) = r {
                    // não desenhou: fica o ícone grande, como antes
                    log!("quick look: DoPreview 0x{:08X}", e.code().0 as u32);
                    let p = st.path.clone();
                    st.skip_handler = true;
                    load(&p);
                    st.skip_handler = false;
                    place();
                    paint();
                    sync_back();
                }
            }
        }
    }
    if opening && st.glass && liquid::golden() {
        anim_start(false);
    }
    log!("quick look: {path}");
}
/// modo foto: o painel com a prévia de `path` no meio da tela (só lê o arquivo)
pub fn foto(tela_w: f32, tela_h: f32, path: &str) {
    if path.is_empty() || !std::path::Path::new(path).exists() {
        return;
    }
    let st = s();
    let k = ui::foto_scale();
    st.foto_k = k;
    st.foto_work = RECT { left: 0, top: (25.0 * k) as i32, right: (tela_w * k) as i32, bottom: ((tela_h - 80.0) * k) as i32 };
    formats();
    load(path);
    let (pw, ph) = panel_size(k);
    let (w_, h) = ((pw * k).round() as i32, (ph * k).round() as i32);
    let (cx, cy) = ((st.foto_work.left + st.foto_work.right) / 2, (st.foto_work.top + st.foto_work.bottom) / 2);
    let wr = RECT { left: cx - w_ / 2, top: cy - h / 2, right: cx - w_ / 2 + w_, bottom: cy - h / 2 + h };
    st.s.foto_pos = (wr.left as f32, wr.top as f32);
    paint_at(wr);
}
#[cfg(test)]
mod testes_folha {
    use super::*;
    #[test]
    fn folha_de_compartilhar_segura_o_quick_look_aberto() {
        assert_eq!(folha_passo(Folha::Nao, false, false, 0), Folha::Nao);
        assert_eq!(folha_passo(Folha::Pedida, true, false, 300), Folha::Pedida); // ainda abrindo
        assert_eq!(folha_passo(Folha::Pedida, false, false, 600), Folha::Aberta);
        assert_eq!(folha_passo(Folha::Aberta, false, true, 60_000), Folha::Aberta);
        assert_eq!(folha_passo(Folha::Aberta, false, false, 900), Folha::Nao); // foi para outro app
        assert_eq!(folha_passo(Folha::Aberta, true, false, 60_000), Folha::Nao); // o foco voltou
        assert_eq!(folha_passo(Folha::Pedida, true, false, 10_001), Folha::Nao); // nunca apareceu
    }
}
