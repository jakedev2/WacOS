// macjanela.cpp, parte 3: a janela da faixa (cliques, botões, menu verde), manter acima da janela, cores da barra
// (lidas da tela ou do DC do app) e a medida da barra própria.

/// the stretchy window buttons (comum::elastico) ask for another frame of the strip `h`
pub fn repinta_faixa(h: HWND) {
    crate::guarda((), || unsafe {
        let i = comum::util::get_wlp(h, GWLP_USERDATA) as *mut Info;
        if !i.is_null() {
            paint(&mut *i);
        }
    })
}
static G_DUPLO: Global<(u32, POINT)> = Global::new((0, POINT { x: 0, y: 0 }));
pub unsafe extern "system" fn overlay_proc(h: HWND, m: u32, w_: WPARAM, l: LPARAM) -> LRESULT {
    // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
    crate::guarda(LRESULT(0), || {
        let ip = comum::util::get_wlp(h, GWLP_USERDATA) as *mut Info;
        let inf = if ip.is_null() { None } else { Some(&mut *ip) };
        let pt_l = POINT { x: get_x_lparam(l), y: get_y_lparam(l) };
        match m {
            WM_NCHITTEST => {
                let Some(i) = inf else { return DefWindowProcW(h, m, w_, l) };
                let r = bar_rect(i);
                let p = POINT { x: pt_l.x - r.left, y: pt_l.y - r.top };
                if barra_integrada(i) {
                    return if hit_light(i, p) >= 0 { LRESULT(HTCLIENT as isize) } else { LRESULT(HTTRANSPARENT as isize) };
                }
                let sc = scale(i.owner);
                if i.custom {
                    // só as duas faixas pintadas; o resto deixa o clique passar para a barra do app (abas, arrastar)
                    let pr = patch_r(i);
                    if p.x as f32 / sc < patch_left(i) || (pr > 0.0 && p.x as f32 / sc > (r.right - r.left) as f32 / sc - pr) {
                        return LRESULT(HTCLIENT as isize);
                    }
                    return LRESULT(HTTRANSPARENT as isize);
                }
                // semaforos_direita: a faixa dos botões é a da direita (os botões do Windows por baixo não levam o clique)
                let faixa = (if unified_bar(i.owner) > 40 { 84.0 } else { 72.0 }) + win_app_inset(i);
                if lights_right(i) {
                    if (r.right - r.left - p.x) as f32 / sc < faixa {
                        return LRESULT(HTCLIENT as isize);
                    }
                    return LRESULT(HTTRANSPARENT as isize);
                }
                if (p.x as f32 / sc) < faixa {
                    return LRESULT(HTCLIENT as isize);
                }
                LRESULT(HTTRANSPARENT as isize)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_TIMER => {
                if w_.0 == 12 {
                    // Chromium com a janela na frente: clique esquerdo na faixa das abas (o ˅ do próprio app, Brave) → procura o
                    // menu que ele abre e o ajusta (levar_menu_da_seta, timer 9). Só lê o botão e o ponteiro, barato
                    if let Some(i) = inf {
                        // bit alto: apertado agora; bit baixo: foi apertado desde a última leitura (clique mais curto que o relógio)
                        let apertou = (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8001) != 0;
                        if i.cromo && i.active && apertou && GetPropW(h, w!("MacSetaMenu")).is_invalid() {
                            let mut c = POINT::default();
                            let _ = GetCursorPos(&mut c);
                            let r = bar_rect(i);
                            if c.x >= r.left && c.x < r.right && c.y >= r.top && c.y < r.bottom {
                                let _ = SetPropW(h, w!("MacSetaMenu"), HANDLE(1 as *mut _));
                                SetTimer(h, 9, 40, None);
                            }
                        }
                    }
                    return LRESULT(0);
                }
                if w_.0 == 9 {
                    // o menu do ˅: levar para baixo do ˅ da direita (até 40 tentativas de 40 ms)
                    let n = GetPropW(h, w!("MacSetaMenu")).0 as isize + 1;
                    let _ = SetPropW(h, w!("MacSetaMenu"), HANDLE(n as *mut _));
                    let feito = match inf {
                        Some(i) => levar_menu_da_seta(i),
                        None => true,
                    };
                    if feito || n > 40 {
                        let _ = KillTimer(h, 9);
                        let _ = RemovePropW(h, w!("MacSetaMenu"));
                    }
                    return LRESULT(0);
                }
                if w_.0 == 11 {
                    // faixa filha com o mouse no grupo movido ou no ˅: refaz a foto (o realce do app aparece na cópia)
                    match inf {
                        Some(i) if !(i.sobre == 0 && (tick().wrapping_sub(i.recap_ate) as i32) > 0) => {
                            if i.sobre != 0 {
                                i.recap_ate = tick().wrapping_add(400); // e mais uma vez logo depois de sair (o realce apaga)
                            }
                            i.foto_motivo = "realce do mouse ou ativou";
                            medir_barra(i);
                        }
                        _ => {
                            let _ = KillTimer(h, 11);
                            if !ip.is_null() {
                                (*ip).recap_on = false;
                            }
                        }
                    }
                    return LRESULT(0);
                }
                if w_.0 == 13 {
                    if let Some(i) = inf {
                        zen_compact_check(i);
                    }
                    return LRESULT(0);
                }
                if w_.0 == 7 {
                    // ponteiro parado no botão verde: o menu de encaixe do Shell (como no macOS Sequoia)
                    let _ = KillTimer(h, 7);
                    let mut c = POINT::default();
                    let _ = GetCursorPos(&mut c);
                    let mut p = c;
                    let _ = ScreenToClient(h, &mut p);
                    if let Some(i) = inf {
                        if hit_light(i, p) == 2 && i.style as u32 & WS_MAXIMIZEBOX.0 != 0 && GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 {
                            if let Some(sh) = find_window("ShellMensagens") {
                                let _ = PostMessageW(sh, reg_msg("ShellMenuVerde"), WPARAM(i.owner.0 as usize), makelparam(c.x, c.y + 14));
                            }
                        }
                    }
                    return LRESULT(0);
                }
                if let Some(i) = inf {
                    // o dono some da captura (o "ocultar as janelas ao gravar" do OBS): a faixa herda a regra
                    espelha_captura(i.owner, i.overlay);
                    // o Shell fechou (ou caiu) e não voltou em 20 s: a janela volta a ser do Windows (os botões do Mac
                    // ficavam depois de fechar o WacOS; Austin, Discord). Reiniciando, o Shell novo volta antes disso
                    let undo = G_MSG_UNDO.load(Ordering::SeqCst);
                    if undo != 0 && !G_PROPRIO.load(Ordering::SeqCst) && shell_sumiu() {
                        let _ = KillTimer(h, 1);
                        let _ = PostMessageW(i.owner, undo, WPARAM(0), LPARAM(0));
                        return LRESULT(0);
                    }
                    if i.custom {
                        // barra_mac_propria desligado com a janela já pega: solta (o modo leve volta na próxima varredura)
                        let undo = G_MSG_UNDO.load(Ordering::SeqCst);
                        if !barra_propria() && undo != 0 {
                            let _ = KillTimer(h, 1);
                            let _ = PostMessageW(i.owner, undo, WPARAM(0), LPARAM(0));
                            return LRESULT(0);
                        }
                        // o fundo do vazio das abas (Edge) some com o botão apertado na barra (arrastando uma aba) e
                        // volta ao soltar: repinta quando o estado muda
                        if i.vazio_x1 > i.vazio_x0 {
                            let oculto = !vazio_a_mostra(i);
                            if oculto != i.vazio_oculto {
                                paint(i);
                            }
                        }
                        sample_bar(i);
                        if !i.cromo && botoes_winui(i.owner, !i.recusa) {
                            i.n_regiao += 1;
                        }
                        // a faixa filha no topo das filhas do app (o Chromium cria as dele depois e elas ficavam por cima)
                        if i.filho && visible(i.overlay) && !faixa_no_topo(i) {
                            i.n_topo += 1;
                            let _ = SetWindowPos(i.overlay, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                        }
                        // onde ficam os botões: logo ao pegar a janela, depois de mudar de tamanho/ativar, e a cada 8 s ativa
                        // fora do Chromium a foto é da janela inteira (WinUI, UWP, Office): a barra deles quase não muda,
                        // então a cada 30 s em vez de 8 s (a foto custava um engasgo no app)
                        // recusada: confere de novo logo, mesmo sem foco (o Claude voltando ao tamanho grande ficava 18 s
                        // sem os botões do Mac porque a 2ª medida pegou o app no meio do redesenho)
                        let cada = match (i.recusa, i.cromo) {
                            (true, true) => 3000,
                            (true, false) => 10000,
                            (false, true) => 8000,
                            (false, false) => 30000,
                        };
                        // com o fundo do vazio das abas pintado (Edge), abrir/fechar aba muda o vazio: a foto
                        // confere mais seguido para o fundo acompanhar
                        let cada = if i.vazio_x1 > i.vazio_x0 { cada.min(1500) } else { cada };
                        // fora do Chromium a foto é a janela inteira (PrintWindow com o conteúdo do DWM), e no WinUI ela faz
                        // a janela piscar: lá só mede quando pedido (aparecer, mudar de tamanho) ou recusada, sem a volta
                        // periódica
                        let periodica = i.cromo || i.recusa;
                        if i.layout_at == 0 || (periodica && (i.active || i.recusa) && tick().wrapping_sub(i.layout_at) > cada) {
                            i.foto_motivo = if i.layout_at == 0 { "pedida" } else if i.recusa { "recusada" } else { "periódica" };
                            medir_barra(i);
                        }
                        diag_barra(i);
                    } else {
                        // idem no relógio: a filha dos botões do WinUI pode aparecer depois do attach
                        if class_name(i.owner) == "WinUIDesktopWin32WindowClass" && botoes_winui(i.owner, true) {
                            i.n_regiao += 1;
                        }
                        // o WinUI repõe região e preferência de canto a qualquer momento: sem recorte e com o
                        // arredondamento do DWM de volta (apply_region só mexe se a região tiver voltado)
                        if winui_caption_child(i.owner) {
                            apply_region(i);
                        }
                        sample_caption(i);
                    }
                    update_shadow(i);
                    // logo depois de aparecer ou ativar: relê a cada quadro até a cor firmar; depois, devagar
                    let fast = tick() < i.fast_until && (i.custom || i.need_color);
                    SetTimer(
                        h,
                        1,
                        if fast {
                            // logo depois do evento (o app repintando na cor nova) a cada volta do relógio do Windows
                            if !i.custom || (i.ativou_at != 0 && tick().wrapping_sub(i.ativou_at) < 250) {
                                RELE_COR_1_MS
                            } else {
                                RELE_COR_MS
                            }
                        } else if i.active {
                            if economia() { 3000 } else { 1500 }
                        } else if economia() {
                            8000
                        } else {
                            4000
                        },
                        None,
                    );
                }
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if let Some(i) = inf {
                    let p = pt_l;
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                    // o grupo movido (setas do Discord): o mouse vai para o app, que acende o botão no lugar de verdade
                    let (alvo, _) = alvo_movido(i, p);
                    // as cópias da direita (o ˅, o ⤢/▭ do Claude, a caixa de entrada do Discord) ficam em cima dos botões
                    // do Windows desenhados pelo Chromium: o movimento repassado leva a posição real do ponteiro (a
                    // dica e o realce do Chromium usam ela) e aparecia o "Close" com a ponta vermelha do Fechar. Lá o
                    // realce é só o nosso véu; o clique continua indo para o botão de verdade (pelo ponto da mensagem)
                    let repassa_mov = alvo == 1 || (alvo != 0 && !i.cromo);
                    if repassa_mov {
                        repassa_grupo(i, p, WM_MOUSEMOVE);
                    }
                    // o véu acompanha o botão debaixo do ponteiro nas cópias largas (só repinta quando muda de lugar)
                    if alvo >= 2 && (p.x - i.sobre_x).abs() >= 4 {
                        i.sobre_x = p.x;
                        if alvo == i.sobre && i.filho {
                            paint(i);
                        }
                    }
                    let saiu_do_grupo = i.sobre != 0 && alvo == 0;
                    if alvo != i.sobre {
                        if saiu_do_grupo {
                            sai_do_grupo(i);
                        }
                        i.sobre = alvo;
                        if i.filho {
                            paint(i);
                        }
                    }
                    // o realce do app na cópia: só liga o relógio se ainda não está correndo (o SetTimer o reiniciava).
                    // Só no Chromium: fora dele a foto é da janela inteira (PrintWindow com o conteúdo do DWM) e, a cada
                    // 250 ms com o mouse no ícone/título do WhatsApp ou no menu do Proton VPN, a janela piscava
                    if i.filho && i.cromo && repassa_mov {
                        i.recap_ate = tick().wrapping_add(400);
                        if !i.recap_on {
                            i.recap_on = true;
                            SetTimer(h, 11, REFOTO_MS, None);
                        }
                    }
                    // os símbolos (× − +) só em cima dos botões do Mac, como no Mac
                    let sc_ = scale(i.owner);
                    // o lado dos botões é o do ajuste (semaforos_direita), na barra padrão e na unificada
                    let direita = lights_right(i);
                    let luzes = if barra_integrada(i) { hit_light(i, p) >= 0 } else { alvo == 0
                        && if direita { (bar_rect(i).right - bar_rect(i).left - p.x) as f32 / sc_ < patch_l(i) } else { (p.x as f32 / sc_) < patch_l(i) } };
                    if luzes != i.hover_lights {
                        // O Chrome mantém a dica do botão Voltar ao entrar na faixa filha.
                        if luzes && i.coluna_pt != 0 && !saiu_do_grupo {
                            sai_do_grupo(i);
                        }
                        i.hover_lights = luzes;
                        paint(i);
                    }
                    // em cima do verde: conta o tempo parado; saiu dele: cancela
                    if hit_light(i, p) == 2 {
                        if GetPropW(h, w!("MacVerdeEspera")).0.is_null() {
                            let _ = SetPropW(h, w!("MacVerdeEspera"), HANDLE(1 as *mut _));
                            SetTimer(h, 7, 650, None);
                        }
                    } else if !RemovePropW(h, w!("MacVerdeEspera")).unwrap_or_default().0.is_null() {
                        let _ = KillTimer(h, 7);
                    }
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE_ => {
                if let Some(i) = inf {
                    i.hover_lights = false;
                    i.press = -1;
                    paint(i);
                    if i.sobre != 0 {
                        i.sobre = 0;
                        sai_do_grupo(i);
                        if i.filho {
                            paint(i);
                        }
                    }
                }
                let _ = RemovePropW(h, w!("MacVerdeEspera"));
                let _ = KillTimer(h, 7);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let _ = RemovePropW(h, w!("MacVerdeEspera"));
                let _ = KillTimer(h, 7);
                if let Some(i) = inf {
                    let p = pt_l;
                    let (mut alvo, _) = alvo_movido(i, p);
                    // WinUI 3 e UWP: o que anda para depois dos botões é o ícone e o título do app; o clique ali é da
                    // barra (arrastar, duplo clique)
                    if alvo == 1 && !i.cromo && matches!(class_name(i.owner).as_str(), "WinUIDesktopWin32WindowClass" | "ApplicationFrameWindow") {
                        alvo = 0;
                    }
                    if alvo == 2 {
                        i.press = 101; // o ˅: o clique inteiro vai quando o botão solta
                        SetCapture(h);
                        return LRESULT(0);
                    }
                    if alvo == 1 || alvo == 3 {
                        // o grupo movido (setas do Discord) e o levado para a direita (caixa de entrada e ajuda do
                        // Discord, sinawwaf): o clique inteiro vai quando o botão solta, como no ˅. Apertar repassado na
                        // hora fazia o Chromium prender o mouse, e o soltar de verdade caía no ponto da cópia, longe do
                        // botão: o app nunca via um clique completo e os ícones do canto não respondiam
                        i.press = 102 + alvo;
                        SetCapture(h);
                        return LRESULT(0);
                    }
                    i.press = hit_light(i, p);
                    if i.custom && i.press < 0 {
                        // barra própria, fora das bolinhas: é barra de título, como no Mac. Duplo clique amplia/restaura;
                        // senão arrasta a janela
                        let mut sp = p;
                        let _ = ClientToScreen(h, &mut sp);
                        let agora = GetMessageTime() as u32;
                        let (ultimo, onde) = *G_DUPLO.get();
                        let duplo = agora.wrapping_sub(ultimo) <= GetDoubleClickTime() && (sp.x - onde.x).abs() <= GetSystemMetrics(SM_CXDOUBLECLK) && (sp.y - onde.y).abs() <= GetSystemMetrics(SM_CYDOUBLECLK);
                        *G_DUPLO.get() = (if duplo { 0 } else { agora }, sp);
                        if duplo {
                            if comum::ampliacao::duplo_clique_barra(i.owner, i.style as u32) {
                                return LRESULT(0); // Mesa e Dock: preencher, minimizar ou nada
                            }
                            if i.style as u32 & WS_MAXIMIZEBOX.0 != 0 && !comum::ampliacao::alternar_cantos(i.owner, false) {
                                let _ = ShowWindow(i.owner, if zoomed(i.owner) { SW_RESTORE } else { SW_MAXIMIZE });
                            }
                            return LRESULT(0);
                        }
                        // nada de WM_NCLBUTTONDOWN no ponto do clique: por baixo da faixa da direita estão os botões do
                        // Chromium (o clique minimizava ou fechava). Só arrasta se o ponteiro andar.
                        if DragDetect(h, sp).as_bool() {
                            arrasta_janela(i.owner, sp);
                        }
                        return LRESULT(0);
                    }
                    SetCapture(h);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let Some(i) = inf else { return LRESULT(0) };
                let p = pt_l;
                if i.press == 103 || i.press == 105 {
                    // soltou no mesmo grupo em que apertou: mover, apertar e soltar de uma vez no botão de verdade
                    let alvo = i.press - 102;
                    i.press = -1;
                    if alvo_movido(i, p).0 == alvo {
                        repassa_grupo(i, p, WM_LBUTTONDOWN);
                        repassa_grupo(i, p, WM_LBUTTONUP);
                    }
                    return LRESULT(0);
                }
                if i.press == 101 {
                    // o ˅: mover, apertar e soltar de uma vez no de verdade (o Chrome cancela se vierem separados)
                    i.press = -1;
                    if alvo_movido(i, p).0 == 2 {
                        repassa_grupo(i, p, WM_LBUTTONDOWN);
                        repassa_grupo(i, p, WM_LBUTTONUP);
                        let _ = SetPropW(h, w!("MacSetaMenu"), HANDLE(std::ptr::null_mut()));
                        SetTimer(h, 9, 40, None);
                    }
                    return LRESULT(0);
                }
                let k = hit_light(i, p);
                let st = i.style as u32;
                if k >= 0 && k == i.press {
                    if k == 0 {
                        let _ = PostMessageW(i.owner, WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
                    } else if k == 1 && st & WS_MINIMIZEBOX.0 != 0 {
                        notify_minimize(i.owner);
                        let _ = ShowWindow(i.owner, SW_MINIMIZE);
                    } else if k == 2 && st & WS_MAXIMIZEBOX.0 != 0 && i.custom {
                        if !comum::ampliacao::alternar_cantos(i.owner, false) {
                            let _ = ShowWindow(i.owner, if zoomed(i.owner) { SW_RESTORE } else { SW_MAXIMIZE }); // (o Chromium ignora o SC_MAXIMIZE postado)
                        }
                    } else if k == 2 && st & WS_MAXIMIZEBOX.0 != 0 {
                        toggle_zoom(i);
                    }
                }
                i.press = -1;
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, w_, l),
        }
    })
}
/// a faixa e os cantos ficam logo acima da janela (o Cubase traz as janelas de plug-in para a frente com
/// SWP_NOOWNERZORDER e elas passavam por cima das próprias janelas de dono)
pub fn keep_above(i: &Info) {
    let h = i.owner;
    if !visible(h) {
        return;
    }
    unsafe {
        for o in [if i.filho { i.minis } else { i.overlay }, i.corner[0]] {
            if !visible(o) {
                continue;
            }
            // logo acima da janela: só as camadas dela (faixa, cantos, prévia) podem estar no meio
            let mut above = false;
            let mut x = GetWindow(h, GW_HWNDPREV).unwrap_or_default();
            while !x.0.is_null() {
                if x == o {
                    above = true;
                    break;
                }
                if owner_of(x) != h && IsWindowVisible(x).as_bool() {
                    break; // outra janela no meio: não está colada
                }
                x = GetWindow(x, GW_HWNDPREV).unwrap_or_default();
            }
            if above {
                continue;
            }
            let prev = GetWindow(h, GW_HWNDPREV).unwrap_or_default();
            // logo abaixo de uma janela "sempre por cima" (o Dock, uma janela fixada) a camada viraria "sempre por cima"
            // também, e com ela o app (Discord: Brave, WhatsApp e ChatGPT presos por cima de tudo, às vezes até depois de
            // fechar o WacOS). A janela é a de cima da faixa normal: HWND_TOP põe a camada logo acima dela
            let topo = |x: HWND| GetWindowLongW(x, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            let prev = if !prev.0.is_null() && topo(prev) && !topo(h) { HWND::default() } else { prev };
            let _ = SetWindowPos(o, if prev.0.is_null() { HWND_TOP } else { prev }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
}
pub fn place_overlay(i: &mut Info) {
    if i.overlay.0.is_null() || i.transit {
        return;
    }
    unsafe {
        if !GetPropW(i.owner, w!("MacJanelaPintando")).0.is_null() {
            return; // aparecendo: a barra espera a janela pintar
        }
        let show = !(i.custom && (i.recusa || i.oculto_compact)) && visible(i.owner) && !iconic(i.owner) && !fullscreen(i.owner) && !controles::is_alert(i.owner) && !taken_by_shell(i.owner);
        // a faixa filha some e volta junto com a janela: minimizada, fica como está, e ao restaurar já está lá
        // (escondê-la e mostrá-la de novo depois fazia os botões do Windows piscarem; PR #263)
        if !show && i.filho && iconic(i.owner) && !(i.custom && i.recusa) {
            return;
        }
        if !show {
            let _ = ShowWindow(i.overlay, SW_HIDE);
            if !i.minis.0.is_null() {
                let _ = ShowWindow(i.minis, SW_HIDE);
            }
            return;
        }
        paint(i); // UpdateLayeredWindow já posiciona e redimensiona
        if !visible(i.overlay) {
            let _ = ShowWindow(i.overlay, SW_SHOWNOACTIVATE);
            keep_above(i);
            if i.custom {
                minis(i);
            }
        }
    }
}
fn luma_escura(c: u32) -> bool {
    (get_r(c) as u32 * 299 + get_g(c) as u32 * 587 + get_b(c) as u32 * 114) / 1000 < 128
}
/// barra com a cor do próprio app (como no Mac); antes da primeira leitura, a cor da barra do Mac no tema do Windows
pub fn apply_colors(i: &mut Info) {
    if i.custom {
        return; // barra própria: a cor, a borda e o escuro são do app
    }
    if fundo_dwm(i.owner) {
        // Mica/Acrylic: a barra é o fundo do DWM (sem a cor por cima) e o claro/escuro é o que o app escolheu
        let mut dk = 0i32;
        unsafe {
            let _ = DwmGetWindowAttribute(i.owner, DWMWINDOWATTRIBUTE(20), &mut dk as *mut _ as *mut _, 4);
            let def = 0xFFFF_FFFFu32; // DWMWA_COLOR_DEFAULT
            let _ = DwmSetWindowAttribute(i.owner, DWMWINDOWATTRIBUTE(35), &def as *const _ as *const _, 4);
            let _ = DwmSetWindowAttribute(i.owner, DWMWINDOWATTRIBUTE(34), &def as *const _ as *const _, 4);
        }
        i.dark = dk != 0;
        return;
    }
    let mut cap = if let Some(bg) = controles::styled_bg(i.owner) {
        bg
    } else {
        i.cap
    };
    if cap == CLR_INVALID {
        i.dark = dark();
        cap = if i.dark { rgb(0x2D, 0x2D, 0x2F) } else { rgb(0xE9, 0xE9, 0xEA) };
    } else {
        i.dark = luma_escura(cap);
    }
    unsafe {
        let _ = DwmSetWindowAttribute(i.owner, DWMWINDOWATTRIBUTE(35), &cap as *const _ as *const _, 4); // DWMWA_CAPTION_COLOR
        // tela cheia (vídeo, jogo): sem a borda fina colorida, cuja cor (lida do topo da janela) mudava com o vídeo (issue #101)
        let border = if i.rgn.cx != 0 || fullscreen(i.owner) { 0xFFFF_FFFE } else { rgb(get_r(cap) * 8 / 10, get_g(cap) * 8 / 10, get_b(cap) * 8 / 10) };
        let _ = DwmSetWindowAttribute(i.owner, DWMWINDOWATTRIBUTE(34), &border as *const _ as *const _, 4);
    }
    paint_nc(i);
    unsafe {
        let dk: i32 = i.dark as i32;
        let _ = DwmSetWindowAttribute(i.owner, DWMWINDOWATTRIBUTE(20), &dk as *const _ as *const _, 4); // DWMWA_USE_IMMERSIVE_DARK_MODE
    }
}
/// a cor mais comum numa faixa de 4 px (src: a tela ou o DC da própria janela); CLR_INVALID se não deu
pub fn strip_color(src: HDC, x: i32, y: i32, w_: i32) -> u32 {
    const H: i32 = 4;
    unsafe {
        let mem = CreateCompatibleDC(src);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w_, biHeight: -H, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            return CLR_INVALID;
        };
        let old = SelectObject(mem, bmp);
        let ok = BitBlt(mem, 0, 0, w_, H, src, x, y, SRCCOPY).is_ok();
        let px = std::slice::from_raw_parts(bits as *const u32, (w_ * H) as usize);
        let mut count: Vec<(u32, i32)> = Vec::new();
        for yy in 0..H {
            let mut xx = w_ / 10;
            while xx < w_ - w_ / 10 {
                let v = px[(yy * w_ + xx) as usize] & 0xFFFFFF;
                match count.iter_mut().find(|p| p.0 == v) {
                    Some(p) => p.1 += 1,
                    None => count.push((v, 1)),
                }
                xx += (w_ / 40).max(1);
            }
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        if !ok || count.is_empty() {
            return CLR_INVALID;
        }
        let v = count.iter().max_by_key(|p| p.1).unwrap().0; // BGR do DIB
        let c = rgb(((v >> 16) & 255) as u8, ((v >> 8) & 255) as u8, (v & 255) as u8);
        if c == 0 {
            CLR_INVALID // preto puro: o app ainda não desenhou
        } else {
            c
        }
    }
}
/// usa a cor lida: aplica na hora; guarda só quando duas leituras seguidas concordam
pub fn use_color(i: &mut Info, c: u32) {
    if c == CLR_INVALID || i.tool {
        return; // plug-in: barra escura fixa
    }
    // ampliando, ou logo depois: o topo do app vem preto
    if i.transit || (tick().wrapping_sub(i.color_freeze_until) as i32) < 0 {
        return;
    }
    let stable = c == i.last_read;
    i.last_read = c;
    if stable {
        i.need_color = false;
        if i.cor_gravada != c {
            i.cor_gravada = c;
            save_color(i.owner, c);
        }
    }
    if c == i.cap {
        return;
    }
    i.cap = c;
    apply_colors(i);
    paint(i);
}
/// direto da imagem da própria janela (quem desenha com GDI); quem desenha pela placa de vídeo devolve preto
pub fn sample_own_dc(i: &mut Info) -> bool {
    if iconic(i.owner) {
        return false;
    }
    let cr = client_rect(i.owner);
    if cr.right < 60 || cr.bottom < 30 {
        return false;
    }
    let c = unsafe {
        let dc = GetDC(i.owner);
        let c = strip_color(dc, 0, 1, cr.right);
        ReleaseDC(i.owner, dc);
        c
    };
    if c == CLR_INVALID {
        return false;
    }
    use_color(i, c);
    true
}
/// lê a cor do topo da área do app, logo abaixo da barra (só com a janela na frente: senão pode estar coberta)
pub fn sample_caption(i: &mut Info) {
    unsafe {
        if GetForegroundWindow() != i.owner || iconic(i.owner) {
            return;
        }
        // antes de o app pintar a janela, a tela ali ainda mostra o que está atrás dela: no diálogo de exportar do Ableton
        // os clipes teal de trás viravam a cor da barra, do quadro e dos botões apagados (09/12/2026)
        if i.pintou_at == 0 || tick().wrapping_sub(i.pintou_at) < 300 {
            return;
        }
        let c = client_origin(i.owner);
        let cr = client_rect(i.owner);
        if cr.right < 60 || cr.bottom < 30 {
            return;
        }
        // a faixa dos botões do Mac (por cima) pode descer sobre o topo da área do app: lendo ali, a DLL relia a própria
        // cor da barra e uma cor errada nunca mais saía. Lê logo abaixo dela
        let mut y = c.y + 1;
        if !i.overlay.0.is_null() && visible(i.overlay) {
            let ov = win_rect(i.overlay);
            if ov.left < c.x + cr.right && ov.right > c.x && ov.top <= y && ov.bottom > y {
                y = ov.bottom + 1;
            }
        }
        if y > c.y + cr.bottom - 8 {
            return;
        }
        let screen = GetDC(None);
        let cor = strip_color(screen, c.x, y, cr.right);
        ReleaseDC(None, screen);
        use_color(i, cor);
    }
}
fn bgr_to_cor(v: u32) -> u32 {
    rgb(((v >> 16) & 255) as u8, ((v >> 8) & 255) as u8, (v & 255) as u8)
}
/// detecta a borda inferior da barra ao lado dos botões: para tanto em uma mudança de região (2 px seguidos) quanto em
/// um separador horizontal de 1 px (ex.: divisória fina em janelas claras do Chromium/Electron)
fn bar_bottom_y(at: &dyn Fn(i32, i32) -> u32, right: u32, ini: i32, xr: i32, y0: i32, h: i32, sc: f32) -> i32 {
    let min_sep_y = (24.0 * sc) as i32;
    let span = (xr - ini + 1).max(1);
    for y in y0..h {
        if !perto(at(xr, y), right) && !perto(at(xr, y + 1), right) {
            return y;
        }
        if y >= min_sep_y && !perto(at(xr, y), right) {
            let mut diff = 0;
            for x in ini..=xr {
                if !perto(at(x, y), right) {
                    diff += 1;
                }
            }
            if diff * 5 >= span * 4 {
                return y;
            }
        }
    }
    h
}
fn perto(a: u32, b: u32) -> bool {
    let d = ((a & 255) as i32 - (b & 255) as i32).abs() + (((a >> 8) & 255) as i32 - ((b >> 8) & 255) as i32).abs() + (((a >> 16) & 255) as i32 - ((b >> 16) & 255) as i32).abs();
    d <= 12
}
fn mais_comum(v: &[u32]) -> Option<u32> {
    let mut cnt: Vec<(u32, i32)> = Vec::new();
    for &x in v {
        match cnt.iter_mut().find(|p| p.0 == x) {
            Some(p) => p.1 += 1,
            None => cnt.push((x, 1)),
        }
    }
    // o primeiro com a contagem máxima (como o max_element do C++)
    let mut best: Option<(u32, i32)> = None;
    for c in cnt {
        if best.is_none_or(|b| c.1 > b.1) {
            best = Some(c);
        }
    }
    best.map(|b| b.0)
}
// Na coluna recolhida, à direita do verde ficam as ferramentas ou o painel
// expandido. A margem abaixo da faixa (até 48 pt) pertence sempre à coluna.
fn ponto_coluna(sc: f32) -> POINT {
    POINT { x: (6.0 * sc).round() as i32, y: (52.0 * sc).round() as i32 }
}

fn cor_coluna(at: &dyn Fn(i32, i32) -> u32, x0: i32, y0: i32, w: i32, h: i32, sc: f32) -> Option<u32> {
    let p = ponto_coluna(sc);
    let (x, y) = (x0 + p.x, y0 + p.y);
    if x < 1 || y < 1 || x + 1 >= w || y + 1 >= h {
        return None;
    }
    let amostra: [u32; 9] = std::array::from_fn(|k| at(x + (k % 3) as i32 - 1, y + (k / 3) as i32 - 1));
    let cor = mais_comum(&amostra)?;
    (cor != 0 && amostra.iter().filter(|&&c| perto(c, cor)).count() >= 5).then_some(cor)
}

/// A janela da frente também pode ter o menu verde sobre a coluna.
pub fn pontos_a_mostra(i: &Info) -> (bool, bool) {
    unsafe {
        if i.coluna_pt == 0 && GetForegroundWindow() == i.owner {
            return (true, true);
        }
        let f = frame_rect(i.owner);
        let sc = scale(i.owner);
        let mostra = |p: POINT| {
            let at = WindowFromPoint(p);
            let root = if at.0.is_null() { HWND::default() } else { GetAncestor(at, GA_ROOT) };
            root == i.owner || root == i.overlay
        };
        (
            if i.coluna_pt != 0 {
                let p = ponto_coluna(sc);
                mostra(POINT { x: f.left + p.x, y: f.top + p.y })
            } else {
                mostra(POINT { x: f.left + ((patch_left(i) + 12.0) * sc) as i32, y: f.top + (5.0 * sc) as i32 })
            },
            mostra(POINT { x: f.right - ((patch_r(i) + 12.0) * sc) as i32, y: f.top + (5.0 * sc) as i32 }),
        )
    }
}
/// modo barra própria: lê a cor da barra do app ao lado dos botões dele e na esquerda, e a altura da barra
pub fn sample_bar(i: &mut Info) {
    if iconic(i.owner) || !visible(i.owner) || i.transit {
        return;
    }
    if i.size_at != 0 && tick().wrapping_sub(i.size_at) < 700 {
        return; // a janela ainda está assentando
    }
    let f = frame_rect(i.owner);
    let sc = scale(i.owner);
    unsafe {
        // inativa também (o Chrome clareia a barra ao perder o foco): cada lado só é lido da tela se o ponto dele está à
        // mostra. Coberto (o Claude ao lado do Chrome maximizado): a cor vem da foto do próprio app (medir_barra), que
        // não depende do que está por cima. Antes desistia dos dois lados e a faixa ficava na cor inicial (#202020),
        // um retângulo escuro atrás dos botões até o app ser ativado de novo
        let (ver_esq, ver_dir) = pontos_a_mostra(i);
        // toda coberta (o ChatGPT atrás do Chrome maximizado): o Chromium nem desenha, a foto do app sai cinza; ficam
        // as cores da última vez em que ela estava à mostra
        if !ver_esq && !ver_dir {
            return;
        }
        if !(ver_esq && ver_dir) {
            let estado = i.active as i32;
            // (200 ms depois de ativar/desativar: o app ainda repinta a barra na cor nova)
            let desde = tick().wrapping_sub(i.fast_until.wrapping_sub(700));
            if i.cromo && i.cor_foto_ativa != estado && i.layout_at != 0 && desde > 200 {
                i.cor_foto_ativa = estado;
                i.layout_at = 0; // a próxima volta do relógio mede pela foto do app, e as cores vêm junto
            }
            if !ver_esq && !ver_dir {
                return;
            }
        }
        let (w_, h) = (f.right - f.left, ((64.0 * sc) as i32).min(f.bottom - f.top));
        if w_ < 300 || h < 20 {
            return;
        }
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
        let _ = BitBlt(mem, 0, 0, w_, h, screen, f.left, f.top, SRCCOPY);
        let px = std::slice::from_raw_parts(bits as *const u32, (w_ * h) as usize);
        let at = |x: i32, y: i32| px[(y.clamp(0, h - 1) * w_ + x.clamp(0, w_ - 1)) as usize] & 0xFFFFFF;
        let mut xr = w_ - ((patch_r(i) + 4.0) * sc) as i32;
        let y0 = (5.0 * sc) as i32;
        // a cor mais comum num trecho de 30 pt logo antes dos botões (um ponto só às vezes caía num ícone)
        let ini = (xr - (30.0 * sc) as i32).max(0);
        let trecho: Vec<u32> = (ini..=xr).map(|x| at(x, y0)).collect();
        let right = mais_comum(&trecho).unwrap_or(at(xr, y0));
        let mut x = xr;
        while x >= ini {
            if at(x, y0) == right {
                xr = x; // a altura é medida numa coluna dessa cor
                break;
            }
            x -= 1;
        }
        // altura da barra: desce ao lado dos botões enquanto a cor é a mesma (incluindo separador de 1 px)
        let mut bar_h = bar_bottom_y(&at, right, ini, xr, y0, h, sc);
        // esquerda: a cor mais comum numa linha do topo, logo depois da faixa dos botões do Mac (só 24 pt)
        let lx = if i.custom { (patch_left(i) * sc) as i32 + 4 } else { (PATCH_L * sc) as i32 + 4 };
        // 3 pt do topo e não 5: com o gancho das abas a 1ª aba começa logo depois dos botões e a linha a 5 pt já cai dentro
        // dela (o Brave: a faixa atrás dos botões saía na cor da aba ativa, #39393B, e não na da barra, #1F1F23)
        let yl = (3.0 * sc) as i32;
        let linha: Vec<u32> = (lx..w_.min(lx + (24.0 * sc) as i32)).map(|x| at(x, yl)).collect();
        // com o gancho, logo depois da faixa fica o ˅ (Edge: fundo próprio 282828) ou a 1ª aba (333333), e a faixa
        // saía nessa cor, um retângulo arredondado em volta dos botões. A cor dela é o fundo da linha das abas. A
        // mais comum da linha a 5 pt entre as faixas pegava a aba ativa (333333, a cor das ferramentas) porque o
        // vazio que o Edge nem desenha, preto puro, ficava fora da conta e a aba dominava o trecho; o fundo de
        // verdade é o escuro em volta do ˅ e da aba (161616 na janela real do Edge, 14/12/2026). Ele aparece na
        // linha do topo (2 pt), acima dos cartões das abas e do ˅, logo depois da faixa da esquerda. As duas
        // faixas e o vazio pintado levam essa cor
        let fundo_linha = if gancho_vivo() && !i.vert && i.coluna_pt == 0 {
            let yy2 = (2.0 * sc) as i32;
            let a = ((patch_left(i) * sc) as i32 + 1).max(0);
            let v: Vec<u32> = (a..w_.min(a + (40.0 * sc) as i32)).map(|x| at(x, yy2)).filter(|&c| c != 0).collect();
            mais_comum(&v).or_else(|| {
                let v: Vec<u32> = (lx.max(0)..xr.max(lx)).step_by(2).map(|x| at(x, y0)).filter(|&c| c != 0).collect();
                mais_comum(&v)
            })
        } else {
            None
        };
        // gancho das abas, linha horizontal (Chrome 159): logo depois da faixa o Chrome desenha um traço vertical (o
        // separador depois do ˅ escondido) e, no topo da janela, uma linha de 1 px. A faixa parava antes do traço e
        // cobria a linha: os botões ficavam numa caixa com borda à direita e sem a linha em cima. Mede os dois aqui
        let forma_antes = (i.sep_ext, i.borda_topo);
        if let Some(fundo) = fundo_linha.filter(|_| ver_esq && i.cromo && i.filho && !i.phoenix) {
            let pl = (patch_left(i) * sc) as i32;
            if pl != i.sep_pl {
                i.sep_pl = pl; // a faixa mudou de largura (o ˅ andou): o traço é medido de novo
                i.sep_ext = 0;
            }
            // a busca começa onde a faixa termina (o que ela cobre é a cor dela, não o Chrome): achando o traço, ela
            // passa a cobri-lo e a medida seguinte não o vê mais; a medida fica até a faixa mudar de largura
            let x0 = (pl + i.sep_ext.max(0)).clamp(0, w_ - 1);
            let lim = (x0 + (14.0 * sc) as i32).min(w_ - 1);
            let ym = (i.bar_h.max((30.0 * sc) as i32) / 2).clamp(1, h - 2);
            let fora = |x: i32| x >= w_ || !perto(at(x, ym), fundo);
            // o traço: até 3 pt fora do fundo, com fundo depois; mais largo é uma aba (arrastada ou a 1ª) e não muda nada
            let larg = (3.0 * sc).ceil() as i32;
            if let Some(a) = (x0..lim).find(|&x| fora(x)) {
                if let Some(b) = (a..(a + larg + 1).min(w_)).find(|&x| !fora(x)) {
                    i.sep_ext = b + 1 - pl;
                }
            }
            // a linha do topo: a cor mais comum da 1ª linha, logo depois da faixa (e do traço)
            let a = (pl + i.sep_ext.max(0) + 2).min(w_ - 1);
            let v: Vec<u32> = (a..w_.min(a + (40.0 * sc) as i32)).map(|x| at(x, 0)).filter(|&c| c != 0).collect();
            i.borda_topo = match mais_comum(&v) {
                Some(c) if !perto(c, fundo) => bgr_to_cor(c),
                _ => CLR_INVALID,
            };
        } else if !gancho_vivo() || i.vert || i.coluna_pt != 0 {
            i.sep_ext = 0;
            i.borda_topo = CLR_INVALID;
        }
        // abas verticais: a faixa da esquerda fica sobre o cabeçalho da barra lateral, cuja cor difere da linha das
        // ferramentas (medido no Chrome 159, 14/12/2026: barra lateral 2B2B2B, ferramentas 3C3C3C na janela
        // inativa; com tema, 1E2C34 contra 2B3E49). A cor dela é a mais comum da linha do topo dentro da barra
        // lateral, depois da faixa dos botões
        let fundo_lateral = if i.coluna_pt != 0 {
            cor_coluna(&at, 0, 0, w_, h, sc)
        } else if i.vert && i.vert_x > lx + (24.0 * sc) as i32 {
            let v: Vec<u32> = (lx.max(0)..w_.min(i.vert_x - 4)).step_by(2).map(|x| at(x, y0)).filter(|&c| c != 0).collect();
            mais_comum(&v)
        } else {
            None
        };
        // fora do Chromium a altura também é medida do lado esquerdo, logo depois da faixa, e vale a menor: no WhatsApp
        // (WinUI) o cabeçalho da conversa aberta tem a cor da barra e a medida do lado direito descia até o limite de
        // 48 pt; a faixa da esquerda cobria 10 px do topo do painel ao lado (o canto e a borda dele), um retângulo da
        // cor da barra por cima do painel (07/12/2026)
        let mut bar_h_esq = 0;
        if i.custom && !i.cromo && ver_esq {
            if let Some(cor) = mais_comum(&linha) {
                if let Some(xl) = (lx..w_.min(lx + (24.0 * sc) as i32)).find(|&x| at(x, yl) == cor) {
                    bar_h_esq = h;
                    for y in y0..h {
                        if !perto(at(xl, y), cor) && !perto(at(xl, y + 1), cor) {
                            bar_h_esq = y;
                            break;
                        }
                    }
                }
            }
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        let left = fundo_lateral.or(fundo_linha).or_else(|| mais_comum(&linha)).unwrap_or(right);
        // à direita também é o fundo da linha das abas: a leitura perto dos botões do Windows lê a própria faixa
        // (e o vazio pintado) e perpetuava a cor da aba ativa
        let right = fundo_linha.unwrap_or(right);
        bar_h = bar_h.clamp((30.0 * sc) as i32, (48.0 * sc) as i32); // mínimo 30 pt (o Discord media 20)
        if !ver_dir {
            bar_h = if i.bar_cor > 0 { i.bar_cor } else { (32.0 * sc) as i32 }; // medida do lado direito: coberto, fica a de antes
        }
        // (só se não for mais baixa que os botões do Windows do próprio app: mais baixa é um desenho do app na coluna
        // medida, não o fim da barra)
        if i.sem_botoes_dir {
            // Zen Browser sem botões do Windows à direita: o topo direito é a página web, então a altura acompanha a linha superior da barra lateral
            bar_h = (40.0 * sc) as i32;
        } else if bar_h_esq > 0 && bar_h_esq >= i.botoes_h.max((30.0 * sc) as i32) && bar_h_esq < bar_h {
            if i.bar_h_esq_avisada != bar_h_esq {
                i.bar_h_esq_avisada = bar_h_esq;
                conta(i.owner, &format!("altura da barra pela esquerda {} px (pela direita {})", bar_h_esq, bar_h));
            }
            bar_h = bar_h_esq;
        }
        i.bar_cor = bar_h;
        if gancho_vivo() {
            let h5 = f32::from_bits(G_LP_H5.load(Ordering::SeqCst));
            let h9 = f32::from_bits(G_LP_H9.load(Ordering::SeqCst));
            // a linha das abas do Chromium tem a altura dos botões do Windows (h9): a barra medida por cor pode parar no
            // mínimo de 30 pt e os botões ficavam ~5 px acima das abas (Thorium); só cresce, nunca encolhe
            if h9 >= 30.0 && h9 <= 48.0 {
                bar_h = bar_h.max((h9 * sc) as i32);
            }
            if i.lp_h_log != (h5 as i32, h9 as i32, bar_h) {
                i.lp_h_log = (h5 as i32, h9 as i32, bar_h);
                conta(i.owner, &format!("gancho: altura original {} / {} pt, barra medida {} px", h5, h9, bar_h));
            }
        }
        if !i.sem_botoes_dir && i.bar_glyph != 0 {
            bar_h = i.bar_glyph; // a medida pelos botões do app vale mais (medir_barra)
        }
        // (Discord novo: as cores vêm da foto do app, em medir_desenho. A tela pegava o que outro programa desenha por cima,
        // e a cor errada ficava lembrada)
        let ver_esq = ver_esq && (i.coluna_pt == 0 || fundo_lateral.is_some());
        let lc = if ver_esq && !i.phoenix { bgr_to_cor(left) } else { i.left_color };
        let rc = if ver_dir && !i.phoenix { bgr_to_cor(right) } else { i.right_color };
        // a cor deste estado, já assentada (250 ms depois de ativar/desativar o app repintou), fica lembrada
        // (o evento: ativar, desativar, trocar de aba ou de tema)
        let assentada = i.ativou_at == 0 || tick().wrapping_sub(i.ativou_at) > 250;
        if ver_esq && ver_dir && assentada && !i.phoenix {
            let escuro = dark();
            let k = cores_k(i.active, escuro);
            if !i.cores_ok[k] || i.cores_mem[k] != (lc, rc) {
                i.cores_mem[k] = (lc, rc);
                i.cores_ok[k] = true;
                cores_gravar(i.owner, i.active, escuro, (lc, rc));
            }
            lembra_cor_titulo(i, i.active, escuro, (lc, rc));
            // medida: a faixa ficou na cor certa já no quadro do evento, ou quanto tempo levou
            if !i.cor_conferida {
                i.cor_conferida = true;
                // até a faixa mudar para a cor certa (a conferência em si só vem depois de o app assentar, 250 ms+)
                let ms = tick().wrapping_sub(i.ativou_at);
                let ms = if i.cor_mudou_at != 0 && (i.cor_mudou_at.wrapping_sub(i.ativou_at) as i32) >= 0 { i.cor_mudou_at.wrapping_sub(i.ativou_at) } else { ms };
                if lc == i.left_color && rc == i.right_color && !(i.cor_mudou_at != 0 && (i.cor_mudou_at.wrapping_sub(i.ativou_at) as i32) > 0) {
                    conta(i.owner, &format!("cor certa já ao {} (lembrada), 0 ms", i.cor_evento));
                } else {
                    conta(i.owner, &format!("cor errada ao {}: certa {} ms depois", i.cor_evento, ms));
                }
            }
        }
        if lc == i.left_color && rc == i.right_color && bar_h == i.bar_h {
            if forma_antes != (i.sep_ext, i.borda_topo) {
                paint(i); // só o traço ou a linha do topo do Chrome mudou
            }
            return;
        }
        if bar_h != i.bar_h {
            i.layout_at = 0; // outra altura de barra: mede de novo onde ficam os botões
        }
        i.n_cor += 1;
        i.cor_mudou_at = tick() | 1;
        i.cor_ult = [i.left_color, lc, i.right_color, rc, i.bar_h as u32, bar_h as u32];
        i.left_color = lc;
        i.right_color = rc;
        i.bar_h = bar_h;
        i.dark = luma_escura(lc); // o fundo dos botões do Mac
    }
    medir_botoes(i);
    place_overlay(i);
}
// ---- a medida da barra própria (botões do app, grupo movido, ˅ do Chrome)
pub static G_LP_SLOT: AtomicIsize = AtomicIsize::new(0); // o gancho das abas do Chrome está posto (gancho_abas)
pub static G_ULTIMO_PATCH: Global<f32> = Global::new(0.0);
/// largura (pt) da área reservada no começo da linha das abas (gancho)
pub static G_LEAD_W: AtomicU32 = AtomicU32::new(0);
pub fn lead_w_get() -> f32 {
    f32::from_bits(G_LEAD_W.load(Ordering::SeqCst))
}
pub fn lead_w_set(v: f32) {
    G_LEAD_W.store(v.to_bits(), Ordering::SeqCst);
}
/// quanto a área reservada encolhe para o ˅ de verdade caber debaixo dos botões do Mac (pt)
pub static G_SETA_AJUSTE: Global<f32> = Global::new(0.0);
/// este processo é o Edge? (a DLL roda dentro do programa)
pub fn eh_edge() -> bool {
    exe_name() == "msedge.exe"
}
/// onde a linha das abas começa (pt): no Chrome, a área dos botões menos o ajuste do ˅ escondido. No Edge o ˅ fica
/// visível logo depois dos botões, como no Edge do Mac (no Chrome do Mac ele fica na ponta direita; no Edge do Mac,
/// na esquerda): a área reservada é a faixa dos botões mais uma folga, fixa, sem medida nenhuma
pub fn lead_alvo(i: &Info) -> f32 {
    if eh_edge() {
        patch_l(i) + 6.0
    } else if i.vert {
        // abas verticais: sem ˅ escondido, a área reservada é a dos botões e pronto (o ≡ do cabeçalho da barra
        // lateral começa logo depois dela, como medido no Chrome 159, 14/12/2026)
        lead_w(i)
    } else {
        lead_w(i) - *G_SETA_AJUSTE.get()
    }
}
/// Chrome com o gancho: o ˅ (~28 pt com fundo próprio) logo depois da área reservada. Achou: a área reservada encolhe
/// para a 1ª aba ficar no lugar de sempre, com o ˅ escondido debaixo da faixa dos botões, e a cópia dele vai para a
/// ponta direita. Não achou (desafixado): normal.
/// No Edge nada disso: sem cópia e sem encolher a área. Medido no Edge 159 (14/12/2026): o bloco de tinta do ˅ se
/// funde com a 1ª aba (largura 72) e a medida alternava aceita/recusada a cada foto; cada aceite encolhia a área e
/// refez a linha, o que mudava a medida seguinte: ~68 fotos, ~68 mudanças de lugar das cópias e ~235 voltas da faixa
/// ao topo a cada 5 s, sem parar, com o ˅ pulando entre os botões e a ponta direita. Com a área fixa o ˅ de verdade
/// fica à mostra na esquerda e a linha não se mexe.
#[allow(clippy::too_many_arguments)]
pub fn medir_seta(i: &mut Info, at: &dyn Fn(i32, i32) -> u32, dist: &dyn Fn(u32, u32) -> i32, bg: u32, x0: i32, x1: i32, y0: i32, ya: i32, yb: i32, sc: f32) {
    // com o mouse na linha das abas o realce da 1ª aba muda a medida do ˅: o ajuste só muda com o ponteiro fora dela.
    // Maximizada, cada ajuste refaz a janela (restaurar e ampliar de novo) e o realce mudava a medida de novo: os
    // botões do Mac e a área reservada sumiam com o mouse na 1ª aba (Discord, TON)
    let parado = i.sobre != 0 || i.recap_on || ponteiro_na_barra(i);
    // abas verticais (Chrome): também não há ˅ na linha de cima para esconder nem copiar; a área reservada fica
    // fixa como no Edge, senão a medida do bloco de tinta do cabeçalho da barra lateral mexia no ajuste à toa
    if eh_edge() || i.vert {
        i.seta_w = 0;
        i.seta_pend_n = 0;
        i.seta_aj_n = 0;
        let diag = ((lead_w_get() * sc).round() as i32 & 0xFFF) << 20;
        unsafe {
            let _ = SetPropW(i.owner, w!("MacJanelaSeta"), HANDLE(diag as isize as *mut _));
        }
        let alvo = lead_alvo(i);
        if !parado && (lead_w_get() - alvo).abs() > 1.0 {
            lead_w_set(alvo);
            i.remedir = true; // mede de novo depois de o Edge refazer a linha
            refaz_barra(i.owner);
        }
        return;
    }
    let lead = x0 + (lead_w_get() * sc).round() as i32;
    // só na faixa do meio da linha (±10 pt): embaixo, o "pé" curvo da 1ª aba encosta no fundo do ˅
    let cy = (ya + yb) / 2;
    let (ba, bb) = (ya.max(cy - (10.0 * sc) as i32), yb.min(cy + (10.0 * sc) as i32));
    let ink = |x: i32| (ba..bb).any(|y| dist(at(x, y), bg) > 40);
    let (mut s, mut e, mut gap) = (-1, -1, 0);
    let mut x = x0.max(lead - (2.0 * sc) as i32);
    while x < x1.min(lead + (70.0 * sc) as i32) {
        if ink(x) {
            if s < 0 {
                s = x;
            }
            e = x;
            gap = 0;
        } else if s >= 0 {
            gap += 1;
            if gap >= (3.0 * sc) as i32 {
                break;
            }
        }
        x += 1;
    }
    let w_ = e - s + 1;
    let mut m = [0; 4]; // a medida desta foto: x, y, largura, altura do ˅ (largura 0: não achou)
    if s >= 0 && w_ >= (18.0 * sc) as i32 && w_ <= (44.0 * sc) as i32 && s <= lead + (14.0 * sc) as i32 {
        let (mut ymin, mut ymax) = (i32::MAX, -1);
        for xx in s + 2..=e - 2 {
            for y in ya..yb {
                if dist(at(xx, y), bg) > 40 {
                    ymin = ymin.min(y);
                    ymax = ymax.max(y);
                }
            }
        }
        if ymax > ymin {
            m = [s - x0, ymin - y0, w_, ymax - ymin + 1];
        }
    }
    // diagnóstico: onde achou o ˅ e onde a busca começou
    let diag = (if s < 0 { 0 } else { (s - x0) & 0xFFF }) | (if w_ > 0 { w_ & 0xFF } else { 0 }) << 12 | ((lead - x0) & 0xFFF) << 20;
    unsafe {
        let _ = SetPropW(i.owner, w!("MacJanelaSeta"), HANDLE(diag as isize as *mut _));
    }
    // aparecer/sumir só vale repetido numa segunda foto (como a recusa, issue #497): o bloco de tinta do ˅ às vezes
    // se funde com a 1ª aba e a medida alterna a cada foto; sem a confirmação a cópia pulava e cada troca refez a
    // linha, o que mudava a medida seguinte (o vai-e-vem do Edge 159, 14/12/2026)
    if (m[2] != 0) == (i.seta_w != 0) {
        i.seta_pend_n = 0;
        [i.seta_x, i.seta_y, i.seta_w, i.seta_h] = m;
    } else {
        let perto = m[2] == 0 || ((m[0] - i.seta_pend[0]).abs() <= 2 && (m[2] - i.seta_pend[2]).abs() <= 2);
        if i.seta_pend_n > 0 && (i.seta_pend[2] != 0) == (m[2] != 0) && perto {
            i.seta_pend_n += 1;
        } else {
            i.seta_pend = m;
            i.seta_pend_n = 1;
        }
        if i.seta_pend_n >= 2 {
            i.seta_pend_n = 0;
            [i.seta_x, i.seta_y, i.seta_w, i.seta_h] = m;
        } else {
            i.remedir = true; // confere na próxima foto
        }
    }
    let (lx0, lp, lr) = lights_layout(i);
    let alvo = lx0 + 2.0 * lp + lr + 16.0; // onde a 1ª aba fica (pt)
    let mut aj = 0.0;
    if i.seta_w != 0 {
        aj = *G_SETA_AJUSTE.get() + ((i.seta_x + i.seta_w) as f32 / sc + 7.0 - alvo);
    }
    let aj = aj.max(0.0f32);
    // o ajuste também só muda com a mesma medida duas vezes seguidas, e 4 trocas em 2 min congelam ele por 30 s
    // (como a recusa, issue #497): uma alternância aceita/recusada não pode refazer a linha sem parar
    let agora = tick();
    if i.seta_trocas > 0 && i.seta_troca_at != 0 && agora.wrapping_sub(i.seta_troca_at) > 120_000 {
        i.seta_trocas = 0; // sem trocar há 2 min: conta de novo
    }
    if i.seta_trocas >= 4 && i.seta_pausa_ate != 0 && (agora.wrapping_sub(i.seta_pausa_ate) as i32) >= 0 {
        i.seta_trocas = 0;
        i.seta_pausa_ate = 0;
    }
    if !parado && (aj - *G_SETA_AJUSTE.get()).abs() > 1.0 {
        if i.seta_trocas >= 4 {
            if i.seta_pausa_ate == 0 {
                i.seta_pausa_ate = agora.wrapping_add(30_000) | 1;
            }
            i.seta_aj_n = 0;
        } else if i.seta_aj_n > 0 && (aj - i.seta_aj_pend).abs() <= 1.0 {
            i.seta_aj_n = 0;
            i.seta_trocas = i.seta_trocas.saturating_add(1);
            i.seta_troca_at = agora | 1;
            *G_SETA_AJUSTE.get() = aj;
            lead_w_set(lead_w(i) - aj);
            i.remedir = true; // mede de novo depois de o Chrome refazer a linha
            refaz_barra(i.owner);
        } else {
            i.seta_aj_pend = aj;
            i.seta_aj_n = 1;
            i.remedir = true; // confere na próxima foto
        }
    } else if (aj - *G_SETA_AJUSTE.get()).abs() <= 1.0 {
        i.seta_aj_n = 0;
    }
}
/// sem o Shell (ShellMensagens) e sem o WacOSTitleBars (WacOSBarrasDeTitulo) há mais de 20 s? Confere no máximo a cada
/// 2 s, para o processo todo
pub fn shell_sumiu() -> bool {
    static VISTO_AT: AtomicU32 = AtomicU32::new(0);
    static SEM_DESDE: AtomicU32 = AtomicU32::new(0);
    let agora = tick() | 1;
    let v = VISTO_AT.load(Ordering::Relaxed);
    if v == 0 || agora.wrapping_sub(v) >= 2000 {
        VISTO_AT.store(agora, Ordering::Relaxed);
        if find_window("ShellMensagens").is_some() || find_window("WacOSBarrasDeTitulo").is_some() {
            SEM_DESDE.store(0, Ordering::Relaxed);
        } else if SEM_DESDE.load(Ordering::Relaxed) == 0 {
            SEM_DESDE.store(agora, Ordering::Relaxed);
        }
    }
    let s = SEM_DESDE.load(Ordering::Relaxed);
    s != 0 && agora.wrapping_sub(s) > 20_000
}

#[cfg(test)]
mod testes_bar_bottom {
    use super::bar_bottom_y;

    #[test]
    fn detecta_separador_1px_em_janela_clara_150() {
        let (h, sc) = (96i32, 1.5f32);
        let (ini, xr, y0) = (20, 65, 7);
        let at = |_x: i32, y: i32| {
            if y == 42 { 0xE5E5E5 } else { 0xFFFFFF }
        };
        assert_eq!(bar_bottom_y(&at, 0xFFFFFF, ini, xr, y0, h, sc), 42);
    }

    #[test]
    fn ignora_ponto_isolado_e_para_em_mudanca_de_regiao() {
        let (h, sc) = (96i32, 1.5f32);
        let (ini, xr, y0) = (20, 65, 7);
        let at = |x: i32, y: i32| {
            if y == 38 && x == xr { 0xC0C0C0 } else if y >= 50 { 0xF0F0F0 } else { 0xFFFFFF }
        };
        assert_eq!(bar_bottom_y(&at, 0xFFFFFF, ini, xr, y0, h, sc), 50);
    }
}
