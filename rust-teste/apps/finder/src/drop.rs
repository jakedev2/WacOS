//! drop.cpp + a parte de arrastar do main.cpp. Soltar arquivos: sobre uma pasta (no conteúdo ou na barra lateral) tudo
//! vai para o IDropTarget do próprio Windows (copiar/mover/atalho, conflitos e progresso como no Explorador); entre dois
//! favoritos, a pasta solta vira favorito; sobre uma etiqueta, os itens ganham a etiqueta. Parado sobre uma pasta, ela
//! pisca e abre (pastas com mola). Arrastar para fora: SHDoDragDrop com a imagem do ícone.
#![allow(dead_code, non_snake_case)]

use std::cell::RefCell;

use comum::windows::core::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::DataExchange::*;
use comum::windows::Win32::System::Memory::*;
use comum::windows::Win32::System::Ole::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::UI::Shell::*;
use comum::*;

use crate::base::*;
use crate::estado::*;
use crate::pasta::*;
use crate::shellmenu;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum SpotKind {
    #[default]
    None,
    Folder,
    SidebarInsert,
    Tag,
}
#[derive(Clone, Default)]
pub struct DropSpot {
    pub kind: SpotKind,
    /// Folder: pasta que recebe os arquivos
    pub path: String,
    /// SidebarInsert: posição nos favoritos; Tag: etiqueta
    pub index: i32,
    /// item do conteúdo destacado
    pub item: i32,
    /// linha da barra lateral destacada
    pub row: i32,
    /// trecho da barra de caminho destacado
    pub seg: i32,
    /// Folder sobre um programa (.exe, .bat...): ele abre com os arquivos (issue #208)
    pub programa: bool,
}
fn spot() -> DropSpot {
    DropSpot { index: -1, item: -1, row: -1, seg: -1, ..Default::default() }
}
pub fn drop_spot_at(px: POINT) -> DropSpot {
    let mut d = spot();
    let p = pt(px.x as f32 / s().scale, px.y as f32 / s().scale);
    let row = hit_side_row(p);
    if row >= 0 && !s().side[row as usize].header {
        let e = s().side[row as usize].clone();
        d.row = row;
        if e.tag >= 0 && (e.tag as usize) < crate::tags::COUNT {
            d.kind = SpotKind::Tag;
            d.index = e.tag;
            return d;
        }
        if e.fav >= 0 {
            // perto da borda de um favorito: insere ali; no meio: solta dentro da pasta
            let rel = (p.y - side_row_top(row as usize)) / s().lay.side_row_h;
            if !(0.28..=0.72).contains(&rel) {
                d.kind = SpotKind::SidebarInsert;
                d.index = e.fav + if rel > 0.72 { 1 } else { 0 };
                d.row = -1;
                return d;
            }
        }
        d.kind = SpotKind::Folder;
        d.path = e.path;
        return d;
    }
    for (k, seg) in s().path_segs.iter().enumerate() {
        // barra de caminho: soltar num trecho manda para aquela pasta (issue #152)
        if !inr(&seg.rect, p) {
            continue;
        }
        if s().own_drag && crate::base::same_path(&seg.path, &s().folder) {
            return d; // na própria pasta de origem não faz nada
        }
        d.kind = SpotKind::Folder;
        d.path = seg.path.clone();
        d.seg = k as i32;
        return d;
    }
    if !inr(&content_rect(), p) {
        return d;
    }
    let i = hit_item(p);
    if i >= 0 && s().items[i as usize].dir {
        if s().own_drag && s().items[i as usize].sel {
            return d; // pasta sobre ela mesma
        }
        d.kind = SpotKind::Folder;
        d.path = s().items[i as usize].path.clone();
        d.item = i;
        return d;
    }
    // issue #208: arquivos soltos sobre um programa ou script abrem nele (como no Explorador): o alvo de soltar do
    // próprio Windows para o arquivo cuida disso (passa os caminhos como argumentos)
    if i >= 0 && !s().items[i as usize].sel {
        let path = &s().items[i as usize].path;
        let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
        if ["exe", "bat", "cmd", "com", "lnk", "ps1", "vbs", "js", "py"].contains(&ext.as_str()) {
            d.kind = SpotKind::Folder;
            d.path = path.clone();
            d.item = i;
            d.programa = true;
            return d;
        }
    }
    if !s().own_drag && !s().folder.is_empty() {
        d.kind = SpotKind::Folder;
        d.path = s().folder.clone(); // na própria pasta de origem não faz nada
    }
    d
}
pub fn set_drop_feedback(sp: &DropSpot) {
    let insert = if sp.kind == SpotKind::SidebarInsert { sp.index } else { -1 };
    if sp.item != s().drop_hi || sp.row != s().drop_side_row || insert != s().side_insert || sp.seg != s().drop_seg {
        s().drop_hi = sp.item;
        s().drop_side_row = sp.row;
        s().drop_seg = sp.seg;
        s().side_insert = insert;
        crate::invalidate();
    }
}
pub fn drop_custom(sp: &DropSpot, paths: &[String]) {
    match sp.kind {
        SpotKind::SidebarInsert => {
            let mut at = sp.index;
            for p in paths {
                if is_dir(p) {
                    crate::lateral::add_favorite(p, at);
                    at += 1;
                }
            }
        }
        SpotKind::Tag => crate::acoes::set_tag(paths, sp.index, true),
        _ => {}
    }
}
pub fn spring_load(path: &str) {
    navigate(path, true, "", false);
    crate::invalidate();
    unsafe {
        let _ = UpdateWindow(s().hwnd);
    }
}
fn paths_of(d: &IDataObject) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let fe = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let Ok(mut m) = d.GetData(&fe) else { return out };
        let hg = m.u.hGlobal;
        let p = GlobalLock(hg);
        if !p.is_null() {
            let drop = HDROP(p);
            let n = DragQueryFileW(drop, 0xFFFFFFFF, None);
            for i in 0..n {
                let mut b = [0u16; 1024];
                let k = DragQueryFileW(drop, i, Some(&mut b));
                if k > 0 {
                    out.push(String::from_utf16_lossy(&b[..k as usize]));
                }
            }
            let _ = GlobalUnlock(hg);
        }
        ReleaseStgMedium(&mut m);
    }
    out
}
fn any_folder(paths: &[String]) -> bool {
    paths.iter().any(|p| is_dir(p))
}

#[derive(Default)]
struct Dentro {
    data: Option<IDataObject>,
    paths: Vec<String>,
    inner: Option<IDropTarget>,
    inner_path: String,
    spring_path: String,
    spring_since: u32,
    /// arrasto com o botão direito: fica o menu do Windows (Copiar/Mover/Atalho)
    direito: bool,
}
#[implement(IDropTarget)]
pub struct DropTarget {
    hwnd: HWND,
    helper: Option<IDropTargetHelper>,
    st: RefCell<Dentro>,
}
impl DropTarget {
    pub fn new(h: HWND) -> IDropTarget {
        let helper = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER).ok() };
        DropTarget { hwnd: h, helper, st: RefCell::new(Dentro::default()) }.into()
    }
}
impl DropTarget_Impl {
    fn spot_at(&self, p: &POINTL) -> DropSpot {
        let mut q = POINT { x: p.x, y: p.y };
        unsafe {
            let _ = ScreenToClient(self.hwnd, &mut q);
        }
        let sp = drop_spot_at(q);
        set_drop_feedback(&sp);
        sp
    }
    fn custom_effect(&self, sp: &DropSpot) -> DROPEFFECT {
        let st = self.st.borrow();
        match sp.kind {
            SpotKind::SidebarInsert if any_folder(&st.paths) => DROPEFFECT_LINK,
            SpotKind::Tag if !st.paths.is_empty() => DROPEFFECT_LINK,
            _ => DROPEFFECT_NONE,
        }
    }
    /// troca o alvo interno quando o cursor passa para outra pasta
    fn switch_to(&self, path: &str, keys: MODIFIERKEYS_FLAGS, pt_: &POINTL, allowed: DROPEFFECT) {
        let mut st = self.st.borrow_mut();
        if path == st.inner_path && (st.inner.is_some() || path.is_empty()) {
            return;
        }
        if let Some(i) = st.inner.take() {
            unsafe {
                let _ = i.DragLeave();
            }
        }
        st.inner_path = path.into();
        if path.is_empty() {
            return;
        }
        if let (Ok(t), Some(d)) = (shellmenu::get_ui_object::<IDropTarget>(self.hwnd, &[path.to_string()]), st.data.clone()) {
            let mut e = allowed;
            if unsafe { t.DragEnter(&d, keys, *pt_, &mut e) }.is_ok() {
                st.inner = Some(t);
            }
        }
    }
    fn reset(&self) {
        *self.st.borrow_mut() = Dentro::default();
        set_drop_feedback(&spot());
    }
}
impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, d: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt_: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
        let Some(d) = d else { return Ok(()) };
        {
            let mut st = self.st.borrow_mut();
            st.data = Some(d.clone());
            st.paths = paths_of(d);
            st.inner_path.clear();
            st.direito = keys.0 & 2 != 0;
        }
        if let Some(h) = &self.helper {
            let p = POINT { x: pt_.x, y: pt_.y };
            unsafe {
                let _ = h.DragEnter(self.hwnd, d, &p, *eff);
            }
        }
        self.DragOver(keys, pt_, eff)
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt_: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let allowed = *eff;
            let mut sp = self.spot_at(pt_);
            let over_folder = sp.kind == SpotKind::Folder && (sp.item >= 0 || sp.row >= 0) && !sp.path.is_empty() && !sp.programa; // programa: não abre como pasta
            let mut spring: Option<String> = None;
            {
                let mut st = self.st.borrow_mut();
                if !over_folder {
                    st.spring_path.clear();
                } else if sp.path != st.spring_path {
                    st.spring_path = sp.path.clone();
                    st.spring_since = GetTickCount();
                } else if GetTickCount().wrapping_sub(st.spring_since) > 900 {
                    spring = Some(std::mem::take(&mut st.spring_path));
                }
            }
            if let Some(path) = spring {
                for _ in 0..2 {
                    // pisca duas vezes, como no Mac
                    set_drop_feedback(&spot());
                    let _ = RedrawWindow(self.hwnd, None, None, RDW_INVALIDATE | RDW_UPDATENOW);
                    std::thread::sleep(std::time::Duration::from_millis(70));
                    set_drop_feedback(&sp);
                    let _ = RedrawWindow(self.hwnd, None, None, RDW_INVALIDATE | RDW_UPDATENOW);
                    std::thread::sleep(std::time::Duration::from_millis(70));
                }
                self.switch_to("", keys, pt_, allowed); // o alvo antigo some junto com a pasta de antes
                spring_load(&path);
                sp = self.spot_at(pt_);
            }
            self.switch_to(if sp.kind == SpotKind::Folder { &sp.path } else { "" }, keys, pt_, allowed);
            let inner = self.st.borrow().inner.clone();
            match (&sp.kind, inner) {
                (SpotKind::Folder, Some(i)) => {
                    let _ = i.DragOver(keys, *pt_, eff);
                }
                _ => *eff = DROPEFFECT(self.custom_effect(&sp).0 & allowed.0),
            }
            if let Some(h) = &self.helper {
                let p = POINT { x: pt_.x, y: pt_.y };
                let _ = h.DragOver(&p, *eff);
            }
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        unsafe {
            if let Some(h) = &self.helper {
                let _ = h.DragLeave();
            }
            if let Some(i) = self.st.borrow().inner.clone() {
                let _ = i.DragLeave();
            }
        }
        self.reset();
        Ok(())
    }
    fn Drop(&self, d: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt_: &POINTL, eff: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            if let (Some(h), Some(d)) = (&self.helper, d) {
                let p = POINT { x: pt_.x, y: pt_.y };
                let _ = h.Drop(d, &p, *eff);
            }
            let sp = self.spot_at(pt_);
            if sp.kind == SpotKind::Folder {
                self.switch_to(&sp.path, keys, pt_, *eff);
                let inner = self.st.borrow_mut().inner.take();
                // GitLab #6: nome repetido na pasta de destino = o alerta do Finder, não o do Explorador
                let (paths, direito) = {
                    let st = self.st.borrow();
                    (st.paths.clone(), st.direito)
                };
                let rep = if direito || paths.is_empty() { Vec::new() } else { crate::conflito::repetidos(&paths, &sp.path) };
                if !rep.is_empty() {
                    let mover = mover_ao_soltar(&paths, &sp.path, keys, *eff);
                    if let Some(i) = &inner {
                        let _ = i.DragLeave();
                    }
                    let e = crate::conflito::pergunta(self.hwnd, &rep, mover);
                    crate::conflito::executa(self.hwnd, &paths, &sp.path, mover, e);
                    // o trabalho já foi feito aqui: quem arrastou não apaga nada
                    *eff = DROPEFFECT_NONE;
                    self.reset();
                    return Ok(());
                }
                match (inner, d) {
                    (Some(i), Some(d)) => {
                        let _ = i.Drop(d, keys, *pt_, eff);
                    }
                    _ => *eff = DROPEFFECT_NONE,
                }
            } else {
                let e = DROPEFFECT(self.custom_effect(&sp).0 & (*eff).0);
                if e.0 != 0 {
                    let paths = self.st.borrow().paths.clone();
                    drop_custom(&sp, &paths);
                    *eff = e; // "atalho": quem arrastou não apaga o original
                } else {
                    *eff = DROPEFFECT_NONE;
                }
            }
        }
        self.reset();
        Ok(())
    }
}

/// mover ou copiar, como o Windows decide ao soltar: Shift move, Ctrl copia; sem tecla, move no mesmo disco
fn mover_ao_soltar(paths: &[String], pasta: &str, keys: MODIFIERKEYS_FLAGS, permitido: DROPEFFECT) -> bool {
    let pode_mover = permitido.0 & DROPEFFECT_MOVE.0 != 0;
    let pode_copiar = permitido.0 & DROPEFFECT_COPY.0 != 0;
    if !pode_copiar {
        return pode_mover;
    }
    if !pode_mover || keys.0 & 8 != 0 {
        return false;
    }
    if keys.0 & 4 != 0 {
        return true;
    }
    let disco = |p: &str| p.chars().take(2).collect::<String>().to_lowercase();
    paths.iter().all(|p| disco(p) == disco(pasta))
}
/// Depois de resolver os conflitos, só os itens virtuais e o recorte na própria pasta
/// ainda precisam do IDropTarget. A cópia na origem ganha o nome do Windows ("- Cópia").
fn flags_colagem(paths: &[String], folder: &str, mover: bool) -> Option<FILEOPERATION_FLAGS> {
    if paths.is_empty() {
        return None;
    }
    let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR;
    if paths.iter().any(|p| same_path(&parent(p), folder)) {
        return (!mover).then_some(flags | FOF_RENAMEONCOLLISION);
    }
    Some(flags)
}

#[cfg(test)]
mod colagem {
    use super::*;

    #[test]
    fn copiar_na_origem_nao_cai_no_drop_sincrono() {
        let paths = [r"C:\a\foto.jpg".to_string(), r"D:\b\outra.jpg".to_string()];
        let flags = FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR;
        assert_eq!(flags_colagem(&paths[..1], r"C:\A", false), Some(flags | FOF_RENAMEONCOLLISION));
        assert_eq!(flags_colagem(&paths, r"D:\b", false), Some(flags | FOF_RENAMEONCOLLISION));
        assert_eq!(flags_colagem(&paths, r"C:\dest", false), Some(flags));
        assert_eq!(flags_colagem(&paths, r"C:\dest", true), Some(flags));
        assert_eq!(flags_colagem(&paths, r"C:\a", true), None);
        assert_eq!(flags_colagem(&[], r"C:\a", false), None);
    }
}

/// Colar = soltar o conteúdo da área de transferência na pasta, com o efeito pedido por quem copiou.
pub fn paste_into(h: HWND, folder: &str) -> HRESULT {
    unsafe {
        let d = match OleGetClipboard() {
            Ok(d) => d,
            Err(e) => return e.code(),
        };
        let mut eff = DROPEFFECT_COPY;
        let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        let fe = FORMATETC { cfFormat: fmt as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        if let Ok(mut m) = d.GetData(&fe) {
            let p = GlobalLock(m.u.hGlobal) as *const u32;
            if !p.is_null() {
                eff = DROPEFFECT(*p);
                let _ = GlobalUnlock(m.u.hGlobal);
            }
            ReleaseStgMedium(&mut m);
        }
        eff = if eff.0 & DROPEFFECT_MOVE.0 != 0 { DROPEFFECT_MOVE } else { DROPEFFECT_COPY };
        // GitLab #6: nome repetido = o alerta do Finder no lugar do "Substituir ou Ignorar" do Explorador
        let paths = paths_of(&d);
        let rep = crate::conflito::repetidos(&paths, folder);
        if !rep.is_empty() {
            let mover = eff == DROPEFFECT_MOVE;
            let e = crate::conflito::pergunta(h, &rep, mover);
            crate::conflito::executa(h, &paths, folder, mover, e);
            if mover && e != crate::conflito::Escolha::Parar {
                let _ = OleSetClipboard(None); // recortar e colar: a área de transferência não aponta mais para nada
            }
            return S_OK;
        }
        if s().async_file_ops && !paths.is_empty() {
            let mover = eff == DROPEFFECT_MOVE;
            crate::fileops::enqueue_batch(h, paths, folder.to_string(), if mover { crate::fileops::OpKind::Move } else { crate::fileops::OpKind::Copy }, crate::conflito::Escolha::ManterAmbos);
            if mover {
                let _ = OleSetClipboard(None);
            }
            return S_OK;
        }
        // #1298: Drop pode copiar na thread da janela. O IFileOperation roda em segundo plano
        // também ao colar na própria pasta, sem repetir a consulta de conflitos no disco.
        let mover = eff == DROPEFFECT_MOVE;
        if let Some(flags) = flags_colagem(&paths, folder, mover) {
            let pedidos = paths.into_iter().map(|origem| crate::conflito::Pedido { origem, pasta: folder.to_string(), novo: None, mover }).collect();
            crate::conflito::em_segundo_plano(h, flags, pedidos);
            if mover {
                let _ = OleSetClipboard(None);
            }
            return S_OK;
        }
        let t: IDropTarget = match shellmenu::get_ui_object(h, &[folder.to_string()]) {
            Ok(t) => t,
            Err(e) => return e.code(),
        };
        let p0 = POINTL { x: 0, y: 0 };
        let mut e = eff;
        let keys = MODIFIERKEYS_FLAGS(1);
        if t.DragEnter(&d, keys, p0, &mut e).is_ok() && e != DROPEFFECT_NONE {
            e = eff;
            match t.Drop(&d, keys, p0, &mut e) {
                Ok(()) => S_OK,
                Err(x) => x.code(),
            }
        } else {
            let _ = t.DragLeave();
            E_FAIL
        }
    }
}

// ---- arrastar para fora
fn attach_drag_image(d: &IDataObject, path: &str) {
    unsafe {
        let Ok(helper) = CoCreateInstance::<_, IDragSourceHelper>(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) else { return };
        let px = (icon() * s().scale) as i32;
        let w = wz(path);
        let Ok(f) = SHCreateItemFromParsingName::<_, _, IShellItemImageFactory>(pc(&w), None) else { return };
        let Ok(hb) = f.GetImage(SIZE { cx: px, cy: px }, SIIGBF_RESIZETOFIT) else { return };
        let mut bm = BITMAP::default();
        GetObjectW(hb, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
        let di = SHDRAGIMAGE { sizeDragImage: SIZE { cx: bm.bmWidth, cy: bm.bmHeight.abs() }, ptOffset: POINT { x: bm.bmWidth / 2, y: bm.bmHeight.abs() / 2 }, hbmpDragImage: hb, crColorKey: COLORREF(0xFFFFFFFF) };
        if helper.InitializeFromBitmap(&di, d).is_err() {
            let _ = DeleteObject(hb); // o helper passa a ser dono do bitmap só se aceitar
        }
    }
}
pub fn start_drag_out() {
    let paths = selected_paths();
    if paths.is_empty() {
        return;
    }
    // Lixeira (Discord, #199): o objeto da própria Lixeira, que leva o nome original; o dos arquivos $Rxxxx soltos
    // "devolvia" o arquivo com o nome de dentro dela
    let d = if s().tag_view == VIEW_TRASH { crate::pasta::trash_data_object(&paths).ok_or(Error::from(E_FAIL)) } else { shellmenu::get_ui_object::<IDataObject>(s().hwnd, &paths) };
    let Ok(d) = d else { return };
    unsafe {
        let _ = ReleaseCapture();
        s().drag = Drag::None;
        attach_drag_image(&d, &paths[0]);
        // assíncrono, como o Explorador faz: a pasta que recebe copia numa thread dela; sem isso o alvo do Windows
        // copiava dentro do Drop e o Finder (origem e, no Finder, também o destino) parava até o fim (Discord)
        if let Ok(a) = d.cast::<IDataObjectAsyncCapability>() {
            let _ = a.SetAsyncMode(true);
        }
        s().own_drag = true;
        let _ = SHDoDragDrop(s().hwnd, &d, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        s().own_drag = false;
    }
    set_drop_feedback(&spot());
}
