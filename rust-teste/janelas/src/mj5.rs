// macjanela.cpp, parte 5: refazer a linha das abas, a subclass da janela do app (OwnerProc), anexar e soltar, e o modo
// leve das janelas de barra própria (cantos do DWM, contorno, animação de maximizar).

/// maximizada, o Chrome não muda de tamanho: a linha das abas só se refaz trocando o estado (restaurar e maximizar de
/// novo com a janela escondida; ela reaparece 150 ms depois)
unsafe extern "system" fn refaz_mostra(h: HWND, _: u32, id: usize, _: u32) {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda((), || {
        let _ = KillTimer(h, id);
        let off: i32 = 0;
        let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &off as *const _ as *const _, 4);
    })
}
unsafe extern "system" fn titulo_atrasado(h: HWND, _: u32, id: usize, _: u32) {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda((), || {
        let _ = KillTimer(h, id);
        if let Some(i) = info_subclass(h) {
            i.titulo_at = tick();
            paint_nc(i);
            paint(i);
        }
    })
}
pub fn refaz_maximizada(h: HWND) {
    if !zoomed(h) || iconic(h) {
        return;
    }
    unsafe {
        let on: i32 = 1;
        let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &on as *const _ as *const _, 4);
        let _ = ShowWindow(h, SW_RESTORE);
        let _ = ShowWindow(h, SW_MAXIMIZE);
        SetTimer(h, 0x4D5A, 150, Some(refaz_mostra));
    }
}
/// o Chrome refaz a barra com a área nova (só uma mudança de tamanho de verdade refaz a linha das abas: 1 px a mais e
/// de volta)
pub fn refaz_barra(h: HWND) {
    if iconic(h) || !visible(h) {
        return;
    }
    unsafe {
        if zoomed(h) {
            if GetForegroundWindow() == h {
                refaz_maximizada(h);
            } else {
                let _ = SetPropW(h, w!("MacJanelaRefazer"), HANDLE(1 as *mut _)); // na próxima ativação (leve_proc)
            }
            return;
        }
        let wr = win_rect(h);
        let f = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        let _ = SetWindowPos(h, None, 0, 0, wr.right - wr.left + 1, wr.bottom - wr.top, f);
        let _ = SetWindowPos(h, None, 0, 0, wr.right - wr.left, wr.bottom - wr.top, f);
    }
}
/// arrastando: a janela não sobe por cima da barra de menus (como no Mac)
pub unsafe fn clamp_top_drag(h: HWND, r: *mut RECT) -> bool {
    let rr_ = &mut *r;
    // o monitor do PONTEIRO (Giloca, zuno: o Brave e as outras janelas não passavam para um monitor em cima do outro).
    // Pelo retângulo, enquanto a janela estava presa embaixo da barra de menus a maior parte dela continuava no monitor
    // de baixo e a trava nunca soltava
    let mut c = POINT::default();
    let com_ponteiro = GetCursorPos(&mut c).is_ok();
    let hm = if com_ponteiro { MonitorFromPoint(c, MONITOR_DEFAULTTONEAREST) } else { MonitorFromRect(rr_, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(hm, &mut mi).as_bool() {
        return false;
    }
    if mi.rcWork.top <= mi.rcMonitor.top {
        return false; // nada reservado em cima (barra escondida)
    }
    let wr = win_rect(h);
    let mut vis = RECT::default();
    if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut vis as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
        vis = wr;
    }
    let top = rr_.top + (vis.top - wr.top); // topo visível (sem a borda invisível)
    if top >= mi.rcWork.top {
        return false;
    }
    // o topo já passou da borda de cima deste monitor e lá em cima há outro monitor: a janela está indo (ou vindo) para
    // ele, como no Mac (a barra de menus só segura a janela dentro da tela dela)
    if com_ponteiro && top < mi.rcMonitor.top && MonitorFromPoint(POINT { x: c.x, y: top }, MONITOR_DEFAULTTONULL).0 as isize != 0 {
        return false;
    }
    let dy = mi.rcWork.top - top;
    rr_.top += dy;
    rr_.bottom += dy;
    true
}
fn reg_static(nome: &'static str, slot: &'static AtomicU32) -> u32 {
    let v = slot.load(Ordering::SeqCst);
    if v != 0 {
        return v;
    }
    let v = reg_msg(nome);
    slot.store(v, Ordering::SeqCst);
    v
}
static MSG_SETTINGS: AtomicU32 = AtomicU32::new(0);
/// a janela pediu atenção (pisca do Windows, uma notificação): o Shell avisa quando o pulo está desligado
static MSG_PISCOU: AtomicU32 = AtomicU32::new(0);
static MSG_SHOW: AtomicU32 = AtomicU32::new(0);
static MSG_MOVE: AtomicU32 = AtomicU32::new(0);
pub unsafe extern "system" fn owner_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM, _id: usize, rf_: usize) -> LRESULT {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda(LRESULT(0), || {
        let i = &mut *(rf_ as *mut Info);
        if m == WM_PAINT && GetPropW(h, w!("MacJanelaPintando")).0 as isize == 1 {
            // pintou: aparece em ~2 quadros (só a 1ª pintura conta)
            let _ = SetPropW(h, w!("MacJanelaPintando"), HANDLE(2 as *mut _));
            SetTimer(h, 0x4D50, 34, Some(uncloak_shown));
        }
        let undo = G_MSG_UNDO.load(Ordering::SeqCst);
        let zoom = G_MSG_ZOOM.load(Ordering::SeqCst);
        let tile = G_MSG_TILE.load(Ordering::SeqCst);
        if m == undo && undo != 0 && G_PROPRIO.load(Ordering::SeqCst) {
            return LRESULT(1); // app do WacOS: a barra fica (o Shell saindo não a tira)
        }
        if m == undo && undo != 0 {
            stop_show_hook();
            detach(h, rf_ as *mut Info);
            return LRESULT(1);
        }
        let msg_settings = reg_static("ShellAjustesMudaram", &MSG_SETTINGS); // tema trocado (Leopard, Tahoe…): redesenha já
        if m == msg_settings && msg_settings != 0 {
            semaforo::ler(true);
            tema_tahoe_f(true);
            apply_colors(i);
            if !i.custom {
                let c2: u32 = if leopard::on() { 3 } else { 2 };
                let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &c2 as *const _ as *const _, 4);
            }
            // o tema pode ter mudado a altura da barra (Leopard: 22): refaz a moldura e reposiciona a faixa
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            paint(i);
        }
        let msg_piscou = reg_static("ShellJanelaPiscou", &MSG_PISCOU);
        if m == msg_piscou && msg_piscou != 0 {
            // "Pular quando chega uma notificação" desligado: o pisca do Windows não acende e apaga os botões da janela
            i.pisca_ate = tick().wrapping_add(3000);
        }
        // barra própria: o mouse em cima dos botões do Windows escondidos (fora da faixa, numa linha que sobrou) nem chega
        // ao app. O Chrome acendia o Fechar por baixo (o risco vermelho no canto) e um clique ali podia fechá-lo: o
        // Windows trata como barra de título (arrastar, duplo clique amplia, botão direito abre o menu da janela)
        if (WM_NCMOUSEMOVE..=WM_NCXBUTTONDBLCLK).contains(&m) && i.custom && !i.recusa && !i.overlay.0.is_null() && visible(i.overlay) {
            MEDINDO_BOTOES.store(true, Ordering::SeqCst);
            let ht = SendMessageW(h, WM_NCHITTEST, WPARAM(0), l).0 as u32;
            MEDINDO_BOTOES.store(false, Ordering::SeqCst);
            if matches!(ht, HTCLOSE | HTMAXBUTTON | HTMINBUTTON) {
                return DefWindowProcW(h, m, WPARAM(HTCAPTION as usize), l);
            }
        }
        // Leopard: a barra de título do 10.5 tem 22 pt (a do Windows, 31): a área do programa sobe
        if m == WM_NCCALCSIZE && w_.0 != 0 && leopard::on() && !i.custom && !i.tool && !zoomed(h) && !controles::is_alert(h) && get_style(h) as u32 & WS_CAPTION.0 == WS_CAPTION.0 && GetMenu(h).0.is_null() {
            let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
            let wtop = p.rgrc[0].top; // o topo da janela proposto
            let r = DefSubclassProc(h, m, w_, l);
            let want = wtop + (22.0 * GetDpiForWindow(h) as f32 / 96.0).round() as i32;
            if p.rgrc[0].top > want {
                p.rgrc[0].top = want;
            }
            return r;
        }
        let msg_show = reg_static("MacJanelaMostrar", &MSG_SHOW); // o Shell terminou a animação do ampliar
        if m == msg_show && msg_show != 0 {
            zoom_show(h);
            return LRESULT(1);
        }
        let msg_move = reg_static("MacJanelaMover", &MSG_MOVE); // o Shell: volta para a área (limites)
        if m == msg_move && msg_move != 0 {
            // wParam: quanto desce (px, com sinal); lParam: altura nova da janela inteira
            let wr = win_rect(h);
            let dy = w_.0 as isize as i32;
            let mut nh = l.0 as i32;
            if nh <= 0 {
                nh = wr.bottom - wr.top;
            }
            move_animated(i, RECT { left: wr.left, top: wr.top + dy, right: wr.right, bottom: wr.top + dy + nh }); // a foto desliza
            return LRESULT(1);
        }
        if m == tile && tile != 0 {
            // o Shell encaixou a janela arrastada até a borda. w = l = 0: preencher (o "ampliar"); senão o retângulo visível
            // pedido: l = esquerda/topo, w = direita/baixo (16 bits cada)
            let mut s = i.last_start; // do arrasto que acabou agora
            if s.right <= s.left || tick().wrapping_sub(i.last_start_at) > 3000 {
                s = win_rect(h);
            }
            if w_.0 == 0 && l.0 == 0 {
                if i.custom {
                    if !zoomed(h) {
                        let _ = ShowWindow(h, SW_MAXIMIZE);
                    }
                    i.tiled = false;
                    return LRESULT(1);
                }
                if !i.zoomed {
                    i.before = s;
                    toggle_zoom(i);
                    i.before = s;
                }
                i.tiled = false;
                return LRESULT(1);
            }
            let t = RECT { left: loword(l.0 as usize) as i16 as i32, top: hiword(l.0 as usize) as i16 as i32, right: loword(w_.0) as i16 as i32, bottom: hiword(w_.0) as i16 as i32 };
            if !i.tiled && !i.zoomed {
                i.before = s;
            }
            if i.zoomed {
                i.zoomed = false;
                let _ = RemovePropW(h, w!("MacJanelaAmpliada"));
            }
            if zoomed(h) {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let (il, it, ir, ib) = insets(i); // bordas invisíveis ficam para fora, como no ampliar
            let _ = SetWindowPos(h, None, t.left - il, t.top - it, (t.right - t.left) + il + ir, (t.bottom - t.top) + it + ib, SWP_NOZORDER | SWP_NOACTIVATE);
            {
                // tamanho mínimo maior que o quarto: nos cantos de baixo/direita a janela saía da tela (#205); sobe até caber
                let now = win_rect(h);
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(MonitorFromRect(&t, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
                    let dy = if now.bottom - ib > t.bottom && t.bottom >= mi.rcWork.bottom { t.bottom - (now.bottom - ib) } else { 0 };
                    let dx = if now.right - ir > t.right && t.right >= mi.rcWork.right { t.right - (now.right - ir) } else { 0 };
                    if dx != 0 || dy != 0 {
                        let _ = SetWindowPos(h, None, now.left + dx, now.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
            }
            i.tiled = true;
            update_shadow(i);
            return LRESULT(1);
        }
        if m == zoom && zoom != 0 && w_.0 == 2 {
            fix_oversize(i); // grande demais
            return LRESULT(1);
        }
        if m == WM_PAINT && !i.custom && i.pintou_at == 0 {
            i.pintou_at = tick() | 1;
        }
        if m == WM_PAINT && !i.custom && i.need_color {
            // o app acabou de desenhar: a cor já está na imagem dele
            let r = DefSubclassProc(h, m, w_, l);
            sample_own_dc(i);
            return r;
        }
        // pedido de maximizar pelo menu do sistema (Alt+Espaço, Win+↑ do Windows, atalho do app): vira o "ampliar" ANTES de
        // o Windows maximizar (pelo WM_SIZE a janela aparecia um quadro maximizada: o "salto" do OBS)
        if m == WM_SYSCOMMAND && (w_.0 & 0xFFF0) as u32 == SC_MAXIMIZE && !i.custom && !zoomed(h) && !iconic(h) && i.style as u32 & WS_MAXIMIZEBOX.0 != 0 && zoom != 0 && (i.zoomed || comum::ampliacao::cantos_ao_maximizar()) {
            toggle_zoom(i);
            return LRESULT(0);
        }
        // ampliada com cantos não é maximizada para o Windows: o SC_RESTORE tem de desfazer o ampliar
        if m == WM_SYSCOMMAND && (w_.0 & 0xFFF0) as u32 == SC_RESTORE && !i.custom && i.zoomed && !iconic(h) {
            toggle_zoom(i);
            return LRESULT(0);
        }
        if m == zoom && zoom != 0 && i.custom {
            // barra própria: Win+↑/↓ do Shell maximiza de verdade (w = 0)
            if w_.0 == 0 && !comum::ampliacao::alternar_cantos(h, false) {
                let _ = ShowWindow(h, if zoomed(h) { SW_RESTORE } else { SW_MAXIMIZE });
            }
            return LRESULT(1);
        }
        if m == zoom && zoom != 0 {
            if w_.0 == 1 && !zoomed(h) {
                return LRESULT(1);
            }
            if w_.0 == 1 && !i.zoomed && !comum::ampliacao::cantos_ao_maximizar() {
                fix_oversize(i);
                return LRESULT(1);
            }
            // w = 1: o app (ou o Windows) maximizou; vira o "ampliar" com cantos. w = 0: alternar (Win+↑/↓ do Shell)
            if w_.0 == 1 && zoomed(h) {
                if i.zoomed {
                    // já estava ampliada e o app pediu maximizar de novo (duplo clique): volta ao tamanho de antes
                    let _ = ShowWindow(h, SW_RESTORE);
                    i.zoomed = false;
                    let _ = RemovePropW(h, w!("MacJanelaAmpliada"));
                    let b = i.before;
                    let _ = SetWindowPos(h, None, b.left, b.top, b.right - b.left, b.bottom - b.top, SWP_NOZORDER | SWP_NOACTIVATE);
                } else {
                    toggle_zoom(i);
                }
            } else if i.style as u32 & WS_MAXIMIZEBOX.0 != 0 || i.zoomed {
                toggle_zoom(i);
            }
            return LRESULT(1);
        }
        match m {
            WM_WINDOWPOSCHANGED => {
                let r = DefSubclassProc(h, m, w_, l);
                let wp = &*(l.0 as *const WINDOWPOS);
                // depois desta mensagem: redimensionar aqui dentro deixava o app desenhando no tamanho antigo
                if wp.flags.0 & SWP_NOSIZE.0 == 0 && zoom != 0 {
                    let _ = PostMessageW(h, zoom, WPARAM(2), LPARAM(0));
                }
                // barra própria só mudando de lugar (arrastando): a faixa anda junto, sem redesenhar
                let wr = win_rect(h);
                let (dx, dy) = (wr.left - i.last_pos.x, wr.top - i.last_pos.y);
                let sem_tam = wp.flags.0 & SWP_NOSIZE.0 != 0;
                let especiais = wp.flags.0 & (SWP_SHOWWINDOW.0 | SWP_HIDEWINDOW.0 | SWP_FRAMECHANGED.0) != 0;
                let so = i.custom && sem_tam && !especiais && i.last_pos.x != i32::MIN && (dx != 0 || dy != 0) && visible(i.overlay);
                i.last_pos = POINT { x: wr.left, y: wr.top };
                if so {
                    // a faixa filha já andou junto com o app; anda só a janelinha das miniaturas (ou a faixa solta)
                    let mv = if i.filho { i.minis } else { i.overlay };
                    if visible(mv) {
                        let ov = win_rect(mv);
                        let _ = SetWindowPos(mv, None, ov.left + dx, ov.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                    }
                    update_shadow(i);
                    if wp.flags.0 & SWP_NOZORDER.0 == 0 {
                        keep_above(i);
                    }
                    return r;
                }
                // barra própria só mudando de ordem (cada troca de foco): a faixa é filha e já veio junto
                if i.custom && i.filho && sem_tam && dx == 0 && dy == 0 && !especiais && visible(i.overlay) {
                    if wp.flags.0 & SWP_NOZORDER.0 == 0 {
                        update_shadow(i);
                        keep_above(i);
                        if !i.cromo && botoes_winui(h, !i.recusa) {
                            i.n_regiao += 1;
                        }
                        if !faixa_no_topo(i) {
                            i.n_topo += 1;
                            let _ = SetWindowPos(i.overlay, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                        }
                    }
                    return r;
                }
                apply_region(i);
                place_overlay(i);
                update_shadow(i);
                if wp.flags.0 & SWP_NOZORDER.0 == 0 {
                    keep_above(i);
                }
                r
            }
            WM_NCHITTEST => {
                // o recorte corta a borda invisível de redimensionar: os 6 px de dentro da janela fazem esse papel
                let r = DefSubclassProc(h, m, w_, l);
                // barra do Windows (modo 1): os botões do Windows estão escondidos e os do Mac são da faixa. Ali o Windows
                // ainda respondia "fechar"/"ampliar" e pintava o botão aceso com o mouse por perto (o × vermelho no canto
                // do WinBox maximizado, michitta no Discord): vira barra de título
                if !i.custom && matches!(r.0 as u32, HTCLOSE | HTMAXBUTTON | HTMINBUTTON | HTHELP) {
                    return LRESULT(HTCAPTION as isize);
                }
                // barra própria (Chromium/Electron): os botões do Windows ficam embaixo da faixa. Se o mouse chegar neles por
                // fora dela (uma linha que sobrou, a faixa um instante atrás das filhas do app), o Windows não mostra a dica
                // "Close" nem leva o clique ao Fechar escondido. Com a faixa recusada/escondida, os do Windows valem
                if i.custom && !i.recusa && !i.overlay.0.is_null() && visible(i.overlay) && !MEDINDO_BOTOES.load(Ordering::SeqCst) && matches!(r.0 as u32, HTCLOSE | HTMAXBUTTON | HTMINBUTTON) {
                    return LRESULT(HTCAPTION as isize);
                }
                if i.rgn.cx == 0 || get_style(h) as u32 & WS_THICKFRAME.0 == 0 {
                    return r;
                }
                let rv = r.0 as u32;
                if rv != HTCLIENT && rv != HTCAPTION && rv != HTNOWHERE && rv != HTSYSMENU && rv != HTMENU {
                    return r;
                }
                let p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                let wr = win_rect(h);
                let (il, it, ir, ib) = insets(i);
                let f = RECT { left: wr.left + il, top: wr.top + it, right: wr.right - ir, bottom: wr.bottom - ib };
                let sc = scale(h);
                let (e, c) = ((6.0 * sc) as i32, (14.0 * sc) as i32);
                let (lf, rt, tp, bt) = (p.x < f.left + e, p.x >= f.right - e, p.y < f.top + (4.0 * sc) as i32, p.y >= f.bottom - e);
                let (lc, rc, tc, bc) = (p.x < f.left + c, p.x >= f.right - c, p.y < f.top + c, p.y >= f.bottom - c);
                let ht = if (tp && lc) || (lf && tc) {
                    HTTOPLEFT
                } else if (tp && rc) || (rt && tc) {
                    HTTOPRIGHT
                } else if (bt && lc) || (lf && bc) {
                    HTBOTTOMLEFT
                } else if (bt && rc) || (rt && bc) {
                    HTBOTTOMRIGHT
                } else if lf {
                    HTLEFT
                } else if rt {
                    HTRIGHT
                } else if bt {
                    HTBOTTOM
                } else if tp {
                    HTTOP
                } else {
                    return r;
                };
                LRESULT(ht as isize)
            }
            WM_SIZE => {
                let r = DefSubclassProc(h, m, w_, l);
                if w_.0 as u32 == SIZE_MAXIMIZED && zoom != 0 {
                    let _ = PostMessageW(h, zoom, WPARAM(1), LPARAM(0)); // depois desta mensagem: vira "ampliar"
                }
                if i.custom {
                    i.layout_at = 0; // a barra do app se rearruma no tamanho novo: mede de novo
                    i.size_at = tick() | 1;
                    i.fast_until = tick().wrapping_add(900);
                    if w_.0 as u32 == SIZE_RESTORED {
                        // !28: só ao restaurar zera as recusas; em todo WM_SIZE anulava a trava anti-pisca (recusa_pausa_ate)
                        i.recusa_n = 0;
                        i.recusa_trocas = 0;
                    }
                    if !i.overlay.0.is_null() {
                        SetTimer(i.overlay, 1, RELE_COR_MS, None);
                    }
                    return r; // faixa e sombra: o WM_WINDOWPOSCHANGED já refaz
                }
                apply_region(i);
                place_overlay(i);
                update_shadow(i);
                r
            }
            WM_ENTERSIZEMOVE => {
                i.moving = true;
                i.move_start = win_rect(h);
                if i.custom || !pinta_barra_na_faixa(h) {
                    hide_corners(i); // a moldura atrasaria um quadro atrás da janela; volta no fim
                }
                patch_wobble();
                DefSubclassProc(h, m, w_, l)
            }
            WM_MOVING => {
                // o encaixe nas bordas (prévia e soltar) é do Shell, igual para todas as janelas
                let clamped = l.0 != 0 && clamp_top_drag(h, l.0 as *mut RECT);
                // arrastou uma janela encaixada ou ampliada: volta ao tamanho de antes, presa no mesmo ponto do mouse
                let (bw, bh) = (i.before.right - i.before.left, i.before.bottom - i.before.top);
                if !(i.tiled || i.zoomed) || i.style as u32 & WS_THICKFRAME.0 == 0 || bw <= 0 || bh <= 0 {
                    if clamped {
                        return LRESULT(1);
                    }
                    return DefSubclassProc(h, m, w_, l);
                }
                let r = &mut *(l.0 as *mut RECT);
                let s = i.move_start;
                let mut c = POINT::default();
                let _ = GetCursorPos(&mut c);
                let fx = (c.x - s.left) as f32 / (s.right - s.left).max(1) as f32;
                let (left, top) = (c.x - (fx * bw as f32) as i32, r.top);
                *r = RECT { left, top, right: left + bw, bottom: top + bh };
                clamp_top_drag(h, r);
                i.move_start = *r;
                i.tiled = false;
                if i.zoomed {
                    i.zoomed = false;
                    let _ = RemovePropW(h, w!("MacJanelaAmpliada"));
                }
                LRESULT(1)
            }
            WM_EXITSIZEMOVE => {
                // o usuário arrastou ou redimensionou
                i.moving = false;
                let wr = win_rect(h);
                let moved = wr.right - wr.left == i.move_start.right - i.move_start.left && wr.bottom - wr.top == i.move_start.bottom - i.move_start.top;
                if i.zoomed {
                    let z = zoom_rect(i);
                    if z != wr {
                        i.zoomed = false;
                        let _ = RemovePropW(h, w!("MacJanelaAmpliada"));
                    }
                }
                if !moved {
                    i.tiled = false; // redimensionou: deixa de estar encaixada
                } else {
                    i.last_start = i.move_start; // o Shell pode encaixar logo depois (MacJanelaEncaixar)
                    i.last_start_at = tick();
                }
                if i.custom && !i.overlay.0.is_null() {
                    place_overlay(i); // pinta de novo no lugar final
                    i.fast_until = tick().wrapping_add(500);
                    SetTimer(i.overlay, 1, 33, None);
                }
                update_shadow(i);
                DefSubclassProc(h, m, w_, l)
            }
            WM_SHOWWINDOW => {
                let r = DefSubclassProc(h, m, w_, l);
                if w_.0 == 0 {
                    for x in [i.overlay, i.minis, i.shadow.wnd] {
                        if !x.0.is_null() {
                            let _ = ShowWindow(x, SW_HIDE);
                        }
                    }
                    hide_corners(i);
                } else {
                    // Issue #143: restaurada do Dock, a janela nativa aparecia com cantos quadrados e sem o semáforo por ~0,5 s
                    // (o recorte e a barra só voltavam num WM_SIZE/timer depois). Refaz o recorte e a barra já ao mostrar.
                    if !i.custom && !iconic(h) {
                        apply_region(i);
                        paint(i);
                    }
                    place_overlay(i);
                    update_shadow(i);
                }
                r
            }
            WM_NCPAINT if !i.custom && i.rgn.cx != 0 => {
                // O programa precisa desenhar o menu inteiro antes de receber o destaque do mouse.
                if !GetMenu(h).0.is_null() {
                    let r = DefSubclassProc(h, m, w_, l);
                    if let Some(atual) = info_of(h) {
                        paint_nc(atual);
                    }
                    return r;
                }
                paint_nc(i);
                LRESULT(0)
            }
            WM_NCACTIVATE => {
                // o pisca do Windows alterna ativo/inativo para chamar atenção: com o pulo da notificação desligado a
                // janela de trás fica apagada em vez de acender e apagar os três botões
                let piscando = i.pisca_ate != 0 && (tick().wrapping_sub(i.pisca_ate) as i32) < 0;
                let ativo = if piscando && GetForegroundWindow() != h { false } else { w_.0 != 0 };
                if !i.custom && i.rgn.cx != 0 {
                    // Com menu local, o app também pinta a ativação dos itens.
                    i.active = ativo;
                    DefSubclassProc(h, m, w_, if GetMenu(h).0.is_null() { LPARAM(-1) } else { l });
                    let Some(i) = info_of(h) else { return LRESULT(1) };
                    paint_nc(i);
                    paint(i);
                    update_shadow(i);
                    if i.active && !i.overlay.0.is_null() {
                        i.need_color = true;
                        i.fast_until = tick().wrapping_add(700);
                        SetTimer(i.overlay, 1, RELE_COR_1_MS, None);
                    }
                    return LRESULT(1);
                }
                i.active = ativo;
                if i.custom {
                    // a cor lembrada do novo estado já neste quadro (antes ficava a do estado anterior até a leitura)
                    cores_do_estado(i, i.active);
                    evento_cor(i, if i.active { "ativar" } else { "desativar" });
                }
                paint(i);
                update_shadow(i);
                if i.active && !i.overlay.0.is_null() {
                    i.need_color = true; // relê a cor do app logo depois de ativar
                    i.fast_until = tick().wrapping_add(700);
                    SetTimer(i.overlay, 1, RELE_COR_1_MS, None);
                } else if i.custom && !i.overlay.0.is_null() {
                    i.fast_until = tick().wrapping_add(700); // barra própria: a cor de inativa, logo que o app repintar
                    SetTimer(i.overlay, 1, RELE_COR_1_MS, None);
                }
                // faixa filha: as cópias do ˅ e do grupo movido refeitas depois de o app repintar na cor nova (só no
                // Chromium: fora dele a foto é a janela inteira e o WinUI piscava a cada ativação)
                if i.filho && i.cromo && !i.overlay.0.is_null() {
                    i.recap_ate = tick().wrapping_add(500);
                    if !i.recap_on {
                        i.recap_on = true;
                        SetTimer(i.overlay, 11, REFOTO_MS, None);
                    }
                }
                DefSubclassProc(h, m, w_, l)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED if i.custom && !i.overlay.0.is_null() => {
                // o app trocou de tema (claro/escuro, cor de destaque): a cor lembrada do tema novo já neste quadro, e
                // relê a cor da barra a cada quadro por 1,5 s em vez de esperar a volta lenta do relógio (1,5 s ativa,
                // 4 s inativa)
                let antes = dark();
                if m == WM_SETTINGCHANGE && l.0 != 0 && PCWSTR(l.0 as *const u16).to_string().unwrap_or_default().eq_ignore_ascii_case("ImmersiveColorSet") {
                    dark_f(true);
                }
                if dark() != antes && !i.phoenix && cores_do_estado(i, i.active) {
                    paint(i);
                }
                evento_cor(i, "tema");
                i.fast_until = tick().wrapping_add(1500);
                SetTimer(i.overlay, 1, RELE_COR_1_MS, None);
                DefSubclassProc(h, m, w_, l)
            }
            WM_SETTEXT => {
                let antes = if i.custom && !i.phoenix && !i.overlay.0.is_null() { Some(window_text(h)) } else { None };
                let r = DefSubclassProc(h, m, w_, l);
                // barra própria: outro título é outra aba (Chromium, VS Code, Discord). A cor lembrada da aba já vai
                // neste quadro e a barra é relida a cada quadro até o app repintar (antes: a volta de 1,5 s)
                // (só a cada 1,5 s: a página que muda o título sem parar, contador ou relógio, não fica lendo a tela)
                if let Some(antes) = antes {
                    let agora = window_text(h);
                    if agora != antes {
                        if cor_do_titulo(i, &agora, i.active, dark()).is_some() && cores_do_estado(i, i.active) {
                            paint(i);
                        }
                        if tick().wrapping_sub(i.aba_at) > 1500 {
                            i.aba_at = tick();
                            evento_cor(i, "trocar de aba");
                            i.fast_until = tick().wrapping_add(500);
                            SetTimer(i.overlay, 1, RELE_COR_1_MS, None);
                        }
                    }
                }
                // o título mudando muitas vezes por segundo (a % do WinRAR e de instaladores, issue #491): no máximo um
                // desenho a cada 100 ms; o último sai pelo timer
                let agora = tick();
                if agora.wrapping_sub(i.titulo_at) >= 100 {
                    i.titulo_at = agora;
                    paint_nc(i);
                    paint(i);
                } else {
                    SetTimer(h, 0x4D54, 110, Some(titulo_atrasado));
                }
                r
            }
            WM_DPICHANGED => {
                let r = DefSubclassProc(h, m, w_, l);
                place_overlay(i);
                r
            }
            WM_SETTINGCHANGE => {
                if l.0 != 0 && PCWSTR(l.0 as *const u16).to_string().unwrap_or_default().eq_ignore_ascii_case("ImmersiveColorSet") {
                    dark_f(true);
                    apply_colors(i);
                    paint(i);
                    // o app repinta no tema novo: a cor vem da imagem dele no WM_PAINT seguinte (no mesmo quadro), e a
                    // leitura da tela confere a cada volta do relógio enquanto não firmar
                    if !i.custom && !i.tool {
                        i.need_color = true;
                        if !i.overlay.0.is_null() {
                            i.fast_until = tick().wrapping_add(700);
                            SetTimer(i.overlay, 1, RELE_COR_1_MS, None);
                        }
                    }
                }
                DefSubclassProc(h, m, w_, l)
            }
            WM_GETMINMAXINFO => {
                // sem WS_MAXIMIZEBOX/WS_SYSMENU o Windows maximiza sobre o monitor inteiro: maximizado = área de trabalho
                let r = DefSubclassProc(h, m, w_, l);
                if i.custom {
                    return r;
                }
                // issue #378: jogo/emulador que tira a barra de título e maximiza para a tela cheia sem borda: monitor inteiro
                if (GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0) != WS_CAPTION.0 {
                    return r;
                }
                let mm = &mut *(l.0 as *mut MINMAXINFO);
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
                    let r = area_maximizada(h, mi.rcWork);
                    mm.ptMaxPosition = POINT { x: r.left - mi.rcMonitor.left, y: r.top - mi.rcMonitor.top };
                    mm.ptMaxSize = POINT { x: r.right - r.left, y: r.bottom - r.top };
                }
                r
            }
            // Mesa e Dock: preencher, minimizar ou nada no lugar do zoom (o padrão continua o zoom abaixo)
            WM_NCLBUTTONDBLCLK if w_.0 as u32 == HTCAPTION && !i.custom && comum::ampliacao::duplo_clique_barra(i.owner, i.style as u32) => LRESULT(0),
            WM_NCLBUTTONDBLCLK if w_.0 as u32 == HTCAPTION && i.style as u32 & WS_MAXIMIZEBOX.0 != 0 && !i.custom => {
                // sem o botão de maximizar do Windows: o duplo clique na barra continua maximizando
                toggle_zoom(i);
                LRESULT(0)
            }
            WM_NCDESTROY => {
                // a faixa filha já foi destruída junto; a faixa solta (popup) ainda pode estar viva com GWLP_USERDATA = ip
                if !i.overlay.0.is_null() {
                    comum::util::set_wlp(i.overlay, GWLP_USERDATA, 0);
                    for tid in [1usize, 7, 9, 11, 12, 13] {
                        let _ = KillTimer(i.overlay, tid);
                    }
                    if !i.filho && IsWindow(i.overlay).as_bool() {
                        let _ = DestroyWindow(i.overlay);
                    }
                    i.overlay = HWND::default();
                }
                if !i.minis.0.is_null() {
                    if IsWindow(i.minis).as_bool() {
                        let _ = DestroyWindow(i.minis);
                    }
                    i.minis = HWND::default();
                }
                if i.filho {
                    dc_soltar(i);
                }
                for th in [&mut i.th_grupo, &mut i.th_seta] {
                    if *th != 0 {
                        let _ = DwmUnregisterThumbnail(*th);
                        *th = 0;
                    }
                }
                i.shadow.destroy();
                for c in i.corner.iter_mut() {
                    if !c.0.is_null() {
                        let _ = DestroyWindow(*c);
                        *c = HWND::default();
                    }
                }
                let _ = RemovePropW(h, w!("MacJanelaMoldura"));
                if !i.preview.0.is_null() {
                    let _ = DestroyWindow(i.preview);
                    i.preview = HWND::default();
                }
                let r = DefSubclassProc(h, m, w_, l);
                let _ = RemoveWindowSubclass(h, Some(owner_proc), SUBCLASS_ID);
                for p in [PROP, prop_info(), PROP_MENU, w!("MacJanelaAmpliada")] {
                    let _ = RemovePropW(h, p);
                }
                drop(Box::from_raw(rf_ as *mut Info));
                r
            }
            _ => DefSubclassProc(h, m, w_, l),
        }
    })
}
static CLS_BARRA: AtomicBool = AtomicBool::new(false);
fn cria_fabricas() {
    if FAB.get().is_some() {
        return;
    }
    unsafe {
        let Ok(d2d) = D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) else { return };
        let Ok(dw) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else { return };
        let mut fam = "Segoe UI";
        let mut fc: Option<IDWriteFontCollection> = None;
        if dw.GetSystemFontCollection(&mut fc, false).is_ok() {
            if let Some(fc) = &fc {
                for n in ["SF Pro Text", "Inter", "Segoe UI Variable Text"] {
                    let (mut idx, mut ok) = (0u32, BOOL(0));
                    if fc.FindFamilyName(pc(&wz(n)), &mut idx, &mut ok).is_ok() && ok.as_bool() {
                        fam = n;
                        break;
                    }
                }
            }
        }
        let centro = |tf: &IDWriteTextFormat| {
            let _ = comum::cjk::alinhar(tf, DWRITE_TEXT_ALIGNMENT_CENTER);
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = comum::cjk::quebrar(tf, DWRITE_WORD_WRAPPING_NO_WRAP);
        };
        let tf = cjk::format(&dw, fam, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 13.0, "pt-br");
        if let Some(t) = &tf {
            centro(t);
            let tr_ = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let ell_ = dw.CreateEllipsisTrimmingSign(t).ok();
            let _ = t.SetTrimming(&tr_, ell_.as_ref());
        }
        let tf_leo = cjk::format(&dw, "Lucida Sans Unicode", DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 13.0, "pt-br");
        if let Some(t) = &tf_leo {
            centro(t);
        }
        let tf_tool = cjk::format(&dw, fam, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 12.0, "pt-br");
        if let Some(t) = &tf_tool {
            centro(t);
        }
        let tf_s1 = cjk::format(&dw, comum::tema::FONTE_SYSTEM1, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_STYLE_NORMAL, 12.0, "pt-br");
        if let Some(t) = &tf_s1 {
            centro(t);
        }
        let tf_integrada = cjk::format(&dw, "Segoe UI", DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 12.0, "pt-br");
        if let Some(t) = &tf_integrada {
            let _ = t.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = t.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            let ellipsis = dw.CreateEllipsisTrimmingSign(t).ok();
            let _ = t.SetTrimming(&trimming, ellipsis.as_ref());
        }
        *FAB.get() = Some(Fab { d2d, dw, tf, tf_integrada, tf_leo, tf_tool, tf_s1 });
    }
}
pub fn attach(h: HWND, mode: i32) {
    unsafe {
        if !CLS_BARRA.swap(true, Ordering::SeqCst) {
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(overlay_proc), hInstance: g_mod(), lpszClassName: w!("MacJanelaBarra"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        }
        cria_fabricas();
        // janela nova: lê o ajustes.txt agora, sem o valor que sobrou do cache de 3 s desta thread (o "Botões da janela à
        // direita" salvo antes de abrir a janela já vale nela)
        tema_tahoe_f(true);
        let ip = Box::into_raw(Box::new(Info::new(h)));
        let i = &mut *ip;
        i.style = get_style(h);
        // antes do subclass: o recorte pode ser calculado já na primeira mensagem
        i.tool = get_ex(h) as u32 & WS_EX_TOOLWINDOW.0 != 0;
        i.active = GetForegroundWindow() == h;
        let _ = SetPropW(h, PROP, HANDLE(1 as *mut _));
        let _ = SetPropW(h, prop_info(), HANDLE(ip as *mut _)); // o PrintWindow do Window Wobble acha o Info por aqui
        patch_wobble();
        sem_fantasma(); // o programa ganhou a barra do Mac: travado, fica com ela (sem a janela-fantasma do Windows)
        if !SetWindowSubclass(h, Some(owner_proc), SUBCLASS_ID, ip as usize).as_bool() {
            let _ = RemovePropW(h, PROP);
            let _ = RemovePropW(h, prop_info());
            drop(Box::from_raw(ip));
            return;
        }
        i.custom = mode == 2;
        i.aceita_integrada = mode == 1 && !i.tool && !own_app() && unified_bar(h) == 0;
        i.recusa = i.custom; // só desenha sobre uma barra própria depois de medir espaço para os botões
        let phoenix = i.custom && jogos::discord_phoenix(&class_name(h), &exe_name());
        i.phoenix = phoenix;
        if i.custom && !phoenix {
            // as cores lembradas deste programa: a faixa já abre na cor da barra dele, sem o cinza #202020 inicial
            for escuro in [false, true] {
                for ativa in [false, true] {
                    if let Some(c) = cores_lidas(h, ativa, escuro) {
                        let k = cores_k(ativa, escuro);
                        i.cores_mem[k] = c;
                        i.cores_ok[k] = true;
                    }
                }
            }
            let ativa = GetForegroundWindow() == h;
            cores_do_estado(i, ativa);
        }
        if i.custom {
            vigia_ordem_das_filhas();
        }
        if !i.custom {
            // WinUI com barra própria de altura padrão (iCloud, 14/12/2026): a filha dos botões do Windows cobre a
            // barra inteira (784x32 numa janela de 800) e desenha o título do app à esquerda e o fechar à direita,
            // por cima dos semáforos e do título do Mac. Escondida como no modo 2; o detach devolve
            if class_name(h) == "WinUIDesktopWin32WindowClass" {
                let _ = botoes_winui(h, true);
            }
            // sem título, ícone e botões do Windows (a barra fica só com a cor)
            let flags = WTNCA_NODRAWCAPTION | WTNCA_NODRAWICON | WTNCA_NOSYSMENU;
            let o = WTA_OPTIONS { dwFlags: flags, dwMask: flags };
            let _ = SetWindowThemeAttribute(h, WTA_NONCLIENT, &o as *const _ as *const _, std::mem::size_of::<WTA_OPTIONS>() as u32);
            SetWindowLongW(h, GWL_STYLE, i.style & !((WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_SYSMENU.0) as i32));
            // a barra de menus vai para a barra de menus do Shell (lá em cima), como no Mac
            i.menu = GetMenu(h);
            // menu desenhado pelo próprio app (owner-draw, sem texto: Adobe Acrobat, issue #486): a barra do Mac só
            // mostraria "?"; o menu fica na janela
            if !i.menu.0.is_null() && !menu_com_texto(i.menu) {
                i.menu = HMENU::default();
            }
            if !i.menu.0.is_null() {
                let _ = SetPropW(h, PROP_MENU, HANDLE(i.menu.0));
                let _ = SetMenu(h, None);
            }
            if i.tool {
                i.cap = rgb(0x2C, 0x2C, 0x2E); // plug-in: a barra escura das janelas de plug-in do Mac
                i.need_color = false;
            } else {
                i.cor_gravada = saved_color(h);
                i.cap = i.cor_gravada;
            }
            if visible(h) {
                i.pintou_at = tick() | 1; // já à mostra: a leitura da tela espera só o prazo de sample_caption
            }
            if i.cap == CLR_INVALID {
                i.cap = GetSysColor(COLOR_3DFACE); // fundo padrão das janelas
            }
            apply_colors(i);
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            // Firefox/Zen (Gecko): a moldura nova só vale para ele quando a janela se move; até lá o conteúdo ficava
            // deslocado, com uma faixa branca à direita e embaixo (o "Sobre o Firefox", #246). 1 px e de volta
            if class_name(h).starts_with("Mozilla") {
                let wr = win_rect(h);
                let f = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
                let _ = SetWindowPos(h, None, wr.left + 1, wr.top, 0, 0, f);
                let _ = SetWindowPos(h, None, wr.left, wr.top, 0, 0, f);
            }
        } else {
            i.dark = dark(); // barra própria: os botões do Mac e a faixa por cima dos botões do app
            i.cromo = (class_name(h) == "Chrome_WidgetWin_1" && processo_chromium()) || phoenix; // a barra do Discord novo é a do antigo
            let _ = SetPropW(h, w!("MacJanelaPropria"), HANDLE(1 as *mut _));
            if exe_name() != "zen.exe" {
                i.patch_r = *G_ULTIMO_PATCH.get();
            }
            lead_w_set(lead_alvo(i));
            if i.cromo && gancho_abas(true) {
                let _ = SetPropW(h, w!("MacJanelaAbas"), HANDLE(1 as *mut _));
                refaz_barra(h); // Chrome medido: as abas começam depois dos botões do Mac
            }
        }
        // Discord novo: o GPUI desenha por DirectComposition por cima das filhas; a faixa vai solta por cima da janela
        if i.custom && !phoenix && dc_iniciar() {
            // filha sem a superfície comum (desenha por DirectComposition), como a do próprio Chromium
            i.overlay = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE, w!("MacJanelaBarra"), w!(""), WS_CHILD | WS_CLIPSIBLINGS, 0, 0, 1, 1, h, None, g_mod(), None).unwrap_or_default();
            i.filho = !i.overlay.0.is_null();
        }
        if i.overlay.0.is_null() {
            // janela comum (ou a filha não deu): a faixa solta por cima
            i.overlay = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("MacJanelaBarra"), w!(""), WS_POPUP, 0, 0, 1, 1, h, None, g_mod(), None).unwrap_or_default();
        }
        if !i.overlay.0.is_null() {
            limpa_fundo_auxiliar(i.overlay);
            comum::util::set_wlp(i.overlay, GWLP_USERDATA, ip as isize);
            i.fast_until = tick().wrapping_add(900);
            SetTimer(i.overlay, 1, RELE_COR_1_MS, None);
            if i.cromo {
                SetTimer(i.overlay, 12, 40, None); // o menu do ˅ do próprio app (mj3, timer 12)
            }
            if i.custom && exe_name() == "zen.exe" {
                medir_botoes(i);
            }
        }
        let corner: u32 = if leopard::on() { 3 } else { 2 }; // DWMWCP_ROUND (Leopard: ROUNDSMALL)
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const _, 4);
        // a sombra antiga do Windows (CS_DROPSHADOW) é do retângulo inteiro da janela: fica só a nossa
        let cs = comum::util::get_clp(h, GCL_STYLE);
        if cs & CS_DROPSHADOW.0 as usize != 0 {
            i.drop_shadow = true;
            comum::util::set_clp(h, GCL_STYLE, (cs & !(CS_DROPSHADOW.0 as usize)) as isize);
        }
        i.shadow.create(h, g_mod(), w!("MacJanelaSombra"));
        if !i.shadow.wnd.0.is_null() {
            let _ = SetPropW(i.shadow.wnd, w!("MacSombraDono"), HANDLE(h.0));
            vigia_travadas();
        }
        // o dono some da captura (o "ocultar as janelas ao gravar" do OBS): a faixa e a sombra herdam a regra
        espelha_captura(h, i.overlay);
        espelha_captura(h, i.shadow.wnd);
        // os controles do Windows no visual do Mac: nos diálogos e nas janelas comuns de Win32 (controles_quer)
        if controles_quer(h, i) {
            controles_aplicar(h);
        }
        i.rgn = SIZE::default(); // refaz o recorte com tudo já decidido
        apply_region(i);
        place_overlay(i);
        update_shadow(i);
        let zoom = G_MSG_ZOOM.load(Ordering::SeqCst);
        if zoom != 0 {
            let _ = PostMessageW(h, zoom, WPARAM(if zoomed(h) && i.style as u32 & WS_MAXIMIZEBOX.0 != 0 { 1 } else { 2 }), LPARAM(0));
        }
        conta(h, &format!("pegou (modo {mode}{})", if i.custom && !i.cromo { ", barra própria fora do Chromium" } else { "" }));
    }
}
/// os controles do Mac valem nesta janela: controles_mac=1 (Ajustes), o programa fora de native_controls_apps, sem alto
/// contraste, a janela com a barra do Windows (as de barra própria são Chromium, Electron, WinUI...: outro desenho) e
/// HKCU\Software\ShellProprio\MacJanela\Controles diferente de 0 (o desliga antigo). Diálogos (#32770) como antes;
/// janelas comuns só nos programas Win32 de verdade (controles::janela_comum_ok)
unsafe fn controles_quer(h: HWND, i: &Info) -> bool {
    if i.custom || i.owner != h || !controles_ligados() || controles::alto_contraste() || dialogo_com_controles_nativos() {
        return false;
    }
    let mut ctl = 1u32;
    let mut cb = 4u32;
    let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\ShellProprio\\MacJanela"), w!("Controles"), RRF_RT_REG_DWORD, None, Some(&mut ctl as *mut _ as *mut _), Some(&mut cb));
    if ctl == 0 {
        return false;
    }
    controles::is_dialog(h) || (controles::janela_comum_ok(h) && controles_no_processo())
}
unsafe fn controles_aplicar(h: HWND) {
    if controles::is_dialog(h) {
        controles::style(h);
    } else {
        controles::style_app(h);
    }
}
/// programas onde os controles das janelas comuns e as dicas (tooltips) mudam: nunca os do WacOS, o Chromium/Electron,
/// o Office (faixa de opções própria) e os com tema próprio
pub fn controles_no_processo() -> bool {
    !own_app()
        && !processo_chromium()
        && !matches!(
            exe_name().as_str(),
            "winword.exe" | "excel.exe" | "powerpnt.exe" | "outlook.exe" | "onenote.exe" | "msaccess.exe" | "mspub.exe" | "visio.exe" | "olk.exe" | "reaper.exe" | "printui.exe"
        )
}
/// controles_mac ligado ou desligado (ou o alto contraste) na hora, sem reabrir a janela: a cada varredura da thread
/// (no máximo a cada 400 ms)
unsafe fn controles_sincronizar(h: HWND) {
    if let Some(i) = info_subclass(h) {
        if i.owner != h || i.custom {
            return;
        }
        let quer = controles_quer(h, i);
        let tem = !GetPropW(h, w!("MacCtl")).0.is_null();
        if quer && !tem {
            controles_aplicar(h);
        } else if !quer && tem {
            controles::unstyle(h);
        }
        return;
    }
    if class_name(h) == "tooltips_class32" {
        let quer = controles_ligados() && !controles::alto_contraste() && controles_no_processo();
        controles::tooltip(h, quer);
    }
}
// REAPER tem tema próprio. No PrintUI, as páginas do driver e as abas (às vezes
// em várias linhas) precisam das mesmas métricas e pintura. Manter só a barra do Mac.
fn dialogo_com_controles_nativos() -> bool {
    match exe_name().as_str() {
        "reaper.exe" | "printui.exe" => true,
        "rundll32.exe" => std::env::args_os().nth(1).is_some_and(|arg| entrada_printui(&arg)),
        _ => false,
    }
}

fn entrada_printui(arg: &std::ffi::OsStr) -> bool {
    let Some(nome) = std::path::Path::new(arg).file_name().and_then(|n| n.to_str()) else { return false };
    matches!(nome.to_ascii_lowercase().as_str(),
        "printui.dll,printuientry" | "printui.dll,printuientryw" |
        "printui.dll,printuientrydpiaware" | "printui.dll,printuientrydpiawarew")
}

#[test]
fn somente_entradas_da_folha_de_impressao() {
    for arg in ["printui.dll,PrintUIEntryDPIAware", "printui.dll,PrintUIEntry", r"C:\Windows\System32\PRINTUI.DLL,PrintUIEntryW"] {
        assert!(entrada_printui(arg.as_ref()));
    }
    for arg in ["shell32.dll,Control_RunDLL", "otherprintui.dll,PrintUIEntry", "printui.dll,Outra", "WacOSWindow32.dll,WacOSHost"] {
        assert!(!entrada_printui(arg.as_ref()));
    }
}

/// todos os itens de cima do menu têm texto (o "ícone" do documento das janelas MDI maximizadas, só imagem, conta)
unsafe fn menu_com_texto(m: HMENU) -> bool {
    let n = GetMenuItemCount(m);
    let mut tem_titulo = false;
    for k in 0..n.max(0) {
        let mut buf = [0u16; 128];
        let mut mi = MENUITEMINFOW { cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32, fMask: MIIM_FTYPE | MIIM_STRING | MIIM_BITMAP, dwTypeData: PWSTR(buf.as_mut_ptr()), cch: 127, ..Default::default() };
        if GetMenuItemInfoW(m, k as u32, true, &mut mi).is_err() {
            return false;
        }
        if mi.fType.0 & MFT_SEPARATOR.0 != 0 || ((mi.fType.0 & MFT_BITMAP.0 != 0 || !mi.hbmpItem.0.is_null()) && mi.fType.0 & MFT_OWNERDRAW.0 == 0) {
            continue;
        }
        if mi.fType.0 & MFT_OWNERDRAW.0 != 0 || buf[0] == 0 {
            return false;
        }
        tem_titulo = true;
    }
    tem_titulo
}
pub unsafe fn detach(h: HWND, ip: *mut Info) {
    let i = &mut *ip;
    conta(h, "soltou");
    let _ = botoes_winui(h, false);
    unsafe extern "system" fn limpa_entrada(c: HWND, _: LPARAM) -> BOOL {
        crate::guarda(FALSE, || {
            if class_name(c) == "InputNonClientPointerSource" {
                let _ = RemoveWindowSubclass(c, Some(entrada_proc), ENTRADA_ID);
                let _ = SetWindowRgn(c, None, true);
            }
            TRUE
        })
    }
    let _ = EnumChildWindows(h, Some(limpa_entrada), LPARAM(0));
    controles::unstyle(h);
    for th in [&mut i.th_grupo, &mut i.th_seta] {
        if *th != 0 {
            let _ = DwmUnregisterThumbnail(*th);
            *th = 0;
        }
    }
    if i.filho {
        dc_soltar(i);
    }
    for x in [&mut i.overlay, &mut i.minis] {
        if !x.0.is_null() {
            comum::util::set_wlp(*x, GWLP_USERDATA, 0);
            let _ = DestroyWindow(*x);
            *x = HWND::default();
        }
    }
    i.filho = false;
    i.shadow.destroy();
    for c in i.corner.iter_mut() {
        if !c.0.is_null() {
            let _ = DestroyWindow(*c);
            *c = HWND::default();
        }
    }
    let _ = RemovePropW(h, w!("MacJanelaMoldura"));
    if !i.preview.0.is_null() {
        let _ = DestroyWindow(i.preview);
        i.preview = HWND::default();
    }
    // peças órfãs desta janela na thread (moldura ou faixa de uma volta anterior, de outra cópia da DLL): somem junto
    unsafe extern "system" fn orfas(w_: HWND, owner: LPARAM) -> BOOL {
        // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
        crate::guarda(FALSE, || {
            let c = class_name(w_);
            if owner_of(w_).0 as isize == owner.0 && (c == "MacJanelaCanto" || c == "MacJanelaBarra") {
                let _ = DestroyWindow(w_);
            }
            TRUE
        })
    }
    let _ = EnumThreadWindows(GetCurrentThreadId(), Some(orfas), LPARAM(h.0 as isize));
    // e as faixas filhas órfãs (de outra cópia da DLL)
    unsafe extern "system" fn filhas(w_: HWND, _: LPARAM) -> BOOL {
        // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
        crate::guarda(FALSE, || {
            if class_name(w_) == "MacJanelaBarra" {
                let _ = DestroyWindow(w_);
            }
            TRUE
        })
    }
    let _ = EnumChildWindows(h, Some(filhas), LPARAM(0));
    if i.drop_shadow {
        comum::util::set_clp(h, GCL_STYLE, (comum::util::get_clp(h, GCL_STYLE) | CS_DROPSHADOW.0 as usize) as isize);
    }
    let corner_def = 0u32; // DWMWCP_DEFAULT
    let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &corner_def as *const _ as *const _, 4);
    if i.rgn.cx != 0 {
        let _ = SetWindowRgn(h, None, true);
        let on = DWMNCRP_USEWINDOWSTYLE;
        let _ = DwmSetWindowAttribute(h, DWMWA_NCRENDERING_POLICY, &on as *const _ as *const _, 4);
    }
    if i.custom {
        for p in [w!("MacJanelaAmpliada"), PROP, prop_info(), w!("MacJanelaPropria"), w!("MacJanelaAbas")] {
            let _ = RemovePropW(h, p);
        }
        let _ = RemoveWindowSubclass(h, Some(owner_proc), SUBCLASS_ID);
        drop(Box::from_raw(ip));
        // Discord (Chrome com vários perfis): o seletor de perfis fechando tirava o gancho das abas do processo todo,
        // logo depois de a janela nova do navegador ter posto o dela. Só sai quando nenhuma outra janela do processo usa
        if G_LP_SLOT.load(Ordering::SeqCst) != 0 && !outra_com_abas(h) {
            gancho_abas(false);
        }
        if G_LP_ORIG.load(Ordering::SeqCst) != 0 {
            refaz_barra(h); // as abas voltam para a borda (a versão nova põe de novo)
        }
        return;
    }
    let defc = 0xFFFF_FFFFu32;
    let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &defc as *const _ as *const _, 4);
    let bits = (WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0 | WS_SYSMENU.0) as i32;
    SetWindowLongW(h, GWL_STYLE, (get_style(h) & !bits) | (i.style & bits));
    let o = WTA_OPTIONS { dwFlags: 0, dwMask: WTNCA_NODRAWCAPTION | WTNCA_NODRAWICON | WTNCA_NOSYSMENU };
    let _ = SetWindowThemeAttribute(h, WTA_NONCLIENT, &o as *const _ as *const _, std::mem::size_of::<WTA_OPTIONS>() as u32);
    let def = 0xFFFF_FFFFu32; // DWMWA_COLOR_DEFAULT
    let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(35), &def as *const _ as *const _, 4);
    if !i.menu.0.is_null() && GetMenu(h).0.is_null() {
        let _ = SetMenu(h, i.menu);
    }
    for p in [PROP_MENU, w!("MacJanelaAmpliada"), PROP, prop_info()] {
        let _ = RemovePropW(h, p);
    }
    let _ = RemoveWindowSubclass(h, Some(owner_proc), SUBCLASS_ID);
    let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    drop(Box::from_raw(ip));
}
// ---- apps com barra própria (Chrome, Discord, Electron): o visual fica o deles, mas o maximizar/restaurar ganha a
// animação do Shell, e os cantos e a borda viram os do Mac pelo DWM (o recorte não serve nelas)
pub const PROP_LEVE: PCWSTR = w!("MacJanelaLeve");
pub const LEVE_ID: usize = 0x4C455645;
pub const PROP_CANTO: PCWSTR = w!("MacJanelaCanto");
/// o fundo do PRÓPRIO app é escuro? (o Discord nem avisa o DWM): uma foto da janela e a média de uns pontos perto das
/// bordas. 1 claro, 2 escuro (guardado em MacJanelaFundo); 0 = ainda não sabe
pub const PROP_FUNDO: PCWSTR = w!("MacJanelaFundo");
pub fn amostra_fundo(h: HWND) -> i32 {
    unsafe {
        let mut imm = 0i32;
        if DwmGetWindowAttribute(h, DWMWINDOWATTRIBUTE(20), &mut imm as *mut _ as *mut _, 4).is_ok() && imm != 0 {
            return 2;
        }
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_err() {
            return 0;
        }
        let mut fb = RECT::default();
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fb as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
            fb = wr;
        }
        let (ww, hh) = (wr.right - wr.left, wr.bottom - wr.top);
        if !(80..=16384).contains(&ww) || !(80..=16384).contains(&hh) {
            return 0;
        }
        let sdc = GetDC(None);
        let mdc = CreateCompatibleDC(sdc);
        let bm = CreateCompatibleBitmap(sdc, ww, hh);
        let old = SelectObject(mdc, bm);
        let mut r = 0;
        if PrintWindow(h, mdc, PRINT_WINDOW_FLAGS(2)).as_bool() {
            let (ox, oy, fw, fh) = (fb.left - wr.left, fb.top - wr.top, fb.right - fb.left, fb.bottom - fb.top);
            let pts = [(ox + 12, oy + fh - 12), (ox + fw - 12, oy + fh - 12), (ox + fw / 2, oy + fh - 6), (ox + 6, oy + fh / 2), (ox + fw - 6, oy + fh / 2)];
            let (mut l, mut n) = (0f64, 0);
            for (x, y) in pts {
                let c = GetPixel(mdc, x, y).0;
                if c == CLR_INVALID {
                    continue;
                }
                l += 0.299 * get_r(c) as f64 + 0.587 * get_g(c) as f64 + 0.114 * get_b(c) as f64;
                n += 1;
            }
            if n > 0 {
                r = if l / (n as f64) < 110.0 { 2 } else { 1 };
            }
        }
        SelectObject(mdc, old);
        let _ = DeleteObject(bm);
        let _ = DeleteDC(mdc);
        ReleaseDC(None, sdc);
        r
    }
}
pub fn canto_leve(h: HWND) {
    if iconic(h) {
        return;
    }
    unsafe {
        // tela cheia (vídeo do YouTube, F11): sem cantos arredondados nem contorno, senão uma linha clara fica em volta da
        // tela inteira (issue #101 fez o mesmo para as janelas sem barra própria)
        let cheia = fullscreen(h);
        let pref: u32 = if cheia { 1 } else if leopard::on() { 3 } else { 2 }; // DWMWCP_DONOTROUND / ROUNDSMALL / ROUND
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &pref as *const _ as *const _, 4);
        // contorno do Mac: escuro numa janela clara, um cinza um pouco mais claro que a janela numa escura
        let fundo = GetPropW(h, PROP_FUNDO).0 as isize;
        let dk = if fundo != 0 { fundo == 2 } else { dark() };
        let border = if cheia { 0xFFFF_FFFEu32 } else if dk { rgb(0x4A, 0x4A, 0x4D) } else { rgb(0xC2, 0xC2, 0xC5) }; // DWMWA_COLOR_NONE na tela cheia
        let marca = if cheia { 3 } else if dk { 2 } else { 1 }; // a troca de marca é o que regrava o contorno (ao sair da tela cheia também)
        if GetPropW(h, PROP_CANTO).0 as isize != marca {
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &border as *const _ as *const _, 4);
            let _ = SetPropW(h, PROP_CANTO, HANDLE(marca as *mut _));
        }
    }
}
pub fn canto_leve_desfazer(h: HWND) {
    unsafe {
        let def = 0u32;
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(33), &def as *const _ as *const _, 4);
        let c = 0xFFFF_FFFFu32;
        let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(34), &c as *const _ as *const _, 4);
        for p in [PROP_CANTO, PROP_FUNDO, w!("MacJanelaRecusa"), w!("MacJanelaSeta"), w!("MacJanelaFundoN")] {
            let _ = RemovePropW(h, p);
        }
    }
}
static CHROMIUM: AtomicI32 = AtomicI32::new(-1);
/// este processo é Chromium/Electron? (só eles recebem o modo barra própria). Calculado uma vez.
pub fn processo_chromium() -> bool {
    if CHROMIUM.load(Ordering::SeqCst) < 0 {
        let mut ok = ["chrome.dll", "msedge.dll", "libcef.dll", "opera_browser.dll", "vivaldi.dll", "whale.dll"].iter().any(|d| unsafe { GetModuleHandleW(pc(&wz(d))) }.is_ok());
        if !ok {
            let mut p = [0u16; 260];
            let n = unsafe { GetModuleFileNameW(None, &mut p) } as usize;
            ok = jogos::programa_chromium(&String::from_utf16_lossy(&p[..n]));
        }
        CHROMIUM.store(ok as i32, Ordering::SeqCst);
    }
    CHROMIUM.load(Ordering::SeqCst) == 1
}
unsafe fn processar_cantos(h: HWND, m: u32, w_: WPARAM) -> bool {
    use comum::ampliacao;
    let cantos = ampliacao::mensagem_cantos();
    if m == cantos && cantos != 0 {
        if w_.0 == 2 {
            let _ = RemovePropW(h, w!("MacJanelaMaximizarPendente"));
            if zoomed(h) && ampliacao::cantos_ao_maximizar() {
                let _ = ShowWindow(h, SW_RESTORE);
                if !ampliacao::alternar_cantos(h, false) && !iconic(h) {
                    // Evita reenfileirar a conversão se a janela rejeitar o redimensionamento.
                    let _ = SetPropW(h, w!("MacJanelaMaximizarNativo"), HANDLE(1 as *mut _));
                    let _ = ShowWindow(h, SW_MAXIMIZE);
                    let _ = RemovePropW(h, w!("MacJanelaMaximizarNativo"));
                }
            }
        } else {
            ampliacao::atalho_cantos(h, w_.0 == 1);
        }
        return true;
    }
    if m == WM_SYSCOMMAND && (w_.0 & 0xfff0) as u32 == SC_MAXIMIZE && ampliacao::alternar_cantos(h, false) {
        return true;
    }
    // ampliada com cantos não é maximizada para o Windows: sem isto o SC_RESTORE (menu do sistema,
    // miniatura da barra de tarefas) caía no app e não acontecia nada
    if m == WM_SYSCOMMAND && (w_.0 & 0xfff0) as u32 == SC_RESTORE && ampliacao::alternar_cantos(h, true) {
        return true;
    }
    if (m == WM_SIZE && w_.0 as u32 == SIZE_MAXIMIZED) || (m == WM_WINDOWPOSCHANGED && zoomed(h)) {
        agendar_cantos(h);
    }
    false
}

unsafe fn agendar_cantos(h: HWND) {
    let msg = comum::ampliacao::mensagem_cantos();
    if msg != 0 && GetPropW(h, w!("MacJanelaMaximizarNativo")).is_invalid()
        && GetPropW(h, w!("MacJanelaMaximizarPendente")).is_invalid() && comum::ampliacao::cantos_ao_maximizar()
        && SetPropW(h, w!("MacJanelaMaximizarPendente"), HANDLE(1 as *mut _)).is_ok()
        && PostMessageW(h, msg, WPARAM(2), LPARAM(0)).is_err()
    {
        let _ = RemovePropW(h, w!("MacJanelaMaximizarPendente"));
    }
}

const CANTOS_ID: usize = 0x43414E54;
const PROP_ZOOM: PCWSTR = w!("WacOSZoomWindow");

unsafe extern "system" fn cantos_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    crate::guarda(LRESULT(0), || {
        let undo = G_MSG_UNDO.load(Ordering::SeqCst);
        if m == WM_NCDESTROY || (m == undo && undo != 0) {
            if m != WM_NCDESTROY {
                comum::ampliacao::alternar_cantos(h, true);
            }
            comum::ampliacao::esquecer_cantos(h);
            let _ = RemovePropW(h, w!("MacJanelaMaximizarPendente"));
            let _ = RemovePropW(h, PROP_ZOOM);
            let _ = RemoveWindowSubclass(h, Some(cantos_proc), CANTOS_ID);
        } else if processar_cantos(h, m, w_) {
            return LRESULT(0);
        } else if m == WM_WINDOWPOSCHANGED {
            comum::ampliacao::revisar_cantos(h);
        }
        DefSubclassProc(h, m, w_, l)
    })
}

unsafe fn attach_cantos(h: HWND) {
    if GetAncestor(h, GA_ROOT) != h || !visible(h) || (!zoomed(h) && fullscreen(h))
        || (!GetPropW(h, PROP).is_invalid() && GetPropW(h, w!("MacJanelaPropria")).is_invalid())
        || !GetPropW(h, PROP_LEVE).is_invalid()
        || !GetPropW(h, PROP_ZOOM).is_invalid()
    {
        return;
    }
    let st = WINDOW_STYLE(get_style(h) as u32);
    let ex = WINDOW_EX_STYLE(get_ex(h) as u32);
    let r = win_rect(h);
    if !st.contains(WS_THICKFRAME | WS_MAXIMIZEBOX) || st.contains(WS_CHILD)
        || (ex & (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW)).0 != 0
        || r.right - r.left < 300 || r.bottom - r.top < 200
        || !comum::ampliacao::cantos_ao_maximizar()
    {
        return;
    }
    let cls = class_name(h);
    if !((cls == "Chrome_WidgetWin_1" && processo_chromium()) || jogos::classe_barra_propria(&cls)) {
        return;
    }
    if SetWindowSubclass(h, Some(cantos_proc), CANTOS_ID, 0).as_bool() {
        if SetPropW(h, PROP_ZOOM, HANDLE(1 as *mut _)).is_err() {
            let _ = RemoveWindowSubclass(h, Some(cantos_proc), CANTOS_ID);
        } else if zoomed(h) {
            agendar_cantos(h);
        }
    }
}


pub unsafe extern "system" fn leve_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda(LRESULT(0), || {
        use comum::ampliacao;
        if processar_cantos(h, m, w_) {
            return LRESULT(0);
        }
        let msg_show = reg_static("MacJanelaMostrar", &MSG_SHOW);
        let undo = G_MSG_UNDO.load(Ordering::SeqCst);
        if m == WM_ACTIVATE && (w_.0 & 0xFFFF) as u32 != WA_INACTIVE && !RemovePropW(h, w!("MacJanelaRefazer")).unwrap_or_default().0.is_null() {
            // refaz_barra esperando a ativação
            let r = DefSubclassProc(h, m, w_, l);
            refaz_maximizada(h);
            return r;
        }
        if m == undo && undo != 0 && G_PROPRIO.load(Ordering::SeqCst) {
            return DefSubclassProc(h, m, w_, l);
        }
        if m == undo && undo != 0 {
            ampliacao::esquecer_cantos(h);
            let _ = RemovePropW(h, w!("MacJanelaMaximizarPendente"));
            canto_leve_desfazer(h);
        }
        if m == WM_NCDESTROY {
            ampliacao::esquecer_cantos(h);
            let _ = RemovePropW(h, w!("MacJanelaMaximizarPendente"));
            let _ = RemovePropW(h, PROP_CANTO);
        }
        if m == WM_TIMER && w_.0 == 0x4D43 {
            // tema claro/escuro mudou: a cor do contorno. A cor do app: só nas duas primeiras voltas com a janela à mostra
            let vezes = GetPropW(h, w!("MacJanelaFundoN")).0 as isize;
            if vezes < 2 && visible(h) && !iconic(h) {
                let _ = SetPropW(h, w!("MacJanelaFundoN"), HANDLE((vezes + 1) as *mut _));
                let f = amostra_fundo(h);
                if f != 0 {
                    let _ = SetPropW(h, PROP_FUNDO, HANDLE(f as isize as *mut _));
                }
            }
            canto_leve(h);
            return LRESULT(0);
        }
        // desfazer: solta e PASSA ADIANTE (na barra própria o modo leve fica por cima do owner_proc)
        if m == undo && undo != 0 {
            let off: i32 = 0;
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(3), &off as *const _ as *const _, 4);
            zoom_show(h);
            let _ = RemovePropW(h, PROP_LEVE);
            let _ = RemoveWindowSubclass(h, Some(leve_proc), LEVE_ID);
            return if !GetPropW(h, PROP).0.is_null() { DefSubclassProc(h, m, w_, l) } else { LRESULT(1) };
        }
        if m == msg_show && msg_show != 0 {
            zoom_show(h);
            return LRESULT(1);
        }
        if m == WM_NCDESTROY {
            let _ = RemovePropW(h, PROP_LEVE);
            let _ = RemoveWindowSubclass(h, Some(leve_proc), LEVE_ID);
        }
        // arrastar pela barra um app de barra própria maximizado: sai do maximizado e segue o ponteiro (só quando o Snap do
        // Windows está desligado; ligado, ele mesmo faz)
        if m == WM_NCLBUTTONDOWN && w_.0 as u32 == HTCAPTION && zoomed(h) {
            let mut arranjo = BOOL(1);
            let _ = SystemParametersInfoW(SPI_GETWINARRANGING, 0, Some(&mut arranjo as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            let p = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
            if !arranjo.as_bool() && DragDetect(h, p).as_bool() {
                arrasta_janela(h, p);
                return LRESULT(0);
            }
        }
        if m == WM_MOVING && l.0 != 0 && clamp_top_drag(h, l.0 as *mut RECT) {
            return LRESULT(1); // não passa por cima da barra de menus
        }
        // só quando o tamanho mudou: o Chromium troca a moldura já marcado como maximizado e antes de crescer
        if m == WM_WINDOWPOSCHANGED && l.0 != 0 && (*(l.0 as *const WINDOWPOS)).flags.0 & SWP_NOSIZE.0 == 0 && !iconic(h) {
            let _ = SetPropW(h, PROP_LEVE, HANDLE(if zoomed(h) { 2 } else { 1 } as *mut _));
            // entrou ou saiu da tela cheia: não espera o timer de 2 s para tirar ou devolver o contorno
            if fullscreen(h) != (GetPropW(h, PROP_CANTO).0 as isize == 3) {
                canto_leve(h);
            }
        }
        if m == WM_WINDOWPOSCHANGED {
            ampliacao::revisar_cantos(h);
        }
        if m == WM_WINDOWPOSCHANGING && l.0 != 0 {
            let wp = &*(l.0 as *const WINDOWPOS);
            // o Windows já marca a janela como maximizada (ou não) antes deste aviso, e ela ainda está no lugar antigo:
            // compara com o estado guardado no último WM_WINDOWPOSCHANGED
            let z_now = if zoomed(h) { 2isize } else { 1 };
            let mut cloaked = 0i32;
            // arrastando a janela maximizada pela barra, o Windows (Snap ligado) a restaura no meio do arrasto: sem a
            // animação ali, senão a foto parada da janela maximizada ficava na tela enquanto a de verdade, escondida, ia
            // junto com o ponteiro (a "janela fantasma" ao arrastar uma maximizada, Rahul / zuno)
            let mut gi = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            // (só o laço de mover do Windows: o botão do mouse apertado também é o duplo clique que maximiza)
            let arrastando = GetGUIThreadInfo(GetCurrentThreadId(), &mut gi).is_ok() && gi.flags.0 & GUI_INMOVESIZE.0 != 0;
            let pegar = GetPropW(h, PROP_LEVE).0 as isize != z_now
                && !arrastando
                && wp.flags.0 & (SWP_NOSIZE.0 | SWP_HIDEWINDOW.0) == 0
                && wp.x > -30000
                && visible(h)
                && !iconic(h)
                && (GetPropW(h, PROP).0.is_null() || !GetPropW(h, w!("MacJanelaPropria")).0.is_null());
            if pegar {
                let _ = SetPropW(h, PROP_LEVE, HANDLE(z_now as *mut _));
                let escondida = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4).is_ok() && cloaked != 0;
                if !escondida {
                    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                    let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
                    let mon = mi.rcMonitor;
                    // tela cheia (F11, vídeo) não é maximizada
                    let full = !zoomed(h) && wp.x <= mon.left && wp.y <= mon.top && wp.x + wp.cx >= mon.right && wp.y + wp.cy >= mon.bottom;
                    let mut from = RECT::default();
                    if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut from as *mut _ as *mut _, std::mem::size_of::<RECT>() as u32).is_err() {
                        from = win_rect(h);
                    }
                    let was_full = from.left <= mon.left && from.top <= mon.top && from.right >= mon.right && from.bottom >= mon.bottom;
                    if let Some(sh) = find_window("ShellMensagens") {
                        if !full && !was_full {
                            #[repr(C)]
                            struct Msg {
                                hwnd: u64,
                                from: RECT,
                                to: RECT,
                                flags: i32,
                                cap: u32,
                            }
                            // 8: barra própria (Chrome/Electron): o Shell espera ela pintar
                            let msg = Msg { hwnd: h.0 as usize as u64, from, to: from, flags: 4 | 8, cap: 0 };
                            let cd = COPYDATASTRUCT { dwData: 0x414D504C, cbData: std::mem::size_of::<Msg>() as u32, lpData: &msg as *const _ as *mut _ };
                            let mut ok = 0usize;
                            if SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(h.0 as usize), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 400, Some(&mut ok)).0 != 0 && ok != 0 {
                                let on: i32 = 1;
                                let _ = DwmSetWindowAttribute(h, DWMWA_CLOAK, &on as *const _ as *const _, 4);
                                SetTimer(h, ZOOM_TIMER, 1500, Some(zoom_safety));
                                SetTimer(h, ZOOM_TIMER + 1, 40, Some(zoom_photo)); // só precisa do retângulo novo
                            }
                        }
                    }
                }
            }
        }
        DefSubclassProc(h, m, w_, l)
    })
}
/// janela principal com barra própria: redimensionável, com maximizar, sem a barra do Windows (só Chromium/Electron)
pub fn attach_leve(h: HWND) {
    unsafe {
        if GetAncestor(h, GA_ROOT) != h || !visible(h) || (!GetPropW(h, PROP).0.is_null() && GetPropW(h, w!("MacJanelaPropria")).0.is_null()) || !GetPropW(h, PROP_LEVE).0.is_null() {
            return;
        }
        let (st, ex) = (get_style(h) as u32, get_ex(h) as u32);
        // interface da direita para a esquerda (Spotify em árabe, WS_EX_LAYOUTRTL): nada do modo leve, a janela é espelhada
        if st & WS_CHILD.0 != 0 || st & WS_THICKFRAME.0 == 0 || st & WS_MAXIMIZEBOX.0 == 0 || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_LAYOUTRTL.0) != 0 {
            return;
        }
        if class_name(h) != "Chrome_WidgetWin_1" || !processo_chromium() || chromium_native_frame(h) {
            return;
        }
        let r = win_rect(h);
        if r.right - r.left < 300 || r.bottom - r.top < 200 {
            return;
        }
        if SetWindowSubclass(h, Some(leve_proc), LEVE_ID, 0).as_bool() {
            let _ = SetPropW(h, PROP_LEVE, HANDLE(if zoomed(h) { 2 } else { 1 } as *mut _)); // 1 normal, 2 maximizada
            // sem a animação de maximizar do próprio Windows: ela tocava junto com a nossa
            let off: i32 = 1;
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(3), &off as *const _ as *const _, 4);
            canto_leve(h);
            SetTimer(h, 0x4D43, 2000, None);
            if zoomed(h) {
                agendar_cantos(h);
            }
        }
    }
}
/// janela ainda presa a uma versão antiga desta DLL (o Shell reiniciou): pede à antiga que solte e assume
pub fn take_over(h: HWND) {
    unsafe {
        if GetAncestor(h, GA_ROOT) != h {
            return;
        }
        let velha = || {
            let mut r = 0usize;
            (!GetPropW(h, PROP).0.is_null() && !GetWindowSubclass(h, Some(owner_proc), SUBCLASS_ID, Some(&mut r)).as_bool())
                || (!GetPropW(h, PROP_LEVE).0.is_null() && !GetWindowSubclass(h, Some(leve_proc), LEVE_ID, Some(&mut r)).as_bool())
                || (!GetPropW(h, PROP_ZOOM).is_invalid() && !GetWindowSubclass(h, Some(cantos_proc), CANTOS_ID, Some(&mut r)).as_bool())
        };
        let undo = G_MSG_UNDO.load(Ordering::SeqCst);
        // algumas vezes: o modo leve das versões até 21/11/2026 engolia o pedido (cada vez solta uma camada)
        let mut n = 0;
        while velha() && undo != 0 && n < 4 {
            SendMessageW(h, undo, WPARAM(0), LPARAM(0));
            n += 1;
        }
    }
}
/// apareceu janela de jogo neste processo: a DLL não faz mais nada aqui
pub static G_FORA: AtomicBool = AtomicBool::new(false);
pub unsafe extern "system" fn enum_proc(h: HWND, _: LPARAM) -> BOOL {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda(FALSE, || {
        if jogos::classe_de_jogo(&class_name(h)) {
            G_FORA.store(true, Ordering::SeqCst);
            return FALSE;
        }
        take_over(h);
        let md = mode(h, false);
        if md != 0 {
            attach(h, md);
        }
        attach_leve(h); // barra própria: o modo leve também; nas outras não faz nada
        attach_cantos(h);
        controles_sincronizar(h);
        TRUE
    })
}
/// outra janela deste processo (além de `h`) ainda tem as abas afastadas pelo gancho (MacJanelaAbas)
unsafe fn outra_com_abas(h: HWND) -> bool {
    struct B {
        h: HWND,
        pid: u32,
        achou: bool,
    }
    unsafe extern "system" fn cb(w: HWND, l: LPARAM) -> BOOL {
        let b = &mut *(l.0 as *mut B);
        let mut pid = 0u32;
        let _ = GetWindowThreadProcessId(w, Some(&mut pid));
        if w != b.h && pid == b.pid && !GetPropW(w, w!("MacJanelaAbas")).0.is_null() {
            b.achou = true;
            return FALSE;
        }
        TRUE
    }
    let mut b = B { h, pid: GetCurrentProcessId(), achou: false };
    let _ = EnumWindows(Some(cb), LPARAM(&mut b as *mut B as isize));
    b.achou
}
/// o WinUI (WhatsApp, Proton VPN) põe uma filha dele por cima das outras ao ativar a janela: a faixa filha ficava
/// embaixo e o título/ícone do app apareciam por cima dos botões do Mac até a próxima volta do relógio (o pisca). O
/// aviso de "filhas reordenadas" chega na mesma hora, nesta thread: a faixa volta ao topo antes do próximo quadro
pub fn vigia_ordem_das_filhas() {
    thread_local! {
        static POSTO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if POSTO.with(|p| p.replace(true)) {
        return;
    }
    unsafe {
        let _ = SetWinEventHook(EVENT_OBJECT_REORDER, EVENT_OBJECT_REORDER, g_mod(), Some(filhas_reordenadas), GetCurrentProcessId(), GetCurrentThreadId(), WINEVENT_INCONTEXT);
    }
}
unsafe extern "system" fn filhas_reordenadas(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    crate::guarda((), || {
        if h.0.is_null() {
            return;
        }
        let Some(i) = info_of(h) else { return };
        if i.owner != h || !i.custom || !i.filho || i.overlay.0.is_null() || !visible(i.overlay) {
            return;
        }
        if faixa_no_topo(i) {
            return;
        }
        // (07/12/2026) arrastando o WhatsApp a faixa voltava ao topo ~600 vezes por segundo (3069 em 5 s no log): o
        // WinUI põe a filha dele de volta por cima a cada vez, e as duas brigavam. A janela travava e os semáforos
        // piscavam. Mais de 20 vezes em 1 s: para de brigar e traz a faixa uma vez só, 120 ms depois da última troca
        let agora = tick();
        if agora.wrapping_sub(i.topo_at) > 1000 {
            i.topo_at = agora;
            i.topo_n = 0;
        }
        i.topo_n += 1;
        if i.topo_n > 20 {
            if !i.topo_avisado {
                i.topo_avisado = true;
                let c = GetWindow(h, GW_CHILD).unwrap_or_default();
                conta(h, &format!("briga pela ordem das filhas com {}: a faixa volta ao topo só quando parar", class_name(c)));
            }
            let _ = SetTimer(i.overlay, 0x4D54, 120, Some(topo_atrasado));
            return;
        }
        i.n_topo += 1;
        let _ = SetWindowPos(i.overlay, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    })
}
unsafe extern "system" fn topo_atrasado(ov: HWND, _: u32, id: usize, _: u32) {
    crate::guarda((), || {
        let _ = KillTimer(ov, id);
        let Ok(h) = GetParent(ov) else { return };
        let Some(i) = info_of(h) else { return };
        if i.overlay != ov || !visible(ov) || faixa_no_topo(i) {
            return;
        }
        i.n_topo += 1;
        let _ = SetWindowPos(ov, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    })
}
const ENTRADA_ID: usize = SUBCLASS_ID + 1;

fn entrada_faixas(i: &Info, ov: &RECT) -> (i32, i32) {
    let sc = scale(i.owner);
    let w_ = (ov.right - ov.left).max(0);
    let l = if patch_left(i) > 0.0 { (patch_left(i) * sc).ceil() as i32 } else { 0 };
    let r = if lights_right(i) && patch_r(i) > 0.0 { (patch_r(i) * sc).ceil() as i32 } else { 0 };
    (l.clamp(0, w_), r.clamp(0, w_))
}

unsafe extern "system" fn entrada_proc(e: HWND, m: u32, w_: WPARAM, l: LPARAM, _id: usize, owner_raw: usize) -> LRESULT {
    crate::guarda(LRESULT(0), || {
        let owner = HWND(owner_raw as *mut _);
        match m {
            WM_NCHITTEST => {
                if let Some(i) = info_subclass(owner) {
                    if i.custom && !i.recusa && !i.overlay.0.is_null() && visible(i.overlay) {
                        let pt = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
                        let ov = win_rect(i.overlay);
                        if pt.y >= ov.top && pt.y < ov.bottom && pt.x >= ov.left && pt.x < ov.right {
                            let (pl, pr) = entrada_faixas(i, &ov);
                            if (pl > 0 && pt.x < ov.left + pl) || (pr > 0 && pt.x >= ov.right - pr) {
                                regiao_da_entrada(i, e);
                                return LRESULT(HTTRANSPARENT as isize);
                            }
                        }
                    }
                }
                DefSubclassProc(e, m, w_, l)
            }
            WM_WINDOWPOSCHANGED => {
                let r = DefSubclassProc(e, m, w_, l);
                if let Some(i) = info_subclass(owner) {
                    if i.custom && i.filho && !i.recusa && !i.overlay.0.is_null() && visible(i.overlay) {
                        regiao_da_entrada(i, e);
                    }
                }
                r
            }
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(e, Some(entrada_proc), ENTRADA_ID);
                DefSubclassProc(e, m, w_, l)
            }
            _ => DefSubclassProc(e, m, w_, l),
        }
    })
}

/// a faixa filha está acima das filhas do app que desenham. A "InputNonClientPointerSource" do WinUI (WhatsApp) só
/// recebe o mouse da barra e não desenha nada: fica por cima sem brigar (o WinUI a põe no topo de novo a cada troca), e
/// a região dela deixa de fora o canto dos botões do Mac, para o clique neles chegar à faixa
pub fn faixa_no_topo(i: &mut Info) -> bool {
    unsafe {
        let mut c = GetWindow(i.owner, GW_CHILD).unwrap_or_default();
        // todas as janelas de entrada empilhadas sobre a faixa: o recorte valia só para a última e as outras
        // continuavam comendo o clique dos botões do Mac
        let mut entradas: Vec<HWND> = Vec::new();
        while !c.0.is_null() && c != i.overlay {
            if class_name(c) != "InputNonClientPointerSource" {
                return false;
            }
            entradas.push(c);
            c = GetWindow(c, GW_HWNDNEXT).unwrap_or_default();
        }
        if c != i.overlay {
            return false;
        }
        if !i.cromo {
            let next = GetWindow(i.overlay, GW_HWNDNEXT).unwrap_or_default();
            if !next.0.is_null() && class_name(next) == "InputNonClientPointerSource" {
                entradas.push(next);
            }
        }
        for e in entradas {
            regiao_da_entrada(i, e);
        }
        true
    }
}
unsafe fn regiao_da_entrada(i: &mut Info, e: HWND) {
    if !GetWindowSubclass(e, Some(entrada_proc), ENTRADA_ID, None).as_bool() {
        let _ = SetWindowSubclass(e, Some(entrada_proc), ENTRADA_ID, i.owner.0 as usize);
    }
    let (er, ov) = (win_rect(e), win_rect(i.overlay));
    if er.right <= er.left || er.bottom <= er.top {
        return;
    }
    let (pl, pr) = entrada_faixas(i, &ov);
    let rg = CreateRectRgn(0, 0, er.right - er.left, er.bottom - er.top);
    let sub = |l: i32, t: i32, r: i32, b: i32| {
        if r > l && b > t {
            let tira = CreateRectRgn(l, t, r, b);
            let _ = CombineRgn(rg, rg, tira, RGN_DIFF);
            let _ = DeleteObject(tira);
        }
    };
    if pl > 0 {
        sub(ov.left - er.left, ov.top - er.top, ov.left - er.left + pl, ov.bottom - er.top);
    }
    if pr > 0 {
        sub(ov.right - er.left - pr, ov.top - er.top, ov.right - er.left, ov.bottom - er.top);
    }
    let atual = CreateRectRgn(0, 0, 0, 0);
    let igual = GetWindowRgn(e, atual) != GDI_REGION_TYPE(0) && EqualRgn(atual, rg).as_bool();
    let _ = DeleteObject(atual);
    if igual {
        let _ = DeleteObject(rg);
    } else {
        let _ = SetWindowRgn(e, rg, false); // o Windows fica com a região
    }
}
