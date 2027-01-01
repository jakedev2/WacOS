//! main.cpp (2ª parte): botões da barra de ferramentas, seleção, leitura da pasta, navegação e a Lixeira.
#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::COPYDATASTRUCT;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Shell::Common::*;
use comum::windows::Win32::UI::Shell::PropertiesSystem::*;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::base::*;
use crate::estado::*;
use crate::{tags, thumbs};

pub const TB_BACK: usize = 0;
pub const TB_FWD: usize = 1;
pub const TB_V_ICONS: usize = 2;
pub const TB_V_LIST: usize = 3;
pub const TB_V_COLS: usize = 4;
pub const TB_V_GALLERY: usize = 5;
pub const TB_GROUP: usize = 6;
pub const TB_SHARE: usize = 7;
pub const TB_TRASH: usize = 8;
pub const TB_TAG: usize = 9;
pub const TB_ACTION: usize = 10;
pub const TB_SEARCH: usize = 11;
pub const TB_COUNT: usize = 12;

/// Leopard: o campo de busca fica sempre aberto
pub fn search_expanded() -> bool {
    s().search_focus || !s().search.is_empty() || (!s().tahoe && crate::leopard_theme())
}
/// macOS 27 Golden Gate: os quatro modos de visualização voltam a ficar abertos numa cápsula (se couber)
pub fn wide_toolbar() -> bool {
    let w_ = client_dip().0 - s().lay.sidebar_w;
    if crate::golden() {
        w_ >= 560.0
    } else {
        !s().tahoe && w_ >= 650.0
    }
}
const Z: RectF = RectF { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };
/// janela estreita (como o Finder do macOS, que manda os botões que não cabem para o »): Compartilhar e Etiquetas
/// somem da barra para o título não ficar por baixo dos botões
pub fn barra_compacta() -> bool {
    client_dip().0 - reserva_luzes() - s().lay.sidebar_w < 560.0
}
/// semaforos_direita=1: largura (pt) que a barra deixa livre na ponta direita para os três botões da janela
pub fn reserva_luzes() -> f32 {
    if !semaforo::direita() {
        return 0.0;
    }
    semaforo::faixa_botoes(x0_luzes(), 23.0, 7.0) + 4.0
}
/// centro do primeiro botão (pt, da borda esquerda): o mesmo do projeto, 26 no macOS 27
fn x0_luzes() -> f32 {
    if s().tahoe_lay {
        26.0
    } else {
        23.0
    }
}
pub fn tool_rect(k: usize) -> RectF {
    let (sw, _) = client_dip();
    let sw = sw - reserva_luzes();
    let cy = s().lay.tool_cy;
    let h = lay::BTN / 2.0;
    let sbw = s().lay.sidebar_w;
    if !s().tahoe && crate::leopard_theme() {
        // Leopard (Finder do 10.5): ◀ ▶ na ponta esquerda, os quatro modos no meio, o olho do Quick Look e a
        // engrenagem ▾ depois deles e o campo de busca na direita. Compartilhar e Etiquetas não existiam.
        let hh = 11.0;
        match k {
            TB_BACK => return rf(10.0, cy - hh, 37.0, cy + hh),
            TB_FWD => return rf(37.0, cy - hh, 64.0, cy + hh),
            TB_SEARCH => return rf(sw - 12.0 - 200f32.min(sw * 0.22), cy - 10.0, sw - 12.0, cy + 10.0),
            _ => {}
        }
        let vl = 124f32.max(sw / 2.0 - 70.0);
        if (TB_V_ICONS..=TB_V_GALLERY).contains(&k) {
            if !wide_toolbar() {
                return if k == TB_V_ICONS { rf(vl, cy - hh, vl + 40.0, cy + hh) } else { Z };
            }
            let x = vl + (k - TB_V_ICONS) as f32 * 29.0;
            return rf(x, cy - hh, x + 29.0, cy + hh);
        }
        let ex = vl + if wide_toolbar() { 4.0 * 29.0 } else { 40.0 } + 14.0;
        return match k {
            TB_GROUP => rf(ex, cy - hh, ex + 44.0, cy + hh), // Leopard: o olho do Quick Look
            TB_ACTION => rf(ex + 52.0, cy - hh, ex + 98.0, cy + hh),
            _ => Z,
        };
    }
    let bx = |right: f32, w_: f32, b: f32| rf(right - w_, cy - b / 2.0, right, cy + b / 2.0);
    if crate::golden() {
        // macOS 27: tudo a 8 de distância; Voltar/Avançar 73 × 36; os quatro modos numa cápsula de 160; Agrupar 47;
        // Compartilhar, Etiquetas e ⋯; busca num círculo de 36 a 8 da borda da janela
        let (b, g_) = (36.0, 8.0);
        match k {
            TB_BACK => return rf(sbw + g_, cy - b / 2.0, sbw + g_ + 36.5, cy + b / 2.0),
            TB_FWD => return rf(sbw + g_ + 36.5, cy - b / 2.0, sbw + g_ + 73.0, cy + b / 2.0),
            _ => {}
        }
        let right = sw - 8.0;
        let swd = 307f32.min(160f32.max((sw - sbw) * 0.35));
        let search = if search_expanded() { rf(right - swd, cy - b / 2.0, right, cy + b / 2.0) } else { bx(right, 36.0, b) };
        if k == TB_SEARCH {
            return search;
        }
        let action = bx(search.left - g_, 41.0, b);
        if k == TB_ACTION {
            return action;
        }
        let compacta = barra_compacta();
        let tag = bx(action.left, 33.0, b);
        if k == TB_TAG {
            return if compacta { Z } else { tag };
        }
        let share = bx(tag.left, 33.0, b);
        if k == TB_SHARE {
            return if compacta { Z } else { share };
        }
        let group = bx(if compacta { action.left } else { share.left } - g_, 47.0, b);
        if k == TB_GROUP {
            return group;
        }
        if !wide_toolbar() {
            return if k == TB_V_ICONS { bx(group.left - g_, b, b) } else { Z };
        }
        if !(TB_V_ICONS..=TB_V_GALLERY).contains(&k) {
            return Z;
        }
        let cap_l = group.left - g_ - 160.0;
        let mid = cap_l + 21.0 + (k - TB_V_ICONS) as f32 * 39.17;
        return rf(mid - 16.5, cy - 13.0, mid + 16.5, cy + 13.0);
    }
    if s().tahoe {
        // Tahoe: ilhas de vidro de 36 de altura com botões de 36 × 36, 8 entre as ilhas
        let (b, g_) = (36.0, 8.0);
        match k {
            TB_BACK => return rf(sbw + g_, cy - b / 2.0, sbw + g_ + b, cy + b / 2.0),
            TB_FWD => return rf(sbw + g_ + b, cy - b / 2.0, sbw + g_ + 2.0 * b, cy + b / 2.0),
            _ => {}
        }
        let right = sw - 10.0;
        let swd = 307f32.min(160f32.max((sw - sbw) * 0.35));
        let search = if search_expanded() { rf(right - swd, cy - b / 2.0, right, cy + b / 2.0) } else { rf(right - 39.0, cy - 19.0, right, cy + 19.0) };
        if k == TB_SEARCH {
            return search;
        }
        let action = bx(search.left - g_, b + 4.0, b);
        if k == TB_ACTION {
            return action;
        }
        let compacta = barra_compacta();
        let tag = bx(action.left, b - 2.0, b);
        if k == TB_TAG {
            return if compacta { Z } else { tag };
        }
        let share = bx(tag.left, b - 2.0, b);
        if k == TB_SHARE {
            return if compacta { Z } else { share };
        }
        // 47 como no golden: em 36 a seta caía em cima da grade
        let group = bx(if compacta { action.left } else { share.left } - g_, 47.0, b);
        if k == TB_GROUP {
            return group;
        }
        if k == TB_V_ICONS {
            return bx(group.left - g_, b, b);
        }
        return Z;
    }
    let boxr = |right: f32, w_: f32| rf(right - w_, cy - h, right, cy + h);
    match k {
        TB_BACK => return rf(sbw + 15.0, cy - h, sbw + 15.0 + lay::BTN, cy + h),
        TB_FWD => return rf(sbw + 51.6, cy - h, sbw + 51.6 + lay::BTN, cy + h),
        _ => {}
    }
    let right = sw - 10.4;
    let search = if search_expanded() { rf(right - lay::SEARCH_W, cy - 14.0, right, cy + 14.0) } else { boxr(right, 32.0) };
    if k == TB_SEARCH {
        return search;
    }
    // como na barra do Finder: Agrupar, Compartilhar, Etiquetas, Ações e Buscar (sem a lixeira)
    let action = boxr(search.left - 35.3, 44.0);
    if k == TB_ACTION {
        return action;
    }
    let compacta = barra_compacta();
    let tag = boxr(action.left - 12.2, 34.0);
    if k == TB_TAG {
        return if compacta { Z } else { tag };
    }
    if k == TB_TRASH {
        return Z;
    }
    let share = boxr(tag.left - 6.9, 34.0);
    if k == TB_SHARE {
        return if compacta { Z } else { share };
    }
    let group = boxr(if compacta { action.left - 12.2 } else { share.left - 10.2 }, 46.0);
    if k == TB_GROUP {
        return group;
    }
    let vr = group.left - 36.0;
    if !wide_toolbar() {
        return if k == TB_V_ICONS { boxr(vr, 46.0) } else { Z };
    }
    let seg = (k - TB_V_ICONS) as f32; // destaque de 39 × 26,4 como no vídeo
    let mut r = boxr(vr - (3.0 - seg) * 41.8, 39.0);
    r.top += 0.8;
    r.bottom -= 0.8;
    r
}
pub fn hit_tool(p: Ponto) -> i32 {
    (0..TB_COUNT).find(|&k| inr(&tool_rect(k), p)).map(|k| k as i32).unwrap_or(-1)
}
/// controle deslizante do tamanho dos ícones, à direita da barra de baixo
pub fn slider_rect() -> RectF {
    let (sw, sh) = client_dip();
    let cy = sh - s().lay.status_h / 2.0;
    rf(sw - 14.0 - lay::SLIDER_W, cy - 8.0, sw - 14.0, cy + 8.0)
}
/// botões da janela: padrão do projeto 14 pt, 23 entre centros; Tahoe: centros 26, 49, 72. Com
/// semaforos_direita=1 ficam no canto direito, na ordem do Windows (minimizar, ampliar, fechar: o fechar na ponta)
pub fn light_center(k: i32) -> Ponto {
    let w = client_dip().0;
    if !s().tahoe_lay && crate::leopard_theme() {
        return pt(semaforo::luz_x(k, w, 14.5, 21.0), 12.0); // Leopard: na linha do título (22 px), 21 entre centros
    }
    if !s().tahoe_lay && crate::system1_theme() {
        return pt(semaforo::luz_x(k, w, 14.5, 21.0), 10.0); // System 1: a caixa de fechar na faixa do título
    }
    pt(semaforo::luz_x(k, w, x0_luzes(), 23.0), s().lay.tool_cy)
}
pub fn hit_light(p: Ponto) -> i32 {
    // System 1: só a caixa de fechar existe
    let n = if !s().tahoe_lay && crate::system1_theme() { 1 } else { 3 };
    (0..n).find(|&k| {
        let c = light_center(k);
        (p.x - c.x).abs() <= 8.0 && (p.y - c.y).abs() <= 8.0
    }).unwrap_or(-1)
}
pub fn over_lights_area(p: Ponto) -> bool {
    // as três bolinhas: com semaforos_direita=1 o minimizar é o mais afastado da ponta, a dois passos dela, e
    // ficava fora da faixa (só o fechar e o ampliar entravam): a faixa vai do centro mais à esquerda ao mais à direita
    let (mut esq, mut dir) = (f32::INFINITY, f32::NEG_INFINITY);
    for k in 0..3 {
        let x = light_center(k).x;
        esq = esq.min(x);
        dir = dir.max(x);
    }
    let esq = if semaforo::direita() { esq - 13.0 } else { 5.0 };
    p.x >= esq && p.x < dir + 15.0 && (p.y - light_center(0).y).abs() <= 10.0
}
/// borda da barra lateral (abaixo da barra de cima): arrastar muda a largura
pub fn over_side_edge(p: Ponto) -> bool {
    p.y >= s().lay.toolbar_h && (p.x - s().lay.sidebar_w).abs() <= 4.0
}
pub fn rename_rect() -> RectF {
    let i = s().rename_idx as usize;
    let l = to_view(label_doc(i));
    match s().view {
        View::List | View::Columns => rf(l.left - 4.0, l.top + 3.0, l.right.min(l.left + 320.0), l.bottom - 3.0),
        View::Gallery => {
            let cx = (l.left + l.right) / 2.0;
            rf(cx - 160.0, l.top, cx + 160.0, l.top + 20.0)
        }
        View::Icons => {
            let cell = to_view(cell_doc(i));
            let w_ = (cell.right - cell.left + 30.0).min(220.0);
            let cx = (l.left + l.right) / 2.0;
            rf(cx - w_ / 2.0, l.top - 2.0, cx + w_ / 2.0, l.top + 18.0)
        }
    }
}

// ---- seleção
pub fn clear_sel() {
    for e in s().items.iter_mut() {
        e.sel = false;
    }
}
pub fn select_only(i: i32) {
    clear_sel();
    if i >= 0 && (i as usize) < s().items.len() {
        s().items[i as usize].sel = true;
    }
    s().focus = i;
    s().anchor = i;
    ensure_visible(i);
    crate::escolher::picker_selection_changed();
}
pub fn select_range(mut a_: i32, mut b: i32) {
    clear_sel();
    if a_ > b {
        std::mem::swap(&mut a_, &mut b);
    }
    for i in a_.max(0)..=b {
        if (i as usize) < s().items.len() {
            s().items[i as usize].sel = true;
        }
    }
}
/// Shift+clique (PR #481, Jop3r): estende do ponto de partida; se ele não está selecionado, parte do foco ou, senão,
/// do primeiro selecionado (sem nada selecionado, só o item clicado)
pub fn extend_click_selection(item: i32) {
    let n = s().items.len() as i32;
    let sel = |i: i32| i >= 0 && i < n && s().items[i as usize].sel;
    if !sel(s().anchor) {
        s().anchor = if sel(s().focus) { s().focus } else { s().items.iter().position(|e| e.sel).map(|k| k as i32).unwrap_or(item) };
    }
    select_range(s().anchor, item);
    s().focus = item;
    crate::escolher::picker_selection_changed();
}
pub fn selected_paths() -> Vec<String> {
    s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect()
}
pub fn sel_count() -> usize {
    s().items.iter().filter(|e| e.sel).count()
}
/// "Copiar “X” como Nome de Caminho", como no Finder: o caminho completo de cada item, um por linha
pub fn copy_pathnames(paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    clipboard_set_text(s().hwnd, &paths.join("\r\n"));
    flash(&tr("Caminho copiado"));
}
pub fn copy_path_label(paths: &[String]) -> String {
    if paths.len() != 1 {
        return tr("Copiar Nomes de Caminho");
    }
    let q = &paths[0];
    let n = if q.chars().count() <= 3 { display_name(q) } else { file_name(q) };
    format!("{}{n}{}", tr("Copiar “"), tr("” como Nome de Caminho"))
}
/// Obter Informações: uma janela por item (sem seleção, a pasta aberta), até 10 de uma vez
pub fn get_info(mut paths: Vec<String>) {
    if paths.is_empty() && !s().folder.is_empty() {
        paths.push(s().folder.clone());
    }
    paths.truncate(10);
    for p in paths {
        crate::info::show(&p, s().hwnd, &s().ui_family.clone(), s().dark, false, i32::MIN, 0);
    }
}

// ---- pasta: leitura, filtro, observação de mudanças
pub fn release_images() {
    s().images.clear();
    s().img_born.clear();
    s().requested.clear();
    s().kinds.clear();
}
pub fn apply_filter() {
    let sel: HashSet<String> = s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect();
    let q = s().search.string().to_lowercase();
    let searching = s().searching;
    let mut items = Vec::new();
    for e in &s().all {
        if !searching && !q.is_empty() && !e.label.to_lowercase().contains(&q) {
            continue;
        }
        if !crate::escolher::picker_shows(e.dir, &e.name) {
            continue;
        }
        let mut e2 = e.clone();
        e2.sel = sel.contains(&e.path);
        items.push(e2);
    }
    s().items = items;
    sort_items();
    s().rows_dirty = true;
    let f = s().items.iter().position(|e| e.sel).map(|x| x as i32).unwrap_or(-1);
    s().focus = f;
    s().anchor = f;
    let m = s().scroll.min(max_scroll());
    s().scroll = m;
    s().scroll_target = m;
}
/// Etiquetas lidas numa thread depois que a lista aparece (abrir o fluxo de cada item na thread da interface custava
/// 885 ms para a System32). As bolinhas chegam logo depois, pela WM_APP_TAGS.
pub fn pedir_etiquetas(list: &[Entry]) {
    if list.is_empty() || s().hwnd.0.is_null() {
        return;
    }
    let paths: Vec<String> = list.iter().map(|e| e.path.clone()).collect();
    let h = s().hwnd.0 as isize;
    let generation = crate::listing::current_gen();
    let _ = std::thread::Builder::new().name("finder-tags".into()).spawn(move || {
        let mut out = Vec::new();
        for p in paths {
            if generation != crate::listing::current_gen() {
                return;
            }
            let mask = tags::read(&p);
            out.push((p, mask));
        }
        let raw = Box::into_raw(Box::new(out));
        unsafe {
            if PostMessageW(HWND(h as *mut c_void), crate::WM_APP_TAGS, WPARAM(generation as usize), LPARAM(raw as isize)).is_err() {
                drop(Box::from_raw(raw));
            }
        }
    });
}
fn ft(f: &FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}
pub fn strip_lnk(e: &mut Entry) {
    if !e.dir && e.label.len() > 4 && e.label.to_lowercase().ends_with(".lnk") {
        let n = e.label.len() - 4;
        e.label.truncate(n);
    }
}
pub fn emblem_for(path: &str) -> u16 {
    s().emblems.iter().find(|(p, _)| same_path(p, path)).map(|x| x.1).unwrap_or(0)
}
pub fn is_hidden_entry(at: u32, name: &str) -> bool {
    at & (0x2 | 0x4) != 0 || name.starts_with('.')
}
pub fn is_protected_system(at: u32) -> bool {
    at & 0x2 != 0 && at & 0x4 != 0
}
pub fn toggle_show_hidden(show_flash: bool) {
    s().show_hidden = !s().show_hidden;
    crate::opcoes::save_options();
    crate::vistas::clear_child();
    let trails: Vec<String> = s().col_trail.iter().map(|c| c.folder.clone()).collect();
    for (idx, f) in trails.into_iter().enumerate() {
        if !f.is_empty() {
            let items = read_entries(&f);
            if idx < s().col_trail.len() {
                s().col_trail[idx].items = items;
            }
        }
    }
    if s().searching {
        crate::busca::run_search();
    } else {
        reload();
    }
    if show_flash {
        flash(&tr(if s().show_hidden { "Arquivos ocultos à mostra" } else { "Arquivos ocultos escondidos" }));
    }
}
pub fn read_entries(folder: &str) -> Vec<Entry> {
    let favs: Vec<String> = s().favs.iter().map(|f| f.path.clone()).collect();
    let out = crate::listing::read_entries_sync(folder, s().show_hidden, &s().recent_folder, &favs, &s().emblems);
    pedir_etiquetas(&out);
    out
}
pub fn read_folder() {
    // relendo a mesma pasta: as etiquetas já conhecidas ficam até a thread confirmar (sem piscar)
    let antes: HashMap<String, u32> = s().all.iter().filter(|e| e.tags != 0).map(|e| (e.path.clone(), e.tags)).collect();
    let f = s().folder.clone();
    s().all = read_entries(&f);
    if !antes.is_empty() {
        for e in s().all.iter_mut() {
            if let Some(t) = antes.get(&e.path) {
                e.tags = *t;
            }
        }
    }
}
pub(crate) fn reset_item_transient() {
    s().press_item = -1;
    s().slow_rename_idx = -1;
    s().drop_hi = -1;
    s().cf_hits.clear();
}
static WATCH_PIDL_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub struct WatchPidlResult {
    pub gen: u32,
    pub folder: String,
    pub pidl: usize,
}

struct WatchComGuard;
impl Drop for WatchComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub fn stop_watching() {
    crate::kill_timer(crate::T_REWATCH);
    s().watch_gen = 0;
    WATCH_PIDL_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    unsafe {
        if s().notify_id != 0 {
            let _ = SHChangeNotifyDeregister(s().notify_id);
            s().notify_id = 0;
        }
    }
    crate::watch::stop();
}

pub fn watch_folder() {
    stop_watching();
    if s().hwnd.0.is_null() || crate::modo_foto() || s().folder.is_empty() || same_path(&s().folder, &s().recent_folder) {
        return;
    }
    if !crate::listing::is_network_path(&s().folder) {
        if let Some(wg) = crate::watch::start(s().hwnd, &s().folder, s().show_hidden, s().emblems.clone()) {
            s().watch_gen = wg;
            return;
        }
    }
    let gen = WATCH_PIDL_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let folder = s().folder.clone();
    let hwnd = s().hwnd.0 as isize;
    let _ = std::thread::Builder::new()
        .name("finder-watch-pidl".into())
        .spawn(move || {
            let _com = unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                hr.is_ok().then_some(WatchComGuard)
            };
            if WATCH_PIDL_GEN.load(std::sync::atomic::Ordering::Relaxed) != gen {
                return;
            }
            if let Some(unc) = crate::listing::network_unc_for(&folder) {
                if !crate::listing::smb_reachable(&unc) {
                    return;
                }
            }
            if WATCH_PIDL_GEN.load(std::sync::atomic::Ordering::Relaxed) != gen {
                return;
            }
            unsafe {
                let f = wz(&folder);
                let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
                if SHParseDisplayName(pc(&f), None, &mut pidl, 0, None).is_ok() && !pidl.is_null() {
                    if WATCH_PIDL_GEN.load(std::sync::atomic::Ordering::Relaxed) != gen {
                        CoTaskMemFree(Some(pidl as *const c_void));
                        return;
                    }
                    let raw = Box::into_raw(Box::new(WatchPidlResult { gen, folder, pidl: pidl as usize }));
                    if PostMessageW(HWND(hwnd as *mut c_void), crate::WM_APP_WATCH_PIDL, WPARAM(gen as usize), LPARAM(raw as isize)).is_err() {
                        let r = Box::from_raw(raw);
                        CoTaskMemFree(Some(r.pidl as *const c_void));
                    }
                }
            }
        });
}

pub fn on_watch_pidl(res: WatchPidlResult) {
    let pidl = res.pidl as *mut ITEMIDLIST;
    if pidl.is_null() {
        return;
    }
    unsafe {
        if res.gen == WATCH_PIDL_GEN.load(std::sync::atomic::Ordering::Relaxed)
            && !s().hwnd.0.is_null()
            && !crate::modo_foto()
            && s().tag_view < 0
            && !s().searching
            && same_path(&res.folder, &s().folder)
        {
            if s().notify_id != 0 {
                let _ = SHChangeNotifyDeregister(s().notify_id);
                s().notify_id = 0;
            }
            let e = SHChangeNotifyEntry { pidl, fRecursive: FALSE };
            s().notify_id = SHChangeNotifyRegister(s().hwnd, SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery, SHCNE_ALLEVENTS.0 as i32, crate::WM_APP_CHANGE, 1, &e);
        }
        CoTaskMemFree(Some(pidl as *const c_void));
    }
}
fn start_async_list(is_reload: bool, silent: bool) {
    let favs: Vec<String> = s().favs.iter().map(|f| f.path.clone()).collect();
    let job = crate::listing::ListJob {
        gen: 0,
        hwnd: s().hwnd.0 as isize,
        folder: s().folder.clone(),
        show_hidden: s().show_hidden,
        recent_folder: s().recent_folder.clone(),
        favs,
        emblems: s().emblems.clone(),
        is_reload,
        silent,
        sort_col: s().sort_col,
        sort_asc: s().sort_asc,
        group_by: group_by(),
    };
    match crate::listing::start_list(job) {
        Ok(gen) => s().list_gen = gen,
        Err(_) => {
            s().list_gen = crate::listing::current_gen();
            s().loading = false;
            s().pending_prev_tags.clear();
            flash(&tr("Não foi possível abrir a pasta. Tente novamente."));
            crate::invalidate();
        }
    }
}
pub fn reload_silent() {
    if s().rename_idx >= 0 || s().searching || s().tag_view >= 0 || s().hwnd.0.is_null() || crate::modo_foto() || s().folder.is_empty() {
        return;
    }
    s().pending_prev_tags = s().all.iter().filter(|e| e.tags != 0).map(|e| (e.path.clone(), e.tags)).collect();
    start_async_list(true, true);
}
/// Relê a pasta mantendo seleção, rolagem e miniaturas (sem piscar).
pub fn reload() {
    if s().rename_idx >= 0 || s().searching {
        return; // não atrapalha quem está digitando um nome; resultados não são observados
    }
    if s().tag_view >= 0 {
        refresh_tag_view();
        return;
    }
    if !s().hwnd.0.is_null() && !crate::modo_foto() {
        s().pending_prev_tags = s().all.iter().filter(|e| e.tags != 0).map(|e| (e.path.clone(), e.tags)).collect();
        start_async_list(true, false);
        return;
    }
    let sel: HashSet<String> = s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect();
    let item_path = |i: i32| if i >= 0 && (i as usize) < s().items.len() { Some(s().items[i as usize].path.clone()) } else { None };
    let (foco, ancora) = (item_path(s().focus), item_path(s().anchor));
    read_folder();
    let keys: HashSet<String> = s().all.iter().map(|e| e.key()).collect();
    let current = |key: &str| {
        let base = match key.rsplit_once('|') {
            Some((base, "G" | "Q" | "I")) => base,
            _ => key,
        };
        keys.contains(base)
    };
    let gone: Vec<String> = s().images.keys().filter(|k| !current(k)).cloned().collect();
    for k in gone {
        s().images.remove(&k); // descarta miniaturas de arquivos que mudaram
        s().img_born.remove(&k);
    }
    s().requested.retain(|k| current(k));
    s().kinds.retain(|k, _| current(k));
    s().items.clear();
    apply_filter();
    for e in s().items.iter_mut() {
        e.sel = sel.contains(&e.path);
    }
    // o apply_filter acima calcula o foco com a lista vazia (sempre -1): devolve o foco e a âncora ao mesmo item de
    // antes (ou ao 1º selecionado). Sem isso, o T_RELOAD que chega ~150 ms depois de um renomear deixava o foco em -1
    // com o arquivo ainda selecionado, e o Enter seguinte (start_rename(-1)) não fazia nada (Discord, build 69:
    // "Enter, nome, Enter, ↓, Enter..." parava de renomear)
    let achar = |p: &Option<String>| p.as_ref().and_then(|p| s().items.iter().position(|e| &e.path == p)).map(|k| k as i32);
    let primeiro = s().items.iter().position(|e| e.sel).map(|k| k as i32).unwrap_or(-1);
    let f = achar(&foco).unwrap_or(primeiro);
    s().focus = f;
    s().anchor = achar(&ancora).unwrap_or(f);
    if !s().select_after_reload.is_empty() {
        let n = s().select_after_reload.clone();
        if let Some(i) = s().items.iter().position(|e| same_path(&e.name, &n)) {
            select_only(i as i32);
            if s().rename_after_reload {
                crate::vistas::start_rename(i as i32);
            }
        }
        s().select_after_reload.clear();
        s().rename_after_reload = false;
    }
    crate::power::on_folder_loaded();
    crate::invalidate();
}
pub fn known_folder(id: &GUID) -> String {
    unsafe {
        match SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
            Ok(p) => {
                let r = from_w(p.as_wide());
                CoTaskMemFree(Some(p.0 as *const c_void));
                r
            }
            Err(_) => String::new(),
        }
    }
}
/// Entrando ou saindo da Downloads: troca para o grupo dela (Data de Adição, ou o que o usuário escolheu ali) e volta
/// para o das outras pastas ao sair.
pub fn apply_folder_group() {
    let dl = known_folder(&FOLDERID_Downloads);
    let inn = !dl.is_empty() && !s().folder.is_empty() && same_path(&s().folder, &dl);
    if inn == s().in_downloads {
        return;
    }
    s().in_downloads = inn;
    s().group_by = if inn {
        if s().group_dl < 0 {
            GroupBy::Added
        } else {
            group_from(s().group_dl)
        }
    } else {
        s().group_main
    };
    s().rows_dirty = true;
}
pub fn group_from(i: i32) -> GroupBy {
    match i {
        1 => GroupBy::Kind,
        2 => GroupBy::Date,
        3 => GroupBy::Size,
        4 => GroupBy::Added,
        _ => GroupBy::None,
    }
}
pub fn group_to(g: GroupBy) -> i32 {
    match g {
        GroupBy::None => 0,
        GroupBy::Kind => 1,
        GroupBy::Date => 2,
        GroupBy::Size => 3,
        GroupBy::Added => 4,
    }
}
/// a escolha de grupo atual vale para a pasta em que ela foi feita (Downloads ou as outras)
pub fn note_group_choice() {
    if s().in_downloads {
        s().group_dl = group_to(s().group_by);
    } else {
        s().group_main = s().group_by;
    }
}
fn attrs(p: &str) -> Option<u32> {
    let w_ = wz(p);
    let a = unsafe { comum::windows::Win32::Storage::FileSystem::GetFileAttributesW(pc(&w_)) };
    if a == u32::MAX {
        None
    } else {
        Some(a)
    }
}
pub fn is_dir(p: &str) -> bool {
    attrs(p).map(|a| a & 0x10 != 0).unwrap_or(false)
}
/// keep_columns: navegação feita pelas próprias colunas (não recomeça a fileira de colunas).
pub fn navigate(path: &str, push: bool, select_name: &str, keep_columns: bool) {
    if s().hwnd.0.is_null() || crate::modo_foto() {
        navigate_sync(path, push, select_name, keep_columns);
        return;
    }
    let mut p = path.to_string();
    while p.chars().count() > 3 && p.ends_with('\\') {
        p.pop();
    }
    if p.chars().count() == 2 {
        p.push('\\');
    }
    let prev = crate::vistas::onde();
    s().prev_folder = if !prev.is_empty() && !same_path(&p, &prev) {
        prev.clone()
    } else {
        String::new()
    };
    if push && !prev.is_empty() && !same_path(&p, &prev) {
        s().back.push(prev);
        s().fwd.clear();
    }
    if !keep_columns {
        s().col_trail.clear();
    }
    crate::listing::cancel_tag_view();
    if !same_path(&p, &s().folder) {
        s().folder_free = None;
    }
    s().tag_view = -1;
    s().searching = false;
    s().search_busy = false;
    crate::busca::bump_search_gen();
    crate::vistas::clear_child();
    s().gallery_x = 0.0;
    s().rename_idx = -1;
    s().folder = p;
    apply_folder_group();
    s().search.set_text("", false);
    s().search_focus = false;
    s().gen += 1;
    thumbs::set_generation(s().gen);
    release_images();
    s().all.clear();
    s().items.clear();
    s().rows.clear();
    s().row_of_item.clear();
    s().rows_dirty = true;
    set_scroll(0.0);
    s().focus = -1;
    s().anchor = -1;
    s().drag = Drag::None;
    reset_item_transient();
    if !keep_columns {
        crate::opcoes::apply_folder_view();
    }
    s().loading = true;
    s().pending_select = select_name.into();
    s().pending_select_first = false;
    s().pending_scroll = None;
    s().pending_sel.clear();
    s().pending_prev_tags.clear();
    start_async_list(false, false);
    stop_watching();
    crate::set_title();
    crate::invalidate();
}
pub fn navigate_sync(path: &str, push: bool, select_name: &str, keep_columns: bool) {
    crate::listing::cancel();
    crate::listing::cancel_tag_view();
    s().loading = false;
    let mut a_ = attrs(path);
    if a_.is_none() && comum::bitlocker::is_drive_root_path(path) && comum::bitlocker::is_locked(path) {
        let root = comum::bitlocker::drive_root(path).unwrap_or_else(|| path.to_string());
        if !crate::modo_foto() && comum::bitlocker::unlock(s().hwnd, &root) {
            flash(&format!("{}{root}", tr("Desbloqueie a unidade na janela do BitLocker: ")));
        } else {
            flash(&format!("{}{root}", tr("Unidade bloqueada pelo BitLocker: ")));
        }
        return;
    }
    // raiz de unidade recém-conectada: o Windows ainda está montando o volume; tenta de novo por até ~1,5 s
    if a_.is_none() && path.len() <= 3 && path.len() >= 2 && path.as_bytes()[1] == b':' {
        for _ in 0..6 {
            if a_.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            a_ = attrs(&format!("{}\\", &path[..2]));
        }
    }
    if a_.map(|a| a & 0x10 == 0).unwrap_or(true) {
        flash(&format!("{}{path}", tr("Não foi possível abrir ")));
        return;
    }
    let mut p = path.to_string();
    while p.chars().count() > 3 && p.ends_with('\\') {
        p.pop();
    }
    if p.chars().count() == 2 {
        p.push('\\');
    }
    if push {
        let o = crate::vistas::onde(); // também a Lixeira/etiqueta de onde veio (#463)
        if !o.is_empty() && !same_path(&p, &o) {
            s().back.push(o);
            s().fwd.clear();
        }
    }
    s().col_offset = None;
    if !keep_columns {
        s().col_trail.clear();
    }
    if !same_path(&p, &s().folder) {
        s().folder_free = None;
    }
    s().tag_view = -1;
    s().searching = false;
    s().search_busy = false;
    crate::busca::bump_search_gen();
    crate::vistas::clear_child();
    s().gallery_x = 0.0;
    s().rename_idx = -1;
    s().folder = p;
    apply_folder_group();
    s().search.set_text("", false);
    s().search_focus = false;
    s().gen += 1;
    thumbs::set_generation(s().gen);
    let t0 = std::time::Instant::now();
    release_images();
    read_folder();
    s().items.clear();
    apply_filter();
    s().nav_ms = t0.elapsed().as_millis() as i32;
    crate::pasta_abriu();
    set_scroll(0.0);
    s().focus = -1;
    s().anchor = -1;
    s().drag = Drag::None;
    reset_item_transient();
    if !keep_columns {
        crate::opcoes::apply_folder_view(); // finder_vista_por_pasta: a visão guardada desta pasta
    }
    if !select_name.is_empty() {
        if let Some(i) = s().items.iter().position(|e| same_path(&e.name, select_name)) {
            select_only(i as i32);
        }
    }
    if s().view == View::Gallery && s().focus < 0 && !s().items.is_empty() {
        select_only(0); // a galeria sempre mostra um item
    }
    watch_folder();
    crate::power::on_folder_loaded();
    crate::set_title();
    crate::invalidate();
}
pub fn on_list_result(res: crate::listing::ListResult) {
    match res {
        crate::listing::ListResult::BitLockerLocked { gen, folder, is_reload, silent } => {
            if gen != s().list_gen {
                return;
            }
            s().loading = false;
            s().pending_prev_tags.clear();
            let opened = if !silent && !crate::modo_foto() {
                comum::bitlocker::unlock(s().hwnd, &folder)
            } else {
                false
            };
            let msg = if opened {
                format!("{}{folder}", tr("Desbloqueie a unidade na janela do BitLocker: "))
            } else {
                format!("{}{folder}", tr("Unidade bloqueada pelo BitLocker: "))
            };
            if !is_reload && !silent {
                stop_watching();
                let prev = std::mem::take(&mut s().prev_folder);
                if !prev.is_empty() && !same_path(&prev, &folder) {
                    if s().back.last().is_some_and(|b| same_path(b, &prev)) {
                        s().back.pop();
                    }
                    let tv = crate::vistas::visao_do_hist(&prev);
                    if tv >= 0 {
                        crate::vistas::navigate_tag_ex(tv, false);
                    } else {
                        navigate(&prev, false, "", false);
                        s().prev_folder.clear();
                    }
                    flash(&msg);
                    return;
                }
                crate::vistas::navigate_tag_ex(VIEW_COMPUTER, false);
                flash(&msg);
            } else if !silent {
                flash(&msg);
            }
            crate::invalidate();
        }
        crate::listing::ListResult::Error { gen, folder, is_reload, silent } => {
            if gen != s().list_gen {
                return;
            }
            s().loading = false;
            s().pending_prev_tags.clear();
            if !is_reload && !silent {
                stop_watching();
                let msg = format!("{}{folder}", tr("Não foi possível abrir "));
                let prev = std::mem::take(&mut s().prev_folder);
                if !prev.is_empty() && !same_path(&prev, &folder) {
                    if s().back.last().is_some_and(|b| same_path(b, &prev)) {
                        s().back.pop();
                    }
                    let tv = crate::vistas::visao_do_hist(&prev);
                    if tv >= 0 {
                        crate::vistas::navigate_tag_ex(tv, false);
                    } else {
                        navigate(&prev, false, "", false);
                        // The failed destination must never become the fallback for this retry.
                        s().prev_folder.clear();
                    }
                    flash(&msg);
                    return;
                }
                crate::vistas::navigate_tag_ex(VIEW_COMPUTER, false);
                flash(&msg);
            } else if !silent {
                flash(&tr("Não foi possível atualizar a pasta."));
            }
            crate::invalidate();
        }
        crate::listing::ListResult::Batch { gen, folder, mut entries, first, done, replace, is_reload, silent: _, elapsed_ms, already_sorted, free_bytes } => {
            if gen != s().list_gen || !same_path(&folder, &s().folder) || s().tag_view >= 0 || s().searching {
                return;
            }
            if first && !is_reload {
                watch_folder();
            }
            if let Some(fb) = free_bytes {
                s().folder_free = Some((folder.clone(), fb));
            }
            s().prev_folder.clear();
            let preserve = (first && is_reload) || !first;
            let sel: HashSet<String> = if preserve {
                s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect()
            } else {
                HashSet::new()
            };
            let item_path = |i: i32| (i >= 0 && (i as usize) < s().items.len()).then(|| s().items[i as usize].path.clone());
            let (prev_focus, prev_anchor) = if preserve {
                (item_path(s().focus), item_path(s().anchor))
            } else {
                (None, None)
            };
            if first || replace {
                if first && is_reload {
                    if !s().pending_prev_tags.is_empty() {
                        for e in entries.iter_mut() {
                            if let Some(t) = s().pending_prev_tags.get(&e.path) {
                                e.tags = *t;
                            }
                        }
                    }
                    let keys: HashSet<String> = entries.iter().map(|e| e.key()).collect();
                    let gone: Vec<String> = s().images.keys().filter(|k| !keys.contains(*k)).cloned().collect();
                    for k in gone {
                        s().images.remove(&k);
                        s().requested.remove(&k);
                    }
                }
                s().all = entries;
            } else {
                s().all.extend(entries);
            }
            if done {
                s().loading = false;
                s().nav_ms = elapsed_ms;
                s().pending_prev_tags.clear();
                pedir_etiquetas(&s().all);
            }
            let sc_keep = if is_reload { Some(s().scroll) } else { None };
            reset_item_transient();
            if already_sorted && (first || replace) && s().search.is_empty() && !s().pick.on {
                s().items = s().all.clone();
                s().rows_dirty = true;
                crate::vistas::clear_child();
                if preserve {
                    for e in s().items.iter_mut() {
                        e.sel = sel.contains(&e.path);
                    }
                }
                let (focus, anchor) = restore_focus_anchor(&s().items, prev_focus.as_deref(), prev_anchor.as_deref());
                s().focus = focus;
                s().anchor = anchor;
            } else {
                apply_filter();
                if !sel.is_empty() {
                    for e in s().items.iter_mut() {
                        e.sel = sel.contains(&e.path);
                    }
                }
                if preserve {
                    let (focus, anchor) = restore_focus_anchor(&s().items, prev_focus.as_deref(), prev_anchor.as_deref());
                    s().focus = focus;
                    s().anchor = anchor;
                }
            }
            crate::vistas::rename_segue();
            if is_reload {
                if let Some(sc) = sc_keep {
                    let m = sc.min(max_scroll());
                    s().scroll = m;
                    s().scroll_target = m;
                }
                if done && !s().select_after_reload.is_empty() {
                    let n = s().select_after_reload.clone();
                    if let Some(i) = s().items.iter().position(|e| same_path(&e.name, &n)) {
                        select_only(i as i32);
                        if s().rename_after_reload {
                            crate::vistas::start_rename(i as i32);
                        }
                    }
                    s().select_after_reload.clear();
                    s().rename_after_reload = false;
                }
            } else {
                if !s().pending_sel.is_empty() {
                    for e in s().items.iter_mut() {
                        e.sel = s().pending_sel.iter().any(|p| same_path(p, &e.path));
                    }
                    if let Some(k) = s().items.iter().position(|e| e.sel) {
                        s().focus = k as i32;
                        s().anchor = k as i32;
                    }
                    if done {
                        s().pending_sel.clear();
                    }
                } else if !s().pending_select.is_empty() {
                    let target = s().pending_select.clone();
                    if let Some(i) = s().items.iter().position(|e| same_path(&e.name, &target)) {
                        select_only(i as i32);
                        s().pending_select.clear();
                    } else if done {
                        s().pending_select.clear();
                    }
                } else if s().pending_select_first && !s().items.is_empty() {
                    select_only(0);
                    s().pending_select_first = false;
                }
                if done && s().view == View::Gallery && s().focus < 0 && !s().items.is_empty() {
                    select_only(0);
                }
                if done {
                    if let Some(sc) = s().pending_scroll.take() {
                        let m = sc.min(max_scroll());
                        s().scroll = m;
                        s().scroll_target = m;
                    }
                }
            }
            if done {
                crate::power::on_folder_loaded();
            }
            crate::invalidate();
        }
    }
}
pub fn on_watch_msg(msg: crate::watch::WatchMsg) {
    match msg {
        crate::watch::WatchMsg::Failed { gen, folder } => {
            if gen == s().watch_gen && !s().searching && s().tag_view < 0 && same_path(&folder, &s().folder) {
                flash(&tr("Pasta desatualizada. Tentando reconectar…"));
                crate::set_timer(crate::T_REWATCH, 3000);
            }
        }
        crate::watch::WatchMsg::Rescan { gen, folder } => {
            if gen != s().watch_gen || s().searching || s().tag_view >= 0 || !same_path(&folder, &s().folder) {
                return;
            }
            if s().rename_idx >= 0 {
                crate::set_timer(crate::T_RELOAD, 150);
                return;
            }
            reload();
        }
        crate::watch::WatchMsg::Patch { gen, folder, updates } => {
            if gen != s().watch_gen || s().searching || s().tag_view >= 0 || !same_path(&folder, &s().folder) {
                return;
            }
            if s().rename_idx >= 0 {
                crate::set_timer(crate::T_RELOAD, 150);
                return;
            }
            let sel: HashSet<String> = s().items.iter().filter(|e| e.sel).map(|e| e.path.clone()).collect();
            let item_path = |i: i32| (i >= 0 && (i as usize) < s().items.len()).then(|| s().items[i as usize].path.clone());
            let (prev_focus, prev_anchor) = (item_path(s().focus), item_path(s().anchor));
            let mut need_tags = Vec::new();
            let names: HashSet<_> = updates.iter().map(|(name, _)| name.to_lowercase()).collect();
            let mut removed = Vec::new();
            s().all.retain(|e| {
                if !names.contains(&e.name.to_lowercase()) {
                    return true;
                }
                removed.push(e.key());
                false
            });
            for key in removed {
                s().images.remove(&key);
                s().requested.remove(&key);
            }
            let mut added = Vec::new();
            for (_, entry) in updates {
                if let Some(mut e) = entry {
                    need_tags.push(e.clone());
                    s().all.push(e.clone());
                    e.sel = sel.contains(&e.path);
                    added.push(e);
                }
            }
            let sc = s().scroll;
            reset_item_transient();
            if s().search.is_empty() && !s().pick.on {
                s().items.retain(|e| !names.contains(&e.name.to_lowercase()));
                if !added.is_empty() {
                    s().items = merge_sorted_entries(std::mem::take(&mut s().items), added, group_by());
                }
                s().rows_dirty = true;
                crate::vistas::clear_child();
            } else {
                apply_filter();
                for e in s().items.iter_mut() {
                    e.sel = sel.contains(&e.path);
                }
            }
            let (focus, anchor) = restore_focus_anchor(&s().items, prev_focus.as_deref(), prev_anchor.as_deref());
            s().focus = focus;
            s().anchor = anchor;
            let m = sc.min(max_scroll());
            s().scroll = m;
            s().scroll_target = m;
            if !s().select_after_reload.is_empty() {
                let n = s().select_after_reload.clone();
                if let Some(i) = s().items.iter().position(|e| same_path(&e.name, &n)) {
                    select_only(i as i32);
                    if s().rename_after_reload {
                        crate::vistas::start_rename(i as i32);
                    }
                    s().select_after_reload.clear();
                    s().rename_after_reload = false;
                }
            }
            if !need_tags.is_empty() {
                pedir_etiquetas(&need_tags);
            }
            crate::invalidate();
        }
    }
}
pub(crate) fn restore_focus_anchor(items: &[Entry], prev_focus: Option<&str>, prev_anchor: Option<&str>) -> (i32, i32) {
    let find = |p: Option<&str>| p.and_then(|p| items.iter().position(|e| e.path == p)).map(|k| k as i32);
    let first_sel = items.iter().position(|e| e.sel).map(|k| k as i32).unwrap_or(-1);
    let focus = find(prev_focus).unwrap_or(first_sel);
    let anchor = find(prev_anchor).unwrap_or(focus);
    (focus, anchor)
}
/// item de um caminho (etiquetas, buscas, Lixeira)
pub fn entry_from_path(p: &str) -> Option<Entry> {
    let drive_type = if is_drive_root(p) {
        unsafe { comum::windows::Win32::Storage::FileSystem::GetDriveTypeW(pc(&wz(p))) }
    } else {
        0
    };
    entry_with_drive_type(p, drive_type)
}

pub fn entry_with_drive_type(p: &str, drive_type: u32) -> Option<Entry> {
    let md = std::fs::metadata(p).ok()?;
    use std::os::windows::fs::MetadataExt;
    let name = file_name(p);
    let hidden = drive_type == 0 && is_hidden_entry(md.file_attributes(), &name);
    let mut e = Entry { path: p.into(), name, dir: md.is_dir(), hidden, drive_type, mtime: md.last_write_time(), size: md.file_size(), ctime: md.creation_time(), ..Default::default() };
    e.label = e.name.clone();
    strip_lnk(&mut e);
    if e.dir {
        e.emblem = emblem_for(&e.path);
    }
    e.tags = tags::read(p);
    Some(e)
}
fn recycle_items() -> Vec<IShellItem> {
    let mut v = Vec::new();
    unsafe {
        let Ok(bin) = SHGetKnownFolderItem::<_, IShellItem>(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) else { return v };
        let Ok(en) = bin.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return v };
        loop {
            let mut it = [None];
            if en.Next(&mut it, None).is_err() {
                break;
            }
            match it[0].take() {
                Some(x) => v.push(x),
                None => break,
            }
        }
    }
    v
}
fn item_name(it: &IShellItem, k: SIGDN) -> Option<String> {
    unsafe {
        let p = it.GetDisplayName(k).ok()?;
        let s_ = from_w(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const c_void));
        Some(s_)
    }
}
/// A Lixeira do Windows: coleta itens fora da thread da UI.
pub fn load_trash_entries(emblems: &[(String, u16)], cancelled: &dyn Fn() -> bool) -> Vec<Entry> {
    let mut out = Vec::new();
    unsafe {
        let (mut k_from, mut k_date) = (PROPERTYKEY::default(), PROPERTYKEY::default());
        let _ = PSGetPropertyKeyFromName(w!("System.Recycle.DeletedFrom"), &mut k_from);
        let _ = PSGetPropertyKeyFromName(w!("System.Recycle.DateDeleted"), &mut k_date);
        for it in recycle_items() {
            if cancelled() {
                return out;
            }
            let (Some(fs), Some(name)) = (item_name(&it, SIGDN_FILESYSPATH), item_name(&it, SIGDN_PARENTRELATIVEEDITING)) else { continue };
            let Some(mut e) = crate::listing::entry_from_path_with(&fs, emblems) else { continue };
            e.name = name.clone();
            e.label = name;
            strip_lnk(&mut e);
            if let Ok(i2) = it.cast::<IShellItem2>() {
                if let Ok(f) = i2.GetFileTime(&k_date) {
                    e.mtime = ft(&f);
                }
                if let Ok(fr) = i2.GetString(&k_from) {
                    e.origin = from_w(fr.as_wide());
                    CoTaskMemFree(Some(fr.0 as *const c_void));
                }
            }
            out.push(e);
        }
    }
    out.sort_by(|a_, b| b.mtime.cmp(&a_.mtime));
    out
}
/// A Lixeira do Windows: cada item é o arquivo de verdade em $Recycle.Bin ($Rxxxx), mostrado com o nome original; a
/// data é a de quando foi para a Lixeira (mais recente primeiro, como no Mac).
pub fn load_trash() {
    let emblems = s().emblems.clone();
    s().all = load_trash_entries(&emblems, &|| false);
}
/// os itens da Lixeira (como o Windows os vê, não os arquivos $Rxxxx soltos) que correspondem a `paths`
fn trash_ids(paths: &[String]) -> Vec<*mut ITEMIDLIST> {
    let want: HashSet<String> = paths.iter().map(|p| p.to_lowercase()).collect();
    let mut ids: Vec<*mut ITEMIDLIST> = Vec::new();
    unsafe {
        for it in recycle_items() {
            if let Some(fs) = item_name(&it, SIGDN_FILESYSPATH) {
                if want.contains(&fs.to_lowercase()) {
                    if let Ok(p) = SHGetIDListFromObject(&it) {
                        ids.push(p);
                    }
                }
            }
        }
    }
    ids
}
/// Discord (#199): o objeto de arrastar/copiar dos itens da Lixeira tirado da própria Lixeira. Montado dos arquivos
/// $Rxxxx (como numa pasta comum) ele levava esses nomes: soltar na mesa ou colar numa pasta "devolvia" o arquivo
/// renomeado e deixava o registro dele ($I) para trás. O da Lixeira leva o nome original (FileNameMapW) e limpa o $I.
pub fn trash_data_object(paths: &[String]) -> Option<IDataObject> {
    let ids = trash_ids(paths);
    unsafe {
        let mut r = None;
        if !ids.is_empty() {
            let cids: Vec<*const ITEMIDLIST> = ids.iter().map(|p| *p as *const _).collect();
            if let Ok(arr) = SHCreateShellItemArrayFromIDLists(&cids) {
                r = arr.BindToHandler::<_, IDataObject>(None, &BHID_DataObject).ok();
            }
        }
        for p in ids {
            CoTaskMemFree(Some(p as *const c_void));
        }
        r
    }
}
/// "undelete" (Devolver) ou "delete" (Apagar Imediatamente, com a confirmação) nos itens da Lixeira
pub fn trash_verb(paths: &[String], verb: &str) -> usize {
    let ids = trash_ids(paths);
    unsafe {
        let mut done = 0;
        if !ids.is_empty() {
            let cids: Vec<*const ITEMIDLIST> = ids.iter().map(|p| *p as *const _).collect();
            if let Ok(arr) = SHCreateShellItemArrayFromIDLists(&cids) {
                if let Ok(cm) = arr.BindToHandler::<_, IContextMenu>(None, &BHID_SFUIObject) {
                    if let Ok(m) = CreatePopupMenu() {
                        if cm.QueryContextMenu(m, 0, 1, 0x7FFF, CMF_NORMAL).is_ok() {
                            let va = format!("{verb}\0");
                            let vw = wz(verb);
                            let ci = CMINVOKECOMMANDINFOEX {
                                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                                fMask: crate::CMIC_MASK_UNICODE,
                                hwnd: s().hwnd,
                                lpVerb: PCSTR(va.as_ptr()),
                                lpVerbW: pc(&vw),
                                nShow: SW_SHOWNORMAL.0,
                                ..Default::default()
                            };
                            if cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO).is_ok() {
                                done = ids.len();
                            }
                        }
                        let _ = DestroyMenu(m);
                    }
                }
            }
        }
        for p in ids {
            CoTaskMemFree(Some(p as *const c_void));
        }
        done
    }
}
pub fn empty_trash() {
    let sender = s().hwnd.0 as usize;
    let title = tr("Esvaziar Lixeira");
    let failure = tr("Não foi possível concluir a operação.");
    let report = move || unsafe {
        MessageBoxW(None, &HSTRING::from(&failure), &HSTRING::from(&title), MB_ICONWARNING);
    };
    // Tanto a consulta quanto o envio ao Shell podem demorar. Sem o Shell, o Windows confirma.
    let on_error = report.clone();
    if lixeira::esvaziar(
        move || unsafe {
            if let Some(sh) = find_window("ShellMensagens") {
                let cd = COPYDATASTRUCT { dwData: 0x4F58_494C, cbData: 0, lpData: std::ptr::null_mut() };
                let mut r = 0usize;
                if SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(sender), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 1000, Some(&mut r)).0 != 0 && r == 1 {
                    return None;
                }
            }
            Some(0)
        },
        move |result| {
            if result == lixeira::Resultado::Falha {
                on_error();
            }
        },
    ).is_err() {
        report();
    }
}
pub fn refresh_tag_view() {
    crate::vistas::refresh_tag_view();
}
#[allow(unused)]
fn _uso() {
    let _ = unsafe { GetTickCount() };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, sel: bool) -> Entry {
        Entry { path: path.into(), sel, ..Default::default() }
    }

    #[test]
    fn restore_focus_anchor_preserves_distinct_paths_across_reorder() {
        let items = vec![entry("c", true), entry("a", true), entry("b", false)];
        assert_eq!(restore_focus_anchor(&items, Some("a"), Some("c")), (1, 0));
    }

    #[test]
    fn restore_focus_anchor_falls_back_independently_on_missing_items() {
        let items = vec![entry("x", false), entry("y", true), entry("z", true)];
        assert_eq!(restore_focus_anchor(&items, Some("gone"), Some("z")), (1, 2));
        assert_eq!(restore_focus_anchor(&items, Some("z"), Some("gone")), (2, 2));
        assert_eq!(restore_focus_anchor(&[entry("x", false)], None, None), (-1, -1));
    }
}
