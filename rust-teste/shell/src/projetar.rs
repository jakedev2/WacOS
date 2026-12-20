//! Win+P ("Projetar": só a tela do PC, duplicar, estender, só a segunda tela) no menu do Mac, no canto da Central de
//! Controle (no Mac, o Espelhamento de Tela fica lá). O modo atual leva o visto; a escolha vai para o Windows pelo
//! SetDisplayConfig (as mesmas quatro topologias do painel dele, que lembra a configuração de cada uma). Com um monitor
//! só, os modos de dois monitores ficam apagados. `projetar_mac=1` liga; desligado por padrão; fora do Leopard.
use comum::ctxmenu::{self, Item};
use comum::windows::Win32::Devices::Display::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::*;

use crate::{liquid, log, menubar, shell};

pub fn ligado() -> bool {
    shell::setting("projetar_mac", "0") == "1" && !liquid::leopard()
}
/// as quatro topologias, na ordem do Win+P do Windows (id do menu = índice + 1)
const TOPOLOGIAS: [SET_DISPLAY_CONFIG_FLAGS; 4] = [SDC_TOPOLOGY_INTERNAL, SDC_TOPOLOGY_CLONE, SDC_TOPOLOGY_EXTEND, SDC_TOPOLOGY_EXTERNAL];
/// o modo de agora (0..3) pela topologia que o Windows guardou; None se não souber
pub fn atual() -> Option<usize> {
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut np, &mut nm).is_err() {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        let mut topo = DISPLAYCONFIG_TOPOLOGY_ID::default();
        if QueryDisplayConfig(QDC_DATABASE_CURRENT, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), Some(&mut topo)).is_err() {
            return None;
        }
        Some(match topo {
            DISPLAYCONFIG_TOPOLOGY_INTERNAL => 0,
            DISPLAYCONFIG_TOPOLOGY_CLONE => 1,
            DISPLAYCONFIG_TOPOLOGY_EXTEND => 2,
            DISPLAYCONFIG_TOPOLOGY_EXTERNAL => 3,
            _ => return None,
        })
    }
}
pub fn monitores() -> i32 {
    unsafe { GetSystemMetrics(SM_CMONITORS) }
}
/// como o "Espelhar Tela" da Central de Controle do Mac: os modos com o símbolo da tela e o visto no atual, e
/// "Ajustes de Tela…" no fim
pub fn itens(atual: Option<usize>, dois: bool) -> Vec<Item> {
    let nomes = [tr("Somente a Tela do PC"), tr("Duplicar"), tr("Estender as Telas"), tr("Somente a Segunda Tela")];
    let simbolos = [0xE7F8u16, 0xE8C8, 0xE7F4, 0xE7F4];
    let mut v: Vec<Item> = nomes.into_iter().enumerate().map(|(i, n)| Item::new(n, i as i32 + 1).icon(simbolos[i]).checked(atual == Some(i)).disabled(!dois && i != 0)).collect();
    v.push(Item::sep());
    v.push(Item::new(tr("Ajustes de Tela…"), 9).icon(0xE713));
    v
}
pub fn abrir() {
    let p = unsafe {
        let mut c = POINT::default();
        let _ = GetCursorPos(&mut c);
        let mon = MonitorFromPoint(c, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let k = crate::ui::scale_mon(mon);
        // no canto da Central de Controle (o menu se ajusta para dentro da tela)
        POINT { x: mi.rcMonitor.right - (240.0 * k) as i32, y: mi.rcMonitor.top + menubar::height_on(mon) }
    };
    let dono = crate::winx::dono_na_frente(p);
    let id = ctxmenu::show_items(dono, p, &itens(atual(), monitores() > 1 || atual().is_some_and(|a| a != 0)));
    crate::winx::esconde_dono(dono);
    if id == 9 {
        shell::open_settings("ms-settings:display");
    }
    if (1..=4).contains(&id) {
        aplicar(id as usize - 1);
    }
}
/// um dos quatro modos (0 só a tela do PC, 1 duplicar, 2 estender, 3 só a segunda) pelo SetDisplayConfig; também o
/// Espelhamento de Tela da Central (espelhar.rs)
pub fn aplicar(modo: usize) {
    let Some(t) = TOPOLOGIAS.get(modo) else { return };
    let r = unsafe { SetDisplayConfig(None, None, *t | SDC_APPLY) };
    log!("projetar: modo {modo} (resultado {r})");
}
