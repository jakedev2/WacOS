//! main.cpp: abas, a barra "Buscar: Este Computador | “Pasta”", a barra da Lixeira e o "Ir para a Pasta" (Ctrl+Shift+G).
#![allow(dead_code)]

use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Storage::FileSystem::*;
use comum::windows::Win32::System::Diagnostics::Debug::MessageBeep;
use comum::windows::Win32::UI::Shell::FOLDERID_Profile;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::Win32::Foundation::*;
use comum::*;

use crate::base::*;
use crate::desenho::*;
use crate::estado::*;
use crate::pasta::*;
use crate::vistas::*;

// ---- abas
fn tab_title(i: usize) -> String {
    if i == s().cur_tab {
        return current_title();
    }
    let t = &s().tabs[i];
    if t.tag_view >= 0 {
        virtual_name(t.tag_view)
    } else {
        display_name(&t.folder)
    }
}
pub fn save_cur_tab() {
    let c = s().cur_tab;
    let can_cache = !s().searching && s().tag_view < 0 && !s().loading && !s().folder.is_empty();
    let t = TabState {
        folder: if s().searching { s().search_home.clone() } else { s().folder.clone() },
        tag_view: if s().searching && s().search_home.is_empty() {
            VIEW_COMPUTER
        } else {
            s().tag_view
        },
        back: s().back.clone(),
        fwd: s().fwd.clone(),
        view: s().view,
        scroll: s().scroll,
        col_trail: s().col_trail.clone(),
        col_offset: s().col_offset,
        sel: selected_paths(),
        all: if can_cache { s().all.clone() } else { Vec::new() },
        items: if can_cache { s().items.clone() } else { Vec::new() },
        cached_show_hidden: s().show_hidden,
        cached_sort_col: s().sort_col,
        cached_sort_asc: s().sort_asc,
        cached_group_by: s().group_by,
        has_cache: can_cache,
    };
    s().tabs[c] = t;
}
fn load_tab(i: usize) {
    s().cur_tab = i;
    let t = s().tabs[i].clone();
    if s().rename_idx >= 0 {
        end_rename(true);
    }
    s().ql = false;
    s().view = t.view;
    if t.tag_view < 0 && t.has_cache && !t.folder.is_empty() && t.cached_show_hidden == s().show_hidden {
        crate::listing::cancel();
        crate::listing::cancel_tag_view();
        crate::busca::bump_search_gen();
        s().tag_view = -1;
        s().searching = false;
        s().search_busy = false;
        s().loading = false;
        s().folder = t.folder.clone();
        s().col_trail = t.col_trail;
        s().back = t.back;
        s().fwd = t.fwd;
        s().search.set_text("", false);
        s().search_focus = false;
        clear_child();
        s().gallery_x = 0.0;
        s().drag = Drag::None;
        s().press_item = -1;
        s().slow_rename_idx = -1;
        s().drop_hi = -1;
        s().cf_hits.clear();
        s().all = t.all;
        s().items = t.items;
        apply_folder_group();
        if t.cached_sort_col != s().sort_col || t.cached_sort_asc != s().sort_asc || t.cached_group_by != s().group_by {
            apply_filter();
        } else {
            s().rows_dirty = true;
        }
        s().gen += 1;
        crate::thumbs::set_generation(s().gen);
        if s().images.len() > 512 {
            release_images();
        }
        s().scroll = t.scroll.min(max_scroll());
        s().scroll_target = s().scroll;
        for e in s().items.iter_mut() {
            e.sel = t.sel.iter().any(|p| same_path(p, &e.path));
        }
        if let Some(k) = s().items.iter().position(|e| e.sel) {
            s().focus = k as i32;
            s().anchor = k as i32;
        } else {
            s().focus = -1;
            s().anchor = -1;
        }
        watch_folder();
        crate::set_title();
        crate::invalidate();
        reload_silent();
        return;
    }
    if t.tag_view >= 0 {
        navigate_tag(t.tag_view);
    } else {
        s().col_trail = t.col_trail.clone();
        navigate(&t.folder, false, "", true);
    }
    s().col_offset = t.col_offset;
    s().back = t.back;
    s().fwd = t.fwd;
    s().rows_dirty = true;
    if s().loading {
        s().pending_scroll = Some(t.scroll);
        s().pending_sel = t.sel;
    } else {
        s().scroll = t.scroll.min(max_scroll());
        s().scroll_target = s().scroll;
        for e in s().items.iter_mut() {
            e.sel = t.sel.iter().any(|p| same_path(p, &e.path));
        }
        if let Some(k) = s().items.iter().position(|e| e.sel) {
            s().focus = k as i32;
            s().anchor = k as i32;
        }
    }
    crate::invalidate();
}
pub fn new_tab(folder: &str) {
    save_cur_tab();
    let t = TabState { folder: folder.into(), tag_view: -1, view: s().view, ..Default::default() };
    let at = s().cur_tab + 1;
    s().tabs.insert(at, t);
    s().back.clear();
    s().fwd.clear();
    s().cur_tab = at;
    s().col_trail.clear();
    navigate(folder, false, "", false);
    s().back.clear();
    s().fwd.clear();
    crate::invalidate();
}
pub fn close_tab(i: usize) {
    if s().tabs.len() <= 1 {
        unsafe {
            let _ = PostMessageW(s().hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return;
    }
    if i != s().cur_tab {
        save_cur_tab();
    }
    s().tabs.remove(i);
    if i == s().cur_tab {
        load_tab(i.min(s().tabs.len() - 1));
    } else {
        if i < s().cur_tab {
            s().cur_tab -= 1;
        }
        crate::invalidate();
    }
}
pub fn switch_tab(i: usize) {
    if i == s().cur_tab || i >= s().tabs.len() {
        return;
    }
    save_cur_tab();
    load_tab(i);
}
/// abas de largura igual e o botão "+" na ponta direita
fn tab_rect(i: usize) -> RectF {
    let (w_, _) = client_dip();
    let tw = (w_ - s().lay.sidebar_w - 34.0) / s().tabs.len() as f32;
    let x = s().lay.sidebar_w + i as f32 * tw;
    rf(x, s().lay.toolbar_h, x + tw, s().lay.toolbar_h + TAB_H)
}
fn tab_close_rect(i: usize) -> RectF {
    let r = tab_rect(i);
    rf(r.left + 8.0, r.top + 7.0, r.left + 24.0, r.top + 23.0)
}
fn tab_plus_rect() -> RectF {
    let (w_, _) = client_dip();
    rf(w_ - 34.0, s().lay.toolbar_h, w_, s().lay.toolbar_h + TAB_H)
}
pub fn hit_tab(p: Ponto) -> i32 {
    if tab_bar_h() == 0.0 || p.y < s().lay.toolbar_h || p.y >= s().lay.toolbar_h + TAB_H {
        return -1;
    }
    (0..s().tabs.len()).find(|&i| inr(&tab_rect(i), p)).map(|i| i as i32).unwrap_or(-1)
}
pub unsafe fn draw_tab_bar(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    if tab_bar_h() == 0.0 {
        return;
    }
    let (w_, _) = client_dip();
    let bar = rf(s().lay.sidebar_w, s().lay.toolbar_h, w_, s().lay.toolbar_h + TAB_H);
    let dark = s().dark;
    b.SetColor(&if dark { col(0.10, 0.10, 0.11, 1.0) } else { col(0.88, 0.88, 0.89, 1.0) }); // abas de fundo mais escuras
    rt.FillRectangle(&bar, b);
    let bb = br(b);
    let tf = s().f.ql_button.clone();
    for i in 0..s().tabs.len() {
        let r = tab_rect(i);
        let cur = i == s().cur_tab;
        if cur {
            b.SetColor(&pal.bar);
            rt.FillRectangle(&r, b);
        } else if i as i32 == s().hover_tab {
            b.SetColor(&pal.hover);
            rt.FillRectangle(&r, b);
        }
        if i > 0 && !cur && i - 1 != s().cur_tab {
            b.SetColor(&pal.line); // divisória entre abas de fundo
            rt.DrawLine(pt(r.left + 0.5, r.top + 7.0), pt(r.left + 0.5, r.bottom - 7.0), b, 1.0, None);
        }
        b.SetColor(&if cur { pal.text } else { pal.text2 });
        text(rt, &tab_title(i), &tf, rf(r.left + 28.0, r.top, r.right - 28.0, r.bottom), &bb);
        if i as i32 == s().hover_tab {
            let c = tab_close_rect(i); // ✕ ao passar o mouse
            let (cx, cy) = ((c.left + c.right) / 2.0, (c.top + c.bottom) / 2.0);
            b.SetColor(&pal.text2);
            strokes(rt, &bb, &[(pt(cx - 3.5, cy - 3.5), pt(cx + 3.5, cy + 3.5)), (pt(cx - 3.5, cy + 3.5), pt(cx + 3.5, cy - 3.5))], 1.3);
        }
    }
    let pr = tab_plus_rect();
    let (cx, cy) = ((pr.left + pr.right) / 2.0, (pr.top + pr.bottom) / 2.0);
    b.SetColor(&pal.text2);
    strokes(rt, &bb, &[(pt(cx - 5.0, cy), pt(cx + 5.0, cy)), (pt(cx, cy - 5.0), pt(cx, cy + 5.0))], 1.4);
    b.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.6) } else { col(0.0, 0.0, 0.0, 0.12) });
    rt.DrawLine(pt(s().lay.sidebar_w, bar.bottom - 0.5), pt(w_, bar.bottom - 0.5), b, 1.0, None);
}
/// clique na barra de abas: true se consumido
pub fn tab_click(p: Ponto, middle: bool) -> bool {
    if tab_bar_h() == 0.0 || p.x < s().lay.sidebar_w || p.y < s().lay.toolbar_h || p.y >= s().lay.toolbar_h + TAB_H {
        return false;
    }
    if inr(&tab_plus_rect(), p) {
        if !middle {
            let f = if s().folder.is_empty() { known_folder(&FOLDERID_Profile) } else { s().folder.clone() };
            new_tab(&f);
        }
        return true;
    }
    let i = hit_tab(p);
    if i < 0 {
        return true;
    }
    if middle || inr(&tab_close_rect(i as usize), p) {
        close_tab(i as usize);
    } else {
        switch_tab(i as usize);
    }
    true
}
// ---- busca e Lixeira
fn scope_btn_rect(k: i32) -> RectF {
    let y = s().lay.toolbar_h + tab_bar_h();
    let x = s().lay.sidebar_w + 62.0;
    let w0 = 122.0;
    let home = format!("{}{}{}", tr("“"), display_name(&s().search_home), tr("”"));
    let w1 = 220f32.min(26.0 + 7.0 * home.chars().count() as f32);
    if k == 0 {
        rf(x, y + 4.0, x + w0, y + SCOPE_H - 4.0)
    } else {
        rf(x + w0 + 6.0, y + 4.0, x + w0 + 6.0 + w1, y + SCOPE_H - 4.0)
    }
}
pub fn trash_empty_rect() -> RectF {
    let (w_, _) = client_dip();
    let y = s().lay.toolbar_h + tab_bar_h() + scope_bar_h();
    rf(w_ - 16.0 - 82.0, y + 8.0, w_ - 16.0, y + TRASH_BAR_H - 8.0)
}
pub unsafe fn draw_trash_bar(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    if s().tag_view != VIEW_TRASH {
        return;
    }
    let (w_, _) = client_dip();
    let y = s().lay.toolbar_h + tab_bar_h() + scope_bar_h();
    let sw = s().lay.sidebar_w;
    let dark = s().dark;
    b.SetColor(&pal.bar);
    rt.FillRectangle(&rf(sw, y, w_, y + TRASH_BAR_H), b);
    b.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.6) } else { col(0.0, 0.0, 0.0, 0.12) });
    rt.DrawLine(pt(sw, y + TRASH_BAR_H - 0.5), pt(w_, y + TRASH_BAR_H - 0.5), b, 1.0, None);
    let bb = br(b);
    b.SetColor(&pal.text);
    text(rt, &tr("Lixeira"), &s().f.side.clone(), rf(sw + 16.0, y, sw + 200.0, y + TRASH_BAR_H), &bb); // à esquerda, como no Mac
    let r = trash_empty_rect();
    let any = !s().all.is_empty();
    let pr = s().trash_press;
    fill_rr(rt, b, r, 6.0, if dark { col(1.0, 1.0, 1.0, if pr { 0.26 } else { 0.16 }) } else { col(0.0, 0.0, 0.0, if pr { 0.14 } else { 0.07 }) });
    b.SetColor(&if any { pal.text } else { pal.text2 });
    text(rt, &tr("Esvaziar"), &s().f.ql_button.clone(), r, &bb);
}
pub unsafe fn draw_scope_bar(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    if !s().searching {
        return;
    }
    let (w_, _) = client_dip();
    let y = s().lay.toolbar_h + tab_bar_h();
    let sw = s().lay.sidebar_w;
    let bar = rf(sw, y, w_, y + SCOPE_H);
    b.SetColor(&pal.bar);
    rt.FillRectangle(&bar, b);
    let bb = br(b);
    let tf = s().f.ql_button.clone();
    b.SetColor(&pal.text2);
    text(rt, &tr("Buscar:"), &tf, rf(sw + 14.0, y, sw + 62.0, y + SCOPE_H), &bb);
    let labels = [tr("Este Computador"), format!("{}{}{}", tr("“"), display_name(&s().search_home), tr("”"))];
    let scopes = if s().search_home.is_empty() { 1 } else { 2 };
    for k in 0..scopes {
        let r = scope_btn_rect(k);
        let on = s().search_scope == k;
        if on {
            fill_rr(rt, b, r, 5.0, if s().dark { col(1.0, 1.0, 1.0, 0.16) } else { col(0.0, 0.0, 0.0, 0.10) });
        }
        b.SetColor(&if on { pal.text } else { pal.text2 });
        text(rt, &labels[k as usize], &tf, rf(r.left + 10.0, r.top, r.right - 8.0, r.bottom), &bb);
    }
    b.SetColor(&if s().dark { col(0.0, 0.0, 0.0, 0.6) } else { col(0.0, 0.0, 0.0, 0.12) });
    rt.DrawLine(pt(sw, bar.bottom - 0.5), pt(w_, bar.bottom - 0.5), b, 1.0, None);
}
pub fn scope_click(p: Ponto) -> bool {
    if !s().searching {
        return false;
    }
    let y = s().lay.toolbar_h + tab_bar_h();
    if p.x < s().lay.sidebar_w || p.y < y || p.y >= y + SCOPE_H {
        return false;
    }
    for k in 0..2 {
        if inr(&scope_btn_rect(k), p) && k != s().search_scope && (k == 0 || !s().search_home.is_empty()) {
            s().search_scope = k;
            crate::busca::run_search();
        }
    }
    true
}
// ---- Ir para a Pasta
// O Explorador enumera as pastas compartilhadas de um servidor sem nome de compartilhamento.
fn servidor_unc(caminho: &str) -> bool {
    let Some(host) = caminho.strip_prefix(r"\\") else { return false };
    !host.is_empty() && !matches!(host, "." | "..")
        && !host.contains(['\\', '/', ':', '"', '?', '*', '<', '>', '|'])
}

fn caminho_smb(t: &str) -> String {
    if t.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("smb://")) {
        format!(r"\\{}", &t[6..])
    } else {
        t.to_string()
    }
}

#[test]
fn rede_finder() {
    assert!(servidor_unc(&caminho_smb("SMB://nas")));
    assert!(servidor_unc(r"\\server.local"));
    assert_eq!(caminho_smb("smb://nas/docs"), r"\\nas/docs");
    for caminho in [r"\\nas\docs", r"\\", r"\\.", r"\\?", r"C:\docs", "日本語"] {
        assert!(!servidor_unc(caminho));
        assert_eq!(caminho_smb(caminho), caminho);
    }
}

pub fn go_expand(t: &str) -> String {
    let mut t = caminho_smb(t);
    if let Some(rest) = t.strip_prefix('~') {
        t = format!("{}{rest}", std::env::var("USERPROFILE").unwrap_or_default());
    }
    t = t.replace('/', "\\");
    let src = wz(&t);
    let mut buf = vec![0u16; 2048];
    let n = unsafe { comum::windows::Win32::System::Environment::ExpandEnvironmentStringsW(pc(&src), Some(&mut buf)) };
    if n > 0 {
        t = from_w(&buf);
    }
    t
}
pub fn go_refresh() {
    s().go_sugg.clear();
    s().go_sel = 0;
    let full = go_expand(&s().go.string());
    // Não faça consultas de rede síncronas a cada tecla.
    if full.is_empty() || full.starts_with(r"\\") {
        return;
    }
    let (mut dir, pre) = match full.rfind('\\') {
        Some(c) => (full[..=c].to_string(), full[c + 1..].to_lowercase()),
        None => (full.clone(), String::new()),
    };
    if dir.len() == 2 && dir.ends_with(':') {
        dir.push('\\');
    }
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    for e in rd.flatten() {
        if s().go_sugg.len() >= 6 {
            break;
        }
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(md) = e.metadata() else { continue };
        use std::os::windows::fs::MetadataExt;
        if !md.is_dir() || name.starts_with('.') || md.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 != 0 {
            continue;
        }
        if !name.to_lowercase().starts_with(&pre) {
            continue;
        }
        s().go_sugg.push(format!("{dir}{name}"));
    }
}
pub fn go_open(on: bool) {
    s().go_open = on;
    if on {
        let mut dir = s().folder.clone();
        if dir.len() > 1 && !dir.ends_with('\\') {
            dir.push('\\');
        }
        s().go.set_text(dir.as_str(), false);
        go_refresh();
        s().caret_on = true;
        crate::set_timer(crate::T_CARET, 530);
    }
    crate::invalidate();
}
/// PR #332: o nosso Terminal na pasta `dir` (cmd = Prompt de Comando, senão PowerShell); sem ele, o cmd ou o PowerShell
/// do Windows. A barra no fim é dobrada para o argumento entre aspas manter a aspa final ("C:\\").
fn open_terminal_here(dir: &str, cmd: bool) {
    let dir = if dir.is_empty() { std::env::var("USERPROFILE").unwrap_or_default() } else { dir.to_string() };
    let term = exe_dir().join("WacOSTerminal.exe");
    let mut arg = dir.clone();
    if arg.len() > 1 && arg.ends_with('\\') {
        arg.push('\\');
    }
    if term.exists() {
        shell_open(&term.to_string_lossy(), Some(&format!("{}--pasta \"{arg}\"", if cmd { "--cmd " } else { "" })));
    } else {
        use comum::windows::Win32::UI::Shell::ShellExecuteW;
        let d = wz(&dir);
        let (f, a) = if cmd { (wz("cmd.exe"), None) } else { (wz("powershell.exe"), Some(wz("-NoExit"))) };
        unsafe {
            ShellExecuteW(None, comum::windows::core::w!("open"), pc(&f), a.as_ref().map(|v| pc(v)).unwrap_or(comum::windows::core::PCWSTR::null()), pc(&d), SW_SHOWNORMAL);
        }
    }
}
fn go_accept() {
    {
        // PR #332: digitar cmd, powershell, pwsh ou wt (como na barra do Explorador) abre o terminal na pasta atual
        let t = s().go.string().trim().to_lowercase();
        let cmd = t == "cmd" || t == "cmd.exe";
        let ps = ["powershell", "powershell.exe", "pwsh", "pwsh.exe", "wt", "wt.exe"].contains(&t.as_str());
        if cmd || ps {
            go_open(false);
            let f = s().folder.clone();
            open_terminal_here(&f, cmd);
            return;
        }
    }
    let sel = s().go_sel;
    let mut target = if sel >= 0 && (sel as usize) < s().go_sugg.len() { s().go_sugg[sel as usize].clone() } else { go_expand(&s().go.string()) };
    while target.chars().count() > 3 && target.ends_with('\\') {
        target.pop();
    }
    if servidor_unc(&target) {
        if shell_open("explorer.exe", Some(&format!("\"{target}\""))) {
            go_open(false);
        }
        return;
    }
    let p = std::path::Path::new(&target);
    if !p.exists() {
        unsafe {
            let _ = MessageBeep(MB_ICONWARNING);
        }
        return;
    }
    go_open(false);
    if p.is_dir() {
        navigate(&target, true, "", false);
    } else {
        let k = target.rfind('\\').unwrap_or(0);
        navigate(&target[..k], true, &target[k + 1..], false);
    }
}
fn go_rect() -> RectF {
    let (w_, _) = client_dip();
    let gw = 460f32.min(w_ - 20.0);
    let x = (w_ - gw) / 2.0;
    rf(x, 8.0, x + gw, 8.0 + 183.0)
}
pub fn go_key(vk: u16, shift: bool, ctrl: bool) -> bool {
    if !s().go_open {
        return false;
    }
    match vk {
        0x1B => go_open(false),
        0x0D => go_accept(),
        0x28 => {
            if !s().go_sugg.is_empty() {
                s().go_sel = (s().go_sel + 1).min(s().go_sugg.len() as i32 - 1);
            }
            crate::invalidate();
        }
        0x26 => {
            s().go_sel = (s().go_sel - 1).max(0);
            crate::invalidate();
        }
        0x09 if s().go_sel >= 0 && (s().go_sel as usize) < s().go_sugg.len() => {
            // completa com a escolhida
            let t = format!("{}\\", s().go_sugg[s().go_sel as usize]);
            s().go.set_text(&t, false);
            let n = t.encode_utf16().count() as i32;
            s().go.select(n, n);
            go_refresh();
            crate::invalidate();
        }
        _ => {
            if s().go.on_key(vk, shift, ctrl) {
                go_refresh();
                crate::invalidate();
            }
        }
    }
    true // com o painel aberto, as teclas não vão para a lista de arquivos
}
pub fn go_char(c: u16) {
    s().go.on_char(c);
    go_refresh();
    crate::invalidate();
}
pub fn go_click(p: Ponto) -> bool {
    if !s().go_open {
        return false;
    }
    let r = go_rect();
    if !inr(&r, p) || (p.y < r.top + 34.0 && p.x > r.right - 40.0) {
        go_open(false); // fora ou no ×
        return true;
    }
    let y0 = r.top + 68.0;
    let i = ((p.y - y0) / 22.0).floor() as i32;
    if p.y >= y0 && i >= 0 && (i as usize) < s().go_sugg.len() {
        s().go_sel = i;
        go_accept();
    }
    true
}
pub unsafe fn draw_go_to(rt: &ID2D1RenderTarget, pal: &Palette, b: &ID2D1SolidColorBrush) {
    if !s().go_open {
        return;
    }
    let r = go_rect();
    let dark = s().dark;
    for k in (1..=4).rev() {
        let k = k as f32; // sombra
        fill_rr(rt, b, rf(r.left - k * 1.5, r.top - k + 4.0, r.right + k * 1.5, r.bottom + k * 2.5), 16.0 + k, col(0.0, 0.0, 0.0, if dark { 0.10 } else { 0.05 }));
    }
    fill_rr(rt, b, r, 16.0, if dark { col(0.17, 0.17, 0.18, 1.0) } else { col(0.98, 0.98, 0.98, 1.0) });
    stroke_rr(rt, b, inflate(r, -0.5), 15.5, if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.10) }, 1.0);
    // campo
    let fr = rf(r.left + 16.0, r.top, r.right - 44.0, r.top + 34.0);
    let bb = br(b);
    let tff = s().f.go_field.clone();
    if s().go.is_empty() {
        b.SetColor(&pal.text2);
        text(rt, &tr("Digite um caminho"), &tff, fr, &bb);
    }
    if let (Ok(sel), Ok(txt)) = (rt.CreateSolidColorBrush(&col(pal.accent.r, pal.accent.g, pal.accent.b, 0.30), None), rt.CreateSolidColorBrush(&pal.text, None)) {
        let (sb, tb): (ID2D1Brush, ID2D1Brush) = (br(&sel), br(&txt));
        let caret = s().caret_on;
        s().go.draw(rt, app2d::dw(), &tff, fr, &tb, &sb, &tb, caret, false);
    }
    let xc = pt(r.right - 24.0, r.top + 17.0); // × cinza
    b.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.45) });
    rt.FillEllipse(&ell(xc, 7.5, 7.5), b);
    b.SetColor(&if dark { col(0.17, 0.17, 0.18, 1.0) } else { col(1.0, 1.0, 1.0, 1.0) });
    strokes(rt, &bb, &[(pt(xc.x - 3.0, xc.y - 3.0), pt(xc.x + 3.0, xc.y + 3.0)), (pt(xc.x - 3.0, xc.y + 3.0), pt(xc.x + 3.0, xc.y - 3.0))], 1.5);
    b.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.10) });
    rt.FillRectangle(&rf(r.left, r.top + 34.0, r.right, r.top + 35.0), b);
    if s().go_sugg.is_empty() {
        return;
    }
    b.SetColor(&pal.text2);
    text(rt, &tr("Ir para:"), &s().f.go_head.clone(), rf(r.left + 18.0, r.top + 46.0, r.right - 18.0, r.top + 66.0), &bb);
    let typed = go_expand(&s().go.string());
    let pre_len = typed.rfind('\\').map(|c| typed[c + 1..].chars().count()).unwrap_or(0);
    let (tfr, tfb) = (s().f.go_row.clone(), s().f.go_row_b.clone());
    for (i, p) in s().go_sugg.clone().iter().enumerate() {
        let y = r.top + 68.0 + i as f32 * 22.0;
        if y + 22.0 > r.bottom - 4.0 {
            break;
        }
        let on = i as i32 == s().go_sel;
        if on {
            fill_rr(rt, b, rf(r.left + 10.0, y, r.right - 10.0, y + 22.0), 11.0, pal.accent);
        }
        // as três últimas partes do caminho, separadas por "›"; a parte digitada do nome em negrito
        let mut parts: Vec<&str> = p.split('\\').filter(|x| !x.is_empty()).collect();
        if parts.len() > 3 {
            parts.drain(..parts.len() - 3);
        }
        let mut x = r.left + 18.0;
        let c = if on { col(1.0, 1.0, 1.0, 1.0) } else { pal.text };
        let draw = |t: &str, tf: &IDWriteTextFormat, x: &mut f32| {
            let w16 = w(t);
            if let Ok(lay) = app2d::dw().CreateTextLayout(&w16, tf, 1000.0, 22.0) {
                let mut m = DWRITE_TEXT_METRICS::default();
                let _ = lay.GetMetrics(&mut m);
                b.SetColor(&c);
                rt.DrawTextLayout(pt(*x, y), &lay, b, D2D1_DRAW_TEXT_OPTIONS_NONE);
                *x += m.widthIncludingTrailingWhitespace;
            }
        };
        for (k, part) in parts.iter().enumerate() {
            let last = k + 1 == parts.len();
            let n = part.chars().count();
            if last && pre_len > 0 && pre_len <= n {
                let cut: usize = part.char_indices().nth(pre_len).map(|(i, _)| i).unwrap_or(part.len());
                draw(&part[..cut], &tfb, &mut x);
                draw(&part[cut..], &tfr, &mut x);
            } else {
                draw(part, &tfr, &mut x);
            }
            if !last {
                x += 6.0;
                draw("›", &tfr, &mut x);
                x += 6.0;
            }
        }
    }
}
