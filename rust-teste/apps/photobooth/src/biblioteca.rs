//! A biblioteca do Photo Booth: a pasta "Photo Booth Library" dentro de Imagens (a do Windows, que pode ter sido
//! movida para o OneDrive), as miniaturas da faixa (uma thread, a mais nova primeiro), o JPG das fotos (WIC) e o
//! quadro sintético do modo --foto (nenhuma câmera é aberta nas fotos de teste).
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

pub const WM_MINIATURA: u32 = WM_APP + 24;
pub const WM_SALVO: u32 = WM_APP + 25;

#[derive(Clone, Debug)]
pub struct Item {
    pub caminho: String,
    pub video: bool,
    pub tempo: u64,
}

pub fn ext(p: &str) -> String {
    std::path::Path::new(p).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default()
}
pub fn e_video(p: &str) -> bool {
    matches!(ext(p).as_str(), "mp4" | "mov" | "m4v")
}
fn e_foto(p: &str) -> bool {
    matches!(ext(p).as_str(), "jpg" | "jpeg" | "png" | "heic")
}

/// %USERPROFILE%\Pictures\Photo Booth Library (a pasta Imagens de verdade, pelo FOLDERID_Pictures)
pub fn pasta() -> std::path::PathBuf {
    if let Some(p) = arg_valor("--biblioteca") {
        return p.into();
    }
    let imagens = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Pictures, KNOWN_FOLDER_FLAG(0), None)
            .map(|p| {
                let s = from_pcwstr(PCWSTR(p.0));
                CoTaskMemFree(Some(p.0 as *const _));
                s
            })
            .unwrap_or_default()
    };
    let base = if imagens.is_empty() { std::env::var("USERPROFILE").map(|u| format!("{u}\\Pictures")).unwrap_or_default() } else { imagens };
    std::path::Path::new(&base).join("Photo Booth Library")
}

/// os itens da pasta, do mais antigo para o mais novo (a faixa termina no mais novo, à direita, como no Mac)
pub fn ler() -> Vec<Item> {
    use std::os::windows::fs::MetadataExt;
    let Ok(rd) = std::fs::read_dir(pasta()) else { return Vec::new() };
    let mut v: Vec<Item> = rd
        .flatten()
        .filter_map(|e| {
            let md = e.metadata().ok()?;
            if !md.is_file() {
                return None;
            }
            let c = e.path().to_string_lossy().into_owned();
            let video = e_video(&c);
            if !video && !e_foto(&c) {
                return None;
            }
            Some(Item { caminho: c, video, tempo: md.creation_time().max(md.last_write_time()) })
        })
        .collect();
    v.sort_by(|a, b| a.tempo.cmp(&b.tempo).then_with(|| a.caminho.cmp(&b.caminho)));
    v
}

/// "Photo Booth 2026-12-18 14.32.05.jpg" (com " 2", " 3"... se já existir)
pub fn novo_nome(ext: &str) -> String {
    let st = unsafe { comum::windows::Win32::System::SystemInformation::GetLocalTime() };
    let base = format!("Photo Booth {:04}-{:02}-{:02} {:02}.{:02}.{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
    let dir = pasta();
    let _ = std::fs::create_dir_all(&dir);
    let mut p = dir.join(format!("{base}.{ext}"));
    let mut k = 2;
    while p.exists() && k < 1000 {
        p = dir.join(format!("{base} {k}.{ext}"));
        k += 1;
    }
    p.to_string_lossy().into_owned()
}

/// grava BGRA (de cima para baixo) em JPG
pub fn salvar_jpg(caminho: &str, w: u32, h: u32, px: &[u8]) -> Result<()> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let wb = f.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppBGRA, w * 4, px)?;
        let st = f.CreateStream()?;
        let o = wz(caminho);
        st.InitializeFromFilename(pc(&o), GENERIC_WRITE.0)?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
        enc.Initialize(&st, WICBitmapEncoderNoCache)?;
        let mut fe: Option<IWICBitmapFrameEncode> = None;
        enc.CreateNewFrame(&mut fe, std::ptr::null_mut())?;
        let fe = fe.ok_or_else(|| Error::from(E_FAIL))?;
        fe.Initialize(None)?;
        fe.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        fe.SetPixelFormat(&mut fmt)?;
        let cv = f.CreateFormatConverter()?;
        cv.Initialize(&wb, &fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        fe.WriteSource(&cv, std::ptr::null())?;
        fe.Commit()?;
        enc.Commit()
    }
}

/// salva numa thread e avisa a janela (WM_SALVO: WPARAM 1 = deu certo, LPARAM = Box<String> com o caminho)
pub fn salvar_em_thread(h: HWND, caminho: String, w: u32, hh: u32, px: Vec<u8>) {
    let hw = h.0 as usize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let ok = salvar_jpg(&caminho, w, hh, &px).is_ok();
        if !ok {
            let _ = std::fs::remove_file(&caminho);
        }
        let p = Box::into_raw(Box::new(caminho));
        if PostMessageW(HWND(hw as *mut _), WM_SALVO, WPARAM(ok as usize), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
    });
}

/// as quatro fotos rápidas numa folha 2 x 2 do tamanho de um quadro (com o fio escuro entre elas, como no Mac)
pub fn quatro(fotos: &[(u32, u32, Vec<u8>)]) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = (fotos.first()?.0, fotos.first()?.1);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for a in out.iter_mut().skip(3).step_by(4) {
        *a = 255;
    }
    let (cw, ch) = (w / 2, h / 2);
    let fio = (w / 320).max(2);
    for (k, (fw, fh, px)) in fotos.iter().take(4).enumerate() {
        let (ox, oy) = ((k as u32 % 2) * cw, (k as u32 / 2) * ch);
        for y in 0..ch.saturating_sub(fio) {
            let sy = ((y as u64 * *fh as u64) / ch as u64).min(*fh as u64 - 1) as u32;
            for x in 0..cw.saturating_sub(fio) {
                let sx = ((x as u64 * *fw as u64) / cw as u64).min(*fw as u64 - 1) as u32;
                let s = ((sy * fw + sx) * 4) as usize;
                let d = (((oy + y + fio / 2) * w + ox + x + fio / 2) * 4) as usize;
                if d + 4 <= out.len() && s + 4 <= px.len() {
                    out[d..d + 4].copy_from_slice(&px[s..s + 4]);
                }
            }
        }
    }
    Some((w, h, out))
}

// ======================================================= miniaturas da faixa

pub struct Miniatura {
    pub caminho: String,
    pub img: Option<(u32, u32, Vec<u8>)>,
}

pub type Fila = Arc<(Mutex<VecDeque<String>>, Condvar)>;

pub fn iniciar_miniaturas(h: HWND, px: i32) -> Fila {
    let q: Fila = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
    let (q2, hw) = (q.clone(), h.0 as usize);
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        loop {
            let p = {
                let (m, cv) = &*q2;
                let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
                while g.is_empty() {
                    g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                }
                g.pop_back().unwrap_or_default()
            };
            if p.is_empty() {
                continue;
            }
            let img = shell_thumbnail(&p, px, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY).or_else(|| shell_thumbnail(&p, px, SIIGBF_RESIZETOFIT));
            let b = Box::into_raw(Box::new(Miniatura { caminho: p, img }));
            if PostMessageW(HWND(hw as *mut _), WM_MINIATURA, WPARAM(0), LPARAM(b as isize)).is_err() {
                drop(Box::from_raw(b));
            }
        }
    });
    q
}
pub fn pedir(q: &Fila, p: &str) {
    q.0.lock().unwrap_or_else(|e| e.into_inner()).push_back(p.to_string());
    q.1.notify_one();
}

// ======================================================= modo --foto: um quadro sintético

/// um "retrato" desenhado à mão (parede, luz da janela, a silhueta de uma pessoa), sem câmera nenhuma.
/// `variante` muda a cor e o enquadramento para as miniaturas da faixa da foto.
pub fn quadro_sintetico(w: u32, h: u32, variante: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    let paletas: [([f32; 3], [f32; 3], [f32; 3]); 5] = [
        ([0.86, 0.80, 0.72], [0.55, 0.47, 0.40], [0.20, 0.33, 0.55]),
        ([0.74, 0.82, 0.86], [0.38, 0.47, 0.55], [0.62, 0.22, 0.24]),
        ([0.88, 0.84, 0.70], [0.52, 0.48, 0.32], [0.18, 0.45, 0.36]),
        ([0.80, 0.76, 0.86], [0.42, 0.38, 0.52], [0.85, 0.55, 0.18]),
        ([0.90, 0.78, 0.76], [0.58, 0.42, 0.40], [0.22, 0.22, 0.26]),
    ];
    let (parede, sombra, roupa) = paletas[(variante % 5) as usize];
    let pele = [0.93, 0.76, 0.62];
    let cabelo = [0.22, 0.15, 0.11];
    let dx = [0.0f32, -0.08, 0.07, -0.03, 0.05][(variante % 5) as usize];
    let (wf, hf) = (w as f32, h as f32);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / wf, y as f32 / hf);
            // parede com a luz vindo da esquerda e um vinhetado leve
            let luz = (1.0 - u * 0.55).clamp(0.0, 1.0);
            let vin = 1.0 - ((u - 0.5).powi(2) + (v - 0.45).powi(2)) * 0.9;
            let mut c = [0f32; 3];
            for k in 0..3 {
                c[k] = sombra[k] + (parede[k] - sombra[k]) * luz;
                c[k] *= vin.clamp(0.55, 1.0);
            }
            // a moldura de uma janela ao fundo, à esquerda
            if (0.08..0.30).contains(&u) && (0.12..0.55).contains(&v) {
                let borda = (u - 0.08).min(0.30 - u).min(v - 0.12).min(0.55 - v);
                let k = if borda < 0.012 || (u - 0.19).abs() < 0.005 || (v - 0.335).abs() < 0.007 { 0.92 } else { 1.18 };
                for c in c.iter_mut() {
                    *c = (*c * k).min(1.0);
                }
            }
            // a pessoa: ombros (elipse larga) e cabeça (elipse), com o cabelo em cima
            let (cx, ar) = (0.5 + dx, wf / hf);
            let (px_, py_) = ((u - cx) * ar, v);
            let ombro = (px_ / 0.42).powi(2) + ((py_ - 1.08) / 0.40).powi(2);
            let pesc = (px_.abs() < 0.055) && (0.55..0.78).contains(&py_);
            let cab = (px_ / 0.15).powi(2) + ((py_ - 0.46) / 0.20).powi(2);
            let cab_cab = (px_ / 0.165).powi(2) + ((py_ - 0.40) / 0.19).powi(2);
            if ombro < 1.0 {
                let sh = 1.0 - (px_ + 0.2).max(0.0) * 0.6;
                for k in 0..3 {
                    c[k] = roupa[k] * sh.clamp(0.55, 1.0);
                }
            } else if cab_cab < 1.0 && (py_ < 0.36 || cab >= 1.0) {
                c = cabelo;
            } else if cab < 1.0 || pesc {
                let sh = 1.0 - (px_ + 0.06).max(0.0) * 1.6;
                for k in 0..3 {
                    c[k] = pele[k] * sh.clamp(0.6, 1.0);
                }
                // olhos e sorriso
                let olho = |ox: f32| ((px_ - ox) / 0.018).powi(2) + ((py_ - 0.45) / 0.012).powi(2) < 1.0;
                let boca = ((px_ / 0.055).powi(2) + ((py_ - 0.52) / 0.03).powi(2) < 1.0) && py_ > 0.525;
                if olho(-0.055) || olho(0.055) {
                    c = [0.12, 0.10, 0.10];
                } else if boca {
                    c = [0.62, 0.26, 0.26];
                }
            }
            let i = ((y * w + x) * 4) as usize;
            px[i] = (c[2].clamp(0.0, 1.0) * 255.0) as u8;
            px[i + 1] = (c[1].clamp(0.0, 1.0) * 255.0) as u8;
            px[i + 2] = (c[0].clamp(0.0, 1.0) * 255.0) as u8;
            px[i + 3] = 255;
        }
    }
    px
}
