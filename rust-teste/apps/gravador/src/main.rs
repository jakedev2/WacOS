//! Gravador (Voice Memos): grava o microfone e toca as gravações, como o Gravador do Mac.
//!
//! À esquerda a lista "Todas as Gravações" (nome, data e duração) com o botão vermelho de gravar embaixo; à direita a
//! gravação escolhida com a forma de onda, o cursor de tocar, o tempo e os controles (-15 s, tocar/pausar, +15 s,
//! apagar). Gravando, a forma de onda corre ao vivo e o botão vira o quadrado de parar.
//!
//! As gravações são WAV (16 bits, mono, 44,1 kHz) em %APPDATA%\Shell\Gravacoes: o nome do arquivo é o nome da
//! gravação (renomear = clicar no título). Áudio pelo waveIn/waveOut do Windows, sem fila de mensagens: um timer de
//! 30 ms recolhe os blocos gravados e move o cursor.
//!
//! O Leopard não tinha Gravador (chegou ao Mac no Mojave); no tema Leopard o app usa a cara dos apps do 10.5: barra
//! de metal, lista listrada e a seleção em degradê azul.
#![windows_subsystem = "windows"]

use std::path::{Path, PathBuf};

use comum::app2d::{self, *};
use comum::ctxmenu::{self, Item};
use comum::windows::core::{PCWSTR, PSTR};
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW};
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::Media::{MMTIME, TIME_BYTES};
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

const BARRA: f32 = 52.0;
const LISTA: f32 = 300.0;
const LINHA: f32 = 62.0;
const RODAPE: f32 = 96.0;
const T_AUDIO: usize = 1;
const TAXA: u32 = 44100;
const BLOCO: usize = (TAXA as usize / 10) * 2; // 100 ms de amostras de 16 bits
const PICOS_POR_S: usize = 20; // a forma de onda guarda um pico a cada 50 ms

#[derive(Clone)]
struct Memo {
    caminho: PathBuf,
    nome: String,
    data: i64, // minutos (comum::app2d)
    dur: f64,
}

struct Gravando {
    h: HWAVEIN,
    blocos: Vec<Box<(WAVEHDR, Vec<u8>)>>,
    dados: Vec<u8>,
    picos: Vec<f32>,
    acc: (f32, usize),
}
struct Tocando {
    h: HWAVEOUT,
    hdr: Box<WAVEHDR>,
    base: usize, // byte do arquivo em que este trecho começou
    pausado: bool,
}

#[derive(Clone, Copy)]
struct Hit {
    kind: i32,
    arg: i32,
    r: RectF,
}

struct St {
    memos: Vec<Memo>,
    sel: i32,
    audio: Vec<u8>, // PCM da gravação escolhida
    picos: Vec<f32>,
    pos: usize, // byte em que o cursor está (parado)
    grav: Option<Gravando>,
    toca: Option<Tocando>,
    hits: Vec<Hit>,
    arrastando: bool,
    scroll: f32,
    busca: String,
}
static A: Global<Option<St>> = Global::new(None);
fn a() -> &'static mut St {
    A.get().as_mut().unwrap()
}
fn leo() -> bool {
    comum::leopard::on()
}
fn hit(kind: i32, arg: i32, r: RectF) {
    a().hits.push(Hit { kind, arg, r });
}

// ---- arquivos
fn pasta() -> PathBuf {
    // --pasta <dir>: outra pasta (testes e fotos sem mexer nas gravações da pessoa)
    let p = arg_valor("--pasta").map(PathBuf::from).unwrap_or_else(|| data_path("Gravacoes"));
    let _ = std::fs::create_dir_all(&p);
    p
}
fn formato() -> WAVEFORMATEX {
    WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 1, nSamplesPerSec: TAXA, nAvgBytesPerSec: TAXA * 2, nBlockAlign: 2, wBitsPerSample: 16, cbSize: 0 }
}
fn gravar_wav(p: &Path, pcm: &[u8]) -> bool {
    let mut b = Vec::with_capacity(44 + pcm.len());
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&TAXA.to_le_bytes());
    b.extend_from_slice(&(TAXA * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    b.extend_from_slice(pcm);
    std::fs::write(p, b).is_ok()
}
/// lê um WAV PCM: devolve as amostras convertidas para 16 bits mono 44,1 kHz (o waveOut toca o formato do app)
fn ler_wav(p: &Path) -> Option<Vec<u8>> {
    let b = std::fs::read(p).ok()?;
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let (mut i, mut canais, mut taxa, mut bits, mut dados) = (12usize, 1u16, TAXA, 16u16, None);
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let n = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let corpo = &b[i + 8..(i + 8 + n).min(b.len())];
        if id == b"fmt " && corpo.len() >= 16 {
            if u16::from_le_bytes([corpo[0], corpo[1]]) != 1 {
                return None; // só PCM
            }
            canais = u16::from_le_bytes([corpo[2], corpo[3]]).max(1);
            taxa = u32::from_le_bytes(corpo[4..8].try_into().ok()?);
            bits = u16::from_le_bytes([corpo[14], corpo[15]]);
        } else if id == b"data" {
            dados = Some(corpo);
        }
        i += 8 + n + (n & 1);
    }
    let d = dados?;
    if canais == 1 && taxa == TAXA && bits == 16 {
        return Some(d.to_vec());
    }
    // converte (mistura os canais e reamostra pelo vizinho mais perto)
    let bps = (bits / 8) as usize * canais as usize;
    if bps == 0 || taxa == 0 {
        return None;
    }
    let quadros = d.len() / bps;
    let saida = (quadros as u64 * TAXA as u64 / taxa as u64) as usize;
    let mut o = Vec::with_capacity(saida * 2);
    for k in 0..saida {
        let q = (k as u64 * taxa as u64 / TAXA as u64) as usize;
        let mut soma = 0i32;
        for c in 0..canais as usize {
            let at = q * bps + c * (bits / 8) as usize;
            let v = match bits {
                8 => (d[at] as i32 - 128) << 8,
                16 => i16::from_le_bytes([d[at], d[at + 1]]) as i32,
                24 => i32::from_le_bytes([0, d[at], d[at + 1], d[at + 2]]) >> 16,
                32 => i32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]]) >> 16,
                _ => 0,
            };
            soma += v;
        }
        o.extend_from_slice(&((soma / canais as i32).clamp(-32768, 32767) as i16).to_le_bytes());
    }
    Some(o)
}
fn duracao_wav(p: &Path) -> f64 {
    // pelo cabeçalho, sem ler o arquivo todo
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(p) else { return 0.0 };
    let mut h = [0u8; 256];
    let n = f.read(&mut h).unwrap_or(0);
    let h = &h[..n];
    let mut taxa_b = TAXA as f64 * 2.0;
    let mut i = 12;
    while i + 8 <= h.len() {
        let id = &h[i..i + 4];
        let sz = u32::from_le_bytes(h[i + 4..i + 8].try_into().unwrap()) as usize;
        if id == b"fmt " && i + 16 <= h.len() {
            taxa_b = u32::from_le_bytes(h[i + 16..i + 20].try_into().unwrap_or([0; 4])) as f64;
        } else if id == b"data" {
            return if taxa_b > 0.0 { sz as f64 / taxa_b } else { 0.0 };
        }
        i += 8 + sz + (sz & 1);
    }
    0.0
}
fn minutos_de(p: &Path) -> i64 {
    std::fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64 / 60).unwrap_or(0)
}
fn carregar_lista() {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(pasta()) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().map(|x| x.eq_ignore_ascii_case("wav")).unwrap_or(false) {
                let nome = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                v.push(Memo { dur: duracao_wav(&p), data: minutos_de(&p), nome, caminho: p });
            }
        }
    }
    v.sort_by(|a, b| b.data.cmp(&a.data).then(b.nome.cmp(&a.nome)));
    a().memos = v;
}
fn picos_de(pcm: &[u8]) -> Vec<f32> {
    let por = (TAXA as usize / PICOS_POR_S) * 2;
    pcm.chunks(por)
        .map(|c| {
            let mut m = 0i32;
            for s in c.chunks_exact(2) {
                m = m.max((i16::from_le_bytes([s[0], s[1]]) as i32).abs());
            }
            (m as f32 / 32768.0).sqrt().min(1.0)
        })
        .collect()
}
fn escolher(i: i32) {
    parar();
    a().sel = i;
    a().pos = 0;
    a().audio.clear();
    a().picos.clear();
    if let Some(m) = a().memos.get(i as usize).cloned() {
        if let Some(pcm) = ler_wav(&m.caminho) {
            a().picos = picos_de(&pcm);
            a().audio = pcm;
        }
    }
    invalidate();
}
fn nome_novo() -> String {
    let base = tr_pick("Nova Gravação", "New Recording");
    let mut n = 1;
    loop {
        let nome = if n == 1 { base.clone() } else { format!("{base} {n}") };
        if !pasta().join(format!("{nome}.wav")).exists() {
            return nome;
        }
        n += 1;
    }
}

// ---- gravar
fn comecar_gravacao() {
    parar();
    unsafe {
        let fmt = formato();
        let mut h = HWAVEIN::default();
        let r = waveInOpen(Some(&mut h), WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL);
        if r != 0 {
            message_box(
                &tr_pick(
                    "Não foi possível usar o microfone. Confira se há um microfone ligado e se os apps da área de trabalho podem usá-lo (Configurações > Privacidade > Microfone).",
                    "The microphone couldn’t be used. Check that a microphone is connected and that desktop apps may use it (Settings > Privacy > Microphone).",
                ),
                &tr_pick("Gravador", "Voice Memos"),
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
        let mut g = Gravando { h, blocos: Vec::new(), dados: Vec::new(), picos: Vec::new(), acc: (0.0, 0) };
        for _ in 0..6 {
            let mut b = Box::new((WAVEHDR::default(), vec![0u8; BLOCO]));
            b.0.lpData = PSTR(b.1.as_mut_ptr());
            b.0.dwBufferLength = BLOCO as u32;
            waveInPrepareHeader(h, &mut b.0, std::mem::size_of::<WAVEHDR>() as u32);
            waveInAddBuffer(h, &mut b.0, std::mem::size_of::<WAVEHDR>() as u32);
            g.blocos.push(b);
        }
        waveInStart(h);
        a().grav = Some(g);
    }
    invalidate();
}
fn recolher() {
    let Some(g) = a().grav.as_mut() else { return };
    unsafe {
        for b in g.blocos.iter_mut() {
            if b.0.dwFlags & WHDR_DONE != 0 {
                let n = b.0.dwBytesRecorded as usize;
                let pedaco = &b.1[..n.min(b.1.len())];
                g.dados.extend_from_slice(pedaco);
                // picos de 50 ms para a forma de onda ao vivo
                let por = TAXA as usize / PICOS_POR_S;
                for s in pedaco.chunks_exact(2) {
                    let v = (i16::from_le_bytes([s[0], s[1]]) as f32).abs() / 32768.0;
                    g.acc.0 = g.acc.0.max(v);
                    g.acc.1 += 1;
                    if g.acc.1 >= por {
                        g.picos.push(g.acc.0.sqrt().min(1.0));
                        g.acc = (0.0, 0);
                    }
                }
                b.0.dwFlags &= !WHDR_DONE;
                b.0.dwBytesRecorded = 0;
                waveInAddBuffer(g.h, &mut b.0, std::mem::size_of::<WAVEHDR>() as u32);
            }
        }
    }
}
fn terminar_gravacao() {
    let Some(mut g) = a().grav.take() else { return };
    unsafe {
        let _ = waveInStop(g.h);
        // o que já entrou nos blocos ainda conta
        for b in g.blocos.iter() {
            if b.0.dwBytesRecorded > 0 {
                g.dados.extend_from_slice(&b.1[..b.0.dwBytesRecorded as usize]);
            }
        }
        let _ = waveInReset(g.h);
        for b in g.blocos.iter_mut() {
            waveInUnprepareHeader(g.h, &mut b.0, std::mem::size_of::<WAVEHDR>() as u32);
        }
        waveInClose(g.h);
    }
    if g.dados.len() < (TAXA as usize / 4) * 2 {
        invalidate();
        return; // menos de 1/4 s: nada para guardar
    }
    let nome = nome_novo();
    let p = pasta().join(format!("{nome}.wav"));
    if !gravar_wav(&p, &g.dados) {
        message_box(&tr_pick("Não foi possível salvar a gravação.", "The recording couldn’t be saved."), &tr_pick("Gravador", "Voice Memos"), MB_OK | MB_ICONERROR);
        return;
    }
    carregar_lista();
    if let Some(i) = a().memos.iter().position(|m| m.caminho == p) {
        escolher(i as i32);
    }
}

// ---- tocar
fn tocar_de(byte: usize) {
    parar();
    if a().audio.is_empty() {
        return;
    }
    let ini = (byte & !1).min(a().audio.len());
    if ini >= a().audio.len() {
        return;
    }
    unsafe {
        let fmt = formato();
        let mut h = HWAVEOUT::default();
        if waveOutOpen(Some(&mut h), WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) != 0 {
            return;
        }
        let mut hdr = Box::new(WAVEHDR::default());
        hdr.lpData = PSTR(a().audio.as_mut_ptr().add(ini));
        hdr.dwBufferLength = (a().audio.len() - ini) as u32;
        waveOutPrepareHeader(h, &mut *hdr, std::mem::size_of::<WAVEHDR>() as u32);
        waveOutWrite(h, &mut *hdr, std::mem::size_of::<WAVEHDR>() as u32);
        a().toca = Some(Tocando { h, hdr, base: ini, pausado: false });
    }
    invalidate();
}
fn posicao_atual() -> usize {
    match &a().toca {
        Some(t) => unsafe {
            let mut mm = MMTIME { wType: TIME_BYTES, ..Default::default() };
            waveOutGetPosition(t.h, &mut mm, std::mem::size_of::<MMTIME>() as u32);
            (t.base + mm.u.cb as usize).min(a().audio.len())
        },
        None => a().pos,
    }
}
fn parar() {
    if let Some(mut t) = a().toca.take() {
        unsafe {
            let mut mm = MMTIME { wType: TIME_BYTES, ..Default::default() };
            waveOutGetPosition(t.h, &mut mm, std::mem::size_of::<MMTIME>() as u32);
            a().pos = (t.base + mm.u.cb as usize).min(a().audio.len());
            let _ = waveOutReset(t.h);
            waveOutUnprepareHeader(t.h, &mut *t.hdr, std::mem::size_of::<WAVEHDR>() as u32);
            waveOutClose(t.h);
        }
    }
}
fn tocar_pausar() {
    if a().grav.is_some() {
        return;
    }
    match a().toca.as_mut() {
        Some(t) if !t.pausado => unsafe {
            waveOutPause(t.h);
            t.pausado = true;
        },
        Some(t) => unsafe {
            waveOutRestart(t.h);
            t.pausado = false;
        },
        None => {
            let p = if a().pos + 2 >= a().audio.len() { 0 } else { a().pos };
            tocar_de(p);
        }
    }
    invalidate();
}
fn pular(seg: f64) {
    let atual = posicao_atual() as f64;
    let novo = (atual + seg * TAXA as f64 * 2.0).clamp(0.0, a().audio.len() as f64) as usize & !1;
    let tocando = a().toca.as_ref().map(|t| !t.pausado).unwrap_or(false);
    parar();
    a().pos = novo;
    if tocando {
        tocar_de(novo);
    }
    invalidate();
}
fn tocando() -> bool {
    a().toca.as_ref().map(|t| !t.pausado).unwrap_or(false)
}

fn tempo(s: f64, centesimos: bool) -> String {
    let s = s.max(0.0);
    let m = (s / 60.0) as u64;
    let r = s - m as f64 * 60.0;
    if centesimos {
        format!("{m:02}:{:05.2}", r)
    } else {
        format!("{m}:{:02}", r as u64)
    }
}
fn data_txt(min: i64) -> String {
    let dia = |m: i64| {
        let st = from_min(m);
        (st.wYear, st.wMonth, st.wDay)
    };
    if dia(min) == dia(now_min()) {
        let st = from_min(min);
        format!("{}:{:02}", st.wHour, st.wMinute)
    } else if dia(min) == dia(now_min() - 1440) {
        tr_pick("Ontem", "Yesterday")
    } else {
        let st = from_min(min);
        format!("{} {}, {}", month_name(st.wMonth as i32).chars().take(3).collect::<String>(), st.wDay, st.wYear)
    }
}

// ---- desenho
fn cores() -> (Cor, Cor, Cor, Cor) {
    let d = dark() && !leo();
    let tinta = if d { rgb(245, 245, 247, 1.0) } else { rgb(29, 29, 31, 1.0) };
    let cinza = if d { rgb(152, 152, 157, 1.0) } else { rgb(120, 120, 125, 1.0) };
    let linha = if d { rgb(255, 255, 255, 0.10) } else { rgb(0, 0, 0, 0.10) };
    let fundo = if d { rgb(30, 30, 30, 1.0) } else { rgb(255, 255, 255, 1.0) };
    (tinta, cinza, linha, fundo)
}
fn vermelho() -> Cor {
    rgb(255, 59, 48, 1.0)
}
fn botao_gravar(c: Ponto, gravando: bool) {
    let (tinta, _, _, _) = cores();
    if leo() {
        // o botão gel vermelho do Aqua
        circle(c, 25.0, rgb(0, 0, 0, 0.35), true, 1.0);
        unsafe {
            if let Some(lb) = linear(app2d::rt(), &[(0.0, rgb(255, 140, 130, 1.0)), (0.5, rgb(225, 30, 20, 1.0)), (1.0, rgb(255, 90, 70, 1.0))], pt(0.0, c.y - 24.0), pt(0.0, c.y + 24.0)) {
                app2d::rt().FillEllipse(&comum::ell(c, 24.0, 24.0), &lb);
            }
        }
        fill(rf(c.x - 14.0, c.y - 22.0, c.x + 14.0, c.y - 8.0), rgb(255, 255, 255, 0.35), 8.0);
        if gravando {
            fill(rf(c.x - 8.0, c.y - 8.0, c.x + 8.0, c.y + 8.0), rgb(255, 255, 255, 1.0), 2.0);
        }
        return;
    }
    circle(c, 27.0, if dark() { rgb(255, 255, 255, 0.85) } else { rgb(0, 0, 0, 0.18) }, false, 3.0);
    if gravando {
        fill(rf(c.x - 11.0, c.y - 11.0, c.x + 11.0, c.y + 11.0), vermelho(), 4.0);
    } else {
        circle(c, 22.0, vermelho(), true, 1.0);
    }
    let _ = tinta;
}
fn desenhar_onda(r: RectF, picos: &[f32], fim_tocado: f32, ao_vivo: bool) {
    let (tinta, cinza, linha, _) = cores();
    let meio = (r.top + r.bottom) / 2.0;
    let alt = (r.bottom - r.top) / 2.0 - 4.0;
    // as marcas de tempo no alto, como na régua do Mac
    let passo = 4.0; // largura de cada barra + vão
    let n = ((r.right - r.left) / passo) as usize;
    fill(rf(r.left, meio - 0.25, r.right, meio + 0.25), linha, 0.0);
    if picos.is_empty() {
        return;
    }
    if ao_vivo {
        // gravando: os picos mais novos à direita do meio, correndo para a esquerda
        let cx = (r.left + r.right) / 2.0;
        let vis = ((cx - r.left) / passo) as usize;
        let ini = picos.len().saturating_sub(vis);
        for (k, p) in picos[ini..].iter().enumerate() {
            let x = cx - (picos.len() - ini - k) as f32 * passo;
            let h = (p * alt).max(1.0);
            fill(rf(x, meio - h, x + 2.5, meio + h), vermelho(), 1.25);
        }
        fill(rf(cx - 0.75, r.top, cx + 0.75, r.bottom), vermelho(), 0.0);
        return;
    }
    // tocar: a gravação toda espalhada na largura
    for k in 0..n {
        let i = k * picos.len() / n.max(1);
        let p = picos.get(i).copied().unwrap_or(0.0);
        let x = r.left + k as f32 * passo;
        let h = (p * alt).max(1.0);
        let tocado = (k as f32 / n as f32) <= fim_tocado;
        fill(rf(x, meio - h, x + 2.5, meio + h), if tocado { tinta } else { cinza }, 1.25);
    }
    let px = r.left + (r.right - r.left) * fim_tocado.clamp(0.0, 1.0);
    let azul = if leo() { rgb(56, 117, 215, 1.0) } else { kit::destaque() };
    fill(rf(px - 0.75, r.top + 6.0, px + 0.75, r.bottom), azul, 0.0);
    circle(pt(px, r.top + 6.0), 4.5, azul, true, 1.0);
    hit(30, 0, r);
}

/// o "15" dentro da seta circular (lado -1 volta, 1 avança), como os botões do Gravador do Mac
fn seta_15(r: RectF, lado: f32, cor: Cor, f: &IDWriteTextFormat) {
    let c = pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    let raio = 13.0;
    // o arco: quase a volta toda, aberto no alto do lado da ponta
    let mut pts = Vec::new();
    for k in 0..=40 {
        let t = (25.0 + k as f32 * (300.0 / 40.0)).to_radians();
        let ang = if lado > 0.0 { -std::f32::consts::FRAC_PI_2 + t } else { -std::f32::consts::FRAC_PI_2 - t };
        pts.push(pt(c.x + raio * ang.cos(), c.y + raio * ang.sin()));
    }
    polyline(&pts, cor, 1.7, false);
    // a ponta da seta no começo do arco
    let a0 = if lado > 0.0 { -std::f32::consts::FRAC_PI_2 + 25f32.to_radians() } else { -std::f32::consts::FRAC_PI_2 - 25f32.to_radians() };
    let p0 = pt(c.x + raio * a0.cos(), c.y + raio * a0.sin());
    strokes(&[(p0, pt(p0.x - lado * 6.0, p0.y - 3.5)), (p0, pt(p0.x - lado * 4.5, p0.y + 5.0))], cor, 1.7);
    text("15", f, rf(c.x - 12.0, c.y - 8.0, c.x + 12.0, c.y + 8.0), cor);
}

fn paint() {
    if !begin_paint() {
        return;
    }
    a().hits.clear();
    let sz = size();
    let leo = leo();
    let dark = dark() && !leo;
    let vidro = bar() > 0.0;
    let (tinta, cinza, linha, fundo) = cores();
    clear(fundo);
    let top = BARRA;
    let ic = fmt_full(16.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family()));
    // ---- a lista
    let lw = LISTA.min(sz.width * 0.45);
    if leo {
        fill(rf(0.0, top, lw, sz.height), rgb(255, 255, 255, 1.0), 0.0);
    } else {
        fill(rf(0.0, 0.0, lw, sz.height), sidebar_color(), 0.0);
    }
    fill(rf(lw - 0.5, top, lw, sz.height), linha, 0.0);
    let f_tit = fmt_wa(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let f_sub = fmt_wa(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
    let f_dur = fmt_wa(12.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_TRAILING);
    let f_grande = fmt_wa(22.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let lista_top = top + if leo { 0.0 } else { 44.0 };
    if !leo {
        text(&tr_pick("Todas as Gravações", "All Recordings"), &f_grande, rf(18.0, top + 6.0, lw - 10.0, top + 40.0), tinta);
    }
    let corpo = rf(0.0, lista_top, lw, sz.height - RODAPE);
    push_clip(corpo);
    let q = a().busca.to_lowercase();
    let mut y = lista_top - a().scroll;
    let mut vis = 0;
    for (i, m) in a().memos.clone().iter().enumerate() {
        if !q.is_empty() && !m.nome.to_lowercase().contains(&q) {
            continue;
        }
        let r = rf(if leo { 0.0 } else { 10.0 }, y, lw - if leo { 0.0 } else { 10.0 }, y + LINHA);
        y += LINHA;
        vis += 1;
        if r.bottom < corpo.top || r.top > corpo.bottom {
            continue;
        }
        let sel = a().sel == i as i32;
        if leo {
            if sel {
                unsafe {
                    if let Some(lb) = linear(app2d::rt(), &[(0.0, rgb(96, 152, 226, 1.0)), (1.0, rgb(41, 102, 200, 1.0))], pt(0.0, r.top), pt(0.0, r.bottom)) {
                        app2d::rt().FillRectangle(&r, &lb);
                    }
                }
            } else if vis % 2 == 0 {
                fill(r, rgb(237, 243, 254, 1.0), 0.0);
            }
        } else if sel {
            fill(r, if vidro { rgb(0, 0, 0, if dark { 0.3 } else { 0.08 }) } else if dark { rgb(255, 255, 255, 0.12) } else { rgb(0, 0, 0, 0.08) }, 8.0);
        }
        let (c1, c2) = if leo && sel { (rgb(255, 255, 255, 1.0), rgb(255, 255, 255, 0.85)) } else { (tinta, cinza) };
        text(&m.nome, &f_tit, rf(r.left + 12.0, r.top + 10.0, r.right - 12.0, r.top + 30.0), c1);
        text(&data_txt(m.data), &f_sub, rf(r.left + 12.0, r.top + 32.0, r.right - 70.0, r.top + 50.0), c2);
        text(&tempo(m.dur, false), &f_dur, rf(r.right - 80.0, r.top + 32.0, r.right - 12.0, r.top + 50.0), c2);
        if !sel && !leo {
            fill(rf(r.left + 12.0, r.bottom - 0.5, r.right - 4.0, r.bottom), linha, 0.0);
        }
        hit(1, i as i32, r);
    }
    pop_clip();
    if a().memos.is_empty() {
        let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        text(&tr_pick("Nenhuma Gravação", "No Recordings"), &f, rf(0.0, lista_top + 60.0, lw, lista_top + 90.0), cinza);
    }
    // o rodapé com o botão de gravar
    let rod = rf(0.0, sz.height - RODAPE, lw, sz.height);
    if leo {
        unsafe { comum::leopard::metal(app2d::rt(), rod, true, false, false, 0.0) };
    } else {
        fill(rf(0.0, rod.top, lw - 0.5, rod.top + 0.5), linha, 0.0);
    }
    let c = pt(lw / 2.0, rod.top + RODAPE / 2.0);
    botao_gravar(c, a().grav.is_some());
    hit(2, 0, rf(c.x - 30.0, c.y - 30.0, c.x + 30.0, c.y + 30.0));
    // ---- o detalhe
    let det = rf(lw, top, sz.width, sz.height);
    let x = det.left + 32.0;
    let xr = det.right - 32.0;
    let f_nome = fmt_wa(22.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_LEADING);
    let f_tempo = fmt_full(30.0, DWRITE_FONT_WEIGHT_LIGHT, DWRITE_TEXT_ALIGNMENT_CENTER, false, None);
    if let Some(g) = &a().grav {
        let secs = g.dados.len() as f64 / (TAXA as f64 * 2.0);
        text(&nome_novo(), &f_nome, rf(x, det.top + 18.0, xr, det.top + 48.0), tinta);
        text(&tr_pick("Gravando…", "Recording…"), &f_sub, rf(x, det.top + 50.0, xr, det.top + 68.0), vermelho());
        let onda = rf(x, det.top + 96.0, xr, det.bottom - 150.0);
        let picos = g.picos.clone();
        desenhar_onda(onda, &picos, 0.0, true);
        text(&tempo(secs, true), &f_tempo, rf(det.left, onda.bottom + 16.0, det.right, onda.bottom + 56.0), tinta);
        let bc = pt((det.left + det.right) / 2.0, det.bottom - 56.0);
        botao_gravar(bc, true);
        hit(2, 0, rf(bc.x - 30.0, bc.y - 30.0, bc.x + 30.0, bc.y + 30.0));
    } else if let Some(m) = a().memos.get(a().sel.max(0) as usize).cloned().filter(|_| a().sel >= 0) {
        let tr_ = rf(x, det.top + 18.0, xr, det.top + 48.0);
        text(&m.nome, &f_nome, tr_, tinta);
        hit(5, 0, rf(tr_.left, tr_.top, tr_.left + text_w(&f_nome, &m.nome) + 8.0, tr_.bottom));
        let st = from_min(m.data);
        text(&format!("{} {}, {}  {}:{:02}", month_name(st.wMonth as i32), st.wDay, st.wYear, st.wHour, st.wMinute), &f_sub, rf(x, det.top + 50.0, xr, det.top + 68.0), cinza);
        let total = a().audio.len().max(1) as f32;
        let p = posicao_atual();
        let onda = rf(x, det.top + 96.0, xr, det.bottom - 150.0);
        let picos = a().picos.clone();
        desenhar_onda(onda, &picos, p as f32 / total, false);
        let secs = p as f64 / (TAXA as f64 * 2.0);
        text(&tempo(secs, true), &f_tempo, rf(det.left, onda.bottom + 12.0, det.right, onda.bottom + 52.0), tinta);
        // -15  ▶  +15  e o lixo à direita
        let cy = det.bottom - 56.0;
        let cx = (det.left + det.right) / 2.0;
        let f15 = fmt_wa(9.0, DWRITE_FONT_WEIGHT_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER);
        let ic_g = fmt_full(26.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family()));
        let ic_m = fmt_full(24.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER, false, Some(&icon_family()));
        let r_v = rf(cx - 96.0, cy - 22.0, cx - 52.0, cy + 22.0);
        let r_p = rf(cx - 26.0, cy - 26.0, cx + 26.0, cy + 26.0);
        let r_a = rf(cx + 52.0, cy - 22.0, cx + 96.0, cy + 22.0);
        if bar() > 0.0 || comum::tema::vidro() {
            glass_button(r_p, dark, false);
        }
        seta_15(r_v, -1.0, tinta, &f15);
        text(if tocando() { "\u{E769}" } else { "\u{E768}" }, &ic_g, r_p, tinta);
        seta_15(r_a, 1.0, tinta, &f15);
        let _ = &ic_m;
        hit(10, 0, r_v);
        hit(11, 0, r_p);
        hit(12, 0, r_a);
        let r_l = rf(xr - 36.0, cy - 18.0, xr, cy + 18.0);
        text("\u{E74D}", &ic, r_l, cinza);
        hit(13, 0, r_l);
        let _ = &ic;
    } else {
        let f = fmt_wa(15.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        let msg = if a().memos.is_empty() { tr_pick("Toque no botão vermelho para gravar", "Tap the red button to record") } else { tr_pick("Nenhuma Gravação Selecionada", "No Recording Selected") };
        text(&msg, &f, rf(det.left, (det.top + det.bottom) / 2.0 - 15.0, det.right, (det.top + det.bottom) / 2.0 + 15.0), cinza);
    }
    // ---- a barra de cima
    if leo {
        unsafe { comum::leopard::metal(app2d::rt(), rf(0.0, 0.0, sz.width, BARRA), true, false, true, 0.0) };
        let ft = fmt_wa(11.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_CENTER);
        text(&tr_pick("Gravador", "Voice Memos"), &ft, rf(0.0, 0.0, sz.width, 14.0), rgb(40, 40, 40, 1.0));
        fill(rf(0.0, BARRA - 1.0, sz.width, BARRA), rgb(0, 0, 0, 0.45), 0.0);
    } else if !vidro {
        fill(rf(0.0, 0.0, sz.width, BARRA), if dark { rgb(44, 44, 46, 1.0) } else { rgb(246, 246, 246, 1.0) }, 0.0);
        fill(rf(0.0, BARRA - 0.5, sz.width, BARRA), linha, 0.0);
    }
    // a busca, como no Gravador do Mac
    let d = if vidro && comum::semaforo::direita() { 84.0 } else { 0.0 };
    let sr = rf(sz.width - 14.0 - d - 190.0, if leo { 17.0 } else { 10.0 }, sz.width - 14.0 - d, if leo { 41.0 } else { 42.0 });
    if leo {
        fill(sr, rgb(255, 255, 255, 1.0), 12.0);
        stroke_rect(sr, rgb(0, 0, 0, 0.45), 12.0, 1.0);
    } else {
        glass_field(sr, dark);
    }
    icon_search(pt(sr.left + 16.0, (sr.top + sr.bottom) / 2.0), if leo { rgb(90, 90, 90, 1.0) } else { cinza }, 0.85);
    if app2d::s().field.h.0.is_null() {
        let qq = a().busca.clone();
        let f = fmt_wa(13.0, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_TEXT_ALIGNMENT_LEADING);
        text(if qq.is_empty() { "" } else { &qq }, &f, rf(sr.left + 30.0, sr.top, sr.right - 8.0, sr.bottom), if leo { rgb(0, 0, 0, 1.0) } else { tinta });
        if qq.is_empty() && !leo {
            text(&tr_pick("Buscar", "Search"), &f, rf(sr.left + 30.0, sr.top, sr.right - 8.0, sr.bottom), cinza);
        }
    }
    hit(4, 0, sr);
    bar_button(sr);
    end_paint();
}

fn apagar() {
    let Some(m) = a().memos.get(a().sel.max(0) as usize).cloned().filter(|_| a().sel >= 0) else { return };
    let msg = tr_pick("Apagar “{}”? A gravação vai para a Lixeira.", "Delete “{}”? The recording moves to the Trash.").replace("{}", &m.nome);
    if message_box(&msg, &tr_pick("Gravador", "Voice Memos"), MB_OKCANCEL | MB_ICONWARNING) != IDOK {
        return;
    }
    parar();
    a().audio.clear();
    // para a Lixeira (o Windows guarda), não apaga de vez
    let mut from = wz(&m.caminho.to_string_lossy());
    from.push(0); // a lista do SHFileOperation termina com dois zeros
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(from.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16, ..Default::default() };
    unsafe {
        let _ = SHFileOperationW(&mut op);
    }
    let i = a().sel;
    carregar_lista();
    let n = a().memos.len() as i32;
    if n > 0 {
        escolher(i.min(n - 1));
    } else {
        a().sel = -1;
    }
    invalidate();
}
fn renomear() {
    let Some(m) = a().memos.get(a().sel.max(0) as usize).cloned().filter(|_| a().sel >= 0) else { return };
    let x = LISTA.min(size().width * 0.45) + 32.0;
    let r = rf(x, BARRA + 18.0, size().width - 32.0, BARRA + 48.0);
    let antigo = m.caminho.clone();
    field_open(r, &m.nome, 22.0, true, move |t, key| {
        if key == VK_ESCAPE.0 as i32 {
            invalidate();
            return;
        }
        let limpo: String = t.trim().chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
        if limpo.is_empty() {
            invalidate();
            return;
        }
        let novo = antigo.with_file_name(format!("{limpo}.wav"));
        if novo != antigo && !novo.exists() {
            parar();
            if std::fs::rename(&antigo, &novo).is_ok() {
                carregar_lista();
                if let Some(i) = a().memos.iter().position(|m| m.caminho == novo) {
                    a().sel = i as i32;
                }
            }
        }
        invalidate();
    });
}
fn exportar() {
    let Some(m) = a().memos.get(a().sel.max(0) as usize).cloned().filter(|_| a().sel >= 0) else { return };
    if let Some(dest) = pick_file(true, &[("WAV", "*.wav")], Some(&format!("{}.wav", m.nome)), None) {
        let _ = std::fs::copy(&m.caminho, dest);
    }
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s_ = sc();
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => on_size(l),
            WM_DPICHANGED => on_dpi(w_, l),
            WM_SETTINGCHANGE => invalidate(),
            m_ if m_ == WM_APP + 77 => field_close(),
            WM_CTLCOLOREDIT => {
                let bg = if leo() { colorref(255, 255, 255) } else if dark() { colorref(40, 40, 40) } else { colorref(255, 255, 255) };
                return field_colors(comum::windows::Win32::Graphics::Gdi::HDC(w_.0 as *mut _), bg);
            }
            WM_COMMAND if hiword(w_.0) == 0x0300 => {
                let fh = app2d::s().field.h;
                // só a busca filtra ao vivo (o campo do título renomeia ao terminar)
                if !fh.0.is_null() && a().hits.iter().any(|x| x.kind == 4) && app2d::s().field.h == fh {
                    let n = GetWindowTextLengthW(fh);
                    let mut buf = vec![0u16; n as usize + 1];
                    let got = GetWindowTextW(fh, &mut buf);
                    let t = String::from_utf16_lossy(&buf[..got as usize]);
                    if BUSCANDO.load(std::sync::atomic::Ordering::Relaxed) {
                        a().busca = t;
                        a().scroll = 0.0;
                        invalidate();
                    }
                }
            }
            WM_TIMER if w_.0 == T_AUDIO => {
                if a().grav.is_some() {
                    recolher();
                    invalidate();
                } else if let Some(t) = &a().toca {
                    if !t.pausado {
                        if t.hdr.dwFlags & WHDR_DONE != 0 {
                            parar();
                            a().pos = a().audio.len();
                        }
                        invalidate();
                    }
                }
            }
            WM_MOUSEWHEEL => {
                let vis = size().height - BARRA - 44.0 - RODAPE;
                let n = a().memos.len() as f32;
                let mx = (n * LINHA - vis).max(0.0);
                a().scroll = (a().scroll - wheel_delta(w_) / 120.0 * 60.0).clamp(0.0, mx);
                invalidate();
            }
            WM_LBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDBLCLK => {
                let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
                if !app2d::s().field.h.0.is_null() {
                    field_close();
                }
                let Some(ht) = a().hits.iter().rev().find(|ht| in_rect(&ht.r, x, y)).copied() else { return LRESULT(0) };
                if m == WM_RBUTTONUP {
                    if ht.kind == 1 {
                        if a().sel != ht.arg {
                            escolher(ht.arg);
                        }
                        let p = to_screen(h, get_x_lparam(l), get_y_lparam(l));
                        let items = [
                            Item::new(tr_pick("Tocar", "Play"), 1),
                            Item::new(tr_pick("Renomear", "Rename"), 2),
                            Item::new(tr_pick("Mostrar no Finder", "Show in Finder"), 3),
                            Item::new(tr_pick("Exportar…", "Export…"), 4),
                            Item::sep(),
                            Item::new(tr_pick("Apagar", "Delete"), 5),
                        ];
                        match ctxmenu::show_items(h, p, &items) {
                            1 => tocar_de(0),
                            2 => renomear(),
                            3 => {
                                if let Some(mm) = a().memos.get(ht.arg as usize) {
                                    let _ = shell_open("explorer.exe", Some(&format!("/select,\"{}\"", mm.caminho.display())));
                                }
                            }
                            4 => exportar(),
                            5 => apagar(),
                            _ => {}
                        }
                    }
                    invalidate();
                    return LRESULT(0);
                }
                match ht.kind {
                    1 => {
                        if a().grav.is_none() {
                            if a().sel != ht.arg {
                                escolher(ht.arg);
                            }
                            if m == WM_LBUTTONDBLCLK {
                                tocar_de(0);
                            }
                        }
                    }
                    2 => {
                        if a().grav.is_some() {
                            terminar_gravacao();
                        } else {
                            comecar_gravacao();
                        }
                    }
                    4 => {
                        BUSCANDO.store(true, std::sync::atomic::Ordering::Relaxed);
                        let r = ht.r;
                        let q = a().busca.clone();
                        field_open(rf(r.left + 30.0, r.top + 3.0, r.right - 8.0, r.bottom - 3.0), &q, 13.0, false, |t, key| {
                            BUSCANDO.store(false, std::sync::atomic::Ordering::Relaxed);
                            a().busca = if key == VK_ESCAPE.0 as i32 { String::new() } else { t };
                            invalidate();
                        });
                        return LRESULT(0);
                    }
                    5 => {
                        BUSCANDO.store(false, std::sync::atomic::Ordering::Relaxed);
                        renomear();
                        return LRESULT(0);
                    }
                    10 => pular(-15.0),
                    11 => tocar_pausar(),
                    12 => pular(15.0),
                    13 => apagar(),
                    30 => {
                        a().arrastando = true;
                        SetCapture(h);
                        buscar_no(x, ht.r);
                    }
                    _ => {}
                }
                invalidate();
            }
            WM_MOUSEMOVE if a().arrastando => {
                if let Some(ht) = a().hits.iter().find(|x| x.kind == 30).copied() {
                    buscar_no(get_x_lparam(l) as f32 / s_, ht.r);
                }
            }
            WM_LBUTTONUP if a().arrastando => {
                a().arrastando = false;
                let _ = ReleaseCapture();
            }
            WM_KEYDOWN => {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                match VIRTUAL_KEY(w_.0 as u16) {
                    VK_SPACE => tocar_pausar(),
                    VK_LEFT => pular(-15.0),
                    VK_RIGHT => pular(15.0),
                    VK_DELETE | VK_BACK => apagar(),
                    VK_UP | VK_DOWN if a().grav.is_none() && !a().memos.is_empty() => {
                        let d = if VIRTUAL_KEY(w_.0 as u16) == VK_UP { -1 } else { 1 };
                        let n = (a().sel + d).clamp(0, a().memos.len() as i32 - 1);
                        escolher(n);
                    }
                    k if ctrl && k.0 as u8 == b'N' => {
                        if a().grav.is_some() {
                            terminar_gravacao();
                        } else {
                            comecar_gravacao();
                        }
                    }
                    _ => {}
                }
            }
            WM_CLOSE => {
                // fechar no meio de uma gravação guarda o que já foi gravado
                if a().grav.is_some() {
                    terminar_gravacao();
                }
                parar();
                return DefWindowProcW(h, m, w_, l);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}
static BUSCANDO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn buscar_no(x: f32, r: RectF) {
    let f = ((x - r.left) / (r.right - r.left)).clamp(0.0, 1.0);
    let byte = ((a().audio.len() as f32 * f) as usize) & !1;
    let tocava = tocando();
    parar();
    a().pos = byte;
    if tocava {
        tocar_de(byte);
    }
    invalidate();
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    *A.get() = Some(St { memos: Vec::new(), sel: -1, audio: Vec::new(), picos: Vec::new(), pos: 0, grav: None, toca: None, hits: Vec::new(), arrastando: false, scroll: 0.0, busca: String::new() });
    carregar_lista();
    if !a().memos.is_empty() {
        escolher(0);
    }
    set_bar_wanted(BARRA);
    let Some(h) = create_main("GravadorJanela", &tr_pick("Gravador", "Voice Memos"), proc_, 920, 600) else { std::process::exit(1) };
    unsafe {
        SetTimer(h, T_AUDIO, 30, None);
    }
    show(h, SW_SHOWNORMAL);
    std::process::exit(app2d::run());
}
