// macjanela.cpp, parte 4: a foto da faixa de cima do app (barra própria) e a medida dela (botões do app, grupo movido,
// ˅ do Chrome, recusa), e o gancho das abas do Chrome.

/// foto só do que o app desenha (para medir a barra), sem a nossa faixa filha: o Chromium desenha tudo numa filha do
/// processo da GPU ("Intermediate D3D Window"); a foto é dela, posta no lugar dela dentro da janela
pub fn foto_do_app(i: &mut Info, mdc: HDC, wr: &RECT, ww: i32, hh: i32) -> bool {
    let h = i.owner;
    unsafe {
        if i.filho {
            struct B {
                achou: HWND,
                area: i32,
            }
            unsafe extern "system" fn cb(c: HWND, l: LPARAM) -> BOOL {
                // pânico aqui não pode derrubar o programa onde a DLL está (vira o valor neutro)
                crate::guarda(FALSE, || {
                    let b = &mut *(l.0 as *mut B);
                    if !IsWindowVisible(c).as_bool() || class_name(c) != "Intermediate D3D Window" {
                        return TRUE;
                    }
                    let r = win_rect(c);
                    let a = (r.right - r.left) * (r.bottom - r.top);
                    if a > b.area {
                        b.area = a;
                        b.achou = c;
                    }
                    TRUE
                })
            }
            let mut b = B { achou: HWND::default(), area: 0 };
            let _ = EnumChildWindows(h, Some(cb), LPARAM(&mut b as *mut _ as isize));
            // a janela de desenho é de OUTRO processo (o da GPU): o PrintWindow espera por ele. Travado, a foto travaria a
            // janela do app junto; antes, confere se ele responde (100 ms)
            if !b.achou.0.is_null() {
                let mut rr_ = 0usize;
                if IsHungAppWindow(b.achou).as_bool() || SendMessageTimeoutW(b.achou, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG | SMTO_BLOCK, 100, Some(&mut rr_)).0 == 0 {
                    return false;
                }
                let cr = win_rect(b.achou);
                let (cw, ch) = (cr.right - cr.left, (cr.bottom - cr.top).min(hh + 8));
                let d2 = CreateCompatibleDC(mdc);
                let b2 = CreateCompatibleBitmap(mdc, cw.max(1), ch.max(1)); // só a faixa de cima
                let o2 = SelectObject(d2, b2);
                let ok = PrintWindow(b.achou, d2, PRINT_WINDOW_FLAGS(2)).as_bool(); // PW_RENDERFULLCONTENT
                if ok {
                    let all = RECT { left: 0, top: 0, right: ww, bottom: hh };
                    FillRect(mdc, &all, HBRUSH(GetStockObject(BLACK_BRUSH).0));
                    let _ = BitBlt(mdc, cr.left - wr.left, cr.top - wr.top, cw, ch, d2, 0, 0, SRCCOPY);
                }
                SelectObject(d2, o2);
                let _ = DeleteObject(b2);
                let _ = DeleteDC(d2);
                if ok {
                    return true;
                }
            }
        }
        // sem a janela de desenho do Chromium: a foto da janela inteira traria a nossa faixa filha; some durante a foto
        let esconde = i.filho && visible(i.overlay);
        if esconde {
            let _ = SetWindowPos(i.overlay, None, 0, 0, 0, 0, SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW);
        }
        let ok = PrintWindow(h, mdc, PRINT_WINDOW_FLAGS(2)).as_bool();
        if esconde {
            let _ = SetWindowPos(i.overlay, None, 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            if !faixa_no_topo(i) {
                let _ = SetWindowPos(i.overlay, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        ok
    }
}
fn dist3(a: u32, b: u32) -> i32 {
    ((a & 255) as i32 - (b & 255) as i32).abs() + (((a >> 8) & 255) as i32 - ((b >> 8) & 255) as i32).abs() + (((a >> 16) & 255) as i32 - ((b >> 16) & 255) as i32).abs()
}
/// altura da barra do app quando ela acaba entre 20 e 30 pt: a primeira linha em que quase toda a largura muda de cor
/// logo depois de uma linha vazia (a borda do conteúdo). O Discord tem 26 pt, e a medida pela cor da tela não desce de 30:
/// o ícone da lista de servidores entrava na conta e a janela recusava os botões do Mac. O limite de 16 pega a borda
/// também na janela inativa, quando ela quase some
fn pe_da_barra(at: &dyn Fn(i32, i32) -> u32, bg: u32, x0: i32, x1: i32, y0: i32, hh: i32, sc: f32) -> Option<i32> {
    let tinta = |y: i32| (x0..x1).filter(|&x| dist3(at(x, y), bg) > 16).count() as i32;
    let (de, ate) = (y0 + (20.0 * sc) as i32, hh.min(y0 + (30.0 * sc) as i32));
    (de.max(1)..ate).find(|&y| tinta(y) * 10 >= (x1 - x0) * 8 && tinta(y - 1) <= 2).map(|y| y - y0)
}
pub fn medir_barra(i: &mut Info) {
    let h = i.owner;
    if !visible(h) || iconic(h) || fullscreen(h) || i.moving || i.transit {
        return;
    }
    // barra própria toda coberta por outras janelas: o Chromium para de desenhar e a foto viria cinza (medida e cores
    // erradas); mede quando ela aparecer (o relógio tenta de novo)
    if i.custom && pontos_a_mostra(i) == (false, false) {
        return;
    }
    let wr = win_rect(h);
    let f = frame_rect(h);
    let sc = scale(h);
    let bh = if i.bar_h != 0 { i.bar_h } else { (32.0 * sc) as i32 };
    // a foto vai 24 pt abaixo da barra: o pé de um ícone que atravessa a barra
    let ww = wr.right - wr.left;
    let hb = (f.top - wr.top) + bh;
    let hh = (hb + (24.0 * sc) as i32).min(wr.bottom - wr.top);
    if !(200..=16384).contains(&ww) || hb < 16 || hh > 1024 {
        return;
    }
    let mut done = false;
    unsafe {
        let mdc = CreateCompatibleDC(None);
        let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: ww, biHeight: -hh, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let Ok(bmp) = CreateDIBSection(mdc, &bi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mdc);
            return;
        };
        let old = SelectObject(mdc, bmp);
        let ok = foto_do_app(i, mdc, &wr, ww, hh);
        i.n_foto += 1;
        let _ = GdiFlush();
        let px: Vec<u32> = std::slice::from_raw_parts(bits as *const u32, (ww * hh) as usize).to_vec();
        SelectObject(mdc, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mdc);
        let at = |x: i32, y: i32| px[(y * ww + x) as usize] & 0xFFFFFF;
        let (x0, x1, y0) = ((f.left - wr.left).max(0), ww.min(f.right - wr.left), f.top - wr.top);
        let ya = y0 + (3.0 * sc) as i32;
        let yb = hb.min(y0 + bh - (3.0 * sc) as i32);
        if ok && yb > ya && x1 - x0 > 200 {
            // fundo da barra: a cor mais comum
            let mut cnt: Vec<(u32, i32)> = Vec::new();
            let mut y = ya;
            while y < yb {
                let mut x = x0;
                while x < x1 {
                    let v = at(x, y);
                    match cnt.iter_mut().find(|p| p.0 == v) {
                        Some(p) => p.1 += 1,
                        None => {
                            if cnt.len() < 256 {
                                cnt.push((v, 1));
                            }
                        }
                    }
                    x += 4;
                }
                y += 3;
            }
            let mut bg = 0u32;
            let mut best = 0;
            for c in &cnt {
                if c.1 > best {
                    best = c.1;
                    bg = c.0;
                }
            }
            // tudo preto: o app ainda não desenhou (o Discord escuro tem a barra preto puro: só o fundo não basta)
            let mut drawn = bg != 0;
            let mut y = ya;
            while y < yb && !drawn {
                let mut x = x0;
                while x < x1 && !drawn {
                    drawn = at(x, y) != 0;
                    x += 3;
                }
                y += 2;
            }
            if drawn {
                done = true;
                let pe = if G_LP_SLOT.load(Ordering::SeqCst) == 0 { pe_da_barra(&at, bg, x0, x1, y0, hh, sc) } else { None };
                let (bh, yb) = pe.map_or((bh, yb), |p| (p, y0 + p - (3.0 * sc) as i32));
                medir_desenho(i, &px, ww, hh, &at, bg, x0, x1, y0, ya, yb, pe, bh, sc);
            }
        }
    }
    if done {
        i.layout_at = if i.remedir { 0 } else { tick() | 1 };
    } else if i.layout_at != 0 && !i.remedir {
        // a foto periódica não serviu (o app no meio do desenho): espera a próxima volta em vez de tentar a cada 33 ms
        // logo depois de ativar (5 fotos em 5 s no Claude, cada uma podendo mudar a medida)
        i.layout_at = tick() | 1;
    }
    i.remedir = false;
}
// Com uma só linha de ferramentas, o renderizador começa ao lado da coluna de abas.
// A moldura invisível de uma janela maximizada não entra nas distâncias.
fn largura_coluna(f: RECT, r: RECT, sc: f32) -> Option<u8> {
    if r.right <= r.left || r.bottom <= r.top || f.right <= f.left || f.bottom <= f.top || sc <= 0.0 {
        return None;
    }
    let dx = (r.left - f.left) as f32 / sc;
    let dy = (r.top - f.top) as f32 / sc;
    // 78 pt é o espaço normal do Chrome. Arredondar para baixo mantém o clique dentro da coluna.
    Some(if (36.0..78.0).contains(&dx) && (30.0..=62.0).contains(&dy) { dx.floor() as u8 } else { 0 })
}

// Reduz de imediato. Uma foto vazia durante a troca de aba não alarga a faixa.
fn atualizar_coluna(atual: u8, saindo: bool, medida: Option<u8>) -> (u8, bool) {
    match medida {
        Some(0) if atual != 0 && !saindo => (atual, true),
        Some(w) => (w, false),
        None => (atual, false),
    }
}

#[allow(clippy::too_many_arguments)]
fn medir_desenho(i: &mut Info, px: &[u32], ww: i32, hh: i32, at: &dyn Fn(i32, i32) -> u32, bg: u32, x0: i32, x1: i32, y0: i32, ya: i32, yb: i32, pe: Option<i32>, bh: i32, sc: f32) {
    let h = i.owner;
    let coluna_antes = i.coluna_pt;
    let chrome = i.filho && i.cromo && !lights_right(i) && exe_name() == "chrome.exe" && chrome_da_google();
    let render = if chrome || (gancho_vivo() && i.filho) {
        filha_classe(h, "Chrome_RenderWidgetHostHWND").map(|c| win_rect(c))
    } else {
        None
    };
    if chrome {
        let medida = render.and_then(|r| largura_coluna(frame_rect(h), r, sc));
        (i.coluna_pt, i.coluna_saindo) = atualizar_coluna(i.coluna_pt, i.coluna_saindo, medida);
        i.remedir |= i.coluna_saindo;
    } else {
        i.coluna_pt = 0;
        i.coluna_saindo = false;
    }
    let mudou_coluna = coluna_antes != i.coluna_pt;
    if mudou_coluna {
        i.cores_ok = [false; 4];
        i.cores_titulo.clear();
    }
    // abas verticais (Chrome/Edge com o gancho): o conteúdo (Chrome_RenderWidgetHostHWND) começa depois da barra
    // lateral e logo abaixo da linha das ferramentas; nas abas horizontais ele começa na borda esquerda do quadro.
    // É a geometria da filha, sem depender de cor nenhuma (a aba ativa horizontal tem a cor das ferramentas e uma
    // medida só pela foto confundia as duas). Só vale repetido numa segunda foto, como a recusa (issue #497): a
    // filha no meio de um redimensionamento não vira o modo. Barra lateral recolhida (estreita demais) não entra:
    // a faixa dos botões passaria dela e a cor única não serviria dos dois lados.
    if gancho_vivo() && i.filho {
        let f = frame_rect(h);
        let (mut cand, mut vx) = (false, 0);
        if let Some(r) = render.filter(|r| r.right > r.left && r.bottom > r.top) {
            let (dx, dy) = (r.left - f.left, r.top - f.top);
            if dx >= (100.0 * sc) as i32 && dx <= (640.0 * sc) as i32 && dy >= bh - (10.0 * sc) as i32 && dy <= bh + (20.0 * sc) as i32 {
                cand = true;
                vx = dx;
            }
        }
        if cand == i.vert {
            i.vert_pend_n = 0;
            if cand {
                i.vert_x = vx;
            }
        } else {
            i.vert_pend_n = i.vert_pend_n.saturating_add(1);
            i.remedir = true; // confere na próxima foto
            if i.vert_pend_n >= 2 {
                i.vert_pend_n = 0;
                i.vert = cand;
                i.vert_x = if cand { vx } else { 0 };
                conta(h, if cand { "abas verticais: faixa da esquerda na cor da barra lateral" } else { "abas horizontais de novo" });
            }
        }
    }
    let mut pr = 0.0f32;
    if i.sem_botoes_dir {
        i.patch_r = 0.0;
        i.bar_glyph = 0;
    } else {
        // os três botões do app: os três grupos de colunas com desenho mais à direita (×, □ e —), com o mesmo passo; a
        // faixa vai até meio passo antes do centro do "—"
        let mut gr: Vec<(i32, i32)> = Vec::new(); // [começo, fim] de cada grupo, da direita para a esquerda
        let (mut ink, mut end) = (false, 0);
        let lim = x0.max(x1 - (240.0 * sc) as i32);
        // só nos 30 pt de cima: com a barra medida alta demais entrava o traço que separa a barra do conteúdo
        let yg = yb.min(y0 + (30.0 * sc) as i32);
        let mut x = x1 - 2;
        while x >= lim {
            let any = (ya..yg).any(|y| dist3(at(x, y), bg) > 40);
            if any && !ink {
                ink = true;
                end = x;
            } else if !any && ink {
                ink = false;
                gr.push((x + 1, end));
                if gr.len() == 4 {
                    break;
                }
            }
            x -= 1;
        }
        if gr.len() >= 3 {
            let c = |k: usize| (gr[k].0 + gr[k].1) as f32 / 2.0;
            let (c0, c1, c2) = (c(0), c(1), c(2));
            let (p1, p2) = (c0 - c1, c1 - c2);
            if (p1 - p2).abs() <= 4.0 * sc && p1 >= 24.0 * sc && p1 <= 64.0 * sc {
                pr = ((x1 as f32 - c2) + p1 / 2.0) / sc + 2.0;
                // um traço fino logo antes dos botões (o separador do Discord antes do —): a faixa cobre ele também
                if gr.len() == 4 && gr[3].1 - gr[3].0 <= (2.0 * sc) as i32 && gr[2].0 - gr[3].1 <= (24.0 * sc) as i32 {
                    pr = pr.max((x1 - gr[3].0) as f32 / sc + 4.0);
                }
                // a altura pelos botões do app (o centro do desenho deles), quando a medida pela cor não acertou
                let (mut ymin, mut ymax) = (i32::MAX, -1);
                for xx in gr[2].0..=gr[0].1 {
                    for y in ya..yg {
                        if dist3(at(xx, y), bg) > 40 {
                            ymin = ymin.min(y);
                            ymax = ymax.max(y);
                        }
                    }
                }
                if ymax >= 0 {
                    let cc = (ymin + ymax) / 2 - y0;
                    let mut want = ((20.0 * sc) as i32).max(2 * cc + 1);
                    // até o pé da barra: pelo centro do desenho a conta dá um a menos quando a barra tem altura par (o Discord,
                    // 32 px, media 31) e a linha de baixo do Fechar aceso, desenhado pelo app (HTML no Electron), ficava
                    // vermelha embaixo da faixa (07/12/2026). Desce na coluna do × enquanto é a cor da barra, até 3 pt
                    let xc = c0.round() as i32;
                    let ate = want + (3.0 * sc).round() as i32;
                    while want < ate && y0 + want < hh && at(xc, y0 + want) == bg {
                        want += 1;
                    }
                    let rf_ = if i.bar_cor != 0 { i.bar_cor } else { i.bar_h };
                    // o pé da barra medido pela borda do conteúdo (Discord de 26 pt, VS Code novo; PR #20) vale mais que o centro dos botões
                    let nb = if let Some(p) = pe {
                        p
                    } else if rf_ >= (48.0 * sc) as i32 || (rf_ / 2 - cc).abs() > (4.0 * sc) as i32 {
                        want
                    } else {
                        0
                    };
                    if nb != i.bar_glyph {
                        i.bar_glyph = nb;
                        if nb != 0 {
                            i.bar_h = nb;
                            // esta medida usou outra altura: repete já com a certa. O Spotify parado no outro monitor ficava
                            // recusado até ser ativado (PR #20)
                            i.remedir |= nb != bh;
                        }
                        place_overlay(i);
                    }
                }
            }
        }
        // WinUI 3: os três botões do Windows são uma filha (ReunionWindowingCaptionControls); a faixa vai até a borda
        // esquerda dela, sem depender do desenho
        if let Some(c) = filha_classe(h, "ReunionWindowingCaptionControls") {
            let cr = win_rect(c);
            let f = frame_rect(h);
            if cr.right > cr.left && cr.left > f.left {
                pr = (f.right - cr.left) as f32 / sc + 2.0;
            }
        }
        if pr > 0.0 && (pr - i.patch_r).abs() >= 1.0 {
            i.patch_r = pr;
            *G_ULTIMO_PATCH.get() = pr;
            place_overlay(i);
        }
    }
    // as cores das duas faixas pela foto do próprio app (vale mesmo com outra janela por cima, ver sample_bar): os mesmos
    // pontos que a leitura da tela usa, 5 pt abaixo do topo
    {
        let yy = (y0 + (5.0 * sc) as i32).clamp(0, hh - 1);
        let comum_em = |a: i32, b: i32| -> Option<u32> {
            let (a, b) = (a.clamp(0, ww - 1), b.clamp(0, ww - 1));
            if b <= a {
                return None;
            }
            let v: Vec<u32> = (a..b).map(|x| px[(yy * ww + x) as usize] & 0xFFFFFF).collect();
            mais_comum(&v)
        };
        let lx = x0 + (patch_left(i) * sc) as i32 + 4;
        let xr = x1 - ((patch_r(i) + 4.0) * sc) as i32;
        // com o gancho, logo depois da faixa fica o ˅ (Edge: fundo próprio 282828) ou a 1ª aba (333333): a cor da
        // faixa é o fundo da linha das abas (bg, a cor mais comum da foto), não a do botão nem a da aba. À direita o
        // Edge nem desenha o vazio (preto puro): idem
        // abas verticais: a faixa da esquerda fica sobre o cabeçalho da barra lateral; a cor dela é a mais comum da
        // linha do topo dentro da barra lateral, depois da faixa (o bg da foto é o fundo das ferramentas, mais
        // largo, e a faixa saía um retângulo dessa cor em volta dos botões)
        // fundo da linha das abas: a linha do topo (2 pt), logo depois da faixa da esquerda, acima dos cartões das
        // abas e do ˅. A cor mais comum da foto / o fundo da linha a 5 pt pegava a aba ativa (333333 no Edge, a cor
        // das ferramentas) porque o vazio preto ficava fora da conta e a aba dominava o trecho; o fundo de verdade
        // é o escuro em volta do ˅ e da aba (161616 na janela real do Edge, 14/12/2026). As duas faixas e o vazio
        // pintado levam essa cor
        let faixa = if gancho_vivo() && !i.vert && i.coluna_pt == 0 {
            let yy2 = (y0 + (2.0 * sc) as i32).clamp(0, hh - 1);
            let a = (x0 + (patch_left(i) * sc) as i32 + 1).clamp(0, ww - 1);
            let b = (a + (40.0 * sc) as i32).clamp(0, ww - 1);
            let v: Vec<u32> = (a..b)
                .map(|x| px[(yy2 * ww + x) as usize] & 0xFFFFFF)
                .filter(|&c| c != 0)
                .collect();
            mais_comum(&v)
        } else {
            None
        };
        let esq = if i.coluna_pt != 0 {
            cor_coluna(at, x0, y0, ww, hh, sc)
        } else if i.vert && i.vert_x > (patch_left(i) * sc) as i32 + (28.0 * sc) as i32 {
            comum_em(lx, x0 + i.vert_x - 4).or(if bg != 0 { Some(bg) } else { None })
        } else if faixa.is_some() {
            faixa
        } else if gancho_vivo() && bg != 0 {
            Some(bg)
        } else {
            comum_em(lx, lx + (24.0 * sc) as i32)
        };
        let dir = if faixa.is_some() {
            faixa
        } else {
            match comum_em(xr - (30.0 * sc) as i32, xr) {
                Some(0) if bg != 0 => Some(bg),
                d => d,
            }
        };
        // o lado à mostra fica com a leitura da tela (sample_bar), que é a cor de agora
        let (ve, vd) = if i.phoenix { (false, false) } else { pontos_a_mostra(i) };
        let lc = if ve && !mudou_coluna { i.left_color } else { esq.map(bgr_to_cor).unwrap_or(i.left_color) };
        let rc = if vd { i.right_color } else { dir.map(bgr_to_cor).unwrap_or(i.right_color) };
        if lc != i.left_color || rc != i.right_color {
            i.left_color = lc;
            i.right_color = rc;
            i.dark = luma_escura(lc);
            place_overlay(i);
        }
    }
    // (3) sem o gancho (a barra é a página do app): o grupo de ícones que começa debaixo dos botões do Mac e termina num
    // vão de 24 pt anda para depois deles, se lá estiver vazio
    let (old_w, old_dst, old_src) = (i.chunk_w, i.chunk_dst, i.chunk_src);
    let old_vazio = [i.vazio_x0, i.vazio_x1];
    let old_seta = [i.seta_x, i.seta_y, i.seta_w, i.seta_h];
    let old_gr = [i.gr_w, i.gr_src];
    // com o mouse num grupo copiado (o ⤢ e o ▭ do Claude na borda direita, as setas do Discord) a foto é refeita só
    // para o realce do app aparecer na cópia: o lugar e o tamanho das cópias ficam como estão. O realce alargava o
    // desenho medido, a cópia andava, o mouse saía do botão e ela voltava: indo de um lado para o outro (05/12)
    // (vale com o ponteiro em qualquer ponto da barra, e logo depois de sair dela: o app ainda mostra o realce na foto
    // seguinte e a medida mudava do mesmo jeito; mede de novo quando o ponteiro estiver fora)
    let congelado = !mudou_coluna && (i.sobre != 0 || i.recap_on || ponteiro_na_barra(i));
    if mudou_coluna {
        i.sobre = 0;
        i.seta_w = 0;
        i.seta_h = 0;
        i.recusa_n = 0;
        i.recusa_trocas = 0;
        i.recusa_pausa_ate = 0;
    }
    let geo_antes = (i.chunk_w, i.chunk_dst, i.chunk_src, i.chunk_top, i.chunk_h, i.seta_x, i.seta_y, i.seta_w, i.seta_h, i.gr_w, i.gr_src, i.gr_top, i.gr_h);
    i.gr_w = 0;
    i.chunk_w = 0;
    // sem os três botões do app medidos, a faixa da direita cobriria uma largura chutada: também recusa
    let mut recusa = !i.sem_botoes_dir && pr <= 0.0;
    let mut porque: i32 = if recusa { 1 } else { 0 }; // 1 botões do app não medidos, 2 desenho do app debaixo dos botões do Mac
    let abas_reservadas = gancho_vivo() && !unsafe { GetPropW(h, w!("MacJanelaAbas")) }.is_invalid();
    if abas_reservadas || i.coluna_pt != 0 {
        if i.coluna_pt == 0 && !semaforos_direita() {
            medir_seta(i, at, &dist3, bg, x0, x1, y0, ya, yb, sc);
        }
    } else if !i.sem_botoes_dir && !semaforos_direita() {
        // só numa faixa de ±10 pt em volta do centro dos botões
        let cy = y0 + (lights_y(i, bh as f32 / sc) * sc) as i32;
        let (ba, bb) = (ya.max(cy - (10.0 * sc) as i32), yb.min(cy + (10.0 * sc) as i32));
        let ink = |x: i32| (ba..bb).any(|y| dist3(at(x, y), bg) > 40);
        let lights = (patch_l(i) * sc) as i32;
        let s0 = (x0 + 1..x1.min(x0 + lights)).find(|&x| ink(x)).unwrap_or(-1);
        // WinUI 3/UWP: a altura da barra às vezes é medida com 30 px em vez dos 48 dos botões do WinUI; o ícone e o título
        // do app (até ~30 px) passavam do pé e ficavam parados debaixo dos botões do Mac ("App" no WhatsApp, 09/12/2026)
        let yb = if !i.cromo && matches!(class_name(i.owner).as_str(), "WinUIDesktopWin32WindowClass" | "ApplicationFrameWindow") { yb.max((y0 + (40.0 * sc) as i32).min(hh - 1)) } else { yb };
        if s0 >= 0 {
            let need = (24.0 * sc) as i32;
            // o fim de um grupo que começa em `de`: o último ponto com desenho antes de um vão de 24 pt (e o vão achado)
            let fim_n = |de: i32, ate: i32, need: i32| -> (i32, i32) {
                let (mut e, mut gap) = (de, 0);
                let mut x = de;
                while x < x1.min(ate) {
                    if ink(x) {
                        e = x;
                        gap = 0;
                    } else {
                        gap += 1;
                        if gap >= need {
                            break;
                        }
                    }
                    x += 1;
                }
                (e, gap)
            };
            let fim = |de: i32, ate: i32| fim_n(de, ate, need);
            let (lx0, lp, lr) = lights_layout(i);
            let src = x0.max(s0 - (2.0 * sc) as i32);
            // como no Mac (medido no Chrome do Mac): o 1º item da barra ~16 pt depois do verde
            let mut dst = x0 + ((lx0 + 2.0 * lp + lr + 16.0) * sc) as i32 - (s0 - src);
            // (fora do Chromium até 420 pt: a aba do Windows Terminal tem ~240 px e não cabia nos 220)
            let (mut e0, mut gap) = fim(s0, x0 + ((if i.cromo { 220.0 } else { 420.0 }) * sc) as i32);
            let mut livre;
            let mut cw;
            loop {
                cw = e0 - s0 + 1 + (4.0 * sc) as i32; // com uma folga em volta
                // vazio só precisa estar o que fica além do fim do grupo
                livre = gap >= need && dst + cw + need / 2 < x1;
                let mut xx = dst.max(e0 + 1);
                while livre && xx < dst + cw + need / 2 {
                    if ink(xx) {
                        livre = false;
                    }
                    xx += 1;
                }
                // sem espaço logo depois: o grupo leva junto o grupo seguinte (ChatGPT: barra lateral e setas, e logo
                // depois os menus File/Edit/View/Help), até 420 pt; o conjunto anda inteiro se depois dele há vão
                if livre || gap < need {
                    break;
                }
                let prox = (e0 + 1..x1.min(x0 + (420.0 * sc) as i32)).find(|&x| ink(x));
                let Some(p) = prox else { break };
                let (e, g) = fim(p, x0 + (420.0 * sc) as i32);
                if g < need {
                    break; // o conjunto não acaba antes dos 420 pt
                }
                e0 = e;
                gap = g;
            }
            // Chromium estreito (Claude com ~600 px): o título encosta nas setas e não há vão de 24 pt. Em vez de recusar
            // (os botões do Mac sumiam), o grupo acaba no primeiro vão de 8 pt e anda assim mesmo: a cópia do DWM é
            // opaca e cobre o começo do título
            if !livre && gap < need && i.cromo {
                let (e2, g2) = fim_n(s0, x0 + (220.0 * sc) as i32, (8.0 * sc) as i32);
                let cw2 = e2 - s0 + 1 + (4.0 * sc) as i32;
                if g2 >= (8.0 * sc) as i32 && dst + cw2 + ((8.0 * sc) as i32) < x1 - (i.patch_r * sc) as i32 {
                    e0 = e2;
                    cw = cw2;
                    livre = true;
                }
            }
            // WinUI 3 e UWP (WhatsApp, Fotos, Paint): o que anda é o ícone e o título do app; como o título no Mac, vai para
            // o meio da barra (pedido do usuário, 09/12/2026) se ali está vazio e não encosta na faixa da direita
            if livre && !i.cromo && matches!(class_name(i.owner).as_str(), "WinUIDesktopWin32WindowClass" | "ApplicationFrameWindow") {
                let meio = (x0 + x1) / 2 - (cw + (s0 - src)) / 2;
                let limite = x1 - ((i.patch_r + 12.0) * sc) as i32;
                if meio > dst && meio + cw < limite && (meio..meio + cw + need / 2).all(|x| x <= e0 + 1 || !ink(x)) {
                    dst = meio;
                }
            }
            // a altura de verdade do grupo dentro da barra; e ele tem de acabar dentro da barra (o sino do TeamSpeak)
            let (gt, gb) = altura_do_grupo(&|xx: i32, yy: i32| dist3(at(xx, yy), bg) > 40, s0, e0, ya, yb.min(hh - 1), sc);
            // fora do Chromium, uma aba ligada ao conteúdo (Windows Terminal: a aba ativa tem a cor do terminal e desce
            // até ele) atravessa a barra e também anda: a cópia vai até o pé da barra, onde encosta no conteúdo da mesma
            // cor. Antes ela ficava parada e os botões do Mac cobriam o começo do título ("NDOWS\system32\cmd.", 07/12)
            let mut aba = false;
            if livre && !i.cromo && gb >= yb && e0 > s0 {
                // (o pé da barra pela cor: no Terminal os botões do app têm 32 px e a barra 40; pela altura dos botões a
                // cópia parava 8 px antes do terminal e a aba ficava solta, "comendo uma partezinha")
                let baixo = y0 + bh.max(i.bar_cor) + (4.0 * sc) as i32;
                if baixo < hh {
                    let linha = |yy: i32| -> Vec<u32> { (s0..=e0).map(|x| at(x, yy)).collect() };
                    if let (Some(tc), Some(cc)) = (mais_comum(&linha(yb - 1)), mais_comum(&linha(baixo))) {
                        aba = perto(tc, cc) && dist3(tc, bg) > 40;
                    }
                }
            }
            if gb < 0 || gb >= yb && !aba {
                livre = false;
            }
            let (ta, mut tb) = ((y0 + 1).max(gt - (2.0 * sc) as i32), (y0 + bh).min(gb + 1 + (2.0 * sc) as i32));
            if aba {
                tb = (y0 + bh.max(i.bar_cor)).min(hh);
            }
            if livre && tb - ta > 0 {
                i.chunk_w = cw;
                i.chunk_h = tb - ta;
                i.chunk_src = src - x0;
                i.chunk_dst = dst - x0;
                i.chunk_top = ta - y0;
            }
        }
        // (4) a faixa NUNCA come o app: se embaixo dos botões do Mac sobra desenho do app que não andou, a janela fica com
        // a barra do próprio app (recusa). Linhas quase inteiras de desenho são traços e não contam.
        let pl = x1.min(x0 + lights);
        let sw = pl - (x0 + 2);
        let (mut px1, mut py1, mut sobra, mut cobre) = (0, 0, false, false);
        // várias linhas cheias seguidas não são traço: é um bloco do app (a 1ª aba do Brave maximizado, Mahdi: os botões
        // do Mac ficavam em cima dela, e só restaurada a janela recusava). Uma faixa que atravessa a barra inteira
        // (degradê, fundo de outra cor) continua não contando
        let (mut cheias, bloco) = (0, ((4.0 * sc) as i32).max(3));
        // só até o fim do desenho da barra (o primeiro vão de linhas vazias): o que começa depois, embaixo, já é o
        // conteúdo do app (o ícone da página inicial do Discord)
        let (_, fim_l) = altura_do_grupo(&|xx: i32, yy: i32| dist3(at(xx, yy), bg) > 40, x0 + 2, (pl - 1).max(x0 + 2), ya, yb.min(hh - 1), sc);
        let yb_s = if fim_l >= 0 { yb.min(fim_l + 1) } else { yb };
        let mut y = ya;
        while y < yb_s && !sobra && sw > 0 {
            let (mut n, mut fora) = (0, 0);
            for x in x0 + 2..pl {
                if dist3(at(x, y), bg) > 40 {
                    n += 1;
                    let fora_do_grupo = i.chunk_w == 0 || x < x0 + i.chunk_src || x >= x0 + i.chunk_src + i.chunk_w || y < y0 + i.chunk_top || y >= y0 + i.chunk_top + i.chunk_h;
                    if fora_do_grupo {
                        if fora == 0 {
                            px1 = x - x0;
                            py1 = y - y0;
                        }
                        fora += 1;
                    }
                }
            }
            if fora > 0 && n * 10 < sw * 8 {
                // resto pequeno no canto (o alto da lista de servidores do Discord com a barra mais alta, SirGG 10/12:
                // a recusa deixava a janela sem os botões do Mac até redimensionar): coberto pela faixa da esquerda
                cobre = true;
            } else if fora > 0 && i.chunk_w == 0 {
                // linha cheia debaixo dos botões: atravessa a barra toda (faixa de fundo) ou só este pedaço (bloco)?
                let (mut tot, mut tinta) = (0, 0);
                let mut x = x0;
                while x < x1 {
                    tot += 1;
                    if dist3(at(x, y), bg) > 40 {
                        tinta += 1;
                    }
                    x += 4;
                }
                cheias = if tinta * 10 < tot * 8 { cheias + 1 } else { 0 };
                if cheias >= bloco {
                    sobra = true;
                }
            } else {
                cheias = 0;
            }
            y += 1;
        }
        // (5) o grupo do app logo antes dos botões do Windows vai para a borda direita (só com a faixa filha)
        // (com semaforos_direita os botões do Mac ocupam essa borda: o grupo fica onde está, coberto)
        if i.filho && i.cromo && i.patch_r > 0.0 && !semaforos_direita() {
            let pr0 = x1 - (i.patch_r * sc) as i32;
            let need = (24.0 * sc) as i32;
            let mut e1 = -1;
            let mut x = pr0 - 1;
            while x > (x0 + lights).max(pr0 - (80.0 * sc) as i32) {
                if ink(x) {
                    e1 = x;
                    break;
                }
                x -= 1;
            }
            if e1 >= 0 {
                let (mut s1, mut gap) = (e1, 0);
                let mut x = e1;
                while x > x0 + lights + (40.0 * sc) as i32 {
                    if ink(x) {
                        s1 = x;
                        gap = 0;
                    } else {
                        gap += 1;
                        if gap >= need {
                            break;
                        }
                    }
                    x -= 1;
                }
                // (e sem pegar o grupo da esquerda, numa janela estreita: sairia desenhado duas vezes)
                let mut ok = gap >= need && e1 - s1 < (200.0 * sc) as i32 && (i.chunk_w == 0 || s1 > x0 + i.chunk_src + i.chunk_w + need);
                let (mut gt, mut gb) = (i32::MAX, -1);
                if ok {
                    (gt, gb) = altura_do_grupo(&|xx: i32, yy: i32| dist3(at(xx, yy), bg) > 40, s1, e1, ya, yb.min(hh - 1), sc);
                }
                if gb < 0 || gb >= yb {
                    ok = false;
                }
                if ok {
                    let (ta, tb) = ((y0 + 1).max(gt - (2.0 * sc) as i32), (y0 + bh).min(gb + 1 + (2.0 * sc) as i32));
                    let src = s1 - (2.0 * sc) as i32;
                    i.gr_src = src - x0;
                    i.gr_w = e1 + (2.0 * sc) as i32 + 1 - src;
                    i.gr_top = ta - y0;
                    i.gr_h = tb - ta;
                }
            }
        }
        if sobra && !recusa {
            recusa = true;
            porque = 2 | px1.min(4095) << 4 | py1.min(4095) << 16 | if i.chunk_w != 0 { 1 << 30 } else { 0 }; // e onde
        }
        if cobre && !recusa {
            // No Word, o resto pode ser um comando do Acesso Rápido (como Salvar Automaticamente).
            if class_name(h) == "OpusApp" && exe_name() == "winword.exe" {
                recusa = true;
                porque = 2 | px1.min(4095) << 4 | py1.min(4095) << 16;
            } else if !i.sobra_avisada {
                conta(h, "o que está à esquerda não anda: coberto pelos botões");
                i.sobra_avisada = true;
            }
        }
    }
    // Edge: o vazio da linha das abas (entre o "+" e a faixa da direita) ele não desenha: na foto é preto puro de
    // ponta a ponta da linha, e na tela fica um retângulo preto no meio da barra (medido na janela real,
    // 14/12/2026: vazio de 384 a 705 numa janela de 866, fundo 333333). A faixa pinta o fundo da linha por cima
    // (paint_conteudo + região). Só colunas pretas em toda a altura da linha, e só com o fundo conhecido: um tema
    // de fundo preto puro não tem vazio para pintar. O fundo aqui é a cor da faixa (left_color), não o bg da foto:
    // numa janela larga o vazio preto é a cor mais comum da foto e o bg sai 0. No Chrome ele desenha o fundo e
    // não há vazio nenhum.
    if i.filho && eh_edge() && gancho_vivo() && i.left_color != 0 && !i.vert {
        let za = x0 + (patch_left(i) * sc) as i32;
        let zb = x1 - (patch_r(i) * sc) as i32;
        let (mut bx0, mut bx1, mut run) = (0, 0, za);
        let mut x = za;
        while x <= zb {
            let vazio = x < zb && (ya..yb).all(|y| at(x, y) == 0);
            if !vazio {
                if x - run > bx1 - bx0 {
                    bx0 = run;
                    bx1 = x;
                }
                run = x + 1;
            }
            x += 1;
        }
        if bx1 - bx0 >= (24.0 * sc) as i32 {
            i.vazio_x0 = bx0 - x0 + 1;
            i.vazio_x1 = bx1 - x0;
        } else {
            i.vazio_x0 = 0;
            i.vazio_x1 = 0;
        }
    } else {
        i.vazio_x0 = 0;
        i.vazio_x1 = 0;
    }
    if congelado {
        (i.vazio_x0, i.vazio_x1) = (old_vazio[0], old_vazio[1]);
        (i.chunk_w, i.chunk_dst, i.chunk_src, i.chunk_top, i.chunk_h, i.seta_x, i.seta_y, i.seta_w, i.seta_h, i.gr_w, i.gr_src, i.gr_top, i.gr_h) = geo_antes;
        if i.recusa {
            recusa = true;
            porque = unsafe { GetPropW(h, w!("MacJanelaRecusa")).0 as i32 };
        }
    }
    let mut img_mudou = false;
    if i.filho {
        // as cópias do grupo e do ˅ para a faixa filha desenhar, sem o fundo: a cor da barra vira transparente e a borda
        // suave do ícone é separada dela (alfa pela distância até o fundo)
        let copia = |v: &mut Vec<u32>, sx: i32, sy: i32, cw: i32, chh: i32| -> bool {
            let mut n: Vec<u32> = Vec::new();
            if cw > 0 && chh > 0 {
                n = vec![0u32; (cw * chh) as usize];
                let pxa = |x: i32, y: i32| px[(y.clamp(0, hh - 1) * ww + x.clamp(0, ww - 1)) as usize] & 0xFFFFFF;
                // o fundo daqui: a cor mais comum na borda do recorte
                let mut bc: Vec<u32> = Vec::new();
                for y in 0..chh {
                    let passo = if y == 0 || y == chh - 1 { 1 } else { (cw - 1).max(1) };
                    let mut x = 0;
                    while x < cw {
                        bc.push(pxa(sx + x, sy + y));
                        x += passo;
                    }
                }
                let bgc = mais_comum(&bc).unwrap_or(bg);
                let (b_r, b_g, b_b) = (((bgc >> 16) & 255) as i32, ((bgc >> 8) & 255) as i32, (bgc & 255) as i32);
                for y in 0..chh {
                    for x in 0..cw {
                        let v = pxa(sx + x, sy + y);
                        let (r, g, b) = (((v >> 16) & 255) as i32, ((v >> 8) & 255) as i32, (v & 255) as i32);
                        let d = (r - b_r).abs().max((g - b_g).abs()).max((b - b_b).abs());
                        let a = (d * 255 / 48).clamp(0, 255); // 48 de diferença no canal mais distante: opaco
                        let un = |c: i32, f: i32| (c - (255 - a) * f / 255).clamp(0, a); // pré-multiplicado
                        n[(y * cw + x) as usize] = if a != 0 { (a as u32) << 24 | (un(r, b_r) as u32) << 16 | (un(g, b_g) as u32) << 8 | un(b, b_b) as u32 } else { 0 };
                    }
                }
            }
            if n != *v {
                *v = n;
                return true;
            }
            false
        };
        img_mudou |= copia(&mut i.img_grupo, x0 + i.chunk_src, y0 + i.chunk_top, i.chunk_w, i.chunk_h);
        img_mudou |= copia(&mut i.img_seta, x0 + i.seta_x, y0 + i.seta_y, i.seta_w, i.seta_h);
        img_mudou |= copia(&mut i.img_grupo_r, x0 + i.gr_src, y0 + i.gr_top, i.gr_w, i.gr_h);
    }
    if abas_reservadas {
        recusa = false; // Chrome com o gancho: o espaço é aberto pelo próprio Chrome
        porque = 0;
    }
    // (issue #497) trocar de aba, passar o mouse num ícone ou um quadro do app no meio do desenho mudava a medida por um
    // instante e a faixa sumia e voltava (os botões do Windows piscando no Discord e no Spotify). A mudança só vale
    // repetida numa segunda medida ~1,5 s depois; e uma janela que já trocou 4 vezes fica 30 s com a barra do app.
    // (Antes ficava para sempre: abrir e fechar uns painéis no Discord e os botões do Mac sumiam até fechar a janela.)
    let agora = tick();
    if i.recusa_trocas > 0 && i.recusa_troca_at != 0 && agora.wrapping_sub(i.recusa_troca_at) > 120_000 {
        i.recusa_trocas = 0; // sem trocar há 2 min: conta de novo
    }
    if i.recusa_trocas >= 4 && i.recusa_pausa_ate != 0 && (agora.wrapping_sub(i.recusa_pausa_ate) as i32) >= 0 {
        i.recusa_trocas = 0;
        i.recusa_pausa_ate = 0;
    }
    // (a 1ª medida depois de mudar de tamanho também confere: o Claude no meio da troca de layout recusava por 6 s; só a
    // 1ª medida de uma janela recém-pega vale direto)
    if !mudou_coluna && (i.layout_at != 0 || i.medida_feita) && recusa != i.recusa {
        if i.recusa_trocas >= 4 {
            recusa = true;
            if i.recusa_pausa_ate == 0 {
                i.recusa_pausa_ate = agora.wrapping_add(30_000) | 1;
            }
        } else if i.recusa_n == 0 {
            i.recusa_n = 1;
            recusa = i.recusa;
            i.remedir = true; // confere na próxima volta do timer
        } else {
            i.recusa_n = 0;
            i.recusa_trocas = i.recusa_trocas.saturating_add(1);
            i.recusa_troca_at = agora | 1;
        }
    } else {
        i.recusa_n = 0;
    }
    if !recusa {
        porque = 0;
    } else if porque == 0 {
        porque = 1;
    }
    unsafe {
        let _ = SetPropW(h, w!("MacJanelaRecusa"), HANDLE(if recusa { porque as isize } else { 0 } as *mut _));
    }
    let mudou_recusa = recusa != i.recusa;
    if mudou_recusa {
        conta(h, &if recusa { format!("recusa (motivo {}, x {} y {}, trocas {})", porque & 15, (porque >> 4) & 4095, (porque >> 16) & 4095, i.recusa_trocas) } else { "aceita".to_string() });
    }
    i.recusa = recusa;
    i.medida_feita = true;
    if i.chunk_w != old_w || i.chunk_dst != old_dst || i.chunk_src != old_src || [i.seta_x, i.seta_y, i.seta_w, i.seta_h] != old_seta || [i.gr_w, i.gr_src] != old_gr {
        i.n_geo += 1;
    }
    if [i.vazio_x0, i.vazio_x1] != old_vazio {
        conta(h, &format!("vazio das abas {}-{}", i.vazio_x0, i.vazio_x1));
    }
    if i.chunk_w != old_w || i.chunk_dst != old_dst || i.chunk_src != old_src || [i.seta_x, i.seta_y, i.seta_w, i.seta_h] != old_seta || mudou_coluna || mudou_recusa || img_mudou || [i.gr_w, i.gr_src] != old_gr || [i.vazio_x0, i.vazio_x1] != old_vazio {
        place_overlay(i);
    }
}
// ---- abas horizontais com espaço para os botões do Mac (Chrome), como o Chrome do Mac. O gancho troca o ponteiro do
// BrowserFrameViewWin::GetBrowserLayoutParams na tabela virtual da classe (sem reescrever instruções do app), chama a
// original e põe na "área reservada" do começo da linha a largura dos botões do Mac. Só para as versões medidas: o
// ponteiro na tabela tem de apontar exatamente para a função e os primeiros 16 bytes dela têm de bater.
struct GanchoChromium {
    dll: &'static str,
    vt: u32,
    slot: usize,
    func: u32,
    sig: [u8; 16],
}
const G_GANCHOS: [GanchoChromium; 17] = [
    // Helium 0.23.3.1 (Chromium 159.0.8154.107, x64): a mesma assinatura e o mesmo slot da 0.23.1.1.
    GanchoChromium { dll: "chrome.dll", vt: 0x1013d150, slot: 123, func: 0x34e4530, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Helium 0.23.1.1 (Chromium 159.0.8154.58), informado no PR #347.
    GanchoChromium { dll: "chrome.dll", vt: 0x10144848, slot: 123, func: 0x34af9c0, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Chrome 157.0.8103.79 (chrome.dll.pdb 57DD8BAFFD89996F4C4C44205044422E1): vftable 0x100845a0, slot 123
    GanchoChromium { dll: "chrome.dll", vt: 0x100845a0, slot: 123, func: 0x371cb40, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Chrome 158.0.8127.37, medido sem o .pdb (27/11/2026): a única função do chrome.dll com os 16 bytes da 157 está em
    // 0x3706430 e o único ponteiro para ela fica numa tabela de 144 entradas que começa em 0x103506d8, no slot 123 (o
    // mesmo da 157)
    GanchoChromium { dll: "chrome.dll", vt: 0x103506d8, slot: 123, func: 0x3706430, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Chrome 158.0.8127.108 (05/12/2026, o do PC: sem a linha a faixa recusava e voltavam os botões do Windows), medido
    // como a 158.0.8127.37 no arquivo do disco: uma única função com os 16 bytes (0x363ce60) e um único ponteiro para
    // ela (0x1054c218), precedido de 123 ponteiros de código: slot 123 da tabela que começa em 0x1054be40
    GanchoChromium { dll: "chrome.dll", vt: 0x1054be40, slot: 123, func: 0x363ce60, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Brave 158.1.100.62 (chrome.dll de 02/12/2026, medido no arquivo do disco): uma única função com os 16 bytes
    // (0x3d49b00) mas DUAS tabelas apontam para ela no slot 123 (a da classe base e a da derivada do Brave, 123 ponteiros
    // de código antes de cada uma): 0x1197ba50 e 0x1197bef0. Sem saber qual das duas o Brave instancia, as duas são trocadas
    GanchoChromium { dll: "chrome.dll", vt: 0x1197ba50, slot: 123, func: 0x3d49b00, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    GanchoChromium { dll: "chrome.dll", vt: 0x1197bef0, slot: 123, func: 0x3d49b00, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Brave 159.1.101.63 (chrome.dll de 08/12/2026, medido no arquivo do disco como o 158.1.100.62): uma única função com os 16
    // bytes (0x3d8a980) e duas tabelas apontando para ela no slot 123 (123 ponteiros de código antes de cada uma): 0x11bf0ff8
    // e 0x11bf1498. Sem a linha os botões do Mac cobriam a 1ª aba do Brave
    GanchoChromium { dll: "chrome.dll", vt: 0x11bf0ff8, slot: 123, func: 0x3d8a980, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    GanchoChromium { dll: "chrome.dll", vt: 0x11bf1498, slot: 123, func: 0x3d8a980, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Edge 158.0.4370.61 (msedge.dll, medido no arquivo do disco e confirmado ao vivo): o prólogo do Edge (push rsi/rdi/rbx)
    // difere do Chrome, então a assinatura é outra. A função vizinha 0x2604520 tem o mesmo desenho mas o Edge NÃO a chama
    // (testado com um desvio em cada tabela candidata e a janela redimensionada: só 0x2604420 foi chamada), slot 159
    GanchoChromium { dll: "msedge.dll", vt: 0x125c61b8, slot: 159, func: 0x2604420, sig: [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xd6, 0x48, 0x89, 0xcf, 0x0f, 0x57, 0xc0] },
    // Chrome 159.0.8154.58 (14/12/2026), medido como as anteriores no arquivo do disco: uma única função com os
    // 16 bytes (0x376a880) e um único ponteiro para ela (0x108871c8), precedido de 123 ponteiros de código: slot 123
    // da tabela de 144 entradas que começa em 0x10886df0
    GanchoChromium { dll: "chrome.dll", vt: 0x10886df0, slot: 123, func: 0x376a880, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Chrome 159.0.8154.112 (18/12/2026, o do PC: sem a linha os botões do Mac e o ˅ da busca de abas cobriam o grupo da
    // 1ª aba), medido como a 159.0.8154.58 no arquivo do disco: uma única função com os 16 bytes (0x36e8340) e um único
    // ponteiro para ela (0x108ad200), precedido de 123 ponteiros de código: slot 123 da tabela de 144 entradas em 0x108ace28
    GanchoChromium { dll: "chrome.dll", vt: 0x108ace28, slot: 123, func: 0x36e8340, sig: [0x48, 0x89, 0xd0, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42, 0x20, 0x0f, 0x11, 0x42, 0x10, 0x0f, 0x10] },
    // Edge 159.0.4402.55 (14/12/2026): o msedge.dll não tem a função com os 16 bytes do Chrome (0 ocorrências). A
    // família do BrowserFrameView tem várias tabelas de ~183 entradas quase iguais (206/219 iguais entre a primeira
    // e a segunda abaixo); na ranhura 159 de todas fica uma função que zera os parâmetros. Na primeira (a derivada,
    // 0x1085d40) ela zera e chama a da base (0x1085e70), que copia a área do cliente visual de [rcx+0x3e8] como a
    // do Chrome; as outras duas tabelas apontam direto para a da base. A derivada vem primeiro: é a que a janela do
    // Edge usa (medido no Edge 158.0.4370.45, tabelas de 220 entradas, 209 iguais, mesma ranhura e mesmos 16 bytes
    // nas duas funções). A faixa já é cortada em região só nos cantos (PR #263), então o Edge desenha as abas dele
    // no meio da linha, ao vivo, como no Chrome.
    GanchoChromium { dll: "msedge.dll", vt: 0x12395608, slot: 159, func: 0x1085d40, sig: [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xd6, 0x48, 0x89, 0xcf, 0x0f, 0x57, 0xc0] },
    GanchoChromium { dll: "msedge.dll", vt: 0x12394a88, slot: 159, func: 0x1085e70, sig: [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xd6, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42] },
    GanchoChromium { dll: "msedge.dll", vt: 0x12395048, slot: 159, func: 0x1085e70, sig: [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xd6, 0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x42] },
    // Thorium 158.0.8127.41 (chrome.dll, medido no arquivo do disco): compilado com AVX, então a mesma função tem os bytes VEX
    // (vxorps/vmovups) e não casa com a assinatura do Chrome. Achada pelas strings "BrowserFrameViewWin::*" -> vftable
    // 0x10f50430 (Layout no slot 23, OnPaint no 89, como nos outros) e o slot 123 tem o corpo igual ao do Helium
    GanchoChromium { dll: "chrome.dll", vt: 0x10f50430, slot: 123, func: 0x3a8a780, sig: [0x48, 0x89, 0xd0, 0xc5, 0xf8, 0x57, 0xc0, 0xc5, 0xfc, 0x11, 0x42, 0x10, 0xc5, 0xf8, 0x10, 0x81] },
    // NAVER Whale 5.41.429.8 (whale.dll): a vftable tem 156 virtuais a mais na frente (Layout 179, OnPaint 245), então o
    // slot esperado 123+156 = 279, mas o 279 é uma função de 3 bytes: o slot 280 tem o prólogo do Edge (xmm6-9 salvos) e
    // foi conferido ao vivo (gancho no slot 280, faixa à esquerda, aba ao lado). O Slimjet (classe Slimjet64_WidgetWin_1,
    // sem faixa do WacOS) não entra: nada cobre a aba lá
    GanchoChromium { dll: "whale.dll", vt: 0x1089c968, slot: 280, func: 0x9558020, sig: [0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x60, 0x44, 0x0f, 0x29, 0x4c, 0x24, 0x50, 0x44, 0x0f, 0x29] },
];
/// o segundo ponteiro trocado (versões com duas tabelas apontando para a mesma função, como o Brave)
static G_LP_SLOT2: AtomicIsize = AtomicIsize::new(0);
/// o Chrome já chamou a função trocada (o gancho funciona de verdade nesta versão): só então a faixa deixa de recusar
/// e a medida das abas passa a valer. Se a linha da tabela apontasse para uma função que o Chrome não usa, a faixa
/// cobriria a 1ª aba sem recusar (as regressões da build-63)
pub static G_LP_CHAMADO: AtomicBool = AtomicBool::new(false);
pub static G_LP_H5: AtomicU32 = AtomicU32::new(0);
pub static G_LP_H9: AtomicU32 = AtomicU32::new(0);
pub fn gancho_vivo() -> bool {
    G_LP_SLOT.load(Ordering::SeqCst) != 0 && G_LP_CHAMADO.load(Ordering::SeqCst)
}
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
type LayoutParamsFn = unsafe extern "system" fn(*mut core::ffi::c_void, *mut core::ffi::c_void) -> *mut core::ffi::c_void;
#[cfg(target_arch = "x86")]
type LayoutParamsFn = unsafe extern "fastcall" fn(*mut core::ffi::c_void, *mut core::ffi::c_void) -> *mut core::ffi::c_void;
static G_LP_ORIG: AtomicIsize = AtomicIsize::new(0);
/// BrowserLayoutParams: gfx::Rect visual_client_area (0x00), leading_exclusion { SizeF content; float hpad, vpad } (0x10),
/// trailing_exclusion (0x20). Em floats: [4] largura e [5] altura do começo, [9] altura do fim.
unsafe fn layout_params_corpo(self_: *mut core::ffi::c_void, out: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    let orig: LayoutParamsFn = std::mem::transmute(G_LP_ORIG.load(Ordering::SeqCst));
    let r = orig(self_, out);
    G_LP_CHAMADO.store(true, Ordering::SeqCst);
    let need = lead_w_get();
    if !out.is_null() {
        let p = out as *const f32;
        G_LP_H5.store((*p.add(5)).to_bits(), Ordering::SeqCst);
        G_LP_H9.store((*p.add(9)).to_bits(), Ordering::SeqCst);
    }
    if !out.is_null() && need > 0.0 {
        let p = out as *mut f32;
        if *p.add(4) < need {
            *p.add(4) = need;
            if *p.add(5) < *p.add(9) {
                *p.add(5) = *p.add(9);
            }
            if *p.add(5) <= 0.0 {
                *p.add(5) = 30.0;
            }
        }
    }
    r
}
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
unsafe extern "system" fn layout_params_hook(self_: *mut core::ffi::c_void, out: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    layout_params_corpo(self_, out)
}
#[cfg(target_arch = "x86")]
unsafe extern "fastcall" fn layout_params_hook(self_: *mut core::ffi::c_void, out: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    layout_params_corpo(self_, out)
}
/// PROVA: só no Chrome de teste aberto com --wacos-teste-abas
pub fn prova_abas() -> bool {
    unsafe { GetCommandLineW().to_string().unwrap_or_default().contains("--wacos-teste-abas") }
}
/// liga (true) ou desfaz (false). true: o gancho está posto (agora ou antes)
pub fn gancho_abas(on: bool) -> bool {
    unsafe {
        let slot = G_LP_SLOT.load(Ordering::SeqCst) as *mut usize;
        if !on {
            for s in [slot, G_LP_SLOT2.load(Ordering::SeqCst) as *mut usize] {
                if !s.is_null() && *s == layout_params_hook as *const () as usize {
                    let mut old = PAGE_PROTECTION_FLAGS(0);
                    if VirtualProtect(s as *const _, std::mem::size_of::<usize>(), PAGE_READWRITE, &mut old).is_ok() {
                        std::ptr::write_volatile(s, G_LP_ORIG.load(Ordering::SeqCst) as usize);
                        let _ = VirtualProtect(s as *const _, std::mem::size_of::<usize>(), old, &mut old);
                    }
                }
            }
            G_LP_SLOT.store(0, Ordering::SeqCst);
            G_LP_SLOT2.store(0, Ordering::SeqCst);
            return false;
        }
        if !slot.is_null() {
            return *slot == layout_params_hook as *const () as usize;
        }
        use comum::windows::Win32::System::Diagnostics::Debug::*;
        use comum::windows::Win32::System::SystemServices::IMAGE_DOS_HEADER;
        for e in &G_GANCHOS {
            let Ok(m) = GetModuleHandleW(pc(&wz(e.dll))) else { continue };
            let base = m.0 as *mut u8;
            let dos = &*(base as *const IMAGE_DOS_HEADER);
            #[cfg(target_pointer_width = "64")]
            let size = (*(base.add(dos.e_lfanew as usize) as *const IMAGE_NT_HEADERS64)).OptionalHeader.SizeOfImage as usize;
            #[cfg(target_pointer_width = "32")]
            let size = (*(base.add(dos.e_lfanew as usize) as *const IMAGE_NT_HEADERS32)).OptionalHeader.SizeOfImage as usize;
            if e.vt as usize + (e.slot + 1) * std::mem::size_of::<usize>() > size || e.func as usize + e.sig.len() > size {
                continue;
            }
            let slot = (base.add(e.vt as usize) as *mut usize).add(e.slot);
            let func = base.add(e.func as usize);
            if *slot != func as usize || std::slice::from_raw_parts(func, 16) != e.sig {
                continue; // outra versão: não mexe
            }
            if G_LP_SLOT.load(Ordering::SeqCst) != 0 && G_LP_ORIG.load(Ordering::SeqCst) != func as isize {
                continue; // já trocou a 1ª (Edge 159: a derivada); só outra tabela da MESMA função entra (Brave)
            }
            let mut old = PAGE_PROTECTION_FLAGS(0);
            if VirtualProtect(slot as *const _, std::mem::size_of::<usize>(), PAGE_READWRITE, &mut old).is_err() {
                continue;
            }
            G_LP_ORIG.store(func as isize, Ordering::SeqCst);
            std::ptr::write_volatile(slot, layout_params_hook as *const () as usize);
            let _ = VirtualProtect(slot as *const _, std::mem::size_of::<usize>(), old, &mut old);
            if G_LP_SLOT.load(Ordering::SeqCst) == 0 {
                G_LP_SLOT.store(slot as isize, Ordering::SeqCst);
            } else {
                G_LP_SLOT2.store(slot as isize, Ordering::SeqCst); // a 2ª tabela da mesma função (Brave)
            }
        }
        if G_LP_SLOT.load(Ordering::SeqCst) != 0 {
            return true;
        }
        // versão fora da tabela: não mexe (build-63, issues #529 #545 #520 #562 #564 #524). A busca automática pela
        // assinatura (02/12) casava com funções de builds nunca medidas (Brave, Chrome Beta, Helium; no Chromium 156 caiu
        // no slot 124): só versões conferidas ao vivo entram na tabela; nas outras a faixa recusa como antes
    }
    false
}

/// a primeira filha visível desta classe (direta ou não)
pub fn filha_classe(h: HWND, classe: &str) -> Option<HWND> {
    struct B<'a> {
        classe: &'a str,
        achou: HWND,
    }
    unsafe extern "system" fn cb(c: HWND, l: LPARAM) -> BOOL {
        crate::guarda(FALSE, || {
            let b = &mut *(l.0 as *mut B);
            if IsWindowVisible(c).as_bool() && class_name(c) == b.classe {
                b.achou = c;
                return FALSE;
            }
            TRUE
        })
    }
    let mut b = B { classe, achou: HWND::default() };
    unsafe {
        let _ = EnumChildWindows(h, Some(cb), LPARAM(&mut b as *mut _ as isize));
    }
    (!b.achou.0.is_null()).then_some(b.achou)
}

/// WinUI 3 (WhatsApp): os botões do Windows são uma filha que o WinUI compõe por cima da faixa filha em alguns
/// momentos (depois de ampliar, ao arrastar, sem foco), mesmo com a faixa no topo das filhas. Com uma região vazia ela
/// não aparece nem pega o clique (o clique vai para a faixa); `esconder` false devolve (recusa, soltar).
pub unsafe fn botoes_winui(h: HWND, esconder: bool) -> bool {
    let Some(c) = filha_classe(h, "ReunionWindowingCaptionControls") else {
        return false;
    };
    let rg = CreateRectRgn(0, 0, 0, 0);
    let tem = GetWindowRgn(c, rg) != GDI_REGION_TYPE(0);
    if esconder && !tem {
        // (a região passa a ser do Windows: não apagar a rg)
        let _ = SetWindowRgn(c, rg, true);
        return true;
    }
    if !esconder && tem {
        let _ = SetWindowRgn(c, None, true);
    }
    let _ = DeleteObject(rg);
    false
}

/// a primeira e a última linha com desenho do grupo nas colunas [x0, x1], de `ya` até `yb` (inclusive). O grupo acaba
/// no primeiro vão de 3 pt sem desenho: o que vem depois é outra coisa (o ícone da página inicial do Discord logo
/// abaixo das setas, que fazia o grupo "atravessar" a barra e a faixa recusar). Sem vão até `yb`, devolve `yb`: o grupo
/// atravessa de verdade (o sino do TeamSpeak)
fn altura_do_grupo(tinta: &dyn Fn(i32, i32) -> bool, x0: i32, x1: i32, ya: i32, yb: i32, sc: f32) -> (i32, i32) {
    let vao = ((3.0 * sc) as i32).max(2);
    let (mut gt, mut gb, mut vazias) = (i32::MAX, -1, 0);
    for yy in ya..=yb {
        if (x0..=x1).any(|xx| tinta(xx, yy)) {
            gt = gt.min(yy);
            gb = yy;
            vazias = 0;
        } else if gb >= 0 {
            vazias += 1;
            if vazias >= vao {
                return (gt, gb);
            }
        }
    }
    (gt, gb)
}
/// o ponteiro (de verdade) está na barra da janela: o app pode estar mostrando o realce de um botão
pub fn ponteiro_na_barra(i: &mut Info) -> bool {
    let mut c = POINT::default();
    if unsafe { GetCursorPos(&mut c) }.is_err() {
        return false;
    }
    let r = bar_rect(i);
    let bh = if i.bar_h > 0 { i.bar_h } else { r.bottom - r.top };
    c.x >= r.left && c.x < r.right && c.y >= r.top && c.y < r.top + bh.max(1)
}

#[cfg(test)]
mod testes {
    use super::{atualizar_coluna, cor_coluna, largura_coluna, pe_da_barra, RECT};

    #[test]
    fn coluna_nao_usa_cor_das_ferramentas_nem_do_painel() {
        for sc in [1.0, 1.25, 1.5, 2.0] {
            for (x0, y0) in [(0, 0), (12, 16)] {
                for lateral in [0x1f1f1f, 0xeff4fa] {
                    for vizinha in [0x3c3c3c, 0x1f1f1f, 0xffffff] {
                        let at = |x, y| {
                            let (dx, dy) = ((x - x0) as f32 / sc, (y - y0) as f32 / sc);
                            if dx >= 56.0 { vizinha } else if dy <= 48.0 || dx >= 12.0 { 0x0077cc } else { lateral }
                        };
                        assert_eq!(cor_coluna(&at, x0, y0, 800, y0 + (56.0 * sc) as i32, sc), Some(lateral));
                    }
                }
            }
        }
    }

    #[test]
    fn coluna_sem_amostra_preserva_cor_anterior() {
        assert_eq!(cor_coluna(&|_, _| panic!(), 0, 0, 800, 100, 2.0), None);
        assert_eq!(cor_coluna(&|_, _| 0, 0, 0, 800, 128, 2.0), None);
        assert_eq!(cor_coluna(&|x, y| ((x + y) * 32) as u32, 0, 0, 800, 128, 2.0), None);
    }

    #[test]
    fn chrome_coluna_recolhida_nao_cobre_voltar() {
        let f = RECT { left: 0, top: 60, right: 2880, bottom: 1617 };
        let r = RECT { left: 112, top: 158, right: 2880, bottom: 1704 };
        assert_eq!(largura_coluna(f, r, 2.0), Some(56));
        for sc in [1.0, 1.25, 1.5, 2.0] {
            let frame = RECT { left: -1920, top: -40, right: 0, bottom: 1040 };
            let teste = |dx: f32, dy: f32| largura_coluna(frame, RECT {
                left: frame.left + (dx * sc) as i32, top: frame.top + (dy * sc) as i32, ..frame
            }, sc);
            assert_eq!(teste(56.0, 49.0), Some(56));
            assert_eq!(teste(220.0, 49.0), Some(0));
            assert_eq!(teste(0.0, 84.0), Some(0));
            assert_eq!(teste(56.0, 84.0), Some(0));
            assert_eq!(teste(0.0, 45.0), Some(0));
        }
        assert_eq!(largura_coluna(f, RECT::default(), 2.0), None);
    }

    #[test]
    fn chrome_botoes_e_cliques_cabem_a_esquerda() {
        use super::{botao_em, entrada_faixas, light_x, lights_layout, lights_right, patch_left, scale, Info, HWND};
        let mut i = Info::new(HWND::default());
        i.custom = true;
        i.cromo = true;
        i.filho = true;
        i.patch_r = 138.0;
        i.chunk_w = 120;
        let ov = RECT { left: 0, top: 60, right: 2880, bottom: 156 };
        for w in 36..78 {
            i.coluna_pt = w;
            assert!(!lights_right(&i));
            let (left, right) = entrada_faixas(&i, &ov);
            assert!(left > 0 && left <= (f32::from(w) * scale(i.owner)).ceil() as i32);
            assert_eq!(right, 0);
            let (_, passo, raio) = lights_layout(&i);
            for k in 0..3 {
                let x = light_x(&i, k, 1440.0);
                assert!(x >= raio && x + raio <= patch_left(&i));
                assert_eq!(botao_em(&i, x, 24.0, 1440.0, 48.0), k as i32);
                if k > 0 {
                    assert_eq!(botao_em(&i, x - (passo / 2.0).min(9.0) + 0.1, 24.0, 1440.0, 48.0), k as i32);
                }
            }
            assert_eq!(botao_em(&i, f32::from(w), 24.0, 1440.0, 48.0), -1);
        }
        i.coluna_pt = 56;
        assert_eq!(lights_layout(&i), (10.0, 18.0, 6.0));
        assert_eq!(patch_left(&i) * 2.0, 112.0);
    }

    #[test]
    fn chrome_troca_de_aba_nao_alarga_a_faixa() {
        assert_eq!(atualizar_coluna(0, false, Some(56)), (56, false));
        assert_eq!(atualizar_coluna(56, false, None), (56, false));
        assert_eq!(atualizar_coluna(56, false, Some(0)), (56, true));
        assert_eq!(atualizar_coluna(56, true, Some(56)), (56, false));
        assert_eq!(atualizar_coluna(56, true, Some(0)), (0, false));
    }

    #[test]
    fn pe_da_barra_do_discord() {
        // barra até a linha `fim`, depois o conteúdo em toda a largura menos os 60 px da esquerda; um ícone na barra
        let mede = |fim: i32, cor: u32, icone: i32| {
            let at = move |x: i32, y: i32| if (y >= fim && x >= 60) || (y < icone && x < 30) { cor } else { 0x121214 };
            pe_da_barra(&at, 0x121214, 0, 1400, 0, 54, 1.0)
        };
        assert_eq!(mede(26, 0x222225, 18), Some(26));
        assert_eq!(mede(26, 0x1a1a1e, 18), Some(26)); // sem a borda, só o fundo do conteúdo
        assert_eq!(mede(43, 0x222225, 18), None); // barra alta: fica a medida de sempre
        assert_eq!(mede(26, 0x222225, 40), None); // um desenho atravessa a borda
    }
}
