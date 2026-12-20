//! Photo Booth: a câmera ao vivo em tamanho grande, a barra de baixo do Mac (os três modos à esquerda: uma foto, quatro
//! fotos rápidas e vídeo; o botão vermelho no meio; e, onde o Mac tem o botão Efeitos, nada: o WacOS não tem efeitos
//! nem filtros, pedido do usuário) e a faixa das fotos e vídeos tirados embaixo. Clicar numa miniatura mostra o item
//! grande, com Compartilhar e Apagar. Contagem 3-2-1, flash branco e som do obturador são opcionais (menu Câmera);
//! a imagem sai espelhada como no Mac (Visualizar > Espelhar).
//!
//! Salva em Imagens\Photo Booth Library (JPG; vídeo em MP4 com o som do microfone padrão). A câmera é o Media
//! Foundation (camera.rs); a pasta, as miniaturas e o JPG ficam em biblioteca.rs.
//!
//! Teste sem câmera (nada abre a câmera nem o microfone no modo foto):
//!   WacOSPhotoBooth --foto saida.png [--estilo sequoia|tahoe|golden|leopard|system1] [--tema claro|escuro]
//!                   [--foto-tamanho 900x700] [--foto-escala 2] [--foto-estado ao-vivo|quatro|video|contagem|gravando|
//!                   em-quatro|ver|ver-video|sem-camera|em-uso|negada|iniciando]
//! O quadro da câmera é sintético (biblioteca::quadro_sintetico) e a faixa mostra itens sintéticos.
#![windows_subsystem = "windows"]

mod biblioteca;
mod camera;

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::Instant;

use biblioteca::Item;
use camera::{Camera, Estado, Quadro};
use comum::app2d::{self, *};
use comum::liquido::{Relogio, Spring, Tuning};
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::Media::MediaFoundation::*;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

/// a barra de título unificada do Tahoe / Golden Gate (como a do QuickTime)
const GG_TOP: f32 = 32.0;
/// a barra de baixo (modos, obturador) e a faixa das miniaturas
const BARRA: f32 = 58.0;
const FAIXA: f32 = 92.0;
const MINI_H: f32 = 66.0;
const T_ANIM: usize = 7;
const T_SEQ: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Modo {
    Uma,
    Quatro,
    Video,
}
const MODOS: [Modo; 3] = [Modo::Uma, Modo::Quatro, Modo::Video];

#[derive(Clone, Copy, PartialEq)]
enum H {
    Modo(usize),
    Obturador,
    Compartilhar,
    Apagar,
    Item(usize),
    Tentar,
    Privacidade,
    Tocar,
}

#[derive(Default)]
struct Mini {
    bmp: Option<ID2D1Bitmap>,
    px: Option<(u32, u32, Vec<u8>)>,
    pedida: bool,
}

/// as molas do rust-glass (comum::liquido): o aperto do obturador, o "pulo" da contagem e a entrada do item grande
#[derive(Default)]
struct Molas {
    aperto: Spring,
    aperto_alvo: f32,
    conta: Spring,
    ver: Spring,
    rel: Relogio,
}

struct App {
    modo: Modo,
    estado: Estado,
    cam: Option<Camera>,
    cams: Vec<camera::Dispositivo>,
    cam_link: String,
    sintetico: Option<Quadro>,
    /// modo foto: a faixa tem itens desenhados (nada é lido da pasta de verdade)
    itens_sinteticos: bool,
    bmp: Option<ID2D1Bitmap>,
    bmp_wh: (u32, u32),
    bmp_n: u64,
    rt_id: usize,
    espelhar: bool,
    contagem: bool,
    flash: bool,
    som: bool,
    /// a contagem em andamento (3, 2, 1); 0 = nenhuma
    conta: i32,
    /// as quatro fotos rápidas: as já tiradas
    quatro: Vec<(u32, u32, Vec<u8>)>,
    quatro_bmps: Vec<ID2D1Bitmap>,
    em_quatro: bool,
    gravando: Option<Instant>,
    gravando_foto: Option<u32>,
    flash_t: Option<Instant>,
    itens: Vec<Item>,
    minis: HashMap<String, Mini>,
    fila: Option<biblioteca::Fila>,
    sel: i32,
    ver_bmp: Option<(String, ID2D1Bitmap)>,
    rolar: f32,
    total: f32,
    hits: Vec<(H, RectF)>,
    apertado: Option<H>,
    molas: Molas,
    animando: bool,
    tf: HashMap<&'static str, IDWriteTextFormat>,
    menu_ver: HMENU,
    menu_cam: HMENU,
    menu_editar: HMENU,
    /// a janela já terminou de abrir (o WM_SIZE da criação não abre a câmera antes da hora)
    iniciado: bool,
    /// o item grande que não deu para abrir (não tenta de novo a cada desenho)
    ver_falhou: String,
}
static A: Global<Option<App>> = Global::new(None);
fn a() -> &'static mut App {
    A.get().as_mut().unwrap()
}
fn tf(n: &str) -> &'static IDWriteTextFormat {
    &a().tf[n]
}

// ======================================================= ajustes (ajustes.txt: photobooth_*)
fn ajuste(k: &str, padrao: bool) -> bool {
    ajustes::ler_padrao().get(k).map(|v| v != "0").unwrap_or(padrao)
}
fn gravar_ajuste(k: &str, v: &str) {
    if !modo_foto() {
        set_app_setting(k, v); // nunca no modo foto: o teste não mexe nos ajustes de verdade
    }
}
fn liquido() -> bool {
    comum::liquido::ligado() && !comum::liquido::reduzir_movimento() && !modo_foto()
}

// ======================================================= câmera
fn abrir_camera() {
    a().cam = None;
    a().bmp_n = 0;
    if modo_foto() {
        return;
    }
    a().cams = camera::listar();
    if a().cams.is_empty() {
        a().estado = Estado::SemCamera;
    } else {
        a().estado = Estado::Iniciando;
        if !a().cams.iter().any(|c| c.link == a().cam_link) {
            a().cam_link = a().cams[0].link.clone();
        }
        a().cam = Some(Camera::abrir(&a().cam_link.clone(), wnd()));
    }
    menu_cameras();
    invalidate();
}
fn fechar_camera() {
    a().cam = None;
}

/// o quadro de agora (do modo foto, o sintético)
fn quadro_atual() -> Option<Quadro> {
    if let Some(q) = &a().sintetico {
        return Some(q.clone());
    }
    let c = a().cam.as_ref()?;
    let q = c.quadro.lock().unwrap_or_else(|e| e.into_inner()).clone();
    (q.w > 0).then_some(q)
}
/// o quadro como foi visto na tela (espelhado, se o Espelhar está ligado)
fn capturar() -> Option<(u32, u32, Vec<u8>)> {
    let q = quadro_atual()?;
    let mut out = vec![0u8; q.px.len()];
    camera::copiar(&q.px, q.w, &mut out, q.w, q.h, a().espelhar);
    Some((q.w, q.h, out))
}

// ======================================================= tirar foto / quatro / vídeo
fn som_obturador() {
    if !a().som || modo_foto() {
        return;
    }
    // o mesmo som de obturador da Captura de Tela (sons\mac do pacote); sem o arquivo, fica em silêncio
    let p = wz(&install_dir().join("sons").join("mac").join("Screen_Capture.wav").to_string_lossy());
    unsafe {
        let _ = PlaySoundW(pc(&p), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
    }
}
fn disparar_flash() {
    som_obturador();
    if a().flash {
        a().flash_t = Some(Instant::now());
        animar();
    }
}
fn pronto() -> bool {
    a().estado == Estado::Pronta || a().sintetico.is_some()
}
fn ocupado() -> bool {
    a().conta > 0 || a().em_quatro || a().gravando.is_some()
}

/// o botão vermelho: conforme o modo, tira a foto, as quatro, ou começa/para o vídeo
fn obturador() {
    if a().sel >= 0 {
        voltar_ao_vivo();
        return;
    }
    if a().gravando.is_some() {
        parar_video();
        return;
    }
    if ocupado() || !pronto() {
        return;
    }
    if a().contagem {
        a().conta = 3;
        pulo_contagem();
        unsafe {
            SetTimer(wnd(), T_SEQ, 1000, None);
        }
        invalidate();
    } else {
        depois_da_contagem();
    }
}
fn cancelar() {
    unsafe {
        let _ = KillTimer(wnd(), T_SEQ);
    }
    a().conta = 0;
    a().em_quatro = false;
    a().quatro.clear();
    a().quatro_bmps.clear();
    invalidate();
}
fn depois_da_contagem() {
    a().conta = 0;
    match a().modo {
        Modo::Uma => tirar_uma(),
        Modo::Quatro => {
            a().em_quatro = true;
            a().quatro.clear();
            a().quatro_bmps.clear();
            passo_quatro();
        }
        Modo::Video => comecar_video(),
    }
    invalidate();
}
fn tirar_uma() {
    let Some((w, h, px)) = capturar() else { return };
    disparar_flash();
    biblioteca::salvar_em_thread(wnd(), biblioteca::novo_nome("jpg"), w, h, px);
}
/// uma das quatro fotos rápidas; depois da quarta, junta as quatro numa folha e salva
fn passo_quatro() {
    if let Some(f) = capturar() {
        disparar_flash();
        a().quatro.push(f);
    }
    if a().quatro.len() >= 4 {
        unsafe {
            let _ = KillTimer(wnd(), T_SEQ);
        }
        a().em_quatro = false;
        if let Some((w, h, px)) = biblioteca::quatro(&a().quatro) {
            biblioteca::salvar_em_thread(wnd(), biblioteca::novo_nome("jpg"), w, h, px);
        }
        a().quatro.clear();
        a().quatro_bmps.clear();
    } else {
        unsafe {
            SetTimer(wnd(), T_SEQ, 800, None);
        }
    }
    invalidate();
}
fn comecar_video() {
    let Some(c) = &a().cam else { return };
    c.gravar(&biblioteca::novo_nome("mp4"), a().espelhar);
    a().gravando = Some(Instant::now());
    atualizar_menu();
}
fn parar_video() {
    if let Some(c) = &a().cam {
        c.parar_gravacao();
    }
    a().gravando = None;
    atualizar_menu();
    invalidate();
}

// ======================================================= biblioteca e seleção
fn recarregar(ir_ao_fim: bool) {
    if a().itens_sinteticos {
        return; // modo foto: a faixa sintética fica
    }
    let sel_cam = usize::try_from(a().sel).ok().and_then(|i| a().itens.get(i)).map(|i| i.caminho.clone());
    a().itens = biblioteca::ler();
    let vivos: std::collections::HashSet<String> = a().itens.iter().map(|i| i.caminho.clone()).collect();
    a().minis.retain(|k, _| vivos.contains(k));
    a().sel = sel_cam.and_then(|c| a().itens.iter().position(|i| i.caminho == c)).map(|i| i as i32).unwrap_or(-1);
    if a().sel < 0 {
        a().ver_bmp = None;
    }
    if ir_ao_fim {
        a().rolar = 1e9; // o desenho limita ao fim
    }
    invalidate();
}
fn sel_item() -> Option<Item> {
    usize::try_from(a().sel).ok().and_then(|i| a().itens.get(i)).cloned()
}
fn selecionar(i: i32) {
    if ocupado() || i < 0 || i as usize >= a().itens.len() {
        return;
    }
    if a().sel != i {
        a().sel = i;
        a().ver_bmp = None;
        a().molas.ver = Spring::new(if liquido() { 0.0 } else { 1.0 });
        animar();
    }
    atualizar_menu();
    invalidate();
}
fn voltar_ao_vivo() {
    a().sel = -1;
    a().ver_bmp = None;
    atualizar_menu();
    invalidate();
}
fn apagar() {
    let Some(it) = sel_item() else { return };
    if a().itens_sinteticos {
        return;
    }
    // para o Lixo (dá para desfazer), sem confirmação, como o Photo Booth do Mac
    let dbl: Vec<u16> = it.caminho.encode_utf16().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW { hwnd: wnd(), wFunc: FO_DELETE, pFrom: PCWSTR(dbl.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16, ..Default::default() };
    unsafe {
        let _ = SHFileOperationW(&mut op);
    }
    a().sel = -1;
    a().ver_bmp = None;
    recarregar(false);
    atualizar_menu();
}
fn verbo(v: &str, p: &str) {
    let (vw, pw) = (wz(v), wz(p));
    let mut se = SHELLEXECUTEINFOW { cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_INVOKEIDLIST, hwnd: wnd(), lpVerb: pc(&vw), lpFile: pc(&pw), nShow: SW_SHOWNORMAL.0, ..Default::default() };
    unsafe {
        let _ = ShellExecuteExW(&mut se);
    }
}
fn compartilhar() {
    if let Some(it) = sel_item() {
        verbo("windows.modernshare", &it.caminho);
    }
}
fn abrir_item() {
    let Some(it) = sel_item() else { return };
    let app = exe_dir().join(if it.video { nomes::EXE_QUICKTIME } else { nomes::EXE_PREVIEW });
    if app.exists() {
        shell_open(&app.to_string_lossy(), Some(&format!("\"{}\"", it.caminho)));
    } else {
        shell_open(&it.caminho, None);
    }
}
fn mostrar_no_finder(p: &str) {
    // direto no Finder (SHOpenFolderAndSelectItems dependia da thread da mesa do Explorador)
    comum::mostrar_no_finder(p);
}
fn abrir_pasta() {
    let d = biblioteca::pasta();
    let _ = std::fs::create_dir_all(&d);
    let p = d.to_string_lossy().into_owned();
    let finder = exe_dir().join(nomes::EXE_FINDER);
    if finder.exists() {
        shell_open(&finder.to_string_lossy(), Some(&format!("\"{p}\"")));
    } else {
        shell_open(&p, None);
    }
}

// ======================================================= animações
fn animar() {
    a().animando = true;
    unsafe {
        if !wnd().0.is_null() && !modo_foto() {
            SetTimer(wnd(), T_ANIM, 15, None);
        }
    }
}
fn pulo_contagem() {
    a().molas.conta = Spring::new(if liquido() { 0.35 } else { 1.0 });
    animar();
}
fn passo_molas() -> bool {
    let m = &mut a().molas;
    if !liquido() {
        m.aperto.set(1.0);
        m.conta.set(1.0);
        m.ver.set(1.0);
        return false;
    }
    let dt = m.rel.dt();
    let alvo = if m.aperto_alvo == 0.0 { 1.0 } else { m.aperto_alvo };
    let mut mexe = m.aperto.step(alvo, comum::liquido::tuning(Tuning::PRESS), dt);
    mexe |= m.conta.step(1.0, comum::liquido::tuning(Tuning::BOUNCY), dt);
    mexe |= m.ver.step(1.0, comum::liquido::tuning(Tuning::SMOOTH), dt);
    if !mexe {
        m.rel.parar();
    }
    mexe
}

// ======================================================= desenho
fn cores() -> (Cor, Cor, Cor, Cor) {
    // (barra, faixa, texto, cinza)
    let d = dark();
    if comum::semaforo::leopard() {
        return (rgb(200, 200, 200, 1.0), rgb(150, 150, 152, 1.0), rgb(0, 0, 0, 1.0), rgb(80, 80, 80, 1.0));
    }
    if comum::semaforo::system1() {
        return (rgb(255, 255, 255, 1.0), rgb(255, 255, 255, 1.0), rgb(0, 0, 0, 1.0), rgb(0, 0, 0, 1.0));
    }
    if d {
        (tinted(rgb(44, 44, 46, 1.0)), rgb(28, 28, 30, 1.0), rgb(245, 245, 247, 1.0), rgb(152, 152, 157, 1.0))
    } else {
        (tinted(rgb(236, 236, 238, 1.0)), rgb(214, 214, 218, 1.0), rgb(29, 29, 31, 1.0), rgb(110, 110, 115, 1.0))
    }
}
fn simb(nome: &str, r: RectF, c: Cor) -> bool {
    unsafe {
        br().SetColor(&c);
        let b: ID2D1Brush = br().cast().unwrap();
        comum::simbolo::draw(app2d::rt(), nome, r, &b)
    }
}
fn hit(h: H, r: RectF) {
    a().hits.push((h, r));
}
fn centro(r: RectF) -> Ponto {
    pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}

/// o bitmap desenhado em `r`: `preencher` corta para encher (a câmera), senão cabe inteiro (o item tirado)
unsafe fn desenha_bitmap(b: &ID2D1Bitmap, r: RectF, espelhar: bool, preencher: bool, alfa: f32, escala: f32) {
    let bs = b.GetSize();
    if bs.width <= 0.0 || bs.height <= 0.0 {
        return;
    }
    let (rw, rh) = (r.right - r.left, r.bottom - r.top);
    let k = if preencher { (rw / bs.width).max(rh / bs.height) } else { (rw / bs.width).min(rh / bs.height) };
    let c = centro(r);
    let (dw, dh) = (bs.width * k, bs.height * k);
    let dest = rf(c.x - dw / 2.0, c.y - dh / 2.0, c.x + dw / 2.0, c.y + dh / 2.0);
    push_clip(r);
    let mut m = mat::scale(escala, escala, c.x, c.y);
    if espelhar {
        m = mat::mul(&mat::scale(-1.0, 1.0, c.x, c.y), &m);
    }
    app2d::rt().SetTransform(&m);
    app2d::rt().DrawBitmap(b, Some(&dest), alfa, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
    app2d::rt().SetTransform(&mat::ident());
    pop_clip();
}

/// o quadro novo da câmera vira o bitmap da prévia
fn atualizar_bitmap() {
    let rt = app2d::rt();
    let id = windows_core::Interface::as_raw(rt) as usize;
    if id != a().rt_id {
        // alvo novo (D2DERR_RECREATE_TARGET ou o modo foto): os bitmaps do alvo velho não servem
        a().rt_id = id;
        a().bmp = None;
        a().bmp_n = 0;
        a().ver_bmp = None;
        a().quatro_bmps.clear();
        for m in a().minis.values_mut() {
            m.bmp = None;
            m.pedida = false;
        }
    }
    let Some(q) = quadro_atual() else { return };
    if q.n == a().bmp_n && a().bmp.is_some() {
        return;
    }
    unsafe {
        let mesmo = a().bmp.is_some() && a().bmp_wh == (q.w, q.h) && !comum::semaforo::system1();
        if mesmo {
            if let Some(b) = &a().bmp {
                let _ = b.CopyFromMemory(None, q.px.as_ptr() as *const c_void, q.w * 4);
            }
        } else {
            a().bmp = bitmap_bgra(rt, q.w, q.h, &q.px);
            a().bmp_wh = (q.w, q.h);
        }
    }
    a().bmp_n = q.n;
}

fn paint_estado(r: RectF) {
    let (sim, titulo, msg) = match a().estado {
        Estado::SemCamera => ("video", tr("Nenhuma Câmera Conectada"), tr("Conecte uma câmera para usar o Photo Booth.")),
        Estado::EmUso => ("video", tr("A Câmera Está em Uso"), tr("Outro app está usando a câmera. Feche-o e tente novamente.")),
        Estado::Negada => ("lock.fill", tr("Sem Acesso à Câmera"), tr("Permita que apps da área de trabalho usem a câmera nas Configurações de Privacidade do Windows.")),
        Estado::Erro => ("video", tr("Não Foi Possível Abrir a Câmera"), tr("Tente novamente ou escolha outra câmera no menu Câmera.")),
        _ => ("", String::new(), String::new()),
    };
    fill(r, rgb(18, 18, 20, 1.0), 0.0);
    let c = centro(r);
    if a().estado == Estado::Iniciando {
        text(&tr("Iniciando a câmera…"), tf("msg"), rf(r.left, c.y - 12.0, r.right, c.y + 12.0), rgb(152, 152, 157, 1.0));
        return;
    }
    let cinza = rgb(152, 152, 157, 1.0);
    let ic = rf(c.x - 30.0, c.y - 96.0, c.x + 30.0, c.y - 50.0);
    simb(sim, ic, cinza);
    if sim == "video" {
        line(pt(ic.left + 6.0, ic.bottom + 2.0), pt(ic.right - 4.0, ic.top - 4.0), rgb(18, 18, 20, 1.0), 6.0);
        line(pt(ic.left + 6.0, ic.bottom + 2.0), pt(ic.right - 4.0, ic.top - 4.0), cinza, 2.4);
    }
    text(&titulo, tf("grande"), rf(r.left + 20.0, c.y - 40.0, r.right - 20.0, c.y - 14.0), rgb(245, 245, 247, 1.0));
    text_opt(&msg, tf("msgq"), rf(c.x - 220.0, c.y - 10.0, c.x + 220.0, c.y + 30.0), cinza, D2D1_DRAW_TEXT_OPTIONS_NONE);
    let vidro = comum::tema::vidro();
    let mut x = c.x;
    let negada = a().estado == Estado::Negada;
    let (w1, w2) = (150.0, 230.0);
    if negada {
        x -= (w1 + w2 + 10.0) / 2.0 - w1 / 2.0;
    }
    let b1 = rf(x - w1 / 2.0, c.y + 44.0, x + w1 / 2.0, c.y + 72.0);
    comum::kit::Botao::novo(b1, &tr("Tentar Novamente"), comum::kit::Papel::Plano).tema(true, vidro).desenhar();
    hit(H::Tentar, b1);
    if negada {
        let b2 = rf(b1.right + 10.0, b1.top, b1.right + 10.0 + w2, b1.bottom);
        comum::kit::Botao::novo(b2, &tr("Abrir Ajustes de Privacidade"), comum::kit::Papel::Principal).tema(true, vidro).desenhar();
        hit(H::Privacidade, b2);
    }
}

fn paint_prev(r: RectF) {
    fill(r, rgb(0, 0, 0, 1.0), 0.0);
    // um item da faixa selecionado: ele grande (entra na mola), com o botão de tocar se for vídeo
    if let Some(it) = sel_item() {
        if a().ver_bmp.as_ref().map(|v| v.0 != it.caminho).unwrap_or(true) && a().ver_falhou != it.caminho {
            let b = if a().itens_sinteticos {
                let v = (a().sel as u32) + 1;
                let px = biblioteca::quadro_sintetico(960, 540, v);
                unsafe { bitmap_bgra(app2d::rt(), 960, 540, &px) }
            } else if it.video {
                shell_thumbnail(&it.caminho, 1280, SIIGBF_RESIZETOFIT).and_then(|(w, h, px)| unsafe { bitmap_bgra(app2d::rt(), w, h, &px) })
            } else {
                load_bitmap(std::path::Path::new(&it.caminho))
            };
            if b.is_none() {
                a().ver_falhou = it.caminho.clone();
            }
            a().ver_bmp = b.map(|b| (it.caminho.clone(), b));
        }
        let v = a().molas.ver.value.clamp(0.0, 1.2);
        if let Some((_, b)) = &a().ver_bmp {
            unsafe { desenha_bitmap(b, inflate(r, -10.0), false, false, v.min(1.0), 0.94 + 0.06 * v) };
        }
        if it.video {
            let c = centro(r);
            circle(c, 34.0, rgb(0, 0, 0, 0.45), true, 0.0);
            simb("play.fill", rf(c.x - 13.0, c.y - 16.0, c.x + 17.0, c.y + 16.0), rgb(255, 255, 255, 0.95));
            hit(H::Tocar, rf(c.x - 34.0, c.y - 34.0, c.x + 34.0, c.y + 34.0));
        }
        return;
    }
    if !pronto() {
        paint_estado(r);
        return;
    }
    atualizar_bitmap();
    let esp = a().espelhar;
    // as quatro fotos rápidas: a prévia em 2 x 2, as já tiradas paradas e a câmera no quadrante da vez
    if a().em_quatro {
        while a().quatro_bmps.len() < a().quatro.len() {
            let (w, h, px) = &a().quatro[a().quatro_bmps.len()];
            match unsafe { bitmap_bgra(app2d::rt(), *w, *h, px) } {
                Some(b) => a().quatro_bmps.push(b),
                None => break,
            }
        }
        let (cw, ch) = ((r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0);
        for k in 0..4 {
            let q = rf(r.left + (k % 2) as f32 * cw + 1.0, r.top + (k / 2) as f32 * ch + 1.0, r.left + (k % 2 + 1) as f32 * cw - 1.0, r.top + (k / 2 + 1) as f32 * ch - 1.0);
            if let Some(b) = a().quatro_bmps.get(k).cloned() {
                unsafe { desenha_bitmap(&b, q, false, true, 1.0, 1.0) };
            } else if k == a().quatro.len() {
                if let Some(b) = a().bmp.clone() {
                    unsafe { desenha_bitmap(&b, q, esp, true, 1.0, 1.0) };
                }
            } else {
                fill(q, rgb(24, 24, 26, 1.0), 0.0);
            }
        }
        return;
    }
    if let Some(b) = a().bmp.clone() {
        unsafe { desenha_bitmap(&b, r, esp, true, 1.0, 1.0) };
    }
}

/// o grupo dos três modos (à esquerda da barra)
fn paint_modos(barra: RectF, txt: Cor, gray: Cor) {
    let d = dark();
    let cy = (barra.top + barra.bottom) / 2.0;
    let (cw, alt) = (36.0, 28.0);
    let g = rf(barra.left + 16.0, cy - alt / 2.0, barra.left + 16.0 + cw * 3.0 + 4.0, cy + alt / 2.0);
    let ativo = !ocupado() && a().sel < 0;
    let leo = comum::semaforo::leopard();
    if comum::tema::vidro() {
        glass_button_radius(g, d, false, alt / 2.0);
    } else if leo {
        if let Some(lb) = unsafe { linear(app2d::rt(), &[(0.0, rgb(252, 252, 252, 1.0)), (0.5, rgb(236, 236, 236, 1.0)), (0.51, rgb(222, 222, 222, 1.0)), (1.0, rgb(240, 240, 240, 1.0))], pt(0.0, g.top), pt(0.0, g.bottom)) } {
            unsafe { app2d::rt().FillRoundedRectangle(&rr(g, 5.0, 5.0), &lb) };
        }
        stroke_rect(g, rgb(110, 110, 110, 1.0), 5.0, 1.0);
    } else {
        fill(g, if d { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.07) }, 7.0);
    }
    let nomes = ["rectangle", "square.grid.2x2", "video"];
    for (i, m) in MODOS.iter().enumerate() {
        let c = rf(g.left + 2.0 + i as f32 * cw, g.top + 2.0, g.left + 2.0 + (i + 1) as f32 * cw, g.bottom - 2.0);
        if *m == a().modo {
            let cor = if leo {
                rgb(120, 120, 124, 0.55)
            } else if comum::tema::vidro() {
                if d { col(1.0, 1.0, 1.0, 0.18) } else { col(0.0, 0.0, 0.0, 0.10) }
            } else if d {
                rgb(99, 99, 102, 1.0)
            } else {
                rgb(255, 255, 255, 1.0)
            };
            comum::kit::destaque_animado(0xB007, c, cor, if comum::tema::vidro() { (c.bottom - c.top) / 2.0 } else { 5.0 });
        }
        if leo && i > 0 {
            fill(rf(c.left - 0.5, g.top + 1.0, c.left + 0.5, g.bottom - 1.0), rgb(130, 130, 130, 1.0), 0.0);
        }
        let ic = c.bottom - c.top - 10.0;
        let ccx = centro(c);
        simb(nomes[i], rf(ccx.x - ic / 2.0 - 1.0, ccx.y - ic / 2.0, ccx.x + ic / 2.0 + 1.0, ccx.y + ic / 2.0), if ativo { txt } else { gray });
        if ativo {
            hit(H::Modo(i), c);
        }
    }
}

/// o botão vermelho redondo (obturador / gravar)
fn paint_obturador(c: Ponto) {
    let k = a().molas.aperto.value.clamp(0.7, 1.2);
    let r = 21.0 * k;
    let vidro = comum::tema::vidro();
    let leo = comum::semaforo::leopard();
    let d = dark();
    let ativo = (pronto() && !a().em_quatro && a().conta == 0) || a().sel >= 0 || a().gravando.is_some();
    unsafe {
        if vidro {
            comum::kit::vidro_botao(app2d::rt(), br(), rf(c.x - r - 5.0, c.y - r - 5.0, c.x + r + 5.0, c.y + r + 5.0), d, false, r + 5.0);
        } else if !leo {
            circle(pt(c.x, c.y + 0.8), r + 1.5, col(0.0, 0.0, 0.0, if d { 0.35 } else { 0.12 }), true, 0.0);
        }
    }
    // System 1: o botão em preto (o vermelho virava pontilhado no 1 bit)
    let base = if comum::semaforo::system1() { rgb(0, 0, 0, 1.0) } else { rgb(255, 59, 48, 1.0) };
    let vermelho = if ativo { base } else { Cor { a: 0.45, ..base } };
    if leo {
        // gel do Aqua: degradê vermelho, o brilho branco em cima
        if let Some(lb) = unsafe { linear(app2d::rt(), &[(0.0, rgb(255, 120, 110, 1.0)), (0.5, rgb(225, 30, 25, 1.0)), (1.0, rgb(255, 95, 80, 1.0))], pt(0.0, c.y - r), pt(0.0, c.y + r)) } {
            unsafe { app2d::rt().FillEllipse(&ell(c, r, r), &lb) };
        }
        circle(c, r, rgb(120, 10, 10, 1.0), false, 1.0);
        unsafe {
            br().SetColor(&col(1.0, 1.0, 1.0, 0.55));
            app2d::rt().FillEllipse(&ell(pt(c.x, c.y - r * 0.5), r * 0.62, r * 0.36), br());
        }
    } else {
        circle(c, r, vermelho, true, 0.0);
        circle(c, r - 0.5, col(0.0, 0.0, 0.0, 0.12), false, 1.0);
    }
    let branco = rgb(255, 255, 255, 1.0);
    if a().gravando.is_some() {
        let q = 7.0 * k;
        fill(rf(c.x - q, c.y - q, c.x + q, c.y + q), branco, 3.0);
    } else {
        let nome = if a().modo == Modo::Video && a().sel < 0 { "video.fill" } else { "camera.fill" };
        let s = 12.0 * k;
        let caixa = rf(c.x - s - 1.0, c.y - s, c.x + s + 1.0, c.y + s);
        if !simb(nome, caixa, branco) {
            simb("video", caixa, branco); // sem a SF Pro não há o video.fill: fica o contorno
        }
    }
    hit(H::Obturador, rf(c.x - 26.0, c.y - 26.0, c.x + 26.0, c.y + 26.0));
}

/// a contagem 3-2-1 na barra, no lugar do obturador (como no Mac): a bolinha vermelha anda e "pula" a cada número
fn paint_contagem(c: Ponto, txt: Cor, gray: Cor) {
    let passo = 40.0;
    let x0 = c.x - passo * 1.5;
    let atual = (3 - a().conta).clamp(0, 3) as usize;
    for i in 0..4usize {
        let p = pt(x0 + i as f32 * passo, c.y);
        let cel = rf(p.x - 14.0, p.y - 14.0, p.x + 14.0, p.y + 14.0);
        let on = i == atual;
        if on {
            let k = a().molas.conta.value.clamp(0.2, 1.4);
            circle(p, 15.0 * k, rgb(255, 59, 48, 1.0), true, 0.0);
        }
        let cor = if on { rgb(255, 255, 255, 1.0) } else if i < atual { gray } else { txt };
        if i < 3 {
            text(&(3 - i).to_string(), tf("conta"), cel, cor);
        } else {
            simb("camera.fill", rf(p.x - 11.0, p.y - 9.0, p.x + 11.0, p.y + 9.0), cor);
        }
    }
}

fn paint_barra(r: RectF, txt: Cor, gray: Cor) {
    let (fundo, _, _, _) = cores();
    if comum::semaforo::leopard() {
        unsafe { comum::leopard::metal(app2d::rt(), r, true, false, false, 0.0) };
    } else {
        fill(r, fundo, 0.0);
    }
    let linha = if dark() { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.12) };
    fill(rf(r.left, r.top, r.right, r.top + 0.5), if comum::semaforo::system1() { rgb(0, 0, 0, 1.0) } else { linha }, 0.0);
    paint_modos(r, txt, gray);
    let c = centro(r);
    if a().conta > 0 {
        paint_contagem(c, txt, gray);
    } else {
        paint_obturador(c);
    }
    // à direita, onde o Mac tem o botão Efeitos: nada. Só aparecem Compartilhar/Apagar com um item aberto, e o tempo
    // do vídeo durante a gravação.
    if let Some(t0) = a().gravando {
        let s = a().gravando_foto.unwrap_or_else(|| t0.elapsed().as_secs() as u32);
        let t = format!("{}:{:02}", s / 60, s % 60);
        circle(pt(c.x + 44.0, c.y), 4.0, rgb(255, 59, 48, 1.0), true, 0.0);
        text(&t, tf("tempo"), rf(c.x + 54.0, c.y - 10.0, c.x + 140.0, c.y + 10.0), txt);
    }
    if a().sel >= 0 {
        let d = dark();
        let cy = c.y;
        let b2 = rf(r.right - 16.0 - 36.0, cy - 15.0, r.right - 16.0, cy + 15.0);
        let b1 = rf(b2.left - 10.0 - 36.0, b2.top, b2.left - 10.0, b2.bottom);
        for (b, nome, h) in [(b1, "square.and.arrow.up", H::Compartilhar), (b2, "trash", H::Apagar)] {
            if comum::tema::vidro() {
                glass_button(b, d, false);
            } else {
                comum::kit::Botao::novo(b, "", comum::kit::Papel::Plano).desenhar();
            }
            let cc = centro(b);
            simb(nome, rf(cc.x - 8.0, cc.y - 9.0, cc.x + 8.0, cc.y + 8.0), txt);
            hit(h, b);
        }
    }
}

/// a faixa das fotos e vídeos tirados (do mais antigo ao mais novo, rolando de lado)
fn paint_faixa(r: RectF) {
    let (_, fundo, _, gray) = cores();
    fill(r, fundo, 0.0);
    fill(rf(r.left, r.top, r.right, r.top + 0.5), if dark() { col(0.0, 0.0, 0.0, 0.5) } else { col(0.0, 0.0, 0.0, 0.10) }, 0.0);
    let cy = (r.top + r.bottom) / 2.0;
    let gap = 8.0;
    // as larguras (pela proporção da miniatura; 16:9 até ela chegar)
    let larg: Vec<f32> = a()
        .itens
        .iter()
        .map(|it| {
            let ar = a().minis.get(&it.caminho).and_then(|m| m.bmp.as_ref().map(|b| unsafe { b.GetSize() }).map(|s| s.width / s.height.max(1.0)).or_else(|| m.px.as_ref().map(|p| p.0 as f32 / p.1.max(1) as f32))).unwrap_or(16.0 / 9.0);
            (MINI_H * ar).clamp(40.0, 140.0)
        })
        .collect();
    a().total = larg.iter().sum::<f32>() + gap * larg.len().saturating_sub(1) as f32 + 32.0;
    let max = (a().total - (r.right - r.left)).max(0.0);
    if !comum::liquido::rolando(&a().rolar) {
        a().rolar = a().rolar.clamp(0.0, max);
    }
    if a().itens.is_empty() {
        return;
    }
    push_clip(r);
    let mut x = r.left + 16.0 - a().rolar;
    // pouca coisa: a faixa fica centralizada
    if a().total < r.right - r.left {
        x = r.left + ((r.right - r.left) - a().total) / 2.0 + 16.0;
    }
    let azul = comum::kit::destaque();
    for i in 0..a().itens.len() {
        let w_ = larg[i];
        let c = rf(x, cy - MINI_H / 2.0, x + w_, cy + MINI_H / 2.0);
        x += w_ + gap;
        if c.right < r.left - 10.0 || c.left > r.right + 10.0 {
            continue;
        }
        let it = a().itens[i].clone();
        let sint = a().itens_sinteticos;
        let m = a().minis.entry(it.caminho.clone()).or_default();
        if m.bmp.is_none() {
            if let Some((tw, th, px)) = m.px.take() {
                m.bmp = unsafe { bitmap_bgra(app2d::rt(), tw, th, &px) };
            } else if sint {
                let px = biblioteca::quadro_sintetico(192, 108, i as u32 + 1);
                m.bmp = unsafe { bitmap_bgra(app2d::rt(), 192, 108, &px) };
            } else if !m.pedida {
                m.pedida = true;
                if let Some(q) = &a().fila {
                    biblioteca::pedir(q, &it.caminho);
                }
            }
        }
        let b = a().minis.get(&it.caminho).and_then(|m| m.bmp.clone());
        fill(c, if dark() { rgb(50, 50, 52, 1.0) } else { rgb(190, 190, 194, 1.0) }, 3.0);
        if let Some(b) = &b {
            unsafe { desenha_bitmap(b, c, false, true, 1.0, 1.0) };
        }
        if it.video {
            let bd = rf(c.left + 4.0, c.bottom - 17.0, c.left + 22.0, c.bottom - 4.0);
            fill(inflate(bd, 1.5), col(0.0, 0.0, 0.0, 0.45), 4.0);
            if !simb("video.fill", bd, rgb(255, 255, 255, 1.0)) {
                simb("video", bd, rgb(255, 255, 255, 1.0));
            }
        }
        if i as i32 == a().sel {
            stroke_rect(inflate(c, 2.0), azul, 5.0, 3.0);
        } else {
            stroke_rect(c, if dark() { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.12) }, 3.0, 0.6);
        }
        hit(H::Item(i), c);
    }
    pop_clip();
    let _ = gray;
}

fn paint() {
    if !begin_paint() {
        return;
    }
    a().hits.clear();
    let mexe = passo_molas();
    let sz = size();
    let (fundo, _, txt, gray) = cores();
    clear(fundo);
    let top = bar();
    let prev = rf(0.0, top, sz.width, (sz.height - BARRA - FAIXA).max(top + 40.0));
    paint_prev(prev);
    let rb = rf(0.0, prev.bottom, sz.width, prev.bottom + BARRA);
    paint_barra(rb, txt, gray);
    paint_faixa(rf(0.0, rb.bottom, sz.width, sz.height));
    if top > 0.0 {
        // a barra de título unificada (Tahoe / Golden Gate): o nome centralizado, como no Photo Booth do macOS 26
        fill(rf(0.0, 0.0, sz.width, top), fundo, 0.0);
        fill(rf(0.0, top - 0.5, sz.width, top), if dark() { col(0.0, 0.0, 0.0, 0.5) } else { col(0.0, 0.0, 0.0, 0.10) }, 0.0);
        text("Photo Booth", tf("titulo"), rf(90.0, 0.0, sz.width - 90.0, top), txt);
    }
    // o flash: a janela inteira branca, apagando em 0,45 s
    let mut flash = false;
    if let Some(t) = a().flash_t {
        let f = t.elapsed().as_secs_f32() / 0.45;
        if f < 1.0 {
            fill(rf(0.0, 0.0, sz.width, sz.height), col(1.0, 1.0, 1.0, (1.0 - f).powf(1.6)), 0.0);
            flash = true;
        } else {
            a().flash_t = None;
        }
    }
    end_paint();
    if !(mexe || flash) && a().animando {
        a().animando = false;
        unsafe {
            let _ = KillTimer(wnd(), T_ANIM);
        }
    }
}

// ======================================================= menus da barra do Shell (MacJanelaMenu)
mod cmd {
    pub const FECHAR: u16 = 100;
    pub const PASTA: u16 = 101;
    pub const APAGAR: u16 = 110;
    pub const COMPARTILHAR: u16 = 111;
    pub const MOSTRAR: u16 = 112;
    pub const ESPELHAR: u16 = 120;
    pub const MODO0: u16 = 121; // 121..123
    pub const TIRAR: u16 = 130;
    pub const CONTAGEM: u16 = 131;
    pub const FLASH: u16 = 132;
    pub const SOM: u16 = 133;
    pub const CAM0: u16 = 140; // 140..
}
fn item(m: HMENU, id: u16, texto: &str, atalho: &str) {
    let s = if atalho.is_empty() { texto.to_string() } else { format!("{texto}\t{atalho}") };
    append_menu(m, MF_STRING, id as usize, &s);
}
fn sep(m: HMENU) {
    unsafe {
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
    }
}
fn texto_tirar() -> String {
    match a().modo {
        _ if a().gravando.is_some() => tr("Parar Gravação"),
        Modo::Video => tr("Gravar Vídeo"),
        Modo::Quatro => tr("Tirar Quatro Fotos"),
        Modo::Uma => tr("Tirar Foto"),
    }
}
fn menu_global() {
    use cmd::*;
    unsafe {
        let Ok(bar) = CreateMenu() else { return };
        if let Ok(m) = CreatePopupMenu() {
            item(m, PASTA, &tr("Mostrar Biblioteca do Photo Booth"), "");
            sep(m);
            item(m, FECHAR, &tr("Fechar Janela"), "Ctrl+W");
            append_menu(bar, MF_POPUP, m.0 as usize, &tr("Arquivo"));
        }
        if let Ok(m) = CreatePopupMenu() {
            item(m, COMPARTILHAR, &tr("Compartilhar…"), "");
            item(m, MOSTRAR, &tr("Mostrar no Finder"), "");
            sep(m);
            item(m, APAGAR, &tr("Apagar"), "Del");
            a().menu_editar = m;
            append_menu(bar, MF_POPUP, m.0 as usize, &tr("Editar"));
        }
        if let Ok(m) = CreatePopupMenu() {
            item(m, ESPELHAR, &tr("Espelhar"), "");
            sep(m);
            item(m, MODO0, &tr("Tirar Uma Foto"), "");
            item(m, MODO0 + 1, &tr("Tirar Quatro Fotos Rápidas"), "");
            item(m, MODO0 + 2, &tr("Gravar um Vídeo"), "");
            a().menu_ver = m;
            append_menu(bar, MF_POPUP, m.0 as usize, &tr("Visualizar"));
        }
        if let Ok(m) = CreatePopupMenu() {
            a().menu_cam = m;
            append_menu(bar, MF_POPUP, m.0 as usize, &tr("Câmera"));
        }
        let p = wz("MacJanelaMenu");
        let _ = SetPropW(wnd(), pc(&p), HANDLE(bar.0));
    }
    menu_cameras();
}
/// o menu Câmera: tirar, as três opções e, com mais de uma câmera, a lista para escolher
fn menu_cameras() {
    use cmd::*;
    let m = a().menu_cam;
    if m.0.is_null() {
        return;
    }
    unsafe {
        while GetMenuItemCount(m) > 0 {
            let _ = DeleteMenu(m, 0, MF_BYPOSITION);
        }
    }
    item(m, TIRAR, &texto_tirar(), "Ctrl+T");
    sep(m);
    item(m, CONTAGEM, &tr("Contagem Regressiva de 3 Segundos"), "");
    item(m, FLASH, &tr("Flash da Tela"), "");
    item(m, SOM, &tr("Som do Obturador"), "");
    if a().cams.len() > 1 {
        sep(m);
        for (i, c) in a().cams.iter().enumerate().take(20) {
            item(m, CAM0 + i as u16, &c.nome.replace('&', "&&"), "");
        }
    }
    atualizar_menu();
}
fn atualizar_menu() {
    use cmd::*;
    let marca = |m: HMENU, id: u16, v: bool| unsafe {
        CheckMenuItem(m, id as u32, (MF_BYCOMMAND | if v { MF_CHECKED } else { MF_UNCHECKED }).0);
    };
    let liga = |m: HMENU, id: u16, v: bool| unsafe {
        let _ = EnableMenuItem(m, id as u32, MF_BYCOMMAND | if v { MF_ENABLED } else { MF_GRAYED });
    };
    let (mv, mc, me) = (a().menu_ver, a().menu_cam, a().menu_editar);
    if !mv.0.is_null() {
        marca(mv, ESPELHAR, a().espelhar);
        for (i, m) in MODOS.iter().enumerate() {
            marca(mv, MODO0 + i as u16, *m == a().modo);
            liga(mv, MODO0 + i as u16, !ocupado());
        }
    }
    if !mc.0.is_null() {
        let t = wz(&format!("{}\tCtrl+T", texto_tirar()));
        unsafe {
            let _ = ModifyMenuW(mc, TIRAR as u32, MF_BYCOMMAND | MF_STRING, TIRAR as usize, pc(&t));
        }
        liga(mc, TIRAR, pronto());
        marca(mc, CONTAGEM, a().contagem);
        marca(mc, FLASH, a().flash);
        marca(mc, SOM, a().som);
        for (i, c) in a().cams.iter().enumerate().take(20) {
            marca(mc, CAM0 + i as u16, c.link == a().cam_link);
            liga(mc, CAM0 + i as u16, a().gravando.is_none());
        }
    }
    if !me.0.is_null() {
        let s = a().sel >= 0;
        for id in [APAGAR, COMPARTILHAR, MOSTRAR] {
            liga(me, id, s);
        }
    }
}
fn trocar_modo(m: Modo) {
    if ocupado() || a().modo == m {
        return;
    }
    a().modo = m;
    gravar_ajuste("photobooth_modo", &(MODOS.iter().position(|x| *x == m).unwrap_or(0)).to_string());
    atualizar_menu();
    invalidate();
}
fn comando(id: u16) {
    use cmd::*;
    let alternar = |v: &mut bool, k: &str| {
        *v = !*v;
        gravar_ajuste(k, if *v { "1" } else { "0" });
    };
    match id {
        FECHAR => unsafe {
            let _ = DestroyWindow(wnd());
        },
        PASTA => abrir_pasta(),
        APAGAR => apagar(),
        COMPARTILHAR => compartilhar(),
        MOSTRAR => {
            if let Some(it) = sel_item() {
                mostrar_no_finder(&it.caminho);
            }
        }
        ESPELHAR => alternar(&mut a().espelhar, "photobooth_espelhar"),
        CONTAGEM => alternar(&mut a().contagem, "photobooth_contagem"),
        FLASH => alternar(&mut a().flash, "photobooth_flash"),
        SOM => alternar(&mut a().som, "photobooth_som"),
        TIRAR => obturador(),
        x if (MODO0..MODO0 + 3).contains(&x) => trocar_modo(MODOS[(x - MODO0) as usize]),
        x if x >= CAM0 && ((x - CAM0) as usize) < a().cams.len() => {
            let l = a().cams[(x - CAM0) as usize].link.clone();
            if l != a().cam_link && a().gravando.is_none() {
                cancelar();
                a().cam_link = l.clone();
                gravar_ajuste("photobooth_camera", &l);
                abrir_camera();
            }
        }
        _ => {}
    }
    atualizar_menu();
    invalidate();
}

// ======================================================= entrada
fn clique(h: HWND, x: f32, y: f32) {
    let Some((alvo, _)) = a().hits.iter().rev().find(|(_, r)| in_rect(r, x, y)).copied() else { return };
    match alvo {
        H::Modo(i) => trocar_modo(MODOS[i]),
        H::Obturador => {
            // aperta na mola e dispara ao soltar (WM_LBUTTONUP), como um botão do Mac
            a().apertado = Some(H::Obturador);
            a().molas.aperto_alvo = 0.88;
            animar();
            unsafe {
                SetCapture(h);
            }
        }
        H::Compartilhar => compartilhar(),
        H::Apagar => apagar(),
        H::Item(i) => selecionar(i as i32),
        H::Tentar => abrir_camera(),
        H::Privacidade => {
            shell_open("ms-settings:privacy-webcam", None);
        }
        H::Tocar => abrir_item(),
    }
    invalidate();
}
fn soltar(x: f32, y: f32) {
    if a().apertado.take() == Some(H::Obturador) {
        unsafe {
            let _ = ReleaseCapture();
        }
        a().molas.aperto_alvo = 1.0;
        animar();
        if a().hits.iter().any(|(h, r)| *h == H::Obturador && in_rect(r, x, y)) {
            obturador();
        }
    }
}
fn menu_item(h: HWND, l: LPARAM, i: usize) {
    selecionar(i as i32);
    let Some(it) = sel_item() else { return };
    unsafe {
        let Ok(mm) = CreatePopupMenu() else { return };
        append_menu(mm, MF_STRING, 1, &tr("Abrir"));
        append_menu(mm, MF_STRING, 2, &tr("Compartilhar…"));
        append_menu(mm, MF_STRING, 3, &tr("Mostrar no Finder"));
        let _ = AppendMenuW(mm, MF_SEPARATOR, 0, None);
        append_menu(mm, MF_STRING, 4, &tr("Mover para o Lixo"));
        let scr = to_screen(h, get_x_lparam(l), get_y_lparam(l));
        let k = TrackPopupMenu(mm, TPM_RETURNCMD | TPM_RIGHTBUTTON, scr.x, scr.y, 0, h, None).0;
        let _ = DestroyMenu(mm);
        match k {
            1 => abrir_item(),
            2 => compartilhar(),
            3 => mostrar_no_finder(&it.caminho),
            4 => apagar(),
            _ => {}
        }
    }
}

extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let s_ = sc();
        let (x, y) = (get_x_lparam(l) as f32 / s_, get_y_lparam(l) as f32 / s_);
        match m {
            WM_PAINT => return wm_paint(h, paint),
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                on_size(l);
                // minimizada (e sem gravar): solta a câmera, a luz apaga; volta ao restaurar
                if w_.0 as u32 == SIZE_MINIMIZED && a().gravando.is_none() && a().cam.is_some() {
                    cancelar();
                    fechar_camera();
                } else if w_.0 as u32 != SIZE_MINIMIZED && a().cam.is_none() && !modo_foto() && a().iniciado && matches!(a().estado, Estado::Pronta | Estado::Iniciando) {
                    abrir_camera();
                }
            }
            WM_DPICHANGED => on_dpi(w_, l),
            WM_GETMINMAXINFO => {
                let mi = &mut *(l.0 as *mut MINMAXINFO);
                mi.ptMinTrackSize = POINT { x: (640.0 * s_) as i32, y: (520.0 * s_) as i32 };
            }
            WM_SETTINGCHANGE => invalidate(),
            WM_DEVICECHANGE => {
                // câmera ligada ou desligada: sem câmera, tenta de novo sozinho
                if matches!(a().estado, Estado::SemCamera) && !modo_foto() {
                    abrir_camera();
                } else {
                    a().cams = camera::listar();
                    menu_cameras();
                }
            }
            x_ if x_ == camera::WM_QUADRO => {
                if let Some(c) = &a().cam {
                    c.pendente.store(false, std::sync::atomic::Ordering::SeqCst);
                }
                if a().sel < 0 {
                    invalidate();
                }
            }
            x_ if x_ == camera::WM_ESTADO => {
                let e = Estado::de(w_.0);
                if e != a().estado {
                    a().estado = e;
                    if e != Estado::Pronta && e != Estado::Iniciando {
                        cancelar();
                        if a().gravando.is_some() {
                            parar_video();
                        }
                        fechar_camera();
                    }
                    atualizar_menu();
                    invalidate();
                }
            }
            x_ if x_ == camera::WM_GRAVADO => {
                let p = *Box::from_raw(l.0 as *mut String);
                a().gravando = None;
                if w_.0 == 0 {
                    message_box(&tr("Não foi possível gravar o vídeo."), "Photo Booth", MB_OK | MB_ICONERROR);
                    let _ = p;
                } else {
                    recarregar(true);
                }
                atualizar_menu();
            }
            x_ if x_ == biblioteca::WM_SALVO => {
                let _p = *Box::from_raw(l.0 as *mut String);
                if w_.0 == 0 {
                    message_box(&tr("Não foi possível salvar a foto."), "Photo Booth", MB_OK | MB_ICONERROR);
                } else {
                    recarregar(true);
                }
            }
            x_ if x_ == biblioteca::WM_MINIATURA => {
                let d = *Box::from_raw(l.0 as *mut biblioteca::Miniatura);
                if let (Some(img), Some(t)) = (d.img, a().minis.get_mut(&d.caminho)) {
                    t.px = Some(img);
                    invalidate();
                }
            }
            WM_TIMER if w_.0 == T_ANIM => invalidate(),
            WM_TIMER if w_.0 == T_SEQ => {
                if a().conta > 1 {
                    a().conta -= 1;
                    pulo_contagem();
                    invalidate();
                } else if a().conta == 1 {
                    let _ = KillTimer(h, T_SEQ);
                    depois_da_contagem();
                } else if a().em_quatro {
                    let _ = KillTimer(h, T_SEQ);
                    passo_quatro();
                } else {
                    let _ = KillTimer(h, T_SEQ);
                }
            }
            WM_COMMAND => {
                comando(loword(w_.0) as u16);
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let sz = size();
                let p = screen_to_client(h, l);
                if p.y as f32 / s_ >= sz.height - FAIXA {
                    let d = wheel_delta(w_) / 120.0 * if m == WM_MOUSEHWHEEL { 1.0 } else { -1.0 };
                    let max = (a().total - sz.width).max(0.0);
                    comum::liquido::rolar_campo(&mut a().rolar, d * 80.0, max, h);
                    invalidate();
                }
            }
            WM_LBUTTONDOWN => clique(h, x, y),
            WM_LBUTTONUP => soltar(x, y),
            WM_LBUTTONDBLCLK => {
                if let Some((H::Item(_), _)) = a().hits.iter().find(|(_, r)| in_rect(r, x, y)) {
                    abrir_item();
                } else {
                    clique(h, x, y);
                }
            }
            WM_RBUTTONUP => {
                if let Some((H::Item(i), _)) = a().hits.iter().find(|(_, r)| in_rect(r, x, y)).copied() {
                    menu_item(h, l, i);
                }
            }
            WM_KEYDOWN => {
                let ctrl = key_down(VK_CONTROL.0);
                let k = w_.0 as u16;
                if ctrl && k == 'W' as u16 {
                    let _ = DestroyWindow(h);
                } else if (ctrl && k == 'T' as u16) || k == VK_RETURN.0 || k == VK_SPACE.0 {
                    obturador();
                } else if k == VK_ESCAPE.0 {
                    if a().conta > 0 || a().em_quatro {
                        cancelar();
                    } else if a().gravando.is_some() {
                        parar_video();
                    } else {
                        voltar_ao_vivo();
                    }
                } else if k == VK_DELETE.0 || k == VK_BACK.0 {
                    apagar();
                } else if (k == VK_LEFT.0 || k == VK_RIGHT.0) && !a().itens.is_empty() {
                    let n = a().itens.len() as i32;
                    let i = if a().sel < 0 { n - 1 } else { (a().sel + if k == VK_LEFT.0 { -1 } else { 1 }).clamp(0, n - 1) };
                    selecionar(i);
                } else if ctrl && (k == '1' as u16 || k == '2' as u16 || k == '3' as u16) {
                    trocar_modo(MODOS[(k - '1' as u16) as usize]);
                }
            }
            WM_DESTROY => {
                if a().gravando.is_some() {
                    parar_video();
                }
                a().cam = None; // a thread fecha a câmera (e o MP4, se estava gravando) antes de sair
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(h, m, w_, l),
        }
        LRESULT(0)
    }
}

fn formatos() {
    use DWRITE_TEXT_ALIGNMENT_CENTER as C;
    use DWRITE_TEXT_ALIGNMENT_LEADING as L;
    let (n, sb, b, md) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM);
    let t = &mut a().tf;
    t.clear();
    t.insert("titulo", fmt_full(13.0, b, C, false, None));
    t.insert("grande", fmt_full(17.0, sb, C, false, None));
    t.insert("msg", fmt_full(13.0, n, C, false, None));
    let q = fmt_full(13.0, n, C, true, None);
    unsafe {
        let _ = q.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    }
    t.insert("msgq", q);
    t.insert("tempo", fmt_full(13.0, md, L, false, None));
    t.insert("conta", fmt_full(16.0, sb, C, false, None));
}

/// modo --foto: a câmera é o quadro sintético e a faixa tem itens de mentira; --foto-estado escolhe o que fotografar
fn preparar_foto() {
    let (w, h) = (1280u32, 720u32);
    a().sintetico = Some(Quadro { w, h, px: biblioteca::quadro_sintetico(w, h, 0), n: 1 });
    a().estado = Estado::Pronta;
    a().itens_sinteticos = arg_valor("--biblioteca").is_none();
    if a().itens_sinteticos {
        a().itens = (0..7).map(|i| Item { caminho: format!("sintetico-{i}.jpg"), video: i == 4, tempo: i as u64 }).collect();
    } else {
        a().itens = biblioteca::ler();
    }
    match arg_valor("--foto-estado").as_deref().unwrap_or("ao-vivo") {
        "quatro" => a().modo = Modo::Quatro,
        "video" => a().modo = Modo::Video,
        "em-quatro" => {
            // as quatro fotos rápidas no meio: duas já tiradas, a câmera no terceiro quadrante
            a().modo = Modo::Quatro;
            a().em_quatro = true;
            a().quatro = (1..3).map(|v| (640, 360, biblioteca::quadro_sintetico(640, 360, v))).collect();
        }
        "contagem" => {
            a().conta = 2;
        }
        "gravando" => {
            a().modo = Modo::Video;
            a().gravando = Some(Instant::now());
            a().gravando_foto = Some(7);
        }
        "ver" => a().sel = 2,
        "ver-video" => a().sel = 4,
        "sem-camera" => {
            a().sintetico = None;
            a().estado = Estado::SemCamera;
        }
        "em-uso" => {
            a().sintetico = None;
            a().estado = Estado::EmUso;
        }
        "negada" => {
            a().sintetico = None;
            a().estado = Estado::Negada;
        }
        "iniciando" => {
            a().sintetico = None;
            a().estado = Estado::Iniciando;
        }
        _ => {}
    }
    a().sel = a().sel.min(a().itens.len() as i32 - 1);
}

fn main() {
    if !app2d::init() {
        std::process::exit(1);
    }
    let aj = ajustes::ler_padrao();
    let modo = match aj.get("photobooth_modo").map(|s| s.as_str()) {
        Some("1") => Modo::Quatro,
        Some("2") => Modo::Video,
        _ => Modo::Uma,
    };
    *A.get() = Some(App {
        modo,
        estado: Estado::Iniciando,
        cam: None,
        cams: Vec::new(),
        cam_link: aj.get("photobooth_camera").cloned().unwrap_or_default(),
        sintetico: None,
        itens_sinteticos: false,
        bmp: None,
        bmp_wh: (0, 0),
        bmp_n: 0,
        rt_id: 0,
        espelhar: ajuste("photobooth_espelhar", true),
        contagem: ajuste("photobooth_contagem", true),
        flash: ajuste("photobooth_flash", true),
        som: ajuste("photobooth_som", true),
        conta: 0,
        quatro: Vec::new(),
        quatro_bmps: Vec::new(),
        em_quatro: false,
        gravando: None,
        gravando_foto: None,
        flash_t: None,
        itens: Vec::new(),
        minis: HashMap::new(),
        fila: None,
        sel: -1,
        ver_bmp: None,
        rolar: 1e9,
        total: 0.0,
        hits: Vec::new(),
        apertado: None,
        molas: Molas { aperto: Spring::new(1.0), aperto_alvo: 1.0, conta: Spring::new(1.0), ver: Spring::new(1.0), rel: Relogio::default() },
        animando: false,
        tf: HashMap::new(),
        menu_ver: HMENU::default(),
        menu_cam: HMENU::default(),
        menu_editar: HMENU::default(),
        iniciado: false,
        ver_falhou: String::new(),
    });
    if modo_foto() {
        // o modo foto parte sempre dos padrões (não depende dos ajustes de quem roda o teste)
        a().modo = Modo::Uma;
        (a().espelhar, a().contagem, a().flash, a().som) = (true, true, true, true);
        preparar_foto();
    } else {
        // uma janela só, como no Mac: a câmera não pode ficar com dois donos
        unsafe {
            let um = comum::windows::Win32::System::Threading::CreateMutexW(None, true, w!("WacOSPhotoBoothUmaJanela"));
            if GetLastError() == ERROR_ALREADY_EXISTS {
                if let Ok(w) = FindWindowW(w!("PhotoBoothJanela"), PCWSTR::null()) {
                    if IsIconic(w).as_bool() {
                        let _ = ShowWindow(w, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(w);
                }
                std::process::exit(0);
            }
            std::mem::forget(um);
        }
    }
    formatos();
    ao_trocar_tema(formatos);
    set_bar_wanted(GG_TOP);
    unsafe {
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    }
    let Some(h) = create_main("PhotoBoothJanela", "Photo Booth", proc_, 900, 740) else { std::process::exit(1) };
    menu_global();
    if !modo_foto() {
        a().fila = Some(biblioteca::iniciar_miniaturas(h, (160.0 * sc()).round() as i32));
        recarregar(true);
        abrir_camera();
        a().iniciado = true;
    }
    show(h, SW_SHOWNORMAL);
    let r = run();
    if let Some(a) = A.get().as_mut() {
        a.cam = None;
    }
    camera::aguardar_gravacoes(20);
    unsafe {
        let _ = MFShutdown();
    }
    std::process::exit(r);
}
