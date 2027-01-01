//! O Visualizador de Caracteres do Mac (Ctrl+Cmd+Espaço): emojis e símbolos num painel de vidro perto do cursor de
//! texto, no lugar do painel de emojis do Windows (Win+. e Win+;, ligados pelo emoji_ponte.rs). Busca pelo nome,
//! "Usados Frequentemente", tons de pele, categorias do Mac (e setas, matemática, moedas, formas e letras, como o
//! visualizador completo). O escolhido é digitado no app que estava na frente pelo SendInput (KEYEVENTF_UNICODE), o
//! mesmo de substituir.rs. A tabela (emoji_dados.rs) vai dentro do .exe: nada de rede.
#![allow(dead_code)]

use comum::campo::TextField;
use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::emoji_dados::EMOJIS;
use crate::{alertas, anim, apps, backdrop, liquid, log, shell, ui};

const WM_EM_FRAME: u32 = WM_APP + 130;
const T_CARET: usize = 1;
const SOMBRA_MARGEM: f32 = 28.0;
const T_FORA: usize = 2;
const W: f32 = 352.0;
const H: f32 = 404.0;
const COLS: usize = 9;
const CEL: f32 = 36.0;
const GRADE_Y: f32 = 70.0;
const BARRA_H: f32 = 34.0;
const NOME_H: f32 = 22.0;
const MAX_RECENTES: usize = 27;
/// as categorias (0 = Usados Frequentemente) com o caractere que as representa na barra de baixo
const CATS: [(&str, &str); 14] = [
    ("Usados Frequentemente", "🕘"),
    ("Smileys e Pessoas", "😀"),
    ("Animais e Natureza", "🐻"),
    ("Comidas e Bebidas", "🍔"),
    ("Atividades", "⚽"),
    ("Viagens e Lugares", "🚗"),
    ("Objetos", "💡"),
    ("Símbolos", "🔣"),
    ("Bandeiras", "🏳"),
    ("Setas", "→"),
    ("Símbolos Matemáticos", "∑"),
    ("Símbolos de Moeda", "$"),
    ("Formas Geométricas", "■"),
    ("Letras e Sinais", "§"),
];
const TONS: [&str; 6] = ["", "\u{1F3FB}", "\u{1F3FC}", "\u{1F3FD}", "\u{1F3FE}", "\u{1F3FF}"];

#[derive(Default)]
struct S {
    wnd: HWND,
    back: HWND,
    shadow: HWND,
    glass: bool,
    s: ui::GpuSurface,
    visivel: bool,
    open_at: f64,
    fechando_em: f64,
    /// a janela que estava na frente (onde o escolhido é digitado)
    alvo: HWND,
    busca: TextField,
    cat: usize,
    rol: usize,
    hover: i32,
    hover_cat: i32,
    hover_tom: bool,
    tom: usize,
    caret_on: bool,
    /// índices em EMOJIS do que a grade mostra agora
    vis: Vec<usize>,
    recentes: Vec<String>,
    /// digitando o escolhido no app de antes: a frente sai do painel de propósito e ele não deve fechar
    inserindo: bool,
}
static SS: Global<Option<S>> = Global::new(None);
fn g() -> &'static mut S {
    SS.get().get_or_insert_with(|| S { hover: -1, hover_cat: -1, ..Default::default() })
}
fn tahoe() -> bool {
    liquid::on() && !liquid::golden()
}
fn raio() -> f32 {
    if liquid::golden() {
        16.0
    } else if tahoe() {
        22.0
    } else {
        10.0
    }
}
fn sc() -> f32 {
    ui::scale(g().wnd)
}
fn escuro() -> bool {
    ui::dark() && !liquid::leopard()
}
fn tinta() -> (Cor, f32) {
    let dark = escuro();
    if liquid::leopard() {
        (col(232.0 / 255.0, 232.0 / 255.0, 232.0 / 255.0, 1.0), 0.0)
    } else {
        (if dark { col(0.15, 0.15, 0.16, 0.86) } else { col(0.97, 0.97, 0.98, 0.84) }, 30.0)
    }
}
fn arquivo_recentes() -> std::path::PathBuf {
    data_path("emoji-recentes.txt")
}
fn le_recentes() -> Vec<String> {
    std::fs::read_to_string(arquivo_recentes()).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).take(MAX_RECENTES).collect()
}
fn grava_recentes(v: &[String]) {
    let _ = std::fs::write(arquivo_recentes(), v.join("\n"));
}
/// com o tom escolhido (só nos emojis de pessoas e mãos)
pub fn com_tom(e: &str, aceita: bool, tom: usize) -> String {
    if !aceita || tom == 0 || tom >= TONS.len() {
        return e.to_string();
    }
    let base: String = e.chars().filter(|c| *c != '\u{FE0F}').collect();
    let mut cs = base.chars();
    match cs.next() {
        Some(p) => format!("{p}{}{}", TONS[tom], cs.as_str()),
        None => base,
    }
}
/// os índices da busca (todas as palavras no nome) ou da categoria
pub fn filtra(q: &str, cat: usize, recentes: &[String]) -> Vec<usize> {
    let q = q.trim().to_lowercase();
    if !q.is_empty() {
        let pal: Vec<&str> = q.split_whitespace().collect();
        return EMOJIS.iter().enumerate().filter(|(_, e)| pal.iter().all(|p| e.1.contains(p)) || e.0 == q).map(|(i, _)| i).take(400).collect();
    }
    if cat == 0 {
        // os recentes, cada um achado na tabela (sem o tom de pele)
        return recentes
            .iter()
            .filter_map(|r| {
                let sem: String = r.chars().filter(|c| !('\u{1F3FB}'..='\u{1F3FF}').contains(c)).collect();
                EMOJIS.iter().position(|e| e.0 == r || e.0 == sem || e.0.trim_end_matches('\u{FE0F}') == sem.trim_end_matches('\u{FE0F}'))
            })
            .collect();
    }
    EMOJIS.iter().enumerate().filter(|(_, e)| e.2 as usize == cat).map(|(i, _)| i).collect()
}
fn refaz() {
    let st = g();
    st.vis = filtra(&st.busca.string(), st.cat, &st.recentes);
    st.rol = 0;
    st.hover = -1;
}
fn linhas_vis() -> usize {
    ((H - GRADE_Y - BARRA_H - NOME_H - 8.0) / CEL).floor() as usize
}
fn cel_rect(k: usize) -> RectF {
    let (c, l) = (k % COLS, k / COLS);
    let x0 = (W - COLS as f32 * CEL) / 2.0;
    rf(x0 + c as f32 * CEL, GRADE_Y + l as f32 * CEL, x0 + (c + 1) as f32 * CEL, GRADE_Y + (l + 1) as f32 * CEL)
}
fn cat_rect(i: usize) -> RectF {
    let n = CATS.len() as f32;
    let cw = (W - 16.0) / n;
    rf(8.0 + i as f32 * cw, H - BARRA_H - 4.0, 8.0 + (i + 1) as f32 * cw, H - 6.0)
}
fn busca_rect() -> RectF {
    rf(12.0, 12.0, W - 52.0, 40.0)
}
fn tom_rect() -> RectF {
    rf(W - 44.0, 12.0, W - 12.0, 40.0)
}
fn fmt_emoji(size: f32) -> IDWriteTextFormat {
    let face = if comum::app2d::has_font("Apple Color Emoji") { "Apple Color Emoji" } else { "Segoe UI Emoji" };
    let tf = ui::format_face(face, size, DWRITE_FONT_WEIGHT_NORMAL);
    unsafe {
        let _ = tf.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    }
    tf
}
fn fmt(size: f32, wt: DWRITE_FONT_WEIGHT) -> IDWriteTextFormat {
    let tf = ui::format(size, wt, false, DWRITE_TEXT_ALIGNMENT_LEADING);
    unsafe {
        if let Ok(f) = ui::dw().CreateEllipsisTrimmingSign(&tf) {
            let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let _ = tf.SetTrimming(&t, &f);
        }
    }
    tf
}
unsafe fn txt(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, t: &str, tf: &IDWriteTextFormat, r: RectF, c: Cor) {
    br.SetColor(&c);
    dc.DrawText(&w(t), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
unsafe fn desenha(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush) {
    let st = g();
    let dark = escuro();
    let texto = if dark { col(1.0, 1.0, 1.0, 0.92) } else { col(0.0, 0.0, 0.0, 0.86) };
    let fraco = if dark { col(1.0, 1.0, 1.0, 0.48) } else { col(0.0, 0.0, 0.0, 0.45) };
    let acc = ui::accent();
    // a busca
    let b = busca_rect();
    let rad = (b.bottom - b.top) / 2.0;
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.06) });
    dc.FillRoundedRectangle(&rr(b, rad, rad), br);
    br.SetColor(&fraco);
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    comum::simbolo::draw(&rt, "magnifyingglass", rf(b.left + 10.0, b.top + 8.0, b.left + 22.0, b.bottom - 8.0), &br.cast().unwrap());
    let tfb = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL);
    let _ = tfb.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let dentro = rf(b.left + 28.0, b.top, b.right - 10.0, b.bottom);
    if st.busca.is_empty() {
        txt(dc, br, &tr("Buscar"), &tfb, dentro, fraco);
    }
    if let (Ok(sel), Ok(tb), Ok(cb)) = (dc.CreateSolidColorBrush(&col(acc.r, acc.g, acc.b, 0.30), None), dc.CreateSolidColorBrush(&texto, None), dc.CreateSolidColorBrush(&acc, None)) {
        let (sel, tb, cb): (ID2D1Brush, ID2D1Brush, ID2D1Brush) = (sel.cast().unwrap(), tb.cast().unwrap(), cb.cast().unwrap());
        st.busca.draw(&rt, ui::dw(), &tfb, dentro, &tb, &sel, &cb, st.caret_on, false);
    }
    // o tom de pele (a mão no tom escolhido)
    let tr_ = tom_rect();
    if st.hover_tom {
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.07) });
        dc.FillRoundedRectangle(&rr(tr_, 8.0, 8.0), br);
    }
    txt(dc, br, &com_tom("✋", true, st.tom), &fmt_emoji(18.0), tr_, texto);
    // o título da seção
    let titulo = if st.busca.is_empty() { tr(CATS[st.cat].0) } else { tr("Resultados da Busca") };
    let tft = fmt(11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let _ = tft.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    txt(dc, br, &titulo, &tft, rf(16.0, 46.0, W - 16.0, 66.0), fraco);
    // a grade
    let tfe = fmt_emoji(24.0);
    let n_lin = linhas_vis();
    let ini = st.rol * COLS;
    if st.vis.is_empty() {
        let t = if st.busca.is_empty() { tr("Nenhum emoji usado ainda") } else { tr("Nenhum Resultado") };
        let tfc = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL);
        let _ = tfc.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        txt(dc, br, &t, &tfc, rf(0.0, GRADE_Y + 40.0, W, GRADE_Y + 70.0), fraco);
    }
    for k in 0..(n_lin * COLS) {
        let Some(&i) = st.vis.get(ini + k) else { break };
        let r = cel_rect(k);
        if st.hover == k as i32 {
            br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.08) });
            dc.FillRoundedRectangle(&rr(inflate(r, -2.0), 7.0, 7.0), br);
        }
        let e = &EMOJIS[i];
        let tf = if e.2 >= 9 { ui::format(20.0, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER) } else { tfe.clone() };
        txt(dc, br, &com_tom(e.0, e.3, st.tom), &tf, r, texto);
    }
    // a barra de rolagem fina
    let total_lin = st.vis.len().div_ceil(COLS);
    if total_lin > n_lin {
        let alto = n_lin as f32 * CEL;
        let h = (alto * n_lin as f32 / total_lin as f32).max(20.0);
        let y = GRADE_Y + (alto - h) * st.rol as f32 / (total_lin - n_lin) as f32;
        br.SetColor(&fraco);
        dc.FillRoundedRectangle(&rr(rf(W - 7.0, y, W - 4.0, y + h), 1.5, 1.5), br);
    }
    // o nome do que está embaixo do ponteiro
    let ny = H - BARRA_H - NOME_H - 6.0;
    br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.08) });
    dc.FillRectangle(&rf(10.0, ny - 2.0, W - 10.0, ny - 1.0), br);
    if st.hover >= 0 {
        if let Some(&i) = st.vis.get(ini + st.hover as usize) {
            let nome = EMOJIS[i].1;
            let mut n = nome.to_string();
            if let Some(c) = n.get_mut(0..1) {
                c.make_ascii_uppercase();
            }
            txt(dc, br, &n, &tft, rf(16.0, ny, W - 16.0, ny + NOME_H), texto);
        }
    }
    // as categorias
    let tfi = fmt_emoji(16.0);
    for (i, (_, ic)) in CATS.iter().enumerate() {
        let r = cat_rect(i);
        let on = st.busca.is_empty() && st.cat == i;
        if on || st.hover_cat == i as i32 {
            br.SetColor(&if on { col(acc.r, acc.g, acc.b, 0.22) } else if dark { col(1.0, 1.0, 1.0, 0.08) } else { col(0.0, 0.0, 0.0, 0.06) });
            dc.FillRoundedRectangle(&rr(inflate(r, -1.0), 7.0, 7.0), br);
        }
        let tf = if i >= 9 { ui::format(15.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, DWRITE_TEXT_ALIGNMENT_CENTER) } else { tfi.clone() };
        txt(dc, br, ic, &tf, r, if on { acc } else { fraco });
    }
}
fn paint() {
    let st = g();
    let k = sc();
    let (wpx, hpx) = ((W * k).round() as i32, (H * k).round() as i32);
    let r_ = raio();
    let Some(dc) = ui::gpu_begin(&mut st.s, wpx, hpx, k) else { return };
    unsafe {
        if let Ok(br) = dc.CreateSolidColorBrush(&col(0.0, 0.0, 0.0, 1.0), None) {
            let rt: ID2D1RenderTarget = dc.cast().unwrap();
            if !st.glass || liquid::leopard() {
                br.SetColor(&tinta().0);
                dc.FillRoundedRectangle(&rr(rf(0.0, 0.0, W, H), r_, r_), &br);
            }
            if !backdrop::liquid() || !backdrop::real() {
                if liquid::on() {
                    liquid::rim0(&rt, rf(0.0, 0.0, W, H), r_, ui::dark());
                } else {
                    br.SetColor(&if ui::dark() { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.12) });
                    dc.DrawRoundedRectangle(&rr(rf(0.5, 0.5, W - 0.5, H - 0.5), r_ - 0.5, r_ - 0.5), &br, 1.0, None);
                }
            }
            desenha(&dc, &br);
        }
    }
    ui::gpu_end(&mut st.s);
    let (tn, frost) = tinta();
    if st.glass {
        backdrop::set_pieces(st.back, wpx as f32, hpx as f32, &[backdrop::Piece { r: rf(0.0, 0.0, wpx as f32, hpx as f32), radius: r_ * k, piso: tn.a, ..Default::default() }], tn, frost);
    }
    let mo = anim::panel_in(anim::now() - st.open_at);
    ui::gpu_motion(&st.s, mo.scale, wpx as f32 / 2.0, 0.0, mo.fade);
    if st.glass {
        backdrop::fade(st.back, mo.fade, mo.scale, wpx as f32 / 2.0, 0.0);
    }
}
fn cria() -> bool {
    let st = g();
    if !st.wnd.0.is_null() {
        return true;
    }
    let hi = shell::inst();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellCaracteres"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(back_proc), hInstance: hi, lpszClassName: w!("ShellCaracteresFundo"), ..Default::default() });
        st.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCaracteres"), w!("Caracteres"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCaracteresFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if st.wnd.0.is_null() || st.back.0.is_null() {
            return false;
        }
        st.glass = backdrop::attach(st.back);
        let corner: u32 = if st.glass { 1 } else { 2 };
        if !st.glass {
            let _ = DestroyWindow(st.back);
            st.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellCaracteresFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            ui::acrylic(st.back, if ui::dark() { 0xE020_1E1E } else { 0xE0F6_F6F6 });
        }
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(st.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const _, 4);
        apps::ours().push(st.wnd);
        apps::ours().push(st.back);
        st.s.hwnd = st.wnd;
    }
    true
}
/// onde aparecer: embaixo do cursor de texto do app da frente; sem ele, embaixo do ponteiro
fn lugar() -> POINT {
    unsafe {
        let mut gi = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        if GetGUIThreadInfo(0, &mut gi).is_ok() && !gi.hwndCaret.0.is_null() && gi.rcCaret.bottom > gi.rcCaret.top {
            let mut p = POINT { x: gi.rcCaret.left, y: gi.rcCaret.bottom + 6 };
            let _ = ClientToScreen(gi.hwndCaret, &mut p);
            return p;
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        p.y += 12;
        p
    }
}
/// abre o Visualizador de Caracteres (de novo: fecha). Na thread da interface do Shell
pub fn abrir() {
    if !cria() {
        return;
    }
    let st = g();
    if st.visivel {
        fechar();
        return;
    }
    unsafe {
        st.alvo = GetForegroundWindow();
    }
    st.recentes = le_recentes();
    st.tom = shell::setting("emoji_tom", "0").parse().unwrap_or(0).min(5);
    st.busca.set_text("", false);
    st.cat = if st.recentes.is_empty() { 1 } else { 0 };
    refaz();
    let p = lugar();
    unsafe {
        let mon = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let k = ui::scale_mon(mon);
        let (wpx, hpx) = ((W * k).round() as i32, (H * k).round() as i32);
        let x = (p.x - wpx / 2).clamp(mi.rcWork.left + 4, mi.rcWork.right - wpx - 4);
        let mut y = p.y;
        if y + hpx > mi.rcWork.bottom {
            y = (p.y - hpx - 40).max(mi.rcWork.top);
        }
        let _ = SetWindowPos(st.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(st.back, st.wnd, x, y, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        alertas::sombra_params(&mut st.shadow, st.back, x, y, wpx, hpx, k, raio(), 10.0, 5.0, SOMBRA_MARGEM, 0.55);
        st.visivel = true;
        st.fechando_em = 0.0;
        st.open_at = anim::now();
        st.caret_on = true;
        paint();
        let _ = ShowWindow(st.wnd, SW_SHOW);
        ui::frame_clock(st.wnd, WM_EM_FRAME, true);
        shell::traz_pra_frente(st.wnd);
        let _ = SetFocus(st.wnd);
        SetTimer(st.wnd, T_CARET, 530, None);
    }
    log!("emoji: Visualizador de Caracteres aberto");
}
pub fn aberto() -> bool {
    g().visivel
}
fn fechar() {
    let st = g();
    st.visivel = false;
    unsafe {
        let _ = KillTimer(st.wnd, T_CARET);
        if !st.shadow.0.is_null() {
            let _ = ShowWindow(st.shadow, SW_HIDE);
        }
    }
    st.fechando_em = anim::now();
    ui::frame_clock(st.wnd, WM_EM_FRAME, true);
}
fn some_ja() {
    let st = g();
    st.fechando_em = 0.0;
    unsafe {
        let _ = ShowWindow(st.wnd, SW_HIDE);
        let _ = ShowWindow(st.back, SW_HIDE);
    }
    ui::frame_clock(st.wnd, WM_EM_FRAME, false);
}
/// digita o escolhido no app de antes (a frente volta para ele; as teclas vão numa thread). O painel continua aberto,
/// como o painel de emojis do Windows, para pôr vários seguidos; Esc ou clicar fora fecha
fn escolhe(i: usize) {
    let st = g();
    let e = &EMOJIS[i];
    let t = com_tom(e.0, e.3, st.tom);
    st.recentes.retain(|r| *r != t);
    st.recentes.insert(0, t.clone());
    st.recentes.truncate(MAX_RECENTES);
    grava_recentes(&st.recentes);
    let alvo = st.alvo;
    if alvo.0.is_null() || !unsafe { IsWindow(alvo) }.as_bool() {
        return;
    }
    st.inserindo = true;
    shell::traz_pra_frente(alvo);
    let a = alvo.0 as isize;
    let w_ = st.wnd.0 as isize;
    std::thread::spawn(move || {
        // espera a frente voltar para o app (o texto iria para o painel)
        for _ in 0..20 {
            if unsafe { GetForegroundWindow() }.0 as isize == a {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
        crate::substituir::digita_texto(&t);
        // só depois de digitar o painel pega a frente de novo (antes disso o texto cairia nele)
        std::thread::sleep(std::time::Duration::from_millis(60));
        shell::na_interface(Box::new(move || {
            let st = g();
            st.inserindo = false;
            if st.visivel {
                let h = HWND(w_ as *mut _);
                shell::traz_pra_frente(h);
                unsafe {
                    let _ = SetFocus(h);
                }
                paint();
            }
        }));
    });
}
fn escolhe_tom() {
    let st = g();
    let nomes = ["Padrão", "Claro", "Médio-Claro", "Médio", "Médio-Escuro", "Escuro"];
    let items: Vec<ctxmenu::Item> = nomes.iter().enumerate().map(|(i, n)| ctxmenu::Item::new(format!("{}  {}", com_tom("✋", true, i), tr(n)), i as i32 + 1).checked(i == st.tom)).collect();
    let k = sc();
    let r = tom_rect();
    let mut tl = POINT { x: (r.left * k) as i32, y: (r.top * k) as i32 };
    let mut brp = POINT { x: (r.right * k) as i32 + 120, y: (r.bottom * k) as i32 };
    unsafe {
        let _ = ClientToScreen(st.wnd, &mut tl);
        let _ = ClientToScreen(st.wnd, &mut brp);
    }
    let wnd = st.wnd;
    let c = ctxmenu::show_dropdown(wnd, RECT { left: tl.x - 120, top: tl.y, right: brp.x - 120, bottom: brp.y }, &items, ui::dark());
    if c > 0 {
        g().tom = (c - 1) as usize;
        shell::set_setting("emoji_tom", &(c - 1).to_string());
    }
    shell::traz_pra_frente(wnd);
    paint();
}
fn hit_cel(x: f32, y: f32) -> i32 {
    let st = g();
    let x0 = (W - COLS as f32 * CEL) / 2.0;
    if x < x0 || x >= x0 + COLS as f32 * CEL || y < GRADE_Y {
        return -1;
    }
    let l = ((y - GRADE_Y) / CEL) as usize;
    if l >= linhas_vis() {
        return -1;
    }
    let k = l * COLS + ((x - x0) / CEL) as usize;
    if st.rol * COLS + k < st.vis.len() {
        k as i32
    } else {
        -1
    }
}
fn hit_cat(x: f32, y: f32) -> i32 {
    (0..CATS.len()).find(|&i| in_rect(&cat_rect(i), x, y)).map(|i| i as i32).unwrap_or(-1)
}
fn rola(d: i32) {
    let st = g();
    let total = st.vis.len().div_ceil(COLS);
    let max = total.saturating_sub(linhas_vis());
    st.rol = (st.rol as i32 + d).clamp(0, max as i32) as usize;
    paint();
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    let st = g();
    match m {
        WM_EM_FRAME if st.fechando_em > 0.0 && !st.visivel => {
            ui::frame_ack(h, WM_EM_FRAME);
            let mo = anim::panel_out(anim::now() - st.fechando_em);
            let k = sc();
            ui::gpu_motion(&st.s, mo.scale, W * k / 2.0, 0.0, mo.fade);
            if st.glass {
                backdrop::fade(st.back, mo.fade, mo.scale, W * k / 2.0, 0.0);
            }
            if mo.done {
                some_ja();
            }
            LRESULT(0)
        }
        WM_EM_FRAME => {
            ui::frame_ack(h, WM_EM_FRAME);
            if st.visivel {
                paint();
            }
            if !st.visivel || anim::panel_in(anim::now() - st.open_at).done {
                ui::frame_clock(h, WM_EM_FRAME, false);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if w_.0 == T_CARET && st.visivel {
                st.caret_on = !st.caret_on;
                paint();
            } else if w_.0 == T_FORA {
                let _ = KillTimer(h, T_FORA);
                let fg = GetForegroundWindow();
                if st.visivel && !st.inserindo && fg != h && fg != st.back && fg != st.shadow && !ctxmenu::is_open() {
                    fechar(); // clicou em outro lugar (incluindo a mesa), como o popover do Mac
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if loword(w_.0) == WA_INACTIVE && st.visivel {
                SetTimer(h, T_FORA, 150, None);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = VIRTUAL_KEY(w_.0 as u16);
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            match vk {
                VK_ESCAPE => {
                    if st.busca.is_empty() {
                        fechar();
                    } else {
                        st.busca.set_text("", false);
                        refaz();
                        paint();
                    }
                }
                VK_RETURN => {
                    let k = if st.hover >= 0 { st.hover as usize } else { 0 };
                    if let Some(&i) = st.vis.get(st.rol * COLS + k) {
                        escolhe(i);
                    }
                }
                VK_DOWN => rola(1),
                VK_UP => rola(-1),
                VK_NEXT => rola(linhas_vis() as i32),
                VK_PRIOR => rola(-(linhas_vis() as i32)),
                _ => {
                    let antes = st.busca.text.clone();
                    st.busca.on_key(vk.0, shift, ctrl);
                    if st.busca.text != antes {
                        refaz();
                    }
                    st.caret_on = true;
                    paint();
                }
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let c = w_.0 as u16;
            if c >= 32 && c != 127 {
                st.busca.on_char(c);
                st.caret_on = true;
                refaz();
                paint();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let d = (w_.0 >> 16) as u16 as i16;
            rola(if d > 0 { -2 } else { 2 });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let k = sc();
            let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            let (hc, hk, ht) = (hit_cel(x, y), hit_cat(x, y), in_rect(&tom_rect(), x, y));
            if hc != st.hover || hk != st.hover_cat || ht != st.hover_tom {
                st.hover = hc;
                st.hover_cat = hk;
                st.hover_tom = ht;
                paint();
            }
            let mut te = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut te);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            st.hover_cat = -1;
            st.hover_tom = false;
            paint();
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let k = sc();
            let (x, y) = (get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k);
            let c = hit_cel(x, y);
            if c >= 0 {
                if let Some(&i) = st.vis.get(st.rol * COLS + c as usize) {
                    escolhe(i);
                }
                return LRESULT(0);
            }
            let kc = hit_cat(x, y);
            if kc >= 0 {
                st.cat = kc as usize;
                st.busca.set_text("", false);
                refaz();
                paint();
                return LRESULT(0);
            }
            if in_rect(&tom_rect(), x, y) {
                escolhe_tom();
                return LRESULT(0);
            }
            if in_rect(&busca_rect(), x, y) {
                let tfb = fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL);
                st.busca.click(ui::dw(), &tfb, pt(x, y), false);
                paint();
                return LRESULT(0);
            }
            let _ = ReleaseCapture();
            let _ = SendMessageW(h, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), l);
            LRESULT(0)
        }
        WM_MOVE => {
            if st.visivel {
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let _ = SetWindowPos(st.back, h, r.left, r.top, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                if !st.shadow.0.is_null() {
                    let m_ = (SOMBRA_MARGEM * sc()) as i32;
                    let _ = SetWindowPos(st.shadow, st.back, r.left - m_, r.top - m_, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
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

#[cfg(test)]
mod testes {
    use super::*;
    #[test]
    fn tom_e_busca() {
        assert_eq!(com_tom("👍", true, 3), "👍\u{1F3FD}");
        assert_eq!(com_tom("☝\u{FE0F}", true, 1), "☝\u{1F3FB}");
        assert_eq!(com_tom("😀", false, 2), "😀");
        assert!(!filtra("thumbs up", 1, &[]).is_empty());
        assert!(filtra("", 8, &[]).iter().all(|&i| EMOJIS[i].2 == 8));
        assert_eq!(filtra("", 0, &["👍\u{1F3FD}".into()]).len(), 1);
    }
}
